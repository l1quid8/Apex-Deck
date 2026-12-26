//! A step is chosen on one look and performed on a later one. This re-aims it at the later look only when its
//! target is provably the same control; whenever that is in doubt the answer is `None` and the planner looks again.
use super::admission::{innermost, scroller};
use super::{Element, Observation, Verb};
use apex_core::computer_live::{is_element_ref, Target};

/// Frames may settle by this many image pixels between looks.
const SLACK: i64 = 2;
const TEXT_BOXES: &[&str] = &["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"];

/// Same app and window title, with no sheet or dialog that wasn't there before.
pub(super) fn same_place(old: &Observation, new: &Observation) -> bool {
    let modal = |e: &&Element| e.role.contains("Sheet") || e.role.contains("Dialog");
    let count = |obs: &Observation, x: &Element| {
        obs.elements.iter().filter(|e| e.role == x.role && e.label == x.label).count()
    };
    old.app == new.app
        && old.window_title == new.window_title
        && new.elements.iter().filter(modal).all(|e| count(new, e) <= count(old, e))
}

/// The keyboard is in the same place on both looks, or neither says where. A box is known by its name, and by where it is
/// when another has the same one.
pub(super) fn same_hands(old: &Observation, new: &Observation) -> bool {
    match (super::risk::focused(old), super::risk::focused(new)) {
        (Some(a), Some(b)) => a.role == b.role && a.label == b.label
            && (near(a, b) || new.elements.iter().filter(|e| e.role == b.role && e.label == b.label).count() == 1 && !a.label.trim().is_empty()
                || a.frame[0].abs_diff(b.frame[0]) <= SLACK as u64 && a.frame[1].abs_diff(b.frame[1]) <= SLACK as u64),
        (None, None) => true,
        _ => false,
    }
}

/// The chosen step as it applies to `new`, or `None` when it must not be performed as chosen.
/// `still`: the window has not repainted between the looks.
pub(super) fn carry(verb: &Verb, old: &Observation, new: &Observation, still: bool) -> Option<Verb> {
    let mut out = verb.clone();
    match &mut out {
        // Scrolling the area at the same spot is the same step, whatever has moved inside it.
        Verb::Scroll { target, .. } => *target = find(target, old, new, Inside::Any)?.element_ref.clone(),
        Verb::Click { target } | Verb::OpenItem { target } => {
            let found = find(target, old, new, Inside::Same(still))?;
            if !still && !speaks_for_same(old, listed(old, target)?, new, found) {
                return None;
            }
            *target = found.element_ref.clone();
        }
        Verb::Inspect { target: Target::Ref(target) }
        | Verb::Point { target: Target::Ref(target) }
        | Verb::Wait { target: Some(target), .. } => *target = find(target, old, new, Inside::Same(still))?.element_ref.clone(),
        Verb::ReplaceField { target, .. }
        | Verb::TypeText { target: Some(target), .. }
        | Verb::TypeWords { target: Some(target), .. } => {
            let found = find(target, old, new, Inside::Same(still))?;
            if listed(old, target)?.value != found.value {
                return None;
            }
            *target = found.element_ref.clone();
        }
        Verb::ClickAt { at } => {
            let (was, now) = under(innermost, *at, old, new, Inside::Same(still))?;
            if !still && !speaks_for_same(old, was, new, now) {
                return None;
            }
        }
        Verb::Inspect { target: Target::At(at) } | Verb::Point { target: Target::At(at) } => {
            under(innermost, *at, old, new, Inside::Same(still))?;
        }
        Verb::ScrollAt { at, .. } => {
            under(scroller, *at, old, new, Inside::Any)?;
        }
        Verb::TypeTextAt { at, .. } => {
            let (was, now) = under(innermost, *at, old, new, Inside::Same(still))?;
            if !TEXT_BOXES.contains(&now.role.as_str()) || was.value != now.value {
                return None;
            }
        }
        // No target: only the place can be checked.
        Verb::PressKey { .. }
        | Verb::NewLine
        | Verb::TypeText { target: None, .. }
        | Verb::TypeWords { target: None, .. }
        | Verb::Inspect { target: Target::Crop(_) }
        | Verb::Point { target: Target::Crop(_) } => {
            if !same_place(old, new) {
                return None;
            }
        }
        // These name no control on the screen.
        Verb::OpenApp { .. }
        | Verb::SwitchWindow { .. }
        | Verb::AskPerson { .. }
        | Verb::NotFound { .. }
        | Verb::Wait { target: None, .. }
        | Verb::Ask { .. }
        | Verb::Finish { .. }
        | Verb::Stop { .. } => {}
    }
    Some(out)
}

/// The one element with this ref, if the ref is well formed and not repeated.
fn listed<'a>(obs: &'a Observation, id: &str) -> Option<&'a Element> {
    let mut hit = obs.elements.iter().filter(|e| e.element_ref == id);
    let item = hit.next()?;
    (hit.next().is_none() && is_element_ref(id)).then_some(item)
}

fn near(a: &Element, b: &Element) -> bool {
    a.frame.iter().zip(b.frame).all(|(x, y)| x.abs_diff(y) <= SLACK as u64)
}

/// A label says which control it is; without one only a text box is known by where it sits.
fn nameable(e: &Element) -> bool {
    !e.label.trim().is_empty() || TEXT_BOXES.contains(&e.role.as_str())
}

fn usable(e: &Element) -> bool {
    e.enabled && e.frame[2] > 0 && e.frame[3] > 0
}

/// What a control without a name must show inside to count as the same one.
#[derive(Clone, Copy)]
enum Inside {
    /// Anything: only the place matters.
    Any,
    /// The same readable content. With nothing to read, only a window that didn't repaint (`true`) proves it.
    Same(bool),
}

type Content<'a> = (&'a str, &'a str, Option<&'a str>);

impl Inside {
    fn holds(self, was: &[Content], now: &[Content]) -> bool {
        match self {
            Inside::Any => true,
            Inside::Same(still) => {
                let readable = |(_, label, value): &Content| !label.trim().is_empty() || value.is_some_and(|v| !v.trim().is_empty());
                was == now && (still || was.iter().any(readable))
            }
        }
    }
}

/// What can be read inside an element. A control or row with no name of its own is known by this and its place, so a list
/// that moved up by one row is not taken for the same row.
fn inside<'a>(obs: &'a Observation, e: &Element) -> Vec<Content<'a>> {
    let [left, top, w, h] = e.frame;
    obs.elements
        .iter()
        .filter(|x| {
            let [x0, y0, xw, xh] = x.frame;
            let (cx, cy) = (x0.saturating_add(xw / 2), y0.saturating_add(xh / 2));
            x.element_ref != e.element_ref
                && left <= cx && cx < left.saturating_add(w) && top <= cy && cy < top.saturating_add(h)
        })
        .map(|x| (x.role.as_str(), x.label.as_str(), x.value.as_deref()))
        .collect()
}

/// What an element says: its name, or else what it holds.
pub(super) fn says(e: &Element) -> &str {
    if e.label.trim().is_empty() { e.value.as_deref().unwrap_or("").trim() } else { e.label.trim() }
}

/// The words in a row that has no name of its own, as a list shows it; for a cell, those in the whole row, which is what a
/// press picks. A picture's name comes last: it is often of no use.
pub(super) fn row_words<'a>(obs: &'a Observation, e: &Element) -> Vec<&'a str> {
    if !e.label.trim().is_empty() || !matches!(e.role.as_str(), "AXRow" | "AXCell" | "AXOutlineRow") { return vec![] }
    let middle = [e.frame[0].saturating_add(e.frame[2] / 2), e.frame[1].saturating_add(e.frame[3] / 2)];
    let whole = obs.elements.iter().filter(|x| e.role == "AXCell" && matches!(x.role.as_str(), "AXRow" | "AXOutlineRow") && {
        let [x0, y0, xw, xh] = x.frame;
        x0 <= middle[0] && middle[0] < x0.saturating_add(xw) && y0 <= middle[1] && middle[1] < y0.saturating_add(xh)
    }).min_by_key(|x| x.frame[2].saturating_mul(x.frame[3]));
    let row = whole.unwrap_or(e);
    let [left, top, w, h] = row.frame;
    let mut within: Vec<&Element> = obs.elements.iter().filter(|x| {
        let [x0, y0, xw, xh] = x.frame;
        let (cx, cy) = (x0.saturating_add(xw / 2), y0.saturating_add(xh / 2));
        x.element_ref != row.element_ref && xw <= w && xh <= h
            && left <= cx && cx < left.saturating_add(w) && top <= cy && cy < top.saturating_add(h)
    }).collect();
    within.sort_by_key(|x| x.role == "AXImage");
    whole.iter().chain(&within).flat_map(|x| [Some(x.label.trim()), x.value.as_deref().map(str::trim)]).flatten()
        .filter(|s| s.chars().any(char::is_alphabetic)).collect()
}

/// What an item is called: its own words, or else the first ones in the row it sits in.
pub(super) fn called<'a>(obs: &'a Observation, e: &'a Element) -> &'a str {
    if !says(e).is_empty() { return says(e) }
    if let Some(first) = row_words(obs, e).first() { return first }
    let (cx, cy) = (e.frame[0].saturating_add(e.frame[2] / 2), e.frame[1].saturating_add(e.frame[3] / 2));
    obs.elements.iter().filter(|x| matches!(x.role.as_str(), "AXRow" | "AXCell" | "AXOutlineRow") && {
        let [x0, y0, w, h] = x.frame;
        x0 <= cx && cx < x0.saturating_add(w) && y0 <= cy && cy < y0.saturating_add(h)
    }).min_by_key(|x| x.frame[2].saturating_mul(x.frame[3]))
        .and_then(|row| Some(says(row)).filter(|s| !s.is_empty()).or_else(|| row_words(obs, row).first().copied())).unwrap_or("")
}

/// The element `id` named in `old`, as it appears in `new`. A lone match may have moved; where either look holds
/// several alike, or it has no name, only the one still in the old frame will do. `rule`: what must be true of a nameless one besides.
fn find<'a>(id: &str, old: &Observation, new: &'a Observation, rule: Inside) -> Option<&'a Element> {
    if !same_place(old, new) {
        return None;
    }
    let was = listed(old, id)?;
    let alike = |e: &&Element| e.role == was.role && e.label == was.label;
    let all: Vec<&Element> = new.elements.iter().filter(alike).collect();
    let lone = !was.label.trim().is_empty() && all.len() == 1 && old.elements.iter().filter(alike).count() == 1;
    let found = if lone {
        all[0]
    } else {
        let mut here = all.into_iter().filter(|e| near(was, e));
        let first = here.next()?;
        if here.next().is_some() {
            return None;
        }
        first
    };
    let known = nameable(was) || rule.holds(&inside(old, was), &inside(new, found));
    (known && usable(found) && listed(new, &found.element_ref).is_some()).then_some(found)
}

/// Controls that are the thing they name. Any other acts on something written around it.
const ITEMS: &[&str] = &["AXRow", "AXCell", "AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXMenuItem", "AXMenuBarItem"];
/// Controls whose reading moves by itself while something plays or loads. They name nothing.
const GAUGES: &[&str] = &["AXSlider", "AXProgressIndicator", "AXBusyIndicator", "AXLevelIndicator", "AXScrollBar", "AXValueIndicator"];

/// Controls that name what they do, and seldom what a control beside them acts on.
const BUTTONS: &[&str] = &["AXButton", "AXLink", "AXPopUpButton", "AXMenuButton", "AXCheckBox", "AXRadioButton", "AXSwitch"];

/// The words that say what a control acts on, when it isn't that thing itself: those in its row, the nearest lines above
/// and below it, and the heading it stands under. With nothing but other buttons that near, whatever it acts on is named somewhere else, so every
/// word in the window is one. A counter or a clock says nothing, so only words with a letter in them count.
pub(super) fn around<'a>(obs: &'a Observation, e: &Element) -> Vec<&'a Element> {
    if e.sidebar || ITEMS.contains(&e.role.as_str()) {
        return vec![];
    }
    let [left, top, w, h] = e.frame;
    let (right, bottom) = (left.saturating_add(w), top.saturating_add(h));
    let ends = |x: &Element| (x.frame[0].saturating_add(x.frame[2]), x.frame[1].saturating_add(x.frame[3]));
    let worded = |s: &str| s.chars().any(char::is_alphabetic);
    let words: Vec<&Element> = obs.elements.iter()
        .filter(|x| x.element_ref != e.element_ref && !x.sidebar && !GAUGES.contains(&x.role.as_str()) && (worded(&x.label) || x.value.as_deref().is_some_and(worded)))
        .collect();
    let over = |x: &Element| x.frame[0] < right && left < ends(x).0;
    let above = words.iter().filter(|x| over(x) && ends(x).1 <= top).map(|x| ends(x).1).max();
    let below = words.iter().filter(|x| over(x) && x.frame[1] >= bottom).map(|x| x.frame[1]).min();
    let heading = words.iter().filter(|x| x.role == "AXHeading" && ends(x).1 <= bottom).map(|x| ends(x).1).max();
    // A title and the badge or second line next to it rarely end at the very same pixel.
    let near: Vec<&Element> = words.iter().copied()
        .filter(|x| {
            let (x_top, x_bottom) = (x.frame[1], ends(x).1);
            (x_top < bottom && top < x_bottom) || x.role == "AXHeading" && Some(x_bottom) == heading
                || over(x) && (above.is_some_and(|a| x_bottom <= top && x_bottom >= a - 2 * h) || below.is_some_and(|b| x_top >= bottom && x_top <= b + h))
        })
        .collect();
    let names = |x: &&Element| !BUTTONS.contains(&x.role.as_str()) && x.frame[1] <= bottom + h && ends(x).1 >= top - h;
    if near.iter().any(names) { near } else { words }
}

/// Nothing the control's words were read with has gone. More may have come.
fn speaks_for_same(old: &Observation, was: &Element, new: &Observation, now: &Element) -> bool {
    let words = |x: &&Element| (x.role.clone(), x.label.clone(), x.value.clone());
    let there: Vec<_> = around(new, now).iter().map(words).collect();
    around(old, was).iter().map(words).all(|x| there.contains(&x))
}

type Hit = for<'a> fn(&'a Observation, [u32; 2]) -> Option<&'a Element>;

/// What a pixel lands on in both looks, when it is the same control in the same frame.
fn under<'a>(
    hit: Hit,
    at: [u32; 2],
    old: &'a Observation,
    new: &'a Observation,
    rule: Inside,
) -> Option<(&'a Element, &'a Element)> {
    if !same_place(old, new) {
        return None;
    }
    let (was, now) = (hit(old, at)?, hit(new, at)?);
    // Two elements of one size over the pixel leave "innermost" to list order.
    let [x, y] = at.map(i64::from);
    let area = |e: &Element| e.frame[2].saturating_mul(e.frame[3]);
    let rivals = new.elements.iter().filter(|e| {
        let [left, top, w, h] = e.frame;
        area(e) == area(now) && left <= x && x < left.saturating_add(w) && top <= y && y < top.saturating_add(h)
    });
    let known = nameable(was) || rule.holds(&inside(old, was), &inside(new, now));
    let same = known && was.role == now.role && was.label == now.label && near(was, now);
    (same && usable(now) && rivals.count() == 1 && listed(new, &now.element_ref).is_some()).then_some((was, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As after a repaint, the stricter case.
    fn carry(verb: &Verb, old: &Observation, new: &Observation) -> Option<Verb> { super::carry(verb, old, new, false) }

    fn el(id: &str, role: &str, label: &str, frame: [i64; 4]) -> Element {
        Element {
            element_ref: id.into(),
            role: role.into(),
            label: label.into(),
            enabled: true,
            frame,
            value: None,
            actions: vec!["press".into()],
            sidebar: false, focused: false, selected: false, caret: None, lines: false,
        }
    }

    fn obs(elements: Vec<Element>) -> Observation {
        Observation {
            view: 1,
            scene: 1,
            app: "Finder".into(),
            window_title: "Docs".into(),
            image_size: [800, 600],
            elements,
            image: None,
            withheld: None,
        }
    }

    fn save(id: &str, x: i64) -> Element {
        el(id, "AXButton", "Save", [x, 10, 40, 20])
    }

    fn click(id: &str) -> Verb {
        Verb::Click { target: id.into() }
    }

    /// Independent review, 2026-12-22: a player went on to its next title while the model was choosing its one Play button.
    #[test]
    fn a_button_is_the_same_only_while_what_it_acts_on_is() {
        let page = |title: &str, clock: &str| obs(vec![el("e1", "AXStaticText", "Library", [10, 10, 80, 10]), el("e2", "AXStaticText", title, [10, 40, 80, 10]),
            el("e3", "AXButton", "Play", [10, 60, 40, 20]), el("e4", "AXStaticText", clock, [60, 60, 30, 10])]);
        let (old, step) = (page("First song", "0:31"), click("e3"));
        assert_eq!(around(&old, &old.elements[2]).iter().map(|e| e.element_ref.as_str()).collect::<Vec<_>>(), ["e1", "e2"], "the lines above, not the clock");
        assert_eq!(carry(&step, &old, &page("First song", "0:32")), Some(step.clone()));
        assert_eq!(carry(&step, &old, &page("Second song", "0:00")), None);
        assert_eq!(super::super::carry::carry(&step, &old, &page("Second song", "0:31"), true), Some(step));
        // The same for a spot in the picture, and with the title under the button beside a badge. A gauge names nothing.
        assert_eq!(carry(&Verb::ClickAt { at: [20, 70] }, &old, &page("Second song", "0:31")), None);
        let under = |title: &str, seek: &str| {
            let mut seek_bar = el("e4", "AXSlider", "Seek", [60, 10, 90, 20]);
            seek_bar.value = Some(seek.into());
            obs(vec![el("e1", "AXButton", "Pause", [10, 10, 40, 20]), el("e2", "AXStaticText", "HD", [10, 34, 20, 10]), el("e3", "AXStaticText", title, [32, 36, 80, 10]), seek_bar])
        };
        assert_eq!(carry(&click("e1"), &under("First film", "1 minute"), &under("First film", "2 minutes")), Some(click("e1")));
        assert_eq!(carry(&click("e1"), &under("First film", "1 minute"), &under("Second film", "1 minute")), None);
        // The title is at the other end of the pane: neither the button next to it nor a word far above it says what it plays.
        let hero = |title: &str| obs(vec![el("e1", "AXStaticText", title, [20, 20, 120, 20]), el("e2", "AXButton", "Play", [400, 80, 90, 30]),
            el("e3", "AXLink", "Trailer", [500, 80, 90, 30]), el("e4", "AXStaticText", "Account", [410, 0, 60, 15])]);
        assert_eq!(carry(&click("e2"), &hero("First film"), &hero("First film")), Some(click("e2")));
        assert_eq!(carry(&click("e2"), &hero("First film"), &hero("Second film")), None);
        // Words beside it that say nothing about it don't hide the heading it stands under.
        let show = |title: &str| obs(vec![el("e1", "AXHeading", title, [20, 20, 120, 20]), el("e2", "AXButton", "Play", [400, 80, 90, 30]),
            el("e3", "AXStaticText", "New episode", [500, 80, 90, 30])]);
        assert_eq!(carry(&click("e2"), &show("First film"), &show("First film")), Some(click("e2")));
        assert_eq!(carry(&click("e2"), &show("First film"), &show("Second film")), None);
        // A thing chosen by its own name is known by that name.
        let row = |title: &str| obs(vec![el("e1", "AXStaticText", title, [10, 10, 80, 10]), el("e2", "AXRow", "Report.pdf", [10, 30, 80, 10])]);
        assert_eq!(carry(&click("e2"), &row("12 items"), &row("13 items")), Some(click("e2")));
    }

    #[test]
    fn a_moved_element_is_followed_to_its_new_ref() {
        let (old, new) = (obs(vec![save("e1", 10)]), obs(vec![save("e7", 300)]));
        assert_eq!(carry(&click("e1"), &old, &new), Some(click("e7")));
    }

    #[test]
    fn renamed_disabled_gone_and_unknown_are_refused() {
        let old = obs(vec![save("e1", 10)]);
        let mut renamed = obs(vec![save("e1", 10)]);
        renamed.elements[0].label = "Delete".into();
        let mut disabled = obs(vec![save("e1", 10)]);
        disabled.elements[0].enabled = false;
        for new in [renamed, disabled, obs(vec![])] {
            assert_eq!(carry(&click("e1"), &old, &new), None);
        }
        assert_eq!(carry(&click("e9"), &old, &old), None);
    }

    #[test]
    fn duplicates_are_told_apart_only_by_the_old_frame() {
        let old = obs(vec![save("e1", 10)]);
        let two = obs(vec![save("e2", 200), save("e3", 11)]);
        assert_eq!(carry(&click("e1"), &old, &two), Some(click("e3")));
        let neither = obs(vec![save("e2", 200), save("e3", 300)]);
        assert_eq!(carry(&click("e1"), &old, &neither), None);
        let both = obs(vec![save("e2", 9), save("e3", 11)]);
        assert_eq!(carry(&click("e1"), &old, &both), None);
        // One of two alike vanished: the survivor elsewhere may be the other one.
        let was = obs(vec![save("e1", 10), save("e2", 200)]);
        assert_eq!(carry(&click("e1"), &was, &obs(vec![save("e2", 200)])), None);
    }

    #[test]
    fn a_nameless_control_is_known_by_its_place_and_what_is_in_it() {
        let at = |role: &str, y: i64| obs(vec![el("e1", role, "", [10, y, 90, 20])]);
        for role in ["AXButton", "AXTextField", "AXRow"] {
            assert_eq!(super::carry(&click("e1"), &at(role, 10), &at(role, 10), true), Some(click("e1")), "{role}");
            // Nothing to read on it, and the window repainted: it may be another icon or row by now.
            assert_eq!(carry(&click("e1"), &at(role, 10), &at(role, 10)).is_some(), role == "AXTextField", "{role}");
            assert_eq!(carry(&click("e1"), &at(role, 10), &at(role, 90)), None, "{role} moved");
        }
        // The list moved up by one: the same place holds another row now.
        let row = |name: &str| obs(vec![el("e1", "AXRow", "", [10, 10, 200, 20]), el("e2", "AXStaticText", name, [14, 12, 80, 16])]);
        assert_eq!(carry(&click("e1"), &row("Draft"), &row("Draft")), Some(click("e1")));
        assert_eq!(carry(&click("e1"), &row("Draft"), &row("Invoice")), None);
        assert_eq!(carry(&Verb::ClickAt { at: [150, 20] }, &row("Draft"), &row("Invoice")), None);
        // Scrolling a list is the same step while its content changes.
        let list = |name: &str| obs(vec![el("e1", "AXScrollArea", "", [0, 0, 400, 300]), el("e2", "AXStaticText", name, [14, 12, 80, 16])]);
        let scroll = Verb::Scroll { target: "e1".into(), direction: apex_core::computer_live::Direction::Down, steps: 3 };
        assert_eq!(carry(&scroll, &list("Draft"), &list("Invoice")), Some(scroll.clone()));
    }

    #[test]
    fn another_title_app_or_new_sheet_is_another_place() {
        let old = obs(vec![save("e1", 10)]);
        let mut titled = old.clone();
        titled.window_title = "Other".into();
        let mut app = old.clone();
        app.app = "Mail".into();
        let mut sheet = old.clone();
        sheet.elements.push(el("e2", "AXSheet", "", [0, 0, 400, 300]));
        let key = Verb::PressKey { keys: "return".into() };
        for new in [titled, app, sheet.clone()] {
            assert!(!same_place(&old, &new));
            assert_eq!(carry(&click("e1"), &old, &new), None);
            assert_eq!(carry(&key, &old, &new), None);
        }
        assert!(same_place(&sheet, &sheet));
        assert_eq!(carry(&key, &old, &old), Some(key.clone()));
    }

    #[test]
    fn a_changed_text_box_is_not_typed_into() {
        let old = obs(vec![el("e1", "AXTextField", "Name", [10, 10, 90, 20])]);
        let mut new = old.clone();
        new.elements[0].value = Some("mine".into());
        let replace = Verb::ReplaceField { target: "e1".into(), value: "v1".into() };
        let at = Verb::TypeTextAt { at: [20, 20], value: "v1".into() };
        assert_eq!(carry(&replace, &old, &old), Some(replace.clone()));
        assert_eq!(carry(&replace, &old, &new), None);
        assert_eq!(carry(&at, &old, &old), Some(at.clone()));
        assert_eq!(carry(&at, &old, &new), None);
    }

    #[test]
    fn a_pixel_must_land_on_the_same_control() {
        let old = obs(vec![save("e1", 10)]);
        let at = Verb::ClickAt { at: [20, 20] };
        assert_eq!(carry(&at, &old, &obs(vec![save("e5", 11)])), Some(at.clone()));
        assert_eq!(carry(&at, &old, &obs(vec![save("e1", 300)])), None);
        let other = obs(vec![save("e1", 10), el("e2", "AXButton", "Delete", [15, 15, 10, 10])]);
        assert_eq!(carry(&at, &old, &other), None);
        let tie = obs(vec![save("e1", 10), el("e2", "AXButton", "Delete", [10, 10, 40, 20])]);
        assert_eq!(carry(&at, &old, &tie), None);
    }

    #[test]
    fn a_step_that_names_no_control_is_unchanged() {
        let verb = Verb::SwitchWindow { window: "w3".into() };
        let mut new = obs(vec![]);
        new.app = "Mail".into();
        assert_eq!(carry(&verb, &obs(vec![]), &new), Some(verb.clone()));
    }
}
