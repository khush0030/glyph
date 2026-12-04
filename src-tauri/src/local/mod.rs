//! Local-first processing: engine choice, RAM-based model recommendations,
//! whisper model downloads, and Ollama detection / model pulls.
//!
//! Engine = "local" (default: whisper.cpp + Ollama, nothing leaves the Mac) or
//! "cloud" (Sarvam, needs the user's key). Settings keys used here:
//!   engine            local | cloud
//!   local_stt_model   whisper catalog id (empty = recommended for this Mac)
//!   local_llm_model   Ollama model tag (empty = recommended for this Mac)
//!   cloud_fallback    on | off  — retry on Sarvam if local fails (key needed)

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};
use thiserror::Error;

use crate::commands::Db;


pub const OLLAMA_URL: &str = "http://127.0.0.1:11434";
/// → frontend: model download progress `{kind, id, pct, done, error?}`.
pub const DOWNLOAD_EVENT: &str = "local://download";
/// → all windows (incl. the menu bar): engine switched, payload = "local"|"cloud".
pub const ENGINE_CHANGED: &str = "engine://changed";

#[derive(Debug, Error)]
pub enum LocalError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("network: {0}")]
    Http(#[from] reqwest::Error),
    #[error("database: {0}")]
    Db(String),
    #[error("unknown model '{0}'")]
    UnknownModel(String),
    #[error("model download HTTP {0}")]
    DownloadStatus(u16),
    #[error("{0} is already downloading")]
    Busy(String),
    #[error("Ollama is not running. Open the Ollama app (or run `ollama serve`), then try again.")]
    OllamaDown,
    #[error("Ollama: {0}")]
    Ollama(String),
    #[error("app data dir: {0}")]
    Path(String),
}

pub fn is_cloud(engine: Option<&str>) -> bool {
    engine == Some("cloud")
}

pub fn sarvam_key() -> Option<String> {
    crate::keychain::get("sarvam_api_key")
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

// ---- RAM + catalogs ---------------------------------------------------------

/// Physical RAM in whole GB (hw.memsize). Falls back to 8 if unreadable.
pub fn ram_gb() -> u64 {
    std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|b| (b + (1 << 29)) >> 30)
        .unwrap_or(8)
}

pub struct WhisperSpec {
    pub id: &'static str,
    pub file: &'static str,
    pub label: &'static str,
    pub size_mb: u64,
}

const HF: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/// Chosen from the Dec 2026 eval on real Hindi / Hinglish / English calls.
/// Only large-v3 variants: the pipeline needs Whisper's translate task (for
/// the English transcript) AND a faithful as-spoken pass (for the originals).
/// large-v3-turbo was trained without translation and, in transcribe mode,
/// drifts into English on Hinglish, so it can do neither job reliably.
/// The 5-bit large-v3 gave the same English lines as full precision on the
/// user's calls at about half the time and a third of the size, so it is the
/// default on every Mac; full precision stays available.
pub const WHISPER_MODELS: &[WhisperSpec] = &[
    WhisperSpec {
        id: "large-v3-q5_0",
        file: "ggml-large-v3-q5_0.bin",
        label: "Whisper large-v3 (recommended, 1 GB)",
        size_mb: 1031,
    },
    WhisperSpec {
        id: "large-v3",
        file: "ggml-large-v3.bin",
        label: "Whisper large-v3, full precision (slower, 2.9 GB)",
        size_mb: 2952,
    },
];

pub fn recommend_whisper(_ram: u64) -> &'static WhisperSpec {
    &WHISPER_MODELS[0]
}

pub struct LlmSpec {
    pub tag: &'static str,
    pub label: &'static str,
    pub size_gb: f32,
    pub min_ram: u64,
}

/// Ordered best → lightest; the first whose `min_ram` fits is recommended.
pub const LLM_MODELS: &[LlmSpec] = &[
    LlmSpec { tag: "qwen3:30b-a3b", label: "Qwen3 30B-A3B (32 GB+ Macs)", size_gb: 18.0, min_ram: 32 },
    LlmSpec { tag: "qwen3:8b", label: "Qwen3 8B (16 GB Macs)", size_gb: 5.2, min_ram: 16 },
    LlmSpec { tag: "qwen3:4b", label: "Qwen3 4B (8 GB Macs)", size_gb: 2.6, min_ram: 0 },
];

pub fn recommend_llm(ram: u64) -> &'static LlmSpec {
    LLM_MODELS
        .iter()
        .find(|m| ram >= m.min_ram)
        .unwrap_or(&LLM_MODELS[LLM_MODELS.len() - 1])
}

// ---- settings helpers --------------------------------------------------------

fn setting(app: &AppHandle, key: &str) -> Option<String> {
    let db = app.try_state::<Db>()?;
    let conn = db.0.lock().ok()?;
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .filter(|v| !v.is_empty())
}

fn put_setting(db: &Db, key: &str, value: &str) -> Result<(), LocalError> {
    let conn = db.0.lock().map_err(|e| LocalError::Db(e.to_string()))?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )
    .map_err(|e| LocalError::Db(e.to_string()))?;
    Ok(())
}

/// The engine in effect: stored setting, else "local". Legacy "private" = local.
pub fn engine(app: &AppHandle) -> String {
    match setting(app, "engine").as_deref() {
        Some("cloud") => "cloud".into(),
        _ => "local".into(),
    }
}

pub fn whisper_choice(app: &AppHandle) -> &'static WhisperSpec {
    setting(app, "local_stt_model")
        .and_then(|id| WHISPER_MODELS.iter().find(|m| m.id == id))
        .unwrap_or_else(|| recommend_whisper(ram_gb()))
}

pub fn llm_choice(app: &AppHandle) -> String {
    setting(app, "local_llm_model").unwrap_or_else(|| recommend_llm(ram_gb()).tag.to_string())
}

// ---- whisper model files -------------------------------------------------------

pub fn models_dir(app: &AppHandle) -> Result<PathBuf, LocalError> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| LocalError::Path(e.to_string()))?
        .join("models");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn installed(dir: &std::path::Path, spec: &WhisperSpec) -> bool {
    std::fs::metadata(dir.join(spec.file))
        .map(|m| m.len() > 1_000_000)
        .unwrap_or(false)
}

static IN_FLIGHT: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Marks a download in flight; released on drop.
struct Flight(String);
impl Flight {
    fn take(id: &str) -> Result<Self, LocalError> {
        let mut g = IN_FLIGHT.lock().map_err(|_| LocalError::Busy(id.into()))?;
        let set = g.get_or_insert_with(HashSet::new);
        if !set.insert(id.to_string()) {
            return Err(LocalError::Busy(id.into()));
        }
        Ok(Flight(id.to_string()))
    }
}
impl Drop for Flight {
    fn drop(&mut self) {
        if let Ok(mut g) = IN_FLIGHT.lock() {
            if let Some(set) = g.as_mut() {
                set.remove(&self.0);
            }
        }
    }
}

fn progress(app: &AppHandle, kind: &str, id: &str, pct: u64, done: bool) {
    let payload = json!({"kind": kind, "id": id, "pct": pct, "done": done});
    let _ = app.emit(DOWNLOAD_EVENT, payload);
    // Keep the recording bar's "Downloading speech model…" line informed too.
    if !done && kind == "whisper" {
        let _ = app.emit(
            crate::events::RECORDING_STATUS,
            json!({"state": "downloading_model", "pct": pct}),
        );
    }
}

async fn download_whisper(app: &AppHandle, spec: &WhisperSpec) -> Result<PathBuf, LocalError> {
    let path = models_dir(app)?.join(spec.file);
    if installed(&models_dir(app)?, spec) {
        return Ok(path);
    }
    let _flight = Flight::take(spec.id)?;
    progress(app, "whisper", spec.id, 0, false);
    let tmp = path.with_extension("part");
    let resp = reqwest::get(format!("{HF}{}", spec.file)).await?;
    if !resp.status().is_success() {
        return Err(LocalError::DownloadStatus(resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&tmp)?;
    let mut got: u64 = 0;
    let mut last = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        use std::io::Write;
        file.write_all(&chunk)?;
        got += chunk.len() as u64;
        if total > 0 {
            let pct = got * 100 / total;
            if pct != last {
                last = pct;
                progress(app, "whisper", spec.id, pct, false);
            }
        }
    }
    drop(file);
    if total > 0 && got < total {
        let _ = std::fs::remove_file(&tmp);
        return Err(LocalError::DownloadStatus(0));
    }
    std::fs::rename(&tmp, &path)?;
    progress(app, "whisper", spec.id, 100, true);
    Ok(path)
}

/// Path to the chosen whisper model, downloading it first if needed.
pub async fn ensure_whisper_model(app: &AppHandle) -> Result<PathBuf, LocalError> {
    download_whisper(app, whisper_choice(app)).await
}

// ---- Ollama ------------------------------------------------------------------------

fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

pub fn ollama_installed() -> bool {
    [
        "/Applications/Ollama.app",
        "/opt/homebrew/bin/ollama",
        "/usr/local/bin/ollama",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).exists())
        || std::env::var("HOME")
            .map(|h| std::path::Path::new(&h).join("Applications/Ollama.app").exists())
            .unwrap_or(false)
}

/// Installed Ollama model tags, or Err(OllamaDown) when the server is not up.
pub async fn ollama_models() -> Result<Vec<String>, LocalError> {
    let resp = client(Duration::from_secs(2))
        .get(format!("{OLLAMA_URL}/api/tags"))
        .send()
        .await
        .map_err(|_| LocalError::OllamaDown)?;
    let v: Value = resp.json().await.map_err(|_| LocalError::OllamaDown)?;
    Ok(v.get("models")
        .and_then(|m| m.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default())
}

pub fn has_model(installed: &[String], tag: &str) -> bool {
    installed
        .iter()
        .any(|m| m == tag || (!tag.contains(':') && m == &format!("{tag}:latest")))
}

// ---- commands ----------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    pub size_mb: u64,
    pub installed: bool,
    pub recommended: bool,
    pub selected: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// Stable code the UI can branch on: ollama_missing | ollama_stopped |
    /// llm_missing | whisper_missing | sarvam_key_missing.
    pub code: &'static str,
    pub message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub engine: String,
    pub ready: bool,
    /// One plain line on what this engine means for the user's data.
    pub summary: &'static str,
    pub issues: Vec<Issue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalStatus {
    pub ram_gb: u64,
    pub engine: String,
    pub whisper_models: Vec<ModelOption>,
    pub llm_models: Vec<ModelOption>,
    pub ollama_installed: bool,
    pub ollama_running: bool,
    pub cloud_key: bool,
    pub local: Readiness,
    pub cloud: Readiness,
}

pub const LOCAL_SUMMARY: &str = "Local: everything stays on this Mac.";
pub const CLOUD_SUMMARY: &str = "Cloud: audio and transcript go to Sarvam AI using your key.";

async fn readiness(app: &AppHandle, engine: &str) -> Readiness {
    let mut issues = Vec::new();
    let summary = if engine == "cloud" {
        if sarvam_key().is_none() {
            issues.push(Issue {
                code: "sarvam_key_missing",
                message: "Add your Sarvam API key under API keys to use Cloud.".into(),
            });
        }
        CLOUD_SUMMARY
    } else {
        let w = whisper_choice(app);
        if !models_dir(app).map(|d| installed(&d, w)).unwrap_or(false) {
            issues.push(Issue {
                code: "whisper_missing",
                message: format!(
                    "Download the speech model ({} MB). It also downloads by itself on your first recording.",
                    w.size_mb
                ),
            });
        }
        let tag = llm_choice(app);
        match ollama_models().await {
            Ok(models) => {
                if !has_model(&models, &tag) {
                    issues.push(Issue {
                        code: "llm_missing",
                        message: format!("Download the notes model {tag} in Ollama."),
                    });
                }
            }
            Err(_) if !ollama_installed() => issues.push(Issue {
                code: "ollama_missing",
                message: "Local notes need Ollama (free). Install it from ollama.com/download, open it once, then come back.".into(),
            }),
            Err(_) => issues.push(Issue {
                code: "ollama_stopped",
                message: "Ollama is installed but not running. Click Start Ollama, or open the Ollama app.".into(),
            }),
        }
        LOCAL_SUMMARY
    };
    Readiness {
        engine: engine.into(),
        ready: issues.is_empty(),
        summary,
        issues,
    }
}

/// Everything the Settings page needs to render the local/cloud switch.
#[tauri::command]
pub async fn local_status(app: AppHandle) -> Result<LocalStatus, String> {
    let ram = ram_gb();
    let dir = models_dir(&app).map_err(|e| e.to_string())?;
    let w_sel = whisper_choice(&app).id;
    let w_rec = recommend_whisper(ram).id;
    let whisper_models = WHISPER_MODELS
        .iter()
        .map(|m| ModelOption {
            id: m.id.into(),
            label: m.label.into(),
            size_mb: m.size_mb,
            installed: installed(&dir, m),
            recommended: m.id == w_rec,
            selected: m.id == w_sel,
        })
        .collect();
    let ollama = ollama_models().await;
    let running = ollama.is_ok();
    let have = ollama.unwrap_or_default();
    let l_sel = llm_choice(&app);
    let l_rec = recommend_llm(ram).tag;
    let mut llm_models: Vec<ModelOption> = LLM_MODELS
        .iter()
        .map(|m| ModelOption {
            id: m.tag.into(),
            label: m.label.into(),
            size_mb: (m.size_gb * 1024.0) as u64,
            installed: has_model(&have, m.tag),
            recommended: m.tag == l_rec,
            selected: m.tag == l_sel,
        })
        .collect();
    // A custom model the user picked (e.g. gemma3:27b) is shown too.
    if !LLM_MODELS.iter().any(|m| m.tag == l_sel) {
        llm_models.push(ModelOption {
            id: l_sel.clone(),
            label: l_sel.clone(),
            size_mb: 0,
            installed: has_model(&have, &l_sel),
            recommended: false,
            selected: true,
        });
    }
    Ok(LocalStatus {
        ram_gb: ram,
        engine: engine(&app),
        whisper_models,
        llm_models,
        ollama_installed: running || ollama_installed(),
        ollama_running: running,
        cloud_key: sarvam_key().is_some(),
        local: readiness(&app, "local").await,
        cloud: readiness(&app, "cloud").await,
    })
}

/// Readiness of one engine (defaults to the current one). For the menu bar.
#[tauri::command]
pub async fn engine_readiness(app: AppHandle, engine: Option<String>) -> Result<Readiness, String> {
    let e = match engine {
        Some(e) if e == "cloud" => "cloud".to_string(),
        Some(_) => "local".to_string(),
        None => self::engine(&app),
    };
    Ok(readiness(&app, &e).await)
}

#[tauri::command]
pub fn get_engine(app: AppHandle) -> String {
    engine(&app)
}

/// Persist the engine ("local" | "cloud") and broadcast `engine://changed`.
#[tauri::command]
pub fn set_engine(app: AppHandle, db: State<'_, Db>, engine: String) -> Result<String, String> {
    let e = if engine == "cloud" { "cloud" } else { "local" };
    put_setting(&db, "engine", e).map_err(|e| e.to_string())?;
    let _ = app.emit(ENGINE_CHANGED, e);
    Ok(e.to_string())
}

/// Download a whisper model by catalog id (progress on `local://download`).
#[tauri::command]
pub async fn download_whisper_model(app: AppHandle, id: String) -> Result<(), String> {
    let spec = WHISPER_MODELS
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| LocalError::UnknownModel(id.clone()).to_string())?;
    match download_whisper(&app, spec).await {
        Ok(_) => Ok(()),
        Err(e) => {
            let _ = app.emit(
                DOWNLOAD_EVENT,
                json!({"kind":"whisper","id":id,"pct":0,"done":true,"error":e.to_string()}),
            );
            Err(e.to_string())
        }
    }
}

/// Pull an Ollama model (progress on `local://download`, kind = "llm").
#[tauri::command]
pub async fn pull_llm_model(app: AppHandle, tag: String) -> Result<(), String> {
    let r = pull(&app, &tag).await;
    if let Err(e) = &r {
        let _ = app.emit(
            DOWNLOAD_EVENT,
            json!({"kind":"llm","id":tag,"pct":0,"done":true,"error":e.to_string()}),
        );
    }
    r.map_err(|e| e.to_string())
}

async fn pull(app: &AppHandle, tag: &str) -> Result<(), LocalError> {
    ollama_models().await?;
    let _flight = Flight::take(tag)?;
    progress(app, "llm", tag, 0, false);
    let resp = reqwest::Client::new()
        .post(format!("{OLLAMA_URL}/api/pull"))
        .json(&json!({"model": tag, "stream": true}))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(LocalError::Ollama(format!("pull HTTP {}", resp.status())));
    }
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::<u8>::new();
    let mut last = 0u64;
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk?);
        while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=nl).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                return Err(LocalError::Ollama(err.to_string()));
            }
            let total = v.get("total").and_then(|t| t.as_u64()).unwrap_or(0);
            let done = v.get("completed").and_then(|t| t.as_u64()).unwrap_or(0);
            if total > 0 {
                let pct = done * 100 / total;
                if pct != last {
                    last = pct;
                    progress(app, "llm", tag, pct, false);
                }
            }
        }
    }
    if !has_model(&ollama_models().await?, tag) {
        return Err(LocalError::Ollama(format!("{tag} did not finish downloading")));
    }
    progress(app, "llm", tag, 100, true);
    Ok(())
}

/// Open the Ollama download page in the default browser.
#[tauri::command]
pub fn open_ollama_download() -> Result<(), String> {
    std::process::Command::new("/usr/bin/open")
        .arg("https://ollama.com/download")
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Launch the Ollama app if it is installed but not running.
#[tauri::command]
pub async fn start_ollama() -> Result<bool, String> {
    if ollama_models().await.is_ok() {
        return Ok(true);
    }
    if !ollama_installed() {
        return Err("Ollama is not installed. Get it free from ollama.com/download.".into());
    }
    let _ = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Ollama"])
        .status();
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if ollama_models().await.is_ok() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommends_by_ram() {
        assert_eq!(recommend_whisper(8).id, "large-v3-q5_0");
        assert_eq!(recommend_whisper(64).id, "large-v3-q5_0");
        assert_eq!(recommend_llm(8).tag, "qwen3:4b");
        assert_eq!(recommend_llm(16).tag, "qwen3:8b");
        assert_eq!(recommend_llm(24).tag, "qwen3:8b");
        assert_eq!(recommend_llm(36).tag, "qwen3:30b-a3b");
    }

    #[test]
    fn engine_values() {
        assert!(is_cloud(Some("cloud")));
        assert!(!is_cloud(Some("private")));
        assert!(!is_cloud(Some("local")));
        assert!(!is_cloud(None));
    }

    #[test]
    fn model_tag_match() {
        let have = vec!["qwen3:8b".to_string(), "llama3:latest".to_string()];
        assert!(has_model(&have, "qwen3:8b"));
        assert!(has_model(&have, "llama3"));
        assert!(!has_model(&have, "qwen3:4b"));
    }

    #[test]
    fn ram_is_sane() {
        assert!(ram_gb() >= 4);
    }
}
