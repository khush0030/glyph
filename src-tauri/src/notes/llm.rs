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
    /// Send the schema as a forced tool call. Off for Sarvam: sarvam-105b
    /// thinks out loud inside forced tool arguments ("Wait, the transcript
    /// says...", runs of tabs), garbling action items. It answers cleanly
    /// in plain JSON when it has room to reason first.
    pub force_tool: bool,
}

impl OpenAiCompat {
    pub fn sarvam(api_key: String, model: String) -> Self {
        Self {
            url: "https://api.sarvam.ai/v1/chat/completions".into(),
            api_key: Some(api_key),
            model,
            extra: json!({ "reasoning_effort": "medium" }),
            force_tool: false,
        }
    }
}

impl ChatBackend for OpenAiCompat {
    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, req: &ChatRequest<'_>) -> Result<String, NotesError> {
        // Careful reasoning only where it pays: the structured notes. Plain-text passes (proofread, condense) are line-by-line
        // rewrites and run fine on "low", which roughly halves cloud time.
        let reasons = self.extra.get("reasoning_effort").is_some();
        // Structured passes (notes, verify) keep medium: verify on low raised
        // false alarms that forced a second notes run and misassigned owners.
        let careful = req.schema.is_some();
        let effort = if careful { "medium" } else { "low" };
        let headroom = match (reasons, careful) {
            (false, _) => 0,
            (true, true) => 10_000,
            (true, false) => 3_000,
        };
        let mut body = json!({
            "model": self.model,
            "temperature": req.temperature,
            // Reasoning tokens count against max_tokens on Sarvam; give the
            // thinking its own headroom so the answer isn't cut off.
            "max_tokens": req.max_tokens + headroom,
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": req.user }
            ]
        });
        if let Some(schema) = req.schema.filter(|_| self.force_tool) {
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
            if reasons {
                b.insert("reasoning_effort".into(), json!(effort));
            }
        }
        let mut rb = http()?.post(&self.url).json(&body);
        if let Some(k) = &self.api_key {
            rb = rb.bearer_auth(k);
        }
        let started = std::time::Instant::now();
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
        if std::env::var("GLYPH_DEBUG_LLM").is_ok() {
            eprintln!("RAW LLM: {msg}");
        }
        if std::env::var("GLYPH_TIME_LLM").is_ok() {
            eprintln!(
                "LLM CALL {:.1}s effort={} schema={} usage={}",
                started.elapsed().as_secs_f32(),
                effort,
                req.schema.is_some(),
                v.get("usage").map(|u| u.to_string()).unwrap_or_default()
            );
        }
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

/// Ollama native chat API with schema-constrained output: the local engine's
/// transport. Carries local-first's tuning: one `num_ctx` per meeting (Ollama
/// reloads the model whenever it changes) and reuse of an already-loaded
/// larger context, Qwen3 `/no_think` for plain-text calls, and one retry
/// without the JSON grammar when constrained decoding returns all-empty notes.
pub struct OllamaNative {
    pub base_url: String,
    pub model: String,
    pub num_ctx: u64,
    /// Recorded on the note, e.g. "qwen3:8b (local)".
    label: String,
}

impl OllamaNative {
    pub fn new(base_url: &str, model: &str, num_ctx: u64) -> Self {
        Self {
            base_url: base_url.into(),
            model: model.into(),
            num_ctx,
            label: format!("{model} (local)"),
        }
    }

    #[allow(dead_code)] // eval harness
    pub fn local(model: &str) -> Self {
        Self::new(crate::local::OLLAMA_URL, model, 32_768)
    }

    /// Backend for one meeting: the context is sized once from the input
    /// (the pipeline condenses anything past ~40k chars, so that caps it).
    pub fn for_meeting(model: &str, input_chars: usize) -> Self {
        Self::new(crate::local::OLLAMA_URL, model, ollama_ctx(input_chars.min(40_000)))
    }

    async fn call(&self, req: &ChatRequest<'_>, user: &str, format: Option<&Value>) -> Result<String, NotesError> {
        // Some Ollama builds ignore `think: false` for Qwen3 and put the
        // reasoning into a plain-text answer; Qwen3's "/no_think" stops that.
        // Not with a JSON `format`: the grammar already forbids reasoning, and
        // the two together make Qwen3 emit empty fields.
        let user = if self.model.starts_with("qwen3") && format.is_none() {
            format!("{user}\n\n/no_think")
        } else {
            user.to_string()
        };
        let mut options = json!({
            "temperature": req.temperature,
            "num_predict": req.max_tokens,
        });
        // Changing num_ctx reloads the model (tens of seconds for a big one).
        // Reuse the loaded context when it is already large enough.
        match self.loaded_ctx().await {
            Some(c) if c >= self.num_ctx => {}
            _ => options["num_ctx"] = json!(self.num_ctx),
        }
        let mut body = json!({
            "model": self.model,
            "stream": false,
            "think": false,
            "keep_alive": "10m",
            "options": options,
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": user }
            ]
        });
        if let Some(schema) = format {
            body["format"] = schema.clone();
        }
        let url = format!("{}/api/chat", self.base_url.trim_end_matches('/'));
        let resp = http()?
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|_| NotesError::Http(crate::local::LocalError::OllamaDown.to_string()))?;
        let status = resp.status();
        let v: Value = resp.json().await.map_err(|e| NotesError::Http(e.to_string()))?;
        if !status.is_success() {
            let msg = v.get("error").and_then(|m| m.as_str()).unwrap_or("unknown error");
            if msg.contains("not found") {
                return Err(NotesError::Api(format!(
                    "The local notes model {} is not downloaded. Download it in Settings → Processing.",
                    self.model
                )));
            }
            return Err(NotesError::Api(format!("ollama {status}: {msg}")));
        }
        Ok(v
            .pointer("/message/content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string())
    }

    /// Context length of the model if Ollama already has it loaded.
    async fn loaded_ctx(&self) -> Option<u64> {
        let v: Value = http()
            .ok()?
            .get(format!("{}/api/ps", self.base_url.trim_end_matches('/')))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        v.get("models")?
            .as_array()?
            .iter()
            .find(|m| m.get("name").and_then(|n| n.as_str()) == Some(self.model.as_str()))?
            .get("context_length")?
            .as_u64()
    }
}

impl ChatBackend for OllamaNative {
    fn model(&self) -> &str {
        &self.label
    }

    async fn chat(&self, req: &ChatRequest<'_>) -> Result<String, NotesError> {
        let out = self.call(req, req.user, req.schema).await?;
        let Some(schema) = req.schema else { return Ok(out) };
        if !notes_empty(&out) {
            return Ok(out);
        }
        // Grammar-constrained decoding occasionally collapses to all-empty
        // fields on long, messy transcripts (seen with Qwen3 30B-A3B on a
        // 10k-char Hinglish call). Retry once unconstrained, same JSON asked.
        tracing::warn!("local notes came back empty; retrying without the JSON grammar");
        let user = format!(
            "{}\n\nReturn ONLY one JSON object (no prose, no code fences) matching this JSON schema:\n{schema}",
            req.user
        );
        self.call(req, &user, None).await
    }
}

/// Context window for one meeting's local calls, bucketed so every call of a
/// meeting uses the same value; sized for Devanagari (about 1 token per 1-2
/// chars) plus prompt + answer.
pub fn ollama_ctx(chars: usize) -> u64 {
    let need = chars as u64 + 5_000;
    [8_192u64, 16_384, 32_768]
        .into_iter()
        .find(|b| *b >= need)
        .unwrap_or(40_960)
}

/// True when a notes reply parses but has nothing in it.
fn notes_empty(raw: &str) -> bool {
    let Ok(v) = super::pipeline::parse_json_reply(raw) else { return false };
    let summary_empty = v.get("summary").and_then(|s| s.as_str()).unwrap_or("").trim().is_empty();
    let lists_empty = ["key_points", "decisions", "action_items"].iter().all(|k| {
        v.get(*k).and_then(|a| a.as_array()).map_or(true, |a| a.is_empty())
    });
    summary_empty && lists_empty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctx_is_bucketed() {
        assert_eq!(ollama_ctx(0), 8_192);
        assert_eq!(ollama_ctx(5_000), 16_384);
        assert_eq!(ollama_ctx(1_000_000), 40_960);
    }

    #[test]
    fn detects_empty_notes() {
        assert!(notes_empty(r#"{"summary":"","key_points":[],"decisions":[],"open_questions":[],"action_items":[]}"#));
        assert!(!notes_empty(r#"{"summary":"Khush sends the deck","key_points":[],"decisions":[],"action_items":[]}"#));
        assert!(!notes_empty("not json"));
    }
}
