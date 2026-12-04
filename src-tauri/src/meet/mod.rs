//! Meeting speaker names: one in-memory buffer of speaker-change events, fed by
//! two sources.
//!
//! - Google Meet: the Glyph Meet extension (extension/meet) reads who is
//!   speaking from Meet's live captions and posts speaker changes to this tiny
//!   local server (127.0.0.1 only, extension origins only).
//! - Zoom / Microsoft Teams desktop: `audiocap --speakers` reads the meeting
//!   window through the macOS Accessibility API while recording; `audio` parses
//!   its stdout lines with [`ingest_sidecar_line`].
//!
//! When a recording stops the events are saved beside the WAV as
//! `rec-<ts>.meet.json` (name kept for compatibility, whatever the app), and
//! after transcription `transcript::meet` turns them into per-line names.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const PORT: u16 = 47821;
/// Keep at most this much history (a long meeting plus slack).
const KEEP_MS: i64 = 6 * 60 * 60 * 1000;
const MAX_BODY: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ev {
    /// Epoch ms when this person started speaking (caption appeared).
    pub t: i64,
    pub name: String,
    /// The Glyph user themself ("You" in Meet's captions).
    #[serde(default, rename = "self")]
    pub is_self: bool,
    /// Source app: absent = Google Meet captions; "zoom" / "teams" = the
    /// Accessibility reader (no caption lag).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

#[derive(Default)]
struct Buf {
    events: VecDeque<Ev>,
    /// Participant name → last time seen (epoch ms).
    participants: BTreeMap<String, i64>,
}

static BUF: Mutex<Option<Buf>> = Mutex::new(None);
/// Whether Glyph is recording (shown in the extension popup).
pub static RECORDING: AtomicBool = AtomicBool::new(false);
fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Saved {
    pub events: Vec<Ev>,
    pub participants: Vec<String>,
}

#[derive(Deserialize)]
struct Post {
    #[serde(default)]
    events: Vec<Ev>,
    #[serde(default)]
    participants: Vec<String>,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn ingest(p: Post) {
    let Ok(mut g) = BUF.lock() else { return };
    let b = g.get_or_insert_with(Buf::default);
    let now = now_ms();
    for e in p.events {
        let name = e.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            continue;
        }
        // Same speaker repeated = still talking (keeps their span alive);
        // drop only near-duplicates.
        if b.events.back().map_or(true, |l| l.name != name || l.is_self != e.is_self || e.t - l.t >= 2_000) {
            b.events.push_back(Ev { t: e.t, name: name.to_string(), is_self: e.is_self, app: e.app.clone() });
        }
    }
    for n in p.participants {
        let n = n.trim();
        if !n.is_empty() && n.chars().count() <= 80 {
            b.participants.insert(n.to_string(), now);
        }
    }
    while b.events.front().is_some_and(|e| e.t < now - KEEP_MS) {
        b.events.pop_front();
    }
    b.participants.retain(|_, t| *t >= now - KEEP_MS);
}

/// One stdout line of `audiocap --speakers` → the buffer. Returns true when
/// it was a speaker / participants event.
pub fn ingest_sidecar_line(line: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return false };
    let app = v.get("app").and_then(|a| a.as_str()).map(str::to_string);
    match v.get("evt").and_then(|e| e.as_str()) {
        Some("speaker") => {
            let (Some(t), Some(name)) = (v.get("t").and_then(|t| t.as_i64()), v.get("name").and_then(|n| n.as_str()))
            else {
                return false;
            };
            let is_self = v.get("self").and_then(|s| s.as_bool()).unwrap_or(false);
            ingest(Post { events: vec![Ev { t, name: name.to_string(), is_self, app }], participants: vec![] });
            true
        }
        Some("participants") => {
            let names = v
                .get("names")
                .and_then(|n| n.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            ingest(Post { events: vec![], participants: names });
            true
        }
        Some("status") => {
            tracing::info!("speakers: {}", String::from_utf8_lossy(line));
            false
        }
        _ => false,
    }
}

/// `rec-123.wav` → `rec-123.meet.json`.
pub fn meet_path(wav_path: &str) -> String {
    format!("{}.meet.json", wav_path.strip_suffix(".wav").unwrap_or(wav_path))
}

/// Recording start (epoch ms) from its file name `rec-<ms>.wav`.
pub fn wav_start_ms(wav_path: &str) -> Option<i64> {
    let name = std::path::Path::new(wav_path).file_stem()?.to_str()?;
    name.strip_prefix("rec-")?.parse().ok()
}

/// Called when a recording stops: save the Meet events that fall inside it.
pub fn save_for_recording(wav_path: &str) {
    let Some(start) = wav_start_ms(wav_path) else { return };
    let end = now_ms();
    let saved = {
        let Ok(g) = BUF.lock() else { return };
        let Some(b) = g.as_ref() else { return };
        // The speaker at the start is whoever spoke last before it.
        let mut events: Vec<Ev> = Vec::new();
        if let Some(prev) = b.events.iter().filter(|e| e.t < start).last() {
            events.push(Ev { t: start, ..prev.clone() });
        }
        events.extend(b.events.iter().filter(|e| e.t >= start && e.t <= end).cloned());
        let participants = b
            .participants
            .iter()
            .filter(|(_, t)| **t >= start)
            .map(|(n, _)| n.clone())
            .collect();
        Saved { events, participants }
    };
    if saved.events.is_empty() && saved.participants.is_empty() {
        return;
    }
    match serde_json::to_string(&saved) {
        Ok(json) => {
            if let Err(e) = std::fs::write(meet_path(wav_path), json) {
                tracing::warn!("meet: save failed: {e}");
            } else {
                tracing::info!("meet: saved {} speaker changes for {wav_path}", saved.events.len());
            }
        }
        Err(e) => tracing::warn!("meet: encode failed: {e}"),
    }
}

pub fn load(wav_path: &str) -> Option<Saved> {
    let s = std::fs::read_to_string(meet_path(wav_path)).ok()?;
    serde_json::from_str(&s).ok()
}

// ---- server ---------------------------------------------------------------

/// Start the local server on a background thread. Failure (port in use) is
/// logged and ignored: Glyph works without Meet names.
pub fn start() {
    std::thread::spawn(move || {
        let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("meet: server not started on {PORT}: {e}");
                return;
            }
        };
        tracing::info!("meet: listening on 127.0.0.1:{PORT}");
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            if let Err(e) = handle(stream) {
                tracing::debug!("meet: request error: {e}");
            }
        }
    });
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut len = 0usize;
    let mut origin = String::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let low = h.to_ascii_lowercase();
        if let Some(v) = low.strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
        if low.starts_with("origin:") {
            origin = h[7..].trim().to_string();
        }
    }
    // Only the extension may talk to us (never a web page).
    let allowed = origin.is_empty() || origin.starts_with("chrome-extension://");
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (status, body) = if !allowed {
        ("403 Forbidden", "{}".to_string())
    } else if method == "OPTIONS" {
        ("204 No Content", String::new())
    } else if method == "GET" && path == "/meet/ping" {
        ("200 OK", format!("{{\"ok\":true,\"app\":\"glyph\",\"recording\":{}}}", recording()))
    } else if method == "POST" && path == "/meet/events" && len <= MAX_BODY {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        match serde_json::from_slice::<Post>(&buf) {
            Ok(p) => {
                ingest(p);
                ("200 OK", format!("{{\"ok\":true,\"recording\":{}}}", recording()))
            }
            Err(_) => ("400 Bad Request", "{}".to_string()),
        }
    } else {
        ("404 Not Found", "{}".to_string())
    };
    let cors = if origin.is_empty() { String::new() } else {
        format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Methods: GET, POST\r\nAccess-Control-Allow-Headers: content-type\r\n")
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{cors}Connection: close\r\n\r\n{body}",
        body.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_start() {
        assert_eq!(meet_path("/x/rec-1700.wav"), "/x/rec-1700.meet.json");
        assert_eq!(wav_start_ms("/x/rec-1700.wav"), Some(1700));
        assert_eq!(wav_start_ms("/x/other.wav"), None);
    }

    #[test]
    fn sidecar_lines_feed_the_buffer() {
        let t = now_ms();
        let line = format!(r#"{{"evt":"speaker","t":{t},"name":"Zed Quinn","self":false,"app":"zoom"}}"#);
        assert!(ingest_sidecar_line(line.as_bytes()));
        assert!(ingest_sidecar_line(br#"{"evt":"participants","names":["Zed Quinn","Yo Ra"],"app":"teams"}"#));
        assert!(!ingest_sidecar_line(br#"{"evt":"status","ax":"denied"}"#));
        assert!(!ingest_sidecar_line(b"garbage"));
        let g = BUF.lock().unwrap();
        let b = g.as_ref().unwrap();
        assert!(b.events.iter().any(|e| e.name == "Zed Quinn" && e.app.as_deref() == Some("zoom")));
        assert!(b.participants.contains_key("Yo Ra"));
    }
}
