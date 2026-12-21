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

pub(super) fn scroll_step(verb: &Verb, obs: &Observation) -> bool {
    // Match the typed ref variant. A screenshot point over a title or sidebar
    // gives the helper no container identity to recheck before each wheel event.
    match verb {
        Verb::Scroll { target, direction: super::Direction::Down, steps: 1..=5 } => {
            let mut items = obs.elements.iter().filter(|e| &e.element_ref == target);
            let Some(item) = items.next() else { return false };
            items.next().is_none() && is_element_ref(target) && item.enabled
                && item.frame[2] > 0 && item.frame[3] > 0
                && matches!(item.role.as_str(), "AXScrollArea" | "AXList" | "AXTable" | "AXOutline")
        }
        Verb::Ask { .. } | Verb::Stop { .. } | Verb::Finish { .. } | Verb::Wait { .. } => true,
        _ => false,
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

/// Keep a named site separate from the query. A qualifier is a constraint
/// on the bound page, never permission to visit a different site.
pub(super) struct SearchRequest {
    pub source: Option<super::super::session::WebSource>,
    /// A search from a named root page is a single ordered transaction.
    pub home_video: Option<usize>,
    pub site: Option<String>,
    pub tail: String,
}

pub(super) fn search_request(goal: &Goal) -> Result<Option<SearchRequest>, ()> {
    if goal.field.is_some()
        || goal.then.is_some()
        || goal.handles.len() != 1
        || !goal.handles.get("v1").is_some_and(|value| !value.trim().is_empty())
    {
        return Ok(None);
    }
    let lower = goal.text.to_ascii_lowercase();
    let request = lower.strip_suffix('.').unwrap_or(&lower);
    if let Some((source,body)) = super::super::session::WebSource::split(request) {
        if !matches!(body, "change the search to v1" | "search for v1") { return Ok(None); }
        return Ok(Some(SearchRequest { source:Some(source), home_video:None, site:None, tail:String::new() }));
    }
    let (site, body) = match request.strip_prefix("on ").and_then(|s| s.split_once(", ")) {
        Some((site, rest)) if rest.starts_with("search for v1") => (Some(site), rest),
        _ => (None, request),
    };
    let (action, tail) = body.split_once(", then ").or_else(|| body.split_once(" and ")).unwrap_or((body, ""));
    let site = if let Some(name) = action.strip_prefix("search for v1 on ") {
        if site.is_some() { return Err(()); }
        Some(name)
    } else if matches!(action, "search for v1" | "change the search to v1") {
        site
    } else if site.is_some() {
        return Err(());
    } else {
        return Ok(None);
    };
    if body != action {
        let words: Vec<_> = tail.split_whitespace().collect();
        if !action.starts_with("search for v1") || !matches!(words.as_slice(), ["play" | "select" | "open" | "click", "the",
            "first" | "second" | "third" | "fourth" | "fifth" | "last",
            "result" | "video" | "link" | "item" | "match" | "song"]) {
            return if site.is_some() { Err(()) } else { Ok(None) };
        }
    }
    let mut home_video = None;
    let site = site.map(|name| {
        let name = if let Some(domain) = name.strip_suffix(" home") {
            if !request.starts_with("on ") { return Err(()); }
            let words = tail.split_whitespace().collect::<Vec<_>>();
            let ["play","the",rank,"video"] = words.as_slice() else { return Err(()) };
            home_video = Some(ordinal(rank).ok_or(())? + 1);
            domain
        } else { name };
        if name.contains(['/', '?', '#', ':', '@']) || name.ends_with('.') { return Err(()); }
        let url = super::super::navigation::address(name).ok_or(())?;
        url.domain().map(str::to_owned).ok_or(())
    }).transpose()?;
    Ok(Some(SearchRequest { source:None, home_video, site, tail:tail.into() }))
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
    // A prior query can contain private text. The trusted helper retains
    // the actual form state and only projects its two controls.
    pub(super) fn bound_query(obs: &Observation, target: &str) -> bool {
        obs.elements.len() == 2 && obs.window_title.is_empty()
            && obs.elements.iter().all(|e| e.value.is_none() && e.enabled)
            && unique(obs, search_box).is_some_and(|e| e.element_ref == target)
            && unique(obs, search_button).is_some_and(|e| e.element_ref != target && action(e))
    }

    pub(super) fn bound_submit(obs: &Observation, target: &str) -> bool {
        unique(obs, search_button).is_some_and(|b| b.enabled && b.element_ref == target)
            && unique(obs, search_box).is_some_and(|field| field.enabled && field.element_ref != target
                && field.value.as_ref().is_some_and(|v| !v.is_empty() && v.trim()==v && v.chars().count()<=120))
    }

    pub(super) fn start(tail: String, obs: &Observation) -> Result<Option<Self>, ()> {
        // A simple search can still need the general planner (open a browser
        // first). An ordinal follow-up must never escape the result guard.
        if !obs.elements.iter().any(|e| search_box(e) || search_button(e)) {
            return if tail.is_empty() { Ok(None) } else { Err(()) };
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

pub(super) struct Results {
    old: Vec<String>,
    position: usize,
    // Compare the whole prefix, not just the last link. A late insert can
    // change an ordinal even when the target itself stays put.
    prefix: Option<Vec<Element>>,
}

impl Results {
    pub(super) fn new(obs: &Observation, tail: &str) -> Option<Self> {
        let position = result_position(tail)?;
        let old = obs.elements.iter().filter(|e| result_item(e)).map(|e| e.label.clone()).collect();
        Some(Self { old, position, prefix: None })
    }

    pub(super) fn observe(&mut self, obs: &Observation) -> Result<Option<String>, ()> {
        let rows = ordered_rows(obs, self.position).ok_or(())?;
        if rows.iter().any(|e| self.old.iter().any(|old| same_name(old, &e.label))) {
            return Err(());
        }
        if let Some(before) = &self.prefix {
            if before != &rows { return Err(()); }
            return Ok(Some(rows[self.position].element_ref.clone()));
        }
        self.prefix = Some(rows);
        Ok(None)
    }
}

pub(super) fn result_position(tail: &str) -> Option<usize> {
    ordinal(tail.split_whitespace().nth(2)?)
}

/// One-based on the wire. Keep the source attached to the intact
/// instruction and recompute its row independently from the AX projection.
pub(super) fn scoped_position(goal: &Goal) -> Option<usize> {
    if goal.field.is_some() || goal.then.is_some() || !goal.handles.is_empty() { return None; }
    let lower = goal.text.trim().to_ascii_lowercase();
    let (super::super::session::WebSource::Results, action) = super::super::session::WebSource::split(&lower)?;
    let words = action.strip_suffix('.').unwrap_or(action).split_whitespace().collect::<Vec<_>>();
    let ["play","the",rank,"video"] = words.as_slice() else { return None };
    ordinal(rank)?.checked_add(1)
}

pub(super) fn scoped_row(obs: &Observation, position: usize) -> Option<String> {
    let index = position.checked_sub(1)?;
    let rows = ordered_rows(obs,index)?;
    let row = rows.get(index)?;
    (row.role == "AXLink").then(|| row.element_ref.clone())
}

/// The submitted search never needs to reveal page text. Only the first
/// requested rows cross the helper boundary, in native order. Independent
/// geometry and ref checks below still have to select the same link.
pub(super) fn private_position(obs: &Observation, position: usize) -> bool {
    if !(1..=5).contains(&position) || !obs.window_title.is_empty() || obs.elements.len() != 2 * position {
        return false;
    }
    let mut refs = std::collections::HashSet::new();
    obs.elements.chunks_exact(2).enumerate().all(|(i,pair)| {
        let [link,heading] = pair else { return false };
        let label = format!("Result {}",i+1);
        link.role == "AXLink" && heading.role == "AXHeading" && link.label == label && heading.label == label
            && link.actions == ["press"] && heading.actions.is_empty()
            && pair.iter().all(|e| e.enabled && e.value.is_none()
                && is_element_ref(&e.element_ref) && refs.insert(&e.element_ref))
            && title_row(obs,link)
    }) && ordered_rows(obs,position-1).is_some_and(|rows|
        rows.iter().zip(obs.elements.chunks_exact(2)).all(|(row,pair)| row.element_ref == pair[0].element_ref))
}

fn ordinal(word: &str) -> Option<usize> {
    ["first", "second", "third", "fourth", "fifth"].iter().position(|w| word.eq_ignore_ascii_case(w))
}

/// Narrow one-action requests. The planner still decides and the helper still
/// revalidates the click. Never put a quoted name or screen text in instructions.
pub(super) enum Selection {
    Back,
    Playback { target: String, pause: bool },
    Switch { target: String, name: String },
    Play { target: String },
    Draft { target: String, value: String },
    Ordinal { target: String },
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

pub(super) fn player_button(obs: &Observation, pause: bool) -> Option<&Element> {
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
        // Some accessibility trees expose the visible text in AXValue only.
        // A conflicting label is never overridden by a matching value.
        let visible = if link.role == "AXLink" && text.label.trim().is_empty() {
            text.value.as_deref().unwrap_or("")
        } else { &text.label };
        text.role == "AXStaticText" && same_name(visible, title)
            && width > 0 && height > 0 && l >= x && t >= y && l + width <= x + w && t + height <= y + h
    })
}

fn ad_label(label: &str) -> bool {
    let text = label.trim().trim_end_matches('·').trim_end().to_ascii_lowercase();
    ["ad", "advertisement", "sponsored", "promoted"].iter().any(|word| {
        text.strip_prefix(word).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '·', '•']))
    })
}

fn promotion(obs: &Observation, row: &Element) -> bool {
    let [x, y, w, h] = row.frame.map(i128::from);
    obs.elements.iter().any(|badge| {
        let [l, t, bw, bh] = badge.frame.map(i128::from);
        if bw <= 0 || bh <= 0 || l >= x + w || l + bw <= x || t + bh <= y - h || t >= y + 4 * h {
            return false;
        }
        let text = if badge.label.trim().is_empty() { badge.value.as_deref().unwrap_or("") } else { &badge.label };
        (matches!(badge.role.as_str(), "AXStaticText" | "AXLink" | "AXHeading") && ad_label(text))
            || (t >= y && t + bh <= y + h && ["visit site", "learn more", "shop now", "install", "watch"]
                .iter().any(|s| same_name(s, text)))
    })
}

fn title_row(obs: &Observation, link: &Element) -> bool {
    let [x, y, w, h] = link.frame.map(i128::from);
    if link.role != "AXLink" || w <= 0 || h <= 0 || link.label.trim().is_empty() { return false; }
    obs.elements.iter().any(|child| {
        if !matches!(child.role.as_str(), "AXHeading" | "AXStaticText") { return false; }
        let [l, t, width, height] = child.frame.map(i128::from);
        let title = if child.label.trim().is_empty() { child.value.as_deref().unwrap_or("") } else { &child.label };
        let Some(suffix) = link.label.trim().strip_prefix(title.trim()) else { return false };
        !title.trim().is_empty() && width > 0 && height > 0 && l >= x && t >= y
            && l + width <= x + w && t + height <= y + h
            && ((child.role == "AXHeading" && suffix.is_empty())
                || (suffix.starts_with(char::is_whitespace) && !suffix.trim().is_empty()))
    })
}

/// No arbitrary anchor fallback. The projection is flat, so a nearby ad
/// badge is cause to refuse an ambiguous title, never to promote a later row.
fn ordered_rows(obs: &Observation, position: usize) -> Option<Vec<Element>> {
    let mut rows = obs.elements.iter().filter(|e| title_row(obs, e) && !ad_label(&e.label))
        .collect::<Vec<_>>();
    rows.sort_by_key(|e| e.frame[1]);
    if rows.len() <= position { return None; }
    let mut bottom = if obs.elements.iter().any(search_box) {
        let header = unique(obs, search_box)?;
        header.frame[1].checked_add(header.frame[3])?.max(0)
    } else { 0 };
    let [width, height] = obs.image_size.map(i64::from);
    let (mut left, mut right) = (0, width);
    for (index, row) in rows.iter().enumerate() {
        let [x, y, w, h] = row.frame;
        left = left.max(x);
        right = right.min(x.checked_add(w)?);
        if y < bottom || left >= right { return None; }
        bottom = y.checked_add(h)?;
        if index > position { continue; }
        if x < 0 || x + w > width || bottom > height || !row.enabled || !action(row)
            || !is_element_ref(&row.element_ref)
            || obs.elements.iter().filter(|e| e.element_ref == row.element_ref).count() != 1
            || rows.iter().filter(|e| same_name(&e.label, &row.label)).count() != 1
            || promotion(obs, row)
        { return None; }
    }
    Some(rows.into_iter().take(position + 1).cloned().collect())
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

/// Only a complete named draft qualifies for disambiguation. The
/// destination and value must survive as separate operands in the full goal.
pub(super) fn destination_only(full: &Goal, app: &str, tail: &str) -> bool {
    let text = full.text.trim().trim_end_matches('.').to_ascii_lowercase();
    let Some((name,"v1")) = draft_parts(&text) else { return false };
    let (masked, values) = super::super::protocol::extract_literals(tail);
    let action = masked.trim().trim_end_matches('.').to_ascii_lowercase();
    let [value] = values.as_slice() else { return false };
    name == app && matches!(action.as_str(),"draft v1" | "write v1")
        && !value.trim().is_empty() && full.handles.len() == 1 && full.handles.get("v1") == Some(value)
        && full.then.is_none() && full.field.is_none() && full.guarded.is_none()
}

impl Selection {
    pub(super) fn resolve(text: &str, handles: &std::collections::HashMap<String, String>, obs: &Observation, browser: bool,
        playback: Option<super::playback::Transition>) -> Result<Option<Self>, &'static str> {
        let request = text.trim().trim_end_matches('.').to_ascii_lowercase();
        if handles.is_empty() {
            if let Some(transition) = playback {
                let pause = transition.pause();
                let button = player_button(obs, pause).ok_or("I couldn't identify a single playback control")?;
                return Ok(Some(Self::Playback { target: button.element_ref.clone(), pause }));
            }
            if browser && matches!(request.as_str(), "go back" | "go back to the results" | "go back to the previous page") {
                return Ok(Some(Self::Back));
            }
            let words: Vec<_> = request.split_whitespace().collect();
            if let ["play", "the", word, "video"] = words.as_slice() {
                if browser {
                    if *word == "last" { return Err("I can't verify the end of the list"); }
                    if let Some(position) = ordinal(word) {
                        let rows = ordered_rows(obs, position).ok_or("I couldn't confirm the order of the results")?;
                        return Ok(Some(Self::Ordinal { target: rows[position].element_ref.clone() }));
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
            Self::Ordinal { target } => format!("{goal}. Verify that ref {target} is the requested result. If it is an ad, a playlist or unclear, ask. Otherwise click that ref once."),
        }
    }

    pub(super) fn permits(&self, verb: &Verb) -> bool {
        match (self, verb) {
            (_, Verb::Ask { .. } | Verb::Stop { .. } | Verb::Wait { .. }) => true,
            (Self::Back, Verb::PressKey { keys }) => keys == "cmd+leftbracket",
            (Self::Draft { target, value }, Verb::ReplaceField { target: t, value: v }) => t == target && v == value,
            (Self::Switch { target, .. } | Self::Play { target } | Self::Playback { target, .. } | Self::Ordinal { target },
                Verb::Click { target: proposed }) => target == proposed,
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
