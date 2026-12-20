//! A single edit or playback toggle can use Accessibility alone. The proposal
//! cannot authorize input. Require a new helper view with identical native
//! identity, selection and projection before presenting anything for approval.
use super::{is_text_box, parse_observation, Goal, Observation, Value, Verb};
use apex_core::computer_live::is_element_ref;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Replace,
    Insert,
    Selection,
    Newline,
    Pause,
    Resume,
}

impl Kind {
    pub(super) fn rechecks_native_state(self) -> bool {
        matches!(self, Self::Insert | Self::Replace | Self::Selection | Self::Pause | Self::Resume)
    }

    pub(super) fn playback(self) -> Option<bool> {
        match self {
            Self::Pause => Some(true),
            Self::Resume => Some(false),
            _ => None,
        }
    }

    pub(super) fn for_goal(goal: &Goal) -> Option<Self> {
        if goal.handles.is_empty() && goal.field.is_none() && goal.then.is_none() {
            if let Some(pause) = super::progress::playback_request(&goal.text) {
                return Some(if pause { Self::Pause } else { Self::Resume });
            }
        }
        // A synonym for Send can also parse to Return. Only a standalone
        // instruction that explicitly names the key is a document edit.
        if goal.handles.is_empty()
            && goal.field.is_none()
            && goal.then.is_none()
            && goal
                .text
                .to_ascii_lowercase()
                .split_whitespace()
                .any(super::names_return)
            && matches!(super::read_request(&goal.text,&goal.handles),super::Request::Steps(s)
                if matches!(s.as_slice(),[super::Step::Return(key)] if key == "return"))
        {
            return Some(Self::Newline);
        }
        let text = goal.handles.get("v1")?;
        if goal.then.is_some()
            || goal.handles.len() != 1
            || text.is_empty()
            || text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return None;
        }
        if goal.field.is_some() {
            return Some(Self::Replace);
        }
        if goal.selection_only() {
            return Some(Self::Selection);
        }
        // cursor_only also accepts a trailing comment. Native-only admission
        // is narrower: one literal, no second clause and no key or shortcut.
        (goal.cursor_only() && !goal.text.contains(',')).then_some(Self::Insert)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Insert => "insert",
            Self::Selection => "selection",
            Self::Newline => "newline",
            Self::Pause => "pause",
            Self::Resume => "resume",
        }
    }
}

pub(super) struct Draft {
    pub kind: Kind,
    field: String,
}

impl Draft {
    pub(super) fn read(
        raw: Value,
        view: u64,
        requested: Option<Kind>,
    ) -> Option<(Observation, Option<Self>)> {
        if raw.get("native_kind").is_none() {
            if requested == Some(Kind::Selection) || requested.and_then(Kind::playback).is_some() {
                return None;
            }
            return parse_observation(raw, view).map(|o| (o, None));
        }
        let kind = requested?;
        if raw.as_object()?.len() != 3 || raw["native_kind"].as_str()? != kind.name() {
            return None;
        }
        let field = raw["native_ref"].as_str()?.to_owned();
        let obs = parse_observation(raw["observation"].clone(), view)?;
        if let Some(pause) = kind.playback() {
            let button = super::progress::player_button(&obs, pause)?;
            if obs.image.is_some()
                || obs.withheld.is_some()
                || obs.elements.len() != 1
                || button.element_ref != field
            {
                return None;
            }
            return Some((obs, Some(Self { kind, field })));
        }
        let mut fields = obs.elements.iter().filter(|e| is_text_box(e));
        let e = fields.next()?;
        if obs.image.is_some()
            || obs.withheld.is_some()
            || fields.next().is_some()
            || !matches!(e.role.as_str(), "AXTextField" | "AXTextArea")
            || (matches!(kind, Kind::Newline | Kind::Selection) && e.role != "AXTextArea")
            || !e.enabled
            || e.value.is_none()
            || e.element_ref != field
            || !is_element_ref(&field)
            || obs
                .elements
                .iter()
                .filter(|e| e.element_ref == field)
                .count()
                != 1
        {
            return None;
        }
        Some((obs, Some(Self { kind, field })))
    }

    pub(super) fn allows(&self, verb: &Verb) -> bool {
        match (self.kind, verb) {
            (Kind::Pause | Kind::Resume, Verb::Click { target }) => target == &self.field,
            (Kind::Newline, Verb::PressKey { keys }) => keys == "return",
            (Kind::Replace, Verb::ReplaceField { target, value }) => {
                target == &self.field && value == "v1"
            }
            (
                Kind::Insert | Kind::Selection,
                Verb::TypeText {
                    target: None,
                    value,
                },
            ) => value == "v1",
            _ => false,
        }
    }

    pub(super) fn matches(&self, raw: Value, view: u64, original: &Observation) -> bool {
        let Some((mut fresh, Some(proof))) = Self::read(raw, view, Some(self.kind)) else {
            return false;
        };
        fresh.view = original.view;
        proof.field == self.field && fresh == *original
    }
}

/// Single-use binding to the newly projected AX view. The helper rechecks
/// the live capture, exact responder and selection or player at delivery.
pub(super) struct Refreshed {
    view: u64,
    draft: Draft,
    literal: Option<String>,
}

impl Refreshed {
    pub(super) fn bind(draft: Draft, view: u64, literal: Option<&String>) -> Option<Self> {
        if !draft.kind.rechecks_native_state()
            || draft.kind.playback().is_some() != literal.is_none()
        {
            return None;
        }
        Some(Self { view, draft, literal: literal.cloned() })
    }

    pub(super) fn matches(&self, view: u64, verb: &Verb, value: Option<&str>) -> bool {
        view == self.view && self.draft.allows(verb) && self.literal.as_deref() == value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_request_needs_a_single_literal_and_no_other_action() {
        for yes in ["Replace the selection with “All set.”", "Replace the selected text with \"v2\"."] {
            assert!(Goal::parse(yes).as_ref().and_then(Kind::for_goal) == Some(Kind::Selection), "{yes}");
        }
        for no in ["Replace the selection with v1", "Replace the selection with “y” and press return",
            "Replace the selection with “a” or “b”", "Replace the selected text with “one\ntwo”"] {
            assert!(Goal::parse(no).is_none(), "{no}");
        }
    }

    #[test]
    fn bare_key_excludes_send_and_composed_or_modified_keys() {
        let admitted =
            |text| Goal::parse(text).as_ref().and_then(Kind::for_goal) == Some(Kind::Newline);
        for text in ["Press Return", "press Enter."] {
            assert!(admitted(text), "{text}");
        }
        for text in [
            "send",
            "submit",
            "send the message",
            "press Shift+Return",
            "press Return twice",
            "type “test” and press return",
            "press return then click Send",
        ] {
            assert!(!admitted(text), "{text}");
        }
    }
}
