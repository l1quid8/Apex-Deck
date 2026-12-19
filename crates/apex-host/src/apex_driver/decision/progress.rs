//! Bind explicit actions to the current view. Reacquire refs after every effect.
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

/// Scrolling a conversation cannot authorize typing, submitting or changing rooms.
pub(super) fn latest_message(goal: &Goal) -> bool {
    if goal.field.is_some() || goal.then.is_some() || !goal.handles.is_empty() { return false; }
    let text = goal.text.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(text.split_whitespace().collect::<Vec<_>>().as_slice(),
        ["scroll", "to", "the", "latest" | "newest" | "last", "message"])
}

pub(super) fn scroll_step(proposal: &super::Proposal, obs: &Observation) -> bool {
    if let Verb::Scroll { target, .. } = &proposal.verb {
        // The helper wheels at the centre of the ref. A room title or a
        // button above the transcript can send the wheel to a different pane.
        // Recheck the current view even when the ref number hasn't changed.
        let mut items = obs.elements.iter().filter(|e| &e.element_ref == target);
        let Some(item) = items.next() else { return false };
        if items.next().is_some() || !is_element_ref(target) || !item.enabled
            || !matches!(item.role.as_str(), "AXScrollArea" | "AXList" | "AXTable" | "AXOutline") {
            return false;
        }
    }
    // The same wire verb covers both element and pixel scrolling.
    matches!(proposal.verb, Verb::Ask { .. } | Verb::Stop { .. } | Verb::Finish { .. } | Verb::Wait { .. })
        || super::act_json(proposal).is_some_and(|p| p["verb"] == "scroll" && p["direction"] == "down"
            && matches!(p["steps"].as_u64(), Some(1..=5)))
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

/// Narrow one-action requests. The planner still decides and the helper still
/// revalidates the click. Never put a quoted name or screen text in instructions.
pub(super) enum Selection {
    Back,
    Playback { target: String, pause: bool },
    Switch { target: String, name: String },
    Play { target: String },
    Draft { target: String, value: String },
    Ordinal { position: usize },
}

fn same_name(a: &str, b: &str) -> bool {
    a.split_whitespace().map(str::to_lowercase).eq(b.split_whitespace().map(str::to_lowercase))
}

fn action(e: &Element) -> bool {
    matches!(e.role.as_str(), "AXButton" | "AXLink" | "AXCell" | "AXRow" | "AXTab" | "AXRadioButton" | "AXMenuItem")
        && e.actions.iter().any(|a| a == "press")
}

/// Match the whole button name, allowing a single keyboard shortcut as metadata.
/// Never turn "Play next", "Pause ad" or "Play (2)" into a player toggle.
fn player_label(label: &str) -> Option<bool> {
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    let (name, suffix) = label.split_once(' ').unwrap_or((&label, ""));
    if !suffix.is_empty() {
        let shortcut = suffix.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
            .or_else(|| suffix.strip_prefix("keyboard shortcut "))?;
        if shortcut.len() != 1 || !shortcut.as_bytes()[0].is_ascii_alphabetic() { return None; }
    }
    match name { "pause" => Some(true), "play" => Some(false), _ => None }
}

fn player_button(obs: &Observation, pause: bool) -> Option<&Element> {
    // Count disabled and conflicting matches too. The button only has meaning
    // when the observation identifies one player in one unambiguous state.
    let e = unique(obs, |e| player_label(&e.label).is_some())?;
    (player_label(&e.label) == Some(pause) && e.role == "AXButton" && e.enabled
        && action(e) && e.frame[2] > 0 && e.frame[3] > 0).then_some(e)
}

/// A link can include metadata in its accessible name. Require the complete
/// title as visible text *inside* the link, never a shared prefix alone.
fn title_matches(obs: &Observation, link: &Element, title: &str) -> bool {
    if same_name(&link.label, title) { return true; }
    let [x, y, w, h] = link.frame.map(i128::from);
    let prefix = link.label.split_whitespace().take(title.split_whitespace().count()).collect::<Vec<_>>().join(" ");
    same_name(&prefix, title) && obs.elements.iter().any(|text| {
        let [l, t, width, height] = text.frame.map(i128::from);
        text.role == "AXStaticText" && same_name(&text.label, title)
            && width > 0 && height > 0 && l >= x && t >= y && l + width <= x + w && t + height <= y + h
    })
}

/// A list of linked titles often exposes the title as a child and additional
/// metadata in the link's accessible name. Use the visible rows to check an
/// ordinal, without interpreting the site's metadata or navigation labels.
fn ordered_link(obs: &Observation, target: &str, position: usize) -> bool {
    let Some(chosen) = find_element(obs, target) else { return false };
    if !chosen.enabled || chosen.role != "AXLink" || !action(chosen) || chosen.label.trim().is_empty()
        || !is_element_ref(target) || obs.elements.iter().filter(|e| e.element_ref == target).count() != 1 {
        return false;
    }
    let header = unique(obs, search_box).map_or(0, |e| e.frame[1].saturating_add(e.frame[3]));
    let mut rows = obs.elements.iter().filter(|link| {
        let [x, y, w, h] = link.frame.map(i128::from);
        link.role == "AXLink" && w > 0 && h > 0 && y >= i128::from(header)
            && obs.elements.iter().any(|child| {
                let [l, t, width, height] = child.frame.map(i128::from);
                matches!(child.role.as_str(), "AXHeading" | "AXStaticText")
                    && width > 0 && height > 0 && l >= x && t >= y && l + width <= x + w && t + height <= y + h
                    && !child.label.trim().is_empty()
                    && (child.role == "AXHeading" || link.label.strip_prefix(&child.label)
                        .is_some_and(|suffix| suffix.starts_with(' ') && !suffix.trim().is_empty()))
            })
    }).collect::<Vec<_>>();
    if rows.is_empty() {
        // Some helpers expose no child text. Leave the visual choice to the
        // planner, but don't allow a link in the page header.
        return chosen.frame[1] >= header && chosen.frame[2] > 0 && chosen.frame[3] > 0;
    }
    rows.sort_by_key(|e| e.frame[1]);
    // Overlapping rows and multiple columns don't establish reading order.
    if rows.windows(2).any(|r| {
        let [x, y, w, h] = r[0].frame.map(i128::from);
        let [l, t, width, _] = r[1].frame.map(i128::from);
        y + h > t || l + width <= x || x + w <= l
    }) { return false; }
    rows.get(position).is_some_and(|row| row.element_ref == target)
}

fn nearby_credit(link: &Element, credit: &Element, name: &str) -> bool {
    let [x, y, w, h] = link.frame.map(i128::from);
    let [l, t, width, height] = credit.frame.map(i128::from);
    matches!(credit.role.as_str(), "AXLink" | "AXStaticText" | "AXButton")
        && same_name(&credit.label, name) && credit.element_ref != link.element_ref
        && width > 0 && height > 0 && l < x + w && x < l + width
        && ((t >= y + h && t - (y + h) <= 2 * h) || (t + height <= y && y - (t + height) <= 2 * h))
}

fn selected(o: &Observation, name: &str) -> bool {
    same_name(&o.window_title, name)
        || o.elements.iter().any(|e| e.role == "AXHeading" && same_name(&e.label, name))
}

/// Recognize a destination outside the literal. A failed app lookup is never
/// evidence that the visible editor belongs to the requested conversation.
fn draft_parts(request: &str) -> Option<(&str, &str)> {
    let request = request.trim_start_matches("please ");
    let open = ["open ", "switch to ", "go to ", "in "].iter().find_map(|s| request.strip_prefix(s));
    // "Write … in the document" and "type … in the field" are ordinary
    // editing requests. Only "draft … in …" implies a message by itself.
    if let Some((value, name)) = request.strip_prefix("draft ").and_then(|s| s.split_once(" in ")) {
        if apex_core::computer_live::is_value_handle(value) { return Some((name, value)); }
    }
    for verb in ["draft", "write", "type"] {
        if let Some((name, value)) = open.and_then(|s| s.rsplit_once(&format!(" {verb} "))) {
            let name = name.trim_end_matches(" then").trim_end_matches(" and").trim_end_matches(',');
            return Some((name, value));
        }
    }
    None
}

impl Selection {
    pub(super) fn resolve(text: &str, handles: &std::collections::HashMap<String, String>, obs: &Observation, browser: bool) -> Result<Option<Self>, &'static str> {
        let request = text.trim().trim_end_matches('.').to_ascii_lowercase();
        if handles.is_empty() {
            let pause = match request.as_str() {
                "pause playback" | "pause the video" | "pause this video" | "pause the audio" => Some(true),
                "resume playback" | "resume the video" | "resume this video" | "resume the audio" => Some(false),
                _ => None,
            };
            if let Some(pause) = pause {
                let button = player_button(obs, pause).ok_or("I couldn't identify a single playback control")?;
                return Ok(Some(Self::Playback { target: button.element_ref.clone(), pause }));
            }
            if browser && matches!(request.as_str(), "go back" | "go back to the results" | "go back to the previous page") {
                return Ok(Some(Self::Back));
            }
            let words: Vec<_> = request.split_whitespace().collect();
            if let ["play", "the", ordinal, "video"] = words.as_slice() {
                if browser {
                    if let Some(position) = ["first", "second", "third", "fourth", "fifth"].iter().position(|v| v == ordinal) {
                        return Ok(Some(Self::Ordinal { position }));
                    }
                }
            }
            return Ok(None);
        }
        if let Some((name, value)) = draft_parts(&request) {
            // Ordinary document instructions also say "in … type …". Route them
            // to the planner unless the user or a visible editor indicates chat.
            let message = request.split(|c: char| !c.is_alphanumeric())
                .any(|w| matches!(w, "draft" | "message" | "reply" | "dm" | "room" | "chat" | "channel"));
            if !message && !obs.elements.iter().any(|e| is_text_box(e)
                && e.label.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("message"))) {
                return Ok(None);
            }
            let name = handles.get(name).map_or(name, String::as_str);
            let reason = "I couldn't verify the destination for this draft";
            if name.trim().is_empty() || !handles.contains_key(value) || !selected(obs, name) {
                return Err(reason);
            }
            // A heading alone may be in another pane. Require the same
            // destination on the empty field the helper will revalidate.
            let mut fields = obs.elements.iter().filter(|e|
                matches!(e.role.as_str(), "AXTextArea" | "AXTextField")
                    && (same_name(&e.label, &format!("Message {name}")) || same_name(&e.label, &format!("Message to {name}"))));
            let field = fields.next().ok_or(reason)?;
            if fields.next().is_some() || !field.enabled || field.value.as_deref() != Some("")
                || !is_element_ref(&field.element_ref)
                || obs.elements.iter().filter(|e| e.element_ref == field.element_ref).count() != 1 {
                return Err(reason);
            }
            return Ok(Some(Self::Draft { target: field.element_ref.clone(), value: value.into() }));
        }
        if handles.len() != 1 { return Ok(None); }
        let Some(name) = handles.get("v1") else { return Ok(None) };
        let author = request.strip_prefix("play v1 by ");
        let switch = matches!(request.split_whitespace().collect::<Vec<_>>().as_slice(),
            ["switch" | "go", "to", "the", "room" | "folder" | "tab" | "pane" | "channel", "named", "v1"]);
        if !switch && author.is_none() { return Ok(None); }
        let mut matches = obs.elements.iter().filter(|e| action(e) && if let Some(by) = author {
            !by.trim().is_empty() && title_matches(obs, e, name)
                && obs.elements.iter().any(|other| nearby_credit(e, other, by))
        } else { same_name(&e.label, name) });
        let Some(one) = matches.next() else { return Err("I couldn't verify that name on screen") };
        if matches.next().is_some() { return Err("More than one control matches that name"); }
        let target = one.element_ref.clone();
        if name.trim().is_empty() || !one.enabled || !is_element_ref(&target)
            || obs.elements.iter().filter(|e| e.element_ref == target).count() != 1 {
            return Err("I couldn't verify that control");
        }
        Ok(Some(if switch { Self::Switch { target, name: name.clone() } } else { Self::Play { target } }))
    }

    pub(super) fn prompt(&self, goal: &str) -> String {
        match self {
            Self::Back => format!("{goal}. For browser Back use press_key with keys cmd+leftbracket once."),
            Self::Playback { target, .. } =>
                format!("{goal}. Verify the player and click its control at ref {target} once. Omit coordinates. Otherwise ask."),
            Self::Draft { target, value } =>
                format!("Draft in the verified message field. Use replace_field with ref {target} and value {value} once. Never submit."),
            Self::Switch { target, .. } =>
                format!("Switch to the destination at ref {target}. Its exact name was matched locally. Check context, then click ref {target} once. Omit coordinates. Otherwise ask."),
            Self::Play { target } => {
                let request = goal.replacen("v1", &format!("the item at ref {target}"), 1);
                format!("{request}. Its exact title was matched locally. Verify the creator, then click ref {target} once. Omit coordinates. Otherwise ask.")
            }
            Self::Ordinal { .. } => format!("{goal}. Choose the matching video link by ref. Skip ads and playlists."),
        }
    }

    pub(super) fn permits(&self, obs: &Observation, verb: &Verb) -> bool {
        match (self, verb) {
            (_, Verb::Ask { .. } | Verb::Stop { .. } | Verb::Wait { .. }) => true,
            (Self::Back, Verb::PressKey { keys }) => keys == "cmd+leftbracket",
            (Self::Draft { target, value }, Verb::ReplaceField { target: t, value: v }) => t == target && v == value,
            (Self::Switch { target, .. } | Self::Play { target } | Self::Playback { target, .. },
                Verb::Click { target: proposed }) => target == proposed,
            (Self::Ordinal { position }, Verb::Click { target }) => ordered_link(obs, target, *position),
            _ => false,
        }
    }
}

pub(super) struct Confirmation {
    pub selection: Selection,
    pub before: Observation,
}

impl Confirmation {
    pub(super) fn same_player(&self, now: &Observation, expected_pause: bool) -> bool {
        let Selection::Playback { target, .. } = &self.selection else { return false };
        self.before.app == now.app && self.before.window_title == now.window_title
            && self.before.image_size == now.image_size
            && find_element(&self.before, target).zip(player_button(now, expected_pause))
                .is_some_and(|(old, new)| old.frame == new.frame)
    }

    pub(super) fn changed(&self, now: &Observation) -> bool {
        self.before.app == now.app && match &self.selection {
            Selection::Switch { name, .. } => !selected(&self.before, name) && selected(now, name),
            _ => false,
        }
    }
}
