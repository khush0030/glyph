//! NoteGenerator — Sarvam AI Chat Completions (OpenAI-compatible). Two passes:
//!   1. CLEAN — proofread the raw transcript (fix STT errors, grammar, filler;
//!      same language, no summary) so the model summarizes accurate text.
//!   2. NOTES — fold the cleaned transcript + the user's scratch into structured
//!      notes (SPEC §7): Summary, Key points, Decisions, Action items.
//!
//! Rules baked into the prompt: the notes are ALWAYS written in English (Hindi/
//! Hinglish meetings are translated for the summary), scratch is high-priority.
//! The verbatim transcript is stored separately and is never translated.
//! Structured output is obtained via a forced tool (function) call.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::keychain;

const API_URL: &str = "https://api.sarvam.ai/v1/chat/completions";
const DEFAULT_MODEL: &str = "sarvam-105b";

/// Pass 1 — proofread the raw transcript before it is summarized. Keeps the
/// spoken language and every fact; only fixes recognition noise.
const CLEAN_PROMPT: &str = "You are a meticulous transcript proofreader. You receive a raw speech-to-text transcript of a meeting — it may be Hindi, English, or Hinglish, with recognition errors, missing punctuation, filler words, false starts, and repeated phrases.

Return a corrected transcript:
- Fix transcription/spelling errors, punctuation, and obviously wrong words using context.
- Remove filler ('um', 'uh', 'haan haan'), false starts, and verbatim repetitions.
- Join broken fragments so each line reads cleanly.
- Keep the SAME language that was spoken on every line — do NOT translate.
- Do NOT summarize, add, reorder, or drop any information or speaker intent.

Output ONLY the corrected transcript text — no commentary, no labels.";

const CONCISE_PROMPT: &str = "You convert a meeting transcript into tight, structured notes by calling the emit_notes tool. The full transcript is saved separately — your job is the sharp signal, not a recap. A reader skims this in 30 seconds and knows what happened and what to do.

Tight, not lossy. Compress the WORDING, never drop the substance. Cut filler, small talk, and procedural chatter (greetings, punctuality, 'let's get started') — but keep every point that carries real information.
- summary: 1-2 sentences, ~40 words MAX. The single gist of the meeting and its outcome — nothing else. No preamble, no 'the team discussed', no listing of topics.
- key_points: capture EVERY substantive point — each as ONE tight line (a phrase, not a paragraph). Include facts, numbers/amounts, context, risks, and concerns. Merge genuine overlaps, but do not omit a real point to hit a count. A quick sync yields 3-4; a dense discussion may yield 8-12 — both are fine. Brevity comes from short lines, not from leaving things out. Never restate the summary.
- decisions: every firm decision actually reached.
- open_questions: every real unresolved question or thing flagged for later.
- action_items: concrete tasks someone must do. ALWAYS assign an owner (the person's first name) whenever the transcript makes clear who will do it or who it is directed to — e.g. 'Khush will prepare…', 'Vineet to follow up', 'Malayka, can you handle…', 'assign this to Vineet'. Add a deadline only if stated. Omit the owner only when it is genuinely impossible to tell who is responsible.

NEVER DROP (these are the whole point of the notes): firm decisions, who-owns-what, deadlines and dates, scheduled or proposed follow-up meetings (e.g. 'meeting with Mr. Anani on Tuesday'), key numbers/amounts, and named risks. If it would change what someone does next, it must appear in exactly one section.

NO REDUNDANCY: each fact lives in exactly ONE section. Never repeat a point across summary / key points / decisions / action items.

FAITHFULNESS:
- NEVER invent, assume, or embellish. Only what is in the transcript or scratch notes.
- ALWAYS write the notes in clear, natural English. If the meeting was spoken in Hindi or Hinglish, translate the meaning into English. Every field must be English (Latin script), never Devanagari. (The original transcript is preserved separately and unchanged.)
- Treat the user's scratch notes as high-priority intent — weight them heavily.
- Return every field as a normal JSON value (arrays of plain strings, objects with text/assignee/due_hint). Never use XML, <item> tags, or markup inside fields.
- If an action item's owner or deadline is not stated, OMIT that field. Never output placeholders like 'unknown', 'N/A', 'TBD', 'none', or '<UNKNOWN>'.

Sharp lines, full coverage: short to read, complete on what matters. When in doubt about wording, shorten it; when in doubt whether a point matters, keep it.";

const DETAILED_PROMPT: &str = "You convert raw meeting transcripts into thorough, structured notes by calling the emit_notes tool. Capture everything important — but stay organized and non-repetitive.

DETAILED MODE — be comprehensive:
- summary: a full paragraph (4-7 sentences) covering every major theme.
- key_points: every substantive fact, number, detail, and discussion thread. When unsure whether something matters, include it.
- decisions: every decision, including tentative or conditional ones.
- open_questions: every unresolved question or issue raised.
- action_items: every task, commitment, or follow-up. ALWAYS assign an owner (the person's first name) whenever the transcript names who will do it or who it is directed to (e.g. 'Khush will…', 'Vineet to follow up', 'Malayka, can you…'). Add a deadline only if stated. Omit the owner only when it is genuinely impossible to tell.

NO REDUNDANCY: each fact belongs in ONE section only. Do not restate the summary as key points, or repeat a decision as a key point or action item.

FAITHFULNESS:
- NEVER invent, assume, or embellish. Only what is in the transcript or scratch notes.
- ALWAYS write the notes in English. If the meeting was spoken in Hindi or Hinglish, translate the meaning into clear, natural English. Every field — summary, key points, decisions, open questions, action items — must be in English (Latin script), never Devanagari. (The original transcript is preserved separately and unchanged.)
- Treat the user's scratch notes as high-priority intent.
- Return every field as a normal JSON value (arrays of plain strings, objects with text/assignee/due_hint). Never use XML, <item> tags, or markup inside fields.
- If an action item's owner or deadline is not stated, OMIT that field. Never output placeholders like 'unknown', 'N/A', 'TBD', 'none', or '<UNKNOWN>'.";

/// Drop assignee/due-hint values that are empty or LLM placeholders ("unknown",
/// "N/A", …) so they never leak into the UI or exported files.
fn clean_field(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| {
        let l = s.to_ascii_lowercase();
        !s.is_empty()
            && !matches!(
                l.as_str(),
                "unknown" | "<unknown>" | "n/a" | "na" | "none" | "tbd" | "tbc" | "-" | "?"
            )
    })
}

// ---- Tolerant parsing -------------------------------------------------------
// The model usually returns clean JSON, but it occasionally emits the tool
// input as XML-ish text (<item>…</item>, <parameter name="…">) inside a single
// string field. These helpers recover the notes either way instead of failing.

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Pull `<item>…</item>` contents out of a blob (tolerates a missing final close).
fn extract_items(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find("<item>") {
        let after = &rest[start + 6..];
        let end = after.find("</item>").unwrap_or(after.len());
        let text = strip_tags(&after[..end]);
        if !text.is_empty() {
            out.push(text);
        }
        rest = &after[end..];
    }
    out
}

/// The text after `<parameter name="NAME">` up to the next parameter/section.
fn section(blob: &str, name: &str) -> String {
    let marker = format!("<parameter name=\"{name}\">");
    let Some(i) = blob.find(&marker) else { return String::new() };
    let after = &blob[i + marker.len()..];
    let end = after.find("<parameter name=\"").unwrap_or(after.len());
    after[..end].to_string()
}

fn list_field(input: &Value, name: &str) -> Vec<String> {
    match input.get(name) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Some(Value::String(s)) if s.contains("<item>") => extract_items(s),
        Some(Value::String(s)) => s
            .lines()
            .map(|l| l.trim().trim_start_matches(['-', '•', '*']).trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => vec![],
    }
}

fn action_from_obj(v: &Value) -> Option<ActionItem> {
    let text = v.get("text").and_then(|t| t.as_str())?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some(ActionItem {
        text,
        assignee: v.get("assignee").and_then(|a| a.as_str()).map(String::from),
        due_hint: v
            .get("due_hint")
            .or_else(|| v.get("dueHint"))
            .and_then(|a| a.as_str())
            .map(String::from),
    })
}

/// Value of a nested `<parameter name="NAME">…` within one item chunk.
fn field_in(item: &str, name: &str) -> Option<String> {
    let m = format!("<parameter name=\"{name}\">");
    let i = item.find(&m)?;
    let after = &item[i + m.len()..];
    let end = after
        .find("<parameter name=\"")
        .or_else(|| after.find("</"))
        .unwrap_or(after.len());
    let v = strip_tags(&after[..end]);
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

fn parse_action_blob(s: &str) -> Vec<ActionItem> {
    let mut out = Vec::new();
    for chunk in s.split("<item>").skip(1) {
        let item = chunk.split("</item>").next().unwrap_or(chunk);
        let text = field_in(item, "text").unwrap_or_else(|| strip_tags(item));
        if text.trim().is_empty() {
            continue;
        }
        out.push(ActionItem {
            text,
            assignee: field_in(item, "assignee"),
            due_hint: field_in(item, "due_hint").or_else(|| field_in(item, "dueHint")),
        });
    }
    out
}

/// Find a malformed XML-ish blob in any string field of the tool input.
fn find_blob(input: &Value) -> Option<String> {
    input
        .as_object()?
        .values()
        .filter_map(|v| v.as_str())
        .find(|s| s.contains("<item>") || s.contains("<parameter name="))
        .map(|s| s.to_string())
}

fn parse_notes(input: &Value) -> GeneratedNote {
    let raw_summary = input.get("summary").and_then(|v| v.as_str()).unwrap_or("");
    let summary = if raw_summary.contains('<') {
        strip_tags(raw_summary)
    } else {
        raw_summary.to_string()
    };

    // Pathological case: the whole structured output collapsed into one XML-ish
    // string. Recover every section from it.
    if let Some(blob) = find_blob(input) {
        let kp_part = blob
            .split("<parameter name=\"decisions\">")
            .next()
            .unwrap_or(&blob);
        // action_items is the last section and contains nested <parameter> tags,
        // so take everything after its marker to the end of the blob.
        let action_part = blob
            .split("<parameter name=\"action_items\">")
            .nth(1)
            .unwrap_or("")
            .to_string();
        return GeneratedNote {
            summary,
            key_points: extract_items(kp_part),
            decisions: extract_items(&section(&blob, "decisions")),
            open_questions: extract_items(&section(&blob, "open_questions")),
            action_items: parse_action_blob(&action_part),
            model: String::new(),
        };
    }

    let action_items = match input.get("action_items") {
        Some(Value::Array(a)) => a.iter().filter_map(action_from_obj).collect(),
        Some(Value::String(s)) => parse_action_blob(s),
        _ => vec![],
    };
    GeneratedNote {
        summary,
        key_points: list_field(input, "key_points"),
        decisions: list_field(input, "decisions"),
        open_questions: list_field(input, "open_questions"),
        action_items,
        model: String::new(),
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ActionItem {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(rename = "dueHint", alias = "due_hint")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_hint: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedNote {
    pub summary: String,
    // Serialized to the frontend as camelCase; deserialized from the tool's
    // snake_case output via the aliases.
    #[serde(alias = "key_points")]
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    #[serde(alias = "action_items")]
    pub action_items: Vec<ActionItem>,
    #[serde(default, alias = "open_questions")]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub model: String,
}

/// Where the two note passes run. Same prompts and output schema either way;
/// only the transport differs (Sarvam OpenAI-style forced tool call vs Ollama's
/// JSON-schema structured output, which local models follow reliably).
enum Backend {
    Sarvam { key: String, model: String },
    Ollama { model: String },
}

impl Backend {
    fn model(&self) -> String {
        match self {
            Backend::Sarvam { model, .. } => model.clone(),
            Backend::Ollama { model } => format!("{model} (local)"),
        }
    }
}

fn sarvam_backend(model: Option<String>) -> Result<Backend, String> {
    let key = keychain::get("sarvam_api_key")
        .map_err(|e| e.to_string())?
        .filter(|s| !s.is_empty())
        .ok_or("No Sarvam API key. Add it in Settings → API keys, or switch processing to Local.")?;
    // Guard against a stale stored model id (e.g. a legacy gpt-* value from
    // the OpenAI era): only Sarvam chat models are valid against this endpoint.
    let model = match model {
        Some(m) if m.starts_with("sarvam") => m,
        _ => DEFAULT_MODEL.to_string(),
    };
    Ok(Backend::Sarvam { key, model })
}

/// NoteGenerator command. `engine` = "local" (default, Ollama) or "cloud"
/// (Sarvam). `model` is the Sarvam model for cloud; local uses the model
/// chosen in Settings (or the RAM-based recommendation). With
/// `cloud_fallback`, a local failure retries on Sarvam when a key exists.
#[tauri::command]
pub async fn generate_notes(
    app: tauri::AppHandle,
    transcript: String,
    scratch: String,
    model: Option<String>,
    depth: Option<String>,
    engine: Option<String>,
    cloud_fallback: Option<bool>,
) -> Result<GeneratedNote, String> {
    if crate::local::is_cloud(engine.as_deref()) {
        return run_passes(&sarvam_backend(model)?, &transcript, &scratch, depth.as_deref()).await;
    }
    let local = Backend::Ollama {
        model: crate::local::llm_choice(&app),
    };
    match run_passes(&local, &transcript, &scratch, depth.as_deref()).await {
        Ok(n) => Ok(n),
        Err(e) if cloud_fallback == Some(true) && crate::local::sarvam_key().is_some() => {
            tracing::warn!("local notes failed, falling back to cloud: {e}");
            run_passes(&sarvam_backend(model)?, &transcript, &scratch, depth.as_deref()).await
        }
        Err(e) => Err(e),
    }
}

/// Local models proofread at roughly 40-90 tok/s, so rewriting a long
/// transcript would take many minutes. Above this size the local path
/// summarizes the raw transcript directly (pass 2 only).
const LOCAL_CLEAN_MAX_CHARS: usize = 12_000;

async fn run_passes(
    backend: &Backend,
    transcript: &str,
    scratch: &str,
    depth: Option<&str>,
) -> Result<GeneratedNote, String> {
    let client = reqwest::Client::new();

    // Pass 1 — proofread the transcript before summarizing. Best effort: any
    // failure falls back to the raw transcript so notes still generate.
    let transcript = transcript.trim().to_string();
    let num_ctx = ollama_ctx(transcript.len() + scratch.len());
    let skip_clean =
        matches!(backend, Backend::Ollama { .. }) && transcript.len() > LOCAL_CLEAN_MAX_CHARS;
    let cleaned = if transcript.is_empty() || skip_clean {
        String::new()
    } else {
        clean_transcript(&client, backend, &transcript, num_ctx)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("transcript cleanup failed, using raw: {e}");
                transcript.clone()
            })
    };
    let effective = if cleaned.trim().is_empty() { &transcript } else { &cleaned };

    // Pass 2 — fold the cleaned transcript + scratch into structured notes.
    let system_prompt = if depth == Some("detailed") {
        DETAILED_PROMPT
    } else {
        CONCISE_PROMPT
    };
    let user_prompt = format!(
        "TRANSCRIPT:\n{}\n\nSCRATCH NOTES (high priority):\n{}",
        if effective.trim().is_empty() { "(none)" } else { effective.trim() },
        if scratch.trim().is_empty() { "(none)" } else { scratch.trim() },
    );

    let input = match backend {
        Backend::Sarvam { key, model } => {
            notes_sarvam(&client, key, model, system_prompt, &user_prompt).await?
        }
        Backend::Ollama { model } => {
            notes_ollama(&client, model, system_prompt, &user_prompt, num_ctx).await?
        }
    };

    let mut note = parse_notes(&input);
    for item in &mut note.action_items {
        item.assignee = clean_field(item.assignee.take());
        item.due_hint = clean_field(item.due_hint.take());
    }
    note.model = backend.model();
    Ok(note)
}

/// JSON schema of the emit_notes arguments (shared by both backends).
fn notes_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": { "type": "string", "description": "Sharp 1-2 sentence (~40 words) summary: the gist of the meeting and its outcome, nothing more." },
            "key_points": { "type": "array", "items": { "type": "string" }, "description": "Only the distinct facts/numbers/context a reader must keep. Usually 3-6." },
            "decisions": { "type": "array", "items": { "type": "string" }, "description": "Firm decisions actually reached." },
            "open_questions": { "type": "array", "items": { "type": "string" }, "description": "Real unresolved questions. Often none." },
            "action_items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "assignee": { "type": "string", "description": "First name of the person responsible (e.g. 'Khush'), inferred from the transcript whenever it is reasonably clear who owns or was asked to do the task. Omit only if no owner can be identified." },
                        "due_hint": { "type": "string", "description": "e.g. 'Fri', 'next week', if mentioned." }
                    },
                    "required": ["text"]
                }
            }
        },
        "required": ["summary", "key_points", "decisions", "open_questions", "action_items"]
    })
}

async fn notes_sarvam(
    client: &reqwest::Client,
    key: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<Value, String> {
    let tool = json!({
        "type": "function",
        "function": {
            "name": "emit_notes",
            "description": "Return the cleaned, structured meeting notes.",
            "parameters": notes_schema()
        }
    });

    let body = json!({
        "model": model,
        "temperature": 0.3,
        "tools": [tool],
        "tool_choice": { "type": "function", "function": { "name": "emit_notes" } },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ]
    });

    let resp = client
        .post(API_URL)
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("request failed: {e}"))?;

    let status = resp.status();
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("bad response: {e}"))?;
    if !status.is_success() {
        let msg = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown error");
        return Err(format!("Sarvam API {status}: {msg}"));
    }

    // The forced function call returns its arguments as a JSON string.
    let args = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("tool_calls"))
        .and_then(|t| t.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("function"))
        .and_then(|f| f.get("arguments"))
        .and_then(|a| a.as_str())
        .ok_or("no tool call in response")?;
    serde_json::from_str(args).map_err(|e| format!("bad tool arguments: {e}"))
}

/// Context window for one meeting's local calls, from the transcript size.
/// Both passes use the SAME value: Ollama reloads the model whenever num_ctx
/// changes, which for an 18 GB model costs tens of seconds. Bucketed, and
/// sized for Devanagari (about 1 token per 1-2 chars) plus prompt + answer.
fn ollama_ctx(transcript_chars: usize) -> u64 {
    let need = transcript_chars as u64 + 5_000;
    [8_192u64, 16_384, 32_768]
        .into_iter()
        .find(|b| *b >= need)
        .unwrap_or(40_960)
}

/// One Ollama /api/chat call (non-streaming, thinking off). `format` = a JSON
/// schema for structured output, or None for plain text.
async fn ollama_chat(
    client: &reqwest::Client,
    model: &str,
    system: &str,
    user: &str,
    format: Option<Value>,
    temperature: f32,
    num_ctx: u64,
) -> Result<String, String> {
    // Some Ollama builds ignore `think: false` for Qwen3 and put the
    // reasoning into a plain-text answer; Qwen3's own "/no_think" switch
    // stops that. Not with a JSON `format`: the grammar already forbids
    // reasoning, and the two together make Qwen3 emit empty fields.
    let user = if model.starts_with("qwen3") && format.is_none() {
        format!("{user}\n\n/no_think")
    } else {
        user.to_string()
    };
    let mut options = json!({ "temperature": temperature });
    // Changing num_ctx makes Ollama reload the model (tens of seconds for a
    // big one). Reuse the loaded context when it is already large enough.
    match loaded_ctx(client, model).await {
        Some(c) if c >= num_ctx => {}
        _ => options["num_ctx"] = json!(num_ctx),
    }
    let mut body = json!({
        "model": model,
        "stream": false,
        "think": false,
        "keep_alive": "10m",
        "options": options,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user }
        ]
    });
    if let Some(f) = format {
        body["format"] = f;
    }
    let resp = client
        .post(format!("{}/api/chat", crate::local::OLLAMA_URL))
        .json(&body)
        .send()
        .await
        .map_err(|_| crate::local::LocalError::OllamaDown.to_string())?;
    let status = resp.status();
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("bad Ollama response: {e}"))?;
    if !status.is_success() {
        let msg = v.get("error").and_then(|e| e.as_str()).unwrap_or("unknown error");
        if msg.contains("not found") {
            return Err(format!(
                "The local notes model {model} is not downloaded. Download it in Settings → Processing."
            ));
        }
        return Err(format!("Ollama {status}: {msg}"));
    }
    Ok(v.get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

async fn notes_ollama(
    client: &reqwest::Client,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    num_ctx: u64,
) -> Result<Value, String> {
    let out = ollama_chat(
        client,
        model,
        system_prompt,
        user_prompt,
        Some(notes_schema()),
        0.3,
        num_ctx,
    )
    .await?;
    let first: Option<Value> = serde_json::from_str(json_object(&out)).ok();
    if let Some(v) = first.filter(|v| !notes_empty(v)) {
        return Ok(v);
    }
    // Grammar-constrained decoding occasionally collapses to all-empty fields
    // on long, messy transcripts (seen with Qwen3 30B-A3B on a 10k-char
    // Hinglish call). Retry once unconstrained, asking for the same JSON.
    tracing::warn!("local notes came back empty; retrying without the JSON grammar");
    let schema = notes_schema().to_string();
    let retry_user = format!(
        "{user_prompt}\n\nReturn ONLY one JSON object (no prose, no code fences) matching this JSON schema:\n{schema}"
    );
    let out = ollama_chat(client, model, system_prompt, &retry_user, None, 0.3, num_ctx).await?;
    serde_json::from_str(json_object(&out)).map_err(|e| format!("bad local notes JSON: {e}"))
}

/// True when the model returned the schema with nothing in it.
fn notes_empty(v: &Value) -> bool {
    let s = v.get("summary").and_then(|s| s.as_str()).unwrap_or("").trim().is_empty();
    let lists = ["key_points", "decisions", "action_items"].iter().all(|k| {
        v.get(*k)
            .and_then(|a| a.as_array())
            .map(|a| a.is_empty())
            .unwrap_or(true)
    });
    s && lists
}

/// Context length of `model` if Ollama already has it loaded.
async fn loaded_ctx(client: &reqwest::Client, model: &str) -> Option<u64> {
    let v: Value = client
        .get(format!("{}/api/ps", crate::local::OLLAMA_URL))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    v.get("models")?
        .as_array()?
        .iter()
        .find(|m| m.get("name").and_then(|n| n.as_str()) == Some(model))?
        .get("context_length")?
        .as_u64()
}

/// Drop a leading <think>…</think> block if a reasoning model emits one anyway.
fn strip_think(s: &str) -> &str {
    match s.find("</think>") {
        Some(i) => s[i + 8..].trim(),
        None => s.trim(),
    }
}

/// The JSON object in a local answer, tolerating stray text around it.
fn json_object(s: &str) -> &str {
    let s = strip_think(s);
    match (s.find('{'), s.rfind('}')) {
        (Some(a), Some(b)) if b > a => &s[a..=b],
        _ => s,
    }
}

/// Pass 1 — ask the model to proofread the raw transcript. Returns the cleaned
/// text (same language, no summary). Errors propagate so the caller can fall
/// back to the raw transcript.
async fn clean_transcript(
    client: &reqwest::Client,
    backend: &Backend,
    transcript: &str,
    num_ctx: u64,
) -> Result<String, String> {
    let (key, model) = match backend {
        Backend::Ollama { model } => {
            let out =
                ollama_chat(client, model, CLEAN_PROMPT, transcript, None, 0.2, num_ctx).await?;
            return Ok(strip_think(&out).to_string());
        }
        Backend::Sarvam { key, model } => (key, model),
    };
    let body = json!({
        "model": model,
        "temperature": 0.2,
        "max_tokens": 16000,
        "reasoning_effort": "low",
        "messages": [
            { "role": "system", "content": CLEAN_PROMPT },
            { "role": "user", "content": transcript }
        ]
    });
    let resp = client
        .post(API_URL)
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("request failed: {e}"))?;
    let status = resp.status();
    let v: Value = resp.json().await.map_err(|e| format!("bad response: {e}"))?;
    if !status.is_success() {
        let msg = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("unknown error");
        return Err(format!("Sarvam API {status}: {msg}"));
    }
    Ok(v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recovers_xmlish_blob() {
        let blob = "\n<item>KP one</item>\n<item>KP two</item>\n</key_points>\n<parameter name=\"decisions\">\n<item>Decision A</item>\n</decisions>\n<parameter name=\"open_questions\">\n<item>Question Z?</item>\n</questions>\n<parameter name=\"action_items\">\n<item>\n<parameter name=\"text\">Do the thing</item>";
        let input = json!({"summary":"A short summary.","key_points":blob,"decisions":[],"open_questions":[],"action_items":[]});
        let n = parse_notes(&input);
        assert_eq!(n.summary, "A short summary.");
        assert_eq!(n.key_points, vec!["KP one", "KP two"]);
        assert_eq!(n.decisions, vec!["Decision A"]);
        assert_eq!(n.open_questions, vec!["Question Z?"]);
        assert_eq!(n.action_items.len(), 1);
        assert!(n.action_items[0].text.contains("Do the thing"));
    }

    #[test]
    fn parses_normal_json() {
        let input = json!({"summary":"S","key_points":["a","b"],"decisions":["d"],"open_questions":[],"action_items":[{"text":"t","assignee":"X"}]});
        let n = parse_notes(&input);
        assert_eq!(n.key_points, vec!["a", "b"]);
        assert_eq!(n.action_items.len(), 1);
        assert_eq!(n.action_items[0].text, "t");
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("X"));
    }

    #[test]
    fn strips_think_block() {
        assert_eq!(strip_think("<think>x</think>\n{\"a\":1}"), "{\"a\":1}");
        assert_eq!(strip_think(" {\"a\":1} "), "{\"a\":1}");
    }

    #[test]
    fn finds_json_object() {
        assert_eq!(json_object("Okay, let me think.\n{\"a\":1}\nDone"), "{\"a\":1}");
    }

    #[test]
    fn ctx_is_clamped() {
        assert_eq!(ollama_ctx(0), 8_192);
        assert_eq!(ollama_ctx(5_000), 16_384);
        assert_eq!(ollama_ctx(1_000_000), 40_960);
    }

    // Local notes eval against a running Ollama. Never touches live data.
    //   GLYPH_EVAL_TRANSCRIPT=file.txt GLYPH_EVAL_LLM=qwen3:30b-a3b \
    //   cargo test --release local_notes_eval -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn local_notes_eval() {
        let path = std::env::var("GLYPH_EVAL_TRANSCRIPT").expect("GLYPH_EVAL_TRANSCRIPT");
        let model = std::env::var("GLYPH_EVAL_LLM").unwrap_or_else(|_| "qwen3:8b".into());
        let transcript = std::fs::read_to_string(&path).expect("read transcript");
        let backend = Backend::Ollama { model: model.clone() };
        if std::env::var("GLYPH_EVAL_CLEAN").is_ok() {
            let t = std::time::Instant::now();
            let c = clean_transcript(&reqwest::Client::new(), &backend, &transcript, ollama_ctx(transcript.len()))
                .await
                .expect("clean");
            eprintln!("CLEAN wall={:.1}s\n{c}", t.elapsed().as_secs_f64());
        }
        let t = std::time::Instant::now();
        let n = run_passes(&backend, &transcript, "", None).await.expect("notes");
        eprintln!(
            "NOTES model={model} chars={} wall={:.1}s\n{}",
            transcript.len(),
            t.elapsed().as_secs_f64(),
            serde_json::to_string_pretty(&n).unwrap_or_default()
        );
        assert!(!n.summary.is_empty());
    }
}
