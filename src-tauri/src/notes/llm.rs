//! Chat backends for the note pipeline. The pipeline only needs "send a
//! system + user message, get text back (optionally JSON matching a schema)",
//! so any engine fits behind `ChatBackend`. Two transports are provided:
//! - `OpenAiCompat`: OpenAI-style /v1/chat/completions (Sarvam sarvam-105b,
//!   also Ollama's /v1 shim). JSON is requested through a forced tool call
//!   and the tool arguments are returned.
//! - `OllamaNative`: Ollama /api/chat with `format` = JSON schema
//!   (constrained decoding, the most reliable path for small local models),
//!   thinking off, and an explicit context window.
//!
//! Engine *selection* lives elsewhere; these are just transports.

use std::future::Future;
use std::time::Duration;

use serde_json::{json, Value};

use super::NotesError;

/// One request: a system prompt, a user message, and optionally a JSON schema
/// the reply must follow.
pub struct ChatRequest<'a> {
    pub system: &'a str,
    pub user: &'a str,
    /// When set, the backend should constrain / request JSON of this shape.
    pub schema: Option<&'a Value>,
    pub temperature: f32,
    pub max_tokens: u32,
}

pub trait ChatBackend: Sync {
    /// Model id, recorded on the generated note.
    fn model(&self) -> &str;
    /// Send one request; returns the reply text (JSON text when `schema`).
    fn chat(&self, req: &ChatRequest<'_>) -> impl Future<Output = Result<String, NotesError>> + Send;
}

fn http() -> Result<reqwest::Client, NotesError> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| NotesError::Http(e.to_string()))
}

/// OpenAI-compatible chat completions (Sarvam by default).
pub struct OpenAiCompat {
    pub url: String,
    pub api_key: Option<String>,
    pub model: String,
    /// Extra top-level body fields (e.g. Sarvam's `reasoning_effort`).
    pub extra: Value,
}

impl OpenAiCompat {
    pub fn sarvam(api_key: String, model: String) -> Self {
        Self {
            url: "https://api.sarvam.ai/v1/chat/completions".into(),
            api_key: Some(api_key),
            model,
            extra: json!({ "reasoning_effort": "low" }),
        }
    }
}

impl ChatBackend for OpenAiCompat {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest<'_>) -> Result<String, NotesError> {
        let mut body = json!({
            "model": self.model,
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": req.user }
            ]
        });
        if let Some(schema) = req.schema {
            body["tools"] = json!([{
                "type": "function",
                "function": {
                    "name": "emit_notes",
                    "description": "Return the structured meeting notes.",
                    "parameters": schema
                }
            }]);
            body["tool_choice"] = json!({ "type": "function", "function": { "name": "emit_notes" } });
        }
        if let (Some(b), Some(extra)) = (body.as_object_mut(), self.extra.as_object()) {
            for (k, v) in extra {
                b.insert(k.clone(), v.clone());
            }
        }
        let mut rb = http()?.post(&self.url).json(&body);
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
        }
        let resp = rb.send().await.map_err(|e| NotesError::Http(e.to_string()))?;
        let status = resp.status();
        let v: Value = resp.json().await.map_err(|e| NotesError::Http(e.to_string()))?;
        if !status.is_success() {
            let msg = v
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("unknown error");
            return Err(NotesError::Api(format!("{status}: {msg}")));
        }
        let msg = v
            .pointer("/choices/0/message")
            .ok_or_else(|| NotesError::Api("no choices in response".into()))?;
        // Prefer the forced tool call; fall back to content (some models answer
        // in plain JSON text even when a tool is forced).
        if let Some(args) = msg
            .pointer("/tool_calls/0/function/arguments")
            .and_then(|a| a.as_str())
        {
            return Ok(args.to_string());
        }
        Ok(msg
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string())
    }
}

/// Ollama native chat API with schema-constrained output. Used by the eval
/// today; the local-engine wiring can construct it directly.
#[allow(dead_code)]
pub struct OllamaNative {
    pub base_url: String,
    pub model: String,
    pub num_ctx: u32,
}

#[allow(dead_code)]
impl OllamaNative {
    pub fn local(model: &str) -> Self {
        Self {
            base_url: "http://127.0.0.1:11434".into(),
            model: model.into(),
            num_ctx: 32_768,
        }
    }
}

impl ChatBackend for OllamaNative {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest<'_>) -> Result<String, NotesError> {
        let mut body = json!({
            "model": self.model,
            "stream": false,
            "think": false,
            "options": {
                "temperature": req.temperature,
                "num_ctx": self.num_ctx,
                "num_predict": req.max_tokens,
            },
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": req.user }
            ]
        });
        if let Some(schema) = req.schema {
            body["format"] = schema.clone();
        }
        let url = format!("{}/api/chat", self.base_url.trim_end_matches('/'));
        let resp = http()?
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|e| NotesError::Http(e.to_string()))?;
        let status = resp.status();
        let v: Value = resp.json().await.map_err(|e| NotesError::Http(e.to_string()))?;
        if !status.is_success() {
            let msg = v.get("error").and_then(|m| m.as_str()).unwrap_or("unknown error");
            return Err(NotesError::Api(format!("ollama {status}: {msg}")));
        }
        Ok(v
            .pointer("/message/content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string())
    }
}
