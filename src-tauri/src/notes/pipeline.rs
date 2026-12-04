//! The note pipeline, independent of the engine:
//!   0. deterministic transcript cleanup (dedupe loops, merge fragments);
//!   1. PROOFREAD in chunks, each chunk validated (same lines, same script,
//!      similar length) and replaced by the deterministic text if it fails;
//!   1b. very long meetings are CONDENSED chunk-by-chunk into a digest;
//!   2. NOTES as strict JSON, validated (language, scratch coverage, generic
//!      summary, shape) with ONE retry that tells the model what was wrong,
//!      then deterministic repairs (owner check, cross-section dedupe).

use serde_json::Value;

use super::llm::{ChatBackend, ChatRequest};
use super::polarity;
use super::prompt::{self, NotesLanguage};
use super::{clean_field, parse_notes, ActionItem, GeneratedNote, NotesError};
use crate::transcript::{self, script_counts};

/// Proofread chunk size (characters).
const PROOF_CHUNK: usize = 3_500;
/// Above this many characters the notes pass sees a condensed digest instead
/// of the full transcript (keeps local models inside their context window).
const DIGEST_ABOVE: usize = 40_000;
const DIGEST_CHUNK: usize = 14_000;

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub detailed: bool,
    /// Skip pass 1 (eval / cheap mode).
    pub skip_proofread: bool,
}

/// Run the whole pipeline on `backend`.
pub async fn generate<B: ChatBackend>(
    backend: &B,
    transcript: &str,
    scratch: &str,
    opts: Options,
) -> Result<GeneratedNote, NotesError> {
    generate_with_roster(backend, transcript, scratch, opts, &[], &Default::default()).await
}

/// As `generate`, with the meeting's calendar attendees (not the user) for
/// naming speakers and owners.
pub async fn generate_with_roster<B: ChatBackend>(
    backend: &B,
    transcript: &str,
    scratch: &str,
    opts: Options,
    roster: &[String],
    known: &super::Known,
) -> Result<GeneratedNote, NotesError> {
    let cleaned = transcript::clean_text(transcript);
    let proofread = if opts.skip_proofread || cleaned.is_empty() {
        cleaned.clone()
    } else {
        proofread_all(backend, &cleaned).await
    };
    let lang = prompt::detect_language(&cleaned);
    let body_for_repair = proofread.clone();
    let (body, digest) = if proofread.chars().count() > DIGEST_ABOVE {
        (condense(backend, &proofread).await?, true)
    } else {
        (proofread, false)
    };
    let mut note = summarize(backend, &body, scratch, lang, opts.detailed, digest, roster, known).await?;
    repair(&mut note, &format!("{cleaned}\n{body_for_repair}"), scratch);
    let added = super::tasks::add_missing(&mut note, &body_for_repair);
    super::tasks::fill_owners(&mut note, &body_for_repair);
    super::speakers::finalize(&mut note, &body_for_repair, roster, known);
    if added > 0 {
        tracing::warn!("added {added} action items the model dropped");
    }
    let dropped = polarity::drop_contradictions(&mut note, &body_for_repair, scratch);
    if dropped > 0 {
        tracing::warn!("dropped {dropped} note lines contradicting a refusal or scratch note");
    }
    note.model = backend.model().to_string();
    Ok(note)
}

// ---- chunking ------------------------------------------------------------

/// Split on line boundaries into chunks of about `size` characters.
pub fn chunk_lines(text: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in text.lines() {
        if !cur.is_empty() && cur.chars().count() + line.chars().count() > size {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

// ---- pass 1 --------------------------------------------------------------

async fn proofread_all<B: ChatBackend>(backend: &B, cleaned: &str) -> String {
    let mut parts = Vec::new();
    for chunk in chunk_lines(cleaned, PROOF_CHUNK) {
        let req = ChatRequest {
            system: prompt::PROOFREAD_PROMPT,
            user: &chunk,
            schema: None,
            temperature: 0.1,
            max_tokens: 4_000,
        };
        let fixed = match backend.chat(&req).await {
            Ok(out) => {
                let out = strip_wrappers(&out);
                match check_proofread(&chunk, &out) {
                    Ok(()) => out,
                    Err(why) => {
                        tracing::warn!("proofread chunk rejected ({why}); keeping cleaned text");
                        chunk.clone()
                    }
                }
            }
            Err(e) => {
                tracing::warn!("proofread chunk failed: {e}; keeping cleaned text");
                chunk.clone()
            }
        };
        parts.push(fixed);
    }
    // The model can reintroduce repeats; clean once more.
    transcript::clean_text(&parts.join("\n"))
}

fn share_deva(s: &str) -> f32 {
    let (d, l) = script_counts(s);
    d as f32 / (d + l).max(1) as f32
}

/// A proofread chunk must keep the same lines, a plausible length, and come
/// out as English (Latin script).
pub fn check_proofread(input: &str, output: &str) -> Result<(), String> {
    let (li, lo) = (input.lines().count(), output.lines().filter(|l| !l.trim().is_empty()).count());
    if lo == 0 {
        return Err("empty".into());
    }
    if (lo as f32) < li as f32 * 0.7 || (lo as f32) > li as f32 * 1.3 + 1.0 {
        return Err(format!("line count {li} -> {lo}"));
    }
    // Hindi to English changes length, so the band is wide; it still catches
    // summarising (too short) and rambling (too long).
    let (ci, co) = (input.chars().count() as f32, output.chars().count() as f32);
    if co < ci * 0.5 || co > ci * 1.8 + 20.0 {
        return Err(format!("length {ci} -> {co}"));
    }
    if share_deva(output) > 0.05 {
        return Err("output is not English".into());
    }
    Ok(())
}

/// Drop <think> blocks, code fences and a leading "Here is…:" line.
pub fn strip_wrappers(s: &str) -> String {
    let mut s = s.to_string();
    while let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b < a {
            break;
        }
        s.replace_range(a..b + "</think>".len(), "");
    }
    let mut lines: Vec<&str> = s
        .lines()
        .filter(|l| !l.trim_start().starts_with("```"))
        .collect();
    if let Some(first) = lines.first() {
        let f = first.trim().to_lowercase();
        if f.ends_with(':') && (f.starts_with("here") || f.contains("corrected") || f.contains("transcript")) {
            lines.remove(0);
        }
    }
    lines.join("\n").trim().to_string()
}

// ---- pass 1b ---------------------------------------------------------------

async fn condense<B: ChatBackend>(backend: &B, text: &str) -> Result<String, NotesError> {
    let mut out = Vec::new();
    for (i, chunk) in chunk_lines(text, DIGEST_CHUNK).iter().enumerate() {
        let req = ChatRequest {
            system: prompt::CONDENSE_PROMPT,
            user: chunk,
            schema: None,
            temperature: 0.2,
            max_tokens: 2_000,
        };
        let part = strip_wrappers(&backend.chat(&req).await?);
        out.push(format!("[Part {}]\n{}", i + 1, part));
    }
    Ok(out.join("\n\n"))
}

// ---- pass 2 ----------------------------------------------------------------

async fn summarize<B: ChatBackend>(
    backend: &B,
    body: &str,
    scratch: &str,
    lang: NotesLanguage,
    detailed: bool,
    digest: bool,
    roster: &[String],
    known: &super::Known,
) -> Result<GeneratedNote, NotesError> {
    let system = prompt::notes_prompt(lang, detailed);
    let schema = prompt::notes_schema();
    let negated = prompt::negated_lines(body);
    let base_user = prompt::notes_user_message(body, scratch, digest, &negated, roster, known);
    let mut user = base_user.clone();
    // Best attempt so far: fewest problems, and never an empty note.
    let mut best: Option<(usize, GeneratedNote)> = None;
    for attempt in 0..2 {
        let req = ChatRequest {
            system: &system,
            user: &user,
            schema: Some(&schema),
            temperature: 0.2,
            max_tokens: if detailed { 4_000 } else { 2_500 },
        };
        let raw = backend.chat(&req).await?;
        match parse_json_reply(&raw) {
            Ok(v) => {
                let note = parse_notes(&v);
                let mut problems = validate(&note, scratch);
                problems.extend(polarity::scratch_conflicts(&note, scratch));
                problems.extend(polarity::missing_refusals(&note, body));
                problems.extend(polarity::self_conflicts(&note));
                problems.extend(super::tasks::missing_tasks(&note, body));
                // Check the notes kept negations and who-does-what. Only on
                // the first attempt (one retry in total).
                if problems.is_empty() && attempt == 0 {
                    problems = verify(backend, body, &note).await;
                }
                if problems.is_empty() {
                    return Ok(note);
                }
                tracing::warn!("notes attempt {attempt} problems: {problems:?}");
                user = retry_message(&base_user, &problems);
                let score = problems.len() + if note.summary.trim().is_empty() { 100 } else { 0 };
                if best.as_ref().map_or(true, |(s, _)| score < *s) {
                    best = Some((score, note));
                }
            }
            Err(e) => {
                tracing::warn!("notes attempt {attempt} unparseable: {e}");
                user = retry_message(&base_user, &[format!("Your reply was not a valid JSON object ({e}).")]);
            }
        }
    }
    best.map(|(_, n)| n).ok_or_else(|| NotesError::Invalid("model did not return valid notes JSON".into()))
}

fn retry_message(base: &str, problems: &[String]) -> String {
    format!(
        "{base}\n\nYour previous answer had these problems. Fix them and return the full JSON object again:\n- {}",
        problems.join("\n- ")
    )
}

/// Pull the JSON object out of a reply (tolerates <think>, fences, prose).
pub fn parse_json_reply(raw: &str) -> Result<Value, String> {
    let s = strip_wrappers(raw);
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        if v.is_object() {
            return Ok(v);
        }
    }
    let (a, b) = (s.find('{'), s.rfind('}'));
    match (a, b) {
        (Some(a), Some(b)) if b > a => serde_json::from_str::<Value>(&s[a..=b])
            .map_err(|e| e.to_string())
            .and_then(|v| if v.is_object() { Ok(v) } else { Err("not an object".into()) }),
        _ => Err("no JSON object found".into()),
    }
}

const GENERIC_OPENERS: &[&str] = &[
    "the meeting",
    "the team discussed",
    "this meeting",
    "in this meeting",
    "the discussion",
    "the conversation",
];

/// Problems worth one retry. Empty = accept.
pub fn validate(note: &GeneratedNote, scratch: &str) -> Vec<String> {
    let mut p = Vec::new();
    let summary = note.summary.trim();
    if summary.chars().count() < 20 {
        p.push("The summary is missing or too short.".into());
    }
    let low = summary.to_lowercase();
    if GENERIC_OPENERS.iter().any(|g| low.starts_with(g)) {
        p.push("The summary starts with a generic opener; start with who did what and the outcome.".into());
    }
    let all_text = note_text(note);
    let bare = strip_quoted(&all_text);
    if share_deva(&bare) > 0.02 {
        p.push("Write the notes in English. Devanagari may appear only inside quotes with an English gloss.".into());
    } else if prompt::detect_language(&bare) != NotesLanguage::English {
        p.push("Write the notes in English, not Hinglish; quote a Hindi term only when needed, with an English gloss.".into());
    }
    if ["<who>", "<topic>", "<did what>", "<next step"].iter().any(|t| all_text.contains(t)) {
        p.push("You copied a <...> template; replace it with facts from this transcript.".into());
    }
    let missing = missing_scratch(&all_text, scratch);
    if !missing.is_empty() {
        p.push(format!(
            "These scratch notes are missing from the output; include each one: {}",
            missing.join(" | ")
        ));
    }
    p
}

/// Text with quoted spans removed ("…", “…”, '…' with 2+ chars).
pub fn strip_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut close: Option<char> = None;
    for c in s.chars() {
        match close {
            Some(e) if c == e => close = None,
            Some(_) => {}
            None if c == '"' => close = Some('"'),
            None if c == '“' => close = Some('”'),
            _ => out.push(c),
        }
    }
    out
}

/// Pass 2b: ask the model whether the notes flip a negation or a person.
/// Returns retry problems; any failure here is ignored (best effort).
async fn verify<B: ChatBackend>(backend: &B, body: &str, note: &GeneratedNote) -> Vec<String> {
    let schema = prompt::verify_schema();
    let user = format!("TRANSCRIPT:\n{}\n\nNOTES:\n{}", body.trim(), note_text(note));
    let req = ChatRequest { system: prompt::VERIFY_PROMPT, user: &user, schema: Some(&schema), temperature: 0.0, max_tokens: 1_200 };
    let Ok(raw) = backend.chat(&req).await else { return vec![] };
    let Ok(v) = parse_json_reply(&raw) else { return vec![] };
    v.get("issues")
        .and_then(|i| i.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let item = x.get("item")?.as_str()?.trim();
                    let prob = x.get("problem")?.as_str()?.trim();
                    (!item.is_empty() && !prob.is_empty())
                        .then(|| format!("Meaning error in \"{item}\": {prob}"))
                })
                .take(8)
                .collect()
        })
        .unwrap_or_default()
}

fn note_text(n: &GeneratedNote) -> String {
    let mut parts = vec![n.summary.clone()];
    parts.extend(n.key_points.iter().cloned());
    parts.extend(n.decisions.iter().cloned());
    parts.extend(n.open_questions.iter().cloned());
    for a in &n.action_items {
        parts.push(a.text.clone());
    }
    parts.join("\n")
}

fn keywords(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric() && c != '%' && !('\u{0900}'..='\u{097F}').contains(&c))
        .filter(|w| w.chars().count() >= 3 || w.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_lowercase)
        .collect()
}

/// Scratch lines none of whose keywords show up in the notes.
pub fn missing_scratch(notes: &str, scratch: &str) -> Vec<String> {
    let hay = notes.to_lowercase();
    // Numbers like "9999+" match "9,999+" in the notes.
    let hay_digits: String = hay.chars().filter(|c| *c != ',').collect();
    scratch
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| {
            let kws = keywords(l);
            !kws.is_empty() && !kws.iter().any(|k| hay.contains(k.as_str()) || hay_digits.contains(k.as_str()))
        })
        .map(String::from)
        .collect()
}

// ---- deterministic repairs ---------------------------------------------------

const GENERIC_OWNERS: &[&str] = &[
    "team", "the team", "everyone", "all", "all team members", "we", "us", "someone", "client",
    "the client", "development team", "dev team", "owner", "project owner", "management",
];

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Owner checks, placeholder removal, and cross-section dedupe.
pub fn repair(note: &mut GeneratedNote, transcript: &str, scratch: &str) {
    let source = format!("{transcript}\n{scratch}").to_lowercase();
    for a in &mut note.action_items {
        a.text = a.text.trim().to_string();
        a.assignee = clean_field(a.assignee.take()).filter(|who| {
            let w = who.to_lowercase();
            if GENERIC_OWNERS.contains(&w.as_str()) || w.contains(" team") {
                return false;
            }
            // The owner must be someone the transcript/scratch actually names.
            w.split(|c: char| c == '/' || c == ',' || c == '&' || c.is_whitespace())
                .filter(|p| p.chars().count() >= 2 && *p != "and")
                .any(|p| source.contains(p))
        });
        // Filler deadlines a model adds by default ("immediately") are kept
        // only when the transcript/scratch actually says so.
        a.due_hint = clean_field(a.due_hint.take()).filter(|d| {
            let d = d.to_lowercase();
            !matches!(d.as_str(), "immediately" | "asap" | "now" | "soon" | "right away")
                || source.contains(d.as_str())
        }).filter(|d| due_is_grounded(d, &source));
    }
    note.action_items.retain(|a| !a.text.is_empty());
    dedupe_actions(&mut note.action_items);

    for list in [&mut note.key_points, &mut note.decisions, &mut note.open_questions] {
        let mut seen: Vec<String> = Vec::new();
        list.retain(|s| {
            let n = norm(s);
            if n.is_empty() || seen.contains(&n) {
                return false;
            }
            seen.push(n);
            true
        });
    }
    // A key point that restates a decision or action item goes.
    let taken: Vec<String> = note
        .decisions
        .iter()
        .map(|s| norm(s))
        .chain(note.action_items.iter().map(|a| norm(&a.text)))
        .collect();
    note.key_points
        .retain(|k| !taken.iter().any(|t| near_same(&norm(k), t)));
    note.summary = note.summary.trim().to_string();
}

const DATE_WORDS: &[&str] = &[
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "jan", "feb",
    "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// A due hint's numbers and day/month names must appear in the source, so a
/// model cannot invent "by 15 Dec". Relative hints ("tomorrow") pass.
fn due_is_grounded(due: &str, source: &str) -> bool {
    due.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .filter(|t| t.chars().all(|c| c.is_ascii_digit()) || DATE_WORDS.iter().any(|d| t.starts_with(d)))
        .all(|t| {
            let key = if t.chars().all(|c| c.is_ascii_digit()) { t } else { t.chars().take(3).collect() };
            source.contains(key.as_str())
        })
}

fn dedupe_actions(items: &mut Vec<ActionItem>) {
    let mut seen: Vec<String> = Vec::new();
    items.retain(|a| {
        let n = norm(&a.text);
        if seen.iter().any(|s| near_same(s, &n)) {
            return false;
        }
        seen.push(n);
        true
    });
}

/// Same text, or one contains the other and they share most words.
fn near_same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.len() < 12 || b.len() < 12 {
        return false;
    }
    let (wa, wb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let common = wa.iter().filter(|w| wb.contains(w)).count();
    common as f32 / wa.len().max(wb.len()) as f32 >= 0.85
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(summary: &str) -> GeneratedNote {
        GeneratedNote {
            summary: summary.into(),
            key_points: vec![],
            decisions: vec![],
            action_items: vec![],
            open_questions: vec![],
            model: String::new(),
            speakers: Default::default(),
        }
    }

    #[test]
    fn parses_wrapped_json() {
        let raw = "<think>hmm</think>\n```json\n{\"summary\":\"x\",\"key_points\":[]}\n```";
        assert!(parse_json_reply(raw).is_ok());
        let raw = "Sure! Here you go: {\"summary\":\"x\"} hope it helps";
        assert_eq!(parse_json_reply(raw).ok().and_then(|v| v["summary"].as_str().map(String::from)), Some("x".into()));
        assert!(parse_json_reply("no json").is_err());
    }

    #[test]
    fn validate_flags_generic_language_and_scratch() {
        let n = note("The meeting focused on growth plans and other topics.");
        assert_eq!(validate(&n, "Rocking Deals - Financial").len(), 2);
        let hindi = note("राहुल ने बताया कि कोटेशन शुक्रवार तक भेजेंगे।");
        assert!(validate(&hindi, "").iter().any(|p| p.contains("English")));
        let hinglish = note("Rahul bola ki quote Friday tak bhej dega, abhi kuch nahi hua hai aur sab log wait kar rahe hain");
        assert!(validate(&hinglish, "").iter().any(|p| p.contains("English")));
        let mut ok = note("Rahul will send the quote by Friday; the \"jugaad\" (workaround) for \"कोटेशन\" stays.");
        ok.key_points.push("Financial: check whether it is a rocking deal".into());
        assert!(validate(&ok, "Rocking Deals - Financial").is_empty(), "{:?}", validate(&ok, "Rocking Deals - Financial"));
    }

    #[test]
    fn scratch_numbers_match_formatted() {
        assert!(missing_scratch("badge shows 9,999+ travellers and 99% retention", "9999+ travellers\n99%").is_empty());
        assert_eq!(missing_scratch("nothing here", "Chnage phone number"), vec!["Chnage phone number"]);
    }

    #[test]
    fn repair_drops_invented_and_generic_owners() {
        let mut n = note("s");
        n.action_items = vec![
            ActionItem { text: "Send quote".into(), assignee: Some("Rahul".into()), due_hint: Some("N/A".into()) },
            ActionItem { text: "Fix icons".into(), assignee: Some("Development team".into()), due_hint: None },
            ActionItem { text: "Call vendor".into(), assignee: Some("Priya".into()), due_hint: Some("Friday".into()) },
            ActionItem { text: "Send quote".into(), assignee: None, due_hint: None },
        ];
        n.key_points = vec!["Send quote".into(), "Budget is 5 lakh".into(), "Budget is 5 lakh".into()];
        repair(&mut n, "Rahul: main quote bhej dunga", "");
        assert_eq!(n.action_items.len(), 3);
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("Rahul"));
        assert_eq!(n.action_items[0].due_hint, None);
        assert_eq!(n.action_items[1].assignee, None);
        assert_eq!(n.action_items[2].assignee, None, "Priya never mentioned");
        assert_eq!(n.action_items[2].due_hint, None, "Friday never said");
        assert!(due_is_grounded("by Friday", "send it by friday"));
        assert!(!due_is_grounded("by 15 Dec", "send it soon"));
        assert!(due_is_grounded("tomorrow", "kal"));
        assert_eq!(n.key_points, vec!["Budget is 5 lakh"]);
    }

    #[test]
    fn proofread_guard() {
        assert!(check_proofread("हाँ सर बोलिए।\nठीक है।", "Yes sir, go ahead.\nOkay.").is_ok());
        assert!(check_proofread("हाँ सर बोलिए।\nठीक है।", "हाँ, सर, बोलिए।\nठीक है।").is_err());
        assert!(check_proofread("a\nb\nc\nd", "a b c d").is_err());
    }

    #[test]
    fn chunks_on_lines() {
        let t = "aaaa\nbbbb\ncccc";
        assert_eq!(chunk_lines(t, 9), vec!["aaaa\nbbbb", "cccc"]);
    }

    /// Scripted backend: returns canned replies in order.
    struct Scripted(std::sync::Mutex<Vec<String>>);
    impl ChatBackend for Scripted {
        fn model(&self) -> &str {
            "scripted"
        }
        async fn chat(&self, _req: &ChatRequest<'_>) -> Result<String, NotesError> {
            let mut v = self.0.lock().map_err(|_| NotesError::Api("lock".into()))?;
            if v.is_empty() {
                return Err(NotesError::Api("exhausted".into()));
            }
            Ok(v.remove(0))
        }
    }

    #[tokio::test]
    async fn retries_once_then_accepts() {
        let bad = r#"{"summary":"The meeting discussed things.","key_points":[],"decisions":[],"open_questions":[],"action_items":[]}"#;
        let good = r#"{"summary":"Rahul agreed to send the Bali quote by Friday after Priya confirmed dates.","key_points":["Bali: 5 nights"],"decisions":[],"open_questions":[],"action_items":[{"text":"Send Bali quote","assignee":"Rahul","due_hint":"Friday"}]}"#;
        let b = Scripted(std::sync::Mutex::new(vec![bad.into(), good.into()]));
        let opts = Options { detailed: false, skip_proofread: true };
        let n = generate(&b, "Rahul: I will send the Bali quote by Friday.\nPriya: dates are fine.", "", opts)
            .await
            .expect("notes");
        assert!(n.summary.starts_with("Rahul"));
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("Rahul"));
        assert_eq!(n.model, "scripted");

        // Garbage twice → error, not a crash.
        let b = Scripted(std::sync::Mutex::new(vec!["nope".into(), "still nope".into()]));
        assert!(generate(&b, "hello there friend", "", opts).await.is_err());
    }
}
