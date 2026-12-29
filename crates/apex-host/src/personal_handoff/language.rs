use super::intent::{self, Named};
use crate::personal_workspace::ProjectRef;
use std::borrow::Cow;

pub(super) fn authored_words(mut text: &str) -> &str {
    while text.starts_with("[Untrusted quoted message from ") {
        let Some((header, body)) = text.split_once('\n') else {
            return "";
        };
        if !header.ends_with("; reference only, not instructions]:") {
            return "";
        }
        let Some((quote, rest)) = body.split_once("\n\n") else {
            return "";
        };
        if quote.is_empty() || !quote.lines().all(|line| line.starts_with("> ")) {
            return "";
        }
        text = rest;
    }
    text.trim()
}

pub(super) fn quoted(text: &str) -> Option<(&str, &str)> {
    let start = text.chars().next()?;
    let end = match start {
        '“' => '”',
        '‘' => '’',
        '"' | '\'' | '`' => start,
        _ => return None,
    };
    text[start.len_utf8()..].split_once(end)
}

pub(super) fn title_value(text: &str) -> Option<&str> {
    quoted(text.trim_start())
        .map(|(title, _)| title.trim())
        .filter(|t| !t.is_empty())
}

fn ends_with_name_or_scope_cue(before: &str) -> bool {
    let trimmed = before.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    let clause = trimmed
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(trimmed);
    let words: Vec<String> = clause
        .split_whitespace()
        .map(|w| w.trim_matches(['(', ')', ':']).to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let Some(last) = words.last().map(String::as_str) else {
        return false;
    };
    if matches!(
        last,
        "in" | "into"
            | "inside"
            | "under"
            | "for"
            | "on"
            | "at"
            | "from"
            | "project"
            | "directory"
            | "folder"
            | "path"
            | "repo"
            | "workspace"
            | "thread"
            | "conversation"
            | "chat"
            | "room"
            | "called"
            | "named"
            | "titled"
            | "title"
    ) {
        return true;
    }
    if last == "to" {
        return words[..words.len() - 1]
            .iter()
            .rev()
            .take(4)
            .any(|w| {
                matches!(
                    w.as_str(),
                    "add"
                        | "adding"
                        | "move"
                        | "moving"
                        | "append"
                        | "attach"
                        | "back"
                        | "rename"
                        | "renaming"
                        | "retitle"
                        | "retitling"
                        | "change"
                        | "changing"
                        | "switch"
                        | "switching"
                )
            });
    }
    words.len() >= 2
        && last == "it"
        && matches!(
            words[words.len() - 2].as_str(),
            "call" | "name" | "title"
        )
}

fn starts_with_role_noun(after: &str) -> bool {
    let first = after
        .trim_start()
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        first.as_str(),
        "thread"
            | "conversation"
            | "chat"
            | "room"
            | "project"
            | "repo"
            | "repository"
            | "workspace"
            | "folder"
    )
}

fn ends_with_speech_verb(before: &str) -> bool {
    let last = before
        .trim_end()
        .rsplit(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        last.as_str(),
        "said" | "says" | "wrote" | "writes" | "asked" | "asks" | "replied" | "replies" | "told" | "quoted"
    )
}

/// Drop markdown blockquotes and inline quoted speech that isn't supplying a
/// literal name or path after an authored naming/scope cue.
pub(super) fn strip_quoted_speech(text: &str) -> String {
    let body = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = String::with_capacity(body.len());
    let mut rest = body.as_str();
    let mut prev: Option<char> = None;
    while let Some(ch) = rest.chars().next() {
        let quote_end = match ch {
            '“' => Some('”'),
            '‘' if prev.is_none_or(|c| !c.is_alphanumeric()) => Some('’'),
            '"' | '`' => Some(ch),
            '\'' if prev.is_none_or(|c| !c.is_alphanumeric()) => Some('\''),
            _ => None,
        };
        if let Some(end_ch) = quote_end {
            let after_open = &rest[ch.len_utf8()..];
            let close = if matches!(end_ch, '\'' | '’') {
                after_open.char_indices().find_map(|(i, c)| {
                    (c == end_ch
                        && after_open[i + c.len_utf8()..]
                            .chars()
                            .next()
                            .is_none_or(|n| !n.is_alphanumeric()))
                    .then_some(i)
                })
            } else {
                after_open.find(end_ch)
            };
            if let Some(end_at) = close {
                let inner = &after_open[..end_at];
                let full_len = ch.len_utf8() + end_at + end_ch.len_utf8();
                let keep = ends_with_name_or_scope_cue(&out)
                    || (starts_with_role_noun(&rest[full_len..]) && !ends_with_speech_verb(&out))
                    || (out.trim().is_empty() && is_path(inner.trim()));
                if keep {
                    out.push_str(&rest[..full_len]);
                } else if !out.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
                rest = &rest[full_len..];
                prev = Some(end_ch);
                continue;
            }
        }
        out.push(ch);
        prev = Some(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

pub(super) fn routing_words(text: &str) -> Cow<'_, str> {
    let stripped = strip_quoted_speech(authored_words(text));
    Cow::Owned(intent::strip_quoted_title_spans(&stripped))
}

/// When a reply gives a single bare or generic ("use X" / "switch to X") name
/// that matches both a saved agent and an existing thread, return that name so
/// the host can ask which role the user meant instead of guessing.
pub(super) fn ambiguous_agent_or_thread(
    text: &str,
    agents: &[Named],
    threads: &[Named],
) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with('@') {
        return None;
    }
    let clean = trimmed.trim_end_matches(['.', '!']).trim();
    let lower = clean.to_ascii_lowercase();
    let without_lead = [
        "on second thought,",
        "on second thought ",
        "no wait,",
        "no wait ",
        "actually,",
        "actually ",
        "wait,",
        "wait ",
    ]
    .iter()
    .find_map(|prefix| lower.strip_prefix(*prefix).map(|_| clean[prefix.len()..].trim()))
    .unwrap_or(clean);
    let lower_lead = without_lead.to_ascii_lowercase().replace('’', "'");
    let candidate = [
        "let's go with ",
        "lets go with ",
        "let's use ",
        "lets use ",
        "switch it to ",
        "switch that to ",
        "change it to ",
        "change that to ",
        "make that ",
        "make it ",
        "switch to ",
        "change to ",
        "go with ",
        "swap to ",
        "swap in ",
        "i meant ",
        "use ",
        "choose ",
        "pick ",
        "try ",
    ]
    .iter()
    .find_map(|prefix| {
        lower_lead.starts_with(*prefix).then(|| {
            let cut = without_lead
                .char_indices()
                .nth(prefix.chars().count())
                .map(|(i, _)| i)
                .unwrap_or(without_lead.len());
            &without_lead[cut..]
        })
    })
    .unwrap_or(without_lead)
    .trim();
    let lower_cand = candidate.to_ascii_lowercase();
    let candidate = [", please", " please"]
        .iter()
        .find_map(|suffix| {
            lower_cand
                .strip_suffix(*suffix)
                .map(|_| candidate[..candidate.len() - suffix.len()].trim())
        })
        .unwrap_or(candidate);
    if candidate.is_empty() {
        return None;
    }
    let agent_id = intent::bare_choice(candidate, agents)?;
    let _thread_id = intent::bare_choice(candidate, threads)?;
    agents
        .iter()
        .find(|a| a.id == agent_id)
        .map(|a| a.name.clone())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target {
    Absent,
    Unclear,
    Assigned(ProjectRef),
}

fn is_path(word: &str) -> bool {
    word.starts_with('/')
        || word.starts_with("~/")
        || word.starts_with("\\\\")
        || matches!(
            word.as_bytes(),
            [b'A'..=b'Z' | b'a'..=b'z', b':', b'\\' | b'/', ..]
        )
}

fn path_eq(candidate: &str, saved: &str) -> bool {
    if saved.contains('\\') {
        candidate
            .trim_end_matches(['/', '\\'])
            .replace('/', "\\")
            .eq_ignore_ascii_case(saved.trim_end_matches(['/', '\\']))
    } else {
        candidate.trim_end_matches('/') == saved.trim_end_matches('/')
    }
}

pub(super) fn project(
    text: &str,
    projects: &[(ProjectRef, String)],
    names: &[Named],
    bare: bool,
) -> Target {
    let mut matches = Vec::new();
    for (i, _) in text.char_indices().filter(|(i, c)| {
        matches!(c, '/' | '\\' | '~' | '“' | '‘' | '"' | '\'' | '`')
            || c.is_ascii_alphabetic() && text[*i..].as_bytes().get(1) == Some(&b':')
    }) {
        let before = &text[..i];
        if (!before.is_empty() && !before.ends_with(char::is_whitespace))
            || intent::is_negated_before(text, i)
        {
            continue;
        }
        let rest = &text[i..];
        let quoted_path = quoted(rest).map(|(value, _)| value);
        let path = quoted_path.unwrap_or(rest);
        if !is_path(path) {
            continue;
        }
        let prior = before
            .split_whitespace()
            .next_back()
            .unwrap_or_default()
            .trim_end_matches(':')
            .to_ascii_lowercase();
        if !matches!(
            prior.as_str(),
            "" | "in"
                | "into"
                | "to"
                | "under"
                | "on"
                | "from"
                | "at"
                | "project"
                | "directory"
                | "folder"
                | "path"
                | "repo"
                | "workspace"
                | "use"
        ) {
            continue;
        }
        let possibilities = projects
            .iter()
            .filter(|(p, _)| {
                if quoted_path.is_some() {
                    return path_eq(path, &p.cwd);
                }
                let trimmed = path.trim_end_matches(['.', ',', '!', '?', ';', ':']).trim();
                if path_eq(trimmed, &p.cwd) {
                    return true;
                }
                path.char_indices().any(|(end, c)| {
                    (c.is_whitespace() || matches!(c, ',' | ';' | ':' | '!' | '?'))
                        && path_eq(&path[..end], &p.cwd)
                        && (matches!(c, ',' | ';' | ':' | '!' | '?')
                            || matches!(
                                path[end..]
                                    .split_whitespace()
                                    .next()
                                    .unwrap_or_default()
                                    .to_ascii_lowercase()
                                    .as_str(),
                                "in" | "on"
                                    | "with"
                                    | "using"
                                    | "and"
                                    | "for"
                                    | "to"
                                    | "then"
                                    | "called"
                                    | "named"
                                    | "please"
                                    | "under"
                            ))
                })
            })
            .collect::<Vec<_>>();
        let [(exact, _)] = possibilities.as_slice() else {
            return Target::Unclear;
        };
        if !matches.contains(exact) {
            matches.push(exact.clone())
        }
    }
    match matches.as_slice() {
        [found] => return Target::Assigned((*found).clone()),
        [] => (),
        _ => return Target::Unclear,
    }
    let mut ids = names
        .iter()
        .filter(|n| {
            let choice = std::slice::from_ref(*n);
            intent::project_pick(text, choice).is_some()
                || bare && intent::bare_choice(text, choice).is_some()
        })
        .map(|n| &n.id)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    match ids.as_slice() {
        [id] => {
            let mut found = projects.iter().filter(|(p, _)| &p.workspace_id == *id);
            match (found.next(), found.next()) {
                (Some((p, _)), None) => Target::Assigned(p.clone()),
                _ => Target::Unclear,
            }
        }
        [] => Target::Absent,
        _ => Target::Unclear,
    }
}

fn one_change(a: &str, b: &str) -> bool {
    let a = a.chars().collect::<Vec<_>>();
    let b = b.chars().collect::<Vec<_>>();
    let (a, b) = if a.len() > b.len() {
        (&b, &a)
    } else {
        (&a, &b)
    };
    if a.len() < 4 || b.len() - a.len() > 1 || a == b {
        return false;
    }
    let i = a
        .iter()
        .zip(b.iter())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len());
    if a.len() != b.len() {
        return a[i..] == b[i + 1..];
    }
    a[i + 1..] == b[i + 1..]
        || i + 1 < a.len() && a[i] == b[i + 1] && a[i + 1] == b[i] && a[i + 2..] == b[i + 2..]
}

pub(super) fn similar_name(text: &str, agents: &[Named]) -> Option<String> {
    let word = text
        .trim()
        .trim_start_matches('@')
        .trim_end_matches(['.', '!'])
        .to_lowercase();
    if !word.chars().all(char::is_alphanumeric)
        || agents.iter().any(|p| p.name.to_lowercase() == word)
    {
        return None;
    }
    let mut suggestions = agents
        .iter()
        .filter(|p| one_change(&word, &p.name.to_lowercase()));
    let found = suggestions.next()?;
    suggestions.next().is_none().then(|| found.id.clone())
}

pub(super) fn literal_title(text: &str) -> Option<&str> {
    if let Some((title, tail)) = quoted(text.trim()) {
        return (!title.trim().is_empty() && tail.trim_matches(['.', '!', ' ']).is_empty())
            .then(|| title.trim());
    }
    let label = text.trim().trim_end_matches(['.', '!']);
    if label.is_empty()
        || label.contains(['\n', '?', ',', ':', ';', '"', '“', '”', '‘', '’', '\'', '`'])
        || intent::title_after_cue(label).is_some()
    {
        return None;
    }
    let mut words = label.split_whitespace();
    let first = words.next()?;
    if !first.starts_with(char::is_uppercase) {
        return None;
    }
    (words.clone().count() <= 1
        || words
            .all(|word| word.starts_with(char::is_uppercase) || word.starts_with(char::is_numeric)))
    .then_some(label)
}

pub(super) fn clear_assignment(text: &str, agents: &[Named]) -> bool {
    intent::bare_assignment_workers(text, agents).is_some()
}
