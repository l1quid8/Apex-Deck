//! Resolve a single playback transition. A leading state is a requirement on
//! the player, never a clause to discard before planning a generic action.
use super::Goal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transition {
    PausePlaying,
    ResumePaused,
}

impl Transition {
    pub(super) fn pause(self) -> bool {
        self == Self::PausePlaying
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Playback {
    pub(super) transition: Transition,
    pub(super) needs_state: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    Unclear,
    Medium,
}

impl Playback {
    /// Use the same transition for both the native observation and the
    /// proposal filter. Never turn a condition into a generic click request.
    pub(super) fn parse(goal: &Goal) -> Result<Option<Self>, Refusal> {
        use Refusal::{Medium, Unclear};
        let text = goal.text.trim().to_ascii_lowercase();
        let single = goal.field.is_none() && goal.then.is_none() && goal.handles.is_empty();
        let bare = match text.trim_end_matches('.') {
            "pause playback" | "pause the video" | "pause this video" | "pause the audio" => {
                Some(Transition::PausePlaying)
            }
            "resume playback" | "resume the video" | "resume this video" | "resume the audio" => {
                Some(Transition::ResumePaused)
            }
            _ => None,
        };
        if let Some(transition) = bare {
            return single
                .then_some(Some(Self {
                    transition,
                    needs_state: false,
                }))
                .ok_or(Unclear);
        }

        // Detect state and action independently of order. A misplaced
        // condition or extra step must not open an unrestricted planner path.
        // Quoted payloads have already become opaque handles.
        let words: Vec<_> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        // A direct item operation owns its entire filename before this
        // check. A field name or a literal is not a playback instruction.
        let media = words
            .iter()
            .any(|s| matches!(*s, "audio" | "video" | "player" | "playback"));
        let toggle = words.iter().any(|s| matches!(*s, "pause" | "resume"));
        let state = words.iter().any(|s| matches!(*s, "playing" | "paused"));
        let player_state = media && (state || words.contains(&"running"));
        // Also catch a state followed by an indirect action such as
        // clicking a quoted label. Its handle must remain opaque.
        if goal.field.is_some() || !(player_state || (toggle && (media || state))) {
            return Ok(None);
        }
        if !single
            || goal
                .text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(Unclear);
        }
        // The native helper can prove only that one player advanced or
        // stayed stationary. Web content can supply its own role descriptions.
        // Never infer that it is a specific medium from the page or a label.
        if words.iter().any(|s| matches!(*s, "video" | "audio")) {
            return Err(Medium);
        }
        let raw = text.strip_suffix('.').unwrap_or(&text);
        let (condition, action) = raw.split_once(',').ok_or(Unclear)?;
        let condition: Vec<_> = condition.split_whitespace().collect();
        let state = match condition.as_slice() {
            ["with" | "from", "playback", state]
            | ["with" | "from", state, "playback"]
            | ["with" | "from", "a" | "the" | "this", "player", state]
            | ["with" | "from", "a" | "the" | "this", state, "player"]
            | ["while", "playback", "is", state]
            | ["while", "the" | "this", "player", "is", state] => *state,
            _ => return Err(Unclear),
        };
        let action: Vec<_> = action.split_whitespace().collect();
        let transition = match (state, action.as_slice()) {
            ("playing" | "running", ["pause", "it" | "playback"]) => Transition::PausePlaying,
            ("paused", ["resume", "it" | "playback"]) => Transition::ResumePaused,
            _ => return Err(Unclear),
        };
        Ok(Some(Self {
            transition,
            needs_state: true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stateful_playback_does_not_examine_quoted_payloads_or_strip_context() {
        for text in [
            "Type “pause the player”",
            "Search for “resume playback”",
            "Replace “paused” with “resume”",
            "Click “Pause playback”",
            "Select the running job and pause it",
        ] {
            let goal = Goal::parse(text).unwrap();
            assert_eq!(Playback::parse(&goal), Ok(None));
        }
        for text in [
            "With playback paused, resume it..",
            "While playback is running, do not pause it",
            "With playback paused,\nresume it",
            "With playback\u{2028}paused, resume it",
            "Resume it if paused",
            "While the player is paused, resume it later",
            "With two players running, pause playback",
            "With the player playing, pause it and resume it",
            "With the player paused, resume it, please",
        ] {
            let goal = Goal::parse(text).unwrap();
            assert!(Playback::parse(&goal).is_err(), "{text}");
        }
        for text in [
            "With a paused player, resume it",
            "FROM PAUSED PLAYBACK, RESUME PLAYBACK.",
            "While playback is paused, resume it.",
        ] {
            let goal = Goal::parse(text).unwrap();
            assert_eq!(
                Playback::parse(&goal),
                Ok(Some(Playback {
                    transition: Transition::ResumePaused,
                    needs_state: true,
                }))
            );
            assert_eq!(goal.text, text);
        }
    }
}
