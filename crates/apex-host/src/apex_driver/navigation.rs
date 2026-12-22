//! Direct, explicit browser requests only. No screen or model text reaches this parser.
use reqwest::Url;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Navigation {
    pub browser: &'static str,
    pub url: Url,
    /// What to do in the page once it is open ("search for jazz"), in the person's own words.
    pub rest: Option<String>,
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

/// The browser's bundle ID, to check the window the helper binds after a handoff. Must match
/// computer-helper/spike/Sources/SpikeApp/BrowserNavigation.swift.
pub(super) fn bundle_id(browser: &str) -> Option<&'static str> {
    Some(match browser {
        "Brave" => "com.brave.Browser",
        "Chrome" => "com.google.Chrome",
        "Safari" => "com.apple.Safari",
        "Firefox" => "org.mozilla.firefox",
        "Edge" => "com.microsoft.edgemac",
        _ => return None,
    })
}

pub(super) fn named_browser_bundle(name: &str) -> Option<&'static str> {
    let (_, browser) = BROWSERS.iter().find(|(alias,_)| name.eq_ignore_ascii_case(alias))?;
    bundle_id(browser)
}

pub(super) fn browser_bundle(id: &str) -> bool {
    BROWSERS.iter().any(|(_, browser)| bundle_id(browser).is_some_and(|b| b.eq_ignore_ascii_case(id)))
}

/// Where a follow-up step begins. A destination never contains a space, so the first
/// " and ", " then " or ", " ends it. `lower` is ASCII-lowercased, so offsets match the original.
fn follow_up_at(lower: &str) -> Option<usize> {
    [" and ", " then ", ", "].iter().filter_map(|m| lower.find(m)).min()
}

/// The follow-up text from `at`, joiners ("and", "then", ",") dropped, in the person's casing.
fn follow_up(original: &str, at: usize) -> Option<String> {
    let mut after = original.get(at..)?.trim_start_matches([',', ' ']);
    loop {
        let mut stripped = false;
        for joiner in ["and", "then"] {
            // `get` and not `[..n]`: the text after the joiner may start mid-character.
            if after.get(..joiner.len()).is_some_and(|w| w.eq_ignore_ascii_case(joiner)) {
                let tail = &after[joiner.len()..];
                if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                    after = tail.trim_start_matches([',', ' ']);
                    stripped = true;
                }
            }
        }
        if !stripped { break; }
    }
    let after = after.trim();
    (!after.is_empty()).then(|| after.to_string())
}

/// An explicit precondition on an existing tab never authorizes a
/// browser launch. Keep this route separate from the open-URL handoff.
pub(super) fn blank_destination(command: &str) -> Option<Navigation> {
    let (clause, action) = command.trim().split_once(',')?;
    let words: Vec<_> = clause.split_whitespace().collect();
    let words = words.strip_prefix(&["please"]).unwrap_or(&words);
    if !matches!(words, ["from" | "in" | "on","a" | "an" | "the","blank" | "empty","tab"]) { return None; }
    let action = action.trim().strip_suffix('.').unwrap_or(action.trim());
    let (site, browser) = site_after_verb(action)?.rsplit_once(" in ")?;
    let browser = BROWSERS.iter().find(|(name,_)| *name == browser)?.1;
    // Stage a canonical HTTPS web root only. No path, arguments,
    // credentials or follow-up may disappear during URL normalization.
    let host = site.strip_prefix("https://").unwrap_or(site);
    let host = host.strip_suffix('/').unwrap_or(host);
    if host.contains(['/', '?', '#', '@', ':']) || host.ends_with('.')
        || !host.contains('.') && host != site { return None; }
    let url = address(host)?;
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() { return None; }
    Some(Navigation { browser, url, rest:None })
}

/// None means an ordinary goal. Never fall through to the model for a rejected destination.
pub(super) fn parse(input: &str) -> Option<Result<Navigation, ()>> {
    let body = input.trim();
    let lower = body.to_ascii_lowercase();
    let rest = lower.strip_prefix("please ").unwrap_or(&lower);
    let start = ["open ", "launch ", "start ", "switch to "]
        .iter()
        .find_map(|verb| rest.strip_prefix(verb));
    let mut follow = None;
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
        let base = body.len() - site.len();
        let end = match follow_up_at(site) {
            Some(i) => {
                follow = Some(follow_up(body, base + i));
                i
            }
            None => site.len(),
        };
        (browser, &body[base..base + end])
    } else {
        let full = site_after_verb(rest)?;
        let base = body.len() - full.len();
        let (head, rest_at) = match follow_up_at(full) {
            Some(i) => (&full[..i], Some(i)),
            None => (full.strip_suffix('.').unwrap_or(full), None),
        };
        let (site, name) = head.rsplit_once(" in ").or_else(|| head.rsplit_once(" on "))?;
        let browser = BROWSERS.iter().find(|(alias, _)| *alias == name)?.1;
        if let Some(i) = rest_at {
            follow = Some(follow_up(body, base + i));
        }
        (browser, &body[base..base + site.len()])
    };
    if input
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Some(Err(()));
    }
    // A follow-up clause with nothing in it is a malformed request.
    let rest = match follow {
        Some(Some(text)) => Some(text),
        Some(None) => return Some(Err(())),
        None => None,
    };
    // One browser per request: a follow-up that names a browser to use ("... and open Safari") is ambiguous.
    if rest.as_deref().is_some_and(names_a_browser) {
        return Some(Err(()));
    }
    Some(
        address(destination)
            .map(|url| Navigation { browser, url, rest })
            .ok_or(()),
    )
}

/// Words that can sit between a verb and the browser it names ("open up the Safari", "go back to Chrome").
const FILLERS: &[&str] = &["the", "a", "an", "up", "my", "over", "back", "new"];

/// Verbs whose object is something to find, play or write: a browser's name in their clause can be part of
/// the task ("search for brave new world", "listen to Brave", "look up safari animals").
const CONTENT_VERBS: &[&str] = &["search", "find", "look", "play", "watch", "listen", "type", "write", "enter"];

/// Words that can come before a clause's verb ("please", "now", "could you", "I want to", "let's").
const LEADS: &[&str] = &[
    "please", "now", "also", "just", "can", "could", "would", "will", "you", "i", "want", "to", "let", "s", "me", "go", "ahead",
];

/// A place to do the task or a way to reach it. Anywhere before a browser's name in its clause, it makes that
/// browser the app, whatever words sit in between ("in a private Safari window", "from Firefox").
const PLACE_WORDS: &[&str] = &[
    "open", "launch", "start", "use", "using", "in", "on", "into", "onto", "with", "via", "from", "through", "inside", "within",
];

/// Words about windows, tabs or private browsing. Anywhere in a clause that names a browser, they make it the app
/// ("search for jazz Safari tab", "a new window of Safari", "incognito Chrome").
const APP_WORDS: &[&str] = &[
    "window", "windows", "tab", "tabs", "browser", "app", "application", "profile", "private", "incognito", "browsing",
];

/// Whether a follow-up names a browser as an app to use. Fails closed (reviews of a40dba3c and 5a770b59): a
/// clause that names a browser is one, unless the clause is a search, a song, a video or something to type — it
/// starts with a verb in `CONTENT_VERBS` — and nothing in it makes the browser the app: no place or way in
/// anywhere before the name, no window, tab or private-browsing word anywhere in the clause, no "for" right after
/// it and no "switch to"-style move right before it. So "switch from Brave to Safari", "open a private Firefox
/// window", "search for jazz in a private Safari window" and "..., then Safari" are refused, whatever new
/// phrasing they come in. A clause ends at punctuation and at "and", "then", "but" and "or". Known false
/// refusals: a name that is part of an ordinary step ("scroll to the edge", "open edge of tomorrow", "search for
/// rock and roll safari", "watch lions in a safari", "search for the safari app", "search for how to use Chrome").
fn names_a_browser(text: &str) -> bool {
    fn end_word<'a>(clauses: &mut Vec<Vec<&'a str>>, word: &'a str) {
        if matches!(word, "and" | "then" | "but" | "or") {
            clauses.push(Vec::new());
        } else if let Some(clause) = clauses.last_mut() {
            clause.push(word);
        }
    }
    let lower = text.to_ascii_lowercase();
    let mut clauses: Vec<Vec<&str>> = vec![Vec::new()];
    let mut start = None;
    for (i, c) in lower.char_indices() {
        if c.is_ascii_alphanumeric() {
            start.get_or_insert(i);
            continue;
        }
        if let Some(s) = start.take() {
            end_word(&mut clauses, &lower[s..i]);
        }
        if matches!(c, ',' | ';' | '.' | '!' | '?' | ':') {
            clauses.push(Vec::new());
        }
    }
    if let Some(s) = start {
        end_word(&mut clauses, &lower[s..]);
    }
    clauses.iter().any(|words| clause_names_a_browser(words))
}

fn clause_names_a_browser(words: &[&str]) -> bool {
    // Where each browser name starts, and how many words it has ("google chrome" is two).
    let mentions: Vec<(usize, usize)> = (0..words.len())
        .filter_map(|i| {
            BROWSERS.iter().find_map(|(alias, _)| {
                let alias: Vec<&str> = alias.split(' ').collect();
                (words.get(i..i + alias.len()) == Some(&alias[..])).then_some((i, alias.len()))
            })
        })
        .collect();
    if mentions.is_empty() {
        return false;
    }
    let verb = words.iter().find(|w| !LEADS.contains(w));
    if !verb.is_some_and(|v| CONTENT_VERBS.contains(v)) {
        return true;
    }
    if words.iter().any(|w| APP_WORDS.contains(w)) {
        return true;
    }
    // Index of the first word of the run of fillers ending just before `i`.
    let past_fillers = |mut i: usize| {
        while i > 0 && FILLERS.contains(&words[i - 1]) {
            i -= 1;
        }
        i
    };
    mentions.into_iter().any(|(i, len)| {
        // "search Safari for jazz": the browser is where to search.
        if words.get(i + len) == Some(&"for") {
            return true;
        }
        // Not only right before the name: "in a private Safari window", "in another Safari".
        if words[..i].iter().any(|w| PLACE_WORDS.contains(w)) {
            return true;
        }
        // "switch to Safari", "go back to Chrome"; never "listen to Brave".
        past_fillers(i)
            .checked_sub(1)
            .filter(|&cue| words[cue] == "to")
            .and_then(|cue| past_fillers(cue).checked_sub(1))
            .is_some_and(|verb| {
                matches!(words[verb], "switch" | "go" | "move" | "change" | "jump" | "head" | "get" | "swap" | "flip")
            })
    })
}

fn site_after_verb(text: &str) -> Option<&str> {
    ["go to ", "navigate to ", "visit ", "open ", "take me to "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
}

/// A bare local document is not authority to send its name to a browser.
/// An explicit HTTPS origin or a website with a path is unambiguous.
pub(super) fn plain_document_leaf(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && (ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("text"))
    })
}

pub(super) fn address(text: &str) -> Option<Url> {
    // Strip sentence punctuation on spoken site names, never from a URL path.
    let token = if text.contains(['/', '?', '#']) {
        text
    } else {
        text.strip_suffix('.').unwrap_or(text)
    };
    let authority = token.split(['/', '?', '#']).next()?;
    if plain_document_leaf(authority.trim_end_matches('.')) {
        return None;
    }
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
            "youtube and then switch to Google Chrome.",
            "youtube, launch the Brave browser",
            // Review of d4c0365a: politeness or punctuation must not hide a second browser.
            "youtube and please open Safari",
            "youtube and open Safari!",
            "youtube, then could you open up Safari?",
            "youtube and search for jazz in Chrome",
            "youtube and go back to Google Chrome",
            "youtube and use the Safari browser",
            "youtube and open a new Firefox window",
            "youtube and then, please, launch Microsoft Edge.",
            // Review of a40dba3c: any clause that names a browser, unless it is a search, a song or a video.
            "youtube and switch from Brave to Safari",
            "youtube and open a private Firefox window",
            "youtube and open an incognito Chrome window",
            "youtube, then switch over from Brave to Google Chrome",
            "youtube and move this tab to Safari",
            "youtube and make Safari the default",
            "youtube and do the rest in Firefox",
            "youtube and try it with Edge",
            "youtube, then Safari",
            "youtube and Safari too",
            "youtube and search for jazz, in Chrome",
            "youtube and search for jazz and then switch to Safari",
            "youtube and could you please launch Safari for me",
            "youtube and search Safari for jazz",
            "youtube and search the Brave browser for jazz",
            // Review of 5a770b59: words between the place and the name, or after it, must not hide a second browser.
            "youtube and search for jazz in a private Safari window",
            "youtube and search for jazz in another Safari",
            "youtube and search for jazz in a new window of Safari",
            "youtube and play jazz from Firefox",
            "youtube and search for jazz using the new Chrome",
            "youtube and watch it inside Microsoft Edge",
            "youtube and play jazz through the Brave app",
            "youtube and play jazz, Safari private window",
            "youtube and search for jazz Safari tab",
            "youtube and look up jazz in incognito Chrome",
            "youtube in Chrome",
            "youtube and",
            "youtube, then",
            "youtube and then ",
            "youtube, and\u{7}x",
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

    #[test]
    fn a_follow_up_clause_is_split_off_the_destination() {
        let go = |text: &str, browser: &str, url: &str, rest: &str| {
            let nav = parse(text).unwrap_or_else(|| panic!("ordinary goal: {text}")).unwrap_or_else(|_| panic!("refused: {text}"));
            assert_eq!((nav.browser, nav.url.as_str(), nav.rest.as_deref()), (browser, url, Some(rest)), "{text}");
        };
        go("open brave and go to youtube and search for jazz", "Brave", "https://youtube.com/", "search for jazz");
        go("go to youtube on brave and search for jazz", "Brave", "https://youtube.com/", "search for jazz");
        go("Open YouTube in Brave and then search for Lofi Beats", "Brave", "https://youtube.com/", "search for Lofi Beats");
        go("switch to brave, go to youtube, then search for jazz and play the first video", "Brave", "https://youtube.com/",
            "search for jazz and play the first video");
        go("Open Brave and go to YouTube, and search for AC/DC.", "Brave", "https://youtube.com/", "search for AC/DC.");
        go("open brave and go to youtube then search for 東京", "Brave", "https://youtube.com/", "search for 東京");
        go("go to youtube in Chrome, search for café crème", "Chrome", "https://youtube.com/", "search for café crème");
        go("open brave and go to example.org/AbC?ID=Case#X and click Login", "Brave", "https://example.org/AbC?ID=Case#X", "click Login");
        go("open brave and go to youtube and 日本語", "Brave", "https://youtube.com/", "日本語");
        go("open brave and go to youtube and é", "Brave", "https://youtube.com/", "é");
        // Opening something that is not a browser stays a follow-up in the page.
        go("open brave and go to youtube and open the first video", "Brave", "https://youtube.com/", "open the first video");
        go("open brave and go to youtube and search for brave new world", "Brave", "https://youtube.com/",
            "search for brave new world");
        // A browser's name that is only part of the task is not a second browser.
        go("open brave and go to youtube and listen to Brave by Sara Bareilles", "Brave", "https://youtube.com/",
            "listen to Brave by Sara Bareilles");
        go("open brave and go to youtube and search for microsoft edge tips", "Brave", "https://youtube.com/",
            "search for microsoft edge tips");
        go("open brave and go to youtube and look up safari animals", "Brave", "https://youtube.com/",
            "look up safari animals");
        go("open brave and go to youtube and play the edge of tomorrow trailer", "Brave", "https://youtube.com/",
            "play the edge of tomorrow trailer");
        go("open brave and go to youtube, then could you watch the Safari Rally highlights", "Brave", "https://youtube.com/",
            "could you watch the Safari Rally highlights");
        go("open brave and go to youtube and type brave new world into the search box", "Brave", "https://youtube.com/",
            "type brave new world into the search box");
        // Other words before the name are still part of what to find, unless one of them is a place or a way in.
        go("open brave and go to youtube and search for videos about brave dogs", "Brave", "https://youtube.com/",
            "search for videos about brave dogs");
        go("open brave and go to youtube and play the safari song on repeat", "Brave", "https://youtube.com/",
            "play the safari song on repeat");
        // No follow-up: unchanged.
        for text in ["open brave and go to youtube", "go to youtube on brave.", "Open YouTube in Brave Browser."] {
            assert_eq!(parse(text).unwrap().unwrap().rest, None, "{text}");
        }
        // A request that reached no browser is still an ordinary goal.
        assert_eq!(parse("go to youtube and search for jazz"), None);
        for joiner in [" and then ", ", then ", " then ", ", and ", " and ", ", "] {
            for tail in ["é", "日本", "and 日", "then ü", "👍🏽", "and"] {
                let _ = parse(&format!("open brave and go to youtube{joiner}{tail}"));
                let _ = parse(&format!("go to youtube on brave{joiner}{tail}"));
            }
        }
    }

    #[test]
    fn bundle_ids_cover_every_browser() {
        for (_, browser) in BROWSERS {
            assert!(bundle_id(browser).is_some(), "{browser}");
        }
        assert_eq!(bundle_id("Brave"), Some("com.brave.Browser"));
    }
}
