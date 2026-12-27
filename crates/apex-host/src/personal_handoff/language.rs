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

fn quoted(text: &str) -> Option<(&str, &str)> {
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

pub(super) fn routing_words(text: &str) -> Cow<'_, str> {
    let text = authored_words(text);
    if let Some(rest) = intent::title_after_cue(text) {
        if let Some((_, tail)) = quoted(rest.trim_start()) {
            return Cow::Owned(format!("{} {}", &text[..text.len() - rest.len()], tail));
        }
    }
    Cow::Borrowed(text)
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
        if !before.is_empty() && !before.ends_with(char::is_whitespace) {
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
    if label.is_empty() || label.contains(['\n', '?']) || intent::title_after_cue(label).is_some() {
        return None;
    }
    let first = label.split_whitespace().next()?.to_lowercase();
    (!matches!(
        first.as_str(),
        "i" | "it"
            | "that"
            | "this"
            | "the"
            | "you"
            | "maybe"
            | "actually"
            | "just"
            | "wait"
            | "hang"
            | "one"
            | "hold"
            | "let"
            | "okay"
            | "whatever"
            | "can"
            | "could"
            | "what"
            | "whichever"
            | "same"
            | "why"
            | "please"
            | "no"
    ))
    .then_some(label)
}

pub(super) fn clear_assignment(text: &str, agents: &[Named]) -> bool {
    let text = text.trim().trim_end_matches(['.', '!']).trim();
    let part = text
        .split_once(' ')
        .and_then(|(lead, tail)| {
            matches!(
                lead.to_lowercase().as_str(),
                "use" | "with" | "choose" | "ask"
            )
            .then_some(tail)
        })
        .unwrap_or(text);
    let names = part
        .split([',', '+', '&'])
        .flat_map(|p| p.split(" and "))
        .map(|s| s.trim().trim_start_matches('@'));
    let mut count = 0;
    for name in names {
        if name.is_empty() {
            continue;
        }
        if intent::bare_choice(name, agents).is_none() {
            return false;
        }
        count += 1;
    }
    count > 0
}
