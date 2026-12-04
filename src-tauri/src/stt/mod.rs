//! Cloud Transcriber — Sarvam AI batch speech-to-text (saaras:v3).
//!
//! Transcribe-after-stop, same shape as the local Whisper path: the finished
//! 16 kHz mono WAV is uploaded as a one-file batch job, polled to completion,
//! and the output JSON is mapped to `Seg`s. Batch (not the 30 s sync endpoint)
//! because meetings run long (up to 2 h/file) and only batch offers speaker
//! diarization. Language stays `unknown` (auto) unless the user forces one;
//! mode = transcribe, so nothing is translated (CLAUDE.md rule #2).
//!
//! Flow: POST job/v1 → POST upload-files (presigned PUT) → POST start →
//! GET status until Completed → POST download-files → GET output JSON.

use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::events;
use crate::whisper::Seg;

const BASE: &str = "https://api.sarvam.ai";
const MODEL: &str = "saaras:v3";
const POLL_EVERY: Duration = Duration::from_secs(3);
const POLL_TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// Map the app's language setting ("hi" / "en" / None=auto) to Sarvam BCP-47.
fn language_code(lang: Option<&str>) -> &'static str {
    match lang {
        Some("hi") => "hi-IN",
        Some("en") => "en-IN",
        _ => "unknown",
    }
}

fn status(app: Option<&AppHandle>, state: &str) {
    let Some(app) = app else { return };
    let _ = app.emit(events::RECORDING_STATUS, json!({ "state": state }));
}

async fn api_error(resp: reqwest::Response, what: &str) -> String {
    let code = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message").or(Some(e)))
                .or_else(|| v.get("detail"))
                .map(|m| m.to_string())
        })
        .unwrap_or(body);
    format!("Sarvam {what} {code}: {msg}")
}

/// Transcribe one WAV on Sarvam and return ENGLISH segments, keeping the words
/// as spoken in `original_text` (transcripts are always shown in English; owner
/// decision, Dec 2026). Two batch jobs run concurrently on the same audio:
/// `mode = translate` (speech → English, diarized) and `mode = transcribe`
/// (as spoken). Each English segment gets the spoken text that overlaps it in
/// time. If only the transcribe job fails, English is returned without
/// originals; if the translate job fails, the spoken transcript is returned.
pub async fn transcribe_wav(
    app: Option<&AppHandle>,
    api_key: &str,
    wav_path: &str,
    language: Option<&str>,
) -> Result<Vec<Seg>, String> {
    let (en, spoken) = futures_util::join!(
        run_job(app, api_key, wav_path, language, "translate"),
        run_job(app, api_key, wav_path, language, "transcribe"),
    );
    match (en, spoken) {
        (Ok(en), Ok(sp)) => Ok(attach_originals(
            segments_from_output(&en),
            &segments_from_output(&sp),
        )),
        (Ok(en), Err(e)) => {
            tracing::warn!("Sarvam transcribe job failed, English only: {e}");
            Ok(segments_from_output(&en))
        }
        (Err(e), Ok(sp)) => {
            tracing::warn!("Sarvam translate job failed, keeping the spoken transcript: {e}");
            Ok(segments_from_output(&sp))
        }
        (Err(e), Err(_)) => Err(e),
    }
}

/// Strip a "Speaker N: " prefix added by `segments_from_output`.
fn body(text: &str) -> &str {
    match text.split_once(": ") {
        Some((head, rest)) if head.starts_with("Speaker ") => rest,
        _ => text,
    }
}

/// Give each English segment the spoken text whose time span overlaps it most
/// (by midpoint). Identical text (already-English speech) is not duplicated.
pub(crate) fn attach_originals(mut en: Vec<Seg>, spoken: &[Seg]) -> Vec<Seg> {
    for e in &mut en {
        let parts: Vec<&str> = spoken
            .iter()
            .filter(|s| {
                let mid = (s.start_ms + s.end_ms) / 2;
                mid >= e.start_ms && mid < e.end_ms.max(e.start_ms + 1)
            })
            .map(|s| body(&s.text))
            .collect();
        let orig = parts.join(" ").trim().to_string();
        if !orig.is_empty() && orig != body(&e.text).trim() {
            e.original_text = Some(orig);
        }
    }
    en
}

/// Run one Sarvam batch STT job (`mode` = "transcribe" | "translate") and
/// return its output JSON. Emits recording://status along the way.
async fn run_job(
    app: Option<&AppHandle>,
    api_key: &str,
    wav_path: &str,
    language: Option<&str>,
    mode: &str,
) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    let auth = |r: reqwest::RequestBuilder| r.header("api-subscription-key", api_key);

    // 1. Create the job.
    status(app, "uploading");
    let body = json!({
        "job_parameters": {
            "model": MODEL,
            "mode": mode,
            "language_code": language_code(language),
            "with_timestamps": true,
            "with_diarization": true,
        }
    });
    let resp = auth(client.post(format!("{BASE}/speech-to-text/job/v1")))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Sarvam create job: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "create job").await);
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    let job_id = v
        .get("job_id")
        .and_then(|j| j.as_str())
        .ok_or("Sarvam create job: no job_id")?
        .to_string();

    // 2. Presigned upload URL → PUT the WAV (Azure block blob).
    let file_name = "0.wav";
    let resp = auth(client.post(format!("{BASE}/speech-to-text/job/v1/upload-files")))
        .json(&json!({ "job_id": job_id, "files": [file_name] }))
        .send()
        .await
        .map_err(|e| format!("Sarvam upload-files: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "upload-files").await);
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    let upload_url = v
        .get("upload_urls")
        .and_then(|u| u.get(file_name))
        .and_then(|u| u.get("file_url"))
        .and_then(|u| u.as_str())
        .ok_or("Sarvam upload-files: no upload url")?
        .to_string();
    let bytes = tokio::fs::read(wav_path)
        .await
        .map_err(|e| format!("read wav: {e}"))?;
    let resp = client
        .put(&upload_url)
        .header("x-ms-blob-type", "BlockBlob")
        .header("Content-Type", "audio/wav")
        .body(bytes)
        .send()
        .await
        .map_err(|e| format!("Sarvam upload: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "upload").await);
    }

    // 3. Start.
    let resp = auth(client.post(format!("{BASE}/speech-to-text/job/v1/{job_id}/start")))
        .send()
        .await
        .map_err(|e| format!("Sarvam start: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "start").await);
    }

    // 4. Poll.
    status(app, "transcribing");
    let started = std::time::Instant::now();
    let output_file = loop {
        tokio::time::sleep(POLL_EVERY).await;
        let resp = auth(client.get(format!("{BASE}/speech-to-text/job/v1/{job_id}/status")))
            .send()
            .await
            .map_err(|e| format!("Sarvam status: {e}"))?;
        if !resp.status().is_success() {
            return Err(api_error(resp, "status").await);
        }
        let v: Value = resp.json().await.map_err(|e| e.to_string())?;
        let state = v.get("job_state").and_then(|s| s.as_str()).unwrap_or("");
        tracing::info!("sarvam job {job_id}: {state}");
        match state {
            "Completed" | "PartiallyCompleted" => {
                let out = v
                    .get("job_details")
                    .and_then(|d| d.as_array())
                    .and_then(|d| d.first())
                    .and_then(|d| d.get("outputs"))
                    .and_then(|o| o.as_array())
                    .and_then(|o| o.first())
                    .and_then(|o| o.get("file_name"))
                    .and_then(|f| f.as_str())
                    .map(String::from);
                match out {
                    Some(f) => break f,
                    None => {
                        let err = v
                            .get("job_details")
                            .and_then(|d| d.as_array())
                            .and_then(|d| d.first())
                            .and_then(|d| d.get("error_message"))
                            .and_then(|e| e.as_str())
                            .unwrap_or("no output file");
                        return Err(format!("Sarvam transcription failed: {err}"));
                    }
                }
            }
            "Failed" => {
                let err = v
                    .get("error_message")
                    .and_then(|e| e.as_str())
                    .unwrap_or("unknown error");
                return Err(format!("Sarvam job failed: {err}"));
            }
            _ => {}
        }
        if started.elapsed() > POLL_TIMEOUT {
            return Err("Sarvam job timed out".into());
        }
    };

    // 5. Download the output JSON.
    let resp = auth(client.post(format!("{BASE}/speech-to-text/job/v1/download-files")))
        .json(&json!({ "job_id": job_id, "files": [output_file] }))
        .send()
        .await
        .map_err(|e| format!("Sarvam download-files: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "download-files").await);
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    let dl_url = v
        .get("download_urls")
        .and_then(|u| u.get(&output_file))
        .and_then(|u| u.get("file_url"))
        .and_then(|u| u.as_str())
        .ok_or("Sarvam download-files: no download url")?
        .to_string();
    let resp = client
        .get(&dl_url)
        .send()
        .await
        .map_err(|e| format!("Sarvam download: {e}"))?;
    if !resp.status().is_success() {
        return Err(api_error(resp, "download").await);
    }
    let out: Value = resp.json().await.map_err(|e| format!("bad output json: {e}"))?;
    Ok(out)
}

/// Map Sarvam's output JSON to segments. Prefers diarized entries (speaker-
/// labelled when >1 speaker), then chunk timestamps, then the whole transcript.
fn segments_from_output(out: &Value) -> Vec<Seg> {
    let lang = out
        .get("language_code")
        .and_then(|l| l.as_str())
        .map(|l| l.split('-').next().unwrap_or(l).to_string())
        .filter(|l| l != "unknown")
        .unwrap_or_default();

    if let Some(entries) = out
        .get("diarized_transcript")
        .and_then(|d| d.get("entries"))
        .and_then(|e| e.as_array())
    {
        let speakers: std::collections::BTreeSet<&str> = entries
            .iter()
            .filter_map(|e| e.get("speaker_id").and_then(|s| s.as_str()))
            .collect();
        let label = speakers.len() > 1;
        let segs: Vec<Seg> = entries
            .iter()
            .filter_map(|e| {
                let text = e.get("transcript")?.as_str()?.trim();
                if !text.chars().any(|c| c.is_alphanumeric()) {
                    return None;
                }
                let speaker = e.get("speaker_id").and_then(|s| s.as_str()).unwrap_or("");
                let text = if label && !speaker.is_empty() {
                    format!("{}: {text}", speaker_label(speaker))
                } else {
                    text.to_string()
                };
                Some(Seg {
                    text,
                    lang: lang.clone(),
                    start_ms: secs_ms(e.get("start_time_seconds")),
                    end_ms: secs_ms(e.get("end_time_seconds")),
                    is_final: true,
                    original_text: None,
                })
            })
            .collect();
        if !segs.is_empty() {
            return segs;
        }
    }

    if let Some(ts) = out.get("timestamps") {
        let words = ts.get("words").and_then(|w| w.as_array());
        let starts = ts.get("start_time_seconds").and_then(|w| w.as_array());
        let ends = ts.get("end_time_seconds").and_then(|w| w.as_array());
        if let (Some(words), Some(starts), Some(ends)) = (words, starts, ends) {
            let segs: Vec<Seg> = words
                .iter()
                .enumerate()
                .filter_map(|(i, w)| {
                    let text = w.as_str()?.trim();
                    if !text.chars().any(|c| c.is_alphanumeric()) {
                        return None;
                    }
                    Some(Seg {
                        text: text.to_string(),
                        lang: lang.clone(),
                        start_ms: secs_ms(starts.get(i)),
                        end_ms: secs_ms(ends.get(i)),
                        is_final: true,
                        original_text: None,
                    })
                })
                .collect();
            if !segs.is_empty() {
                return segs;
            }
        }
    }

    let text = out
        .get("transcript")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return vec![];
    }
    vec![Seg {
        text: text.to_string(),
        lang,
        start_ms: 0,
        end_ms: 0,
        is_final: true,
        original_text: None,
    }]
}

fn secs_ms(v: Option<&Value>) -> i64 {
    v.and_then(|s| s.as_f64()).map(|s| (s * 1000.0) as i64).unwrap_or(0)
}

/// "SPEAKER_00" / "speaker_1" / "0" → "Speaker 1".
fn speaker_label(id: &str) -> String {
    let digits: String = id.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.parse::<u32>() {
        Ok(n) => format!("Speaker {}", n + 1),
        Err(_) => id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attaches_spoken_text_by_time() {
        let seg = |t: &str, a: i64, b: i64| Seg {
            text: t.into(),
            lang: String::new(),
            start_ms: a,
            end_ms: b,
            is_final: true,
            original_text: None,
        };
        let en = vec![seg("Speaker 1: Do not add 2 crores", 0, 4000), seg("Okay.", 4000, 5000)];
        let sp = vec![
            seg("Speaker 1: दो करोड़ मत", 0, 2000),
            seg("Speaker 1: जोड़िएगा", 2000, 3900),
            seg("Okay.", 4000, 5000),
        ];
        let out = attach_originals(en, &sp);
        assert_eq!(out[0].original_text.as_deref(), Some("दो करोड़ मत जोड़िएगा"));
        assert_eq!(out[1].original_text, None);
    }

    #[test]
    fn maps_diarized_output() {
        let out = json!({
            "transcript": "hello there kaise ho",
            "language_code": "hi-IN",
            "diarized_transcript": { "entries": [
                { "transcript": "hello there", "start_time_seconds": 0.5, "end_time_seconds": 1.2, "speaker_id": "SPEAKER_00" },
                { "transcript": "kaise ho", "start_time_seconds": 1.5, "end_time_seconds": 2.0, "speaker_id": "SPEAKER_01" }
            ]}
        });
        let s = segments_from_output(&out);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].text, "Speaker 1: hello there");
        assert_eq!(s[0].start_ms, 500);
        assert_eq!(s[1].text, "Speaker 2: kaise ho");
        assert_eq!(s[0].lang, "hi");
    }

    #[test]
    fn single_speaker_unlabelled_and_fallbacks() {
        let out = json!({
            "transcript": "just me",
            "diarized_transcript": { "entries": [
                { "transcript": "just me", "start_time_seconds": 0.0, "end_time_seconds": 1.0, "speaker_id": "SPEAKER_00" }
            ]}
        });
        assert_eq!(segments_from_output(&out)[0].text, "just me");
        let out = json!({ "transcript": "plain", "language_code": "unknown" });
        let s = segments_from_output(&out);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].text, "plain");
        assert_eq!(s[0].lang, "");
    }

    /// Live end-to-end check of cloud mode against the real Sarvam API:
    /// batch STT (translate + transcribe, diarized) → cleanup → notes on
    /// sarvam-105b. Costs a few API calls; run explicitly:
    ///   GLYPH_ENV_FILE=<.env> GLYPH_TEST_WAV=<16 kHz mono wav> \
    ///   cargo test e2e_sarvam -- --ignored --nocapture
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn e2e_sarvam() {
        let key = crate::local::sarvam_key().expect("no Sarvam key");
        // GLYPH_TEST_TRANSCRIPT reuses a saved transcript (notes only, no STT).
        let text = match std::env::var("GLYPH_TEST_TRANSCRIPT") {
            Ok(p) => std::fs::read_to_string(p).expect("read transcript"),
            Err(_) => stt_text(&key).await,
        };
        if let Ok(p) = std::env::var("GLYPH_TEST_SAVE") {
            std::fs::write(p, &text).expect("save transcript");
        }
        let backend = crate::notes::llm::OpenAiCompat::sarvam(key, "sarvam-105b".into());
        let t = std::time::Instant::now();
        // GLYPH_TEST_ROSTER="Rahul Shah,Priya" stands in for calendar attendees.
        let roster: Vec<String> = std::env::var("GLYPH_TEST_ROSTER")
            .map(|r| r.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
            .unwrap_or_default();
        let n = crate::notes::pipeline::generate_with_roster(
            &backend,
            &format!("E2E — transcript\n\n{text}"),
            "",
            crate::notes::pipeline::Options { detailed: false, skip_proofread: false },
            &roster,
            &Default::default(),
        )
        .await
        .expect("Sarvam notes");
        println!("NOTES {:.1}s\n{}", t.elapsed().as_secs_f32(), serde_json::to_string_pretty(&n).unwrap());
        assert!(!n.summary.trim().is_empty(), "empty summary");
    }

    async fn stt_text(key: &str) -> String {
        let wav = std::env::var("GLYPH_TEST_WAV").expect("GLYPH_TEST_WAV");
        let t = std::time::Instant::now();
        let segs = transcribe_wav(None, key, &wav, None).await.expect("Sarvam STT");
        let segs = crate::transcript::clean_segments(segs);
        println!("STT {:.1}s, {} segments", t.elapsed().as_secs_f32(), segs.len());
        assert!(!segs.is_empty(), "no segments");
        let text: String = segs
            .iter()
            .map(|s| {
                println!("  [{}-{}] ({}) {}  | orig: {:?}", s.start_ms, s.end_ms, s.lang, s.text, s.original_text);
                format!("[{}:{:02}–{}:{:02}] ({}) {}\n", s.start_ms / 60000, s.start_ms / 1000 % 60, s.end_ms / 60000, s.end_ms / 1000 % 60, s.lang, s.text)
            })
            .collect();
        text
    }
}
