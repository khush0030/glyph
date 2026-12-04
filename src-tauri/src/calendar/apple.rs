//! macOS Calendar (EventKit) source: reads whatever the Mac's Calendar app
//! already syncs (Google, Outlook/Exchange, iCloud, CalDAV). One permission
//! click, no keys, no tokens. Runs in-process (the app bundle carries
//! NSCalendarsFullAccessUsageDescription + the calendars entitlement), so the
//! TCC prompt is attributed to Glyph itself.

use serde::Serialize;

use super::error::CalendarError;
use super::CalendarEvent;

/// Calendar-permission state as the UI needs it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    NotDetermined,
    Granted,
    Denied,
    /// Parental controls / MDM; the user can't change it.
    Restricted,
    /// Not macOS (never in shipped builds).
    #[allow(dead_code)]
    Unsupported,
}

pub fn denied_error() -> CalendarError {
    CalendarError::PermissionDenied(
        "Glyph isn't allowed to read your Mac's calendars. Open System Settings → Privacy & Security → Calendars and turn Glyph on (Full Access).".into(),
    )
}

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_event_kit::{EKAuthorizationStatus, EKCalendarType, EKEntityType, EKEventStore};
    use objc2_foundation::{NSDate, NSError};

    use super::{denied_error, Access};
    use crate::calendar::error::CalendarError;
    use crate::calendar::{links, CalendarEvent};

    pub fn access() -> Access {
        // SAFETY: class method with no preconditions.
        let s = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
        if s == EKAuthorizationStatus::FullAccess {
            Access::Granted
        } else if s == EKAuthorizationStatus::NotDetermined {
            Access::NotDetermined
        } else if s == EKAuthorizationStatus::Restricted {
            Access::Restricted
        } else {
            // Denied, or WriteOnly (which can't read events).
            Access::Denied
        }
    }

    /// Show the macOS permission prompt (first time) and wait for the answer.
    /// Blocking: call from a blocking thread.
    pub fn request_access() -> Result<Access, CalendarError> {
        match access() {
            Access::NotDetermined => {}
            other => return Ok(other),
        }
        let (tx, rx) = mpsc::channel::<bool>();
        let block = RcBlock::new(move |granted: Bool, _err: *mut NSError| {
            let _ = tx.send(granted.as_bool());
        });
        // SAFETY: EKEventStore::new has no preconditions; the completion block
        // is retained by EventKit for the duration of the request.
        unsafe {
            let store = EKEventStore::new();
            store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&block));
        }
        match rx.recv_timeout(Duration::from_secs(180)) {
            Ok(true) => Ok(Access::Granted),
            Ok(false) => Ok(Access::Denied),
            Err(_) => Err(CalendarError::Cancelled(
                "No answer to the Calendar permission prompt. Click Allow access to try again.".into(),
            )),
        }
    }

    /// Events overlapping [start_ms, end_ms). Blocking: call from a blocking thread.
    pub fn events(start_ms: i64, end_ms: i64) -> Result<Vec<CalendarEvent>, CalendarError> {
        if access() != Access::Granted {
            return Err(denied_error());
        }
        let mut out = Vec::new();
        // SAFETY: all calls are plain EventKit getters on objects we own;
        // access was verified above.
        unsafe {
            let store = EKEventStore::new();
            let from = NSDate::dateWithTimeIntervalSince1970(start_ms as f64 / 1000.0);
            let to = NSDate::dateWithTimeIntervalSince1970(end_ms as f64 / 1000.0);
            let pred = store.predicateForEventsWithStartDate_endDate_calendars(&from, &to, None);
            let events = store.eventsMatchingPredicate(&pred);
            for ev in events.iter() {
                // Skip holiday / sports subscriptions and birthdays: not meetings.
                if let Some(cal) = ev.calendar() {
                    let t = cal.r#type();
                    if t == EKCalendarType::Subscription || t == EKCalendarType::Birthday {
                        continue;
                    }
                }
                if ev.status().0 == 3 {
                    continue; // EKEventStatusCanceled
                }
                let s = (ev.startDate().timeIntervalSince1970() * 1000.0) as i64;
                let e = (ev.endDate().timeIntervalSince1970() * 1000.0) as i64;
                let title = ev.title().to_string();
                let location = ev.location().map(|s| s.to_string()).unwrap_or_default();
                let notes = ev.notes().map(|s| s.to_string()).unwrap_or_default();
                let url = ev
                    .URL()
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let (link, platform) = links::detect([url.as_str(), location.as_str(), notes.as_str()]);

                let mut attendees = Vec::new();
                let mut attendee_emails = Vec::new();
                if let Some(ps) = ev.attendees() {
                    for p in ps.iter() {
                        if p.isCurrentUser() {
                            continue;
                        }
                        let email = p
                            .URL()
                            .absoluteString()
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let email = email.strip_prefix("mailto:").unwrap_or(&email).to_string();
                        let name = p.name().map(|n| n.to_string()).filter(|n| !n.is_empty());
                        attendees.push(name.unwrap_or_else(|| email.clone()));
                        if email.contains('@') {
                            attendee_emails.push(email);
                        }
                    }
                }
                let id = ev
                    .eventIdentifier()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| ev.calendarItemIdentifier().to_string());

                out.push(CalendarEvent {
                    id: format!("{id}:{s}"),
                    title: if title.trim().is_empty() { "(no title)".into() } else { title },
                    start_ts: s,
                    end_ts: e,
                    link,
                    platform,
                    attendees,
                    attendee_emails,
                    account: String::new(),
                    auto_record: "ask".into(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::Access;
    use crate::calendar::error::CalendarError;
    use crate::calendar::CalendarEvent;

    pub fn access() -> Access {
        Access::Unsupported
    }
    pub fn request_access() -> Result<Access, CalendarError> {
        Ok(Access::Unsupported)
    }
    pub fn events(_s: i64, _e: i64) -> Result<Vec<CalendarEvent>, CalendarError> {
        Err(CalendarError::Other("Mac Calendar is only available on macOS.".into()))
    }
}

pub use imp::{access, request_access};

pub async fn events(start_ms: i64, end_ms: i64) -> Result<Vec<CalendarEvent>, CalendarError> {
    tauri::async_runtime::spawn_blocking(move || imp::events(start_ms, end_ms))
        .await
        .map_err(|e| CalendarError::Other(e.to_string()))?
}
