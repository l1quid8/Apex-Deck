//! A page constraint travels with a supported operation. Parsing an
//! introductory clause alone never certifies the page or allows input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::apex_driver) enum WebSource {
    Results,
}

impl WebSource {
    /// Check unquoted location clauses before ordinary dictation, URL
    /// resolution or app launch can absorb them into an operand.
    pub(in crate::apex_driver) fn requested(request: &str) -> bool {
        let (masked,_) = super::super::protocol::extract_literals(request);
        let lower = masked.to_ascii_lowercase();
        let lower = super::Goal::condition_subject(&lower);
        let words: Vec<_> = lower.split(|c:char| !c.is_alphanumeric()).filter(|s|!s.is_empty()).collect();
        // Conditions can precede or follow the command. A tab named
        // outside a literal plus a state predicate must not be discarded
        // as a browser handoff's optional follow-up.
        let place = |word: &&str| matches!(*word, "from" | "on" | "in" | "with" | "inside" | "within");
        // Don't navigate or launch first when the person requires an
        // existing home page. Literal search data was masked above.
        if words.contains(&"search") && words.iter().enumerate().any(|(i,word)|
            *word == "home" && words[..i].iter().any(place)) {
            return true;
        }
        let state = words.iter().any(|w| matches!(*w,"blank" | "empty"));
        let location = words.iter().any(place)
            || words.first().is_some_and(|w| matches!(*w,"blank" | "empty" | "tab"))
            || lower.contains([',',';',':','—']);
        if words.contains(&"tab") && (words.iter().any(|w| super::Goal::condition_marker(w))
            || (state && location)
            || words.windows(2).any(|pair| matches!(pair,["tab","is" | "was" | "has"]))) {
            return true;
        }
        (0..words.len()).any(|i| {
            let [place,rest @ ..] = &words[i..] else { return false };
            if !matches!(*place, "from" | "on" | "in" | "with") { return false; }
            // A bare plural inside ordinary dictation ("focus on
            // results") does not by itself name a browser location.
            let command = words.strip_prefix(&["please"]).unwrap_or(&words);
            if matches!(command.first(),Some(&"type")) && rest.first() == Some(&"results")
                && rest.get(1).is_none_or(|w| super::Goal::destination(w)) {
                return false;
            }
            let rest = match rest {
                ["the" | "this" | "that" | "these" | "those" | "a" | "an" | "my",rest @ ..] => rest,
                rest => rest,
            };
            let rest = rest.strip_prefix(&["search"]).unwrap_or(rest);
            matches!(rest,["results",..])
        })
    }

    pub(in crate::apex_driver) fn split(command: &str) -> Option<(Self, &str)> {
        let (clause, action) = command.trim().split_once(',')?;
        let words: Vec<_> = clause.split_whitespace().collect();
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        let source = match words {
            ["from" | "on", "results"] | ["from" | "on", "the", "results"] |
            ["from" | "on", "the", "results", "page"] | ["with", "results", "visible"] => Self::Results,
            _ => return None,
        };
        let action = action.trim();
        (!action.is_empty()).then_some((source, action))
    }

    pub(in crate::apex_driver) fn name(self) -> &'static str {
        match self { Self::Results => "results" }
    }
}

#[cfg(test)]
mod tests {
    use super::{WebSource,super::Goal};

    #[test]
    fn quoted_page_description_remains_data() {
        for (request,query) in [
            ("Search for blank tab","blank tab"), ("Look up empty tab","empty tab"),
            ("Search for the blank tab icon","the blank tab icon")
        ] {
            assert!(!WebSource::requested(request),"{request}");
            assert_eq!(Goal::parse(request).unwrap().handles["v1"],query);
        }
        let dictation = "Type focus on results";
        assert!(!WebSource::requested(dictation));
        assert_eq!(Goal::parse(dictation).unwrap().handles["v1"],"focus on results");
        for text in ["Type “if the current tab is blank”.", "Search for “blank tab”", "Open Bravo in a new tab"] {
            assert!(!WebSource::requested(text),"{text}");
        }
        let request = "Search for “lavender on the results page”.";
        assert!(!WebSource::requested(request));
        let goal = Goal::parse(request).unwrap();
        assert_eq!(goal.handles["v1"],"lavender on the results page");
        assert!(!WebSource::requested(&goal.text));
        for request in ["Search for lavender on the results page", "From results, search on results",
            "Open Brave with results visible", "Type “go” on the search results page"] {
            assert!(WebSource::requested(request),"{request}");
            // Unsupported context can remain intact for classification,
            // but cannot become plain search text, an edit, or a launch.
            if let Some(goal) = Goal::parse(request) {
                assert!(WebSource::requested(&goal.text),"{request}");
                assert!(goal.field.is_none() && goal.then.is_none());
                assert!(goal.handles.values().all(|value| !WebSource::requested(value)));
            }
        }
    }
}
