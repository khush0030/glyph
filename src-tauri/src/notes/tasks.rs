//! Missing-task check. Finds commitments ("I will send…", "main bhej dunga")
//! and requests ("please send…", "can you check…", "bhej dijiye") in the
//! transcript and reports any that no action item covers, so the notes model
//! is asked again with the exact line quoted. Plain code, no extra LLM call.
//! Local models (qwen3) reliably dropped one task in three on test calls.

use super::GeneratedNote;

const COMMIT: &[&str] = &[
    "i will ", "i'll ", "i am going to ", "i'm going to ", "let me ", "i can send", "i'll get",
];
const REQUEST: &[&str] = &[
    "please ", "can you ", "could you ", "would you ", "kindly ",
];
/// Hinglish verb endings that mark a commitment or request.
const HINGLISH: &[&str] = &[
    "dunga", "dungi", "karunga", "karungi", "bhejunga", "bhejungi", "dijiye", "dena", "kar do", "bhej do",
];
const STOP: &[&str] = &[
    "this", "that", "with", "from", "have", "will", "your", "them", "they", "then", "also", "just",
    "about", "would", "could", "should", "please", "kindly", "today", "okay", "yeah", "sure", "going",
    "there", "here", "what", "when", "into", "some", "make",
];

/// One commitment or request line, with who said it when known.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub said: String,
    pub speaker: Option<String>,
}

/// "[0:07–0:16] (hi) Speaker 2: text" → (Some("Speaker 2"), "text").
pub(crate) fn strip_line(line: &str) -> (Option<String>, &str) {
    let mut s = line.trim();
    if s.starts_with('[') {
        if let Some(i) = s.find(']') {
            s = s[i + 1..].trim_start();
        }
    }
    if s.starts_with('(') {
        if let Some(i) = s.find(')') {
            if i <= 4 {
                s = s[i + 1..].trim_start();
            }
        }
    }
    if let Some((head, rest)) = s.split_once(": ") {
        let h = head.trim();
        let is_label = h == "You"
            || h == "Them"
            || (h.starts_with("Speaker ") && h[8..].chars().all(|c| c.is_ascii_digit()));
        if is_label {
            return (Some(h.to_string()), rest.trim());
        }
    }
    (None, s)
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !STOP.contains(w))
        .map(String::from)
        .collect()
}

/// Commitments / requests in the transcript, one per clause.
pub fn find_asks(transcript: &str) -> Vec<Ask> {
    let mut out = Vec::new();
    for line in transcript.lines() {
        if line.trim().ends_with("— transcript") {
            continue;
        }
        let (speaker, text) = strip_line(line);
        for sent in text.split_inclusive(['.', '!', '?', '।']) {
            let sent = sent.trim();
            if sent.ends_with('?') && !REQUEST.iter().any(|r| sent.to_lowercase().contains(r.trim())) {
                continue; // a plain question is not a task
            }
            let low = format!(" {}", sent.to_lowercase());
            let hit = COMMIT
                .iter()
                .chain(REQUEST)
                .filter_map(|t| low.find(&format!(" {t}")).map(|i| (i, *t)))
                .min_by_key(|(i, _)| *i)
                .or_else(|| HINGLISH.iter().find(|h| low.contains(*h)).map(|_| (0, "")));
            let Some((at, _)) = hit else { continue };
            // The clause from the trigger to the next "but"/";".
            let rest = &low[at..];
            let clause = rest
                .split(" but ")
                .next()
                .unwrap_or(rest)
                .split(';')
                .next()
                .unwrap_or(rest)
                .trim();
            if clause.contains(" not ") || clause.contains("won't") || clause.contains("can't") {
                continue; // a refusal, kept by the polarity checks instead
            }
            if words(clause).len() < 2 {
                continue; // "I will." / "please." carry no task
            }
            out.push(Ask { said: clause.trim_end_matches(['.', '!', '?', '।']).to_string(), speaker: speaker.clone() });
        }
    }
    out
}

/// True when one action item (text + due date) shares most of the ask's
/// content words (by 5-char stem): at least 60 %, and at least two. Two
/// overlapping tasks ("send the pricing sheet" / "review the pricing sheet")
/// must not cover each other.
fn covered(ask: &Ask, note: &GeneratedNote) -> bool {
    let stem = |w: &str| w.chars().take(5).collect::<String>();
    let need: Vec<String> = words(&ask.said).iter().map(|w| stem(w)).collect();
    let want = ((need.len() as f32 * 0.6).ceil() as usize).max(2).min(need.len());
    note.action_items.iter().any(|a| {
        let full = format!("{} {}", a.text, a.due_hint.as_deref().unwrap_or(""));
        let have: Vec<String> = words(&full).iter().map(|w| stem(w)).collect();
        need.iter().filter(|w| have.contains(w)).count() >= want
    })
}

/// Problems for the retry message, one per uncovered ask (so a reply that
/// drops two tasks scores worse than one that drops one).
pub fn missing_tasks(note: &GeneratedNote, transcript: &str) -> Vec<String> {
    find_asks(transcript)
        .into_iter()
        .filter(|a| !covered(a, note))
        .map(|a| {
            let who = a.speaker.map(|s| format!(" (said by {s})")).unwrap_or_default();
            format!("No action item for \"{}\"{who}. Add it as its OWN item with its owner (a request belongs to the person asked).", a.said)
        })
        .collect()
}

/// Give an owner to items the model left unowned when they match a
/// commitment ("I will …") whose speaker is known. Requests are skipped (the
/// owner is the other side, which `add_missing` handles for new items).
pub fn fill_owners(note: &mut GeneratedNote, transcript: &str) {
    for ask in find_asks(transcript) {
        let Some(sp) = ask.speaker.clone() else { continue };
        let low = ask.said.as_str();
        let is_request = REQUEST.iter().any(|r| low.starts_with(r.trim()))
            || ["dijiye", "dena", "kar do", "bhej do"].iter().any(|h| low.contains(h));
        if is_request {
            continue;
        }
        let stem = |w: &str| w.chars().take(5).collect::<String>();
        let need: Vec<String> = words(&ask.said).iter().map(|w| stem(w)).collect();
        let want = ((need.len() as f32 * 0.6).ceil() as usize).max(2).min(need.len());
        for a in note.action_items.iter_mut().filter(|a| a.assignee.is_none()) {
            let full = format!("{} {}", a.text, a.due_hint.as_deref().unwrap_or(""));
            let have: Vec<String> = words(&full).iter().map(|w| stem(w)).collect();
            if need.iter().filter(|w| have.contains(w)).count() >= want {
                a.assignee = Some(sp.clone());
                break;
            }
        }
    }
}

/// Last resort after the retries: add any still-uncovered ask as an action
/// item built from the line itself, so a task is never silently lost.
pub fn add_missing(note: &mut GeneratedNote, transcript: &str) -> usize {
    let asks = find_asks(transcript);
    let labels: Vec<String> = {
        let mut v: Vec<String> = Vec::new();
        for l in transcript.lines() {
            if let (Some(s), _) = strip_line(l) {
                if !v.contains(&s) {
                    v.push(s);
                }
            }
        }
        v
    };
    let mut added = 0;
    for a in asks {
        if covered(&a, note) {
            continue;
        }
        let low = a.said.as_str();
        let is_request = REQUEST.iter().any(|r| low.starts_with(r.trim()))
            || ["dijiye", "dena", "kar do", "bhej do"].iter().any(|h| low.contains(h));
        let mut text = low.to_string();
        for t in COMMIT.iter().chain(REQUEST) {
            if let Some(rest) = text.strip_prefix(t) {
                text = rest.to_string();
                break;
            }
        }
        let mut text = text.trim_end_matches([',', ';', '.', ' ']).to_string();
        // "… by friday" → due "Friday" when the tail is short.
        let mut due_hint = None;
        if let Some(i) = text.rfind(" by ") {
            let tail = text[i + 4..].trim().to_string();
            if !tail.is_empty() && tail.split_whitespace().count() <= 3 {
                let mut c = tail.chars();
                due_hint = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str());
                text.truncate(i);
            }
        }
        let mut cs = text.chars();
        let text = match cs.next() {
            Some(c) => c.to_uppercase().collect::<String>() + cs.as_str(),
            None => continue,
        };
        // A commitment is the speaker's; a request is the other side's in a
        // two-party call. Otherwise leave the owner out.
        let assignee = match (&a.speaker, is_request) {
            (Some(s), false) => Some(s.clone()),
            (Some(s), true) if labels.len() == 2 => labels.iter().find(|l| *l != s).cloned(),
            _ => None,
        };
        note.action_items.push(super::ActionItem { text, assignee, due_hint });
        added += 1;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::ActionItem;

    const CALL: &str = "E2E — transcript\n\n\
[0:00–0:06] (hi) Speaker 1: Hello Rahul, in today's meeting we will discuss the proposal. I will send the pricing sheet by tomorrow evening.\n\
[0:07–0:16] (hi) Speaker 2: Thanks Lekha, okay. I will review the pricing sheet and share feedback by Friday, but we will not do the Delhi launch this month.\n\
[0:17–0:21] (hi) Speaker 1: Okay, so when should we schedule the demo? Will it run on Thursday at 11:00 AM?\n\
[0:22–0:26] (hi) Speaker 2: Yes, Thursday 11 AM works. Please send the invite.";

    fn note(items: &[&str]) -> GeneratedNote {
        let mut n: GeneratedNote = serde_json::from_value(serde_json::json!({
            "summary": "x", "key_points": [], "decisions": [], "action_items": []
        }))
        .unwrap();
        n.action_items = items
            .iter()
            .map(|t| serde_json::from_value::<ActionItem>(serde_json::json!({ "text": t })).unwrap())
            .collect();
        n
    }

    #[test]
    fn finds_the_three_asks_and_skips_refusal_and_question() {
        let asks = find_asks(CALL);
        let said: Vec<&str> = asks.iter().map(|a| a.said.as_str()).collect();
        assert_eq!(asks.len(), 3, "{said:?}");
        assert!(said[0].contains("send the pricing sheet"));
        assert!(said[1].contains("review the pricing sheet") && !said[1].contains("delhi"));
        assert!(said[2].contains("send the invite"));
        assert_eq!(asks[2].speaker.as_deref(), Some("Speaker 2"));
    }

    #[test]
    fn reports_the_dropped_invite_only() {
        let n = note(&["Send the pricing sheet", "Review the pricing sheet and share feedback"]);
        let p = missing_tasks(&n, CALL);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("send the invite") && !p[0].contains("review"), "{p:?}");
        let mut n = n;
        assert_eq!(add_missing(&mut n, CALL), 1);
        let last = n.action_items.last().unwrap();
        assert_eq!(last.text, "Send the invite");
        assert_eq!(last.assignee.as_deref(), Some("Speaker 1"));
        let mut n2 = note(&["Send the pricing sheet", "Send the invite"]);
        add_missing(&mut n2, CALL);
        let r = n2.action_items.last().unwrap();
        assert_eq!(r.text, "Review the pricing sheet and share feedback");
        assert_eq!(r.due_hint.as_deref(), Some("Friday"));
        let full = note(&["Send the pricing sheet", "Review pricing sheet, share feedback", "Send the demo invite"]);
        assert!(missing_tasks(&full, CALL).is_empty());
        // A sibling task sharing "pricing sheet" must not cover the review.
        let p = missing_tasks(&note(&["Send the pricing sheet", "Send the invite"]), CALL);
        assert!(p.len() == 1 && p[0].contains("review"), "{p:?}");
    }

    #[test]
    fn fills_owner_from_commitment_line() {
        let mut n = note(&["Review the pricing sheet and share feedback", "Send the invite"]);
        fill_owners(&mut n, CALL);
        assert_eq!(n.action_items[0].assignee.as_deref(), Some("Speaker 2"));
        assert_eq!(n.action_items[1].assignee, None); // a request: not the asker's
    }

    #[test]
    fn hinglish_and_you_them() {
        let t = "[0:01–0:03] You: main kal quotation bhej dunga.\n[0:04–0:06] Them: theek hai.";
        let asks = find_asks(t);
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].speaker.as_deref(), Some("You"));
    }
}
