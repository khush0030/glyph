//! Calendar errors, and how each maps to a per-source status the UI can show.
//! Every message here is written for a non-technical user: no JSON, no HTTP
//! codes, one plain sentence plus (where useful) what to do next.

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq)]
pub enum CalendarError {
    /// The saved sign-in / address no longer works. The user must reconnect.
    #[error("{0}")]
    NeedsReconnect(String),
    /// macOS Calendar access was refused or not yet granted.
    #[error("{0}")]
    PermissionDenied(String),
    /// Temporary: offline, DNS, timeout, server 5xx. Retrying later may work.
    #[error("{0}")]
    Network(String),
    /// The pasted address is not a calendar feed.
    #[error("{0}")]
    InvalidFeed(String),
    /// Nothing is connected yet.
    #[error("No calendar connected yet. Connect one in Settings.")]
    NotConnected,
    /// The user cancelled or the sign-in window was left open too long.
    #[error("{0}")]
    Cancelled(String),
    /// Anything else, already phrased for the user.
    #[error("{0}")]
    Other(String),
}

/// Per-source health shown as a chip next to each connected calendar.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    /// Never fetched in this session yet.
    Unknown,
    Ok,
    NeedsReconnect,
    Error,
}

impl CalendarError {
    pub fn state(&self) -> SourceState {
        match self {
            CalendarError::NeedsReconnect(_) | CalendarError::PermissionDenied(_) => {
                SourceState::NeedsReconnect
            }
            _ => SourceState::Error,
        }
    }
}

impl From<CalendarError> for String {
    fn from(e: CalendarError) -> String {
        e.to_string()
    }
}

/// Map a network-level reqwest failure to a friendly message.
pub fn from_reqwest(e: &reqwest::Error) -> CalendarError {
    tracing::warn!("calendar: http error: {e}");
    if e.is_timeout() {
        CalendarError::Network("The calendar took too long to answer. Glyph will try again shortly.".into())
    } else {
        CalendarError::Network(
            "Couldn't reach the calendar. Check your internet connection; Glyph will try again shortly.".into(),
        )
    }
}

/// Map a Google OAuth token-endpoint error body (`{"error":"invalid_grant",...}`)
/// to a user-facing error. `invalid_grant` means the refresh token is dead:
/// revoked, password changed, or (most often for self-made OAuth apps) the
/// consent screen is still in "Testing", where Google expires tokens after 7 days.
pub fn from_google_token_error(status: u16, body: &Value) -> CalendarError {
    let code = body.get("error").and_then(|v| v.as_str()).unwrap_or("");
    tracing::warn!("calendar: google token error {status}: {body}");
    match code {
        "invalid_grant" => CalendarError::NeedsReconnect(
            "Google sign-in expired. Click Reconnect. If this keeps happening every week, set your Google OAuth app to \"In production\" (see the setup guide).".into(),
        ),
        "invalid_client" | "unauthorized_client" => CalendarError::NeedsReconnect(
            "Google didn't accept the OAuth client ID or secret. Re-run the Google setup guide and paste them again.".into(),
        ),
        "access_denied" => CalendarError::Cancelled("Google access was not granted. Try connecting again and tick the calendar permission.".into()),
        _ if status >= 500 => CalendarError::Network("Google is having trouble right now. Glyph will try again shortly.".into()),
        _ => CalendarError::Other("Google sign-in failed. Try Reconnect; if it keeps failing, re-run the Google setup guide.".into()),
    }
}

/// Map a Google Calendar API (not token) HTTP failure.
pub fn from_google_api_status(status: u16) -> CalendarError {
    match status {
        401 => CalendarError::NeedsReconnect("Google sign-in expired. Click Reconnect.".into()),
        403 => CalendarError::NeedsReconnect(
            "Google refused calendar access. Reconnect and allow \"See your calendars\". If it still fails, enable the Google Calendar API in your Google Cloud project.".into(),
        ),
        429 => CalendarError::Network("Google is rate-limiting requests. Glyph will try again shortly.".into()),
        s if s >= 500 => CalendarError::Network("Google is having trouble right now. Glyph will try again shortly.".into()),
        _ => CalendarError::Other("Google Calendar returned an unexpected error. Try Reconnect.".into()),
    }
}

/// Map an ICS feed HTTP failure.
pub fn from_ics_status(status: u16) -> CalendarError {
    match status {
        401 | 403 | 404 | 410 => CalendarError::NeedsReconnect(
            "This calendar address no longer works (it may have been reset). Copy the current secret address and paste it again.".into(),
        ),
        429 => CalendarError::Network("The calendar server is rate-limiting requests. Glyph will try again shortly.".into()),
        s if s >= 500 => CalendarError::Network("The calendar server is having trouble. Glyph will try again shortly.".into()),
        _ => CalendarError::Other("The calendar address returned an error. Check you copied the whole address.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_grant_needs_reconnect_and_hides_json() {
        let e = from_google_token_error(
            400,
            &json!({"error":"invalid_grant","error_description":"Token has been expired or revoked."}),
        );
        assert_eq!(e.state(), SourceState::NeedsReconnect);
        let msg = e.to_string();
        assert!(!msg.contains('{') && !msg.contains("invalid_grant"), "{msg}");
        assert!(msg.contains("Reconnect"));
    }

    #[test]
    fn invalid_client_needs_reconnect() {
        let e = from_google_token_error(401, &json!({"error":"invalid_client"}));
        assert_eq!(e.state(), SourceState::NeedsReconnect);
    }

    #[test]
    fn server_errors_are_transient() {
        assert_eq!(from_google_token_error(503, &json!({})).state(), SourceState::Error);
        assert!(matches!(from_google_api_status(502), CalendarError::Network(_)));
        assert!(matches!(from_ics_status(500), CalendarError::Network(_)));
    }

    #[test]
    fn dead_ics_address_needs_reconnect() {
        for s in [401, 403, 404, 410] {
            assert_eq!(from_ics_status(s).state(), SourceState::NeedsReconnect);
        }
    }

    #[test]
    fn google_api_401_needs_reconnect() {
        assert_eq!(from_google_api_status(401).state(), SourceState::NeedsReconnect);
    }
}
