//! Parse one explicitly named local list item. Never resolve a path, look
//! up a directory, or infer a destination from the contents of the screen.
use super::{Goal, Operation};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Action {
    Select,
    OpenFolder,
}

impl Action {
    pub(super) fn wire(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::OpenFolder => "open_folder",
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
    if tokens.contains(&"open") && tokens.contains(&"folder") {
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

/// Unquoted leaves are deliberately narrow. A second filename or a clause
/// must not become part of the destination. Quoting preserves exact spacing.
pub(super) fn parse<'a>(goal: &'a Goal, words: &[&str]) -> Result<Option<Operation<'a>>, ()> {
    let parts = words.strip_prefix(&["please"]).unwrap_or(words);
    let (action, rest, bare) = match parts {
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
        _ if mentions_item(goal, words) => return Err(()),
        _ => return Ok(None),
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
    Ok(Some(Operation::Item(action, name)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
                matches!(super::super::parse(&g),Ok(Some(Operation::Item(_,n))) if n==expected)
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
