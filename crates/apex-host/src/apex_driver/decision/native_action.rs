//! A single edit or playback toggle can use Accessibility alone. The proposal
//! cannot authorize input. Require a new helper view with identical native
//! identity, selection and projection before presenting anything for approval.
use super::{is_text_box, parse_observation, Goal, Observation, RpcError, Value, Verb};
use super::super::session::FieldState;
use apex_core::computer_live::is_element_ref;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Replace,
    Conditional(FieldState),
    Insert,
    Selection,
    Newline,
    ResultQuery,
    HomeQuery,
    SearchSubmit,
    ResultLink(usize),
    SearchVideo(usize),
    Pause,
    Resume,
    Reveal,
    ResumeRevealed,
}

impl Kind {
    /// Only a previously repainted AX-only Return can wait. The first
    /// newer notice ends the wait, and a duplicate never restarts it.
    pub(super) fn next_poll(self, original: (u64,u64), prior: (u64,u64), current: (u64,u64),
        elapsed: std::time::Duration) -> Option<std::time::Duration> {
        use std::time::Duration;
        if self != Self::Newline || prior.0 != original.0 || prior.1 <= original.1 || current != prior {
            return None;
        }
        let remaining = Duration::from_millis(110).saturating_sub(elapsed);
        (!remaining.is_zero()).then(|| remaining.min(Duration::from_millis(5)))
    }

    pub(super) fn rechecks_native_state(self) -> bool {
        matches!(self, Self::Insert | Self::Replace | Self::Conditional(_) | Self::Selection | Self::Newline | Self::SearchSubmit
            | Self::ResultQuery | Self::HomeQuery | Self::ResultLink(_) | Self::SearchVideo(_) | Self::Pause | Self::Resume | Self::ResumeRevealed)
    }

    pub(super) fn position(self) -> Option<usize> {
        if let Self::ResultLink(rank) | Self::SearchVideo(rank) = self { Some(rank) } else { None }
    }

    pub(super) fn playback(self) -> Option<bool> {
        match self {
            Self::Pause => Some(true),
            Self::Resume | Self::ResumeRevealed | Self::Reveal => Some(false),
            _ => None,
        }
    }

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
            return Some(goal.field_state.map(Self::Conditional).unwrap_or(Self::Replace));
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
            Self::Conditional(FieldState::Empty) => "replace_empty",
            Self::Conditional(FieldState::Draft) => "replace_draft",
            Self::Conditional(FieldState::SearchVisible) => "replace_with_search",
            Self::Insert => "insert",
            Self::Selection => "selection",
            Self::Newline => "newline",
            Self::ResultQuery => "result_query",
            Self::HomeQuery => "home_query",
            Self::SearchVideo(_) => "search_video",
            Self::SearchSubmit => "search_submit",
            Self::ResultLink(_) => "result_link",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Reveal => "reveal",
            Self::ResumeRevealed => "resume_revealed",
        }
    }
}

pub(super) struct Draft {
    pub kind: Kind,
    pub(super) field: String,
}

impl Draft {
    pub(super) fn read(
        raw: Value,
        view: u64,
        requested: Option<Kind>,
    ) -> Option<(Observation, Option<Self>)> {
        if raw.get("native_kind").is_none() {
            if matches!(requested, Some(Kind::Conditional(_) | Kind::Selection | Kind::ResultQuery | Kind::HomeQuery | Kind::SearchSubmit | Kind::ResultLink(_) | Kind::SearchVideo(_)))
                || requested.and_then(Kind::playback).is_some() {
                return None;
            }
            return parse_observation(raw, view).map(|o| (o, None));
        }
        let kind = match requested? {
            Kind::Resume if raw["native_kind"] == "reveal" => Kind::Reveal,
            k => k,
        };
        if raw.as_object()?.len() != 3 + usize::from(kind.position().is_some() || matches!(kind,Kind::ResultQuery | Kind::HomeQuery))
            || raw["native_kind"].as_str()? != kind.name() {
            return None;
        }
        let field = raw["native_ref"].as_str()?.to_owned();
        let obs = parse_observation(raw["observation"].clone(), view)?;
        if matches!(kind,Kind::ResultQuery | Kind::HomeQuery) {
            let required = if kind == Kind::HomeQuery { "home" } else { "results" };
            if raw["confirmed_source"] != required || obs.image.is_some() || obs.withheld.is_some()
                || !super::progress::Search::bound_query(&obs,&field) { return None; }
            return Some((obs,Some(Self {kind,field})));
        }
        if let Some(rank) = kind.position() {
            if !(1..=5).contains(&rank) || raw["confirmed_position"].as_u64()? != rank as u64
                || obs.image.is_some() || obs.withheld.is_some()
                || matches!(kind,Kind::SearchVideo(_)) && !super::progress::private_position(&obs,rank)
                || super::progress::scoped_row(&obs,rank)? != field { return None; }
            return Some((obs,Some(Self {kind,field})));
        }
        if kind == Kind::SearchSubmit {
            if obs.image.is_some() || obs.withheld.is_some()
                || !super::progress::Search::bound_submit(&obs,&field) { return None; }
            return Some((obs,Some(Self {kind,field})));
        }
        if let Some(pause) = kind.playback() {
            let button = super::progress::player_button(&obs, pause)?;
            if kind == Kind::Reveal && !button.label.starts_with("Play (") { return None; }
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
            || matches!(kind, Kind::Conditional(state) if !e.value.as_deref().is_some_and(|s|state.accepts(s)))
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
            (Kind::Pause | Kind::Resume | Kind::ResumeRevealed | Kind::SearchSubmit | Kind::ResultLink(_) | Kind::SearchVideo(_), Verb::Click { target }) => target == &self.field,
            (Kind::Newline, Verb::PressKey { keys }) => keys == "return",
            (Kind::Replace | Kind::Conditional(_) | Kind::ResultQuery | Kind::HomeQuery, Verb::ReplaceField { target, value }) => {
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

    /// Report only fixed categories. Helper messages and observed contents
    /// never enter the activity record.
    pub(super) fn validate_refresh(&self, capture: u64, baseline: (u64,u64), current: (u64,u64),
        response: Result<Value,RpcError>, view: u64, original: &Observation) -> Result<(), &'static str> {
        if capture != baseline.0 || baseline.0 != current.0 { return Err("capture_changed"); }
        // Only a completed read can authorize a later native recheck. An
        // explicit Return still requires an uninterrupted document read.
        if self.kind == Kind::Newline && baseline != current {
            return Err("repaint_during_read");
        }
        let raw = response.map_err(|e| match e {
            RpcError::Refused(_) => "refused",
            RpcError::Closed => "closed",
            RpcError::Timeout => "timeout",
        })?;
        self.matches(raw, view, original).then_some(()).ok_or("projection_changed")
    }

    fn matches(&self, raw: Value, view: u64, original: &Observation) -> bool {
        let Some((mut fresh, Some(proof))) = Self::read(raw, view, Some(self.kind)) else {
            return false;
        };
        fresh.view = original.view;
        if matches!(self.kind,Kind::ResultQuery | Kind::HomeQuery | Kind::SearchSubmit | Kind::ResultLink(_) | Kind::SearchVideo(_)) { fresh.scene = original.scene; }
        proof.kind == self.kind && proof.field == self.field && fresh == *original
    }

    pub(super) fn same_control(&self, before: &Observation, after: &Self, now: &Observation) -> bool {
        if self.kind != Kind::Reveal || after.kind != Kind::ResumeRevealed || self.field != after.field
            || before.elements.len() != 1 || now.elements.len() != 1 { return false; }
        let Some(key) = before.elements[0].label.strip_prefix("Play (").and_then(|s|s.strip_suffix(')')) else {
            return false;
        };
        let mut expected = before.clone();
        expected.view = now.view;
        expected.scene = now.scene;
        if now.elements[0].label == format!("Play keyboard shortcut {key}") {
            expected.elements[0].label = now.elements[0].label.clone();
        }
        expected == *now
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
        let no_value = draft.kind.playback().is_some() || matches!(draft.kind,Kind::Newline | Kind::SearchSubmit | Kind::ResultLink(_) | Kind::SearchVideo(_));
        if !draft.kind.rechecks_native_state() || no_value != literal.is_none() {
            return None;
        }
        Some(Self { view, draft, literal: literal.cloned() })
    }

    /// Count the exact remaining native steps before changing a field.
    /// A separate per-effect check remains necessary under the delivery lock.
    pub(super) fn remaining(&self, video_submit: Option<u64>) -> u32 {
        match self.draft.kind {
            Kind::HomeQuery => 3,
            Kind::SearchSubmit if video_submit == Some(self.view) => 2,
            _ => 1,
        }
    }

    pub(super) fn matches(&self, view: u64, verb: &Verb, value: Option<&str>) -> bool {
        view == self.view && self.draft.allows(verb) && self.literal.as_deref() == value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_scheduling_has_one_fixed_deadline_even_with_duplicate_notices() {
        use std::time::Duration;
        let poll = |now,ms| Kind::Newline.next_poll((1,1),(1,2),now,Duration::from_millis(ms));
        assert_eq!(poll((1,2),0),Some(Duration::from_millis(5)));
        assert_eq!(poll((1,2),109),Some(Duration::from_millis(1)));
        assert_eq!(poll((1,2),110),None);
        assert_eq!(poll((1,3),110),None);
        assert_eq!(poll((1,3),12),None);
        assert_eq!(poll((2,1),3),None);
        assert_eq!(Kind::Newline.next_poll((1,1),(1,1),(1,1),Duration::ZERO),None);
        assert_eq!(Kind::Newline.next_poll((1,1),(2,2),(2,2),Duration::ZERO),None);
        for kind in [Kind::Replace,Kind::Insert,Kind::Selection,Kind::Pause,Kind::Resume] {
            assert_eq!(kind.next_poll((1,1),(1,2),(1,2),Duration::ZERO),None);
        }
    }

    #[test]
    fn native_refresh_rejects_a_mid_read_repaint_and_logs_only_fixed_reasons() {
        use serde_json::json;
        let observation = |view| json!({"view":view,"scene":1,"app":"Editor","window_title":"Scratch",
            "image_size":[100,100],"image":null,"withheld":null,
            "elements":[{"ref":"e1","role":"AXTextArea","label":"","enabled":true,
                "frame":[1,9,5,5],"value":"prior","actions":[]}]});
        let original = parse_observation(observation(1),1).unwrap();
        let raw = json!({"observation":observation(2),"native_kind":"newline","native_ref":"e1"});
        let draft = Draft { kind:Kind::Newline,field:"e1".into() };
        let check = |current,response| draft.validate_refresh(7,(7,2),current,response,2,&original);
        assert_eq!(check((7,2),Ok(raw.clone())),Ok(()));
        assert_eq!(check((7,3),Ok(raw.clone())),Err("repaint_during_read"));
        assert_eq!(check((8,2),Ok(raw.clone())),Err("capture_changed"));
        assert_eq!(draft.validate_refresh(6,(7,2),(7,2),Ok(raw),2,&original),Err("capture_changed"));
        assert_eq!(check((7,2),Err(RpcError::Refused("PRIVATE".into()))),Err("refused"));
        assert_eq!(check((7,2),Err(RpcError::Timeout)),Err("timeout"));
        assert_eq!(check((7,2),Err(RpcError::Closed)),Err("closed"));
        assert_eq!(check((7,2),Ok(json!({"body":"PRIVATE"}))),Err("projection_changed"));
    }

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
