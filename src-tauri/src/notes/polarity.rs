//! Deterministic polarity cross-checks between the notes and their sources.
//! Models (especially small local ones) flip "remove car rentals" into
//! "car rental is included", or drop "I won't stay". These checks catch that
//! without another model call and feed the problems into the one retry.

use super::GeneratedNote;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Polarity {
    Negative,
    Positive,
    Neutral,
}

const NEG_LEAD: &[&str] = &["remove", "delete", "drop", "no", "not", "without", "exclude", "skip", "cancel", "stop", "hide"];
const POS_LEAD: &[&str] = &["add", "include", "keep", "show", "put", "use", "enable"];

const NEG_WORDS: &[&str] = &[
    "remove", "removed", "removing", "delete", "deleted", "drop", "dropped", "exclude", "excluded",
    "not", "no", "without", "won't", "wont", "cannot", "can't", "don't", "doesn't", "never", "isn't",
    "aren't", "skip", "skipped", "cancel", "cancelled", "hide", "hidden", "stop", "refused", "declined",
];
const POS_WORDS: &[&str] = &["include", "included", "includes", "add", "added", "keep", "kept", "show", "shown", "will", "is", "are", "confirmed"];

const STOP: &[&str] = &[
    "the", "and", "for", "from", "with", "this", "that", "will", "have", "has", "are", "was", "were",
    "into", "onto", "page", "website", "site", "home", "change", "update", "fix", "make", "also",
    "remove", "add", "include", "keep", "show", "not", "without", "all", "any", "our", "your",
];

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect()
}

/// Crude stem so "rentals"/"rental", "staying"/"stay" match.
fn stem(w: &str) -> String {
    let w = w.trim_end_matches("'s");
    for suf in ["ing", "ed", "s"] {
        if w.len() > suf.len() + 3 {
            if let Some(b) = w.strip_suffix(suf) {
                return b.to_string();
            }
        }
    }
    w.to_string()
}

/// Content words of a phrase, stemmed.
fn objects(s: &str) -> Vec<String> {
    words(s)
        .into_iter()
        .filter(|w| w.chars().count() >= 4 && !STOP.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect()
}

/// Polarity of an instruction line ("Remove Car rentals" → Negative).
pub fn scratch_polarity(line: &str) -> Polarity {
    let w = words(line);
    match w.first().map(String::as_str) {
        Some(f) if NEG_LEAD.contains(&f) => Polarity::Negative,
        Some(f) if POS_LEAD.contains(&f) => Polarity::Positive,
        _ if w.iter().any(|x| x == "no" || x == "not" || x == "without") => Polarity::Negative,
        _ => Polarity::Neutral,
    }
}

/// Polarity of a notes line about an object.
pub fn statement_polarity(line: &str) -> Polarity {
    let w = words(line);
    if w.iter().any(|x| NEG_WORDS.contains(&x.as_str())) {
        Polarity::Negative
    } else if w.iter().any(|x| POS_WORDS.contains(&x.as_str())) {
        Polarity::Positive
    } else {
        Polarity::Neutral
    }
}

fn note_lines(n: &GeneratedNote) -> Vec<String> {
    let mut v = vec![n.summary.clone()];
    v.extend(n.key_points.iter().cloned());
    v.extend(n.decisions.iter().cloned());
    v.extend(n.action_items.iter().map(|a| a.text.clone()));
    // Split the summary/long lines into clauses so one sentence can't hide
    // both "remove X" and "Y is included".
    v.iter()
        .flat_map(|l| l.split([';', '.']).map(str::trim).filter(|c| !c.is_empty()).map(String::from).collect::<Vec<_>>())
        .collect()
}

fn mentions(line: &str, objs: &[String]) -> bool {
    let lw: Vec<String> = objects(line);
    objs.iter().any(|o| lw.contains(o))
}

/// Notes clauses that contradict the polarity of a scratch instruction.
pub fn scratch_conflicts(note: &GeneratedNote, scratch: &str) -> Vec<String> {
    let clauses = note_lines(note);
    let mut out = Vec::new();
    for s in scratch.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let want = scratch_polarity(s);
        if want == Polarity::Neutral {
            continue;
        }
        let objs = objects(s);
        if objs.is_empty() {
            continue;
        }
        for c in clauses.iter().filter(|c| mentions(c, &objs)) {
            let got = statement_polarity(c);
            let flipped = (want == Polarity::Negative && got == Polarity::Positive)
                || (want == Polarity::Positive && got == Polarity::Negative);
            if flipped {
                out.push(format!(
                    "The user's scratch note says \"{s}\" but the notes say \"{c}\" (opposite meaning). Fix it."
                ));
            }
        }
    }
    out.dedup();
    out
}

/// Negatives the notes invent or contradict themselves on: the same object
/// stated both ways, or a pile of "will not have" lines.
pub fn self_conflicts(note: &GeneratedNote) -> Vec<String> {
    let clauses = note_lines(note);
    let mut out = Vec::new();
    let negs: Vec<&String> = clauses.iter().filter(|c| statement_polarity(c) == Polarity::Negative).collect();
    for n in &negs {
        let objs = objects(n);
        if let Some(p) = clauses
            .iter()
            .find(|c| statement_polarity(c) == Polarity::Positive && objects(c).iter().any(|o| objs.contains(o) && o.len() >= 4))
        {
            out.push(format!("The notes contradict themselves: \"{n}\" vs \"{p}\". Keep only what was actually said."));
        }
    }
    let invented = note.key_points.iter().filter(|k| k.to_lowercase().contains("will not have")).count();
    if invented >= 3 {
        out.push("Too many \"will not have\" lines: only state negatives the transcript or scratch actually says.".into());
    }
    out.truncate(6);
    out
}

/// Last line of defence after the retry: remove decisions, key points and
/// action items that state the opposite of a transcript refusal or a
/// negative scratch instruction. Returns how many were dropped.
pub fn drop_contradictions(note: &mut GeneratedNote, transcript: &str, scratch: &str) -> usize {
    let mut neg_objs: Vec<Vec<String>> = refusals(transcript).into_iter().map(|(_, v)| v).collect();
    neg_objs.extend(
        scratch
            .lines()
            .filter(|l| scratch_polarity(l) == Polarity::Negative)
            .map(objects)
            .filter(|o| !o.is_empty()),
    );
    let contradicts = |s: &str| {
        statement_polarity(s) != Polarity::Negative
            && neg_objs.iter().any(|objs| words(s).iter().any(|w| objs.contains(&stem(w))))
    };
    let before = note.decisions.len() + note.key_points.len() + note.action_items.len();
    note.decisions.retain(|d| !contradicts(d));
    note.key_points.retain(|k| !contradicts(k));
    note.action_items.retain(|a| !contradicts(&a.text));
    before - (note.decisions.len() + note.key_points.len() + note.action_items.len())
}

const REFUSAL_MARKERS: &[&str] = &["won't", "wont", "will not", "can't", "cannot", "not going to", "don't", "do not", "refuse"];
const SUBJECTS: &[&str] = &["i", "we", "he", "she", "they", "you"];

/// Refusals in the (English) transcript: "I won't stay", "he can't come".
/// Returns (line, verb stems after the negation).
pub fn refusals(transcript: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for line in transcript.lines() {
        let low = line.to_lowercase();
        for m in REFUSAL_MARKERS {
            let Some(i) = low.find(m) else { continue };
            let before = words(&low[..i]);
            if !before.iter().rev().take(4).any(|w| SUBJECTS.contains(&w.as_str())) {
                continue;
            }
            let after: Vec<String> = words(&low[i + m.len()..])
                .into_iter()
                .filter(|w| !["be", "really", "even", "just", "able", "to", "going", "the", "a", "there", "here", "that", "this", "it", "them", "him", "her", "you", "me", "us"].contains(&w.as_str()))
                .take(2)
                .filter(|w| w.chars().count() >= 3)
                .map(|w| stem(&w))
                .collect();
            if !after.is_empty() {
                out.push((line.trim().to_string(), after));
            }
            break;
        }
    }
    out.truncate(12);
    out
}

/// Refusals the notes drop or flip. A refusal counts as kept when some clause
/// mentions its verb AND is negative.
pub fn missing_refusals(note: &GeneratedNote, transcript: &str) -> Vec<String> {
    let clauses = note_lines(note);
    let mut out = Vec::new();
    for (line, verbs) in refusals(transcript) {
        let about: Vec<&String> = clauses
            .iter()
            .filter(|c| words(c).iter().any(|w| verbs.contains(&stem(w))))
            .collect();
        let kept = about.iter().any(|c| statement_polarity(c) == Polarity::Negative);
        if !kept {
            let flipped = about.first().map(|c| format!(" (the notes say \"{c}\")")).unwrap_or_default();
            out.push(format!(
                "The transcript has a refusal: \"{line}\"{flipped}. Keep it as a negative key point (who will NOT do what)."
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(kp: &[&str], dec: &[&str]) -> GeneratedNote {
        GeneratedNote {
            summary: String::new(),
            key_points: kp.iter().map(|s| s.to_string()).collect(),
            decisions: dec.iter().map(|s| s.to_string()).collect(),
            action_items: vec![],
            open_questions: vec![],
            model: String::new(),
            speakers: Default::default(),
        }
    }

    #[test]
    fn flags_remove_vs_included() {
        let n = note(&[], &["Car rental is included in services"]);
        assert_eq!(scratch_conflicts(&n, "Remove Car rentals").len(), 1);
        let ok = note(&[], &["Remove car rentals from services"]);
        assert!(scratch_conflicts(&ok, "Remove Car rentals").is_empty());
        let rev = note(&["Customer photos will not be shown in reviews"], &[]);
        assert_eq!(scratch_conflicts(&rev, "add photos to reviews").len(), 1);
        assert!(scratch_conflicts(&n, "9999+ travellers").is_empty());
    }

    #[test]
    fn flags_self_contradiction() {
        let n = note(
            &["The website will not have a travel insurance section", "x will not have a", "y will not have b"],
            &["Navigation includes passport, forex, travel insurance"],
        );
        let p = self_conflicts(&n);
        assert!(p.iter().any(|x| x.contains("contradict")));
        assert!(p.iter().any(|x| x.contains("Too many")));
        assert!(self_conflicts(&note(&["Car rental removed"], &["Show prices"])).is_empty());
    }

    #[test]
    fn refusal_must_survive() {
        let t = "So we go at ten.\nMan, I will not stay there tonight.\nOkay.";
        assert_eq!(refusals(t).len(), 1);
        let dropped = note(&["Departure at 11 AM"], &[]);
        assert_eq!(missing_refusals(&dropped, t).len(), 1);
        let flipped = note(&["He will stay there overnight"], &[]);
        assert!(missing_refusals(&flipped, t)[0].contains("notes say"));
        let kept = note(&["Manoj will not stay overnight"], &[]);
        assert!(missing_refusals(&kept, t).is_empty());
        let mut both = note(&["Manoj will not stay overnight"], &["Do not stay overnight", "Stay at the location overnight", "Leave at 11"]);
        assert_eq!(drop_contradictions(&mut both, t, "Remove Car rentals"), 1);
        assert_eq!(both.decisions, vec!["Do not stay overnight", "Leave at 11"]);
    }
}
