//! CalendarSource — upcoming meetings from any mix of three sources:
//!
//! * **Mac Calendar** (`apple`, EventKit): whatever macOS Calendar already
//!   syncs. One permission click. Recommended default.
//! * **Calendar address** (`ics`): a secret iCal/ICS subscription URL from
//!   Google, Outlook or iCloud. Read-only, no OAuth, never expires weekly.
//! * **Google account** (`google`, OAuth PKCE with the user's own client):
//!   also enables emailing notes via Gmail.
//!
//! Each source is fetched independently. One broken source never hides the
//! others' meetings; its failure is recorded as a per-source status
//! (`ok` / `needs_reconnect` / `error`) with a plain-English message that the
//! UI shows next to it. All secrets (ICS addresses, OAuth tokens) live in the
//! Keychain via `keychain.rs`.

pub mod apple;
pub mod error;
pub mod google;
pub mod ics;
pub mod links;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use crate::keychain;
use error::{CalendarError, SourceState};

/// Keychain key holding the JSON list of non-Google sources.
const SOURCES_KEY: &str = "calendar_sources";
/// Re-use a downloaded ICS feed for this long (several hooks poll at once).
const ICS_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    pub id: String,
    pub title: String,
    pub start_ts: i64, // epoch ms
    pub end_ts: i64,
    pub link: Option<String>,
    pub platform: Option<String>,
    pub attendees: Vec<String>,
    /// Attendee email addresses (excludes self) — recipients for emailed notes.
    pub attendee_emails: Vec<String>,
    /// Label of the source this came from (account email or calendar name).
    pub account: String,
    pub auto_record: String,
}

// ---- Source store -------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredSource {
    Ics { id: String, label: String, url: String },
    Apple,
}

fn load_sources() -> Vec<StoredSource> {
    keychain::get(SOURCES_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_sources(list: &[StoredSource]) -> Result<(), CalendarError> {
    let json = serde_json::to_string(list).map_err(|e| CalendarError::Other(e.to_string()))?;
    keychain::set(SOURCES_KEY, &json)
        .map_err(|e| CalendarError::Other(format!("Couldn't save to the Keychain: {e}")))
}

/// What the UI lists under "Connected calendars".
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub id: String,
    /// "apple" | "ics" | "google"
    pub kind: String,
    pub label: String,
    pub state: SourceState,
    /// Plain-English problem + fix, when state isn't ok.
    pub message: Option<String>,
    pub last_sync_ms: Option<i64>,
    pub event_count: Option<usize>,
}

#[derive(Clone)]
struct Status {
    state: SourceState,
    message: Option<String>,
    last_sync_ms: Option<i64>,
    event_count: Option<usize>,
}

fn statuses() -> &'static Mutex<HashMap<String, Status>> {
    static S: OnceLock<Mutex<HashMap<String, Status>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_status(id: &str, result: Result<usize, &CalendarError>) {
    let status = match result {
        Ok(n) => Status {
            state: SourceState::Ok,
            message: None,
            last_sync_ms: Some(chrono::Utc::now().timestamp_millis()),
            event_count: Some(n),
        },
        Err(e) => {
            let prev = statuses().lock().ok().and_then(|m| m.get(id).cloned());
            Status {
                state: e.state(),
                message: Some(e.to_string()),
                last_sync_ms: prev.as_ref().and_then(|p| p.last_sync_ms),
                event_count: None,
            }
        }
    };
    if let Ok(mut m) = statuses().lock() {
        m.insert(id.to_string(), status);
    }
}

fn clear_status(id: &str) {
    if let Ok(mut m) = statuses().lock() {
        m.remove(id);
    }
}

fn ics_cache() -> &'static Mutex<HashMap<String, (Instant, String)>> {
    static C: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn fetch_ics_cached(url: &str) -> Result<String, CalendarError> {
    if let Ok(c) = ics_cache().lock() {
        if let Some((at, body)) = c.get(url) {
            if at.elapsed() < ICS_CACHE_TTL {
                return Ok(body.clone());
            }
        }
    }
    let body = ics::fetch(url).await?;
    if let Ok(mut c) = ics_cache().lock() {
        c.insert(url.to_string(), (Instant::now(), body.clone()));
    }
    Ok(body)
}

fn google_id(email: &str) -> String {
    format!("google:{email}")
}

fn source_infos() -> Vec<SourceInfo> {
    let st = statuses().lock().map(|m| m.clone()).unwrap_or_default();
    let mk = |id: String, kind: &str, label: String| {
        let s = st.get(&id);
        SourceInfo {
            kind: kind.into(),
            label,
            state: s.map(|s| s.state).unwrap_or(SourceState::Unknown),
            message: s.and_then(|s| s.message.clone()),
            last_sync_ms: s.and_then(|s| s.last_sync_ms),
            event_count: s.and_then(|s| s.event_count),
            id,
        }
    };
    let mut out = Vec::new();
    for s in load_sources() {
        match s {
            StoredSource::Apple => {
                let mut info = mk("apple".into(), "apple", "Mac Calendar".into());
                // Permission can be revoked in System Settings at any time.
                if apple::access() != apple::Access::Granted {
                    info.state = SourceState::NeedsReconnect;
                    info.message = Some(apple::denied_error().to_string());
                }
                out.push(info);
            }
            StoredSource::Ics { id, label, .. } => out.push(mk(id, "ics", label)),
        }
    }
    for a in google::load_accounts() {
        out.push(mk(google_id(&a.email), "google", a.email));
    }
    out
}

// ---- Commands: status ------------------------------------------------------------

/// Every connected calendar with its last known health. No network.
#[tauri::command]
pub fn calendar_sources() -> Vec<SourceInfo> {
    source_infos()
}

/// Connected Google account emails (Gmail "from" picker).
#[tauri::command]
pub fn calendar_accounts() -> Vec<String> {
    google::load_accounts().into_iter().map(|a| a.email).collect()
}

/// True when at least one calendar source is configured.
#[tauri::command]
pub fn calendar_connected() -> bool {
    !load_sources().is_empty() || !google::load_accounts().is_empty()
}

// ---- Commands: Mac Calendar ------------------------------------------------------

#[tauri::command]
pub fn calendar_apple_access() -> apple::Access {
    apple::access()
}

/// Ask macOS for Calendar access (shows the system prompt the first time) and,
/// when granted, add the Mac Calendar source.
#[tauri::command]
pub async fn calendar_apple_enable() -> Result<apple::Access, String> {
    let access = tauri::async_runtime::spawn_blocking(apple::request_access)
        .await
        .map_err(|e| e.to_string())?
        .map_err(String::from)?;
    if access == apple::Access::Granted {
        let mut list = load_sources();
        if !list.iter().any(|s| matches!(s, StoredSource::Apple)) {
            list.insert(0, StoredSource::Apple);
            save_sources(&list).map_err(String::from)?;
        }
        clear_status("apple");
    }
    Ok(access)
}

/// Open System Settings → Privacy & Security → Calendars.
#[tauri::command]
pub fn calendar_open_privacy(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
            None::<&str>,
        )
        .map_err(|e| e.to_string())
}

/// Hosts the setup guide may open in the browser.
const GUIDE_HOSTS: &[&str] = &[
    "console.cloud.google.com",
    "calendar.google.com",
    "support.google.com",
    "outlook.live.com",
    "outlook.office.com",
    "outlook.office365.com",
    "www.icloud.com",
    "support.apple.com",
];

fn is_guide_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    GUIDE_HOSTS.contains(&host)
}

/// Open a setup-guide link (Google Cloud console, calendar settings pages) in
/// the default browser. Only allow-listed https hosts.
#[tauri::command]
pub fn calendar_open_url(app: AppHandle, url: String) -> Result<(), String> {
    if !is_guide_url(&url) {
        return Err("That link can't be opened from here.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

// ---- Commands: ICS address -------------------------------------------------------

/// Validate a pasted calendar address (downloads + parses it), then save it.
/// Returns the new source so the wizard can show "Connected · N meetings".
#[tauri::command]
pub async fn calendar_add_ics(url: String, label: Option<String>) -> Result<SourceInfo, String> {
    let url = ics::normalize_url(&url).map_err(String::from)?;
    let body = ics::fetch(&url).await.map_err(String::from)?;
    let now = chrono::Utc::now();
    let events = ics::parse(
        &body,
        now.timestamp_millis(),
        (now + chrono::Duration::days(14)).timestamp_millis(),
        None,
    )
    .map_err(String::from)?;

    let mut list = load_sources();
    let existing = list.iter().find_map(|s| match s {
        StoredSource::Ics { id, url: u, .. } if *u == url => Some(id.clone()),
        _ => None,
    });
    let label = label
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| ics::label_from_url(&url));
    let id = match existing {
        Some(id) => {
            for s in list.iter_mut() {
                if let StoredSource::Ics { id: sid, label: l, .. } = s {
                    if *sid == id {
                        *l = label.clone();
                    }
                }
            }
            id
        }
        None => {
            let mut buf = [0u8; 6];
            getrandom::getrandom(&mut buf).map_err(|e| e.to_string())?;
            let id = format!("ics:{}", buf.iter().map(|b| format!("{b:02x}")).collect::<String>());
            list.push(StoredSource::Ics { id: id.clone(), label: label.clone(), url: url.clone() });
            id
        }
    };
    save_sources(&list).map_err(String::from)?;
    if let Ok(mut c) = ics_cache().lock() {
        c.insert(url, (Instant::now(), body));
    }
    set_status(&id, Ok(events.len()));
    source_infos()
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| "Saved, but couldn't read it back. Reopen Settings.".to_string())
}

/// Replace a dead ICS address in place (keeps the label and id).
#[tauri::command]
pub async fn calendar_update_ics(id: String, url: String) -> Result<SourceInfo, String> {
    let label = load_sources().into_iter().find_map(|s| match s {
        StoredSource::Ics { id: sid, label, .. } if sid == id => Some(label),
        _ => None,
    });
    calendar_remove_source(id).await?;
    calendar_add_ics(url, label).await
}

/// Remove any source: "apple", "ics:…" or "google:<email>".
#[tauri::command]
pub async fn calendar_remove_source(id: String) -> Result<(), String> {
    if let Some(email) = id.strip_prefix("google:") {
        google::remove_account(email).map_err(String::from)?;
    } else {
        let mut list = load_sources();
        list.retain(|s| match s {
            StoredSource::Apple => id != "apple",
            StoredSource::Ics { id: sid, .. } => *sid != id,
        });
        save_sources(&list).map_err(String::from)?;
    }
    clear_status(&id);
    Ok(())
}

// ---- Commands: Google ------------------------------------------------------------

/// Google sign-in in the browser (also used for Reconnect: re-signing into the
/// same account replaces its dead tokens).
#[tauri::command]
pub async fn calendar_connect(app: AppHandle) -> Result<(), String> {
    let email = google::connect(&app).await.map_err(String::from)?;
    clear_status(&google_id(&email));
    Ok(())
}

#[tauri::command]
pub fn calendar_cancel_connect() {
    google::cancel_connect();
}

/// Disconnect one Google account by email, or all Google accounts when None.
#[tauri::command]
pub async fn calendar_disconnect(email: Option<String>) -> Result<(), String> {
    match email {
        Some(e) => {
            clear_status(&google_id(&e));
            google::remove_account(&e).map_err(String::from)
        }
        None => google::remove_all().map_err(String::from),
    }
}

/// Valid access token for a Google account (Gmail send).
pub async fn account_token(email: &str) -> Result<String, String> {
    google::account_token(email).await.map_err(String::from)
}

/// Email of the first connected Google account (Gmail "from" default).
pub fn first_account_email() -> Option<String> {
    google::load_accounts().into_iter().next().map(|a| a.email)
}

// ---- Commands: events ------------------------------------------------------------

#[tauri::command]
pub async fn calendar_upcoming() -> Result<Vec<CalendarEvent>, String> {
    let now = chrono::Utc::now();
    aggregate_events(now, now + chrono::Duration::days(14))
        .await
        .map_err(String::from)
}

/// Best-effort attendee emails for a finished meeting, matched by title across a
/// recent + upcoming window over ALL sources. Empty when nothing matches.
#[tauri::command]
pub async fn calendar_attendees(title: String) -> Result<Vec<String>, String> {
    let needle = title.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(vec![]);
    }
    let now = chrono::Utc::now();
    let events = aggregate_events(now - chrono::Duration::days(2), now + chrono::Duration::days(14))
        .await
        .unwrap_or_default();
    let now_ms = now.timestamp_millis();
    let mut best: Option<(&CalendarEvent, i64)> = None;
    for e in &events {
        if e.attendee_emails.is_empty() {
            continue;
        }
        let t = e.title.to_lowercase();
        if t == needle || t.contains(&needle) || needle.contains(&t) {
            let dist = (e.start_ts - now_ms).abs();
            if best.map(|(_, d)| dist < d).unwrap_or(true) {
                best = Some((e, dist));
            }
        }
    }
    Ok(best.map(|(e, _)| e.attendee_emails.clone()).unwrap_or_default())
}

/// Display names of the other attendees of the meeting a note was recorded
/// in: the event whose title matches, nearest `at_ms` (±1 day); else the
/// event running at `at_ms` (15 min slack). Emails become names
/// ("vineet.shah@x.com" → "Vineet Shah"). Empty when nothing matches.
pub async fn roster_for(title: &str, at_ms: i64) -> Vec<String> {
    let Some(at) = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(at_ms) else { return vec![] };
    let events = aggregate_events(at - chrono::Duration::days(1), at + chrono::Duration::days(1))
        .await
        .unwrap_or_default();
    pick_roster(&events, title, at_ms)
}

pub(crate) fn pick_roster(events: &[CalendarEvent], title: &str, at_ms: i64) -> Vec<String> {
    let needle = title.trim().to_lowercase();
    let by_title = (!needle.is_empty())
        .then(|| {
            events
                .iter()
                .filter(|e| {
                    let t = e.title.to_lowercase();
                    !t.is_empty() && (t == needle || t.contains(&needle) || needle.contains(&t))
                })
                .min_by_key(|e| (e.start_ts - at_ms).abs())
        })
        .flatten();
    const SLACK: i64 = 15 * 60 * 1000;
    let ev = by_title.or_else(|| {
        events
            .iter()
            .filter(|e| e.start_ts - SLACK <= at_ms && at_ms <= e.end_ts + SLACK && !e.attendees.is_empty())
            .min_by_key(|e| (e.start_ts - at_ms).abs())
    });
    let mut out: Vec<String> = Vec::new();
    for a in ev.map(|e| e.attendees.as_slice()).unwrap_or(&[]) {
        let n = name_of(a);
        if !n.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
            out.push(n);
        }
    }
    out
}

fn name_of(attendee: &str) -> String {
    let a = attendee.trim();
    let Some((local, _)) = a.split_once('@') else { return a.to_string() };
    local
        .split(['.', '_', '-'])
        .filter(|p| !p.is_empty() && !p.chars().all(|c| c.is_ascii_digit()))
        .map(|p| {
            let mut c = p.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn tag(mut evs: Vec<CalendarEvent>, prefix: &str, label: &str) -> Vec<CalendarEvent> {
    for e in evs.iter_mut() {
        e.account = label.to_string();
        e.id = format!("{prefix}:{}", e.id);
    }
    evs
}

/// Fetch every source (independently), record per-source status, merge.
async fn aggregate_events(
    from: chrono::DateTime<chrono::Utc>,
    to: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<CalendarEvent>, CalendarError> {
    let sources = load_sources();
    let accounts = google::load_accounts();
    if sources.is_empty() && accounts.is_empty() {
        return Err(CalendarError::NotConnected);
    }
    let (from_ms, to_ms) = (from.timestamp_millis(), to.timestamp_millis());
    let (tmin, tmax) = (from.to_rfc3339(), to.to_rfc3339());

    // Non-Google sources run concurrently.
    let other = futures_util::future::join_all(sources.into_iter().map(|s| async move {
        match s {
            StoredSource::Apple => {
                let r = apple::events(from_ms, to_ms).await;
                ("apple".to_string(), r.map(|e| tag(e, "apple", "Mac Calendar")))
            }
            StoredSource::Ics { id, label, url } => {
                let r = match fetch_ics_cached(&url).await {
                    Ok(body) => ics::parse(&body, from_ms, to_ms, Some(&label)),
                    Err(e) => Err(e),
                };
                let r = r.map(|e| tag(e, &id, &label));
                (id, r)
            }
        }
    }));
    // Google accounts refresh sequentially: each refresh rewrites the shared
    // Keychain account list, so concurrent refreshes would race.
    let google_fut = async {
        let mut res = Vec::new();
        for a in &accounts {
            let r = google::fetch_account(&a.email, &tmin, &tmax).await;
            // Keep the old "<email>:<id>" ids so per-meeting auto-record
            // choices made before this change still apply.
            res.push((google_id(&a.email), r.map(|e| tag(e, &a.email, &a.email))));
        }
        res
    };
    let (other, google_res) = futures_util::join!(other, google_fut);

    let mut all: Vec<CalendarEvent> = Vec::new();
    let mut first_err: Option<CalendarError> = None;
    let mut any_ok = false;
    for (id, r) in other.into_iter().chain(google_res) {
        match r {
            Ok(evs) => {
                set_status(&id, Ok(evs.len()));
                any_ok = true;
                all.extend(evs);
            }
            Err(e) => {
                tracing::warn!("calendar: source {id} failed: {e}");
                set_status(&id, Err(&e));
                first_err.get_or_insert(e);
            }
        }
    }
    if !any_ok {
        if let Some(e) = first_err {
            return Err(e);
        }
    }
    Ok(merge(all))
}

/// Sort by start and drop duplicates of the same meeting seen through two
/// sources (e.g. Mac Calendar and a Google address). Keeps the copy that has
/// a video link, then the one with more attendee emails.
fn merge(mut all: Vec<CalendarEvent>) -> Vec<CalendarEvent> {
    all.sort_by_key(|e| e.start_ts);
    let mut out: Vec<CalendarEvent> = Vec::with_capacity(all.len());
    let mut index: HashMap<(String, i64), usize> = HashMap::new();
    for e in all {
        let key = (e.title.trim().to_lowercase(), e.start_ts);
        match index.get(&key) {
            Some(&i) => {
                let cur = &out[i];
                let better = (e.link.is_some() && cur.link.is_none())
                    || (e.link.is_some() == cur.link.is_some()
                        && e.attendee_emails.len() > cur.attendee_emails.len());
                if better {
                    out[i] = e;
                }
            }
            None => {
                index.insert(key, out.len());
                out.push(e);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(title: &str, start: i64, link: Option<&str>) -> CalendarEvent {
        CalendarEvent {
            id: format!("{title}{start}"),
            title: title.into(),
            start_ts: start,
            end_ts: start + 1,
            link: link.map(str::to_string),
            platform: None,
            attendees: vec![],
            attendee_emails: vec![],
            account: String::new(),
            auto_record: "ask".into(),
        }
    }

    #[test]
    fn guide_urls_allowlisted() {
        assert!(is_guide_url("https://console.cloud.google.com/auth/clients/create"));
        assert!(!is_guide_url("http://console.cloud.google.com/"));
        assert!(!is_guide_url("https://console.cloud.google.com.evil.com/"));
        assert!(!is_guide_url("file:///etc/passwd"));
    }

    #[test]
    fn merge_dedups_and_prefers_linked_copy() {
        let out = merge(vec![
            ev("Sync", 10, None),
            ev("Other", 5, None),
            ev("sync ", 10, Some("https://zoom.us/j/1")),
        ]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].title, "Other");
        assert_eq!(out[1].link.as_deref(), Some("https://zoom.us/j/1"));
    }

    #[test]
    fn stored_source_roundtrip() {
        let list = vec![
            StoredSource::Apple,
            StoredSource::Ics { id: "ics:1".into(), label: "Work".into(), url: "https://x/y.ics".into() },
        ];
        let json = serde_json::to_string(&list).unwrap_or_default();
        let back: Vec<StoredSource> = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back.len(), 2);
        assert!(json.contains("\"kind\":\"apple\""));
    }

    #[test]
    fn status_records_error_without_losing_last_sync() {
        set_status("t1", Ok(3));
        set_status("t1", Err(&CalendarError::NeedsReconnect("x".into())));
        let s = statuses().lock().ok().and_then(|m| m.get("t1").cloned());
        let s = s.expect("status");
        assert_eq!(s.state, SourceState::NeedsReconnect);
        assert!(s.last_sync_ms.is_some());
        assert_eq!(s.message.as_deref(), Some("x"));
    }
}

#[cfg(test)]
mod roster_tests {
    use super::*;

    fn ev(title: &str, start: i64, end: i64, people: &[&str]) -> CalendarEvent {
        CalendarEvent {
            id: title.into(), title: title.into(), start_ts: start, end_ts: end, link: None, platform: None,
            attendees: people.iter().map(|s| s.to_string()).collect(), attendee_emails: vec![],
            account: String::new(), auto_record: "ask".into(),
        }
    }

    #[test]
    fn matches_title_then_time_and_names_emails() {
        let evs = vec![
            ev("Pricing review", 1_000_000, 4_600_000, &["Rahul Shah", "priya.k@x.com"]),
            ev("Standup", 9_000_000, 9_900_000, &["Amit"]),
        ];
        assert_eq!(pick_roster(&evs, "pricing review", 0), vec!["Rahul Shah", "Priya K"]);
        // Untitled note recorded during the standup.
        assert_eq!(pick_roster(&evs, "", 9_100_000), vec!["Amit"]);
        assert!(pick_roster(&evs, "", 50_000_000).is_empty());
    }
}
