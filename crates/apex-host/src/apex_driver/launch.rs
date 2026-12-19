//! "open Brave", "switch to Notes and type hello": the app to bring forward, then the rest of the
//! goal for the planner. Only the person's own words reach this parser. The app phrase is a
//! name to look up among installed apps on the helper side; nothing here is ever executed.

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Launch {
    /// The spoken app name, e.g. "brave browser", "system settings".
    pub app: String,
    /// Whatever follows the open clause, for the normal planner.
    pub rest: Option<String>,
}

const VERBS: &[&str] = &["open up ", "open ", "launch ", "start ", "switch to ", "switch over to ", "bring up ", "go to "];
const LEADS: &[&str] = &["please ", "can you ", "could you ", "hey ", "ok ", "okay "];
const JOINS: &[&str] = &[", and then ", " and then ", ", then ", " then ", ", and ", " and ", ", ", "; "];

/// `None` means an ordinary goal. A name the helper can't find also falls back to an ordinary goal.
pub(super) fn parse(input: &str) -> Option<Launch> {
    if input.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return None;
    }
    let body = input.trim();
    // ASCII lowercasing never changes byte lengths, so offsets in `lower` are valid in `body`.
    let lower = body.to_ascii_lowercase();
    let mut at = 0;
    loop {
        let Some(lead) = LEADS.iter().find(|l| lower[at..].starts_with(**l)) else { break };
        at += lead.len();
    }
    let verb = VERBS.iter().find(|v| lower[at..].starts_with(**v))?;
    at += verb.len();
    let tail = &lower[at..];
    let (name, rest) = match JOINS.iter().filter_map(|j| tail.find(j).map(|i| (i, j.len()))).min_by_key(|(i, _)| *i) {
        Some((i, len)) => (&tail[..i], Some(body[at + i + len..].trim())),
        None => (tail, None),
    };
    // Trailing punctuation belongs to the name only when nothing follows; the rest keeps the person's words as typed.
    let mut name = name.trim().trim_end_matches(['.', '!', '?']).trim_end();
    for article in ["the ", "my ", "a "] {
        name = name.strip_prefix(article).unwrap_or(name);
    }
    for suffix in [" app", " application"] {
        name = name.strip_suffix(suffix).unwrap_or(name);
    }
    let words = name.split_whitespace().count();
    if name.is_empty()
        || name.len() > 40
        || words > 4
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'.' | b'&' | b'\''))
        || name.starts_with(['.', '-'])
    {
        return None;
    }
    // Things people "open" inside an app, not apps.
    let first = name.split_whitespace().next()?;
    if ["new", "file", "menu", "tab", "window", "this", "that", "it", "next", "previous", "last", "first", "link", "page", "folder"]
        .contains(&first)
        || name.ends_with(" menu") || name.ends_with(" tab") || name.ends_with(" window") || name.ends_with(" folder")
    {
        return None;
    }
    let rest = rest.map(|r| {
        let mut r = r;
        for j in ["and ", "then "] {
            if r.get(..j.len()).is_some_and(|head| head.eq_ignore_ascii_case(j)) {
                r = r[j.len()..].trim_start();
            }
        }
        r.to_string()
    }).filter(|r| !r.is_empty());
    Some(Launch { app: name.to_string(), rest })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(app: &str, rest: Option<&str>) -> Option<Launch> {
        Some(Launch { app: app.into(), rest: rest.map(Into::into) })
    }

    #[test]
    fn open_clause_and_rest() {
        assert_eq!(parse("open brave browser"), l("brave browser", None));
        assert_eq!(parse("Open Safari."), l("safari", None));
        assert_eq!(parse("please launch the Notes app"), l("notes", None));
        assert_eq!(parse("switch to Brave"), l("brave", None));
        assert_eq!(parse("open system settings and turn on wifi"), l("system settings", Some("turn on wifi")));
        assert_eq!(parse("Open TextEdit, then type \"Hello there\""), l("textedit", Some("type \"Hello there\"")));
        assert_eq!(parse("open brave and search cats"), l("brave", Some("search cats")));
        assert_eq!(parse("can you open up Visual Studio Code"), l("visual studio code", None));
        assert_eq!(parse("go to Notes and then make a new note"), l("notes", Some("make a new note")));
        assert_eq!(parse("open textedit and type hello!"), l("textedit", Some("type hello!")));
        assert_eq!(parse("open notes and type \"done.\"."), l("notes", Some("type \"done.\".")));
        assert_eq!(parse("Open Safari!"), l("safari", None));
    }

    #[test]
    fn non_ascii_rest_does_not_panic() {
        assert_eq!(parse("open notes and écrire bonjour"), l("notes", Some("écrire bonjour")));
        assert_eq!(parse("open notes, and 日本語"), l("notes", Some("日本語")));
        assert_eq!(parse("open notes and 日"), l("notes", Some("日")));
        assert_eq!(parse("open notes and then ü"), l("notes", Some("ü")));
        assert_eq!(parse("open café and type hi"), None);
        for c in ["é", "日本", "🙂", "ünd x"] {
            let _ = parse(&format!("open notes, {c}"));
            let _ = parse(&format!("open notes and {c}"));
        }
    }

    #[test]
    fn not_an_app() {
        for text in [
            "type hello",
            "click Save",
            "open a new tab",
            "open the file menu",
            "open the Downloads folder",
            "open this link",
            "open",
            "open a really long name with many many words",
            "open \"rm -rf\"",
            "open brave\nand click",
            "open café",
            "show me the blue adapter",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
