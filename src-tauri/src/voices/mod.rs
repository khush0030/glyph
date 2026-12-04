//! Voice memory: after the user names a speaker once, recognise that voice
//! in later recordings and name it automatically. On device only.
//!
//! Flow
//! - After transcription (`after_transcription`), each non-"You" label gets a
//!   speaker embedding (`embed`), saved beside the WAV as
//!   `rec-<ts>.voices.json`, so naming a speaker later works even if the
//!   audio is deleted.
//! - Labels with no name yet are cosine-matched against the `voices` table;
//!   a confident match is written into `rec-<ts>.names.json`, the same
//!   label → name map Google Meet names use, so notes treat it as known.
//!   Meet names are never overridden; "You" is never matched.
//! - Enrolment (running mean per person) happens when Meet names a speaker,
//!   on a confident auto-match, and when the user names a speaker
//!   (`on_rename`). Each recording-label counts once per person; renaming
//!   moves its contribution from the old name to the new one.

pub mod embed;

use std::collections::{BTreeMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::commands::Db;
use crate::whisper::Seg;

/// Cosine similarity a label needs with a remembered voice to be named.
/// Calibrated (Dec 2026, `tests::voices_real_model`) on CAM++ with 8 macOS
/// voices (Rishi, Aman, Lekha, Daniel, Samantha, Karen, Moira, Fred), two
/// different sentences each:
///   clean vs clean:        same 0.89-0.95, different ≤ 0.62 (Aman/Rishi)
///   phone-band (8 kHz):    same ≥ 0.91,    different ≤ 0.66
///   clean vs phone-band:   same 0.67-0.89, different ≤ 0.59
/// 0.70 never named a different voice; it missed one same-voice pair across
/// channels (Lekha, 0.67). Errs towards "no name" over a wrong name.
pub const MATCH_THRESHOLD: f32 = 0.70;
/// The best name must beat the next-best other name by this much.
pub const MATCH_MARGIN: f32 = 0.08;
/// A label whose 8 s chunks disagree (mean chunk-to-centroid cosine below
/// this) is probably several people under one label (e.g. "Them" in a group
/// call): never matched or enrolled. Calibration: one voice 0.89-0.94 over
/// ~30 s; 4-5 voices concatenated 0.63-0.65. Labels under ~10 s are a single
/// chunk (consistency 1.0), so this check can't catch short mixed labels.
pub const MIN_CONSISTENCY: f32 = 0.80;

// ---- vector math ---------------------------------------------------------------

/// Scale to unit length in place; false when the vector is (near) zero.
pub fn normalize(v: &mut [f32]) -> bool {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !n.is_finite() || n < 1e-9 {
        return false;
    }
    v.iter_mut().for_each(|x| *x /= n);
    true
}

/// Cosine similarity (0 when either is empty/zero or the sizes differ).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut d, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        d += x * y;
        na += x * x;
        nb += y * y;
    }
    if na < 1e-12 || nb < 1e-12 {
        return 0.0;
    }
    d / (na.sqrt() * nb.sqrt())
}

/// L2-normalised mean of L2-normalised vectors.
pub fn mean_normalized(vs: &[Vec<f32>]) -> Option<Vec<f32>> {
    let dim = vs.first()?.len();
    let mut acc = vec![0f32; dim];
    let mut k = 0;
    for v in vs {
        if v.len() != dim {
            continue;
        }
        let mut u = v.clone();
        if normalize(&mut u) {
            acc.iter_mut().zip(&u).for_each(|(a, x)| *a += x);
            k += 1;
        }
    }
    (k > 0 && normalize(&mut acc)).then_some(acc)
}

/// Running mean: add (`sign = 1`) or remove (`sign = -1`) one unit vector
/// from a mean of `n` vectors. Returns the new mean and count.
pub fn running_mean(mean: &[f32], n: i64, x: &[f32], sign: i64) -> (Vec<f32>, i64) {
    let m = n + sign;
    if m <= 0 || (n > 0 && mean.len() != x.len()) {
        return (vec![], 0);
    }
    if n == 0 {
        return (x.to_vec(), 1);
    }
    let out = mean
        .iter()
        .zip(x)
        .map(|(a, b)| (a * n as f32 + sign as f32 * b) / m as f32)
        .collect();
    (out, m)
}

// ---- per-recording voices file ------------------------------------------------------

/// One speaker label's voice in one recording.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LabelVoice {
    /// L2-normalised mean embedding.
    pub emb: Vec<f32>,
    /// Seconds of speech it was computed from.
    pub secs: f32,
    /// Mean cosine of its chunks to `emb` (1 = one steady voice).
    pub consistency: f32,
}

impl LabelVoice {
    pub fn from_chunks(chunks: &[Vec<f32>], secs: f32) -> Option<Self> {
        let emb = mean_normalized(chunks)?;
        let consistency = chunks.iter().map(|c| cosine(c, &emb)).sum::<f32>() / chunks.len() as f32;
        Some(LabelVoice { emb, secs, consistency })
    }
    pub fn usable(&self) -> bool {
        self.consistency >= MIN_CONSISTENCY
    }
}

/// `rec-<ts>.voices.json`.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct RecVoices {
    pub model: String,
    pub labels: BTreeMap<String, LabelVoice>,
    /// label → the person this label's voice is counted under in `voices`.
    #[serde(default)]
    pub enrolled: BTreeMap<String, String>,
    /// label → cosine, for labels Glyph named itself (written to names.json).
    #[serde(default)]
    pub matched: BTreeMap<String, f32>,
}

pub fn voices_path(wav_path: &str) -> String {
    format!("{}.voices.json", wav_path.strip_suffix(".wav").unwrap_or(wav_path))
}

pub fn load_rec(wav_path: &str) -> Option<RecVoices> {
    std::fs::read_to_string(voices_path(wav_path)).ok().and_then(|s| serde_json::from_str(&s).ok())
}

fn save_rec(wav_path: &str, rec: &RecVoices) {
    if let Ok(s) = serde_json::to_string(rec) {
        if let Err(e) = std::fs::write(voices_path(wav_path), s) {
            tracing::warn!("voices: could not save {}: {e}", voices_path(wav_path));
        }
    }
}

fn save_names(wav_path: &str, names: &BTreeMap<String, String>) {
    let path = crate::transcript::meet::names_path(wav_path);
    if names.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(s) = serde_json::to_string(names) {
        let _ = std::fs::write(path, s);
    }
}

/// "Them" / "Speaker 2" from a transcript line, "You" too; None if unlabelled.
pub fn label_of(text: &str) -> Option<&str> {
    let (h, _) = text.trim_start().split_once(": ")?;
    let ok = h == "You"
        || h == "Them"
        || h.strip_prefix("Speaker ").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    ok.then_some(h)
}

// ---- voices table ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    pub name: String,
    pub emb: Vec<f32>,
    pub n: i64,
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub fn all_voices(conn: &Connection) -> rusqlite::Result<Vec<Voice>> {
    let mut st = conn.prepare("SELECT name, embedding, n FROM voices ORDER BY name COLLATE NOCASE")?;
    let rows = st.query_map([], |r| {
        Ok(Voice { name: r.get(0)?, emb: from_blob(&r.get::<_, Vec<u8>>(1)?), n: r.get(2)? })
    })?;
    rows.collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Add (`sign = 1`) or remove (`-1`) one embedding from a person's voice.
fn adjust(conn: &Connection, name: &str, x: &[f32], sign: i64) -> rusqlite::Result<()> {
    let cur: Option<(Vec<u8>, i64)> = conn
        .query_row("SELECT embedding, n FROM voices WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (mean, n) = cur.map(|(b, n)| (from_blob(&b), n)).unwrap_or((vec![], 0));
    if sign < 0 && n == 0 {
        return Ok(());
    }
    let (m, k) = running_mean(&mean, n, x, sign);
    if k == 0 {
        conn.execute("DELETE FROM voices WHERE name = ?1", [name])?;
    } else {
        conn.execute(
            "INSERT INTO voices (name, embedding, n, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO UPDATE SET embedding = excluded.embedding, n = excluded.n,
             updated_at = excluded.updated_at",
            params![name, to_blob(&m), k, now_ms()],
        )?;
    }
    Ok(())
}

/// Count `label`'s voice under `name` (None/empty = under nobody), moving it
/// from whoever it was counted under before. No-op when unchanged, for
/// "You", or for labels without a usable embedding.
pub fn enrol(conn: &Connection, rec: &mut RecVoices, label: &str, name: Option<&str>) -> rusqlite::Result<()> {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    if label == "You" || rec.enrolled.get(label).map(String::as_str) == name {
        return Ok(());
    }
    let Some(v) = rec.labels.get(label).filter(|v| v.usable()).cloned() else {
        return Ok(());
    };
    if let Some(old) = rec.enrolled.remove(label) {
        adjust(conn, &old, &v.emb, -1)?;
    }
    if let Some(n) = name {
        adjust(conn, n, &v.emb, 1)?;
        rec.enrolled.insert(label.to_string(), n.to_string());
    }
    Ok(())
}

/// label → (name, cosine) for labels confidently matching a remembered voice.
/// Skips labels in `skip_labels` and names in `skip_names`; each name goes
/// to at most one label (best score first).
pub fn match_labels(
    labels: &BTreeMap<String, LabelVoice>,
    voices: &[Voice],
    skip_labels: &HashSet<String>,
    skip_names: &HashSet<String>,
) -> BTreeMap<String, (String, f32)> {
    let mut cands: Vec<(f32, &str, &str)> = Vec::new();
    for (label, lv) in labels {
        if label == "You" || skip_labels.contains(label) || !lv.usable() {
            continue;
        }
        let mut scores: Vec<(f32, &str)> = voices
            .iter()
            .filter(|v| v.n > 0 && !skip_names.contains(&v.name))
            .map(|v| (cosine(&lv.emb, &v.emb), v.name.as_str()))
            .collect();
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(&(best, name)) = scores.first() else { continue };
        let second = scores.get(1).map(|s| s.0).unwrap_or(-1.0);
        if best >= MATCH_THRESHOLD && best - second >= MATCH_MARGIN {
            cands.push((best, label, name));
        }
    }
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut used_l, mut used_n) = (HashSet::new(), HashSet::new());
    let mut out = BTreeMap::new();
    for (s, l, n) in cands {
        if used_l.insert(l) && used_n.insert(n) {
            out.insert(l.to_string(), (n.to_string(), s));
        }
    }
    out
}

/// Match + enrol for a freshly transcribed recording. `fresh` are the new
/// label embeddings; `names` the names.json map (Meet). Returns the updated
/// names map and the recording's voices record.
pub fn apply_recording(
    conn: &Connection,
    prev: Option<RecVoices>,
    fresh: BTreeMap<String, LabelVoice>,
    mut names: BTreeMap<String, String>,
) -> rusqlite::Result<(BTreeMap<String, String>, RecVoices)> {
    let mut rec = prev.unwrap_or_default();
    rec.model = embed::MODEL.id.into();
    // A label already counted under someone keeps the embedding it was
    // counted with, so un-enrolling later subtracts the same vector.
    for (l, v) in fresh {
        if !rec.enrolled.contains_key(&l) {
            rec.labels.insert(l, v);
        }
    }
    // Earlier auto-matches are redone from scratch.
    for l in std::mem::take(&mut rec.matched).into_keys() {
        names.remove(&l);
    }
    let skip_labels: HashSet<String> = names.keys().cloned().collect();
    let skip_names: HashSet<String> = names.values().cloned().collect();
    let voices = all_voices(conn)?;
    for (l, (n, s)) in match_labels(&rec.labels, &voices, &skip_labels, &skip_names) {
        names.insert(l.clone(), n);
        rec.matched.insert(l, s);
    }
    for (l, n) in names.clone() {
        enrol(conn, &mut rec, &l, Some(&n))?;
    }
    Ok((names, rec))
}

/// Called by `transcribe_recording`. Never fails the transcription: any
/// problem (model download offline, odd audio) is logged and skipped.
pub async fn after_transcription(app: &AppHandle, wav_path: &str, segs: &[Seg]) {
    if !enabled(app) || embed::ranges_by_label(segs).is_empty() {
        return;
    }
    let model = match embed::ensure_model(app).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("voices: model unavailable, skipping: {e}");
            return;
        }
    };
    let (wav, segs2) = (wav_path.to_string(), segs.to_vec());
    let fresh = match tauri::async_runtime::spawn_blocking(move || embed::label_voices(&model, &wav, &segs2)).await {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => {
            tracing::warn!("voices: embedding failed: {e}");
            return;
        }
        Err(e) => {
            tracing::warn!("voices: embedding task failed: {e}");
            return;
        }
    };
    let db = app.state::<Db>();
    let Ok(conn) = db.0.lock() else { return };
    let names = crate::transcript::meet::load_names(wav_path);
    match apply_recording(&conn, load_rec(wav_path), fresh, names) {
        Ok((names, rec)) => {
            if !rec.matched.is_empty() {
                tracing::info!("voices: recognised {} speaker(s)", rec.matched.len());
            }
            save_names(wav_path, &names);
            save_rec(wav_path, &rec);
        }
        Err(e) => tracing::warn!("voices: {e}"),
    }
}

/// The user named (or un-named, `name` empty) `label` in a note: count the
/// voice under the new name, and if Glyph had auto-named this label, replace
/// its guess in names.json.
pub fn on_rename(conn: &Connection, wav_path: &str, label: &str, name: &str) {
    let Some(mut rec) = load_rec(wav_path) else { return };
    if let Err(e) = enrol(conn, &mut rec, label, Some(name)) {
        tracing::warn!("voices: enrol failed: {e}");
        return;
    }
    if rec.matched.remove(label).is_some() {
        let mut names = crate::transcript::meet::load_names(wav_path);
        if name.trim().is_empty() {
            names.remove(label);
        } else {
            names.insert(label.to_string(), name.trim().to_string());
        }
        save_names(wav_path, &names);
    }
    save_rec(wav_path, &rec);
}

/// Settings key `voice_memory` (on | off), default on.
fn enabled(app: &AppHandle) -> bool {
    let db = app.state::<Db>();
    let Ok(conn) = db.0.lock() else { return false };
    let v: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = 'voice_memory'", [], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    v.as_deref() != Some("off")
}

// ---- commands ------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInfo {
    pub name: String,
    pub samples: i64,
    pub updated_at: i64,
}

#[tauri::command]
pub fn list_voices(db: State<'_, Db>) -> Result<Vec<VoiceInfo>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let mut st = conn
        .prepare("SELECT name, n, updated_at FROM voices ORDER BY name COLLATE NOCASE")
        .map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| Ok(VoiceInfo { name: r.get(0)?, samples: r.get(1)?, updated_at: r.get(2)? }))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Forget a person's voice. Recordings already named keep their names; the
/// voice is simply no longer matched (until the user names them again).
#[tauri::command]
pub fn delete_voice(db: State<'_, Db>, name: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM voices WHERE name = ?1", [name]).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests;
