//! How Deck's own notes read in a thread: one short bold outcome, a plain
//! sentence or two, then what to do next.
//!
//! Each note is written with its emojis. `Host::deck_note` drops them when the
//! person has emojis off, so no note builder needs to know the setting.

pub(crate) const MERGED: &str = "🎉";
pub(crate) const DONE: &str = "✅";
pub(crate) const FAILED: &str = "🔴";
pub(crate) const WARN: &str = "⚠️";
pub(crate) const STOPPED: &str = "🛑";
pub(crate) const WAITING: &str = "✋";
pub(crate) const BUSY: &str = "⏳";
pub(crate) const STARTED: &str = "🚀";
pub(crate) const KEPT: &str = "📌";
pub(crate) const CLOSED: &str = "🗃️";
pub(crate) const NEXT: &str = "👉";

const MARKS: [&str; 11] = [MERGED, DONE, FAILED, WARN, STOPPED, WAITING, BUSY, STARTED, KEPT, CLOSED, NEXT];

/// `line` without the emoji Deck put at its front.
fn unmarked(line: &str) -> &str {
    MARKS.iter().find_map(|mark| line.strip_prefix(mark)?.strip_prefix(' ')).unwrap_or(line)
}

/// The same note without emojis. Command output in a code block is untouched.
pub(crate) fn plain(note: &str) -> String {
    let mut code = false;
    note.split('\n')
        .map(|line| {
            if line.starts_with("```") {
                code = !code;
            }
            if code { line } else { unmarked(line) }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first line's words, without its emoji or bold: what Deck reads back to
/// tell which kind of note it wrote. Older notes had neither and still match.
pub(crate) fn headline(note: &str) -> String {
    unmarked(note.lines().next().unwrap_or_default()).replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_drops_only_the_emojis_deck_put_at_the_front_of_a_line() {
        let note = "🔴 **It failed.**\n\nSaid 🎉 inside.\n\n👉 Try again.\n```\n✅ passed\n```\n✅ after";
        assert_eq!(plain(note), "**It failed.**\n\nSaid 🎉 inside.\n\nTry again.\n```\n✅ passed\n```\nafter");
        assert_eq!(plain(&plain(note)), plain(note));
    }

    #[test]
    fn the_headline_reads_the_same_with_or_without_emojis_and_bold() {
        for note in ["🎉 **PR #7 is merged.**\n\nMore.", "**PR #7 is merged.**\n\nMore.", "PR #7 is merged."] {
            assert_eq!(headline(note), "PR #7 is merged.");
        }
    }
}
