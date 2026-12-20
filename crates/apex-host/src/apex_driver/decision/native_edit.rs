//! A single edit can be proposed from Accessibility alone. The proposal
//! cannot authorize input. Require a new helper view with identical native
//! identity, selection and projection before presenting anything for approval.
use super::{is_text_box, parse_observation, Goal, Observation, Value, Verb};
use apex_core::computer_live::is_element_ref;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Replace,
    Insert,
    Newline,
}

impl Kind {
    pub(super) fn for_goal(goal: &Goal) -> Option<Self> {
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
        // cursor_only also accepts a trailing comment. Native-only admission
        // is narrower: one literal, no second clause and no key or shortcut.
        (goal.cursor_only() && !goal.text.contains(',')).then_some(Self::Insert)
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Insert => "insert",
            Self::Newline => "newline",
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
        if raw.get("edit_kind").is_none() {
            return parse_observation(raw, view).map(|o| (o, None));
        }
        let kind = requested?;
        if raw.as_object()?.len() != 3 || raw["edit_kind"].as_str()? != kind.name() {
            return None;
        }
        let field = raw["edit_ref"].as_str()?.to_owned();
        let obs = parse_observation(raw["observation"].clone(), view)?;
        let mut fields = obs.elements.iter().filter(|e| is_text_box(e));
        let e = fields.next()?;
        if obs.image.is_some()
            || obs.withheld.is_some()
            || fields.next().is_some()
            || !matches!(e.role.as_str(), "AXTextField" | "AXTextArea")
            || (kind == Kind::Newline && e.role != "AXTextArea")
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
            (Kind::Newline, Verb::PressKey { keys }) => keys == "return",
            (Kind::Replace, Verb::ReplaceField { target, value }) => {
                target == &self.field && value == "v1"
            }
            (
                Kind::Insert,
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

#[cfg(test)]
mod tests {
    use super::*;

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
