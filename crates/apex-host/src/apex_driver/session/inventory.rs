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
                // Distinguish a stated size from an operand, such as a
                // field name or a request to create a number of tabs.
                let counted = prefix.iter().any(|w| quantity(w));
                condition && (counted || matches!(*word, "windows" | "tabs"))
                    || counted && (prefix.first().is_some_and(|w| quantity(w) || *w == "in")
                        || clause[i + 1..].contains(&"open"))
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
        let g = super::super::Goal::parse("Type “Done” into the Two Windows field.").unwrap();
        assert!(g.field.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("two windows field")));
        assert_eq!(g.handles["v1"], "Done");
    }
}
