//! Video-meeting link detection shared by every calendar source (Google API,
//! ICS feeds, macOS Calendar). Sources pass their candidate fields in priority
//! order; the first one holding a known meeting URL wins.

const HOSTS: &[&str] = &[
    "meet.google.com",
    "zoom.us",
    "zoom.com",
    "teams.microsoft.com",
    "teams.live.com",
    "webex.com",
    "whereby.com",
];

pub fn platform_for(url: &str) -> String {
    let u = url.to_ascii_lowercase();
    if u.contains("zoom.us") || u.contains("zoom.com") {
        "Zoom".into()
    } else if u.contains("teams.microsoft.com") || u.contains("teams.live.com") {
        "Teams".into()
    } else if u.contains("meet.google.com") {
        "Google Meet".into()
    } else if u.contains("webex.com") {
        "Webex".into()
    } else {
        "Video".into()
    }
}

/// Find the first known meeting URL in free text (location, notes, description).
/// Handles URLs wrapped in `<...>`, quotes, parentheses or HTML attributes.
pub fn find_meeting_url(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut best: Option<usize> = None;
    for host in HOSTS {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(host) {
            let pos = from + rel;
            // The URL starts at the nearest preceding "http".
            if let Some(start) = lower[..pos].rfind("http") {
                // Only accept if there's no whitespace between scheme and host.
                if !lower[start..pos].chars().any(char::is_whitespace) {
                    if best.map(|b| start < b).unwrap_or(true) {
                        best = Some(start);
                    }
                    break;
                }
            }
            from = pos + host.len();
        }
    }
    let start = best?;
    let url: String = text[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '|'))
        .collect();
    let url = url.trim_end_matches(['.', ',', ';', ':']).to_string();
    if url.len() > 10 {
        Some(url)
    } else {
        None
    }
}

/// First meeting link across `fields` (in priority order) + its platform.
/// A field that is itself a URL is accepted only when it's a known host.
pub fn detect<'a>(fields: impl IntoIterator<Item = &'a str>) -> (Option<String>, Option<String>) {
    for f in fields {
        if let Some(url) = find_meeting_url(f) {
            let p = platform_for(&url);
            return (Some(url), Some(p));
        }
    }
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_zoom_in_description() {
        let (l, p) = detect(["", "Join: https://us02web.zoom.us/j/123?pwd=abc\nThanks"]);
        assert_eq!(l.as_deref(), Some("https://us02web.zoom.us/j/123?pwd=abc"));
        assert_eq!(p.as_deref(), Some("Zoom"));
    }

    #[test]
    fn strips_angle_brackets_from_teams() {
        let t = "Join the meeting now<https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=%7b%7d>";
        let url = find_meeting_url(t).unwrap_or_default();
        assert!(url.starts_with("https://teams.microsoft.com/"));
        assert!(!url.ends_with('>'));
    }

    #[test]
    fn meet_link_platform() {
        let (_, p) = detect(["https://meet.google.com/abc-defg-hij"]);
        assert_eq!(p.as_deref(), Some("Google Meet"));
    }

    #[test]
    fn no_link() {
        assert_eq!(detect(["Conference room 4", "Agenda: budget"]), (None, None));
    }

    #[test]
    fn earliest_link_wins() {
        let t = "Primary https://meet.google.com/aaa-bbbb-ccc backup https://zoom.us/j/1";
        assert_eq!(find_meeting_url(t).as_deref(), Some("https://meet.google.com/aaa-bbbb-ccc"));
    }
}
