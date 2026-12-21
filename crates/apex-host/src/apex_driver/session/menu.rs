//! The native editor exposes the current menu, not a trustworthy history
//! of what was edited. Do not turn a qualified undo or save into an
//! unconditional shortcut, a partial edit, or a model-selected click.
use super::Goal;
use super::super::decision::{read_request, Request, Step};
use super::super::protocol::extract_literals;

pub(in super::super) enum DocumentMenu {
    Undo,
    Save,
}

impl DocumentMenu {
    pub(in super::super) fn exact(words: &[&str]) -> Option<Self> {
        match words {
            ["undo"] | ["undo", "the", "last", "edit" | "change"] => Some(Self::Undo),
            ["save"] | ["save", "this" | "the", "document" | "file"] => Some(Self::Save),
            _ => None,
        }
    }

    pub(in super::super) fn unsupported(request: &str) -> bool {
        let (clean, values) = extract_literals(request);
        let masked = clean.trim().to_ascii_lowercase();
        let body = masked.strip_suffix('.').unwrap_or(&masked);
        let words: Vec<_> = body.split_whitespace().collect();
        if Self::exact(&words).is_some() {
            return request.chars().any(char::is_control) || request.contains(['\u{2028}', '\u{2029}']);
        }
        // Keep filenames intact. A token such as Save.txt is a name,
        // whereas a comma or dash can start a new imperative clause.
        let tokens: Vec<_> = body.split(|c: char| !c.is_alphanumeric() && !matches!(c, '.' | '_' | '-'))
            .map(|word| word.trim_matches('.')).filter(|w| !w.is_empty()).collect();
        let label = |word: &str| matches!(word, "undo" | "save");
        let control_label = |value: &str| value.split_whitespace().next()
            .is_some_and(|s| label(&s.trim_matches(['.', '…']).to_ascii_lowercase()));
        if Goal::masked_field(body) || (!tokens.iter().any(|w| label(w))
            && !values.iter().any(|v| control_label(v))) {
            return false;
        }
        let edit = matches!(tokens.first(), Some(&"type" | &"replace"));
        let payload = !body.contains([',', ';', ':', '—', '–'])
            && Goal::whole_spoken_value(request, &tokens);
        tokens.iter().enumerate().any(|(i,w)| {
            let before = &tokens[..i];
            let after = &tokens[i..];
            let head = before.strip_suffix(&["the"]).unwrap_or(before);
            let head = head.strip_suffix(&["on"]).unwrap_or(head);
            let activates = |word: &&str| matches!(*word, "click" | "press" | "tap" | "hit" | "select" | "choose" | "pick");
            let control = head.last().is_some_and(activates);
            // The name can follow a description of the control ("press
            // the button named …"). Look back only within its own action.
            // Values in a later typing or search clause remain opaque.
            let names_control = control || head.iter().rev()
                .take_while(|word| !matches!(**word, "and" | "then" | "but" | "type" | "write" | "search" | "find"))
                .any(activates);
            if !label(w) && !(names_control && w.strip_prefix('v')
                .and_then(|id| id.parse::<usize>().ok()?.checked_sub(1))
                .and_then(|n| values.get(n)).is_some_and(|v| control_label(v))) {
                return false;
            }
            // The existing draft-only language explicitly defers delivery.
            if edit && Goal::deferred(&after.join(" ")) { return false; }
            if payload { return false; }
            let lead = head.strip_prefix(&["please"]).unwrap_or(head);
            let complete = matches!(after, [_] | [_, "button"]);
            if complete && matches!(lead, ["find"] | ["look", "for"]) { return false; }
            if control {
                if lead.len()==1 && complete { return false; }
                // The Return parser already requires every word of the
                // following button name. Never turn a conditional click
                // into approval for a preceding Return.
                if !tokens.iter().any(|w| Goal::condition_marker(w)
                    || matches!(*w, "before" | "after" | "once")) {
                    let handles = values.iter().enumerate()
                        .map(|(i,v)| (format!("v{}", i + 1), v.clone())).collect();
                    match read_request(body, &handles) {
                        Request::Unclear if lead.len()==1 => return false,
                        Request::Steps(steps) if matches!(steps.as_slice(), [Step::Return(_), Step::Click(_)]) => return false,
                        _ => (),
                    }
                }
                // A separately parsed follow-up is already restricted to
                // one matching click after a verified field edit.
                if complete && body.strip_prefix("type ").and_then(Goal::spoken_field)
                    .and_then(|g| g.then).is_some_and(|next| next == tokens[head.len()-1..].join(" ")) {
                    return false;
                }
            }
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentMenu,Goal};

    #[test]
    fn document_menu_does_not_scan_data_as_an_action() {
        for request in [
            "Click Save", "Click the Save button", "Press Undo", "Click “Undo”.",
            "Find the Save button", "Look for the Save button", "Find the Undo button.",
            "Type “Please click Save later” into Note", "Search for “Click Save”",
            "Click the “Save” button.", "Type hello into Note and then click Save",
            "Type “After editing a file, save this document.”", "Type save our date",
            "Type “Ready” into the Undo field.", "Replace the Save field with “Done”.",
            "Search for “Undo the last edit”.", "Search for how to save a file.",
            "Select Save.txt.", "Open Undo.txt in TextEdit.",
            "Append “Save” to Undo.txt.", "Click Save and Send",
            "Replace the Note field with “hello” then save it for later",
        ] {
            assert!(!DocumentMenu::unsupported(request),"{request}");
            assert!(Goal::parse(request).is_some(),"{request}");
        }
    }

    #[test]
    fn document_menu_requires_the_whole_original_action() {
        for request in [
            "Undo the last edit\n", "Save\u{2028}this document", "In notes,undo it.",
            "Undo the last edit and send.", "Click Save, then undo.",
            "After an edit:save the document", "Save “Agenda.txt”.",
            "Open the editor and save.", "Type “Done” then undo.",
        ] {
            assert!(DocumentMenu::unsupported(request),"{request}");
            assert!(Goal::parse(request).is_none(),"{request}");
        }
    }
}
