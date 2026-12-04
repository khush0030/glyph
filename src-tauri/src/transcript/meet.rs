//! Label transcript lines with meeting speaker names (Google Meet captions or
//! the Zoom / Teams Accessibility reader; see `crate::meet`).
//!
//! Each caption event marks who was speaking from its time until the next
//! event. A line takes the name that covers most of its time span. Lines the
//! user spoke stay "You"; other people become "Speaker 1..n" (first
//! appearance) and the names are saved beside the WAV as
//! `rec-<ts>.names.json` ({"Speaker 1": "Rahul Shah"}) for notes + UI.

use std::collections::BTreeMap;

use crate::meet::{Ev, Saved};
use crate::whisper::Seg;

/// Captions appear about a second after the words; shift events back.
const CAPTION_LAG_MS: i64 = 1_200;
/// Zoom / Teams speaking indicators react faster (voice activity, plus our
/// 400 ms poll and 300 ms settle).
const AX_LAG_MS: i64 = 500;

fn lag(e: &Ev) -> i64 {
    if e.app.is_some() { AX_LAG_MS } else { CAPTION_LAG_MS }
}
/// Events cover at most this long after they start (silence, missed events).
const MAX_SPAN_MS: i64 = 30_000;
/// The winning name must cover this share of the line's covered time.
const MIN_SHARE: f64 = 0.5;

pub fn names_path(wav_path: &str) -> String {
    format!("{}.names.json", wav_path.strip_suffix(".wav").unwrap_or(wav_path))
}

pub fn load_names(wav_path: &str) -> BTreeMap<String, String> {
    std::fs::read_to_string(names_path(wav_path))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// (start, end, name, is_self) spans in recording-relative ms.
fn spans(events: &[Ev], rec_start: i64) -> Vec<(i64, i64, &str, bool)> {
    let mut ev: Vec<&Ev> = events.iter().collect();
    ev.sort_by_key(|e| e.t);
    ev.iter()
        .enumerate()
        .map(|(i, e)| {
            let a = e.t - rec_start - lag(e);
            let next = ev.get(i + 1).map(|n| n.t - rec_start - lag(n)).unwrap_or(i64::MAX);
            (a, next.min(a + MAX_SPAN_MS), e.name.as_str(), e.is_self)
        })
        .collect()
}

fn strip_label(text: &str) -> &str {
    let t = text.trim_start();
    if let Some((h, rest)) = t.split_once(": ") {
        if h == "You" || h == "Them" || (h.starts_with("Speaker ") && h[8..].chars().all(|c| c.is_ascii_digit())) {
            return rest;
        }
    }
    t
}

/// Relabel `segs` from Meet events; returns the new segs and label → name.
pub fn label(segs: Vec<Seg>, saved: &Saved, rec_start: i64) -> (Vec<Seg>, BTreeMap<String, String>) {
    if saved.events.is_empty() {
        return (segs, BTreeMap::new());
    }
    let sp = spans(&saved.events, rec_start);
    let mut order: Vec<String> = Vec::new();
    let mut out = Vec::with_capacity(segs.len());
    for mut s in segs {
        let (a, b) = (s.start_ms, s.end_ms.max(s.start_ms + 1));
        let mut cover: BTreeMap<(&str, bool), i64> = BTreeMap::new();
        for &(x, y, name, me) in &sp {
            let o = b.min(y) - a.max(x);
            if o > 0 {
                *cover.entry((name, me)).or_default() += o;
            }
        }
        let total: i64 = cover.values().sum();
        let win = cover
            .iter()
            .max_by_key(|(_, v)| **v)
            .filter(|(_, v)| total > 0 && **v as f64 >= total as f64 * MIN_SHARE)
            .map(|(k, _)| *k);
        let body = strip_label(&s.text).to_string();
        let already_you = s.text.trim_start().starts_with("You: ");
        let tag = match win {
            Some((_, true)) => "You".to_string(),
            // The mic/system split is very reliable for "You": keep it.
            _ if already_you => "You".to_string(),
            Some((name, false)) => {
                if !order.iter().any(|o| o == name) {
                    order.push(name.to_string());
                }
                let k = order.iter().position(|o| o == name).unwrap_or(0) + 1;
                format!("Speaker {k}")
            }
            // Meet didn't say; keep a neutral label rather than a stale
            // cloud "Speaker N" that could collide with ours.
            None if s.text.trim_start().starts_with("Speaker ") || s.text.trim_start().starts_with("Them: ") => {
                "Them".to_string()
            }
            None => {
                out.push(s);
                continue;
            }
        };
        s.text = format!("{tag}: {body}");
        out.push(s);
    }
    let names = order.into_iter().enumerate().map(|(i, n)| (format!("Speaker {}", i + 1), n)).collect();
    (out, names)
}

/// Label from the files beside `wav_path` and save the names. No-op without
/// a Meet file.
pub fn label_from_file(segs: Vec<Seg>, wav_path: &str) -> Vec<Seg> {
    let (Some(saved), Some(start)) = (crate::meet::load(wav_path), crate::meet::wav_start_ms(wav_path)) else {
        return segs;
    };
    let (segs, names) = label(segs, &saved, start);
    if !names.is_empty() {
        if let Ok(json) = serde_json::to_string(&names) {
            let _ = std::fs::write(names_path(wav_path), json);
        }
    }
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str, a: i64, b: i64) -> Seg {
        Seg { text: text.into(), lang: "en".into(), start_ms: a, end_ms: b, is_final: true, original_text: None }
    }
    fn ev(t: i64, name: &str, me: bool) -> Ev {
        Ev { t, name: name.into(), is_self: me, app: None }
    }

    #[test]
    fn names_each_line_by_caption_speaker() {
        let start = 1_000_000;
        // Captions lag ~1.2 s behind speech.
        let saved = Saved {
            events: vec![
                ev(start + 1_200, "You", true),
                ev(start + 8_200, "Rahul Shah", false),
                ev(start + 17_200, "Priya K", false),
                ev(start + 22_200, "Rahul Shah", false),
            ],
            participants: vec![],
        };
        let segs = vec![
            seg("You: I will send the sheet.", 0, 6_500),
            seg("Them: I will review it.", 7_000, 16_000),
            seg("Them: Sounds good.", 17_000, 21_000),
            seg("Them: Please send the invite.", 22_000, 26_000),
        ];
        let (out, names) = label(segs, &saved, start);
        assert_eq!(out[0].text, "You: I will send the sheet.");
        assert_eq!(out[1].text, "Speaker 1: I will review it.");
        assert_eq!(out[2].text, "Speaker 2: Sounds good.");
        assert_eq!(out[3].text, "Speaker 1: Please send the invite.");
        assert_eq!(names.get("Speaker 1").map(String::as_str), Some("Rahul Shah"));
        assert_eq!(names.get("Speaker 2").map(String::as_str), Some("Priya K"));
    }

    #[test]
    fn no_events_no_change() {
        let segs = vec![seg("Them: hi", 0, 1000)];
        let (out, names) = label(segs.clone(), &Saved::default(), 0);
        assert_eq!(out, segs);
        assert!(names.is_empty());
    }
}
