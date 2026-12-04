//! ICS / iCal subscription source: the calendar's "secret address in iCal
//! format" (Google), a published Outlook calendar, or an iCloud public link.
//! Read-only, no OAuth, nothing to expire weekly. The address itself is the
//! secret, so it is stored in the Keychain with the rest of the source list.
//!
//! The parser is deliberately small: VEVENTs with DTSTART/DTEND/DURATION,
//! TZID (IANA, common Windows names, or the feed's own VTIMEZONE offset),
//! all-day dates, RRULE (DAILY/WEEKLY/MONTHLY/YEARLY with INTERVAL, COUNT,
//! UNTIL, BYDAY, BYMONTHDAY), EXDATE, RECURRENCE-ID overrides and cancelled
//! events. That covers what Google, Outlook and iCloud publish for meetings.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{
    Datelike, Days, FixedOffset, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeZone,
    Weekday,
};

use super::error::{from_ics_status, from_reqwest, CalendarError};
use super::links;
use super::CalendarEvent;

// ---- Fetch + URL handling ---------------------------------------------------

/// Accept what users actually paste: `webcal://`, surrounding spaces/quotes,
/// missing scheme. Rejects things that are clearly not a feed address.
pub fn normalize_url(input: &str) -> Result<String, CalendarError> {
    let s = input.trim().trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>');
    if s.is_empty() {
        return Err(CalendarError::InvalidFeed("Paste your calendar's address first.".into()));
    }
    let lower = s.to_ascii_lowercase();
    let url = if let Some(rest) = lower.strip_prefix("webcal://").map(|_| &s[9..]) {
        format!("https://{rest}")
    } else if lower.starts_with("https://") || lower.starts_with("http://") {
        s.to_string()
    } else if !s.contains(' ') && s.contains('.') && s.contains('/') {
        format!("https://{s}")
    } else {
        return Err(CalendarError::InvalidFeed(
            "That doesn't look like a calendar address. It should start with https:// or webcal://".into(),
        ));
    };
    if url.contains("calendar.google.com/calendar/embed") || url.contains("calendar.google.com/calendar/u/") {
        return Err(CalendarError::InvalidFeed(
            "That's the Google Calendar web page, not the iCal address. In Google Calendar settings, copy \"Secret address in iCal format\" (it ends in .ics).".into(),
        ));
    }
    Ok(url)
}

/// A friendly default label: the account email embedded in Google ICS URLs
/// (`/calendar/ical/<email>/private-.../basic.ics`), else the provider.
pub fn label_from_url(url: &str) -> String {
    if let Some(pos) = url.find("/calendar/ical/") {
        let rest = &url[pos + "/calendar/ical/".len()..];
        if let Some(id) = rest.split('/').next() {
            let id = super::google::urldecode(id);
            if id.contains('@') && !id.ends_with("group.calendar.google.com") {
                return id;
            }
        }
        return "Google Calendar".into();
    }
    let l = url.to_ascii_lowercase();
    if l.contains("outlook.office365.com") || l.contains("outlook.live.com") {
        "Outlook Calendar".into()
    } else if l.contains("icloud.com") {
        "iCloud Calendar".into()
    } else {
        "Calendar feed".into()
    }
}

/// Download a feed. Errors are already user-friendly.
pub async fn fetch(url: &str) -> Result<String, CalendarError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .user_agent("Glyph-Calendar/1.0")
        .build()
        .map_err(|e| from_reqwest(&e))?;
    let resp = client.get(url).send().await.map_err(|e| from_reqwest(&e))?;
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        tracing::warn!("calendar: ics fetch returned {status}");
        return Err(from_ics_status(status));
    }
    let body = resp.text().await.map_err(|e| from_reqwest(&e))?;
    if !body.contains("BEGIN:VCALENDAR") {
        return Err(CalendarError::InvalidFeed(
            "That address opened a web page, not a calendar. Copy the iCal / ICS address (usually ending in .ics).".into(),
        ));
    }
    Ok(body)
}

// ---- Content-line parsing ---------------------------------------------------

#[derive(Debug, Clone)]
struct Prop {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Prop {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

/// RFC 5545 §3.1: a line starting with space/tab continues the previous one.
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(cont) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = out.last_mut() {
                last.push_str(cont);
                continue;
            }
        }
        if !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

fn parse_line(line: &str) -> Option<Prop> {
    // Split at the first ':' outside double quotes.
    let mut in_q = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_q = !in_q,
            ':' if !in_q => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?.trim().to_ascii_uppercase();
    let params = parts
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        })
        .collect();
    Some(Prop { name, params, value: value.to_string() })
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---- Time zones -------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Zone {
    Utc,
    Named(chrono_tz::Tz),
    Fixed(FixedOffset),
    /// Floating time / all-day: the Mac's local zone.
    Local,
}

/// Common Windows zone names Outlook writes as TZID.
fn windows_zone(name: &str) -> Option<&'static str> {
    Some(match name {
        "India Standard Time" => "Asia/Kolkata",
        "Pacific Standard Time" => "America/Los_Angeles",
        "Mountain Standard Time" => "America/Denver",
        "US Mountain Standard Time" => "America/Phoenix",
        "Central Standard Time" => "America/Chicago",
        "Eastern Standard Time" => "America/New_York",
        "Atlantic Standard Time" => "America/Halifax",
        "GMT Standard Time" => "Europe/London",
        "Greenwich Standard Time" => "Atlantic/Reykjavik",
        "W. Europe Standard Time" => "Europe/Berlin",
        "Romance Standard Time" => "Europe/Paris",
        "Central Europe Standard Time" => "Europe/Budapest",
        "Central European Standard Time" => "Europe/Warsaw",
        "E. Europe Standard Time" => "Europe/Chisinau",
        "FLE Standard Time" => "Europe/Kiev",
        "South Africa Standard Time" => "Africa/Johannesburg",
        "Arabian Standard Time" => "Asia/Dubai",
        "Arab Standard Time" => "Asia/Riyadh",
        "Singapore Standard Time" => "Asia/Singapore",
        "China Standard Time" => "Asia/Shanghai",
        "Tokyo Standard Time" => "Asia/Tokyo",
        "Sri Lanka Standard Time" => "Asia/Colombo",
        "Bangladesh Standard Time" => "Asia/Dhaka",
        "Nepal Standard Time" => "Asia/Kathmandu",
        "AUS Eastern Standard Time" => "Australia/Sydney",
        "E. Australia Standard Time" => "Australia/Brisbane",
        "Cen. Australia Standard Time" => "Australia/Adelaide",
        "W. Australia Standard Time" => "Australia/Perth",
        "New Zealand Standard Time" => "Pacific/Auckland",
        "UTC" | "Coordinated Universal Time" => "UTC",
        _ => return None,
    })
}

fn parse_offset(s: &str) -> Option<FixedOffset> {
    let s = s.trim();
    let sign = match s.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = &s[1..];
    if digits.len() < 4 {
        return None;
    }
    let h: i32 = digits[0..2].parse().ok()?;
    let m: i32 = digits[2..4].parse().ok()?;
    FixedOffset::east_opt(sign * (h * 3600 + m * 60))
}

fn resolve_zone(tzid: Option<&str>, vtz: &HashMap<String, FixedOffset>) -> Zone {
    let Some(raw) = tzid else { return Zone::Local };
    let id = raw.trim().trim_matches('"');
    if let Ok(tz) = id.parse::<chrono_tz::Tz>() {
        return Zone::Named(tz);
    }
    if let Some(iana) = windows_zone(id) {
        if let Ok(tz) = iana.parse::<chrono_tz::Tz>() {
            return Zone::Named(tz);
        }
    }
    // "/mozilla.org/20050126_1/Asia/Kolkata" style prefixes: try trailing parts.
    let segs: Vec<&str> = id.split('/').collect();
    for i in 1..segs.len() {
        if let Ok(tz) = segs[i..].join("/").parse::<chrono_tz::Tz>() {
            return Zone::Named(tz);
        }
    }
    if let Some(off) = vtz.get(id) {
        return Zone::Fixed(*off);
    }
    tracing::warn!("calendar: unknown TZID {id:?}, using local time");
    Zone::Local
}

fn to_ms(zone: Zone, n: NaiveDateTime) -> Option<i64> {
    fn pick<T: TimeZone>(tz: &T, n: NaiveDateTime) -> Option<i64> {
        // A wall time inside a DST gap doesn't exist; nudge it forward an hour.
        tz.from_local_datetime(&n)
            .earliest()
            .or_else(|| tz.from_local_datetime(&(n + chrono::Duration::hours(1))).earliest())
            .map(|d| d.timestamp_millis())
    }
    match zone {
        Zone::Utc => Some(n.and_utc().timestamp_millis()),
        Zone::Named(tz) => pick(&tz, n),
        Zone::Fixed(off) => pick(&off, n),
        Zone::Local => pick(&Local, n),
    }
}

#[derive(Debug, Clone, Copy)]
struct Dt {
    naive: NaiveDateTime,
    zone: Zone,
    all_day: bool,
}

impl Dt {
    fn ms(&self) -> Option<i64> {
        to_ms(self.zone, self.naive)
    }
}

fn parse_naive(v: &str) -> Option<(NaiveDateTime, bool, bool)> {
    // Returns (naive, is_utc, is_date_only)
    let v = v.trim();
    if v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return Some((d.and_time(NaiveTime::MIN), false, true));
    }
    let (body, utc) = match v.strip_suffix('Z') {
        Some(b) => (b, true),
        None => (v, false),
    };
    let n = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
    Some((n, utc, false))
}

fn parse_dt_value(v: &str, tzid: Option<&str>, vtz: &HashMap<String, FixedOffset>) -> Option<Dt> {
    let (naive, utc, date_only) = parse_naive(v)?;
    let zone = if utc {
        Zone::Utc
    } else if date_only {
        Zone::Local
    } else {
        resolve_zone(tzid, vtz)
    };
    Some(Dt { naive, zone, all_day: date_only })
}

fn parse_dt(p: &Prop, vtz: &HashMap<String, FixedOffset>) -> Option<Dt> {
    let mut dt = parse_dt_value(&p.value, p.param("TZID"), vtz)?;
    if p.param("VALUE").map(|v| v.eq_ignore_ascii_case("DATE")).unwrap_or(false) {
        dt.all_day = true;
        dt.zone = Zone::Local;
    }
    Some(dt)
}

/// ISO-8601 duration as used by ICS (`PT1H30M`, `P1D`, `P1W`) → milliseconds.
fn parse_duration(s: &str) -> Option<i64> {
    let s = s.trim().trim_start_matches(['+', '-']);
    let s = s.strip_prefix('P')?;
    let mut total: i64 = 0;
    let mut num = String::new();
    let mut in_time = false;
    for c in s.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => num.push(c),
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += n * match (c, in_time) {
                    ('W', _) => 7 * 86_400,
                    ('D', _) => 86_400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    Some(total * 1000)
}

// ---- Recurrence -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug, Clone)]
struct RRule {
    freq: Freq,
    interval: u32,
    count: Option<u32>,
    until_ms: Option<i64>,
    /// (ordinal, weekday); ordinal 0 = every such weekday in the period.
    by_day: Vec<(i32, Weekday)>,
    by_month_day: Vec<i32>,
}

fn weekday_of(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

fn parse_rrule(v: &str, start_zone: Zone, vtz: &HashMap<String, FixedOffset>) -> Option<RRule> {
    let mut freq = None;
    let mut rule = RRule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until_ms: None,
        by_day: vec![],
        by_month_day: vec![],
    };
    for part in v.split(';') {
        let (k, val) = part.split_once('=')?;
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match val.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None, // HOURLY etc.: not meetings we handle
                })
            }
            "INTERVAL" => rule.interval = val.trim().parse().unwrap_or(1).max(1),
            "COUNT" => rule.count = val.trim().parse().ok(),
            "UNTIL" => {
                rule.until_ms = parse_naive(val).and_then(|(n, utc, date_only)| {
                    let z = if utc { Zone::Utc } else { start_zone };
                    let n = if date_only { n + chrono::Duration::days(1) - chrono::Duration::seconds(1) } else { n };
                    let _ = vtz;
                    to_ms(z, n)
                })
            }
            "BYDAY" => {
                for d in val.split(',') {
                    let d = d.trim().to_ascii_uppercase();
                    if d.len() < 2 {
                        continue;
                    }
                    let (ord, code) = d.split_at(d.len() - 2);
                    if let Some(wd) = weekday_of(code) {
                        rule.by_day.push((ord.parse().unwrap_or(0), wd));
                    }
                }
            }
            "BYMONTHDAY" => {
                rule.by_month_day = val.split(',').filter_map(|x| x.trim().parse().ok()).collect()
            }
            _ => {}
        }
    }
    rule.freq = freq?;
    Some(rule)
}

/// nth (1-based, negative from the end) weekday of a month.
fn nth_weekday(year: i32, month: u32, wd: Weekday, n: i32) -> Option<NaiveDate> {
    if n > 0 {
        let first = NaiveDate::from_ymd_opt(year, month, 1)?;
        let offset = (7 + wd.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64) % 7;
        let d = first + chrono::Duration::days(offset + 7 * (n as i64 - 1));
        (d.month() == month).then_some(d)
    } else {
        let next = if month == 12 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        let last = next.pred_opt()?;
        let offset = (7 + last.weekday().num_days_from_monday() as i64 - wd.num_days_from_monday() as i64) % 7;
        let d = last - chrono::Duration::days(offset + 7 * ((-n) as i64 - 1));
        (d.month() == month).then_some(d)
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    next.and_then(|d| d.pred_opt()).map(|d| d.day()).unwrap_or(28)
}

/// The candidate dates of one period (sorted), before COUNT/UNTIL filtering.
fn period_dates(rule: &RRule, start: NaiveDate, k: u32) -> Vec<NaiveDate> {
    let step = k.saturating_mul(rule.interval);
    let mut out: Vec<NaiveDate> = match rule.freq {
        Freq::Daily => start.checked_add_days(Days::new(step as u64)).into_iter().collect(),
        Freq::Weekly => {
            let monday = start - chrono::Duration::days(start.weekday().num_days_from_monday() as i64);
            let Some(week) = monday.checked_add_days(Days::new(7 * step as u64)) else { return vec![] };
            let days: Vec<Weekday> = if rule.by_day.is_empty() {
                vec![start.weekday()]
            } else {
                rule.by_day.iter().map(|(_, d)| *d).collect()
            };
            days.into_iter()
                .map(|d| week + chrono::Duration::days(d.num_days_from_monday() as i64))
                .collect()
        }
        Freq::Monthly => {
            let Some(first) = start.with_day(1).and_then(|d| d.checked_add_months(Months::new(step))) else {
                return vec![];
            };
            let (y, m) = (first.year(), first.month());
            if !rule.by_day.is_empty() {
                rule.by_day
                    .iter()
                    .flat_map(|(n, wd)| {
                        if *n != 0 {
                            nth_weekday(y, m, *wd, *n).into_iter().collect::<Vec<_>>()
                        } else {
                            (1..=5).filter_map(|i| nth_weekday(y, m, *wd, i)).collect()
                        }
                    })
                    .collect()
            } else {
                let days = if rule.by_month_day.is_empty() { vec![start.day() as i32] } else { rule.by_month_day.clone() };
                let dim = days_in_month(y, m) as i32;
                days.into_iter()
                    .filter_map(|d| {
                        let d = if d < 0 { dim + d + 1 } else { d };
                        if d < 1 || d > dim { None } else { NaiveDate::from_ymd_opt(y, m, d as u32) }
                    })
                    .collect()
            }
        }
        Freq::Yearly => NaiveDate::from_ymd_opt(start.year() + step as i32, start.month(), start.day())
            .into_iter()
            .collect(),
    };
    out.sort();
    out.dedup();
    out
}

/// Occurrence start times (ms) of a recurring event that overlap the window.
fn expand(
    start: &Dt,
    dur_ms: i64,
    rule: &RRule,
    skip: &HashSet<i64>,
    win_start: i64,
    win_end: i64,
) -> Vec<i64> {
    const MAX_PERIODS: u32 = 5000;
    let start_date = start.naive.date();
    let time = start.naive.time();
    let start_ms = start.ms().unwrap_or(i64::MIN);

    // Skip ahead for open-ended daily/weekly rules that began long ago.
    let mut k0: u32 = 0;
    if rule.count.is_none() {
        let period_days: i64 = match rule.freq {
            Freq::Daily => rule.interval as i64,
            Freq::Weekly => 7 * rule.interval as i64,
            _ => 0,
        };
        if period_days > 0 && win_start > start_ms {
            let periods = (win_start - start_ms) / (period_days * 86_400_000);
            k0 = (periods - 2).max(0).min(u32::MAX as i64) as u32;
        }
    }

    let mut out = Vec::new();
    let mut emitted: u32 = 0;
    for k in k0..k0.saturating_add(MAX_PERIODS) {
        let mut past_end = false;
        for date in period_dates(rule, start_date, k) {
            if date < start_date {
                continue;
            }
            let Some(ms) = to_ms(start.zone, date.and_time(time)) else { continue };
            if ms < start_ms {
                continue;
            }
            if let Some(u) = rule.until_ms {
                if ms > u {
                    past_end = true;
                    break;
                }
            }
            if let Some(c) = rule.count {
                if emitted >= c {
                    past_end = true;
                    break;
                }
            }
            emitted += 1;
            if ms >= win_end {
                past_end = true;
                break;
            }
            if ms + dur_ms > win_start && !skip.contains(&ms) {
                out.push(ms);
            }
        }
        if past_end {
            break;
        }
    }
    out
}

// ---- VEVENT → CalendarEvent ----------------------------------------------------

#[derive(Default)]
struct RawEvent {
    props: Vec<Prop>,
}

impl RawEvent {
    fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }
    fn text(&self, name: &str) -> String {
        self.get(name).map(|p| unescape(&p.value)).unwrap_or_default()
    }
}

fn build_event(
    ev: &RawEvent,
    id: String,
    start_ms: i64,
    end_ms: i64,
    self_email: Option<&str>,
) -> CalendarEvent {
    let title = {
        let t = ev.text("SUMMARY");
        if t.trim().is_empty() { "(no title)".to_string() } else { t.trim().to_string() }
    };
    let fields: Vec<String> = [
        "X-GOOGLE-CONFERENCE",
        "X-MICROSOFT-SKYPETEAMSMEETINGURL",
        "X-MICROSOFT-ONLINEMEETINGEXTERNALLINK",
        "URL",
        "LOCATION",
        "DESCRIPTION",
        "X-ALT-DESC",
    ]
    .iter()
    .map(|n| ev.text(n))
    .collect();
    let (link, platform) = links::detect(fields.iter().map(|s| s.as_str()));

    let me = self_email.map(|s| s.to_ascii_lowercase());
    let mut attendees = Vec::new();
    let mut attendee_emails = Vec::new();
    for a in ev.all("ATTENDEE") {
        let cutype = a.param("CUTYPE").unwrap_or("INDIVIDUAL").to_ascii_uppercase();
        if cutype == "RESOURCE" || cutype == "ROOM" {
            continue;
        }
        let v = a.value.trim();
        let email = v
            .strip_prefix("mailto:")
            .or_else(|| v.strip_prefix("MAILTO:"))
            .unwrap_or(v)
            .trim()
            .to_string();
        if me.as_deref() == Some(email.to_ascii_lowercase().as_str()) {
            continue;
        }
        let name = a.param("CN").map(str::to_string).filter(|n| !n.is_empty() && n != &email);
        attendees.push(name.unwrap_or_else(|| email.clone()));
        if email.contains('@') {
            attendee_emails.push(email);
        }
    }

    CalendarEvent {
        id,
        title,
        start_ts: start_ms,
        end_ts: end_ms,
        link,
        platform,
        attendees,
        attendee_emails,
        account: String::new(),
        auto_record: "ask".into(),
    }
}

/// Parse a whole feed and return events overlapping `[win_start, win_end)`
/// (epoch ms), with recurring events expanded. `self_email` is left out of
/// attendee lists.
pub fn parse(
    text: &str,
    win_start: i64,
    win_end: i64,
    self_email: Option<&str>,
) -> Result<Vec<CalendarEvent>, CalendarError> {
    let lines = unfold(text);
    if !lines.iter().any(|l| l.trim().eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return Err(CalendarError::InvalidFeed("That address didn't return a calendar.".into()));
    }

    // Pass 1: components.
    let mut events: Vec<RawEvent> = Vec::new();
    let mut vtz: HashMap<String, FixedOffset> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut cur: Option<RawEvent> = None;
    let mut cur_tzid: Option<String> = None;
    for line in &lines {
        let Some(p) = parse_line(line) else { continue };
        match p.name.as_str() {
            "BEGIN" => {
                let comp = p.value.trim().to_ascii_uppercase();
                if comp == "VEVENT" && stack.last().map(|s| s == "VCALENDAR").unwrap_or(false) {
                    cur = Some(RawEvent::default());
                }
                stack.push(comp);
            }
            "END" => {
                let comp = stack.pop().unwrap_or_default();
                if comp == "VEVENT" {
                    if let Some(e) = cur.take() {
                        events.push(e);
                    }
                } else if comp == "VTIMEZONE" {
                    cur_tzid = None;
                }
            }
            _ => {
                let top = stack.last().map(String::as_str).unwrap_or("");
                if top == "VEVENT" {
                    if let Some(e) = cur.as_mut() {
                        e.props.push(p);
                    }
                } else if top == "VTIMEZONE" && p.name == "TZID" {
                    cur_tzid = Some(p.value.trim().to_string());
                } else if top == "STANDARD" && p.name == "TZOFFSETTO" {
                    if let (Some(id), Some(off)) = (cur_tzid.as_ref(), parse_offset(&p.value)) {
                        vtz.insert(id.clone(), off);
                    }
                } else if top == "DAYLIGHT" && p.name == "TZOFFSETTO" {
                    // Only used when no STANDARD block exists.
                    if let (Some(id), Some(off)) = (cur_tzid.as_ref(), parse_offset(&p.value)) {
                        vtz.entry(id.clone()).or_insert(off);
                    }
                }
            }
        }
    }

    // Pass 2: overrides (RECURRENCE-ID) per UID, so masters skip them.
    let mut overridden: HashMap<String, HashSet<i64>> = HashMap::new();
    for e in &events {
        if let (Some(uid), Some(rid)) = (e.get("UID"), e.get("RECURRENCE-ID")) {
            if let Some(ms) = parse_dt(rid, &vtz).and_then(|d| d.ms()) {
                overridden.entry(uid.value.clone()).or_default().insert(ms);
            }
        }
    }

    let mut out = Vec::new();
    for (i, e) in events.iter().enumerate() {
        if e.get("STATUS").map(|s| s.value.trim().eq_ignore_ascii_case("CANCELLED")).unwrap_or(false) {
            continue;
        }
        let Some(start) = e.get("DTSTART").and_then(|p| parse_dt(p, &vtz)) else { continue };
        let Some(start_ms) = start.ms() else { continue };
        let end_ms = e
            .get("DTEND")
            .and_then(|p| parse_dt(p, &vtz))
            .and_then(|d| d.ms())
            .or_else(|| e.get("DURATION").and_then(|p| parse_duration(&p.value)).map(|d| start_ms + d))
            .unwrap_or(if start.all_day { start_ms + 86_400_000 } else { start_ms });
        let dur = (end_ms - start_ms).max(0);
        let uid = e.get("UID").map(|p| p.value.clone()).unwrap_or_else(|| format!("ev{i}"));

        let rrule = if e.get("RECURRENCE-ID").is_none() {
            e.get("RRULE").and_then(|p| parse_rrule(&p.value, start.zone, &vtz))
        } else {
            None
        };

        match rrule {
            Some(rule) => {
                let mut skip: HashSet<i64> = overridden.get(&uid).cloned().unwrap_or_default();
                for ex in e.all("EXDATE") {
                    for v in ex.value.split(',') {
                        if let Some(ms) = parse_dt_value(v, ex.param("TZID"), &vtz).and_then(|d| {
                            if d.all_day {
                                // A date-only EXDATE cancels that day's occurrence.
                                to_ms(start.zone, d.naive.date().and_time(start.naive.time()))
                            } else {
                                d.ms()
                            }
                        }) {
                            skip.insert(ms);
                        }
                    }
                }
                for ms in expand(&start, dur, &rule, &skip, win_start, win_end) {
                    out.push(build_event(e, format!("{uid}:{ms}"), ms, ms + dur, self_email));
                }
            }
            None => {
                if end_ms.max(start_ms + 1) > win_start && start_ms < win_end {
                    let id = if e.get("RECURRENCE-ID").is_some() { format!("{uid}:{start_ms}") } else { uid.clone() };
                    out.push(build_event(e, id, start_ms, end_ms, self_email));
                }
            }
        }
    }
    out.sort_by_key(|e| e.start_ts);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s).map(|d| d.timestamp_millis()).unwrap_or(0)
    }

    fn cal(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}END:VCALENDAR\r\n")
    }

    #[test]
    fn single_utc_event_with_meet_link_and_attendees() {
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:a1\r\nDTSTART:20261210T050000Z\r\nDTEND:20261210T053000Z\r\nSUMMARY:Standup\\, daily\r\n\
DESCRIPTION:Join with Google Meet: https://meet.google.com/abc-defg-hij\\n\r\n\
ATTENDEE;CN=Asha;PARTSTAT=ACCEPTED:mailto:asha@example.com\r\n\
ATTENDEE;CN=me@example.com:mailto:me@example.com\r\n\
ATTENDEE;CUTYPE=RESOURCE;CN=Room 4:mailto:room4@resource.example.com\r\n\
END:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2026-12-31T00:00:00Z"), Some("ME@example.com"))
            .unwrap_or_default();
        assert_eq!(evs.len(), 1);
        let e = &evs[0];
        assert_eq!(e.title, "Standup, daily");
        assert_eq!(e.start_ts, ms("2026-12-10T05:00:00Z"));
        assert_eq!(e.end_ts, ms("2026-12-10T05:30:00Z"));
        assert_eq!(e.platform.as_deref(), Some("Google Meet"));
        assert_eq!(e.link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(e.attendees, vec!["Asha".to_string()]);
        assert_eq!(e.attendee_emails, vec!["asha@example.com".to_string()]);
    }

    #[test]
    fn folded_lines_and_tzid() {
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:b\r\nDTSTART;TZID=Asia/Kolkata:20261210T103000\r\nDURATION:PT45M\r\nSUMMARY:Client\r\n  call\r\n\
LOCATION:https://us02web.zoo\r\n m.us/j/999\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].title, "Client call");
        assert_eq!(evs[0].start_ts, ms("2026-12-10T10:30:00+05:30"));
        assert_eq!(evs[0].end_ts - evs[0].start_ts, 45 * 60_000);
        assert_eq!(evs[0].platform.as_deref(), Some("Zoom"));
    }

    #[test]
    fn windows_tzid_from_outlook() {
        let feed = cal(
            "BEGIN:VTIMEZONE\r\nTZID:India Standard Time\r\nBEGIN:STANDARD\r\nTZOFFSETTO:+0530\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nUID:c\r\nDTSTART;TZID=India Standard Time:20261211T090000\r\nDTEND;TZID=India Standard Time:20261211T100000\r\nSUMMARY:Teams sync\r\n\
X-MICROSOFT-SKYPETEAMSMEETINGURL:https://teams.microsoft.com/l/meetup-join/xyz\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        assert_eq!(evs[0].start_ts, ms("2026-12-11T09:00:00+05:30"));
        assert_eq!(evs[0].platform.as_deref(), Some("Teams"));
    }

    #[test]
    fn unknown_tzid_falls_back_to_vtimezone_offset() {
        let feed = cal(
            "BEGIN:VTIMEZONE\r\nTZID:Custom Zone\r\nBEGIN:STANDARD\r\nTZOFFSETTO:+0400\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nUID:d\r\nDTSTART;TZID=Custom Zone:20261211T090000\r\nSUMMARY:x\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        assert_eq!(evs[0].start_ts, ms("2026-12-11T09:00:00+04:00"));
    }

    #[test]
    fn weekly_rrule_with_exdate_and_override() {
        // Weekly Mon+Wed since Nov 2026, Dec 7 cancelled, Dec 9 moved to 11:00.
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:w\r\nDTSTART;TZID=Asia/Kolkata:20261102T100000\r\nDTEND;TZID=Asia/Kolkata:20261102T103000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,WE\r\nEXDATE;TZID=Asia/Kolkata:20261207T100000\r\nSUMMARY:Weekly\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:w\r\nRECURRENCE-ID;TZID=Asia/Kolkata:20261209T100000\r\nDTSTART;TZID=Asia/Kolkata:20261209T110000\r\n\
DTEND;TZID=Asia/Kolkata:20261209T113000\r\nSUMMARY:Weekly (moved)\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-06T00:00:00+05:30"), ms("2026-12-13T00:00:00+05:30"), None)
            .unwrap_or_default();
        let starts: Vec<(i64, &str)> = evs.iter().map(|e| (e.start_ts, e.title.as_str())).collect();
        assert_eq!(starts, vec![(ms("2026-12-09T11:00:00+05:30"), "Weekly (moved)")]);
    }

    #[test]
    fn daily_count_and_until() {
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:c3\r\nDTSTART:20261201T090000Z\r\nDTEND:20261201T091500Z\r\nRRULE:FREQ=DAILY;COUNT=3\r\nSUMMARY:x\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:u\r\nDTSTART:20261201T120000Z\r\nRRULE:FREQ=DAILY;INTERVAL=2;UNTIL=20261205T120000Z\r\nSUMMARY:y\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-11-30T00:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        let x = evs.iter().filter(|e| e.title == "x").count();
        let y: Vec<i64> = evs.iter().filter(|e| e.title == "y").map(|e| e.start_ts).collect();
        assert_eq!(x, 3);
        assert_eq!(y, vec![ms("2026-12-01T12:00:00Z"), ms("2026-12-03T12:00:00Z"), ms("2026-12-05T12:00:00Z")]);
    }

    #[test]
    fn old_open_ended_daily_skips_ahead() {
        let feed = cal("BEGIN:VEVENT\r\nUID:o\r\nDTSTART:20150101T090000Z\r\nRRULE:FREQ=DAILY\r\nSUMMARY:old\r\nEND:VEVENT\r\n");
        let evs = parse(&feed, ms("2026-12-04T00:00:00Z"), ms("2026-12-06T00:00:00Z"), None).unwrap_or_default();
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].start_ts, ms("2026-12-04T09:00:00Z"));
    }

    #[test]
    fn monthly_nth_weekday() {
        // First Monday and last Friday of each month.
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:m\r\nDTSTART:20261005T090000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=1MO\r\nSUMMARY:first\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:m2\r\nDTSTART:20261030T090000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=-1FR\r\nSUMMARY:last\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2027-01-01T00:00:00Z"), None).unwrap_or_default();
        let get = |t: &str| evs.iter().find(|e| e.title == t).map(|e| e.start_ts);
        assert_eq!(get("first"), Some(ms("2026-12-07T09:00:00Z")));
        assert_eq!(get("last"), Some(ms("2026-12-25T09:00:00Z")));
    }

    #[test]
    fn cancelled_and_out_of_window_dropped_ongoing_kept() {
        let feed = cal(
            "BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20261210T050000Z\r\nSTATUS:CANCELLED\r\nSUMMARY:gone\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:y\r\nDTSTART:20250101T050000Z\r\nSUMMARY:past\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:z\r\nDTSTART:20261210T040000Z\r\nDTEND:20261210T060000Z\r\nSUMMARY:ongoing\r\nEND:VEVENT\r\n",
        );
        let evs = parse(&feed, ms("2026-12-10T05:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        let titles: Vec<&str> = evs.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["ongoing"]);
    }

    #[test]
    fn all_day_event_is_parsed() {
        let feed = cal("BEGIN:VEVENT\r\nUID:ad\r\nDTSTART;VALUE=DATE:20261215\r\nDTEND;VALUE=DATE:20261216\r\nSUMMARY:Holiday\r\nEND:VEVENT\r\n");
        let evs = parse(&feed, ms("2026-12-01T00:00:00Z"), ms("2026-12-31T00:00:00Z"), None).unwrap_or_default();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].end_ts - evs[0].start_ts, 86_400_000);
    }

    #[test]
    fn rejects_html() {
        assert!(parse("<html>nope</html>", 0, 1, None).is_err());
    }

    #[test]
    fn url_normalization() {
        assert_eq!(
            normalize_url(" webcal://p01-caldav.icloud.com/published/2/abc ").ok().as_deref(),
            Some("https://p01-caldav.icloud.com/published/2/abc")
        );
        assert!(normalize_url("hello world").is_err());
        assert!(normalize_url("https://calendar.google.com/calendar/embed?src=x").is_err());
        assert_eq!(
            label_from_url("https://calendar.google.com/calendar/ical/khush%40example.com/private-abc/basic.ics"),
            "khush@example.com"
        );
        assert_eq!(label_from_url("https://outlook.office365.com/owa/calendar/x/reachcalendar.ics"), "Outlook Calendar");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("PT1H30M"), Some(90 * 60_000));
        assert_eq!(parse_duration("P1D"), Some(86_400_000));
        assert_eq!(parse_duration("P1W"), Some(7 * 86_400_000));
    }
}
