//! A folder name is a condition on the visible list, never a path
//! operand. A similar name can corroborate context, never select a row.
use super::Goal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::apex_driver) enum ItemSource<'a> {
    Folder(&'a str),
    SimilarFiles,
}

impl<'a> ItemSource<'a> {
    pub(in crate::apex_driver) fn name(self) -> &'static str {
        match self {
            Self::Folder(_) => "folder",
            Self::SimilarFiles => "similar_files",
        }
    }

    /// Detect unsupported preconditions before the launch, handoff or
    /// spoken-command parsers can move them into a different operand.
    pub(in crate::apex_driver) fn requested(text: &str) -> bool {
        let (masked, _) = super::super::protocol::extract_literals(text);
        let lower = masked.to_ascii_lowercase();
        let lower = super::Goal::condition_subject(&lower);
        let words: Vec<_> = lower.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect();
        let folder = words.contains(&"folder");
        let similar = words.contains(&"similar") && words.iter().any(|w|
            matches!(*w,"file" | "files" | "filename" | "filenames" | "items" | "names"));
        if !folder && !similar {
            return false;
        }
        if words.iter().any(|s| Goal::condition_marker(s))
            || words.windows(2).any(|w| matches!(w, ["folder","is" | "has" | "was"])) {
            return true;
        }
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let location = |w: &&str| matches!(*w,"inside" | "within" | "in" | "from" | "with" | "on");
        // Retain ordinary dictation. Only a whole data payload without
        // a separate clause, named location, or state restriction is data.
        if matches!(words, ["type" | "search", ..] | ["look", "up", ..])
            && !lower.contains([',',';',':','—'])
            && !words.iter().any(|s| matches!(*s,"then" | "and" | "with" | "before" | "after" | "until"))
            && (!folder || words.last() == Some(&"folder")
                && words.windows(2).any(|w| matches!(w, ["the" | "a","folder"]))
                && !words.iter().any(|w| matches!(*w,"open" | "visible" | "selected"))) {
            return false;
        }
        (similar && (words.contains(&"visible") || words.iter().any(location)))
            || (folder && words.iter().enumerate().any(|(i, word)| {
                location(word) && words[i+1..].contains(&"folder")
            }))
    }

    /// The raw value is taken from the person's original case. Only one
    /// simple basename is accepted unquoted. Never infer a directory.
    pub(in crate::apex_driver) fn split(goal: &'a Goal) -> Option<(Self, &'a str)> {
        let (prefix, rest) = goal.text.trim().split_once(',')?;
        if prefix.contains(['\n', '\r', '\t']) || rest.contains(',') {
            return None;
        }
        let lower = prefix.to_ascii_lowercase();
        let raw: Vec<_> = prefix.split_whitespace().collect();
        let parts: Vec<_> = lower.split_whitespace().collect();
        let parts = parts.strip_prefix(&["please"]).unwrap_or(&parts);
        let source = match parts {
            ["inside" | "in" | "within", "the", leaf, "folder"]
                if leaf.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                    && !goal.handles.contains_key(*leaf) => {
                Self::Folder(raw[raw.len()-2])
            }
            ["with", "similar", "filenames", "visible"] | ["with", "similar", "file", "names", "visible"] => {
                Self::SimilarFiles
            }
            _ => return None,
        };
        let action = rest.trim();
        (!action.is_empty() && !Self::requested(action)).then_some((source,action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spoken_field_suffix_is_not_a_location_for_another_action() {
        for tail in ["then type “if needed”", "search for “with stars”", "click the green button"] {
            assert!(!Goal::qualified_handoff(tail),"{tail}");
        }
        for value in ["blank tab","an empty tab icon","stored in the folder","a file from the folder"] {
            let text = format!("Type {value} in the Note box");
            let edit = Goal::parse(&text).expect(&text);
            assert_eq!(edit.handles["v1"],value);
            assert_eq!(edit.field.as_deref(),Some("Note box"));
            assert!(edit.then.is_none());
        }
        for request in [
            "Type blue in a blank tab in the Note box",
            "Type blue from the test folder in the Note box",
            "Type red when the folder is open in the Note box",
            "Type blue with similar filenames visible in the Note box",
            "Type red in the Note box, with the tab blank",
            "Type red in the Note box if this tab is empty",
            "Type Ready into the Note box if the folder has a Search field",
        ] {
            assert!(Goal::parse(request).is_none_or(|g| g.field.is_none() && g.handles.is_empty()),"{request}");
        }
    }

    #[test]
    fn qualifiers_do_not_change_case_or_convert_literal_values_into_locations() {
        for text in ["Type “Inside the test folder, open Maps.”", "Search for “similar filenames visible”",
            "Open the folder named Maple", "Select “Notes from the folder.txt”"] {
            assert!(!ItemSource::requested(text), "{text}");
        }
        for (text, value) in [
            ("Type stored in the folder", "stored in the folder"),
            ("Search for similar filenames visible", "similar filenames visible"),
            ("Look up things inside the folder", "things inside the folder"),
        ] {
            assert!(!ItemSource::requested(text), "{text}");
            assert_eq!(Goal::parse(text).unwrap().handles["v1"],value);
        }
        let command = "Inside the Skies folder, open the folder named “Photos”.";
        let goal = Goal::parse(command).unwrap();
        assert_eq!(ItemSource::split(&goal),Some((ItemSource::Folder("Skies"),"open the folder named v1.")));
    }
}
