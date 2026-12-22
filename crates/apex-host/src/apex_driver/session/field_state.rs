//! A state clause narrows a single named edit. Only a fresh observation
//! from the native helper can establish the condition at dispatch.
use super::Goal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::apex_driver) enum FieldState { Empty, Draft, SearchVisible }

impl FieldState {
    pub(in crate::apex_driver) fn requested(request: &str) -> bool {
        let (masked,_) = super::super::protocol::extract_literals(request);
        let lower = masked.to_ascii_lowercase();
        let words = lower.split(|c:char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
        if !words.iter().any(|w| matches!(*w,"type" | "replace"))
            || !words.iter().any(|w| Goal::box_role(w) || matches!(*w,"composer" | "draft" | "message"))
            || Goal::masked_field(&lower) { return false; }
        // Detect the clause structurally before the ordinary dictation
        // parser can discard an unfamiliar predicate as a comment.
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let subject = |word: &&str| Goal::box_role(word) || matches!(*word,"composer" | "draft" | "message");
        for (i,word) in words.iter().enumerate() {
            if Goal::condition_marker(word)
                || (matches!(*word,"after" | "before" | "once" | "until") && words[i+1..].iter()
                    .take_while(|w| !Goal::destination(w)).any(subject))
            { return true; }
            // A field followed by a predicate is a claim about the
            // current UI. Never turn that claim into unquoted dictation,
            // even if its introductory phrase is unfamiliar.
            if (Goal::box_role(word) || matches!(*word,"composer" | "draft"))
                && matches!(words.get(i+1),Some(&("is" | "are" | "was" | "were" | "has" | "have")))
            { return true; }
            if *word != "with" { continue; }
            // A whole-field replacement's final operand is data.
            if words.first() == Some(&"replace") && words.get(i+1) == Some(&"v1") { continue; }
            return true;
        }
        false
    }

    /// Check only the remaining unquoted payload, after removing the
    /// destination and the next step. A subordinate clause can change
    /// whether input is allowed. A noun by itself ("a box of tea") cannot.
    pub(super) fn ambiguous_payload(value: &str) -> bool {
        let lower = value.to_ascii_lowercase();
        let words = lower.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty()).collect::<Vec<_>>();
        (1..words.len()).any(|i| {
            let rest = match &words[i..] {
                ["as","long","as",rest @ ..] | ["now","that",rest @ ..] => rest,
                [lead,rest @ ..] if Goal::condition_marker(lead)
                    || matches!(*lead, "provided" | "assuming" | "after" | "before" | "once" | "until") => rest,
                _ => return false,
            };
            let rest = rest.strip_prefix(&["that"]).unwrap_or(rest);
            // A determiner belongs to its noun, so “after the meeting”
            // alone is a time phrase. With a possible predicate left,
            // ask for an explicit literal instead of guessing the verb.
            let rest = match rest {
                ["the" | "this" | "that" | "a" | "an" | "my" | "your",rest @ ..] => rest,
                rest => rest,
            };
            matches!(rest, [_,_,..])
        })
    }

    pub(super) fn parse(request: &str) -> Option<Goal> {
        if request.chars().any(char::is_control) || request.contains(['\u{2028}','\u{2029}']) { return None; }
        let (prefix,body) = request.trim().split_once(',')?;
        let prefix = prefix.to_ascii_lowercase();
        let words = prefix.split_whitespace().collect::<Vec<_>>();
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let words = words.strip_prefix(&["with"])?;
        let words = match words { ["a" | "an" | "the",rest @ ..] => rest, _ => words };
        let (state,subject) = match words {
            ["empty",subject @ ..] | [subject @ ..,"empty"] => (Self::Empty,subject),
            ["nonempty",subject @ ..] | [subject @ ..,"nonempty"] => (Self::Draft,subject),
            ["draft","present"] => (Self::Draft,&words[..1]),
            ["search",role,"open"] if Goal::box_role(role) => (Self::SearchVisible,words),
            _ => return None,
        };
        let body = body.trim();
        let (clean,values) = super::super::protocol::extract_literals(body);
        let lower = clean.to_ascii_lowercase();
        let shape = lower.strip_suffix('.').unwrap_or(&lower);
        let verb = shape.split_whitespace().next()?;
        if !matches!(verb,"type" | "replace") || values.len() > 1
            || shape.contains([',',';','.',':','!','?','—'])
            || shape.split_whitespace().any(|w| Goal::condition_marker(w)
                || matches!(w,"and" | "then" | "or" | "but" | "before" | "after" | "until" | "except"))
        { return None; }
        let mut goal = Goal::parse_command(body)?;
        if goal.guarded.is_some() || goal.then.is_some() || goal.handles.len()!=1 { return None; }
        let value = goal.handles.get("v1")?;
        if value.trim().is_empty() || value.encode_utf16().count()>512 { return None; }
        if values.is_empty() {
            // For dictation accept only simple words. Quotes are required
            // around punctuation, command verbs or an embedded destination.
            if verb!="type" || body.contains(['"','“','”']) || value.split_whitespace().any(|s| {
                let w = s.to_ascii_lowercase();
                !w.chars().all(char::is_alphanumeric) || Goal::explicit_step(&w)
                    || Goal::destination(&w) || matches!(w.as_str(),"with" | "type" | "replace")
            }) { return None; }
        } else if values.first() != Some(value) { return None; }

        let target = goal.field.as_ref()?.to_ascii_lowercase();
        let name = target.split_whitespace().collect::<Vec<_>>();
        let key = Self::key(&name)?;
        match subject {
            // The search control is a separate, read-only precondition.
            // It can never be the recipient of this edit.
            _ if state == Self::SearchVisible => {
                if verb != "type" || key.contains(&"search") { return None; }
            }
            ["composer" | "draft"] if matches!(key,["message"] | ["draft"] | ["composer"]) => (),
            _ if subject.last().is_some_and(|w| Goal::box_role(w)) && Self::key(subject)? == key => (),
            _ => return None,
        }
        goal.field_state = Some(state);
        Some(goal)
    }

    fn key<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
        let name = match words {
            [name @ ..,last] if Goal::box_role(last) => name,
            _ => words,
        };
        (!name.is_empty() && name.iter().all(|w| w.chars().all(char::is_alphabetic)
            && !Goal::box_role(w) && !Goal::destination(w) && !Goal::explicit_step(w)
            && !matches!(*w,"with" | "then" | "the" | "and" | "or" | "under" | "within" | "without")
        )).then_some(name)
    }

    /// A named field must match as a whole. The active message composer
    /// can also describe its audience with a definite object.
    pub(in crate::apex_driver) fn names(name: &str, label: &str) -> bool {
        let name = name.to_ascii_lowercase();
        let label = label.to_ascii_lowercase();
        let words = name.split_whitespace().collect::<Vec<_>>();
        let seen = label.split_whitespace().collect::<Vec<_>>();
        let Some(key) = Self::key(&words) else { return false };
        Self::key(&seen) == Some(key)
            || matches!((key,seen.as_slice()),(["message"],["message","the",noun])
                if noun.chars().all(char::is_alphabetic))
    }

    pub(in crate::apex_driver) fn accepts(self, value: &str) -> bool {
        match self {
            Self::Empty | Self::SearchVisible => value.is_empty(),
            Self::Draft => !value.trim().is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unquoted_editor_conditions_cannot_become_dictation() {
        for phrase in [
            "provided the search box remains open",
            "as long as the draft stays empty",
            "provided the composer contains no text",
            "assuming the notes field looks blank",
            "provided the second text input exists",
            "after the subject textbox clears",
            "provided the message stays empty",
            "as long as the message contains no text",
            "provided the editor stays blank",
            "provided the text area stays empty",
            "provided the search bar remains open",
        ] {
            for suffix in ["", " in the message box", " in the message box and press enter"] {
                let request = format!("Type tea {phrase}{suffix}.");
                assert!(Goal::parse(&request).is_none(),"{request}");
            }
            let data = format!("tea {phrase}");
            let request = format!("Type “{data}” in the message box.");
            let goal = Goal::parse(&request).unwrap();
            assert_eq!(goal.handles["v1"],data);
            assert_eq!(goal.field.as_deref(),Some("message box"));
        }
    }

    #[test]
    fn ordinary_control_words_inside_dictation_remain_literal() {
        for value in ["bring a box of tea", "the first draft looks good", "book the field trip",
            "the film composer won", "pack the first aid box", "draft a short memo", "lunch at noon",
            "lunch after the meeting", "arrive before the show", "focus on results"] {
            for suffix in [""," in the Note box"] {
                let goal = Goal::parse(&format!("Type {value}{suffix}")).unwrap_or_else(|| panic!("{value} {suffix}"));
                assert_eq!(goal.handles["v1"],value);
                assert_eq!(goal.field.is_some(),!suffix.is_empty());
            }
        }
    }

    #[test]
    fn field_condition_is_a_single_edit_of_the_same_subject() {
        for request in [
            "With the Title field empty, type ok into Summary.",
            "With an empty composer, type tea into Search.",
            "With an empty composer, type tea.",
            "With an empty composer, type tea into Message and press Enter.",
            "With an empty composer, type tea in the message box then click Send.",
            "With a draft present, replace the message with “tea” and submit.",
            "With a draft present, replace the message with “tea” in the other room.",
            "With a draft present, replace the message with v1.",
            "With an empty composer, type “tea” into the message box in another window.",
            "With the composer empty, type hey in the message box if ready.",
            "With a draft present, open Notes and replace the message with “tea”.",
            "With a draft present, replace the message with “tea”. Send.",
            "With a draft present, replace the message with “tea”.\n",
            "With an empty composer, type hello, then send in the message box.",
            "With a draft present, replace the message with “ ”.",
            "With an empty composer, type v1 into the message box.",
            "With the Note field empty, type tea into Note and then click OK.",
            "With an empty composer, with a draft present, replace the message with “tea”.",
        ] {
            assert!(Goal::parse(request).is_none(),"{request}");
        }
        for request in ["Type “With an empty composer, type tea” into Note.",
            "Type “with a draft present” in the message box.", "Replace the empty field with “tea”."] {
            assert!(Goal::parse(request).is_some_and(|g|g.field_state.is_none()),"{request}");
        }
    }
}
