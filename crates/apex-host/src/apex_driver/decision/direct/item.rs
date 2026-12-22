//! Parse one explicitly named local list item. Never resolve a path, look
//! up a directory, or infer a destination from the contents of the screen.
pub(super) use super::super::super::navigation::plain_document_leaf as text_leaf;
use super::{Goal, ItemSource, Operation};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Action {
    Select,
    OpenFolder,
    CreateFolder,
}

impl Action {
    pub(super) fn wire(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::OpenFolder => "open_folder",
            Self::CreateFolder => "create_folder",
        }
    }
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.encode_utf16().count() <= 100
        && name == name.trim()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-()".contains(c))
}

// Classify separately from authorization. Losing an outer clause must
// never turn one named item into a sequence of guessed clicks or keys.
fn mentions_item(goal: &Goal, words: &[&str]) -> bool {
    let tokens: Vec<_> = words
        .iter()
        .flat_map(|s| s.split(|c: char| !c.is_alphanumeric()))
        .filter(|s| !s.is_empty())
        .collect();
    let named = |object| {
        tokens
            .windows(2)
            .any(|pair| pair[0] == object && matches!(pair[1], "named" | "called"))
    };
    if (tokens.contains(&"open") || tokens.contains(&"create")) && tokens.contains(&"folder") {
        return true;
    }
    if !tokens.contains(&"select") {
        return false;
    }
    if named("file") || named("item") {
        return true;
    }
    if tokens.contains(&"occurrence") || tokens.contains(&"occurrences") {
        return false;
    }
    words.iter().any(|word| word.contains('.'))
        || goal.handles.values().any(|name| name.contains('.'))
}

/// Recognize a local plain document separately from granting an operation.
/// Never treat a trailing instruction as part of an application name.
fn explicit_document<'a>(goal: &'a Goal, words: &[&str]) -> Result<Option<Operation<'a>>, ()> {
    let tokens: Vec<_> = words
        .iter()
        .flat_map(|w| w.split(|c: char| !c.is_alphanumeric() && c != '.'))
        .collect();
    if !tokens.contains(&"open")
        || !(tokens.iter().any(|w| text_leaf(w)) || goal.handles.values().any(|s| text_leaf(s)))
    {
        return Ok(None);
    }
    let body = goal.text.trim();
    let raw: Vec<_> = body
        .strip_suffix('.')
        .unwrap_or(body)
        .split_whitespace()
        .collect();
    let rest = words.strip_prefix(&["from", "finder,"]).unwrap_or(words);
    let rest = rest.strip_prefix(&["please"]).unwrap_or(rest);
    let rest = rest.strip_prefix(&["open"]).ok_or(())?;
    let rest = rest
        .strip_prefix(&["the", "file"])
        .or_else(|| rest.strip_prefix(&["file"]))
        .unwrap_or(rest);
    let [value, "in" | "with", _] = rest else {
        return Err(());
    };
    if goal.then.is_some() || goal.field.is_some() || words.len() != raw.len() {
        return Err(());
    }
    let application = raw[raw.len() - 1];
    if application.len() > 64
        || !application.starts_with(|c: char| c.is_ascii_alphabetic())
        || !application.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(());
    }
    let name = match (*value, goal.handles.len()) {
        ("v1", 1) => goal.handles.get("v1").ok_or(())?.as_str(),
        (_, 0) => raw[raw.len() - 3],
        _ => return Err(()),
    };
    if !valid(name) || !text_leaf(name) {
        return Err(());
    }
    Ok(Some(Operation::OpenDocument { name, application }))
}

/// Unquoted leaves are deliberately narrow. A second filename or a clause
/// must not become part of the destination. Quoting preserves exact spacing.
pub(super) fn parse<'a>(goal: &'a Goal, words: &[&str], source: Option<ItemSource<'a>>) -> Result<Option<Operation<'a>>, ()> {
    if let Some(ItemSource::Folder(leaf)) = source {
        if !valid(leaf) { return Err(()); }
    }
    let parts = words.strip_prefix(&["please"]).unwrap_or(words);
    let (action, rest, bare) = match parts {
        ["create", "a", "folder", "called" | "named", name] => {
            if !matches!(source, Some(ItemSource::Folder(_))) || name.is_empty() {
                return Err(());
            }
            (Action::CreateFolder, &parts[4..], false)
        }
        ["open", "the", "folder", rest @ ..] | ["open", "folder", rest @ ..] => {
            let name = match rest {
                ["named" | "called", name @ ..] => name,
                ["v1"] if goal.handles.len() == 1 => rest,
                _ => return Err(()),
            };
            (Action::OpenFolder, name, false)
        }
        ["select", "the", "item" | "file", "named" | "called", rest @ ..]
        | ["select", "item" | "file", "named" | "called", rest @ ..] => {
            (Action::Select, rest, false)
        }
        ["select", rest @ ..] if rest.iter().any(|w| w.contains('.')) => {
            (Action::Select, rest, true)
        }
        ["select", "v1"] if goal.handles.get("v1").is_some_and(|v| v.contains('.')) => {
            (Action::Select, &parts[1..], false)
        }
        _ => {
            if source.is_some() { return Err(()); }
            if let Some(operation) = explicit_document(goal, words)? {
                return Ok(Some(operation));
            }
            return if mentions_item(goal, words) { Err(()) } else { Ok(None) };
        }
    };
    if goal.field.is_some() || goal.then.is_some() {
        return Err(());
    }
    let name = if rest == ["v1"] && goal.handles.len() == 1 && !bare {
        goal.handles.get("v1").map(String::as_str).ok_or(())?
    } else {
        if !goal.handles.is_empty() || rest.is_empty() || rest.len() > 6 {
            return Err(());
        }
        let body = goal.text.trim();
        let body = body.strip_suffix('.').unwrap_or(body);
        let suffix = rest.join(" ");
        let text = body
            .get(body.len().checked_sub(suffix.len()).ok_or(())?..)
            .ok_or(())?;
        if !text.eq_ignore_ascii_case(&suffix)
            || rest.iter().any(|w| {
                matches!(
                    *w,
                    "and"
                        | "or"
                        | "then"
                        | "if"
                        | "except"
                        | "but"
                        | "from"
                        | "in"
                        | "without"
                        | "not"
                )
            })
        {
            return Err(());
        }
        if rest[..rest.len() - 1].iter().any(|w| w.contains('.')) {
            return Err(());
        }
        if bare
            && !text.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.ends_with(' ')
                    && !ext.is_empty()
                    && ext.chars().all(|c| c.is_ascii_alphanumeric())
            })
        {
            return Err(());
        }
        text
    };
    if !valid(name) {
        return Err(());
    }
    // A new leaf cannot carry a suffix, path or unquoted extra clause.
    // Longer names must arrive as one opaque literal.
    if action == Action::CreateFolder
        && (name.contains("  ") || !name.as_bytes()[0].is_ascii_alphanumeric()
            || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b" _-".contains(&c)))
    {
        return Err(());
    }
    if source == Some(ItemSource::SimilarFiles) && (action != Action::Select ||
        !name.rsplit_once('.').is_some_and(|(stem,ext)| !stem.is_empty() && !ext.is_empty())) {
        return Err(());
    }
    Ok(Some(Operation::Item(action, name, source)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_document_never_drops_a_destination_or_a_condition() {
        for text in [
            "Open Lake.txt in Writer and send it.",
            "Can you open Lake.txt in Writer?",
            "Open Lake.txt in one of my editors",
            "Open Lake.txt in Writer if possible",
            "Open “../Lake.txt” with Writer",
            "Open “Lake.txt” twice with Writer",
            "From another app, open Lake.txt with Writer",
            "Open Lake.txt in Writer or Viewer",
            "Open Lake.txt in /tmp/Writer",
            "Open .hidden.txt in Writer",
            "Open file:///Users/Shared/Lake.txt in Writer",
            "Open ./Lake.txt in Writer",
            "Open Lake.txt and Hill.txt with Writer",
        ] {
            assert!(
                Goal::parse(text).is_none_or(|g| super::super::parse(&g).is_err()),
                "{text}"
            );
        }
    }

    #[test]
    fn exact_local_document_binds_the_requested_application_without_a_path() {
        for (text, name) in [
            ("Open Pine.txt with Writer.", "Pine.txt"),
            (
                "Open the file “Pine Trail.txt” in Writer.",
                "Pine Trail.txt",
            ),
            (
                "Please open “Maps and Lakes.txt” with Writer",
                "Maps and Lakes.txt",
            ),
            ("From Finder, open Paper.txt in Writer.", "Paper.txt"),
        ] {
            let g = Goal::parse(text).unwrap();
            let operation = super::super::parse(&g)
                .ok()
                .flatten()
                .expect("one bound local action");
            assert_eq!(
                operation.wire(),
                serde_json::json!({
                    "action":"open_document", "name":name, "application":"Writer"
                })
            );
        }
    }

    #[test]
    fn a_wrapped_or_conditional_local_item_never_falls_back_to_free_planning() {
        for text in [
            "Can you open the folder named “Notes”",
            "First open the folder named “Maps” then select all",
            "Only select North map.txt if it's the newest",
            "Now select the item called “North”",
            "Please select “Annual budget.csv” and share",
            "First, open-the-folder named “Maps”",
            "Can you open the folder “Maps”",
            "Open folder “Maps” and select the first item",
            "Please open the folder",
        ] {
            assert!(
                Goal::parse(text).is_none_or(|g| super::super::parse(&g).is_err()),
                "{text}"
            );
        }
    }

    #[test]
    fn exact_list_item_preserves_spelling_and_rejects_paths_and_extra_steps() {
        for (goal, expected) in [
            ("Select Alpine map.PDF.", "Alpine map.PDF"),
            ("Select “Alpine map.PDF”.", "Alpine map.PDF"),
            ("Please open the folder named Lake View.", "Lake View"),
            ("Open the folder “Lake View”.", "Lake View"),
            ("Open folder “Lake View”.", "Lake View"),
            (
                "Select the item named “May and June.txt”",
                "May and June.txt",
            ),
        ] {
            let g = Goal::parse(goal).unwrap();
            assert!(
                matches!(super::super::parse(&g),Ok(Some(Operation::Item(_,n,None))) if n==expected)
            );
        }
        for goal in [
            "Select ../Budget.txt",
            "Select Work.txt in Mail",
            "Select one.pdf and two.pdf",
            "Select .hidden",
            "Select File.pdf then send",
            "Open the folder named /Library",
            "Open the folder named “My Maps” and close it",
            "Open the folder named a or b",
            "Open the folder named “..”",
            "Select File.pdf..",
            "Select a.txt or b",
        ] {
            assert!(
                Goal::parse(goal).is_none_or(|g| super::super::parse(&g).is_err()),
                "{goal}"
            );
        }
        for goal in [
            "Select all",
            "Select the first occurrence of “file”",
            "Open “Files”",
        ] {
            assert!(!matches!(
                super::super::parse(&Goal::parse(goal).unwrap()),
                Ok(Some(Operation::Item(..)))
            ));
        }
    }
}
