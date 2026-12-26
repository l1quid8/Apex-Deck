//! Keep a declared starting state out of the planner's writable values.
//! Admission here is syntactic. Only the native editor can prove the state.
#[derive(Clone)]
pub(in crate::apex_driver) enum GuardedEdit {
    FillBlank { text: String },
    LineAfter { expected: String, text: String },
    InsertAfter { expected: String, text: String },
    ReplaceSelection { unit: SelectionUnit, text: String },
    ReplaceLine { heading: String, named: bool, find: String, text: String },
}

#[derive(Clone, Copy)]
pub(in crate::apex_driver) enum SelectionUnit {
    Text,
    Word,
    Sentence,
}

impl SelectionUnit {
    pub(in crate::apex_driver) fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Word => "word",
            Self::Sentence => "sentence",
        }
    }
}

impl GuardedEdit {
    pub(super) fn selection_action(words: &[&str]) -> bool {
        matches!(words, ["replace", "the", "selection", "with", "v1"]
            | ["replace", "the", "selected", "text", "with", "v1"])
    }

    pub(super) fn parse(request: &str) -> Result<Option<Self>, ()> {
        let (clean, values) = super::super::protocol::extract_literals(request);
        let lower = clean.to_ascii_lowercase();
        let lower = lower.trim();
        let words: Vec<_> = lower.strip_suffix('.').unwrap_or(lower).split_whitespace().collect();
        // The existing bare selection request goes to the native selection
        // route. Never promote a partial or qualified request to that form.
        if Self::selection_action(&lower.trim_end_matches('.').split_whitespace().collect::<Vec<_>>()) {
            return Ok(None);
        }
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let literal = |i: usize| {
            if request.chars().any(char::is_control) || request.contains(['\u{2028}', '\u{2029}']) {
                return Err(());
            }
            values.get(i).filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 100
                && !s.chars().any(|c| c.is_control() || matches!(c, '"' | '“' | '”' | '\u{2028}' | '\u{2029}')))
                .cloned().ok_or(())
        };
        // The selection is a condition, never a model-chosen location.
        let selected = match words {
            ["with", "text", "selected,", rest @ ..] => Some((SelectionUnit::Text, rest)),
            ["with", "a", "word", "selected,", rest @ ..] => Some((SelectionUnit::Word, rest)),
            ["with", "a", "sentence", "selected,", rest @ ..] => Some((SelectionUnit::Sentence, rest)),
            _ => None,
        };
        if let Some((unit, action)) = selected {
            if values.len() != 1 || !Self::selection_action(action) { return Err(()); }
            return Ok(Some(Self::ReplaceSelection { unit, text: literal(0)? }));
        }
        // "the selected sentence" is the same condition said the short way.
        let unit = match words {
            ["replace", "the", "selected", "word", "with", "v1"] => Some(SelectionUnit::Word),
            ["replace", "the", "selected", "sentence", "with", "v1"] => Some(SelectionUnit::Sentence),
            _ => None,
        };
        if let Some(unit) = unit {
            if values.len() != 1 { return Err(()); }
            return Ok(Some(Self::ReplaceSelection { unit, text: literal(0)? }));
        }
        // Keep the document description with the replacement. Only the
        // native reader can establish that the focused file is the one
        // called that, and that the words stand in it exactly once.
        let body = lower.strip_suffix('.').unwrap_or(lower);
        let body = body.strip_prefix("please ").unwrap_or(body);
        let descriptor = if body == "in the document headed v1, replace v2 with v3" {
            Some((literal(0)?.to_ascii_lowercase(),1))
        } else {
            body.strip_prefix("in the ").and_then(|s| s.strip_suffix(", replace v1 with v2"))
                .map(|label| (label.to_owned(),0))
        };
        if let Some((label,start)) = descriptor {
            let named = start == 0;
            if values.len() != start + 2 || label.len() > 64 || Self::conditional_edit(lower)
                || named && (super::Goal::named_box(&format!("the {label}"))
                    || matches!(label.as_str(),"message" | "subject" | "title"))
                || label.split(' ').any(|w| w.is_empty() || !w.bytes().all(|c| c.is_ascii_lowercase())) {
                return Err(());
            }
            let (find,text) = (literal(start)?,literal(start+1)?);
            if find == text || find.trim() != find || text.trim() != text { return Err(()); }
            return Ok(Some(Self::ReplaceLine { heading:label,named,find,text }));
        }
        if Self::declares_heading(request, lower) {
            return Err(());
        }
        match words {
            ["in", "a" | "the", "blank" | "empty", "document,", "type" | "insert", "v1"]
                if values.len() == 1 => Ok(Some(Self::FillBlank { text: literal(0)? })),
            ["with", "v1", "on", "the", "first", "line,", "add" | "append" | "insert", "v2", "on", "a", "new", "line"]
            | ["with", "v1", "on", "the", "first", "line,", "add" | "append" | "insert", "v2", "on", "a", "new", "line", "below"]
                if values.len() == 2 => Ok(Some(Self::LineAfter { expected: literal(0)?, text: literal(1)? })),
            ["with", "v1", "at", "the", "cursor," | "caret,", "type" | "insert", "v2"]
                if values.len() == 2 => Ok(Some(Self::InsertAfter { expected: literal(0)?, text: literal(1)? })),
            _ if Self::conditional_edit(lower) => Err(()),
            _ => Ok(None),
        }
    }

    /// Check the masked request as a whole, including a condition after
    /// an action. Only the two exact forms above can authorize a write.
    fn declares_heading(request: &str, masked: &str) -> bool {
        if super::Goal::masked_field(masked) {
            return false;
        }
        let words: Vec<_> = masked.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty()).collect();
        let location = |prefix: &[&str]| prefix.iter().any(|w|
            matches!(*w, "in" | "under" | "inside" | "within"));
        // A stated heading or a preceding location remains a constraint
        // even if a free-form dictation parser could absorb those words.
        if words.windows(2).any(|w| w == ["document","headed"])
            || words.iter().enumerate().any(|(i,w)| {
                matches!(*w, "heading" | "headed" | "replace" | "change") && location(&words[..i])
            }) {
            return true;
        }
        words.iter().enumerate().any(|(i,w)| {
            matches!(*w, "replace" | "change") && location(&words[i+1..])
        }) && !super::Goal::whole_spoken_value(request, &words)
    }

    /// Recognize unsupported or compound conditions independently of the
    /// accepted grammar. A typo or extra clause must not free a literal.
    fn conditional_edit(clean: &str) -> bool {
        let tokens: Vec<_> = clean.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty()).collect();
        let tokens = tokens.strip_prefix(&["please"]).unwrap_or(&tokens);
        if tokens.starts_with(&["with","v1"]) { return true; }
        // A declared state must not depend on quoting the later edit.
        if Self::declares_selection(clean) { return true; }
        // The subject of a condition may be unfamiliar. Never clip it off
        // a quoted instruction, regardless of which action comes first.
        if tokens.contains(&"v1") && tokens.iter().any(|w| matches!(*w, "if" | "unless" | "when" | "given")) {
            return true;
        }
        if tokens.contains(&"document") && tokens.iter().any(|w| matches!(*w, "blank" | "empty"))
            && (tokens.contains(&"v1") || matches!(tokens.first(), Some(&"in" | &"with"))) {
            return true;
        }
        // Protect a declared selection regardless of clause order. Do not
        // confuse the label of a named input with an editor's current range.
        if tokens.contains(&"v1") && tokens.iter().any(|w| matches!(*w,"selected" | "selection")) {
            let body = clean.strip_suffix('.').unwrap_or(clean);
            let label = body.strip_prefix("type v1 into ")
                .or_else(|| body.strip_prefix("replace the ").and_then(|s| s.strip_suffix(" with v1")));
            let named = label.is_some_and(|s| super::Goal::named_box(s)
                && s.split_whitespace().all(|w| w.chars().all(char::is_alphabetic)
                    && !matches!(w, "and" | "then" | "with")));
            return !named;
        }
        // A bare "at the cursor" is a location. In "replace the first
        // line with ..." the operand follows "with", not a condition.
        tokens.iter().enumerate().any(|(i,w)| *w == "with" && tokens[i+1..]
            .iter().any(|w| matches!(*w, "line" | "cursor" | "caret" | "selected" | "selection")))
    }

    fn declares_selection(clean: &str) -> bool {
        super::condition_clauses(clean).any(|words| {
            let words = words.strip_prefix(&["please"]).unwrap_or(&words);
            let Some(at) = words.iter().position(|w| *w == "selected") else { return false };
            // An ordinary payload can contain a whole sentence about a
            // selection. Only classify the preamble, never a typed value.
            if matches!(words.first(), Some(&"type" | &"replace" | &"search")) { return false; }
            let before = &words[..at];
            before.iter().any(|w| matches!(*w, "sentence" | "word" | "text" | "is" | "are" | "been"))
                || matches!(before.first(),Some(&"from" | &"with" | &"while"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Goal;

    #[test]
    fn spoken_search_retains_only_the_recognized_site_outside_the_query() {
        for (request, text, value) in [
            ("Search for how to change text in a file on YouTube.", "Search for v1 on YouTube", "how to change text in a file"),
            ("Search for how to change text in a file in Finder.", "Search for v1 in Finder", "how to change text in a file"),
            ("Search YouTube for how to change text in a file.", "Search YouTube for v1", "how to change text in a file"),
            ("Search for “change in a file on YouTube”.", "Search for v1.", "change in a file on YouTube"),
        ] {
            let g = Goal::parse(request).unwrap_or_else(|| panic!("{request}"));
            assert_eq!(g.text,text,"{request}");
            assert_eq!(g.handles["v1"], value);
            assert!(g.field.is_none() && g.then.is_none() && g.guarded.is_none());
        }
        for request in [
            "Search for how to change text in a file on YouTube if approved.",
            "Search for how to change text in a file on YouTube, then click Next.",
            "Search for how to change text in a file on YouTube and press Return.",
            "Search for how to change text in a file on YouTube without submitting.",
        ] {
            assert!(Goal::parse(request).is_none(),"{request}");
        }
    }

    #[test]
    fn spoken_payloads_and_please_preserve_the_existing_edit_boundary() {
        let mut missing = Vec::new();
        for (request,value,field) in [
            ("Type change in status","change in status",None),
            ("Type replace in progress","replace in progress",None),
            ("Type a change in the schedule","a change in the schedule",None),
            ("Search for how to change text in a file","how to change text in a file",None),
            ("Look up how to replace text in a document","how to replace text in a document",None),
            ("Please type “Done” into the Two Windows field.","Done",Some("Two Windows field")),
            ("Please type “Done” in the Heading field without submitting.","Done",Some("Heading field")),
        ] {
            if !Goal::parse(request).is_some_and(|g| g.field.as_deref()==field && g.then.is_none()
                && g.guarded.is_none() && g.handles.len()==1
                && g.handles.get("v1").is_some_and(|s| s==value)
                && (!request.contains("without") || g.text.ends_with(" without submitting"))) {
                missing.push(request);
            }
        }
        assert!(missing.is_empty(),"{missing:?}");
        for request in ["Type Done, then change Monday to Friday in the schedule.",
                        "Please type “Done” in the Heading field, then click OK.",
                        "Please type “Done” into Notes with two windows open."] {
            assert!(Goal::parse(request).is_none(),"{request}");
        }
    }

    #[test]
    fn heading_terms_in_field_labels_do_not_become_document_instructions() {
        let mut refused = Vec::new();
        for label in ["Heading field", "Change field", "Replace box", "Headed input"] {
            for request in [
                format!("Type “Done” in the {label}."),
                format!("Type Done in the {label}."),
                format!("Type “Done” into the {label}."),
                format!("Type “Done” inside the {label} without pressing Enter."),
                format!("Replace the {label} with “Done”."),
            ] {
                if !Goal::parse(&request).is_some_and(|g| g.field.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(label))
                    && g.guarded.is_none() && g.then.is_none()
                    && g.handles.get("v1").is_some_and(|s| s=="Done")
                    && (!request.contains("without") || g.text.ends_with(" without pressing Return"))) {
                    refused.push(request);
                }
            }
        }
        assert!(refused.is_empty(),"{refused:?}");
        for request in ["Type “Change in the heading”.", "Search for “Replace this text in the document”.",
                        "Change the search to “a day in June”.", "Search for music in winter.",
                        "Replace “A change in heading” with “Heading in June”."] {
            assert!(Goal::parse(request).is_some_and(|g| g.guarded.is_none()),"{request}");
        }
    }

    #[test]
    fn declared_state_stays_out_of_payloads_and_names() {
        for request in [
            "Type a word is selected",
            "Search for “A sentence is selected, please type Ready.”",
            "Type “A word is selected” into the Selection field.",
            "Replace the selected text with “A sentence is selected”.",
            "Select “A word is selected.txt”.",
            "Type “With a sentence selected, change it” at the cursor.",
        ] {
            let g = Goal::parse(request).unwrap_or_else(|| panic!("{request}"));
            assert!(g.guarded.is_none() && g.handles.len() == 1,"{request}");
        }
    }

    #[test]
    fn selection_guard_preserves_bare_punctuation_and_named_destinations() {
        let text = "Replace the selection with “X”..";
        assert!(Goal::parse(text).is_some_and(|g| g.selection_only()));
        for input in ["Type “Done” into the Selection field", "Replace the Selection field with “Done”."] {
            let g = Goal::parse(input).unwrap_or_else(|| panic!("{input}"));
            assert!(g.field.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("selection field")));
            assert_eq!(g.handles["v1"],"Done");
        }
        for request in [
            "Type “Done” into the Selection field if enabled.",
            "Type “Done” into the selected text.",
            "With a sentence selected, replace the selection with “X”..",
        ] {
            assert!(Goal::parse(request).is_none(),"{request}");
        }
    }

    #[test]
    fn guarded_document_keeps_both_values_local_and_preserves_unconditional_edits() {
        let g = Goal::parse("With “Press Return, then Save” at the cursor, insert “Notes”.").unwrap();
        assert!(g.guarded.is_some() && g.handles.is_empty());
        assert!(!g.text.contains("Return") && !g.text.contains("Notes"));
        for text in [
            "Please insert “notes” if the document is empty.",
            "With “Draft” at the caret, click “Submit”.",
            "With v1 at the cursor, insert “Notes”.",
            "With “x” at the cursor, type v2.",
            "With “a” at the cursor, type “notes” then save.",
            "With “a” at the cursor, type “x\ny”.",
            "With “ ” at the cursor, type “x”.",
            "With “a” at the cursor, type “x”.\n",
            "With “a” at the cursor, type “”.",
            "With “a” at the cursor, type “x””",
            "“With \"a\" at the cursor, type \"x\".”",
        ] {
            assert!(Goal::parse(text).is_none(), "{text}");
        }
        for request in [
            "Type “If the document is blank, add a new line” at the cursor.",
            "Replace the selection with “the first line”.",
            "Replace the first line with “X”.",
            "Type “next” into the subject line.",
            "Add “New” on a new line below.",
        ] {
            let goal = Goal::parse(request).unwrap_or_else(|| panic!("{request}"));
            assert!(goal.guarded.is_none() && goal.handles.len() == 1, "{request}");
        }
    }
}
