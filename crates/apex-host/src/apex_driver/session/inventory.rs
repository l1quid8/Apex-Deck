//! An explicit inventory size narrows a named operation. Never infer
//! the size from observations or strip an unknown precondition.

use super::condition_clauses;

#[derive(Clone, Copy)]
pub(in super::super) enum Count {
    Windows(u8),
    Tabs(u8),
}

fn number(word: &str) -> Option<u8> {
    let words = [
        "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    ];
    if let Some(index) = words.iter().position(|&name| word == name) {
        return Some(index as u8 + 2);
    }
    let n = word.parse::<u8>().ok()?;
    (n >= 2 && n.to_string() == word).then_some(n)
}

impl Count {
    // Detection can refuse an unsupported condition but never authorizes
    // an operation. The requested count must survive the exact grammar.
    fn declared(masked: &str) -> bool {
        let body = masked.trim().trim_end_matches(['.', '!', '?']);
        let label_body = super::Goal::no_submission(body).map_or(body, |(prefix,_)| prefix);
        let words = label_body.split_whitespace().collect::<Vec<_>>();
        let words = words.strip_prefix(&["please"]).unwrap_or(&words);
        // In a complete field command, the label belongs to the field.
        // Every later read and the write still have to match that label.
        let label = match words {
            ["type", _, "into" | "in" | "on" | "inside", label @ ..] => Some(label),
            ["replace", "the", label @ .., "with", "v1"] => Some(label),
            _ => None,
        };
        if label.is_some_and(|label| {
            super::Goal::named_box(&label.join(" "))
                && label.iter().all(|w| w.chars().all(char::is_alphabetic)
                    && !matches!(*w,"if" | "when" | "while" | "with" | "unless" | "then" | "and"))
        }) {
            return false;
        }
        // A bare direct object is not a description of existing state.
        // This is not a grant to open or close anything.
        if label_body == body && matches!(words, ["open" | "close", n, "tabs" | "windows"] if number(n).is_some()) {
            return false;
        }
        condition_clauses(masked).any(|clause| {
            let quantity = |w: &str| {
                matches!(w, "one" | "zero") || number(w).is_some() || w.chars().all(|c| c.is_numeric())
            };
            clause.iter().enumerate().any(|(i, word)| {
                if !matches!(*word, "window" | "tab" | "windows" | "tabs") {
                    return false;
                }
                let prefix = &clause[..i];
                let condition = prefix.iter().any(|w| {
                    matches!(*w, "with" | "if" | "when" | "while" | "unless" | "exactly" | "after" | "before")
                });
                // Count declarations can use an unknown introductory
                // phrase. Their meaning must never depend on its wording.
                prefix.iter().any(|w| quantity(w))
                    || condition && matches!(*word, "windows" | "tabs")
            })
        })
    }

    pub(in super::super) fn requested(text: &str) -> bool {
        let (masked, _) = super::super::protocol::extract_literals(text);
        Self::declared(&masked.to_ascii_lowercase())
    }

    pub(in super::super) fn split(text: &str) -> Result<(Option<Self>, &str), ()> {
        if !Self::declared(text) {
            return Ok((None, text));
        }
        let (clause, action) = text.split_once(',').ok_or(())?;
        let words = clause.split_whitespace().collect::<Vec<_>>();
        let words = words.strip_suffix(&["open"]).unwrap_or(&words);
        let ["with", n, noun] = words else { return Err(()) };
        let n = number(n).ok_or(())?;
        let count = match *noun {
            "windows" if n <= 12 => Self::Windows(n),
            "tabs" if n <= 64 => Self::Tabs(n),
            _ => return Err(()),
        };
        if action.trim().is_empty() || action.contains(',') || text.chars().any(char::is_control) {
            return Err(());
        }
        Ok((Some(count), action.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::Count;

    #[test]
    fn inventory_count_keeps_ordinary_titles_and_quoted_data_opaque() {
        for text in [
            "Type “Done” into the Two Windows field.",
            "Type “Done” into the Two Tabs Open field.",
            "Replace the Two Windows field with “Done”.",
            "Open 2 tabs.",
            "Open a new tab with the search results.",
            "Switch to the tab titled “Two windows open”.",
            "Type “With three tabs, go back.”",
            "Find “with two windows” in the current tab.",
            "Append “Open one window” to Book.txt.",
        ] {
            assert!(!Count::requested(text), "{text}");
        }
    }

    #[test]
    fn inventory_count_never_treats_a_named_field_as_a_window_condition() {
        for label in ["Two Windows field", "Three Tabs field", "Two Tabs Open field"] {
            let g = super::super::Goal::parse(&format!("Type “Done” into the {label}.")).unwrap();
            assert!(g.field.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(label)));
            assert_eq!(g.handles["v1"], "Done");
        }
    }

    #[test]
    fn inventory_count_never_weakens_a_no_submit_instruction() {
        for suffix in ["without submitting", "without pressing Enter", "and do not send"] {
            let text = format!("Type “Done” into the Two Windows field {suffix}.");
            assert!(!Count::requested(&text),"{suffix}");
            let g = super::super::Goal::parse(&text).unwrap();
            assert_eq!(g.field.as_deref(),Some("Two Windows field"));
            assert!(g.then.is_none());
            assert_eq!(g.handles["v1"],"Done");
            assert!(g.text.ends_with(" without submitting") || g.text.ends_with(" without pressing Return"));
            assert!(!Count::requested(&g.text));
            assert!(super::super::Goal::parse(&format!(
                "Type “Done” into the Notes field with two windows open {suffix}.")).is_none());
        }
    }
}
