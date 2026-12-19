//! A single explicit search is one checked edit, one checked click and, if
//! requested, a separate result selection. Only use refs from the current view.
use super::{find_element, is_text_box, Goal, Observation, Verb};
use apex_core::computer_live::{is_element_ref, Element};

pub(super) fn draft_goal(goal: String, direct: Option<&str>, cursor_only: bool) -> String {
    if let Some(target) = direct.filter(|r| is_element_ref(r)) {
        format!("{goal}. One step only: use replace_field with ref {target} and value v1. No click or submit.")
    } else if cursor_only {
        "Type v1 at the current cursor using type_text with value v1. Omit ref and at. Do not click, replace or submit."
            .into()
    } else {
        goal
    }
}

fn search_box(e: &Element) -> bool {
    e.role == "AXSearchField" || (is_text_box(e) && e.label.eq_ignore_ascii_case("search"))
}

fn search_button(e: &Element) -> bool {
    e.role == "AXButton" && e.label.eq_ignore_ascii_case("search")
}

fn unique(obs: &Observation, matches: fn(&Element) -> bool) -> Option<&Element> {
    let mut candidates = obs.elements.iter().filter(|e| matches(e));
    let e = candidates.next()?;
    (candidates.next().is_none() && is_element_ref(&e.element_ref)
        && obs.elements.iter().filter(|other| other.element_ref == e.element_ref).count() == 1).then_some(e)
}

/// Only a single query with a named search control. Leave site qualifiers,
/// multiple values and unrelated instructions with the general planner.
pub(super) fn search_tail(goal: &Goal) -> Option<&str> {
    if goal.field.is_some()
        || goal.then.is_some()
        || goal.handles.len() != 1
        || goal.handles.get("v1")?.trim().is_empty()
    {
        return None;
    }
    let lower = goal.text.to_ascii_lowercase();
    let request = lower.strip_suffix('.').unwrap_or(&lower);
    if matches!(request, "search for v1" | "change the search to v1") {
        return Some("");
    }
    for join in ["search for v1 and ", "search for v1, then "] {
        if let Some(after) = request.strip_prefix(join) {
            let words: Vec<_> = after.split_whitespace().collect();
            if matches!(words.as_slice(), ["play" | "select" | "open" | "click", "the",
                "first" | "second" | "third" | "fourth" | "fifth" | "last",
                "result" | "video" | "link" | "item" | "match" | "song"]) {
                return goal.text.get(join.len()..);
            }
        }
    }
    None
}

#[derive(PartialEq)]
pub(super) struct Form {
    app: String,
    window: String,
    role: String,
    label: String,
    origin: [i64; 2],
    button_frame: [i64; 4],
}

impl Form {
    fn read(obs: &Observation, field: &Element, button: &Element) -> Self {
        Self {
            app: obs.app.clone(),
            window: obs.window_title.clone(),
            role: field.role.clone(),
            label: field.label.clone(),
            // Editing can reveal a clear button that changes the field width.
            origin: [field.frame[0], field.frame[1]],
            button_frame: button.frame,
        }
    }
}

pub(super) enum Search {
    Edit {
        field: String,
        form: Form,
        tail: String,
    },
    Submit {
        button: String,
        tail: String,
    },
}

impl Search {
    pub(super) fn start(tail: String, obs: &Observation) -> Result<Option<Self>, ()> {
        // No named controls at all: keep the general planner (e.g. open a browser first).
        if !obs.elements.iter().any(|e| search_box(e) || search_button(e)) {
            return Ok(None);
        }
        let field = unique(obs, search_box).filter(|e| e.enabled).ok_or(())?;
        // The empty form's button can be disabled until the first edit.
        let button = unique(obs, search_button).ok_or(())?;
        Ok(Some(Self::Edit {
            field: field.element_ref.clone(),
            form: Form::read(obs, field, button),
            tail,
        }))
    }

    pub(super) fn after_edit(goal: &Goal, obs: &Observation, form: &Form, tail: &str) -> Option<Self> {
        let field = unique(obs, search_box).filter(|e| e.enabled)?;
        let button = unique(obs, search_button).filter(|e| e.enabled)?;
        if Form::read(obs, field, button) != *form || field.value.as_ref()? != goal.handles.get("v1")? {
            return None;
        }
        Some(Self::Submit {
            button: button.element_ref.clone(),
            tail: tail.into(),
        })
    }

    pub(super) fn permits(&self, verb: &Verb) -> bool {
        match (self, verb) {
            (_, Verb::Ask { .. } | Verb::Stop { .. } | Verb::Wait { .. }) => true,
            (Self::Edit { field, .. }, Verb::ReplaceField { target, value }) => field == target && value == "v1",
            (Self::Submit { button, .. }, Verb::Click { target }) => button == target,
            _ => false,
        }
    }
}

fn result_item(e: &Element) -> bool {
    matches!(e.role.as_str(), "AXLink" | "AXRow" | "AXCell" | "AXListItem") && !e.label.trim().is_empty()
}

pub(super) fn result_labels(obs: &Observation) -> Vec<String> {
    obs.elements.iter().filter(|e| result_item(e)).map(|e| e.label.clone()).collect()
}

/// Do not click an item from the pre-submit view when the old list is still on screen.
pub(super) fn result_action(obs: &Observation, old: &[String], verb: &Verb) -> bool {
    match verb {
        Verb::Click { target } => find_element(obs, target).is_some_and(|e| result_item(e) && !old.contains(&e.label)),
        Verb::Ask { .. }
        | Verb::Stop { .. }
        | Verb::Wait { .. }
        | Verb::Scroll { .. } => true,
        _ => false,
    }
}
