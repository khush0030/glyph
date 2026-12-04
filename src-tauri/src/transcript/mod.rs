//! Deterministic transcript post-processing, shared by every Transcriber
//! (Sarvam batch, local Whisper) and by note generation (which receives the
//! transcript as joined text, including legacy meetings).
//!
//! What it fixes (all seen in real Glyph meetings, see the audit in the
//! fix/notes-quality branch):
//! - hallucination loops inside a line ("тысяч тысяч тысяч …", "We can do that.
//!   We can do that. We can do that.") and across lines (the same line 5x);
//! - live-partial duplicates (a zero-length copy of the next segment);
//! - stray foreign-script tokens (Cyrillic/CJK) in a Hindi/English call;
//! - silence hallucinations ("Thank you." spanning 30 s of nothing);
//! - punctuation debris (". .", leading "- ");
//! - fragments split mid-sentence by the STT;
//! - speaker labels numbered by the STT's internal ids (renumbered by first
//!   appearance, dropped when only one speaker remains).
//!
//! It never rewrites words: only noise is removed. Turning any leftover
//! Hindi into English is pass 1's job (notes/pipeline.rs).

pub mod meet;
pub mod sides;

use crate::whisper::Seg;

/// One transcript line with an optional speaker label.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub speaker: Option<String>,
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub lang: String,
    /// The words as spoken when `text` is an English translation. Carried
    /// through untouched (never scrubbed); joined when fragments merge.
    pub original: Option<String>,
}

/// Max gap between two fragments of the same speaker that may be merged.
const MERGE_GAP_MS: i64 = 1_200;
/// Merged lines stop growing past this many characters.
const MERGE_MAX_CHARS: usize = 280;
/// How many previous lines a duplicate is looked for in.
const DUP_WINDOW: usize = 8;

/// Short phrases whisper/Scribe emit on silence or music.
const SILENCE_PHRASES: &[&str] = &[
    "thank you",
    "thank you.",
    "thanks for watching",
    "thanks for watching!",
    "thank you for watching",
    "please subscribe",
    "subscribe to my channel",
    "beep",
    "music",
    "(music)",
    "[music]",
    "you",
    "bye",
    "good night",
];

// ---- public API -------------------------------------------------------------

/// Clean STT segments (both engines call this before returning).
pub fn clean_segments(segs: Vec<Seg>) -> Vec<Seg> {
    let lines = segs
        .into_iter()
        .map(|s| {
            let (speaker, text) = split_speaker(&s.text);
            Line {
                speaker,
                text,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
                lang: s.lang,
                original: s.original_text,
            }
        })
        .collect();
    clean_lines(lines)
        .into_iter()
        .map(|l| Seg {
            text: l.render(),
            lang: l.lang,
            start_ms: l.start_ms,
            end_ms: l.end_ms,
            is_final: true,
            original_text: l.original,
        })
        .collect()
}

/// Clean a transcript given as text (one line per segment). Accepts the app's
/// own export format too (`[0:00–0:02] (en) text`), so stored and exported
/// transcripts can be fed straight in. Returns one line per cleaned segment.
pub fn clean_text(transcript: &str) -> String {
    let lines = transcript
        .lines()
        .filter_map(parse_text_line)
        .collect::<Vec<_>>();
    clean_lines(lines)
        .iter()
        .map(Line::render)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The full pipeline over parsed lines.
pub fn clean_lines(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for mut l in lines {
        l.text = scrub(&l.text);
        if !has_words(&l.text) {
            continue;
        }
        if is_silence_hallucination(&l) {
            continue;
        }
        l.lang = line_lang(&l.text, &l.lang);
        if let Some(i) = find_duplicate(&out, &l) {
            // Keep one copy; prefer real timing over a zero-length partial and
            // the longer text when one is a prefix of the other.
            let prev = &mut out[i];
            if prev.end_ms <= prev.start_ms && l.end_ms > l.start_ms {
                prev.start_ms = l.start_ms;
                prev.end_ms = l.end_ms;
            }
            if l.text.chars().count() > prev.text.chars().count() {
                prev.text = l.text;
                if l.original.is_some() {
                    prev.original = l.original;
                }
            } else if prev.original.is_none() {
                prev.original = l.original;
            }
            continue;
        }
        out.push(l);
    }
    let out = merge_fragments(out);
    relabel_speakers(out)
}

impl Line {
    pub fn render(&self) -> String {
        match &self.speaker {
            Some(s) => format!("{s}: {}", self.text),
            None => self.text.clone(),
        }
    }
}

// ---- parsing ---------------------------------------------------------------

/// "Speaker 3: hello" → (Some("Speaker 3"), "hello"). Only the STT's own
/// "Speaker N" form is treated as a label, so "Note: x" stays text.
fn split_speaker(text: &str) -> (Option<String>, String) {
    let t = text.trim();
    if let Some((head, rest)) = t.split_once(':') {
        let head = head.trim();
        let mut parts = head.split_whitespace();
        if let (Some(w), Some(n), None) = (parts.next(), parts.next(), parts.next()) {
            if w.eq_ignore_ascii_case("speaker") && n.chars().all(|c| c.is_ascii_digit()) {
                return (Some(format!("Speaker {n}")), rest.trim().to_string());
            }
        }
        if head == "You" || head == "Them" {
            return (Some(head.to_string()), rest.trim().to_string());
        }
    }
    (None, t.to_string())
}

/// Parse one text line, stripping an optional `[m:ss–m:ss]` timestamp and
/// `(xx)` language tag. Header lines ("Title — transcript") are skipped.
fn parse_text_line(raw: &str) -> Option<Line> {
    let mut s = raw.trim();
    if s.is_empty() || s.ends_with("— transcript") {
        return None;
    }
    let (mut start_ms, mut end_ms) = (0, 0);
    if s.starts_with('[') {
        if let Some(close) = s.find(']') {
            let stamp = &s[1..close];
            let mut it = stamp.split(['–', '-']);
            if let (Some(a), Some(b)) = (it.next(), it.next()) {
                start_ms = clock_ms(a);
                end_ms = clock_ms(b);
            }
            s = s[close + 1..].trim_start();
        }
    }
    let mut lang = String::new();
    if s.starts_with('(') {
        if let Some(close) = s.find(')') {
            let tag = &s[1..close];
            if tag.len() <= 3 && tag.chars().all(|c| c.is_ascii_lowercase()) {
                lang = tag.to_string();
                s = s[close + 1..].trim_start();
            }
        }
    }
    let (speaker, text) = split_speaker(s);
    Some(Line {
        speaker,
        text,
        start_ms,
        end_ms,
        lang,
        original: None,
    })
}

fn clock_ms(s: &str) -> i64 {
    s.trim()
        .split(':')
        .filter_map(|p| p.trim().parse::<i64>().ok())
        .fold(0, |acc, n| acc * 60 + n)
        * 1000
}

// ---- line-level scrubbing -------------------------------------------------

/// Letters outside Latin and Devanagari are STT noise in a Hindi/English
/// meeting (Cyrillic "тысяч", CJK "東", Arabic, Hangul …). Devanagari is kept
/// so an engine that falls back to it loses nothing; pass 1 renders it into
/// English.
fn is_foreign_script(c: char) -> bool {
    c.is_alphabetic() && !c.is_ascii_alphabetic() && !('\u{0900}'..='\u{097F}').contains(&c) && !matches!(c as u32, 0x00C0..=0x024F)
}

/// Remove stray-script tokens, collapse in-line repetition loops, and tidy
/// punctuation debris. Keeps Devanagari and Latin exactly as spoken.
pub fn scrub(text: &str) -> String {
    let tokens: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.chars().any(is_foreign_script))
        .collect();
    let mut tokens: Vec<String> = tokens.iter().map(|t| t.to_string()).collect();
    // Collapsing short loops can expose a longer one; repeat until stable.
    for _ in 0..3 {
        let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
        let next = collapse_repeats(&refs);
        if next.len() == tokens.len() {
            break;
        }
        tokens = next;
    }
    let mut s = tokens.join(" ");
    // Punctuation debris: ". ." / ". , ." runs and leading dashes.
    loop {
        let before = s.len();
        s = s.replace(" . ", " ").replace(". .", ".").replace(" ,", ",").replace(" .", ".");
        if s.len() == before {
            break;
        }
    }
    s.trim()
        .trim_start_matches(['-', '–', '.', ',', ' '])
        .trim()
        .to_string()
}

fn norm_token(t: &str) -> String {
    t.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Collapse a phrase of 1..=8 tokens repeated back-to-back: 3+ copies always
/// collapse to one; 2 copies collapse when the phrase is 3+ tokens long
/// ("we can know that we can know that"). Short doubles ("haan haan", "very,
/// very") are natural speech and stay.
fn collapse_repeats(tokens: &[&str]) -> Vec<String> {
    let norm: Vec<String> = tokens.iter().map(|t| norm_token(t)).collect();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    'outer: while i < tokens.len() {
        for n in 1..=8 {
            if i + 2 * n > tokens.len() {
                continue;
            }
            let phrase = &norm[i..i + n];
            if phrase.iter().all(|p| p.is_empty()) {
                continue;
            }
            let mut reps = 1;
            while i + (reps + 1) * n <= tokens.len()
                && norm[i + reps * n..i + (reps + 1) * n] == *phrase
            {
                reps += 1;
            }
            if reps >= 3 || (reps == 2 && n >= 3) {
                // Keep the LAST copy's raw tokens: it carries the final punctuation.
                let last = i + (reps - 1) * n;
                out.extend(tokens[last..last + n].iter().map(|t| t.to_string()));
                i += reps * n;
                continue 'outer;
            }
        }
        out.push(tokens[i].to_string());
        i += 1;
    }
    out
}

fn has_words(s: &str) -> bool {
    s.chars().any(|c| c.is_alphanumeric())
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().filter(|w| has_words(w)).count()
}

/// A short stock phrase stretched over a long span of audio is the model
/// filling silence, not speech.
fn is_silence_hallucination(l: &Line) -> bool {
    let dur = l.end_ms - l.start_ms;
    let key = l.text.trim().to_lowercase();
    let key = key.trim_end_matches(['.', '!', '?']);
    let stock = SILENCE_PHRASES
        .iter()
        .any(|p| p.trim_end_matches(['.', '!']) == key);
    if key.contains("subtitles by")
        || key.contains("thanks for watching")
        || matches!(key, "foreign" | "[foreign]" | "(foreign)" | "[music]" | "(music)")
    {
        return true;
    }
    (stock && dur >= 5_000) || (word_count(&l.text) <= 3 && dur >= 15_000)
}

/// Script-based language tag for a line: Devanagari → "hi"; otherwise keep the
/// engine's tag, except an engine tag of "hi"/"hin" on pure-Latin text stays
/// "hi" (romanised Hinglish is still Hindi speech). Never changes the text.
pub fn line_lang(text: &str, engine_lang: &str) -> String {
    let (deva, latin) = script_counts(text);
    let tag = engine_lang.trim();
    let base = match tag {
        "hin" => "hi",
        "eng" => "en",
        t => t,
    };
    if deva > 0 && deva >= latin {
        "hi".into()
    } else if deva > 0 {
        // Mixed script on one line: code-switched Hinglish.
        "hi".into()
    } else {
        base.to_string()
    }
}

/// (Devanagari letters, Latin letters) in a string.
pub fn script_counts(text: &str) -> (usize, usize) {
    let mut deva = 0;
    let mut latin = 0;
    for c in text.chars() {
        if ('\u{0900}'..='\u{097F}').contains(&c) {
            deva += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    (deva, latin)
}

// ---- cross-line passes -----------------------------------------------------

fn norm_line(s: &str) -> String {
    s.split_whitespace()
        .map(norm_token)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Index of a recent line this one duplicates: same normalised text, or one is
/// a prefix of the other (live partial vs final) for lines of 4+ words.
/// Very short lines ("Yes.", "Okay.") repeat naturally and only count as
/// duplicates when they land back to back 3+ times.
fn find_duplicate(out: &[Line], l: &Line) -> Option<usize> {
    let n = norm_line(&l.text);
    if n.is_empty() {
        return None;
    }
    let words = n.split(' ').count();
    let lo = out.len().saturating_sub(DUP_WINDOW);
    if words < 4 {
        // Back-to-back loop of a short line: keep at most two in a row.
        let k = out.len();
        if k >= 2 && norm_line(&out[k - 1].text) == n && norm_line(&out[k - 2].text) == n {
            return Some(k - 1);
        }
        return None;
    }
    (lo..out.len()).rev().find(|&i| {
        let p = norm_line(&out[i].text);
        p == n || (p.split(' ').count() >= 4 && (p.starts_with(&n) || n.starts_with(&p)))
    })
}

fn ends_sentence(s: &str) -> bool {
    s.trim_end()
        .ends_with(['.', '?', '!', '।', '॥', '…'])
}

/// Join fragments the STT split mid-sentence: same speaker, small gap, the
/// previous fragment does not end a sentence, and the result stays short.
fn merge_fragments(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    for l in lines {
        if let Some(prev) = out.last_mut() {
            let gap = l.start_ms - prev.end_ms;
            let timed = prev.end_ms > 0 || l.start_ms > 0;
            if prev.speaker == l.speaker
                && timed
                && (0..=MERGE_GAP_MS).contains(&gap)
                && !ends_sentence(&prev.text)
                && prev.text.chars().count() + l.text.chars().count() < MERGE_MAX_CHARS
            {
                prev.text = format!("{} {}", prev.text, l.text);
                prev.end_ms = l.end_ms;
                prev.original = match (prev.original.take(), l.original) {
                    (Some(a), Some(b)) if a == b => Some(a),
                    (Some(a), Some(b)) => Some(format!("{a} {b}")),
                    (a, b) => a.or(b),
                };
                if prev.lang != l.lang && script_counts(&prev.text).0 > 0 {
                    prev.lang = "hi".into();
                }
                continue;
            }
        }
        out.push(l);
    }
    out
}

/// Renumber speakers 1..n by first appearance; drop labels when one speaker.
fn relabel_speakers(mut lines: Vec<Line>) -> Vec<Line> {
    let mut order: Vec<String> = Vec::new();
    for l in &lines {
        if let Some(s) = &l.speaker {
            if !order.contains(s) {
                order.push(s.clone());
            }
        }
    }
    if order.len() <= 1 {
        for l in &mut lines {
            l.speaker = None;
        }
        return lines;
    }
    for l in &mut lines {
        if let Some(s) = &l.speaker {
            if s == "You" || s == "Them" {
                continue; // channel labels, not STT ids
            }
            if let Some(i) = order.iter().position(|o| o == s) {
                l.speaker = Some(format!("Speaker {}", i + 1));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(sp: Option<&str>, t: &str, a: i64, b: i64) -> Line {
        Line {
            speaker: sp.map(String::from),
            text: t.into(),
            start_ms: a,
            end_ms: b,
            lang: String::new(),
            original: None,
        }
    }

    #[test]
    fn collapses_inline_loops() {
        assert_eq!(
            scrub("We can do that. We can do that. We can do that. We can do that."),
            "We can do that."
        );
        assert_eq!(scrub("we can know that we can know that we can know that."), "we can know that.");
        assert_eq!(scrub("In 2010 we paid a тысяч of тысяч тысяч тысяч"), "In 2010 we paid a of");
        // natural doubles survive
        assert_eq!(scrub("haan haan, very, very good"), "haan haan, very, very good");
    }

    #[test]
    fn drops_repeated_lines_and_partials() {
        let lines = vec![
            line(None, "He can be diluted very easily. Okay? And he runs the risk.", 0, 0),
            line(None, "He can be diluted very easily. Okay? And he runs the risk.", 0, 28_000),
            line(None, "We paid a lot of money.", 30_000, 32_000),
            line(None, "We paid a lot of money.", 32_000, 34_000),
            line(None, "We paid a lot of money.", 34_000, 36_000),
        ];
        let out = clean_lines(lines);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].end_ms, 28_000);
        assert_eq!(out[1].text, "We paid a lot of money.");
    }

    #[test]
    fn short_replies_repeat_but_not_loop() {
        let lines = vec![
            line(None, "Yes.", 0, 1000),
            line(None, "Okay.", 1000, 2000),
            line(None, "Yes.", 2000, 3000),
        ];
        assert_eq!(clean_lines(lines).len(), 3);
        let loopy = vec![
            line(None, "Yes.", 0, 1000),
            line(None, "Yes.", 1000, 2000),
            line(None, "Yes.", 2000, 3000),
            line(None, "Yes.", 3000, 4000),
        ];
        assert_eq!(clean_lines(loopy).len(), 2);
    }

    #[test]
    fn drops_silence_hallucinations() {
        let lines = vec![
            line(None, "Thank you.", 30_000, 59_000),
            line(None, "Thank you.", 60_000, 61_000),
            line(None, "All right.", 303_000, 333_000),
        ];
        let out = clean_lines(lines);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].start_ms, 60_000);
    }

    #[test]
    fn merges_fragments_same_speaker_only() {
        let lines = vec![
            line(Some("Speaker 4"), "the next one is clear on this,", 5_000, 8_000),
            line(Some("Speaker 4"), "and move on.", 8_200, 10_000),
            line(Some("Speaker 2"), "तो ग्यारह बजे चलते हैं", 10_100, 11_000),
            line(Some("Speaker 4"), "theek hai", 11_100, 12_000),
        ];
        let out = clean_lines(lines);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].text, "the next one is clear on this, and move on.");
        // renumbered by first appearance
        assert_eq!(out[0].speaker.as_deref(), Some("Speaker 1"));
        assert_eq!(out[1].speaker.as_deref(), Some("Speaker 2"));
        assert_eq!(out[1].lang, "hi");
        assert_eq!(out[1].text, "तो ग्यारह बजे चलते हैं");
    }

    #[test]
    fn single_speaker_labels_dropped() {
        let out = clean_lines(vec![line(Some("Speaker 3"), "hello.", 0, 1000)]);
        assert_eq!(out[0].speaker, None);
    }

    #[test]
    fn parses_export_format_and_keeps_script() {
        let t = "R&S — transcript\n\n[0:21–0:31] (en) We can do that. We can do that. We can do that.\n[0:31–0:35] (hi) हाँ, सर बोलिए।\n[1:00–1:02] Speaker 2: kal tak bhej dena.";
        let out = clean_text(t);
        assert_eq!(out, "We can do that.\nहाँ, सर बोलिए।\nkal tak bhej dena.");
    }

    #[test]
    fn clean_segments_roundtrip() {
        let segs = vec![
            Seg { text: "Speaker 2: hello there".into(), lang: "en".into(), start_ms: 0, end_ms: 900, is_final: true, original_text: None },
            Seg { text: "Speaker 1: kaise ho?".into(), lang: "hi".into(), start_ms: 1000, end_ms: 2000, is_final: true, original_text: None },
        ];
        let out = clean_segments(segs);
        assert_eq!(out[0].text, "Speaker 1: hello there");
        assert_eq!(out[1].text, "Speaker 2: kaise ho?");
        assert_eq!(out[1].lang, "hi");
    }

    /// Corpus check: GLYPH_CLEAN_DIR=<meetings dir> cargo test clean_corpus -- --ignored --nocapture
    #[test]
    #[ignore]
    fn clean_corpus() {
        let Ok(dir) = std::env::var("GLYPH_CLEAN_DIR") else { return };
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten() {
            let p = e.path().join("transcript.txt");
            let Ok(t) = std::fs::read_to_string(&p) else { continue };
            let out = clean_text(&t);
            let raw = t.lines().filter(|l| l.starts_with('[')).count();
            eprintln!("{:?}: {} lines / {} chars -> {} lines / {} chars", e.file_name(), raw, t.chars().count(), out.lines().count(), out.chars().count());
            let _ = std::fs::write(e.path().join("transcript.cleaned.txt"), out);
        }
    }

    #[test]
    fn clean_segments_keeps_original_text() {
        let segs = vec![
            Seg { text: "Do not add two crore".into(), lang: "hi".into(), start_ms: 0, end_ms: 900, is_final: true, original_text: Some("दो करोड़ मत".into()) },
            Seg { text: "to the budget.".into(), lang: "hi".into(), start_ms: 1000, end_ms: 2000, is_final: true, original_text: Some("जोड़िएगा".into()) },
        ];
        let out = clean_segments(segs);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text, "Do not add two crore to the budget.");
        assert_eq!(out[0].original_text.as_deref(), Some("दो करोड़ मत जोड़िएगा"));
    }
}
