//! Direct, explicit browser requests only. No screen or model text reaches this parser.
use reqwest::Url;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Navigation {
    pub browser: &'static str,
    pub url: Url,
}

const BROWSERS: &[(&str, &str)] = &[
    ("brave browser", "Brave"),
    ("brave", "Brave"),
    ("google chrome", "Chrome"),
    ("chrome", "Chrome"),
    ("safari", "Safari"),
    ("firefox", "Firefox"),
    ("microsoft edge", "Edge"),
    ("edge", "Edge"),
];

/// None means an ordinary goal. Never fall through to the model for a rejected destination.
pub(super) fn parse(input: &str) -> Option<Result<Navigation, ()>> {
    let body = input.trim();
    let lower = body.to_ascii_lowercase();
    let rest = lower.strip_prefix("please ").unwrap_or(&lower);
    let start = ["open ", "launch ", "start ", "switch to "]
        .iter()
        .find_map(|verb| rest.strip_prefix(verb));
    let (browser, destination) = if let Some((browser, tail)) = start.and_then(|s| {
        BROWSERS.iter().find_map(|(name, browser)| {
            let tail = s.strip_prefix(name)?;
            (tail.starts_with(' ') || tail.starts_with(',')).then_some((*browser, tail))
        })
    }) {
        let tail = tail.strip_prefix(',').unwrap_or(tail).trim_start();
        let tail = tail.strip_prefix("and ").unwrap_or(tail);
        let tail = tail.strip_prefix("then ").unwrap_or(tail);
        let site = site_after_verb(tail)?;
        (browser, &body[body.len() - site.len()..])
    } else {
        let request = site_after_verb(rest)?;
        let request = request.strip_suffix('.').unwrap_or(request);
        let (site, name) = request.rsplit_once(" in ").or_else(|| request.rsplit_once(" on "))?;
        let browser = BROWSERS.iter().find(|(alias, _)| *alias == name)?.1;
        let offset = body.len() - rest.len() + rest.find(request)?;
        (browser, &body[offset..offset + site.len()])
    };
    if input
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Some(Err(()));
    }
    Some(
        address(destination)
            .map(|url| Navigation { browser, url })
            .ok_or(()),
    )
}

fn site_after_verb(text: &str) -> Option<&str> {
    ["go to ", "navigate to ", "visit ", "open ", "take me to "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
}

fn address(text: &str) -> Option<Url> {
    // Strip sentence punctuation on spoken site names, never from a URL path.
    let token = if text.contains(['/', '?', '#']) {
        text
    } else {
        text.strip_suffix('.').unwrap_or(text)
    };
    let address = match token.to_ascii_lowercase().as_str() {
        "youtube" | "you tube" => "youtube.com",
        "google" => "google.com",
        "github" => "github.com",
        "wikipedia" => "wikipedia.org",
        "reddit" => "reddit.com",
        _ => token,
    };
    if !address.is_ascii() || address.contains([' ', '\\', '"', '<', '>', '`']) {
        return None;
    }
    let rest = if address
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        &address[8..]
    } else {
        address
    };
    // Check the raw authority too. URL normalization silently drops empty credentials
    // and interprets backslashes, percent escapes and numeric IP shorthand.
    let host = rest.split(['/', '?', '#']).next()?;
    if !host.contains('.')
        || host.len() > 253
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    let url = Url::parse(&format!("https://{rest}")).ok()?;
    let domain = url.domain()?;
    if !host.eq_ignore_ascii_case(domain) || super::protocol::plain_label(domain).is_none() {
        return None;
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_request_names_both_browser_and_destination() {
        for command in [
            "open brave browser and go to youtube",
            "Open Brave and go to YouTube.",
            "Please launch Brave, then visit You Tube",
            "Open YouTube in Brave Browser.",
            "go to youtube.com in brave",
            "go to youtube on Brave",
            "Switch to Brave and then open youtube",
        ] {
            let nav = parse(command).unwrap().unwrap();
            assert_eq!(nav.browser, "Brave");
            assert_eq!(nav.url.as_str(), "https://youtube.com/", "{command}");
        }
        for command in [
            "Open https://example.org/AbC?ID=Case#X in Chrome",
            "launch Google Chrome and navigate to example.org/AbC?ID=Case#X",
        ] {
            let nav = parse(command).unwrap().unwrap();
            assert_eq!(nav.browser, "Chrome");
            assert_eq!(nav.url.as_str(), "https://example.org/AbC?ID=Case#X");
        }
    }

    #[test]
    fn browser_request_rejects_ambiguous_or_unsafe_destinations() {
        for text in [
            "unknown",
            "youtube and click sign in",
            "http://example.org",
            "file:///etc",
            "javascript:alert(1)",
            "https://user:pass@example.org",
            "https://@example.org",
            "https://example.org\\@evil.org",
            "https:///example.org",
            "https://example.org:44",
            "127.1",
            "https://example..org",
            "example.org\n",
            "example.org\u{2028}and click",
            "https://%65xample.org",
            "example.org and open Safari",
            "youtube in Chrome",
        ] {
            assert_eq!(
                parse(&format!("open brave and go to {text}")),
                Some(Err(())),
                "{text}"
            );
        }
        for text in [
            "Type “open Brave and go to youtube” into Note",
            "open Brave",
            "open Settings",
            "do not open Brave and go to youtube",
            "go to Notes",
            "open Braveheart and visit youtube",
        ] {
            assert_eq!(parse(text), None);
        }
    }
}
