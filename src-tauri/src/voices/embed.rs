//! Speaker embeddings on device: the 3D-Speaker CAM++ model (sherpa-onnx
//! export, ONNX Runtime on the CPU, statically linked via `sherpa-rs`).
//! The model is downloaded once into `<app data>/models/` (like the whisper
//! models) and checked against its SHA-256 before use.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use sherpa_rs::speaker_id::{EmbeddingExtractor, ExtractorConfig};
use tauri::AppHandle;

use super::{label_of, normalize, LabelVoice};
use crate::whisper::Seg;

pub struct ModelSpec {
    pub id: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// CAM++ trained on VoxCeleb (speakers of many languages), 192-dim output,
/// ~28 MB. Picked over WeSpeaker ResNet34 (same size) because it separated
/// the calibration voices with a wider gap (see `super::MATCH_THRESHOLD`).
pub const MODEL: ModelSpec = ModelSpec {
    id: "campplus-voxceleb",
    file: "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
    size: 29_596_979,
    sha256: "98daf9bcf1c8abf3db374fec4c27a5eda7c58705bb3f180d057b085a72a88bb5",
};

const SR: usize = 16_000;
const FRAME_MS: i64 = 100;
/// Same silence floor as `transcript::sides`.
const VOICE: f32 = 0.006;
/// Labels with less clean speech than this are skipped.
pub const MIN_SECS: f32 = 1.5;
/// Embed in chunks of this length and average them.
const CHUNK_SECS: f32 = 8.0;
/// Enough audio to characterise a voice; caps the CPU cost per label.
const MAX_SECS: f32 = 90.0;

fn sha256_file(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Path to the embedding model, downloading (and verifying) it if needed.
pub async fn ensure_model(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::local::models_dir(app).map_err(|e| e.to_string())?;
    let path = dir.join(MODEL.file);
    if std::fs::metadata(&path).map(|m| m.len() == MODEL.size).unwrap_or(false) {
        return Ok(path);
    }
    let tmp = path.with_extension("part");
    let resp = reqwest::get(MODEL.url).await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("voice model download HTTP {}", resp.status().as_u16()));
    }
    let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        use std::io::Write;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    drop(file);
    if sha256_file(&tmp).as_deref() != Some(MODEL.sha256) {
        let _ = std::fs::remove_file(&tmp);
        return Err("voice model checksum mismatch".into());
    }
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

pub struct Embedder(EmbeddingExtractor);

impl Embedder {
    pub fn load(model: &Path) -> Result<Self, String> {
        EmbeddingExtractor::new(ExtractorConfig {
            model: model.to_string_lossy().to_string(),
            provider: Some("cpu".into()),
            num_threads: Some(2),
            debug: false,
        })
        .map(Embedder)
        .map_err(|e| e.to_string())
    }

    /// One L2-normalised embedding for a stretch of 16 kHz speech.
    pub fn embed(&mut self, samples: &[f32]) -> Result<Vec<f32>, String> {
        let mut v = self.0.compute_speaker_embedding(samples.to_vec(), SR as u32).map_err(|e| e.to_string())?;
        if !normalize(&mut v) {
            return Err("empty embedding".into());
        }
        Ok(v)
    }

    /// Embed `audio` in chunks; returns the per-chunk embeddings.
    pub fn embed_chunks(&mut self, audio: &[f32]) -> Result<Vec<Vec<f32>>, String> {
        let chunk = (CHUNK_SECS * SR as f32) as usize;
        let min = (MIN_SECS * SR as f32) as usize;
        let mut out = Vec::new();
        let mut i = 0;
        while i < audio.len() {
            let mut j = (i + chunk).min(audio.len());
            // Fold a short tail into this chunk rather than embed scraps.
            if audio.len() - j < min {
                j = audio.len();
            }
            if j - i >= min {
                out.push(self.embed(&audio[i..j])?);
            }
            i = j;
        }
        Ok(out)
    }
}

/// The speech of one label: its lines' audio, keeping only 100 ms frames
/// where the call audio clearly dominates when an activity file exists (so
/// your own voice leaking into a "Them" line through the mic is dropped).
pub fn label_audio(samples: &[f32], levels: Option<&[(f32, f32)]>, ranges: &[(i64, i64)]) -> Vec<f32> {
    let per = SR * FRAME_MS as usize / 1000;
    let max = (MAX_SECS * SR as f32) as usize;
    let mut out = Vec::new();
    for &(a, b) in ranges {
        let fa = (a.max(0) / FRAME_MS) as usize;
        let fb = ((b.max(a) + FRAME_MS - 1) / FRAME_MS) as usize;
        for f in fa..fb {
            if let Some(lv) = levels {
                match lv.get(f) {
                    Some(&(mic, sys)) if sys >= VOICE && sys >= mic => {}
                    _ => continue,
                }
            }
            let (s, e) = ((f * per).min(samples.len()), ((f + 1) * per).min(samples.len()));
            out.extend_from_slice(&samples[s..e]);
            if out.len() >= max {
                return out;
            }
        }
    }
    out
}

/// Time ranges per speaker label ("You" excluded, unlabelled lines skipped).
pub fn ranges_by_label(segs: &[Seg]) -> BTreeMap<String, Vec<(i64, i64)>> {
    let mut m: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for s in segs {
        if let Some(l) = label_of(&s.text) {
            if l != "You" {
                m.entry(l.to_string()).or_default().push((s.start_ms, s.end_ms));
            }
        }
    }
    m
}

/// Embeddings for every non-"You" label of a transcribed recording.
pub fn label_voices(model: &Path, wav_path: &str, segs: &[Seg]) -> Result<BTreeMap<String, LabelVoice>, String> {
    let ranges = ranges_by_label(segs);
    if ranges.is_empty() {
        return Ok(BTreeMap::new());
    }
    let samples = crate::whisper::read_wav_f32(wav_path)?;
    let levels = std::fs::read(crate::audio::act_path(wav_path))
        .ok()
        .map(|b| crate::transcript::sides::parse(&b));
    let mut emb = Embedder::load(model)?;
    let mut out = BTreeMap::new();
    for (label, r) in ranges {
        let mut audio = label_audio(&samples, levels.as_deref(), &r);
        if levels.is_some() && (audio.len() as f32) < MIN_SECS * SR as f32 {
            // Not enough clearly-call frames (e.g. levels missing): use all.
            audio = label_audio(&samples, None, &r);
        }
        let secs = audio.len() as f32 / SR as f32;
        if secs < MIN_SECS {
            continue;
        }
        let chunks = emb.embed_chunks(&audio)?;
        if let Some(v) = LabelVoice::from_chunks(&chunks, secs) {
            out.insert(label, v);
        }
    }
    Ok(out)
}
