//! AudioController — spawns the native Swift `audiocap` sidecar (stream mode)
//! and persists its 16 kHz mono PCM to a WAV, re-emitting the sidecar's RMS
//! level / status to the UI.
//!
//! Robustness (sidecar death mid-recording): the pipeline task owns the WAV
//! writer for the whole session. If the sidecar exits while the user is still
//! recording, the pipeline respawns it (up to `MAX_RESTARTS` times) and keeps
//! appending to the same WAV, emitting `reconnecting` → `recording`. If it can't
//! come back, the WAV is finalized and `interrupted` is emitted; the audio
//! captured so far is kept and `stop_recording` still returns its path.

mod wav;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;
use tokio::sync::oneshot;

use crate::events;

/// Respawns allowed per recording before giving up.
const MAX_RESTARTS: u32 = 3;
/// A run longer than this resets the restart budget (an occasional crash in a
/// two-hour meeting shouldn't exhaust it).
const HEALTHY_RUN: Duration = Duration::from_secs(120);
/// How long `stop_recording` waits for the pipeline to finalize the WAV.
const FINALIZE_TIMEOUT: Duration = Duration::from_secs(5);
/// A stdout line longer than this is garbage (a PCM frame is ~4.3 KB).
const MAX_LINE: usize = 1024 * 1024;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Holds the live recording session, if any.
#[derive(Default)]
pub struct AudioState(pub Mutex<Option<Session>>);

pub struct Session {
    id: u64,
    /// None once the sidecar has died and could not be restarted.
    child: Option<CommandChild>,
    wav_path: String,
    /// Fires when the pipeline has finalized the WAV header.
    done: Option<oneshot::Receiver<()>>,
    /// `audiocap --speakers` (Zoom / Teams names), when one of them is running.
    speakers: Option<CommandChild>,
}

/// Whether a recording session exists (live, reconnecting, or interrupted but
/// not yet stopped by the UI).
pub fn is_recording(app: &AppHandle) -> bool {
    app.state::<AudioState>()
        .0
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
}

/// WAV path of the session in progress, if any. Lets a reloaded webview
/// resync instead of believing nothing is recording.
#[tauri::command]
pub fn recording_active(app: AppHandle) -> Result<Option<String>, String> {
    let state = app.state::<AudioState>();
    let g = state.0.lock().map_err(|e| e.to_string())?;
    Ok(g.as_ref().map(|s| s.wav_path.clone()))
}

/// Kill a live recording sidecar on app exit so it never outlives Glyph.
pub fn shutdown(app: &AppHandle) {
    let state = app.state::<AudioState>();
    let mut guard = state.0.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(mut s) = guard.take() {
        if let Some(c) = s.speakers.take() {
            let _ = c.kill();
        }
        if let Some(c) = s.child.take() {
            if let Err(e) = c.kill() {
                tracing::warn!("audio: kill sidecar on exit failed: {e}");
            }
        }
        tracing::info!("audio: recording sidecar stopped on exit ({})", s.wav_path);
    }
}

#[tauri::command]
pub fn start_recording(app: AppHandle, source: String) -> Result<String, String> {
    let state = app.state::<AudioState>();
    let mut guard = state.0.lock().map_err(|e| e.to_string())?;
    if guard.is_some() {
        return Err("already recording".into());
    }

    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("recordings");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis();
    let wav_path = dir.join(format!("rec-{ts}.wav"));
    let wav_str = wav_path.to_string_lossy().to_string();

    // Create the WAV before spawning so a disk error fails the start cleanly
    // instead of recording into nothing.
    let wav = wav::WavWriter::create(&wav_path, 16_000).map_err(|e| {
        tracing::error!("wav create failed: {e}");
        format!("could not create recording file: {e}")
    })?;

    // Per-frame mic / system levels (two f32 LE per 100 ms frame) beside the
    // WAV; used after transcription to label lines You / Them. Best-effort.
    let act = std::fs::File::create(act_path(&wav_str))
        .map(std::io::BufWriter::new)
        .map_err(|e| tracing::warn!("activity file create failed: {e}"))
        .ok();

    tracing::info!("start_recording (source={source}) → {wav_str}");
    crate::meet::RECORDING.store(true, std::sync::atomic::Ordering::Relaxed);
    let (rx, child) = spawn_sidecar(&app)?;

    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let (done_tx, done_rx) = oneshot::channel();
    tauri::async_runtime::spawn(pipeline(app.clone(), id, rx, wav, act, done_tx));

    let speakers = spawn_speakers(&app);

    *guard = Some(Session {
        id,
        child: Some(child),
        wav_path: wav_str.clone(),
        done: Some(done_rx),
        speakers,
    });
    Ok(wav_str)
}

fn spawn_sidecar(
    app: &AppHandle,
) -> Result<(tauri::async_runtime::Receiver<CommandEvent>, CommandChild), String> {
    // The shell plugin resolves the sidecar as `<exe_dir>/<name>` (target/debug
    // in dev, Contents/MacOS in the bundle).
    app.shell()
        .sidecar("audiocap")
        .map_err(|e| e.to_string())?
        .spawn()
        .map_err(|e| e.to_string())
}

/// Process names of the meeting apps whose window we can read: Zoom, new
/// Teams (MSTeams, com.microsoft.teams2) and classic Teams.
const SPEAKER_APPS: [&str; 3] = ["zoom.us", "MSTeams", "Microsoft Teams"];

fn meeting_app_running() -> bool {
    SPEAKER_APPS.iter().any(|name| {
        std::process::Command::new("/usr/bin/pgrep")
            .args(["-xq", name])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

/// Start `audiocap --speakers` when Zoom or Teams is running; its stdout
/// speaker / participant lines go into the shared `meet` buffer. Best-effort:
/// recording never depends on it (missing Accessibility permission just means
/// no names; the sidecar reports that as a status line).
fn spawn_speakers(app: &AppHandle) -> Option<CommandChild> {
    if !meeting_app_running() {
        return None;
    }
    let (mut rx, child) = match app.shell().sidecar("audiocap").and_then(|c| c.args(["--speakers"]).spawn()) {
        Ok(x) => x,
        Err(e) => {
            tracing::warn!("speakers: spawn failed: {e}");
            return None;
        }
    };
    tracing::info!("speakers: reading Zoom / Teams window for names");
    tauri::async_runtime::spawn(async move {
        let mut buf: Vec<u8> = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                CommandEvent::Stdout(bytes) => {
                    buf.extend_from_slice(&bytes);
                    drain_lines(&mut buf, |l| {
                        crate::meet::ingest_sidecar_line(l);
                    });
                    if buf.len() > MAX_LINE {
                        buf.clear();
                    }
                }
                CommandEvent::Terminated(_) => break,
                _ => {}
            }
        }
    });
    Some(child)
}

/// Stops the recording and returns the WAV path once its header is final.
/// Succeeds even if the sidecar already died — the audio captured is kept.
#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<String, String> {
    let session = {
        let state = app.state::<AudioState>();
        let mut guard = state.0.lock().map_err(|e| e.to_string())?;
        guard.take().ok_or("not recording")?
    };
    let Session {
        child,
        wav_path,
        done,
        speakers,
        ..
    } = session;
    if let Some(c) = speakers {
        let _ = c.kill();
    }
    // Killing the sidecar ends its event stream → the pipeline (which no longer
    // finds this session in AudioState) finalizes the WAV and signals `done`.
    if let Some(c) = child {
        if let Err(e) = c.kill() {
            // Already exited: the pipeline handles that path too.
            tracing::warn!("stop_recording: kill failed (sidecar likely gone): {e}");
        }
    }
    if let Some(done) = done {
        if tokio::time::timeout(FINALIZE_TIMEOUT, done).await.is_err() {
            tracing::error!("stop_recording: WAV finalize timed out for {wav_path}");
        }
    }
    crate::meet::RECORDING.store(false, std::sync::atomic::Ordering::Relaxed);
    crate::meet::save_for_recording(&wav_path);
    tracing::info!("stop_recording → saved {wav_path}");
    Ok(wav_path)
}

/// What to do when the sidecar's event stream ends.
#[derive(Debug, PartialEq)]
pub(crate) enum OnExit {
    /// The user stopped (session gone or replaced): finalize.
    Finish,
    /// Unexpected exit, budget left: respawn after this delay.
    Restart(Duration),
    /// Unexpected exit, budget spent: finalize and report interrupted.
    GiveUp,
}

pub(crate) fn on_exit(still_active: bool, restarts_used: u32) -> OnExit {
    if !still_active {
        OnExit::Finish
    } else if restarts_used < MAX_RESTARTS {
        // 0.5 s, 1 s, 2 s — short: every second is lost audio.
        OnExit::Restart(Duration::from_millis(500 << restarts_used.min(4)))
    } else {
        OnExit::GiveUp
    }
}

fn session_active(app: &AppHandle, id: u64) -> bool {
    app.state::<AudioState>()
        .0
        .lock()
        .map(|g| g.as_ref().is_some_and(|s| s.id == id))
        .unwrap_or(false)
}

fn emit_state(app: &AppHandle, state: &str) {
    let _ = app.emit(events::RECORDING_STATUS, serde_json::json!({ "state": state }));
}

/// Consumes sidecar event streams until the session ends, respawning the
/// sidecar if it dies mid-recording.
async fn pipeline(
    app: AppHandle,
    id: u64,
    mut rx: tauri::async_runtime::Receiver<CommandEvent>,
    mut wav: wav::WavWriter,
    mut act: Option<std::io::BufWriter<std::fs::File>>,
    done: oneshot::Sender<()>,
) {
    emit_state(&app, "recording");
    let mut restarts: u32 = 0;
    let mut interrupted = false;

    loop {
        let started = Instant::now();
        let code = consume(&app, &mut rx, &mut wav, &mut act).await;
        if started.elapsed() > HEALTHY_RUN {
            restarts = 0;
        }
        match on_exit(session_active(&app, id), restarts) {
            OnExit::Finish => break,
            OnExit::GiveUp => {
                tracing::error!("audio: sidecar died {restarts}× — giving up, keeping captured audio");
                interrupted = true;
                break;
            }
            OnExit::Restart(delay) => {
                restarts += 1;
                tracing::warn!(
                    "audio: sidecar exited mid-recording (code {code:?}); restart {restarts}/{MAX_RESTARTS} in {delay:?}"
                );
                emit_state(&app, "reconnecting");
                tokio::time::sleep(delay).await;
                match respawn(&app, id) {
                    Respawn::Ok(new_rx) => {
                        rx = new_rx;
                        emit_state(&app, "recording");
                    }
                    Respawn::Stopped => break,
                    Respawn::Failed(e) => {
                        tracing::error!("audio: respawn failed: {e}");
                        if restarts >= MAX_RESTARTS {
                            interrupted = true;
                            break;
                        }
                        // Loop again: `consume` on the dead rx returns at once.
                    }
                }
            }
        }
    }

    if let Err(e) = wav.finalize() {
        tracing::error!("audio: WAV finalize failed: {e}");
    }
    if let Some(mut a) = act.take() {
        use std::io::Write;
        let _ = a.flush();
    }
    if interrupted {
        // Leave the session in place (child = None) so the UI's Stop still
        // returns the path; just mark the sidecar gone.
        if let Ok(mut g) = app.state::<AudioState>().0.lock() {
            if let Some(s) = g.as_mut().filter(|s| s.id == id) {
                s.child = None;
            }
        }
        emit_state(&app, "interrupted");
    } else {
        emit_state(&app, "stopped");
    }
    let _ = done.send(());
}

enum Respawn {
    Ok(tauri::async_runtime::Receiver<CommandEvent>),
    /// The user stopped while we were waiting — don't spawn.
    Stopped,
    Failed(String),
}

/// Spawn a replacement sidecar and install it in the session — under the
/// state lock, so it can't race `stop_recording` taking the session.
fn respawn(app: &AppHandle, id: u64) -> Respawn {
    let state = app.state::<AudioState>();
    let Ok(mut g) = state.0.lock() else {
        return Respawn::Failed("audio state lock poisoned".into());
    };
    let Some(session) = g.as_mut().filter(|s| s.id == id) else {
        return Respawn::Stopped;
    };
    match spawn_sidecar(app) {
        Ok((rx, child)) => {
            session.child = Some(child);
            Respawn::Ok(rx)
        }
        Err(e) => Respawn::Failed(e),
    }
}

/// Read one sidecar's events into the WAV until it terminates. Returns the
/// exit code, if reported.
async fn consume(
    app: &AppHandle,
    rx: &mut tauri::async_runtime::Receiver<CommandEvent>,
    wav: &mut wav::WavWriter,
    act: &mut Option<std::io::BufWriter<std::fs::File>>,
) -> Option<i32> {
    let mut out_buf: Vec<u8> = Vec::new();
    let mut err_buf: Vec<u8> = Vec::new();
    let mut wav_failed = false;
    while let Some(event) = rx.recv().await {
        match event {
            CommandEvent::Stdout(bytes) => {
                out_buf.extend_from_slice(&bytes);
                drain_lines(&mut out_buf, |line| {
                    if let Some(pcm) = decode_pcm(line) {
                        if let Some(a) = act.as_mut() {
                            use std::io::Write;
                            let (m, sy) = decode_levels(line);
                            let mut b = [0u8; 8];
                            b[..4].copy_from_slice(&m.to_le_bytes());
                            b[4..].copy_from_slice(&sy.to_le_bytes());
                            if a.write_all(&b).is_err() {
                                *act = None;
                            }
                        }
                        if let Err(e) = wav.write_pcm(&pcm) {
                            if !wav_failed {
                                tracing::error!("audio: WAV write failed: {e}");
                                wav_failed = true;
                            }
                        }
                    }
                });
                if out_buf.len() > MAX_LINE {
                    tracing::warn!("audio: dropping {} bytes of unterminated stdout", out_buf.len());
                    out_buf.clear();
                }
            }
            CommandEvent::Stderr(bytes) => {
                err_buf.extend_from_slice(&bytes);
                drain_lines(&mut err_buf, |line| handle_status(app, line));
                if err_buf.len() > MAX_LINE {
                    err_buf.clear();
                }
            }
            CommandEvent::Error(e) => tracing::warn!("audio: sidecar error: {e}"),
            CommandEvent::Terminated(p) => {
                tracing::info!("audio: sidecar terminated (code {:?}, signal {:?})", p.code, p.signal);
                return p.code;
            }
            _ => {}
        }
    }
    None
}

/// Split `buf` on newlines, invoking `cb` per complete line; keep the remainder.
pub(crate) fn drain_lines(buf: &mut Vec<u8>, mut cb: impl FnMut(&[u8])) {
    let mut start = 0;
    while let Some(pos) = buf[start..].iter().position(|&b| b == b'\n') {
        let end = start + pos;
        cb(&buf[start..end]);
        start = end + 1;
    }
    if start > 0 {
        buf.drain(..start);
    }
}

/// `rec-123.wav` → `rec-123.act` (per-frame mic/system levels).
pub fn act_path(wav_path: &str) -> String {
    match wav_path.strip_suffix(".wav") {
        Some(stem) => format!("{stem}.act"),
        None => format!("{wav_path}.act"),
    }
}

/// Mic / system RMS carried on a pcm line (0 when absent: older sidecar).
pub(crate) fn decode_levels(line: &[u8]) -> (f32, f32) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return (0.0, 0.0) };
    let f = |k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
    (f("m"), f("s"))
}

/// A `{"kind":"pcm","b64":...}` line → raw PCM bytes. Odd-length payloads are
/// trimmed so a torn frame can't misalign every later Int16 sample.
pub(crate) fn decode_pcm(line: &[u8]) -> Option<Vec<u8>> {
    let v = serde_json::from_slice::<Value>(line).ok()?;
    if v.get("kind").and_then(|k| k.as_str()) != Some("pcm") {
        return None;
    }
    let b64 = v.get("b64").and_then(|b| b.as_str())?;
    let mut pcm = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    if pcm.len() % 2 == 1 {
        pcm.pop();
    }
    Some(pcm)
}

/// A sidecar stderr line (status/level/error JSON) → log + UI events.
fn handle_status(app: &AppHandle, line: &[u8]) {
    let Ok(v) = serde_json::from_slice::<Value>(line) else {
        return;
    };
    match v.get("kind").and_then(|k| k.as_str()) {
        Some("level") => {
            if let Some(rms) = v.get("rms").and_then(|r| r.as_f64()) {
                let _ = app.emit(events::RECORDING_LEVEL, serde_json::json!({ "rms": rms }));
            }
        }
        Some("status") | Some("ready") | Some("error") => {
            tracing::info!("audiocap: {}", String::from_utf8_lossy(line));
            let _ = app.emit(events::RECORDING_STATUS, v);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_lines_keeps_partial_tail() {
        let mut buf = b"a\nbb\ncc".to_vec();
        let mut got = vec![];
        drain_lines(&mut buf, |l| got.push(l.to_vec()));
        assert_eq!(got, vec![b"a".to_vec(), b"bb".to_vec()]);
        assert_eq!(buf, b"cc");
    }

    #[test]
    fn decode_pcm_accepts_frames_and_rejects_others() {
        let b64 = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3, 4]);
        let line = format!(r#"{{"kind":"pcm","b64":"{b64}"}}"#);
        assert_eq!(decode_pcm(line.as_bytes()), Some(vec![1, 2, 3, 4]));
        assert_eq!(decode_pcm(br#"{"kind":"level","rms":0.1}"#), None);
        assert_eq!(decode_pcm(b"not json"), None);
        assert_eq!(decode_pcm(br#"{"kind":"pcm","b64":"%%%"}"#), None);
    }

    #[test]
    fn decode_pcm_trims_odd_length() {
        let b64 = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3]);
        let line = format!(r#"{{"kind":"pcm","b64":"{b64}"}}"#);
        assert_eq!(decode_pcm(line.as_bytes()), Some(vec![1, 2]));
    }

    #[test]
    fn exit_after_user_stop_finishes() {
        assert_eq!(on_exit(false, 0), OnExit::Finish);
        assert_eq!(on_exit(false, MAX_RESTARTS), OnExit::Finish);
    }

    #[test]
    fn unexpected_exit_restarts_with_backoff_then_gives_up() {
        assert_eq!(on_exit(true, 0), OnExit::Restart(Duration::from_millis(500)));
        assert_eq!(on_exit(true, 1), OnExit::Restart(Duration::from_millis(1000)));
        assert_eq!(on_exit(true, 2), OnExit::Restart(Duration::from_millis(2000)));
        assert_eq!(on_exit(true, MAX_RESTARTS), OnExit::GiveUp);
    }
}
