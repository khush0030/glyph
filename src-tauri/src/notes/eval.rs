//! Repeatable notes-quality eval. Runs the OLD pipeline (legacy prompts, raw
//! transcript, one-shot proofread, English-only notes) and the NEW pipeline on
//! real transcripts through local Ollama (free), and writes before/after notes
//! side by side with simple metrics.
//!
//! Run (needs Ollama at 127.0.0.1:11434):
//!   GLYPH_EVAL_DIR=/path/to/meetings GLYPH_EVAL_OUT=/path/to/out \
//!   GLYPH_EVAL_ONLY=idA,idB GLYPH_EVAL_MODEL=qwen3:30b-a3b \
//!   cargo test --release eval_notes_quality -- --ignored --nocapture
//! Each meeting dir holds transcript.txt (the app's export format is fine)
//! and optionally scratch.txt. GLYPH_EVAL_PROOFREAD=0 skips pass 1 in both.

use std::path::Path;
use std::time::Instant;

use serde_json::json;

use super::llm::{ChatBackend, ChatRequest, OllamaNative};
use super::pipeline::{self, parse_json_reply, strip_wrappers, Options};
use super::prompt::{self, notes_schema};
use super::{parse_notes, GeneratedNote, NotesError};
use crate::transcript;

// Verbatim copies of the prompts on main before this branch.
pub const LEGACY_CLEAN_PROMPT: &str = "You are a meticulous transcript proofreader. You receive a raw speech-to-text transcript of a meeting — it may be Hindi, English, or Hinglish, with recognition errors, missing punctuation, filler words, false starts, and repeated phrases.

Return a corrected transcript:
- Fix transcription/spelling errors, punctuation, and obviously wrong words using context.
- Remove filler ('um', 'uh', 'haan haan'), false starts, and verbatim repetitions.
- Join broken fragments so each line reads cleanly.
- Keep the SAME language that was spoken on every line — do NOT translate.
- Do NOT summarize, add, reorder, or drop any information or speaker intent.

Output ONLY the corrected transcript text — no commentary, no labels.";

pub const LEGACY_CONCISE_PROMPT: &str = "You convert a meeting transcript into tight, structured notes by calling the emit_notes tool. The full transcript is saved separately — your job is the sharp signal, not a recap. A reader skims this in 30 seconds and knows what happened and what to do.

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


/// The pre-branch pipeline: one-shot proofread of the raw transcript, then the
/// legacy concise prompt.
async fn legacy<B: ChatBackend>(
    b: &B,
    transcript: &str,
    scratch: &str,
    proofread: bool,
) -> Result<GeneratedNote, NotesError> {
    let raw: String = transcript
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.ends_with("— transcript"))
        .collect::<Vec<_>>()
        .join("\n");
    let effective = if proofread {
        let req = ChatRequest {
            system: LEGACY_CLEAN_PROMPT,
            user: &raw,
            schema: None,
            temperature: 0.2,
            max_tokens: 16_000,
        };
        match b.chat(&req).await {
            Ok(t) if !strip_wrappers(&t).is_empty() => strip_wrappers(&t),
            _ => raw.clone(),
        }
    } else {
        raw.clone()
    };
    let user = format!(
        "TRANSCRIPT:\n{}\n\nSCRATCH NOTES (high priority):\n{}",
        effective.trim(),
        if scratch.trim().is_empty() { "(none)" } else { scratch.trim() }
    );
    let schema = notes_schema();
    let req = ChatRequest {
        system: LEGACY_CONCISE_PROMPT,
        user: &user,
        schema: Some(&schema),
        temperature: 0.3,
        max_tokens: 2_500,
    };
    let v = parse_json_reply(&b.chat(&req).await?).map_err(NotesError::Invalid)?;
    let mut n = parse_notes(&v);
    n.model = format!("{} (legacy prompt)", b.model());
    Ok(n)
}

pub fn render(title: &str, n: &GeneratedNote, scratch: &str) -> String {
    let mut s = format!("# {title}\n\n## Summary\n\n{}\n", n.summary);
    let mut list = |h: &str, items: &[String]| {
        if !items.is_empty() {
            s.push_str(&format!("\n## {h}\n\n"));
            for i in items {
                s.push_str(&format!("- {i}\n"));
            }
        }
    };
    list("Key points", &n.key_points);
    list("Decisions", &n.decisions);
    list("Open questions", &n.open_questions);
    if !n.action_items.is_empty() {
        s.push_str("\n## Action items\n\n");
        for a in &n.action_items {
            s.push_str(&format!("- [ ] {}", a.text));
            if let Some(w) = &a.assignee {
                s.push_str(&format!(" — **{w}**"));
            }
            if let Some(d) = &a.due_hint {
                s.push_str(&format!(" _(due {d})_"));
            }
            s.push('\n');
        }
    }
    if !scratch.trim().is_empty() {
        s.push_str(&format!("\n## Your notes\n\n{}\n", scratch.trim()));
    }
    s.push_str(&format!("\n---\n_{}_\n", n.model));
    s
}

fn metrics(n: &GeneratedNote, scratch: &str, secs: f32) -> serde_json::Value {
    let all = format!(
        "{}\n{}\n{}\n{}",
        n.summary,
        n.key_points.join("\n"),
        n.decisions.join("\n"),
        n.action_items
            .iter()
            .map(|a| a.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    );
    json!({
        "seconds": secs,
        "notes_language": format!("{:?}", prompt::detect_language(&all)),
        "summary_words": n.summary.split_whitespace().count(),
        "key_points": n.key_points.len(),
        "decisions": n.decisions.len(),
        "open_questions": n.open_questions.len(),
        "action_items": n.action_items.len(),
        "with_owner": n.action_items.iter().filter(|a| a.assignee.is_some()).count(),
        "with_due": n.action_items.iter().filter(|a| a.due_hint.is_some()).count(),
        "scratch_missing": pipeline::missing_scratch(&all, scratch),
    })
}

#[tokio::test]
#[ignore]
async fn eval_notes_quality() {
    let dir = std::env::var("GLYPH_EVAL_DIR").expect("set GLYPH_EVAL_DIR");
    let out = std::env::var("GLYPH_EVAL_OUT").expect("set GLYPH_EVAL_OUT");
    let model = std::env::var("GLYPH_EVAL_MODEL").unwrap_or_else(|_| "qwen3:30b-a3b".into());
    let only: Vec<String> = std::env::var("GLYPH_EVAL_ONLY")
        .map(|s| s.split(',').map(String::from).collect())
        .unwrap_or_default();
    let proofread = std::env::var("GLYPH_EVAL_PROOFREAD")
        .map(|v| v != "0")
        .unwrap_or(true);
    let backend = OllamaNative::local(&model);

    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .expect("read eval dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("transcript.txt").exists())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|id| only.is_empty() || only.contains(id))
        .collect();
    ids.sort();
    for id in ids {
        let src = Path::new(&dir).join(&id);
        let transcript = std::fs::read_to_string(src.join("transcript.txt")).unwrap_or_default();
        let scratch = std::fs::read_to_string(src.join("scratch.txt")).unwrap_or_default();
        let title = transcript
            .lines()
            .next()
            .unwrap_or(&id)
            .trim_end_matches(" — transcript")
            .to_string();
        let dst = Path::new(&out).join(&id);
        std::fs::create_dir_all(&dst).expect("mkdir out");

        let cleaned = transcript::clean_text(&transcript);
        let raw_lines = transcript.lines().filter(|l| l.starts_with('[')).count();
        std::fs::write(dst.join("transcript.cleaned.txt"), &cleaned).expect("write");

        let t = Instant::now();
        let before = legacy(&backend, &transcript, &scratch, proofread).await;
        let tb = t.elapsed().as_secs_f32();
        let t = Instant::now();
        let opts = Options {
            detailed: false,
            skip_proofread: !proofread,
        };
        let after = pipeline::generate(&backend, &transcript, &scratch, opts).await;
        let ta = t.elapsed().as_secs_f32();

        let mut report = json!({ "id": id, "raw_lines": raw_lines, "clean_lines": cleaned.lines().count() });
        match &before {
            Ok(n) => {
                std::fs::write(dst.join("before.md"), render(&title, n, &scratch)).expect("write");
                report["before"] = metrics(n, &scratch, tb);
            }
            Err(e) => report["before"] = json!({ "error": e.to_string() }),
        }
        match &after {
            Ok(n) => {
                std::fs::write(dst.join("after.md"), render(&title, n, &scratch)).expect("write");
                report["after"] = metrics(n, &scratch, ta);
            }
            Err(e) => report["after"] = json!({ "error": e.to_string() }),
        }
        let pretty = serde_json::to_string_pretty(&report).unwrap_or_default();
        eprintln!("{pretty}");
        std::fs::write(dst.join("metrics.json"), pretty).expect("write");
    }
}
