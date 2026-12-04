//! Google Calendar via OAuth 2.0 for desktop apps: PKCE + loopback redirect,
//! system browser, tokens in the Keychain (SPEC §8). The user brings their own
//! Google Cloud OAuth client (Settings → Google setup guide). Multiple accounts
//! are supported; each is stored in one Keychain JSON list. Gmail sending
//! reuses these tokens (`account_token`).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use super::error::{from_google_api_status, from_google_token_error, from_reqwest, CalendarError};
use super::{links, CalendarEvent};
use crate::keychain;

const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const USERINFO_ENDPOINT: &str = "https://www.googleapis.com/oauth2/v3/userinfo";
// openid+email identifies which account this is (for the picker + Gmail "from");
// calendar.readonly to list meetings; gmail.send to email finished notes.
const SCOPE: &str = "openid email https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/gmail.send";
/// Keychain key holding the JSON array of connected accounts.
const ACCOUNTS_KEY: &str = "google_accounts";
/// Legacy single-account key (pre multi-account). Cleaned up on first connect.
const LEGACY_TOKENS_KEY: &str = "google_tokens";
/// How long to wait for the user to finish signing in in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

static CANCEL_CONNECT: AtomicBool = AtomicBool::new(false);

/// One connected Google account and its OAuth tokens.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Account {
    pub email: String,
    refresh_token: String,
    access_token: String,
    /// Unix seconds when access_token expires.
    expires_at: u64,
}

#[derive(Default)]
struct Tokens {
    refresh_token: String,
    access_token: String,
    expires_at: u64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn random_b64(len: usize) -> Result<String, CalendarError> {
    let mut buf = vec![0u8; len];
    getrandom::getrandom(&mut buf).map_err(|e| CalendarError::Other(format!("Couldn't start sign-in ({e}).")))?;
    Ok(b64url(&buf))
}

fn client_credentials() -> Result<(String, Option<String>), CalendarError> {
    let id = keychain::get("google_oauth_client_id")
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CalendarError::NeedsReconnect(
                "Google setup isn't finished. Open the Google setup guide and paste your OAuth client ID.".into(),
            )
        })?;
    let secret = keychain::get("google_oauth_client_secret")
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok((id, secret))
}

// ---- Account store ----------------------------------------------------------

pub fn load_accounts() -> Vec<Account> {
    keychain::get(ACCOUNTS_KEY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_accounts(accts: &[Account]) -> Result<(), CalendarError> {
    let json = serde_json::to_string(accts).map_err(|e| CalendarError::Other(e.to_string()))?;
    keychain::set(ACCOUNTS_KEY, &json)
        .map_err(|e| CalendarError::Other(format!("Couldn't save to the Keychain: {e}")))
}

pub fn remove_account(email: &str) -> Result<(), CalendarError> {
    let mut accts = load_accounts();
    accts.retain(|a| a.email != email);
    save_accounts(&accts)
}

pub fn remove_all() -> Result<(), CalendarError> {
    keychain::delete(ACCOUNTS_KEY).map_err(|e| CalendarError::Other(e.to_string()))
}

/// A currently-valid access token for `email`, refreshing (and persisting) if
/// needed. Shared by Calendar fetches + Gmail send.
pub async fn account_token(email: &str) -> Result<String, CalendarError> {
    let (client_id, client_secret) = client_credentials()?;
    let mut accts = load_accounts();
    let idx = accts
        .iter()
        .position(|a| a.email == email)
        .ok_or_else(|| CalendarError::NotConnected)?;

    if accts[idx].expires_at <= now_secs() + 30 || accts[idx].access_token.is_empty() {
        let t = refresh_access(&client_id, client_secret.as_deref(), &accts[idx].refresh_token).await?;
        accts[idx].access_token = t.access_token;
        accts[idx].expires_at = t.expires_at;
        save_accounts(&accts)?;
    }
    Ok(accts[idx].access_token.clone())
}

// ---- OAuth connect ----------------------------------------------------------

pub fn cancel_connect() {
    CANCEL_CONNECT.store(true, Ordering::SeqCst);
}

/// Run the browser sign-in and upsert the account. Returns its email.
pub async fn connect(app: &AppHandle) -> Result<String, CalendarError> {
    let (client_id, client_secret) = client_credentials()?;
    CANCEL_CONNECT.store(false, Ordering::SeqCst);

    let verifier = random_b64(32)?;
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = random_b64(16)?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| CalendarError::Other(format!("Couldn't start sign-in ({e}).")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CalendarError::Other(format!("Couldn't start sign-in ({e}).")))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}");

    let auth_url = format!(
        "{AUTH_ENDPOINT}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent&state={}",
        urlencode(&client_id),
        urlencode(&redirect),
        urlencode(SCOPE),
        challenge,
        state,
    );

    app.opener()
        .open_url(auth_url, None::<&str>)
        .map_err(|e| CalendarError::Other(format!("Couldn't open your browser ({e}).")))?;

    let expected_state = state.clone();
    let code = tauri::async_runtime::spawn_blocking(move || wait_for_code(listener, &expected_state))
        .await
        .map_err(|e| CalendarError::Other(e.to_string()))??;

    let tokens = exchange_code(&client_id, client_secret.as_deref(), &code, &verifier, &redirect).await?;
    let email = fetch_email(&tokens.access_token).await?;

    let mut accts = load_accounts();
    if let Some(a) = accts.iter_mut().find(|a| a.email == email) {
        if !tokens.refresh_token.is_empty() {
            a.refresh_token = tokens.refresh_token;
        }
        a.access_token = tokens.access_token;
        a.expires_at = tokens.expires_at;
    } else {
        accts.push(Account {
            email: email.clone(),
            refresh_token: tokens.refresh_token,
            access_token: tokens.access_token,
            expires_at: tokens.expires_at,
        });
    }
    save_accounts(&accts)?;
    let _ = keychain::delete(LEGACY_TOKENS_KEY);
    Ok(email)
}

async fn fetch_email(access_token: &str) -> Result<String, CalendarError> {
    let resp = reqwest::Client::new()
        .get(USERINFO_ENDPOINT)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| from_reqwest(&e))?;
    if !resp.status().is_success() {
        return Err(from_google_api_status(resp.status().as_u16()));
    }
    let v: Value = resp.json().await.map_err(|e| from_reqwest(&e))?;
    let email = v.get("email").and_then(|e| e.as_str()).unwrap_or("").to_string();
    if email.is_empty() {
        return Err(CalendarError::Other(
            "Google didn't share the account's email. Connect again and allow every permission shown.".into(),
        ));
    }
    Ok(email)
}

// ---- Event fetching ---------------------------------------------------------

/// Events from all of one account's own calendars. Fails (rather than
/// returning an empty list) when the account itself is broken, so the UI can
/// show "needs reconnect" for exactly this account.
pub async fn fetch_account(
    email: &str,
    time_min: &str,
    time_max: &str,
) -> Result<Vec<CalendarEvent>, CalendarError> {
    let token = account_token(email).await?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| from_reqwest(&e))?;
    let cal_ids = match list_calendar_ids(&client, &token).await {
        Ok(ids) => ids,
        Err(e @ CalendarError::NeedsReconnect(_)) => return Err(e),
        Err(e) => {
            tracing::warn!("calendar: calendarList failed for an account: {e}; using primary");
            vec!["primary".to_string()]
        }
    };

    let futs = cal_ids.into_iter().map(|cid| {
        let client = client.clone();
        let token = token.clone();
        async move { fetch_calendar_events(&client, &token, &cid, time_min, time_max).await }
    });
    let results = futures_util::future::join_all(futs).await;
    let mut out = Vec::new();
    let mut first_err = None;
    let mut any_ok = false;
    for r in results {
        match r {
            Ok(evs) => {
                any_ok = true;
                out.extend(evs);
            }
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    if !any_ok {
        if let Some(e) = first_err {
            return Err(e);
        }
    }
    Ok(out)
}

/// The calendars to read: only ones the user OWNS or can WRITE, plus primary.
/// Skips subscribed read-only feeds (holidays, sports) which only add clutter;
/// meeting invites always land on the primary calendar.
async fn list_calendar_ids(client: &reqwest::Client, token: &str) -> Result<Vec<String>, CalendarError> {
    let resp = client
        .get("https://www.googleapis.com/calendar/v3/users/me/calendarList?minAccessRole=writer")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| from_reqwest(&e))?;
    if !resp.status().is_success() {
        return Err(from_google_api_status(resp.status().as_u16()));
    }
    let body: Value = resp.json().await.map_err(|e| from_reqwest(&e))?;
    let items = body.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
    let mut ids: Vec<String> = items
        .iter()
        .filter(|c| {
            matches!(
                c.get("accessRole").and_then(|r| r.as_str()),
                Some("owner") | Some("writer")
            ) && c.get("hidden").and_then(|h| h.as_bool()) != Some(true)
        })
        .filter_map(|c| c.get("id").and_then(|i| i.as_str()).map(String::from))
        .collect();
    if ids.is_empty() {
        ids.push("primary".to_string());
    }
    Ok(ids)
}

async fn fetch_calendar_events(
    client: &reqwest::Client,
    token: &str,
    calendar_id: &str,
    time_min: &str,
    time_max: &str,
) -> Result<Vec<CalendarEvent>, CalendarError> {
    let url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/{}/events?timeMin={}&timeMax={}&singleEvents=true&orderBy=startTime&maxResults=250",
        urlencode(calendar_id),
        urlencode(time_min),
        urlencode(time_max),
    );
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| from_reqwest(&e))?;
    if !resp.status().is_success() {
        return Err(from_google_api_status(resp.status().as_u16()));
    }
    let body: Value = resp.json().await.map_err(|e| from_reqwest(&e))?;
    let items = body.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
    Ok(items.iter().filter_map(parse_event).collect())
}

pub(crate) fn parse_event(e: &Value) -> Option<CalendarEvent> {
    if e.get("status").and_then(|s| s.as_str()) == Some("cancelled") {
        return None;
    }
    let id = e.get("id")?.as_str()?.to_string();
    let title = e
        .get("summary")
        .and_then(|s| s.as_str())
        .unwrap_or("(no title)")
        .to_string();
    let start_ts = parse_time(e.get("start"))?;
    let end_ts = parse_time(e.get("end")).unwrap_or(start_ts);

    let (link, platform) = detect_link(e);
    let guests: Vec<&Value> = e
        .get("attendees")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|a| a.get("self").and_then(|s| s.as_bool()) != Some(true))
                .filter(|a| a.get("resource").and_then(|s| s.as_bool()) != Some(true))
                .collect()
        })
        .unwrap_or_default();
    let attendees = guests
        .iter()
        .filter_map(|a| {
            a.get("displayName")
                .or_else(|| a.get("email"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .collect();
    let attendee_emails = guests
        .iter()
        .filter_map(|a| a.get("email").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();

    Some(CalendarEvent {
        id,
        title,
        start_ts,
        end_ts,
        link,
        platform,
        attendees,
        attendee_emails,
        account: String::new(),
        auto_record: "ask".into(),
    })
}

fn parse_time(node: Option<&Value>) -> Option<i64> {
    let node = node?;
    if let Some(dt) = node.get("dateTime").and_then(|v| v.as_str()) {
        return chrono::DateTime::parse_from_rfc3339(dt).ok().map(|d| d.timestamp_millis());
    }
    if let Some(d) = node.get("date").and_then(|v| v.as_str()) {
        let s = format!("{d}T00:00:00Z");
        return chrono::DateTime::parse_from_rfc3339(&s).ok().map(|d| d.timestamp_millis());
    }
    None
}

/// Meeting link from conferenceData, hangoutLink, location or description.
fn detect_link(e: &Value) -> (Option<String>, Option<String>) {
    if let Some(eps) = e
        .get("conferenceData")
        .and_then(|c| c.get("entryPoints"))
        .and_then(|p| p.as_array())
    {
        for ep in eps {
            if ep.get("entryPointType").and_then(|t| t.as_str()) == Some("video") {
                if let Some(uri) = ep.get("uri").and_then(|u| u.as_str()) {
                    return (Some(uri.to_string()), Some(links::platform_for(uri)));
                }
            }
        }
    }
    if let Some(h) = e.get("hangoutLink").and_then(|v| v.as_str()) {
        return (Some(h.to_string()), Some("Google Meet".into()));
    }
    let loc = e.get("location").and_then(|v| v.as_str()).unwrap_or("");
    let desc = e.get("description").and_then(|v| v.as_str()).unwrap_or("");
    links::detect([loc, desc])
}

async fn exchange_code(
    client_id: &str,
    client_secret: Option<&str>,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<Tokens, CalendarError> {
    let mut params = vec![
        ("client_id", client_id),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect),
    ];
    if let Some(secret) = client_secret {
        params.push(("client_secret", secret));
    }
    token_request(&params, None).await
}

async fn refresh_access(
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
) -> Result<Tokens, CalendarError> {
    if refresh_token.is_empty() {
        return Err(CalendarError::NeedsReconnect("Google sign-in expired. Click Reconnect.".into()));
    }
    let mut params = vec![
        ("client_id", client_id),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ];
    if let Some(secret) = client_secret {
        params.push(("client_secret", secret));
    }
    token_request(&params, Some(refresh_token)).await
}

async fn token_request(params: &[(&str, &str)], keep_refresh: Option<&str>) -> Result<Tokens, CalendarError> {
    let resp = reqwest::Client::new()
        .post(TOKEN_ENDPOINT)
        .form(params)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| from_reqwest(&e))?;
    let status = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        return Err(from_google_token_error(status, &v));
    }
    let refresh = v
        .get("refresh_token")
        .and_then(|t| t.as_str())
        .map(str::to_string)
        .or_else(|| keep_refresh.map(str::to_string))
        .unwrap_or_default();
    Ok(Tokens {
        refresh_token: refresh,
        access_token: v.get("access_token").and_then(|t| t.as_str()).unwrap_or("").to_string(),
        expires_at: now_secs() + v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600),
    })
}

/// Wait on the loopback listener until Google redirects with `?code=`, the
/// user cancels, or the sign-in times out.
fn wait_for_code(listener: TcpListener, expected_state: &str) -> Result<String, CalendarError> {
    listener
        .set_nonblocking(true)
        .map_err(|e| CalendarError::Other(e.to_string()))?;
    let deadline = Instant::now() + SIGN_IN_TIMEOUT;
    loop {
        if CANCEL_CONNECT.load(Ordering::SeqCst) {
            return Err(CalendarError::Cancelled("Sign-in cancelled.".into()));
        }
        if Instant::now() > deadline {
            return Err(CalendarError::Cancelled(
                "Sign-in timed out. Click Connect to try again.".into(),
            ));
        }
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(e) => return Err(CalendarError::Other(e.to_string())),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let n = match stream.read(&mut buf) {
            Ok(n) => n,
            Err(_) => continue,
        };
        let req = String::from_utf8_lossy(&buf[..n]);
        let first = req.lines().next().unwrap_or("");
        let path = first.split_whitespace().nth(1).unwrap_or("");
        let query = path.split('?').nth(1).unwrap_or("");
        let mut code = None;
        let mut got_state = None;
        for pair in query.split('&') {
            let mut kv = pair.splitn(2, '=');
            match (kv.next(), kv.next()) {
                (Some("code"), Some(v)) => code = Some(urldecode(v)),
                (Some("state"), Some(v)) => got_state = Some(urldecode(v)),
                (Some("error"), Some(v)) => {
                    respond(&mut stream, "Glyph was not connected. You can close this tab and try again.");
                    tracing::warn!("calendar: google auth error {v}");
                    return Err(CalendarError::Cancelled(
                        "Google access was not granted. Try again and allow the calendar permission.".into(),
                    ));
                }
                _ => {}
            }
        }
        if code.is_some() || got_state.is_some() {
            if got_state.as_deref() != Some(expected_state) {
                respond(&mut stream, "Something went wrong. Close this tab and try again in Glyph.");
                return Err(CalendarError::Other("Sign-in check failed. Please try again.".into()));
            }
            respond(&mut stream, "Glyph is connected to Google. You can close this tab.");
            return code.ok_or_else(|| CalendarError::Other("Google didn't return a sign-in code. Try again.".into()));
        }
        respond(&mut stream, "Waiting for Google…");
    }
}

fn respond(stream: &mut std::net::TcpStream, msg: &str) {
    let body = format!(
        "<html><body style=\"font-family:-apple-system,sans-serif;text-align:center;padding-top:80px;color:#1A1823\"><h2>{msg}</h2></body></html>"
    );
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_google_event_with_conference() {
        let e = json!({
            "id": "e1", "summary": "Sync",
            "start": {"dateTime": "2026-12-10T10:00:00+05:30"},
            "end": {"dateTime": "2026-12-10T10:30:00+05:30"},
            "conferenceData": {"entryPoints": [{"entryPointType": "video", "uri": "https://meet.google.com/x-y-z"}]},
            "attendees": [{"email": "me@x.com", "self": true}, {"email": "a@x.com", "displayName": "A"}]
        });
        let ev = parse_event(&e).expect("event");
        assert_eq!(ev.platform.as_deref(), Some("Google Meet"));
        assert_eq!(ev.attendee_emails, vec!["a@x.com".to_string()]);
    }

    #[test]
    fn cancelled_google_event_skipped() {
        let e = json!({"id": "e", "status": "cancelled", "start": {"dateTime": "2026-12-10T10:00:00Z"}});
        assert!(parse_event(&e).is_none());
    }

    #[test]
    fn urldecode_roundtrip() {
        assert_eq!(urldecode("khush%40example.com"), "khush@example.com");
        assert_eq!(urldecode(&urlencode("a b@c")), "a b@c");
        assert_eq!(urldecode("abc%4"), "abc%4");
    }
}
