//! Real names for speaker labels ("Them", "Speaker 2"), grounded in the
//! meeting's calendar attendees. The notes model proposes a mapping; this
//! module keeps only names that are real (an attendee, or said in the
//! transcript), fills the obvious 1:1 case, and rewrites labels to names
//! across the notes. "You" is never renamed.

use std::collections::BTreeMap;

use super::GeneratedNote;

/// Speaker labels in transcript order of first appearance.
pub fn labels(transcript: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for l in transcript.lines() {
        if let (Some(s), _) = super::tasks::strip_line(l) {
            if !v.contains(&s) {
                v.push(s);
            }
        }
    }
    v
}

/// The roster spelling for `name` (full or first-name match), or the name
/// itself when it is said in the transcript; None when it is neither.
fn ground(name: &str, roster: &[String], transcript_low: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() || n.eq_ignore_ascii_case("you") || n.to_lowercase().starts_with("speaker") {
        return None;
    }
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    if let Some(r) = roster
        .iter()
        .find(|r| r.eq_ignore_ascii_case(n) || first(r) == first(n))
    {
        return Some(r.clone());
    }
    transcript_low.contains(&n.to_lowercase()).then(|| n.to_string())
}

/// Check the model's mapping, add the 1:1 default, and apply names.
pub fn finalize(note: &mut GeneratedNote, transcript: &str, roster: &[String], known: &BTreeMap<String, String>) {
    let labels = labels(transcript);
    let low = transcript.to_lowercase();
    // Names from the meeting app are certain and win over the model.
    let mut map: BTreeMap<String, String> = known
        .iter()
        .filter(|(k, _)| labels.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (k, v) in &note.speakers {
        if k != "You" && labels.contains(k) && !map.contains_key(k) {
            if let Some(name) = ground(v, roster, &low) {
                if !map.values().any(|x| x == &name) {
                    map.insert(k.clone(), name);
                }
            }
        }
    }
    // 1:1 call recorded with You/Them and exactly one other attendee.
    if roster.len() == 1 && labels.iter().any(|l| l == "Them") && !map.contains_key("Them") {
        map.insert("Them".into(), roster[0].clone());
    }
    apply(note, &map, None);
    note.speakers = map;
}

/// Replace label (or a previous name, when renaming) with the name in
/// owners and prose. Prose only rewrites "Speaker N" and old names, never
/// the bare word "Them".
pub fn apply(note: &mut GeneratedNote, map: &BTreeMap<String, String>, previous: Option<&BTreeMap<String, String>>) {
    for (label, name) in map {
        let old = previous.and_then(|p| p.get(label)).cloned().unwrap_or_else(|| label.clone());
        if &old == name {
            continue;
        }
        for a in &mut note.action_items {
            if a.assignee.as_deref() == Some(old.as_str()) {
                a.assignee = Some(name.clone());
            }
        }
        if old == "Them" {
            continue;
        }
        let fix = |s: &mut String| *s = replace_word(s, &old, name);
        fix(&mut note.summary);
        note.key_points.iter_mut().for_each(fix);
        note.decisions.iter_mut().for_each(fix);
        note.open_questions.iter_mut().for_each(fix);
        for a in &mut note.action_items {
            fix(&mut a.text);
        }
    }
}

/// Replace whole-word occurrences ("Speaker 1" must not hit "Speaker 12").
fn replace_word(s: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(old) {
        let after = &rest[i + old.len()..];
        let before_ok = rest[..i].chars().last().map_or(true, |c| !c.is_alphanumeric());
        let after_ok = after.chars().next().map_or(true, |c| !c.is_alphanumeric());
        out.push_str(&rest[..i]);
        out.push_str(if before_ok && after_ok { new } else { old });
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(v: serde_json::Value) -> GeneratedNote {
        super::super::parse_notes(&v)
    }

    const T: &str = "[0:00–0:06] (hi) Speaker 1: Hello Rahul, I will send the pricing sheet.\n\
[0:07–0:16] (hi) Speaker 2: Thanks Lekha. I will review it by Friday.\n\
[0:22–0:26] (hi) Speaker 12: hi.";

    #[test]
    fn keeps_grounded_names_and_rewrites_labels() {
        let mut n = note(serde_json::json!({
            "summary": "Speaker 1 and Speaker 2 met; Speaker 12 joined.",
            "key_points": [], "decisions": [], "open_questions": [],
            "action_items": [{"text": "Review the sheet", "assignee": "Speaker 2"}],
            "speakers": {"Speaker 1": "Lekha", "Speaker 2": "rahul", "Speaker 12": "Bob", "You": "Khush"}
        }));
        finalize(&mut n, T, &["Rahul Shah".into()], &BTreeMap::new());
        assert_eq!(n.speakers.get("Speaker 1").map(String::as_str), Some("Lekha")); // said in call
        assert_eq!(n.speakers.get("Speaker 2").map(String::as_str), Some("Rahul Shah")); // roster spelling
        assert!(!n.speakers.contains_key("Speaker 12")); // "Bob" is invented
        assert_eq!(n.summary, "Lekha and Rahul Shah met; Speaker 12 joined.");
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("Rahul Shah"));
    }

    #[test]
    fn one_to_one_names_them_without_touching_prose() {
        let t = "[0:00–0:03] You: send it please.\n[0:04–0:06] Them: I will send them today.";
        let mut n = note(serde_json::json!({
            "summary": "They agreed to send them today.", "key_points": [], "decisions": [], "open_questions": [],
            "action_items": [{"text": "Send the files", "assignee": "Them"}]
        }));
        finalize(&mut n, t, &["Priya K".into()], &BTreeMap::new());
        assert_eq!(n.speakers.get("Them").map(String::as_str), Some("Priya K"));
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("Priya K"));
        assert_eq!(n.summary, "They agreed to send them today.");
    }
}
