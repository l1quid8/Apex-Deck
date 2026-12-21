//! Keep a declared starting state out of the planner's writable values.
//! Admission here is syntactic. Only the native editor can prove the state.
#[derive(Clone)]
pub(in crate::apex_driver) enum GuardedEdit {
    FillBlank { text: String },
    LineAfter { expected: String, text: String },
    InsertAfter { expected: String, text: String },
}

impl GuardedEdit {
    pub(super) fn parse(request: &str) -> Result<Option<Self>, ()> {
        let (clean, values) = super::super::protocol::extract_literals(request);
        let lower = clean.to_ascii_lowercase();
        let lower = lower.trim();
        let words: Vec<_> = lower.strip_suffix('.').unwrap_or(lower).split_whitespace().collect();
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let literal = |i: usize| {
            if request.chars().any(char::is_control) || request.contains(['\u{2028}', '\u{2029}']) {
                return Err(());
            }
            values.get(i).filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 100
                && !s.chars().any(|c| c.is_control() || matches!(c, '"' | '“' | '”' | '\u{2028}' | '\u{2029}')))
                .cloned().ok_or(())
        };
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

    /// Recognize unsupported or compound conditions independently of the
    /// accepted grammar. A typo or extra clause must not free a literal.
    fn conditional_edit(clean: &str) -> bool {
        let tokens: Vec<_> = clean.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty()).collect();
        let tokens = tokens.strip_prefix(&["please"]).unwrap_or(&tokens);
        if tokens.starts_with(&["with","v1"]) { return true; }
        // The subject of a condition may be unfamiliar. Never clip it off
        // a quoted instruction, regardless of which action comes first.
        if tokens.contains(&"v1") && tokens.iter().any(|w| matches!(*w, "if" | "unless" | "when" | "given")) {
            return true;
        }
        if tokens.contains(&"document") && tokens.iter().any(|w| matches!(*w, "blank" | "empty"))
            && (tokens.contains(&"v1") || matches!(tokens.first(), Some(&"in" | &"with"))) {
            return true;
        }
        // A bare "at the cursor" is a location. In "replace the first
        // line with ..." the operand follows "with", not a condition.
        tokens.iter().enumerate().any(|(i,w)| *w == "with" && tokens[i+1..]
            .iter().any(|w| matches!(*w, "line" | "cursor" | "caret")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::Goal;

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
