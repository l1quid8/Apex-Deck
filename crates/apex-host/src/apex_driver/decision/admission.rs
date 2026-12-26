//! The command supplies the next action. The planner may locate it,
//! but cannot choose an unrelated key, write a label as text, or turn
//! an unrecognized request into permission to click.
use super::{
    bare, click_names, fold_keys, handle, is_effect, is_step, named_fields, progress, spoken_key,
    submits, Direction, Element, HashMap, Observation, Proposal, Step, Verb,
};
use apex_core::computer_live::is_element_ref;

pub(super) enum Intent {
    Ordered(Step),
    Actions(Vec<Action>),
    Observe,
}

#[derive(Clone)]
pub(super) enum Action {
    Activate { label: Step, open: bool },
    Insert(String),
    Scroll { direction: Direction, name: String },
}

impl Intent {
    pub(super) fn read(text: &str, handles: &HashMap<String, String>, browser: bool) -> Self {
        let words: Vec<_> = fold_keys(text).split_whitespace().map(bare).collect();
        let words = match words.as_slice() {
            [first, rest @ ..] if first == "please" => rest,
            rest => rest,
        };
        let tokens: Vec<_> = words.iter().map(String::as_str).collect();
        match tokens.as_slice() {
            ["open", "a", "new", "tab"] | ["open", "new", "tab"] => {
                return if browser && handles.is_empty() {
                    Self::Ordered(Step::Key("cmd+t".into()))
                } else {
                    Self::Observe
                };
            }
            ["press" | "hit" | "tap" | "push", rest @ ..] => {
                let quoted = match rest {
                    [one] => handle(one, handles).map(|v| {
                        fold_keys(v)
                            .split_whitespace()
                            .map(bare)
                            .collect::<Vec<_>>()
                    }),
                    _ => None,
                };
                let keys = quoted.as_deref().unwrap_or(&words[1..]);
                if let Some(k) = spoken_key(keys).filter(|k| submits(k).is_none()) {
                    return Self::Ordered(Step::Key(k));
                }
            }
            _ => (),
        }
        // Only a complete, bounded sequence is eligible. A second
        // action must be read from a new view after a proven first effect.
        let single = |words: &[String]| Action::read(words, handles);
        if let Some(i) = words.iter().position(|w| w == "then") {
            let head = &words[..i];
            let head = match head {
                [rest @ .., last] if last == "and" => rest,
                _ => head,
            };
            return match (single(head), single(&words[i + 1..])) {
                (Some(first @ Action::Scroll { .. }), Some(second @ Action::Insert(_))) => {
                    Self::Actions(vec![first, second])
                }
                _ => Self::Observe,
            };
        }
        if let [body @ .., last] = words {
            if last == "twice" {
                return match single(body) {
                    Some(s @ Action::Scroll { .. }) => Self::Actions(vec![s.clone(), s]),
                    _ => Self::Observe,
                };
            }
        }
        match single(words) {
            Some(action) => Self::Actions(vec![action]),
            None => Self::Observe,
        }
    }

    pub(super) fn action(&self, index: usize) -> Option<&Action> {
        match self {
            Self::Actions(actions) => actions.get(index),
            _ => None,
        }
    }
}

impl Action {
    fn read(words: &[String], handles: &HashMap<String, String>) -> Option<Self> {
        let (verb, rest) = words.split_first()?;
        let tokens: Vec<_> = rest.iter().map(String::as_str).collect();
        let parts = tokens.as_slice();
        let strip_the = |name: &[&str]| name.strip_prefix(&["the"]).unwrap_or(name).join(" ");
        match verb.as_str() {
            "click" | "press" | "select" | "choose" | "pick" | "tap" | "hit" | "open" => {
                if matches!(parts, ["it" | "this" | "that"] | ["the", "other", "one"]) {
                    return None;
                }
                let label = Step::Click(click_names(rest, handles)?);
                Some(Self::Activate {
                    label,
                    open: verb == "open",
                })
            }
            "write" | "type" if handles.len() == 1 && handles.contains_key("v1") => {
                let ["v1", "in" | "into", place @ ..] = parts else {
                    return None;
                };
                let place = strip_the(place);
                (!place.is_empty()).then_some(Self::Insert(place))
            }
            "scroll" => {
                let (way, name) = match parts {
                    [way @ ("up" | "down"), name @ ..] | [name @ .., way @ ("up" | "down")] => {
                        (*way, name)
                    }
                    _ => return None,
                };
                let direction = if way == "down" {
                    Direction::Down
                } else {
                    Direction::Up
                };
                Some(Self::Scroll {
                    direction,
                    name: strip_the(name),
                })
            }
            _ => None,
        }
    }

    fn permits(&self, verb: &Verb, obs: &Observation) -> bool {
        match self {
            Self::Activate { label, open } => {
                let item = match verb {
                    Verb::Click { target } => super::find_element(obs, target),
                    Verb::ClickAt { at } if !open => at_element(obs, *at),
                    _ => None,
                };
                let Some(item) = item else { return false };
                // Opening a link needs the ref path's document and URL
                // proof. A pixel alone cannot establish its destination.
                if (*open && item.role != "AXLink")
                    || (item.role == "AXLink" && matches!(verb, Verb::ClickAt { .. }))
                {
                    return false;
                }
                let click = Verb::Click {
                    target: item.element_ref.clone(),
                };
                pressable(obs, item) && is_step(label, &click, obs)
            }
            Self::Insert(place) => {
                let fields = named_fields(&obs.elements, place);
                let [field] = fields.as_slice() else {
                    return false;
                };
                if !valid(obs, field) {
                    return false;
                }
                match verb {
                    Verb::TypeText {
                        target: Some(id),
                        value,
                    } => value == "v1" && id == &field.element_ref,
                    Verb::TypeTextAt { at, value } => {
                        value == "v1" && at_element(obs, *at) == Some(*field)
                    }
                    _ => false,
                }
            }
            Self::Scroll { direction, name } => {
                let mut items = obs.elements.iter().filter(|e| {
                    matches!(
                        e.role.as_str(),
                        "AXScrollArea" | "AXList" | "AXTable" | "AXOutline"
                    ) && (name.is_empty()
                        || e.label.eq_ignore_ascii_case(name)
                        || (name == "list" && e.role == "AXList"))
                });
                let Some(item) = items.next() else {
                    return false;
                };
                if items.next().is_some() || !valid(obs, item) {
                    return false;
                }
                match verb {
                    Verb::Scroll {
                        target,
                        direction: way,
                        steps: 1..=5,
                    } => target == &item.element_ref && way == direction,
                    Verb::ScrollAt {
                        at,
                        direction: way,
                        steps: 1..=5,
                    } => way == direction && at_element(obs, *at) == Some(item),
                    _ => false,
                }
            }
        }
    }
}

fn pressable(obs: &Observation, item: &Element) -> bool {
    valid(obs, item) && item.actions.iter().any(|action| action == "press")
}

fn valid(obs: &Observation, item: &Element) -> bool {
    item.enabled
        && is_element_ref(&item.element_ref)
        && item.frame[2] > 0
        && item.frame[3] > 0
        && obs
            .elements
            .iter()
            .filter(|e| e.element_ref == item.element_ref)
            .count()
            == 1
}

/// AX frames and the proposal share image pixels. A point in an overlap
/// cannot disambiguate controls, even if one has the expected label.
fn at_element(obs: &Observation, at: [u32; 2]) -> Option<&Element> {
    obs.image.as_ref()?;
    if at[0] >= obs.image_size[0] || at[1] >= obs.image_size[1] {
        return None;
    }
    let [x, y] = at.map(i64::from);
    let mut hit = obs.elements.iter().filter(|e| {
        let [left, top, w, h] = e.frame;
        left <= x && x < left.saturating_add(w) && top <= y && y < top.saturating_add(h)
    });
    let item = hit.next()?;
    hit.next().is_none().then_some(item)
}

/// Roles that only hold other controls: a point on one is a point on nothing.
const HOLDERS: &[&str] = &["AXScrollArea", "AXList", "AXTable", "AXOutline", "AXTabGroup", "AXMenu"];
const SCROLLS: &[&str] = &["AXScrollArea", "AXList", "AXTable", "AXOutline"];

/// Listed elements over a point, smallest first.
fn stack(obs: &Observation, at: [u32; 2]) -> Vec<&Element> {
    let [x, y] = at.map(i64::from);
    let mut hit: Vec<&Element> = obs.elements.iter().filter(|e| {
        let [left, top, w, h] = e.frame;
        w > 0 && h > 0 && left <= x && x < left.saturating_add(w) && top <= y && y < top.saturating_add(h)
    }).collect();
    hit.sort_by_key(|e| e.frame[2].saturating_mul(e.frame[3]));
    hit
}

/// The control a point lands on. The helper proves it is the very element under the pixel before it presses.
pub(super) fn innermost(obs: &Observation, at: [u32; 2]) -> Option<&Element> {
    stack(obs, at).into_iter().find(|e| !HOLDERS.contains(&e.role.as_str()))
}

/// The innermost area over a point that can scroll.
pub(super) fn scroller(obs: &Observation, at: [u32; 2]) -> Option<&Element> {
    stack(obs, at).into_iter().find(|e| SCROLLS.contains(&e.role.as_str()))
}

/// Every model effect, in either approval mode, passes here exactly once
/// before cue publication. A bound proposal borrows precisely what was
/// checked, preventing edits between admission and final dispatch.
pub(super) struct Bound<'a> {
    proposal: &'a Proposal,
    at_ref: Option<String>,
}

pub(super) enum Authority<'a> {
    Ordered(&'a Step),
    Field(&'a str),
    Selection(&'a progress::Selection),
    Search(&'a progress::Search),
    Latest,
    Cursor,
    General(&'a Action),
}

impl<'a> Bound<'a> {
    pub(super) fn check(p: &'a Proposal, obs: &Observation, source: Authority<'_>) -> Option<Self> {
        let verb = &p.verb;
        let matches = match source {
            Authority::Ordered(step) => {
                is_step(step, verb, obs)
                    && match verb {
                        Verb::Click { target } => super::find_element(obs, target)
                            .is_some_and(|item| pressable(obs, item)),
                        _ => true,
                    }
            }
            Authority::Field(id) => {
                matches!(verb,Verb::ReplaceField { target,value } if target==id && value=="v1")
            }
            Authority::Selection(step) => step.permits(verb),
            Authority::Search(step) => step.permits(verb),
            Authority::Latest => progress::scroll_step(verb, obs),
            Authority::Cursor => matches!(verb,Verb::TypeText { target:None,value } if value=="v1"),
            Authority::General(intent) => intent.permits(verb, obs),
        };
        if p.view != obs.view || !is_effect(verb) || !matches {
            return None;
        }
        // Action::permits has independently matched the requested name
        // and role to this unique hit. Carry its identity to the helper.
        let at_ref = match super::at_of(verb) {
            Some(at) => Some(at_element(obs, at)?.element_ref.clone()),
            None => None,
        };
        Some(Self {
            proposal: p,
            at_ref,
        })
    }

    /// A planned step (`planned`): one the request's words don't name, already judged by what it does. Its target must
    /// still be exactly one live listed element, and a pixel carries the element it was judged as.
    pub(super) fn planned(p: &'a Proposal, obs: &Observation) -> Option<Self> {
        let target = match &p.verb {
            Verb::Click { target } | Verb::OpenItem { target } | Verb::Scroll { target, .. } | Verb::ReplaceField { target, .. } => Some(target.clone()),
            Verb::TypeText { target, .. } => target.clone(),
            Verb::ClickAt { at } => Some(innermost(obs, *at)?.element_ref.clone()),
            Verb::PressKey { .. } => None,
            _ => return None,
        };
        if p.view != obs.view { return None }
        if let Some(id) = &target {
            if !super::find_element(obs, id).is_some_and(|item| valid(obs, item)) { return None }
        }
        Some(Self { proposal: p, at_ref: super::at_of(&p.verb).and(target) })
    }

    pub(super) fn wire(self) -> Option<(serde_json::Value, &'a Verb)> {
        let mut wire = super::act_json(self.proposal)?;
        // Host-only extension inside the strictly decoded wire proposal.
        // An old helper rejects this extra key instead of ignoring it.
        if let Some(reference) = self.at_ref {
            wire["at_ref"] = serde_json::Value::String(reference);
        }
        Some((wire, &self.proposal.verb))
    }
}
