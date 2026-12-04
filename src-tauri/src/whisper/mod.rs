//! Local Transcriber — whisper.cpp (Metal) via whisper-rs. The default engine.
//! Model: large-v3 by default (see `crate::local::WHISPER_MODELS` for why).
//! Transcribe-after-stop: the recording is saved as a 16 kHz mono WAV, then
//! transcribed when the user stops. No cloud, no API key, no quota. The ggml
//! model is picked by RAM and downloaded once (see `crate::local`).

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::events;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Seg {
    pub text: String,
    pub lang: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub is_final: bool,
    /// The words as spoken when `text` is the English translation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
}

/// Read our 16 kHz mono i16 WAV into the f32 samples whisper expects.
pub(crate) fn read_wav_f32(path: &str) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // Find the "data" chunk; fall back to the standard 44-byte header.
    let data_start = bytes
        .windows(4)
        .position(|w| w == b"data")
        .map(|p| p + 8)
        .unwrap_or(44);
    if bytes.len() <= data_start {
        return Ok(vec![]);
    }
    let pcm = &bytes[data_start..];
    let n = pcm.len() / 2;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let s = i16::from_le_bytes([pcm[i * 2], pcm[i * 2 + 1]]);
        out.push(s as f32 / 32768.0);
    }
    Ok(out)
}

/// Whisper sometimes labels Hindi speech as Urdu and then writes Arabic
/// script; Hinglish is often labelled English and then silently TRANSLATED
/// to English by large-v3-turbo. To keep every line in the language spoken
/// (and Hindi in Devanagari) we detect the language per ~30 s window and pin
/// it: any real Hindi/Urdu probability → "hi", otherwise the top language.
/// This is still auto-detect from the user's point of view (CLAUDE.md #3).
pub(crate) const HINDI_PROB_THRESHOLD: f32 = 0.15;

fn prob(probs: &[f32], code: &str) -> f32 {
    whisper_rs::get_lang_id(code)
        .and_then(|id| probs.get(id as usize).copied())
        .unwrap_or(0.0)
}

/// Pick the decode language for one window from whisper's language probs.
pub(crate) fn choose_lang(top: i32, probs: &[f32]) -> String {
    let hi = prob(probs, "hi") + prob(probs, "ur");
    if hi >= HINDI_PROB_THRESHOLD {
        return "hi".into();
    }
    match whisper_rs::get_lang_str(top) {
        Some("ur") | None => "hi".into(),
        Some(l) => l.to_string(),
    }
}

const SR: usize = 16_000;
const WINDOW_S: usize = 28;
const SEARCH_S: usize = 4;

/// Split the audio into ~28 s windows, cutting at the quietest 20 ms frame
/// near each boundary so words are not sliced in half.
pub(crate) fn split_windows(samples: &[f32]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let frame = SR / 50;
    while start < samples.len() {
        let target = start + WINDOW_S * SR;
        if target + SEARCH_S * SR >= samples.len() {
            out.push((start, samples.len()));
            break;
        }
        let lo = target - SEARCH_S * SR;
        let hi = target + SEARCH_S * SR;
        let mut best = target;
        let mut best_e = f32::MAX;
        let mut i = lo;
        while i + frame <= hi {
            let e: f32 = samples[i..i + frame].iter().map(|x| x * x).sum();
            if e < best_e {
                best_e = e;
                best = i;
            }
            i += frame;
        }
        out.push((start, best));
        start = best;
    }
    out
}

fn rms(s: &[f32]) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
}

/// Run whisper.cpp over the samples (blocking, GPU via Metal).
/// `language` = None for auto-detect per window, or e.g. Some("hi") to force.
/// `progress` receives 0-100 as windows complete.
pub(crate) fn run_whisper(
    model_path: &str,
    samples: &[f32],
    language: Option<&str>,
    translate: bool,
    progress: &dyn Fn(u64),
) -> Result<Vec<Seg>, String> {
    let ctx = WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
        .map_err(|e| format!("load model: {e}"))?;
    let mut state = ctx.create_state().map_err(|e| format!("whisper state: {e}"))?;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);

    let windows = split_windows(samples);
    let total = windows.len().max(1);
    let mut segs: Vec<Seg> = Vec::new();
    for (wi, (a, b)) in windows.into_iter().enumerate() {
        let chunk = &samples[a..b];
        // Skip near-silent or tiny windows: whisper hallucinates on silence.
        if chunk.len() < SR || rms(chunk) < 0.002 {
            progress(((wi + 1) * 100 / total) as u64);
            continue;
        }
        let lang = match language {
            Some(l) => l.to_string(),
            None => {
                state
                    .pcm_to_mel(chunk, threads)
                    .map_err(|e| format!("mel: {e}"))?;
                let (top, probs) = state
                    .lang_detect(0, threads)
                    .map_err(|e| format!("language detect: {e}"))?;
                choose_lang(top, &probs)
            }
        };

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(&lang));
        params.set_translate(translate);
        // Anti-hallucination: no cross-window context (kills repetition loops
        // like "the the the"), temperature fallback, silence skipping.
        params.set_no_context(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_temperature(0.0);
        // Temperature fallback re-decodes a window up to 5x when confidence is
        // low, which on noisy Hindi made the as-spoken pass ~5x slower than the
        // English pass. The originals are a reference copy (repeat loops are
        // dropped below), so only the English pass pays for fallback.
        params.set_temperature_inc(if translate { 0.2 } else { 0.0 });
        params.set_entropy_thold(2.4);
        params.set_logprob_thold(-1.0);
        params.set_no_speech_thold(0.6);
        params.set_n_threads(threads as i32);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);

        state.full(params, chunk).map_err(|e| format!("transcribe: {e}"))?;

        let offset_ms = (a * 1000 / SR) as i64;
        let n = state.full_n_segments().map_err(|e| e.to_string())?;
        for i in 0..n {
            let text = state.full_get_segment_text(i).unwrap_or_default().trim().to_string();
            // Drop empty / punctuation-only noise ("-", "...", etc.).
            if !text.chars().any(|c| c.is_alphanumeric()) {
                continue;
            }
            // Drop immediate repeats — the classic whisper hallucination loop.
            if segs.last().map(|p| p.text == text).unwrap_or(false) {
                continue;
            }
            let t0 = state.full_get_segment_t0(i).unwrap_or(0);
            let t1 = state.full_get_segment_t1(i).unwrap_or(t0);
            segs.push(Seg {
                text,
                lang: lang.clone(),
                start_ms: offset_ms + t0 * 10,
                end_ms: offset_ms + t1 * 10,
                is_final: true,
                original_text: None,
            });
        }
        progress(((wi + 1) * 100 / total) as u64);
    }
    Ok(drop_repetition_runs(segs))
}

/// Remove long runs where the same short line repeats (hallucination on silence):
/// if a line occurs ≥3 times within any 6-segment window, keep only the first.
fn drop_repetition_runs(segs: Vec<Seg>) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::with_capacity(segs.len());
    for s in segs {
        let recent = out.iter().rev().take(6).filter(|p| p.text == s.text).count();
        if recent >= 2 {
            continue;
        }
        out.push(s);
    }
    out
}

/// Transcribe a finished recording WAV → segments. `engine` = "local"
/// (default; whisper.cpp on this Mac) or "cloud" (Sarvam batch STT). The legacy
/// value "private" means local. With `cloud_fallback`, a local failure (e.g. no
/// model and no network to fetch it) retries on Sarvam when a key exists.
#[tauri::command]
pub async fn transcribe_recording(
    app: AppHandle,
    wav_path: String,
    language: Option<String>,
    engine: Option<String>,
    cloud_fallback: Option<bool>,
) -> Result<Vec<Seg>, String> {
    let lang = language.filter(|s| !s.is_empty() && s != "auto");
    let segs = if crate::local::is_cloud(engine.as_deref()) {
        transcribe_cloud(&app, &wav_path, lang.as_deref()).await?
    } else {
        match transcribe_local(&app, &wav_path, lang.clone()).await {
            Ok(s) => s,
            Err(e) if cloud_fallback == Some(true) && crate::local::sarvam_key().is_some() => {
                tracing::warn!("local transcription failed, falling back to cloud: {e}");
                transcribe_cloud(&app, &wav_path, lang.as_deref()).await?
            }
            Err(e) => return Err(e),
        }
    };
    // Same deterministic cleanup on both engines (loops, partial dups,
    // silence hallucinations, speaker renumbering); original_text is kept.
    let segs = crate::transcript::sides::label_from_file(segs, &wav_path);
    let segs = crate::transcript::clean_segments(segs);
    // Google Meet names (from the Glyph Meet extension), after cleanup so
    // speaker numbering isn't redone.
    let segs = crate::transcript::meet::label_from_file(segs, &wav_path);
    // Remembered voices: name speakers heard before (into names.json, never
    // over Meet names) and remember Meet-named ones. Best effort, on device.
    crate::voices::after_transcription(&app, &wav_path, &segs).await;
    let _ = app.emit(
        events::RECORDING_STATUS,
        serde_json::json!({"state":"transcribed","segments":segs.len()}),
    );
    Ok(segs)
}

async fn transcribe_cloud(app: &AppHandle, wav_path: &str, lang: Option<&str>) -> Result<Vec<Seg>, String> {
    let key = crate::local::sarvam_key().ok_or(
        "No Sarvam API key. Add it in Settings → API keys, or switch processing to Local.",
    )?;
    crate::stt::transcribe_wav(Some(app), &key, wav_path, lang).await
}

/// Local path. Transcripts are always shown in English (owner decision, Dec
/// 2026) with the words as spoken kept in `original_text`. Two Whisper passes
/// over the same audio, model loaded once per pass:
///   1. translate task (any language → English) — the transcript text;
///   2. transcribe task (as spoken, Hindi in Devanagari) — the originals,
///      matched to the English lines by time.
/// Whisper's translate task beat "transcribe, then translate with the local
/// LLM" on the user's Hindi calls: clearer English, and ~6x faster (the LLM
/// can only translate the garbled Devanagari it is given).
async fn transcribe_local(app: &AppHandle, wav_path: &str, lang: Option<String>) -> Result<Vec<Seg>, String> {
    let model = crate::local::ensure_whisper_model(app)
        .await
        .map_err(|e| e.to_string())?;
    let model_str = model.to_string_lossy().to_string();
    let _ = app.emit(
        events::RECORDING_STATUS,
        serde_json::json!({"state":"transcribing","pct":0}),
    );
    let app2 = app.clone();
    let wav = wav_path.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let samples = read_wav_f32(&wav)?;
        if samples.is_empty() {
            return Ok::<Vec<Seg>, String>(vec![]);
        }
        // Progress: the English pass is 0-40 %, the as-spoken pass 40-100 %.
        let report = |base: u64, span: u64| {
            let app3 = app2.clone();
            move |pct: u64| {
                let _ = app3.emit(
                    events::RECORDING_STATUS,
                    serde_json::json!({"state":"transcribing","pct": base + pct * span / 100}),
                );
            }
        };
        let english = run_whisper(&model_str, &samples, lang.as_deref(), true, &report(0, 40))?;
        let spoken = match run_whisper(&model_str, &samples, lang.as_deref(), false, &report(40, 60)) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("as-spoken pass failed, English only: {e}");
                return Ok(english);
            }
        };
        Ok(crate::stt::attach_originals(english, &spoken))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    // Runtime smoke test for whisper.cpp + Metal + model load + WAV decode.
    // Uses on-disk fixtures; run explicitly:
    //   cargo test --release whisper_smoke -- --ignored --nocapture
    #[test]
    #[ignore]
    fn whisper_smoke() {
        let home = std::env::var("HOME").unwrap();
        let base = format!("{home}/Library/Application Support/ai.oltaflock.glyph");
        let model = format!("{base}/models/ggml-large-v3-turbo.bin");
        let wav = std::env::var("GLYPH_TEST_WAV")
            .unwrap_or_else(|_| format!("{base}/recordings/rec-1780916564408.wav"));
        let lang = std::env::var("GLYPH_TEST_LANG").ok();
        let samples = read_wav_f32(&wav).expect("read wav");
        eprintln!("samples: {} lang={:?}", samples.len(), lang);
        let segs = run_whisper(&model, &samples, lang.as_deref(), false, &|_| {}).expect("transcribe");
        for s in &segs {
            eprintln!("[{}-{} {}] {}", s.start_ms, s.end_ms, s.lang, s.text);
        }
        assert!(!segs.is_empty(), "expected at least one segment");
    }

    // Per-window language probabilities for one WAV (tunes HINDI_PROB_THRESHOLD).
    //   GLYPH_TEST_WAV=... GLYPH_EVAL_MODELS=model.bin cargo test --release whisper_langprobs -- --ignored --nocapture
    #[test]
    #[ignore]
    fn whisper_langprobs() {
        let wav = std::env::var("GLYPH_TEST_WAV").expect("GLYPH_TEST_WAV");
        let model = std::env::var("GLYPH_EVAL_MODELS").expect("GLYPH_EVAL_MODELS");
        let samples = read_wav_f32(&wav).expect("read wav");
        let ctx = WhisperContext::new_with_params(&model, WhisperContextParameters::default()).expect("ctx");
        let mut st = ctx.create_state().expect("state");
        for (a, b) in split_windows(&samples) {
            st.pcm_to_mel(&samples[a..b], 8).expect("mel");
            let (top, p) = st.lang_detect(0, 8).expect("detect");
            eprintln!(
                "LANG t={}s top={:?} hi={:.2} ur={:.2} en={:.2} -> {}",
                a / SR,
                whisper_rs::get_lang_str(top),
                prob(&p, "hi"),
                prob(&p, "ur"),
                prob(&p, "en"),
                choose_lang(top, &p)
            );
        }
    }

    // Offline eval harness: every WAV in GLYPH_EVAL_DIR x every model path in
    // GLYPH_EVAL_MODELS (comma-separated). Prints the realtime factor and writes
    // <wav>.<model>.txt next to the WAV. Never point it at the live folder.
    //   GLYPH_EVAL_DIR=... GLYPH_EVAL_MODELS=a.bin,b.bin \
    //   cargo test --release whisper_eval -- --ignored --nocapture
    #[test]
    #[ignore]
    fn whisper_eval() {
        let dir = std::env::var("GLYPH_EVAL_DIR").expect("GLYPH_EVAL_DIR");
        let models = std::env::var("GLYPH_EVAL_MODELS").expect("GLYPH_EVAL_MODELS");
        let mut wavs: Vec<_> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().map(|x| x == "wav").unwrap_or(false))
            .collect();
        wavs.sort();
        for model in models.split(',') {
            let tag = std::path::Path::new(model)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            for wav in &wavs {
                let samples = read_wav_f32(&wav.to_string_lossy()).expect("read wav");
                let audio_s = samples.len() as f64 / 16_000.0;
                if audio_s < 2.0 {
                    continue;
                }
                let t = std::time::Instant::now();
                let segs = run_whisper(model, &samples, None, std::env::var("GLYPH_EVAL_TRANSLATE").is_ok(), &|_| {}).expect("transcribe");
                let secs = t.elapsed().as_secs_f64();
                let out: String = segs
                    .iter()
                    .map(|s| format!("[{}-{} {}] {}\n", s.start_ms / 1000, s.end_ms / 1000, s.lang, s.text))
                    .collect();
                std::fs::write(wav.with_extension(format!("{tag}{}.txt", if std::env::var("GLYPH_EVAL_TRANSLATE").is_ok() { ".translate" } else { "" })), out).expect("write");
                eprintln!(
                    "EVAL model={tag} wav={} audio={audio_s:.0}s wall={secs:.1}s rtf={:.3} segs={}",
                    wav.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    secs / audio_s,
                    segs.len()
                );
            }
        }
    }
}
