//! Prompts and the output schema for the note pipeline. Written to work the
//! same on a large cloud model (Sarvam sarvam-105b) and a mid-size local one
//! (qwen3 30B via Ollama): plain instructions, one concrete example per rule,
//! strict JSON out, and the language decision made in code (not left to the
//! model) so weaker models cannot drift into translating.

use serde_json::{json, Value};

use crate::transcript::script_counts;

/// The language the meeting was spoken in (detected from the transcript).
/// Notes are always written in English; this only picks extra rendering rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesLanguage {
    English,
    /// Hindi-English mix, written in Latin script as spoken.
    Hinglish,
    /// Hindi in Devanagari (English terms stay as spoken).
    Hindi,
}

impl NotesLanguage {
    /// Extra rendering rule for the notes, given the language spoken.
    pub fn source_rule(self) -> &'static str {
        match self {
            NotesLanguage::English => "",
            NotesLanguage::Hinglish | NotesLanguage::Hindi => HINDI_FIDELITY,
        }
    }
}

/// Common romanised-Hindi function words; their density separates Hinglish
/// written in Latin script from English.
const HINGLISH_MARKERS: &[&str] = &[
    "hai", "hain", "nahi", "nahin", "kya", "toh", "to", "haan", "bhi", "kar", "karna", "karo",
    "karenge", "ke", "ki", "ko", "mein", "se", "ho", "hoga", "tha", "thi", "aur", "yeh", "woh",
    "wo", "ye", "bhai", "acha", "accha", "theek", "thik", "abhi", "kal", "bolo", "matlab", "na",
    "par", "pe", "wala", "wali", "hum", "humko", "apna", "log", "kuch", "sab", "bata", "dena",
];

pub fn detect_language(transcript: &str) -> NotesLanguage {
    let (deva, latin) = script_counts(transcript);
    let letters = (deva + latin).max(1);
    let deva_share = deva as f32 / letters as f32;
    if deva_share >= 0.5 {
        return NotesLanguage::Hindi;
    }
    let words: Vec<String> = transcript
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_ascii_alphabetic())
                .flat_map(char::to_lowercase)
                .collect()
        })
        .filter(|w: &String| !w.is_empty())
        .collect();
    let markers = words
        .iter()
        .filter(|w| HINGLISH_MARKERS.contains(&w.as_str()))
        .count();
    // "to"/"na"/"par" also occur in English; real Hinglish runs well above 10%.
    let marker_share = markers as f32 / words.len().max(1) as f32;
    if deva_share >= 0.15 || marker_share >= 0.12 {
        NotesLanguage::Hinglish
    } else {
        NotesLanguage::English
    }
}

// ---- pass 1: proofread ------------------------------------------------------

pub const PROOFREAD_PROMPT: &str = "You proofread one chunk of a speech-to-text meeting transcript. The transcript should be clean English (the original speech is stored separately).

Rules:
1. Output the SAME lines in the SAME order, one output line per input line. Keep any 'Speaker N:', 'You:' or 'Them:' prefix exactly.
2. Fix obvious recognition errors, spelling and punctuation using context. Remove filler sounds (um, uh, hmm) and stutters.
3. If a line is still in Hindi or Hinglish, render its meaning in natural English. Keep every negation (नहीं / nahi / mat = NOT) and keep who does what (मैं / main = I, आप / aap = you, वो / woh = he/she/they, हम / apan = we). Keep names, places, numbers and product terms as said.
4. Never summarise, add, reorder or drop information. If a line is garbled and you cannot tell what was said, copy it unchanged.
5. Output only the transcript lines. No preamble, no notes, no code fences.";

// ---- pass 1b: condense very long meetings ---------------------------------

pub const CONDENSE_PROMPT: &str = "You condense one part of a long meeting transcript into dense notes for a later summariser.

Write short bullet lines ('- ...') covering every concrete fact: topics, numbers, amounts, dates, names, proposals, objections, agreements, and every commitment or request with who will do it and by when (quote the person's name exactly as said). Skip greetings, mic checks and small talk. Never invent anything.
Write in English. Output only the bullet lines.";

// ---- pass 2: notes ----------------------------------------------------------

/// Appended when the meeting was in Hindi/Hinglish: the English rendering
/// must keep negation and who-does-what (a real call had "मैं तो नहीं
/// रुकूंगा" turned into "he will stay").
const HINDI_FIDELITY: &str = "

MEANING FIDELITY (this meeting was in Hindi/Hinglish): render meaning, not word order.
- Keep every negation. नहीं / नही / मत / ना / nahi / mat flip the meaning: \"मैं तो नहीं रुकूंगा\" = \"I will NOT stay\"; \"woh nahi aayega\" = \"he will NOT come\".
- 'You:' lines were said by the user (their own microphone); 'Them:' lines by the other side of the call. These labels come from the audio and are reliable: never credit a 'Them:' line to the user or a 'You:' line to someone else.
- Keep who does what. मैं / main = the speaker, आप / aap / tum = the listener, वो / woh = a third person, अपन / hum = we. Do not move an action to a different person.
- Questions stay questions (क्या / kya / ...?): do not turn \"9 बजे?\" into a decision.
- If you cannot tell who said or will do something, leave the owner out rather than guess.";

const NOTES_PROMPT: &str = "You write meeting notes for a busy person who was in the meeting, from a speech-to-text transcript plus their own scratch notes. The notes must tell them exactly what happened and what happens next.

Return ONE JSON object and nothing else:
{\"summary\": string, \"key_points\": [string], \"decisions\": [string], \"open_questions\": [string], \"action_items\": [{\"text\": string, \"assignee\": string, \"due_hint\": string}], \"speakers\": {label: name}}

LANGUAGE: write every field in clear English, whatever language the meeting was in (the transcript itself is kept separately, as spoken). Keep names, places, numbers, amounts and product terms exactly as said. A Hindi term may appear in quotes with a short English gloss when its meaning matters (e.g. \"jugaad\" (workaround)). No Devanagari outside such quotes.{SOURCE_RULE} Everything you write must come from THIS transcript and scratch notes; the <...> shapes below are templates, never content.

summary: {SUMMARY_LEN} Say what actually happened: who was involved (names if said), the concrete subject, and where it landed (outcome, agreement, or next step). Use the specific nouns and numbers from the meeting.
  Bad: \"The meeting focused on reviewing the report and discussing growth.\"
  Good shape: \"<who> <did what> on <the concrete subject>; <what was concluded or agreed>; <next step and when>.\" Fill it ONLY with facts from this transcript.
  Never start with 'The meeting', 'The team discussed', 'This meeting' or 'In this meeting'.

key_points: {KP_LEN} One line each, specific: facts, numbers, options weighed, concerns, context needed later. Start each with its topic. Do not repeat the summary, a decision or an action item.

decisions: only things that were actually settled or agreed (\"final hai\", \"let's go with X\", \"theek hai, yahi karte hain\"). A proposal, opinion or wish is NOT a decision. A time or plan the other side accepts (\"Thursday 11 works\", \"haan, chalega\") IS a decision, and so is an agreement NOT to do something (\"we will not do the launch this month\"). Use [] if nothing was settled.

action_items: every commitment or request (\"I'll send it\", \"can you check\", \"bhej dena\", \"kar dunga\"). ONE item per task: never join two tasks, or two people's tasks, into one item.
  text: starts with a verb and is specific enough to act on (a verb plus the concrete object from this meeting, never just \"Follow up\").
  assignee: the person's name exactly as it appears in the transcript or scratch notes. If only a speaker label is known, use it (\"Speaker 2\"). A commitment on a 'You:' line (\"main bhej dunga\", \"I'll send it\") belongs to \"You\"; one on a 'Them:' line belongs to the other side (use their name if the transcript gives it). WHO OWNS IT, when lines carry speaker labels: \"I will / main ... dunga / dungi\" belongs to the speaker of that line; a request (\"please send\", \"can you\", \"aap bhej dijiye\", \"bhej dena\") belongs to the person being asked, which in a two-speaker call is the OTHER speaker. Names: when one speaker addresses someone by name (\"Thanks Lekha\", \"namaste Rahul\"), that name belongs to the other speaker of a two-speaker call; use the name instead of the label everywhere once known. If the owner is still unclear, omit the field. Never use a team, role or placeholder (no \"team\", \"everyone\", \"client\", \"unknown\").
  due_hint: the deadline exactly as the transcript states it. Omit the field if none was stated; never invent a date.

speakers: map each speaker label in the transcript (\"Speaker 2\", \"Them\") to the person's real name, ONLY when it is clear: they introduce themselves, the other side greets or thanks them by name, or ATTENDEES lists exactly one person and the call has two sides. Use the ATTENDEES spelling. Never map \"You\" (that is the user). Leave out any label you cannot name with confidence; {} is fine. Once a label has a name, use the name instead of the label everywhere in the notes.

open_questions: only questions raised in the meeting that were left unanswered. Never invent questions. Use [] if none.

SCRATCH NOTES are the user's own notes typed during the meeting. They mark what the user cares about most. Every scratch line must appear somewhere in your output, expanded with what the transcript says about it (a terse scratch line becomes \"<topic>: <the scratch fact plus the detail the transcript adds>\"). Scratch lines that are to-dos become action items. If the transcript says nothing about a scratch line, include it as written.

FAITHFULNESS: use only what is in the transcript and scratch notes. The transcript has recognition errors; if a passage is garbled, leave it out rather than guess. Skip greetings, mic checks and small talk. Each fact appears in exactly one section.

POLARITY: keep every \"not\". If a scratch note or the transcript says to remove, drop or not do something, the notes must say the same, never the opposite. Every refusal (\"I won't stay\", \"he can't come\", \"we will not pay\") is a key point naming who will NOT do what. Only write a negative when the transcript or scratch actually states it; never list features or things that simply were not mentioned as \"will not have\".";

pub fn notes_prompt(lang: NotesLanguage, detailed: bool) -> String {
    let (summary_len, kp_len) = if detailed {
        (
            "4-7 sentences covering every major thread.",
            "Every substantive fact and discussion thread; a long meeting can have 10-20.",
        )
    } else {
        (
            "2-4 sentences.",
            "The facts worth keeping: 3-5 for a short call, up to ~12 for a dense one. Short lines, full coverage.",
        )
    };
    NOTES_PROMPT
        .replace("{SOURCE_RULE}", lang.source_rule())
        .replace("{SUMMARY_LEN}", summary_len)
        .replace("{KP_LEN}", kp_len)
}

pub fn notes_user_message(
    transcript: &str,
    scratch: &str,
    digest: bool,
    negated: &[String],
    roster: &[String],
    known: &std::collections::BTreeMap<String, String>,
) -> String {
    let mut people = if roster.is_empty() {
        String::new()
    } else {
        format!(
            "ATTENDEES (from the calendar invite, not counting the user): {}\n\n",
            roster.join(", ")
        )
    };
    if !known.is_empty() {
        let pairs: Vec<String> = known.iter().map(|(k, v)| format!("{k} = {v}")).collect();
        people.push_str(&format!(
            "KNOWN SPEAKERS (from the meeting app, certain; use these names): {}\n\n",
            pairs.join(", ")
        ));
    }
    let label = if digest {
        "TRANSCRIPT DIGEST (condensed from a long meeting, in order)"
    } else {
        "TRANSCRIPT"
    };
    let neg = if negated.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nNEGATED STATEMENTS (these lines say something is NOT so / will NOT happen; keep them negative in the English notes):\n{}",
            negated.join("\n")
        )
    };
    format!(
        "{people}{label}:\n{}{neg}\n\nSCRATCH NOTES (typed by the user during the meeting, high priority):\n{}\n\nReturn the JSON object now.",
        if transcript.trim().is_empty() { "(none)" } else { transcript.trim() },
        if scratch.trim().is_empty() { "(none)" } else { scratch.trim() },
    )
}

const NEGATIONS: &[&str] = &["नहीं", "नही", "मत", "ना", "न", "nahi", "nahin", "nai", "mat", "not", "don't", "won't", "can't", "no"];

/// Transcript lines that contain a negation, any language (max 40), shown to the model so
/// the English notes keep them negative.
pub fn negated_lines(transcript: &str) -> Vec<String> {
    transcript
        .lines()
        .filter(|l| {
            l.split(|c: char| !c.is_alphanumeric() && c != '\'' && !('\u{0900}'..='\u{097F}').contains(&c))
                .any(|w| NEGATIONS.contains(&w.to_lowercase().as_str()))
        })
        .take(40)
        .map(|l| l.trim().to_string())
        .collect()
}

/// Pass 2b: check the English notes against
/// the transcript for flipped negations and swapped people.
pub const VERIFY_PROMPT: &str = "You check English meeting notes against the meeting transcript. Find ONLY these errors:
1. a negation that was lost or added (transcript says someone will NOT do something, notes say they will, or the reverse);
2. an action or statement attributed to the wrong person;
3. a question or proposal written as a settled decision.
Return ONE JSON object: {\"issues\": [{\"item\": \"the exact notes line\", \"problem\": \"what the transcript actually says, in English\"}]}. Return {\"issues\": []} when there are none. Do not report style, missing detail or anything else.";

pub fn verify_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "issues": { "type": "array", "items": { "type": "object",
                "properties": { "item": { "type": "string" }, "problem": { "type": "string" } },
                "required": ["item", "problem"] } }
        },
        "required": ["issues"]
    })
}

/// JSON schema for the notes object (used as tool parameters for OpenAI-style
/// APIs and as Ollama's `format` for constrained decoding).
pub fn notes_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": { "type": "string" },
            "key_points": { "type": "array", "items": { "type": "string" } },
            "decisions": { "type": "array", "items": { "type": "string" } },
            "open_questions": { "type": "array", "items": { "type": "string" } },
            "action_items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string" },
                        "assignee": { "type": "string" },
                        "due_hint": { "type": "string" }
                    },
                    "required": ["text"]
                }
            }
        ,
            "speakers": { "type": "object", "additionalProperties": { "type": "string" } }
        },
        "required": ["summary", "key_points", "decisions", "open_questions", "action_items"]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_language() {
        assert_eq!(detect_language("तो दस बजे वहां जाना है तो कल रात को वहीं रुकते हैं"), NotesLanguage::Hindi);
        assert_eq!(
            detect_language("humko bhi wohi hope ke basis pe hum log kyu invest karenge? Profit ke base pe nahi"),
            NotesLanguage::Hinglish
        );
        assert_eq!(
            detect_language("So these are the insights from last month, we received the package on the 16th."),
            NotesLanguage::English
        );
    }

    #[test]
    fn prompt_has_no_unfilled_slots() {
        for d in [true, false] {
            let p = notes_prompt(NotesLanguage::Hinglish, d);
            assert!(!p.contains('{') || p.contains("{\"summary\""));
            assert!(!p.contains("{SOURCE_RULE}") && !p.contains("{KP_LEN}"));
        }
    }
}
