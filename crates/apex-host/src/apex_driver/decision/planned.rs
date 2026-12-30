//! A planned task: a request the Host has no exact command for. The model works out the steps; the Host judges every
//! step by what it does (`risk`), not by how the request was worded, and looks again after each one.
//!
//! What the person said is the permission: a step they asked for goes at once, one they didn't never does, and the
//! planner is told so. Full Access skips the payment card only for an unused payment request.
//!
//! Exact commands stay the fast path. When one can't read a request or can't prove its own target, and this goal has
//! sent nothing yet, the request comes here instead of ending ([`Plan::takes_over`]).
//!
//! The planner sees which windows are on one display and picks the one to work in; each act still lands in the one
//! bound window. A repaint while the model thinks doesn't matter: the chosen step is aimed again at a fresh look
//! (`carry`) and judged on what is there now, or dropped and planned afresh. That never ends the task.
//!
//! What never changes: only the bound window, only listed elements, the helper's own live checks, only the person's own
//! text is typed, one act at a time, and no act whose outcome is unproven is sent again.
use super::carry::{around, called, carry, row_words, same_hands, same_place, says};
use super::desk::Desk;
use super::risk::{self, box_key, focused, Caret, Done, Risk, Rules, Scene, Verdict};
use super::super::protocol::app_label;
use super::*;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

/// Steps in a row that left the window as it was before the task stops.
const STUCK_LIMIT: u8 = 4;
/// Answers in a row that couldn't be used at all before the task stops, whatever the window did meanwhile.
const REJECT_LIMIT: u8 = 4;
/// Times in a row one step is aimed again at a fresh look before the model is asked afresh.
const AIM_LIMIT: u8 = 3;
/// Times in a row the window may move under a step before the task pauses. It never ends for that.
const MOVED_LIMIT: u8 = 20;
/// Times in a row the window may change under a step the person just approved before the task pauses.
const VOIDED_LIMIT: u8 = 3;
const ROUND_LIMIT: usize = 300;
/// What a step the model chose for something that is gone counts toward `MOVED_LIMIT`.
const MISSED: u8 = 3;
/// Looks in a row that may fail before the task stops.
pub(super) const LOOK_LIMIT: u8 = 5;
/// The pause before a failed look is taken again.
pub(super) const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 300 });
/// Times in a row a covered window is brought forward before the task says something is in the way.
const COVERED_LIMIT: u8 = 2;
/// Times in a row the window may close before the task stops.
const GONE_LIMIT: u8 = 2;
/// Keeps the person's messages apart while quoted text is masked. Never typed by anyone.
const BREAK: char = '\u{1e}';
const WAIT_LIMIT: u8 = 4;
/// Times one act may go on a window that looks the same each time: a click, and a key or scroll, which may
/// rightly repeat ("press down" through a list whose selection the window doesn't report).
const SAME_CLICK: usize = 2;
const SAME_KEY: usize = 6;
/// Oldest steps are dropped from the planner's history past this many.
const HISTORY: usize = 24;

/// Refusals that only mean "an exact command can't do this": the wording, or the proof an exact command needs. A
/// changed page, a prohibition still in force, a refused app, lost access and every limit are not here.
const HANDOVER: &[&str] = &[
    "free_request", "no_window", "target_missing", "no_goal", "request_unclear", "submit_forbidden", "tail_unclear", "document_unclear", "action_unbound", "action_skipped",
    "step_skipped", "step_mismatch", "click_mismatch", "edit_mismatch", "target_unlisted", "web_source_unconfirmed",
    "source_unsupported", "bad_navigation", "search_site_unclear", "search_unavailable", "search_missing",
    "search_ambiguous", "search_mismatch", "query_unverifiable", "results_unavailable", "results_unclear",
    "selection_missing", "selection_mismatch", "scroll_mismatch", "field_not_found", "player_missing",
    "player_medium_unknown", "playback_unclear", "item_unavailable", "item_changed", "tab_unavailable",
    "document_unavailable", "cursor_unavailable", "address_unavailable",
    // The planner brings a covered window forward.
    "withheld_occluded",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) enum Stage {
    /// An exact command has the request.
    #[default]
    Exact,
    /// Handed over, not started.
    Queued,
    /// Planned from here on, Continue included.
    Active,
}

/// An unanswered price question never becomes a reusable instruction.
#[derive(Clone, Debug)]
struct QuestionScreen {
    target: (u32, u32),
    reply: usize,
    quote: risk::Quote,
    final_order: bool,
}

#[derive(Clone, Debug)]
struct Question {
    text: String,
    priced: bool,
}

/// The planned side of one goal. Kept in `Core` across Continue; only a new goal replaces it.
#[derive(Clone, Debug, Default)]
pub(in super::super) struct Plan {
    request: String,
    stage: Stage,
    /// Acts this session had sent when the goal started, or when its last host-verified handoff finished.
    sent: u32,
    /// What happened so far, in the Host's own words with labels quoted. The planner's only memory.
    history: Vec<String>,
    /// The act about to be sent: what it is, the screen it was chosen on, and its history line.
    pending: Option<(Sent, String)>,
    /// Acts sent without proof of an effect. Entered the moment an act goes, so one whose receipt never came (a
    /// takeover, Stop, a timeout) is here too.
    unproven: Vec<Sent>,
    /// Every act sent, with the screen it was chosen on: a planner going round in circles stops here even when each
    /// step seems to work.
    sent_acts: Vec<(String, u64)>,
    /// Those that went because the person asked for what they do. Each was asked for so many times and no more.
    done: Vec<Done>,
    /// After Buy Now, only a distinct final order in the same window is eligible.
    order_review: Option<(u32, u32)>,
    question_screen: Option<QuestionScreen>,
    continued: Option<((u32, u32), risk::Quote)>,
    /// Where the keyboard is, from the last act the helper confirmed.
    caret: Caret,
    /// Something in this task was done and confirmed.
    worked: bool,
    /// What the person said after the request, and the question of the planner's it answered, if any.
    told: Vec<(String, Option<Question>)>,
    /// The question the person is being asked. The task waits for the answer.
    question: Option<Question>,
    /// The words of the row this task clicked last, while nothing else went since.
    picked: Option<String>,
    /// The helper saw that click change the row.
    picked_seen: bool,
    /// This task typed something that may not be saved or sent yet.
    typed: bool,
    /// The window and the box that hold the words this task typed and hasn't sent.
    wrote: Option<(Option<u32>, String)>,
    /// The task ended: finished, stopped, declined or failed.
    over: bool,
}

/// One act that went out.
#[derive(Clone, Debug)]
struct Sent {
    /// The same act on the same thing in the same place.
    id: String,
    /// The same act on a thing with the same name, wherever it is now.
    name: String,
    /// The screen it was chosen on.
    screen: u64,
    /// Nothing says whether it went in: no receipt came, or the helper wasn't sure.
    lost: bool,
    /// The person asked for what it does.
    asked: Option<Done>,
}

impl Plan {
    pub(in super::super) fn new(request: &str, sent: u32) -> Self {
        Self { request: request.replace(BREAK, " ").trim().to_string(), sent, ..Default::default() }
    }

    /// Whether this refusal becomes a planned task instead of an ending. Only when the goal sent nothing the Host
    /// didn't verify itself, so nothing is ever done twice.
    pub(in super::super) fn takes_over(&mut self, why: &str, sent: u32) -> bool {
        let yes = self.stage == Stage::Exact && self.sent == sent && !self.request.is_empty() && HANDOVER.contains(&why);
        if yes { self.stage = Stage::Queued }
        yes
    }

    /// Running, paused or waiting for an answer: what the person says next belongs to it.
    pub(in super::super) fn unfinished(&self) -> bool { self.planned() && !self.over }

    /// It waits for the person's words.
    pub(in super::super) fn waiting(&self) -> bool { self.question.is_some() }

    /// The task ended.
    pub(in super::super) fn close(&mut self) { self.over = true; self.question = None; }

    /// The person's newer words join the same task. What was done and what is unproven stay on record.
    pub(in super::super) fn follow_up(&mut self, text: &str) {
        let text = text.replace(BREAK, " ").trim().to_string();
        let answer = self.question.take();
        self.note(match &answer {
            Some(asked) => question::answered(&asked.text, &text),
            None => "The person added newer words. Where they differ from the older ones, the newer ones count.".into(),
        });
        if !answer.as_ref().is_some_and(|q| q.priced) { self.question_screen = None }
        self.told.push((text, answer));
        // The person has had the keyboard, and the window may be another one now.
        (self.caret, self.picked) = (Caret::Unknown, None);
        self.stage = Stage::Queued;
    }

    /// Handed over or already planning.
    pub(in super::super) fn planned(&self) -> bool { self.stage != Stage::Exact }

    /// What Continue after a takeover restarts: the whole request, never one exact piece of it.
    pub(in super::super) fn goal(&self) -> Goal {
        Goal { guarded: None, field_state: None, text: self.request.clone(), handles: HashMap::new(), field: None, then: None }
    }

    /// The person never answered a step's question. It wasn't done, and the planner is told so.
    pub(in super::super) fn unanswered(&mut self) {
        if self.pending.take().is_some() { self.note("The person didn't answer in time, so the last step was not done.".into()) }
    }

    /// The pending act is going to the helper now.
    pub(in super::super) fn spend(&mut self) {
        self.caret = Caret::Unknown;
        if let Some((sent, line)) = self.pending.take() {
            self.order_review = None;
            self.continued = None;
            self.question_screen = None;
            self.sent_acts.push((sent.id.clone(), sent.screen));
            self.done.extend(sent.asked.clone());
            self.unproven.push(sent);
            self.note(format!("{line}. It isn't confirmed: check the window for its effect, and don't repeat it."));
        }
    }

    /// The receipt of the act just spent. `proven`: it had its effect, or the helper says nothing was sent. `lost`: the
    /// helper couldn't tell whether it went in. `unsent`: nothing was sent.
    fn settle(&mut self, proven: bool, lost: bool, unsent: bool, line: Option<String>) {
        // It never reached the helper, so what is on record last is an earlier act. That stays.
        if self.pending.take().is_some() {
            if let Some(line) = line { self.note(line) }
            return;
        }
        if unsent {
            self.sent_acts.pop();
            if self.unproven.last().is_some_and(|u| u.asked.is_some()) { self.done.pop(); }
        }
        if proven { self.unproven.pop(); } else if let Some(last) = self.unproven.last_mut() { last.lost = lost }
        if let Some(line) = line {
            self.history.pop();
            self.note(line);
        }
    }

    /// An exact part of this request finished and was verified ("Opened Notes."): a later handover knows about it.
    pub(in super::super) fn did(&mut self, what: String, sent: u32) {
        self.note(what);
        self.worked = true;
        self.sent = sent;
    }

    /// Whether an earlier unproven act means this one must not go. `typed`: it adds text to a box that isn't known to
    /// be empty, so a second time could double it. `once`: it has an effect of its own, asked for one time. `acts`: it has an
    /// effect, asked for a number of times: one that may not have gone in is not made up for.
    fn too_late(&self, id: &str, name: &str, screen: u64, once: bool, acts: bool, typed: bool) -> bool {
        self.unproven.iter().any(|u| u.id == id && (once || u.screen == screen) || u.name == name && (acts && u.lost || typed))
    }

    fn note(&mut self, what: String) {
        if self.history.len() == HISTORY { self.history.remove(0); }
        self.history.push(what);
    }
}

/// `words` as the person wrote them: a run of whole words in the request outside quotes, compared without case or the
/// punctuation around them. The person's spelling is returned, never the model's. `None` when they never said it.
fn said(masked: &str, words: &str) -> Option<String> {
    fn tokens(text: &str) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        let mut at = 0;
        for raw in text.split_whitespace() {
            let start = at + text[at..].find(raw).unwrap_or(0);
            at = start + raw.len();
            let folded = raw.replace(['‘', '’'], "'").to_lowercase();
            let core = folded.trim_matches(|c: char| !c.is_alphanumeric());
            out.push((start, at, if core.is_empty() { folded } else { core.to_string() }));
        }
        out
    }
    let (have, want) = (tokens(masked), tokens(words));
    if want.is_empty() || want.len() > have.len() { return None }
    let at = have.windows(want.len()).position(|run| run.iter().zip(&want).all(|(a, b)| a.2 == b.2))?;
    let slice = &masked[have[at].0..have[at + want.len() - 1].1];
    // Punctuation at the ends is the sentence's unless the planner copied it too.
    let edge = |c: char| !c.is_alphanumeric() && !matches!(c, '$' | '€' | '£' | '#' | '@' | '+' | '%');
    let mut slice = if words.trim().starts_with(edge) { slice } else { slice.trim_start_matches(edge) };
    if !words.trim().ends_with(edge) { slice = slice.trim_end_matches(edge) }
    (!slice.is_empty()).then(|| slice.to_string())
}

/// What the window shows, without pixels: progress is judged on this and nothing the model says.
fn fingerprint(obs: &Observation) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&obs.app, &obs.window_title).hash(&mut h);
    for e in &obs.elements {
        (&e.role, &e.label, &e.value, e.enabled, e.frame, e.focused, e.selected, e.caret).hash(&mut h);
    }
    h.finish()
}

/// A screen label quoted for the planner: one short line, never able to close its own quote.
fn quoted(label: &str) -> String {
    let clean: String = label.chars().filter(|c| !c.is_control() && !matches!(c, '“' | '”' | '"')).collect();
    let cut = clean.trim().chars().count() > 60;
    format!("“{}{}”", clean.trim().chars().take(if cut { 59 } else { 60 }).collect::<String>().trim_end(), if cut { "…" } else { "" })
}

/// What is selected in the window's lists, by name.
fn picked(obs: &Observation) -> Vec<&str> {
    let mut names: Vec<&str> = vec![];
    for e in obs.elements.iter().filter(|e| e.selected) {
        let name = called(obs, e);
        // A row and its cell both say so.
        if !names.contains(&name) { names.push(name) }
    }
    if names.len() > 1 { names.retain(|n| !n.is_empty()) }
    names
}

/// What a key or typing at the cursor lands on, for an approval: the box with the keyboard, else what is selected, else
/// the window.
fn lands(obs: &Observation) -> String {
    let named = |s: &str| !s.trim().is_empty();
    match focused(obs).filter(|e| is_text_box(e)) {
        Some(e) if named(&e.label) => return format!(" in {}", quoted(&e.label)),
        Some(_) => {}
        None => match picked(obs).as_slice() {
            [] => {}
            [one] if named(one) => return format!(" with {} selected", quoted(one)),
            [_] => return " with something selected whose name I can't read".into(),
            many => return format!(" with {} things selected", many.len()),
        },
    }
    [&obs.window_title, &obs.app].into_iter().find(|s| named(s)).map(|s| format!(" in {}", quoted(s))).unwrap_or_default()
}

/// One step ready to go: what it is, what to say, and what it lands on.
struct Step {
    verb: Verb,
    target: Option<Element>,
    /// What the target is called ([`called`]).
    item: String,
    literal: Option<String>,
    doing: String,
    ask: String,
    /// Past tense, for the history.
    done: String,
}

/// Turns the model's step into one the helper can prove: a pixel becomes the listed element under it, and `words`
/// become a value of the person's own. `Err` is what to tell the planner; nothing was sent.
fn resolve(verb: Verb, obs: &Observation, said: &Said) -> Result<Step, String> {
    let handles = &said.handles;
    let listed = |id: &str| -> Result<Element, String> {
        let mut found = obs.elements.iter().filter(|e| e.element_ref == id);
        match (found.next(), found.next()) {
            (Some(e), None) if !e.enabled => Err(format!("{} is disabled right now, so nothing was done.", quoted(&e.label))),
            (Some(e), None) => Ok(e.clone()),
            _ => Err("That ref isn't in the current list, so nothing was done.".into()),
        }
    };
    let under = |at: [u32; 2]| admission::innermost(obs, at)
        .ok_or_else(|| "Nothing listed is at that spot, so nothing was done.".to_string())
        .and_then(|e| listed(&e.element_ref));
    let name = |e: &Element| plain_label(&e.label);
    let mut literal = None;
    let (verb, target) = match verb {
        Verb::Click { target } => { let e = listed(&target)?; (Verb::Click { target }, Some(e)) }
        // Checked here, done as a click and a key ([`opening`]).
        Verb::OpenItem { target } => { let e = listed(&target)?; (Verb::Click { target }, Some(e)) }
        Verb::NewLine => {
            if !focused(obs).is_some_and(|e| e.lines) {
                return Err("The cursor isn't in text that takes a new line, so nothing was done. Click in the text first.".into());
            }
            literal = Some("\n".into());
            // Outside every handle the request can hold, like the one below.
            (Verb::TypeText { target: None, value: "v998".into() }, None)
        }
        Verb::ClickAt { at } => (Verb::ClickAt { at }, Some(under(at)?)),
        Verb::Scroll { target, direction, steps } => {
            let e = listed(&target)?;
            (Verb::Scroll { target, direction, steps }, Some(e))
        }
        Verb::ScrollAt { at, direction, steps } => {
            let e = admission::scroller(obs, at).ok_or("Nothing at that spot scrolls, so nothing was done.")?.clone();
            (Verb::Scroll { target: e.element_ref.clone(), direction, steps }, Some(e))
        }
        Verb::TypeWords { target, words, replace } => {
            // The goal as the planner reads it holds v1 for quoted text. That stand-in is not something the person said.
            if words.split(|c: char| !c.is_alphanumeric()).any(|w| handles.contains_key(&w.to_lowercase())) {
                return Err("v1 and the like stand for quoted text: give them as value, not words. Nothing was typed.".into());
            }
            literal = Some(said.quote(&words)
                .ok_or("Those words aren't in the person's request, so nothing was typed. Copy the text exactly from the goal.")?);
            // Outside every handle the request can hold, so it never collides with quoted text.
            let value = "v999".to_string();
            match (target, replace) {
                (Some(target), true) => { let e = listed(&target)?; (Verb::ReplaceField { target, value }, Some(e)) }
                (target, _) => {
                    let e = target.as_deref().map(listed).transpose()?;
                    (Verb::TypeText { target, value }, e)
                }
            }
        }
        Verb::TypeTextAt { at, value } => {
            let e = under(at)?;
            (Verb::TypeText { target: Some(e.element_ref.clone()), value }, Some(e))
        }
        Verb::ReplaceField { target, value } => { let e = listed(&target)?; (Verb::ReplaceField { target, value }, Some(e)) }
        Verb::TypeText { target, value } => {
            let e = target.as_deref().map(listed).transpose()?;
            (Verb::TypeText { target, value }, e)
        }
        other => (other, None),
    };
    if let Verb::TypeText { value, .. } | Verb::ReplaceField { value, .. } = &verb {
        if literal.is_none() {
            literal = Some(handles.get(value).cloned().ok_or("There is no such value in the goal, so nothing was typed.")?);
        }
        let single = matches!(verb, Verb::ReplaceField { .. });
        let line = literal.as_deref() == Some("\n") && value == "v998";
        if !line && !literal.as_ref().is_some_and(|v| type_text_literal_ok(v) && (!single || v.encode_utf16().count() <= 512)) {
            return Err("That text can't be typed, so nothing was done.".into());
        }
        if target.as_ref().is_some_and(|e| if single { !is_text_box(e) } else { NOT_TEXT_ROLES.contains(&e.role.as_str()) }) {
            return Err("That isn't a box that takes text, so nothing was typed.".into());
        }
    }
    let shown = target.as_ref().and_then(name);
    let seen = target.as_ref().map(|e| quoted(&e.label)).unwrap_or_default();
    let place = |fallback: &str| shown.as_ref().map_or(fallback.to_string(), |l| format!("“{l}”"));
    // What the person approves is named in full, whatever is in its name.
    let own = target.as_ref().map(|e| e.label.trim()).filter(|l| !l.is_empty()).map(quoted);
    let item = target.as_ref().map(|e| called(obs, e).to_string()).unwrap_or_default();
    let (doing, ask, done) = match &verb {
        Verb::Click { .. } | Verb::ClickAt { .. } => {
            // An approval must say so when the control's name can't be shown.
            let role = target.as_ref().map_or("AXButton", |e| e.role.as_str());
            let kind = match role { "AXLink" => "a link", "AXButton" => "a button", "AXImage" => "a picture", _ => "something" };
            (format!("Clicking {}", place("that")), match &own {
                Some(l) => format!("Click {l}?"),
                None => format!("Click {kind} whose name I can't show?"),
            }, format!("Clicked {} {seen}", role.trim_start_matches("AX")))
        }
        Verb::TypeText { .. } if literal.as_deref() == Some("\n") =>
            ("Starting a new line".into(), format!("Start a new line{}?", lands(obs)), "Started a new line".into()),
        Verb::Scroll { direction, .. } => {
            let way = if *direction == Direction::Down { "down" } else { "up" };
            (format!("Scrolling {way}"), format!("Scroll {way}?"), format!("Scrolled {way} in {seen}"))
        }
        Verb::ReplaceField { .. } | Verb::TypeText { .. } => {
            let text = type_preview(literal.as_deref().unwrap_or_default());
            let over = matches!(verb, Verb::ReplaceField { .. })
                && target.as_ref().is_some_and(|e| e.value.as_deref() != Some(""));
            let what = literal.as_deref().map(quoted).unwrap_or_default();
            let that = own.clone().unwrap_or_else(|| "that box".into());
            let into = if target.is_some() { format!(" into {that}") } else { lands(obs) };
            let went = if target.is_some() { format!("into {seen}") } else { "at the cursor".into() };
            (format!("Typing “{text}”"),
             if over { format!("Replace what's in {that} with “{text}”?") } else { format!("Type “{text}”{into}?") },
             format!("Typed {what} {went}"))
        }
        Verb::PressKey { keys } => {
            let key = key_label(keys);
            (format!("Pressing {key}"), format!("Press {key}{}?", lands(obs)), format!("Pressed {keys}"))
        }
        _ => return Err("That isn't a step this task can take, so nothing was done.".into()),
    };
    Ok(Step { verb, target, item, literal, doing, ask, done })
}

/// How far opening a Finder item has come.
enum Opening {
    /// It is the one thing selected: ⌘↓ opens it, as the person would.
    Open,
    /// It has to be selected first.
    Select,
}

/// How to open `target`, shown in a Finder window: selected with a click, then opened with the key for it. Whatever is
/// selected is what the key opens, so it goes only while the look says that is this item, or
/// while it doesn't say and the helper saw the click change this very row (`picked`). A click by itself proves nothing.
fn opening(obs: &Observation, target: &str, finder: bool, picked: Option<&str>) -> Result<(Opening, String), String> {
    let e = obs.elements.iter().find(|e| e.element_ref == target).ok_or("That ref isn't in the current list, so nothing was done.")?;
    if !finder { return Err("Only items in a Finder window can be opened this way, so nothing was done. Open it the way this app does.".into()) }
    let name = called(obs, e).to_string();
    if name.is_empty() || e.sidebar { return Err("That isn't an item with a name in this folder, so nothing was done. Click it instead.".into()) }
    let chosen: Vec<&str> = obs.elements.iter().filter(|x| x.selected && !x.sidebar).map(|x| called(obs, x)).collect();
    // A row and its cell both say they are selected.
    let mine = |n: &&str| *n == name;
    let ready = if chosen.is_empty() { picked.is_some_and(|p| p.starts_with(&name)) } else { chosen.iter().all(mine) };
    // Two items of one name: only the one on this row counts.
    let twins = obs.elements.iter().filter(|x| x.selected && !x.sidebar && called(obs, x) == name).any(|x| {
        let (top, bottom) = (e.frame[1], e.frame[1] + e.frame[3]);
        x.frame[1] >= bottom || x.frame[1] + x.frame[3] <= top
    });
    Ok((if ready && !twins { Opening::Open } else { Opening::Select }, name))
}

/// The same act on the same thing, however it was aimed: in the same place, and by name alone. A key or typing at the
/// cursor acts on whatever has the keyboard, so the Return that ends a name is not the one that began it.
fn act_id(step: &Step, obs: &Observation) -> (String, String) {
    let on = step.target.as_ref().or_else(|| focused(obs).filter(|_| hands_on(&step.verb)));
    let what = match &step.verb {
        Verb::Click { .. } | Verb::ClickAt { .. } => "click".to_string(),
        Verb::Scroll { direction, .. } => format!("scroll {direction:?}"),
        Verb::PressKey { keys } => format!("key {keys}"),
        _ => format!("type {}", step.literal.as_deref().unwrap_or_default()),
    };
    let name = format!("{what}\u{1f}{}", on.map(box_key).unwrap_or_default());
    (format!("{name}\u{1f}{:?}", on.map(|e| e.frame)), name)
}

/// It goes to whatever has the keyboard.
fn hands_on(verb: &Verb) -> bool {
    matches!(verb, Verb::PressKey { .. } | Verb::NewLine | Verb::TypeText { target: None, .. } | Verb::TypeWords { target: None, .. })
}

/// Where the last step of an answer left the keyboard, for the one that follows it unseen.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Hands {
    /// Where it was on the look the steps were chosen on.
    Kept,
    /// In this box ([`box_key`]).
    On(String),
    /// Somewhere else: a shortcut such as the one for a search box moves it.
    Moved,
    /// Nothing says where: a button may have put it anywhere.
    Lost,
}

impl Hands {
    fn after(self, step: &Step) -> Self {
        match (&step.verb, &step.target) {
            (Verb::Click { .. } | Verb::ClickAt { .. } | Verb::TypeText { .. } | Verb::ReplaceField { .. }, Some(e)) if is_text_box(e) => Self::On(box_key(e)),
            (Verb::TypeText { target: None, .. } | Verb::Scroll { .. }, _) => self,
            (Verb::PressKey { keys }, _) => if super::risk::moves(keys) { self } else { Self::Moved },
            _ => Self::Lost,
        }
    }
    /// Whether it is still where the step counted on. `was`: the look the step was chosen on.
    fn hold(&self, was: &Observation, now: &Observation) -> bool {
        let here = focused(now);
        match self {
            Self::Kept => same_hands(was, now),
            Self::On(key) => here.is_none_or(|e| box_key(e) == *key),
            Self::Moved => here.is_some_and(is_text_box) && !same_hands(was, now),
            Self::Lost => false,
        }
    }
}

/// Everything the person said in this task, read for what it asks for and rules out.
struct Said {
    /// Each message with quoted text as handles, in order.
    messages: Vec<String>,
    /// One for each message, oldest first. The newest that says something about a step decides it, so "now send it" adds
    /// to the request and "no, leave it" takes back.
    rules: Vec<Rules>,
    handles: HashMap<String, String>,
}

impl Said {
    fn read(plan: &Plan) -> Self {
        let mut all = plan.request.clone();
        for (text, _) in &plan.told { all.push(BREAK); all.push_str(text); }
        let (masked, values) = super::super::protocol::extract_literals(&all);
        let messages: Vec<String> = masked.split(BREAK).map(|m| m.trim().to_string()).collect();
        // Each is read by itself, so a quote left open can't pull one message's words into another.
        let own = |text: &str| super::super::protocol::extract_literals(text);
        let (request, quoted) = own(&plan.request);
        let mut rules = vec![Rules::read(&request, &quoted)];
        for (text, question) in &plan.told {
            let (message, quoted) = own(text);
            rules.push(match question {
                Some(asked) if asked.priced => Rules::quote_reply(&message, &quoted),
                Some(asked) => Rules::answer(&message, &quoted, &asked.text),
                None => Rules::read(&message, &quoted),
            });
        }
        let handles = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
        Self { messages, rules, handles }
    }
    fn goal(&self) -> String { self.messages.join("\nThen the person said: ") }
    /// The person's own words, from one message: never glued together across two.
    fn quote(&self, words: &str) -> Option<String> { self.messages.iter().rev().find_map(|m| said(m, words)) }
}

/// The window now bound belongs to this app. `Some(false)`: nothing usable is bound yet.
async fn settled(run: &Run, gen: u64, bundle: &str) -> Option<bool> {
    let mut target = run.target.clone();
    let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
        .await.ok().and_then(|r| r.ok().map(|v| *v == Some(true))).unwrap_or(false);
    run.alive(gen)?;
    Some(bound && run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(bundle)))
}

/// Open an app, or bring it forward. `Some(Err)` is what to tell the planner; `None` means the goal ended.
async fn open_app(run: &Run, gen: u64, said: &Said, asked: &str) -> Option<Result<String, String>> {
    let quoted_name = said.handles.values().find(|v| v.trim().eq_ignore_ascii_case(asked.trim())).cloned();
    let name = quoted_name.or_else(|| said.quote(asked)).unwrap_or_else(|| asked.trim().to_string());
    let not = |why: &str| Some(Err(format!("Not allowed: {why}. It wasn't opened.")));
    if let Risk::Never(why) = risk::open_app(&said.rules, &name) { return not(why) }
    let resolved = run.rpc.resolve_app(&name.to_ascii_lowercase()).await;
    run.alive(gen)?;
    let (bundle, app) = match &resolved {
        Ok(v) => match (v["bundle_id"].as_str(), v["app"].as_str().and_then(app_label)) {
            (Some(b), Some(n)) if !b.is_empty() && b.len() <= 255 => (b.to_string(), n),
            _ => return Some(Err("That app couldn't be verified, so it wasn't opened.".into())),
        },
        Err(RpcError::Refused(c)) if c == "target_refused" => return Some(Err("That app is off limits. It wasn't opened.".into())),
        Err(RpcError::Refused(c)) if c == "app_ambiguous" => return Some(Err("More than one app has that name, so none was opened.".into())),
        Err(RpcError::Closed) => return None,
        Err(_) => return Some(Err("No installed app has that name.".into())),
    };
    if run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&bundle))
        && *run.target.borrow() == Some(true) {
        return Some(Err(format!("{app} is already the app in front.")));
    }
    // The app that opens decides, not the name the planner gave.
    if let Risk::Never(why) = risk::open_app(&said.rules, &app) { return not(why) }
    match handoff(run, gen, json!({"app_bundle":bundle}), &format!("Open {app}?"), "launch").await? {
        Handoff::Front => {}
        Handoff::Refused => return Some(Err(format!("{app} couldn't be opened."))),
        _ => return Some(Err(format!("{app} was asked to open but isn't in front. Look at the windows before trying again."))),
    }
    (run.rebind)();
    if settled(run, gen, &bundle).await? { Some(Ok(format!("Opened {app}."))) }
    else { Some(Err(format!("{app} was opened, but its window couldn't be used yet."))) }
}

/// Bring one listed window forward and work in it. The window is found again right before, by what it is.
async fn switch_window(run: &Run, gen: u64, said: &Said, desk: Option<&Desk>, id: &str) -> Option<Result<String, String>> {
    let Some((desk, shown)) = desk.and_then(|d| d.find(id).map(|w| (d, w.clone()))) else {
        return Some(Err("That window isn't in the list, so nothing was done.".into()));
    };
    if shown.bound && !shown.minimized { return Some(Err("That is already the window you are shown.".into())) }
    let Some(app) = app_label(&shown.app) else { return Some(Err("That window's app has no usable name, so nothing was done.".into())) };
    if let Risk::Never(why) = risk::open_app(&said.rules, &app) { return Some(Err(format!("Not allowed: {why}. Nothing was done."))) }
    let now = run.rpc.desktop(false).await;
    run.alive(gen)?;
    let Some(win) = now.ok().as_ref().and_then(Desk::parse).and_then(|now| desk.same(&now, id)) else {
        return Some(Err("That window is gone or changed, so nothing was done.".into()));
    };
    if let Err(why) = bring(run, gen, &win.bundle, &app, win.pid, win.window).await? { return Some(Err(why)) }
    Some(Ok(format!("Switched to {app}, window {}.", quoted(&win.title))))
}

/// Brings one window forward and binds it. `Some(Err)` is what to tell the planner.
async fn bring(run: &Run, gen: u64, bundle: &str, app: &str, pid: u32, window: u32) -> Option<Result<(), String>> {
    if !forward_window(run, gen, bundle, app, pid, window).await? {
        return Some(Err(format!("{app}'s window couldn't be brought forward.")));
    }
    let hint = super::super::session::TargetHint { pid, bundle: bundle.to_string(), window: Some(window), exact: true };
    if !bind_window(run, gen, hint).await? {
        // Something must be bound to look at. The planner is told it isn't that window.
        (run.rebind)();
        return Some(Err(format!("{app}'s window came forward, but it couldn't be used.")));
    }
    Some(Ok(()))
}

/// The window being worked in is entirely behind others: brought forward under the same rules as switching to it.
/// `Some(false)`: it couldn't be, or the person ruled its app out.
async fn uncover(run: &Run, gen: u64, said: &Said, app: &str) -> Option<bool> {
    let (bundle, pid, window) = {
        let core = run.core.lock().unwrap();
        (core.target_bundle.clone(), core.target_pid, core.target_window)
    };
    let (Some(bundle), Some(pid), Some(window), Some(app)) = (bundle, pid, window, app_label(app)) else { return Some(false) };
    if let Risk::Never(_) = risk::open_app(&said.rules, &app) { return Some(false) }
    Some(bring(run, gen, &bundle, &app, pid, window).await?.is_ok())
}

/// Shows the question and waits: the next thing the person says is the answer.
fn ask_person(run: &Run, gen: u64, text: &str, obs: &Observation) -> Option<()> {
    let displayed = question::question(text);
    if run.is_full_access() && (risk::mentions_price(text) || risk::mentions_price(&displayed)) {
        let quote = (displayed == text).then(|| risk::Quote::from_question(obs, text)).flatten();
        return ask_price(run, gen, &displayed, quote);
    }
    wait_for_words(run, gen, "question", &displayed)
}

fn ask_price(run: &Run, gen: u64, fallback: &str, quote: Option<risk::Quote>) -> Option<()> {
    show_question(run, gen, "question", fallback, true, quote)
}

/// Shows this and waits for the person. The task keeps its place, so what they say next belongs to it. Nothing runs meanwhile.
fn wait_for_words(run: &Run, gen: u64, code: &str, text: &str) -> Option<()> {
    show_question(run, gen, code, text, false, None)
}

fn show_question(run: &Run, gen: u64, code: &str, fallback: &str, priced: bool, quote: Option<risk::Quote>) -> Option<()> {
    let mut text = fallback.to_string();
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None }
        // Install the displayed text and its evidence atomically. A question
        // without intact evidence can collect details, never grant a charge.
        core.plan.question_screen = quote.and_then(|quote| {
            let target = core.target_pid.zip(core.target_window)?;
            let final_order = core.plan.order_review == Some(target) && risk::offers_final_order(fallback);
            let next = core.plan.continued.as_ref().is_some_and(|(t, q)| *t == target && quote.follows_continue(q));
            let prompt = quote.prompt()?;
            let prompt = if final_order || next {
                format!("Only if still unpaid, {}", prompt.replacen("Press", "press", 1))
            } else { prompt };
            if prompt.chars().count() > 100 { return None }
            text = prompt;
            Some(QuestionScreen { target, reply: core.plan.told.len() + 1, quote, final_order })
        });
        if text.is_empty() { text = "I couldn't verify this price. What should I do next?".into() }
        core.plan.question = Some(Question { text: text.clone(), priced });
        drop(run.rpc.fence_start(false, gen, core.intent_revision, None));
    }
    run.deps.activity.log("goal_end", json!({"kind":"steer","code":code}));
    run.emit(phase_event("ready"));
    run.emit(shelf_event("steer", &text));
    None
}

/// The task pauses with a reason and keeps its place. The helper stops watching for the person's input: their first touch
/// of the mouse would put another sentence over the reason.
pub(super) fn pause(run: &Run, gen: u64, code: &str, text: &str) -> Option<()> {
    {
        let core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None }
        drop(run.rpc.fence_start(false, gen, core.intent_revision, None));
    }
    run.deps.activity.log("goal_end", json!({"kind":"warn","code":code}));
    run.emit(shelf_event("warn", text));
    run.emit(phase_event("held"));
    None
}

/// What must still read the same for a click on `e` to go although the window repaints meanwhile, besides `e` itself:
/// the words that say what it acts on. `None`: only the very same picture will do. A list can hand a row's control to
/// another item while it repaints, and one with no words of its own reads the same afterwards.
fn outlasts_repaint(e: &Element, seen: &Observation) -> Option<Vec<String>> {
    let named = !e.label.trim().is_empty() || e.value.as_ref().is_some_and(|v| !v.trim().is_empty());
    let alike = seen.elements.iter().filter(|o| (&o.role, &o.label, &o.value) == (&e.role, &e.label, &e.value)).count();
    let beside: Vec<String> = around(seen, e).iter().map(|x| x.element_ref.clone()).collect();
    (named && alike == 1 && beside.len() <= BESIDE_MAX).then_some(beside)
}
/// The most words the helper reads again right before a click.
const BESIDE_MAX: usize = 12;

/// With no window bound there is nothing to report a takeover, so the task itself waits for the person to stop, as long
/// and as often as after one. False once they press Escape (counted from `since`) or can't be asked. Opening the text
/// field ends the wait: it takes over the generation, like anything else the person asks for.
async fn let_go(run: &Run, gen: u64, since: std::time::Instant) -> Option<bool> {
    {
        let mut core = run.core.lock().unwrap();
        if core.resumes >= super::super::MAX_RESUMES { return Some(false) }
        core.resumes += 1;
    }
    run.deps.activity.log("waiting", json!({"for":"input"}));
    run.emit(shelf_event("status", "Waiting for you to finish"));
    loop {
        tokio::time::sleep(super::super::RESUME_POLL).await;
        run.alive(gen)?;
        let Some(idle) = run.rpc.idle().await else { return Some(false) };
        run.alive(gen)?;
        if idle.escaped_since(since) { return Some(false) }
        if idle.ms >= super::super::RESUME_IDLE_MS { return Some(true) }
    }
}

type Seen = (u64, (u64, u64), std::time::Instant, Observation, Option<&'static str>);
/// Why a look showed nothing.
enum Blind {
    /// It failed this time, with the helper's reason if it gave one.
    Failed(Option<Withheld>),
    /// The window closed.
    Gone,
    /// The window is entirely behind others. Its app's name.
    Covered(String),
}

/// One look at the bound window.
async fn look(run: &Run, gen: u64, step: usize, image: bool, level: Level, profile: Option<&str>) -> Option<Result<Seen, Blind>> {
    let (view, frame) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None }
        let view = core.next_view;
        core.next_view += 1;
        (view, run.rpc.frame())
    };
    let started = std::time::Instant::now();
    let mut observed = run.rpc.observe_for_action(view, image, gen, None, true, None).await;
    let at = std::time::Instant::now();
    run.alive(gen)?;
    if let Ok(raw) = observed.as_mut() { let _ = take_visual_timing(raw, view, image); }
    let image_skip = observed.as_mut().ok().and_then(|raw| take_image_skip_reason(raw, view, image));
    let rpc = match &observed { Ok(_) => "ok".to_string(), Err(e) => rpc_code(e) };
    let closed = matches!(&observed, Err(RpcError::Closed));
    let observation = observed.ok().and_then(|v| parse_observation(v, view));
    run.deps.activity.log("observe", json!({"view":view,"rpc":rpc,"parsed":observation.is_some(),"planned":true,
        "observe_ms":at.duration_since(started).as_millis() as u64,
        "elements":observation.as_ref().map(|o| o.elements.len()),
        "withheld":observation.as_ref().and_then(|o| o.withheld).map(withheld_code)}));
    if closed { run.end(gen, "warn", "observe_failed", "I lost sight of the window"); return None }
    let Some(mut observation) = observation else { return Some(Err(Blind::Failed(None))) };
    if observation.withheld == Some(Withheld::Occluded) { return Some(Err(Blind::Covered(observation.app))) }
    if observation.withheld == Some(Withheld::TargetGone) { return Some(Err(Blind::Gone)) }
    // It was still drawing, or a sheet slid in: nothing was shown to anyone, so this is a look to take again.
    if let Some(Withheld::Incoherent | Withheld::ModalInserted) = observation.withheld { return Some(Err(Blind::Failed(observation.withheld))) }
    if let Some(reason) = observation.withheld {
        run.end(gen, "warn", withheld_code(reason), withheld_sentence(reason));
        return None;
    }
    if !image {
        observation.image = None;
    } else {
        if !(run.deps.profile)(profile).is_some_and(|(_, now, sees)| now == level && sees) {
            run.end(gen, "warn", "screenshots_off", "Window sharing changed. Please try again");
            return None;
        }
        if !observation.image.as_ref().is_some_and(|i| i.format == "jpeg" && !i.base64.is_empty() && i.base64.len() <= 2_000_000) {
            run.deps.activity.log("screenshot_withheld", json!({"step":step,"reason":image_skip.unwrap_or("capture_unavailable_or_withheld")}));
            observation.image = None;
        } else {
            run.deps.activity.log("screenshot_delivered", json!({"step":step,"view":view}));
        }
    }
    Some(Ok((view, frame, at, observation, image_skip)))
}

/// What there is to see while no window is bound: nothing. Only the list of windows says anything.
fn nowhere(run: &Run, gen: u64) -> Option<Seen> {
    let mut core = run.core.lock().unwrap();
    if core.planning_generation != gen { return None }
    let view = core.next_view;
    core.next_view += 1;
    let nothing = Observation { view, scene: 0, app: String::new(), window_title: String::new(), image_size: [1, 1],
        elements: vec![], image: None, withheld: None };
    Some((view, run.rpc.frame(), std::time::Instant::now(), nothing, None))
}

/// A step the model already chose, and the look it chose it on. A retry or a
/// second half of OpenItem keeps the original step's position in the answer.
struct Next { verb: Verb, seen: Observation, frame: (u64, u64), tries: u8, extra: bool }

pub(super) async fn drive(run: &Run, gen: u64, cancel: watch::Receiver<bool>) -> Option<()> {
    let (request, mut challenge) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None }
        core.plan.stage = Stage::Active;
        // An act from before a takeover whose receipt never came stays unproven.
        core.fold_sent();
        // The person may have moved the cursor anywhere since.
        (core.plan.caret, core.plan.picked) = (Caret::Unknown, None);
        // Kept while the task runs, so Continue after a takeover comes back here.
        core.goal = Some(core.plan.goal());
        // A question nobody answered: Continue looks again, and the planner may ask again.
        if core.plan.question.take().is_some() { core.plan.question_screen = None }
        // The answer belongs to this generation only. A takeover followed by
        // Continue needs a fresh question, even if the page happens to match.
        (Said::read(&core.plan), core.plan.question_screen.take())
    };
    run.deps.activity.log("planned", json!({}));
    let said = request;
    let goal = said.goal();
    let mut queue: VecDeque<Next> = VecDeque::new();
    // A verified intermediate step cannot prove an earlier selection from the same answer.
    let mut unverified_prereq = false;
    let mut text_only_notice = None;
    let mut desk: Option<Desk> = None;
    // The display picture is for choosing a window: sent at the start and after the window changes.
    let mut show_display = true;
    let mut last_receipt: Option<Receipt> = None;
    let mut before: Option<u64> = None;
    let (mut stuck, mut rejected, mut moved, mut waits, mut blind, mut covered, mut gone) = (0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8);
    let mut hands = Hands::Kept;
    // The document this task just opened, and the windows there were before it.
    let mut opened: Option<(String, Desk)> = None;
    // The Finder item clicked to open it, until the key for that has gone.
    let mut selecting: Option<String> = None;
    // One more look was taken for what that click selected.
    let mut waited = false;
    let mut acted = false;
    // When the last step changed what is on the screen: a wait counts from there.
    let mut shown: Option<Instant> = None;
    // Work this task did before a takeover, or a handoff the Host verified.
    let resumed = { let core = run.core.lock().unwrap(); !core.plan.sent_acts.is_empty() || core.plan.worked };

    // Only answers from the model count as steps. Looks that failed and steps that found the window moved have limits
    // of their own; `ROUND_LIMIT` is a backstop.
    let (mut step_no, mut voided) = (0usize, 0u8);
    // Escape counts from when the person last asked for this, and then from each time the helper was asked.
    let mut asked = run.core.lock().unwrap().begun;
    for _ in 0..ROUND_LIMIT {
        run.alive(gen)?;
        if step_no >= if run.automatic_budget() { MAX_STEPS_AUTOPILOT } else { MAX_STEPS } { break }
        run.emit(phase_event("thinking"));
        let windowless = {
            let mut target = run.target.clone();
            let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some())).await.ok().and_then(|r| r.ok().map(|v| *v));
            run.alive(gen)?;
            bound == Some(Some(false))
        };
        // No window to work in yet (all minimized, or the one in front is off limits). The list may still have one.
        let (config, level, vision, profile) = if windowless { model_ready(run, gen)? } else { ready(run, gen, step_no).await? };
        if queue.is_empty() {
            let listed = run.rpc.desktop(vision && show_display).await;
            run.alive(gen)?;
            // A helper that can't list the windows leaves the planner with the one it is bound to.
            desk = listed.ok().as_ref().and_then(Desk::parse);
            run.deps.activity.log("desktop", json!({"windows":desk.as_ref().map(|d| d.windows.len()),
                "picture":desk.as_ref().is_some_and(|d| d.image.is_some())}));
        }
        // What this task just opened has a window of its own now, in whichever app shows it: the task goes on there.
        if let Some(win) = opened.as_ref().zip(desk.as_ref()).filter(|_| queue.is_empty()).and_then(|((name, was), now)| now.shows(name, was)) {
            opened = None;
            if risk::open_app(&said.rules, &win.app) == Risk::Routine {
                let went = bring(run, gen, &win.bundle, &win.app, win.pid, win.window).await?;
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen { return None }
                core.plan.note(match went { Ok(()) => format!("{} opened in {}, and that window is shown now.", quoted(&win.title), quoted(&win.app)), Err(why) => why });
                core.plan.caret = Caret::Unknown;
                (before, show_display) = (None, true);
                continue;
            }
        }
        let thinking_since = std::time::Instant::now();
        if windowless && desk.as_ref().is_none_or(|d| d.windows.is_empty() && d.apps.is_empty()) {
            // Says why there is no window, and ends.
            ready(run, gen, step_no).await?;
            continue;
        }
        let picture = vision && queue.front().is_none_or(|next| at_of(&next.verb).is_some());
        let looked = if windowless { Ok(nowhere(run, gen)?) } else { look(run, gen, step_no, picture, level, profile.as_deref()).await? };
        if !windowless {
            // The helper tells of a takeover only once it watches a window. An Escape from before that, such as while one
            // was opening, is asked for.
            let since = std::mem::replace(&mut asked, std::time::Instant::now());
            let idle = run.rpc.idle().await;
            run.alive(gen)?;
            if idle.is_none_or(|i| i.escaped_since(since)) {
                return pause(run, gen, "held_input", "Paused while you work · Type to continue");
            }
        }
        let (mut view, mut frame_before, observed_at, mut observation, image_skip) = match looked {
            Ok(seen) => seen,
            Err(Blind::Covered(app)) => {
                queue.clear();
                show_display = true;
                covered += 1;
                // What this task just opened may be what covers it. The list says so in a moment.
                if opened.is_some() && covered == 1 { tokio::time::sleep(LOOK_AGAIN).await; continue }
                if covered > COVERED_LIMIT || !uncover(run, gen, &said, &app).await? {
                    return run.end(gen, "warn", withheld_code(Withheld::Occluded), withheld_sentence(Withheld::Occluded));
                }
                continue;
            }
            Err(Blind::Gone) => {
                gone += 1;
                if gone > GONE_LIMIT { return run.end(gen, "warn", withheld_code(Withheld::TargetGone), withheld_sentence(Withheld::TargetGone)) }
                queue.clear();
                {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation != gen { return None }
                    core.plan.note("The window you were working in has closed. The view shows whichever one is in front now.".into());
                    core.plan.caret = Caret::Unknown;
                }
                (before, show_display) = (None, true);
                (run.rebind)();
                continue;
            }
            Err(Blind::Failed(why)) => {
                blind += 1;
                if blind >= LOOK_LIMIT {
                    return run.end(gen, "warn", why.map_or("observe_failed", withheld_code), why.map_or("I lost sight of the window", withheld_sentence));
                }
                queue.clear();
                tokio::time::sleep(LOOK_AGAIN).await;
                continue;
            }
        };
        (blind, covered) = (0, 0);
        if !windowless { gone = 0 }
        let allow_image = observation.image.is_some();
        if picture && !windowless {
            if allow_image {
                text_only_notice = None;
            } else {
                let reason = image_skip.unwrap_or("unknown");
                if text_only_notice != Some(reason) {
                    run.emit(shelf_event("warn", image_skip_sentence(image_skip)));
                    text_only_notice = Some(reason);
                }
            }
        }
        let screen = fingerprint(&observation);
        if before.replace(screen).is_some_and(|old| old != screen) { stuck = 0 }
        if stuck >= STUCK_LIMIT || rejected >= REJECT_LIMIT {
            return wait_for_words(run, gen, "no_progress", "I'm not getting any further with this, so I stopped. Tell me the next step");
        }

        let live = run.core.lock().unwrap().voice == "live";
        let (verb, mut seen, tries, extra) = if let Some(next) = queue.pop_front() {
            // Chosen before, on an earlier look. It goes only if its control is still the one it was chosen for.
            let current = run.rpc.frame();
            let pixel = at_of(&next.verb).is_some();
            if next.frame.0 != frame_before.0 || frame_before.0 != current.0
                || (live || pixel) && next.frame != current || pixel && next.seen.image.is_none() {
                queue.clear();
                continue;
            }
            let held = !hands_on(&next.verb) || matches!(next.verb, Verb::PressKey { .. }) && hands != Hands::Kept || hands.hold(&next.seen, &observation);
            let Some(verb) = carry(&next.verb, &next.seen, &observation, next.frame == current).filter(|_| held) else {
                queue.clear();
                run.core.lock().unwrap().plan.note("The window changed, so a planned step was dropped. Nothing was done for it.".into());
                continue;
            };
            (verb, None, next.tries, next.extra)
        } else {
            let history = run.core.lock().unwrap().plan.history.clone();
            let rev = run.core.lock().unwrap().intent_revision;
            // Live steering and image decisions must never outlive their scene.
            let native = !allow_image && run.core.lock().unwrap().voice != "live";
            let asked = Asked { step: step_no, view, allow_image, frame_before, observed_at, native, kept: usize::from(moved) };
            let decided = ask_model(run, gen, &config, DecisionRequest {
                goal: goal.clone(),
                intent_revision: rev,
                last_receipt: last_receipt.take(),
                observation: observation.clone(),
                allow_image,
                planned: Some(history),
                desktop: desk.as_ref().map(Desk::for_model),
                desktop_image: desk.as_mut().and_then(|d| d.image.take()).filter(|_| allow_image),
            }, asked, cancel.clone()).await?;
            show_display = false;
            hands = Hands::Kept;
            step_no += 1;
            let Some(decided) = decided else {
                moved += 1;
                if moved > MOVED_LIMIT { return pause(run, gen, "held_moving", "The window keeps changing, so I paused") }
                run.core.lock().unwrap().plan.note("The window changed while you were choosing, so nothing was done.".into());
                show_display = true;
                continue;
            };
            let decision = match decided {
                Ok(decision) => decision,
                // One malformed answer is not the end of a long task: nothing was accepted, so ask again from a fresh look.
                Err(DecisionError::Proposal(code)) if rejected + 1 < REJECT_LIMIT => {
                    eprintln!("[apex-driver] model answer unusable: {code}");
                    run.core.lock().unwrap().plan.note("Your last answer wasn't a valid step, so nothing was done.".into());
                    rejected += 1;
                    continue;
                }
                Err(error) => {
                    if let DecisionError::Proposal(code) = &error { eprintln!("[apex-driver] model answer unusable: {code}"); }
                    return match (error_sentence(&error, acted || resumed), &error) {
                        // The model may answer the next time, or once the person has signed in, so the task keeps its place.
                        (Some(text), DecisionError::SignIn | DecisionError::Timeout | DecisionError::Http(_) | DecisionError::Transport) =>
                            pause(run, gen, "model_error", &format!("{text} · Type to continue")),
                        (Some(text), _) => run.end(gen, "warn", "model_error", text),
                        (None, _) => run.end(gen, "warn", "decisions_off", "Model decisions are switched off"),
                    };
                }
            };
            if decision.proposal.view != view || decision.more.iter().any(|p| p.view != view) {
                return run.end(gen, "warn", "view_changed", "The screen changed before I could act");
            }
            // Only plain acts follow in one answer, and Return only as the very last of them.
            unverified_prereq = false;
            let list: Vec<&Verb> = std::iter::once(&decision.proposal.verb).chain(decision.more.iter().map(|p| &p.verb)).collect();
            let returns = |v: &Verb| matches!(v, Verb::PressKey { keys } if is_return(keys) || submits(keys).is_some());
            if !list[..list.len() - 1].iter().any(|v| returns(v)) {
                queue.extend(decision.more.iter().map(|p| Next { verb: p.verb.clone(), seen: observation.clone(), frame: frame_before, tries: 0, extra: true }));
            }
            (decision.proposal.verb, Some(observation.clone()), 0, false)
        };
        let proposal = Proposal { view, verb, note: None };
        {
            let (verb, role, enabled) = verb_facts(&proposal.verb, &observation);
            let key = if let Verb::PressKey { keys } = &proposal.verb { Some(keys.as_str()) } else { None };
            run.deps.activity.log("decision", json!({"verb":verb,"role":role,"enabled":enabled,"key":key,"planned":true,"extra":extra}));
        }
        // Tells the planner why nothing was sent and lets it choose again, a bounded number of times.
        let refuse = |why: &str, code: &str| {
            run.deps.activity.log("notice", json!({"code":code}));
            run.core.lock().unwrap().plan.note(why.to_string());
        };
        if let Some(at) = at_of(&proposal.verb) {
            let inside = at[0] < observation.image_size[0] && at[1] < observation.image_size[1];
            if !(allow_image && observation.image.is_some() && inside) {
                queue.clear();
                refuse("There was no picture of that spot, so nothing was done.", "at_without_screenshot");
                rejected += 1;
                continue;
            }
        }
        if windowless {
            // The helper watches for the person's input around a window. With none, ask it before doing anything.
            let since = std::mem::replace(&mut asked, std::time::Instant::now());
            let idle = run.rpc.idle().await;
            run.alive(gen)?;
            let escaped = idle.as_ref().is_none_or(|i| i.escaped_since(since));
            if escaped || idle.is_none_or(|i| u128::from(i.ms) < thinking_since.elapsed().as_millis()) {
                if escaped || !let_go(run, gen, since).await? {
                    return pause(run, gen, "held_input", "Paused while you work · Type to continue");
                }
                // What the model saw may be gone, so it looks again.
                queue.clear();
                show_display = true;
                continue;
            }
            if matches!(proposal.verb, Verb::Finish { .. }) && !acted && !resumed {
                queue.clear();
                refuse("There is no window to see whether that is done. Switch to one from the list or open an app.", "no_window");
                rejected += 1;
                continue;
            }
        }
        match &proposal.verb {
            Verb::Finish { .. } => {
                return if run.core.lock().unwrap().unproven {
                    run.end(gen, "warn", "finish_unconfirmed", "That looks done, but I couldn't confirm every step. Give it a quick look")
                } else if !acted && !resumed {
                    // Never a claim of work: the planner only says the window already shows it.
                    run.end(gen, "status", "finish_unchanged", "That already looks done, so I didn't change anything")
                } else {
                    run.end(gen, "status", "finish", "All done")
                };
            }
            Verb::Ask { reason, .. } => return ask_person(run, gen, ask_sentence(*reason), &observation),
            Verb::AskPerson { question } => {
                // The Host may already have asked about this very step when
                // the planner proposed it. Don't ask twice for one answer.
                if challenge.as_ref().is_some_and(|q| said.rules.last().is_some_and(|r| r.accepts_quote(q.final_order))
                    && question::question(question) == *question
                    && risk::Quote::from_question(&observation, question).as_ref() == Some(&q.quote)) {
                    refuse("The person already answered this price question. Choose the matching control or stop.", "already_answered");
                    rejected += 1;
                    continue;
                }
                return ask_person(run, gen, question, &observation);
            }
            Verb::NotFound { what } => {
                let place = plain_label(&observation.window_title).or_else(|| app_label(&observation.app)).unwrap_or_else(|| "that window".into());
                return wait_for_words(run, gen, "not_found", &question::missing(&said.messages.join(" "), what, &place));
            }
            Verb::Stop { reason } => return run.end(gen, "status", "stop", stop_sentence(*reason)),
            Verb::Point { target } => return run.end(gen, "status", "point", &point_sentence(target, &observation)),
            Verb::Wait { seconds, .. } => {
                waits += 1;
                if waits > WAIT_LIMIT { rejected = REJECT_LIMIT }
                let seconds = u64::from(*seconds).clamp(1, 10);
                tokio::time::sleep_until((shown.unwrap_or_else(Instant::now) + Duration::from_secs(seconds)).into()).await;
                shown = Some(Instant::now());
                let place = plain_label(&observation.window_title).map(|t| format!(" on {}", quoted(&t))).unwrap_or_default();
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen { return None }
                core.plan.note(format!("Waited {seconds} second{}{place}.", if seconds == 1 { "" } else { "s" }));
                continue;
            }
            Verb::Inspect { target } => {
                if inspect(run, gen, view, &observation, target, level).await? { return None }
                queue.clear();
                refuse("That can't be adjusted by dragging.", "not_adjustable");
                rejected += 1;
                continue;
            }
            _ => {}
        }
        if !((run.deps.caps)().supervised && level == Level::Supervised) {
            return run.end(gen, "warn", "needs_supervised", "I can show you where, but clicking needs supervised mode");
        }
        if let Verb::OpenApp { .. } | Verb::SwitchWindow { .. } = &proposal.verb {
            let went = match &proposal.verb {
                Verb::SwitchWindow { window } => switch_window(run, gen, &said, desk.as_ref(), window).await?,
                Verb::OpenApp { name } => open_app(run, gen, &said, name).await?,
                _ => return None,
            };
            queue.clear();
            show_display = true;
            match went {
                Ok(opened) => {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation != gen { return None }
                    core.plan.note(opened);
                    core.plan.caret = Caret::Unknown;
                    core.plan.worked = true;
                    acted = true;
                    shown = Some(Instant::now());
                    (stuck, rejected, waits) = (0, 0, 0);
                    before = None;
                }
                Err(why) => {
                    // Another window may have come forward, or be the one bound now.
                    run.core.lock().unwrap().plan.caret = Caret::Unknown;
                    before = None;
                    refuse(&why, "app_not_opened");
                    rejected += 1;
                }
            }
            continue;
        }

        if windowless {
            queue.clear();
            refuse("There is no window to do that in yet. Switch to one from the list or open an app.", "no_window");
            rejected += 1;
            continue;
        }
        // The model took seconds. Aim its step at what is there now, and judge that.
        let mut verb = proposal.verb;
        // An answer that never made sense for what the model was shown isn't a window that changed.
        if seen.is_some() {
            if let Err(why) = resolve(verb.clone(), &observation, &said) {
                queue.clear();
                refuse(&why, "step_unusable");
                rejected += 1;
                continue;
            }
        }
        if let Some(old) = seen.take() {
            let picture = allow_image && matches!(verb, Verb::ClickAt { .. } | Verb::ScrollAt { .. } | Verb::TypeTextAt { .. });
            let looked = look(run, gen, step_no, picture, level, profile.as_deref()).await?.ok();
            let aimed = looked.filter(|(_, _, _, fresh, _)| !hands_on(&verb) || same_hands(&old, fresh)).and_then(|(v, f, _, fresh, _)| {
                let current = run.rpc.frame();
                let still = frame_before == f && f == current;
                if frame_before.0 != f.0 || f.0 != current.0 || !still && (live || picture) || picture && fresh.image.is_none() { return None }
                carry(&verb, &old, &fresh, still).map(|aimed| (v, f, fresh, aimed))
            });
            let Some(aimed) = aimed else {
                // Each of these cost an answer from the model, so fewer are allowed than plain repaints.
                moved += MISSED;
                queue.clear();
                if moved > MOVED_LIMIT { return pause(run, gen, "held_moving", "The window keeps changing, so I paused") }
                refuse("The window changed before that step, so nothing was done. Choose again from what is there now.", "moved");
                continue;
            };
            (view, frame_before, observation, verb) = aimed;
        }
        let screen = fingerprint(&observation);
        let wanted = verb.clone();
        // "Open this" is a click that selects it and then the key that opens what is selected, each judged and looked at
        // by itself. The name decides whether it may be opened at all, before anything is touched.
        let mut opens: Option<(Opening, Element, Vec<String>)> = None;
        if let Verb::OpenItem { target } = &verb {
            let (finder, picked) = {
                let core = run.core.lock().unwrap();
                (core.target_bundle.as_deref() == Some("com.apple.finder"), core.plan.picked.clone().filter(|_| core.plan.picked_seen))
            };
            let blank = !observation.elements.iter().any(|e| e.selected && !e.sidebar);
            match (opening(&observation, target, finder, picked.as_deref()), super::find_element(&observation, target)) {
                // Finder can take a moment to show what the click selected.
                (Ok((Opening::Select, name)), _) if blank && selecting.as_ref() == Some(&name) && !std::mem::replace(&mut waited, true) => {
                    queue.clear();
                    queue.push_front(Next { verb: wanted, seen: observation, frame: frame_before, tries: 0, extra });
                    tokio::time::sleep(LOOK_AGAIN).await;
                    continue;
                }
                // One click is enough to select it. A list that keeps something else selected isn't clicked again and again.
                (Ok((Opening::Select, name)), _) if selecting.as_ref() == Some(&name) => {
                    (selecting, stuck) = (None, stuck + 1);
                    queue.clear();
                    let why = if blank { "the window doesn't show what is selected" } else { "something else is still selected" };
                    refuse(&format!("{} was clicked, but {why}, so nothing was opened.", quoted(&name)), "not_selected");
                    rejected += 1;
                    continue;
                }
                (Ok((how, name)), Some(e)) => {
                    let words = row_words(&observation, e).iter().map(|w| w.to_string()).collect();
                    let item = Element { label: name, value: None, ..e.clone() };
                    let next = match how { Opening::Open => Verb::PressKey { keys: "cmd+down".into() }, Opening::Select => Verb::Click { target: target.clone() } };
                    opens = Some((how, item, words));
                    verb = next;
                }
                (Err(why), _) => { queue.clear(); refuse(&why, "step_unusable"); rejected += 1; continue }
                _ => { queue.clear(); refuse("That ref isn't in the current list, so nothing was done.", "step_unusable"); rejected += 1; continue }
            }
        }
        let mut step = match resolve(verb, &observation, &said) {
            Ok(step) => step,
            Err(why) => { queue.clear(); refuse(&why, "step_unusable"); rejected += 1; continue }
        };
        let (bundle, window, proved) = {
            let core = run.core.lock().unwrap();
            (core.target_bundle.clone(), core.target_window, core.plan.caret.clone())
        };
        let caret = proved.now(&observation);
        let (id, name) = act_id(&step, &observation);
        let (typed_before, wrote, done, picked, follows) = {
            let plan = &run.core.lock().unwrap().plan;
            (plan.typed, plan.wrote.clone(), plan.done.clone(), plan.picked.clone().filter(|_| plan.picked_seen || bundle.as_deref() != Some("com.apple.finder")), plan.sent_acts.last().zip(plan.done.last()).is_some_and(|((last, _), d)| *last == d.id))
        };
        let full_access = run.is_full_access();
        let scene = Scene { full_access, obs: &observation, bundle: bundle.as_deref(), caret: &caret, typed: typed_before,
            wrote: wrote.as_ref().filter(|(w, _)| *w == window).map(|(_, b)| b.as_str()), done: &done, follows, picked: picked.as_deref() };
        // A list's row often has no name of its own: the words in it say what a press picks.
        let words = step.target.as_ref().filter(|_| matches!(step.verb, Verb::Click { .. } | Verb::ClickAt { .. }))
            .map(|e| row_words(&observation, e)).unwrap_or_default();
        let (mut verdict, mut pressed) = match &step.target {
            Some(e) if !words.is_empty() => { let (verdict, why) = risk::row(&said.rules, e, &words, &scene, &id); (verdict, Some(why)) }
            target => (risk::judge(&said.rules, &step.verb, target.as_ref(), &scene, &id), None),
        };
        if let Some((how, item, words)) = &opens {
            let open = risk::open_item(&said.rules, item, words);
            // Selecting it is harmless, and useless when it may not be opened.
            if matches!(how, Opening::Open) || matches!(open.risk, Risk::Never(_)) { (verdict, pressed) = (open, None) }
            if matches!(how, Opening::Open) {
                step.doing = "Opening it".into();
                step.done = format!("Opened {}", quoted(&item.label));
                step.item = item.label.clone();
            }
        }
        if risk::app_out(&said.rules, &observation.app) { verdict = Verdict::from(Risk::Never("the person said not to use that app")) }
        let mut needs_prereq = risk::requires_verified_prereq(&step.verb, step.target.as_ref());
        // A row or group is pressed at its middle, where a control of its own may sit: that one counts too.
        if let (Verb::Click { .. }, Some(e)) = (&step.verb, &step.target) {
            let [x, y, w, h] = e.frame;
            let middle = [x + w / 2, y + h / 2].map(|v| u32::try_from(v).unwrap_or(0));
            if let Some(inner) = admission::innermost(&observation, middle).filter(|i| i.element_ref != e.element_ref) {
                // Plain words in a row, like a file's date, and the blank part of one are no control of their own.
                let plain = matches!(e.role.as_str(), "AXRow" | "AXCell" | "AXOutlineRow")
                    && (inner.role == "AXStaticText" && inner.actions.is_empty() || inner.role == "AXCell" && inner.label.trim().is_empty());
                if !plain {
                    verdict = verdict.worst(risk::judge(&said.rules, &step.verb, Some(inner), &scene, &id));
                    needs_prereq |= risk::requires_verified_prereq(&step.verb, Some(inner));
                    pressed = Some(says(inner).to_string());
                } else if words.is_empty() && !says(inner).is_empty() {
                    verdict = verdict.worst(risk::row(&said.rules, e, &[says(inner)], &scene, &id).0);
                }
            }
        }
        // The person asked for it once, and the first click may well have worked, wherever the control is now.
        if let (Risk::Routine, Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) = (verdict.risk, &step.verb, &step.target) {
            let before = format!("{name}\u{1f}");
            if !risk::harmless_twice(e) && run.core.lock().unwrap().plan.sent_acts.iter().any(|(act, _)| act.starts_with(&before)) {
                verdict = Verdict::from(risk::TWICE);
            }
        }
        let mut order_entry = false;
        let direct = step.target.as_ref().filter(|e| pressed.is_none() && matches!(step.verb, Verb::Click { .. }) && e.role == "AXButton");
        let mut continued = None;
        let reply = {
            let core = run.core.lock().unwrap();
            let plan = &core.plan;
            if challenge.as_ref().is_some_and(|q| Some(q.target) != core.target_pid.zip(window) || q.reply != plan.told.len()) {
                challenge = None;
            }
            plan.told.last().is_some_and(|(_, q)| q.as_ref().is_some_and(|q| q.priced))
        };
        let payment = verdict.risk == Risk::Ask || verdict.key.as_deref() == Some("pay");
        let committing = matches!(step.verb, Verb::Click { .. } | Verb::ClickAt { .. })
            || matches!(&step.verb, Verb::PressKey { keys } if is_return(keys) || submits(keys).is_some());
        if full_access && reply && (payment || committing) {
            // Any priced answer, including a non-answer or a quote that could
            // not be bound, is checked even if the new control looks routine.
            let allowed = challenge.as_ref().zip(direct).is_some_and(|(q, button)| {
                let reviewed = q.final_order && risk::final_order(&button.label)
                    && risk::order_review_screen(&observation) && done.last().is_some_and(|d| d.key == "pay");
                let next = done.last().is_some_and(|d| d.key == "pay") && run.core.lock().unwrap().plan.continued
                    .as_ref().is_some_and(|(target, previous)| *target == q.target && q.quote.follows_continue(previous));
                let history = if reviewed || next { &done[..done.len()-1] } else { &done };
                risk::can_quote(verdict.risk) && said.rules.last().is_some_and(|r| r.accepts_quote(reviewed))
                    && q.quote.matches(&observation, button)
                    && risk::quote_allowed(&q.quote, &said.rules[..q.reply], history, &button.label, &observation)
            });
            if allowed && direct.is_some_and(|e| e.label.eq_ignore_ascii_case("continue")) {
                continued = challenge.as_ref().map(|q| (q.target, q.quote.clone()));
            }
            verdict = if allowed { risk::pay() } else {
                Verdict::from(Risk::Never("the reply did not authorize this exact control and price"))
            };
        } else if full_access && (payment || risk::missing_consent(verdict.risk)) {
            let outer = step.target.as_ref().map(|e| e.label.as_str());
            let label = pressed.as_deref().or(outer);
            let holder = outer.filter(|s| Some(*s) != label && risk::may_pay(&step.verb, step.target.as_ref(), &observation, true));
            order_entry = direct.is_some() && label.is_some_and(|s| s.eq_ignore_ascii_case("buy now"))
                && !observation.elements.iter().any(|e| risk::final_order(&e.label));
            let refusal = |target| risk::payment_refusal(&said.rules, &done, target, &observation);
            if let Some(why) = refusal(label).or_else(|| holder.and_then(|s| refusal(Some(s)))) {
                if !extra && !unverified_prereq && risk::can_quote(verdict.risk) {
                    if let Some(button) = direct {
                        if let Some(q) = risk::Quote::for_button(&observation, button).filter(|q| q.prompt().is_some()
                            && q.matches(&observation, button) && risk::quote_allowed(q, &said.rules, &done, &button.label, &observation)) {
                            return ask_price(run, gen, "", Some(q));
                        }
                    }
                }
                verdict = Verdict::from(Risk::Never(why));
            } else if payment {
                let navigating = label.is_some_and(risk::checkout_navigation) && holder.is_none_or(risk::checkout_navigation);
                verdict.risk = Risk::Ask;
                verdict.key = Some(if navigating { "checkout" } else { "pay" }.into());
            }
        }
        let risk = verdict.risk;
        needs_prereq |= risk != Risk::Routine;
        run.deps.activity.log("risk", json!({"risk":match risk { Risk::Routine => "routine", Risk::Asked => "asked", Risk::Ask => "ask", Risk::Never(_) => "never" },
            "full_access":full_access,"needs_prereq":needs_prereq}));
        if let Risk::Never(why) = risk {
            queue.clear();
            refuse(&format!("Not allowed: {why}. Nothing was done."), "ruled_out");
            rejected += 1;
            continue;
        }
        // Outside Full Access, only a routine act or the key after verified typing can follow.
        // No mode can carry a consequential step past an unverified prerequisite.
        let ends = matches!((&step.verb, &caret), (Verb::PressKey { .. }, Caret::Text(_)));
        let can_follow = full_access || risk == Risk::Routine || risk == Risk::Asked && ends;
        if extra && (!can_follow || unverified_prereq && needs_prereq) {
            queue.clear();
            run.core.lock().unwrap().plan.note("The rest of your last answer was not done. Choose the next step from what is there now.".into());
            continue;
        }
        let typed = matches!(step.verb, Verb::TypeText { .. }) && step.target.as_ref().is_none_or(|e| e.value.as_deref() != Some(""));
        // An act whose outcome was never proven is not sent again: one with an effect of its own ever, text that could go
        // in twice ever, any other until the window shows something new.
        let (acts, many) = (risk != Risk::Routine, verdict.many);
        let once = acts && !verdict.more;
        if run.core.lock().unwrap().plan.too_late(&id, &name, screen, once, acts && !many, typed) {
            queue.clear();
            refuse("That was already tried once and couldn't be confirmed, so it wasn't done again.", "not_repeated");
            rejected += 1;
            continue;
        }
        let again = if matches!(step.verb, Verb::PressKey { .. } | Verb::Scroll { .. }) { SAME_KEY } else { SAME_CLICK };
        if run.core.lock().unwrap().plan.sent_acts.iter().filter(|(act, on)| *act == id && *on == screen).count() >= again {
            queue.clear();
            refuse("That was already done more than once here without getting further, so it wasn't done again.", "circling");
            rejected += 1;
            continue;
        }
        let automatic = run.automatic_budget();
        if !run.core.lock().unwrap().room_for_effects(automatic, 1) {
            run.alive(gen)?;
            run.deps.activity.log("goal_end", json!({"kind":"status","code":"budget_limit"}));
            run.emit(shelf_event("status", "That's my limit for this session"));
            run.emit(ended_event("finished"));
            return None;
        }
        let ready_step = Proposal { view, verb: step.verb.clone(), note: None };
        let Some(bound) = admission::Bound::planned(&ready_step, &observation) else {
            queue.clear();
            refuse("That target isn't clear enough to act on, so nothing was done.", "step_unbound");
            rejected += 1;
            continue;
        };
        // An approval holds only for the very window it was asked on, so none is asked on one that has changed already.
        if risk == Risk::Ask && run.rpc.frame() != frame_before {
            moved += 1;
            queue.clear();
            if moved > MOVED_LIMIT { return pause(run, gen, "held_moving", "The window keeps changing, so I paused") }
            if tries < AIM_LIMIT {
                queue.push_front(Next { verb: wanted, seen: observation, frame: frame_before, tries: tries + 1, extra });
            }
            continue;
        }
        // The person approves what is really pressed, by its own name.
        if let Some(name) = pressed.filter(|_| risk == Risk::Ask) {
            let holder = step.target.as_ref().map_or("", |e| e.label.trim());
            if !name.is_empty() {
                step.ask = format!("{} {}?", "Click", quoted(&name));
            } else if !holder.is_empty() {
                step.ask = format!("Click the control in {}?", quoted(holder));
            }
        }
        let scroll = matches!(step.verb, Verb::Scroll { .. });
        let asked = verdict.key.clone().map(|key| Done { key, at: said.rules.len() - 1, id: id.clone(), sure: scene.sure(None), confirms: verdict.confirms });
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None }
            core.pending_scroll = scroll;
            core.plan.pending = Some((Sent { id, name, screen, lost: true, asked }, step.done.clone()));
        }
        // Only a step that does nothing by itself, or that is undone by the same press, goes although the window repaints. What
        // the others act on, like a selection or a draft, may be the very thing that changed.
        let lasts = risk == Risk::Routine || risk == Risk::Asked && verdict.key.as_deref().is_some_and(risk::undone_again);
        let beside = step.target.as_ref().filter(|_| lasts).and_then(|e| outlasts_repaint(e, &observation));
        challenge = None;
        let receipt = confirm_and_act(run, gen, view, Dispatch::Planned(bound, risk == Risk::Ask, beside), &step.doing, &step.ask,
            step.literal.as_deref(), None, false, frame_before, None).await;
        let receipt = receipt?;
        let confirmed = receipt.status == ReceiptStatus::Verified && receipt.effects >= 1;
        let shifted: bool;
        let delivered = receipt.effects >= 1 || matches!(receipt.status, ReceiptStatus::Verified | ReceiptStatus::Uncertain);
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None }
            core.settle_sent(scroll, confirmed, delivered);
            if receipt.effects == 1 && matches!(receipt.status, ReceiptStatus::Verified | ReceiptStatus::NotChecked) {
                if order_entry { core.plan.order_review = core.target_pid.zip(window) }
                core.plan.continued = continued;
            }
            if delivered || confirmed { acted = true }
            if delivered && !scroll {
                core.plan.picked_seen = confirmed;
                let row = step.target.as_ref().filter(|e| matches!(step.verb, Verb::Click { .. } | Verb::ClickAt { .. }) && matches!(e.role.as_str(), "AXRow" | "AXCell" | "AXOutlineRow" | "AXImage" | "AXStaticText"));
                core.plan.picked = row.map(|e| format!("{} {}", step.item, row_words(&observation, e).join(" ")));
            }
            if delivered && matches!(step.verb, Verb::TypeText { .. } | Verb::ReplaceField { .. })
                && !step.target.as_ref().is_some_and(super::risk::lookup_box) { core.plan.typed = true }
            if delivered && verdict.key.as_deref().is_some_and(|k| matches!(k, "send" | "discard")) { (core.plan.typed, core.plan.wrote) = (false, None) }
            if confirmed && matches!(step.verb, Verb::TypeText { .. } | Verb::ReplaceField { .. }) {
                // The box typed in, by name or as the one that has the keyboard. Where it held other words before, they aren't only
                // the person's now.
                let into = step.target.as_ref().or_else(|| focused(&observation));
                let key = match (into, &caret) { (Some(e), _) => Some(box_key(e)), (None, Caret::Text(key)) => Some(key.clone()), _ => None };
                let mixed = matches!(step.verb, Verb::TypeText { .. }) && into.is_some_and(|e| e.value.as_deref().is_some_and(|v| !v.trim().is_empty()))
                    && core.plan.wrote.as_ref().is_none_or(|(w, k)| *w != window || Some(k) != key.as_ref());
                if let Some(key) = key.filter(|_| !mixed && !into.is_some_and(super::risk::lookup_box)).filter(|_| !step.target.as_ref().is_some_and(super::risk::lookup_box)) { core.plan.wrote = Some((window, key)) }
            }
            if confirmed {
                core.resumes_reset();
                core.plan.worked = true;
                // Typing at the cursor went into the box that has the keyboard.
                let box_ = step.target.as_ref().or_else(|| focused(&observation).filter(|_| matches!(step.verb, Verb::TypeText { .. })));
                core.plan.caret = proved.after(&step.verb, box_);
            }
            // `spend` already recorded it as sent and unconfirmed; the receipt settles it.
            let nothing_sent = !delivered && matches!(receipt.status, ReceiptStatus::Stale | ReceiptStatus::Refused);
            shifted = nothing_sent && (receipt.status == ReceiptStatus::Stale || super::explain::retryable(&receipt.detail));
            // Named controls are told apart by the words beside them, and some of those never stop changing.
            let restless = shifted && tries >= AIM_LIMIT && matches!(step.verb, Verb::Click { .. });
            core.plan.settle(confirmed || nothing_sent, receipt.status == ReceiptStatus::Uncertain, nothing_sent, match receipt.status {
                _ if confirmed => Some(format!("{}.", step.done)),
                _ if restless => Some(format!("{}: not done, because the window or the words beside it keep changing. Use a key, a menu or another control.", quoted(&step.item))),
                ReceiptStatus::Stale if nothing_sent => Some("The window changed before the last step, so nothing was done.".into()),
                ReceiptStatus::Refused if nothing_sent => Some(format!("This couldn't be done, and nothing was sent: {}.{}", step.done,
                    super::explain::explain(&receipt.detail).map(|why| format!(" {why}")).unwrap_or_default())),
                _ => None,
            });
            if nothing_sent { rejected += u8::from(!shifted) } else { rejected = 0 }
        }
        if delivered {
            hands = hands.after(&step);
            // Selected: the same step again now opens it.
            selecting = opens.as_ref().filter(|(how, ..)| matches!(how, Opening::Select)).map(|(_, item, _)| item.label.clone());
            waited = false;
            if selecting.is_some() {
                queue.push_front(Next { verb: wanted.clone(), seen: observation.clone(), frame: frame_before, tries: 0, extra });
            }
            if let (Some((Opening::Open, ..)), Some(desk)) = (&opens, desk.clone()) {
                opened = Some((step.item.clone(), Desk { image: None, ..desk }));
                show_display = true;
            } else {
                opened = None;
            }
        }
        match receipt.status {
            _ if confirmed => (stuck, moved, waits) = (0, 0, 0),
            // A later verified step proves only itself. Keep this until a fresh model answer.
            ReceiptStatus::NotChecked if receipt.effects >= 1 && !queue.is_empty() && same_place(&observation, &queue[0].seen) => {
                unverified_prereq = true;
                (moved, waits) = (0, 0);
            }
            // Delivery may be partial: pause for the person, never go on by itself.
            ReceiptStatus::Uncertain => {
                drop(run.rpc.fence_start(false, gen, run.core.lock().unwrap().intent_revision, None));
                return held(run, gen);
            }
            ReceiptStatus::Refused if receipt.detail.starts_with("fence_closed") || receipt.detail.starts_with("not_approved") =>
                return run.end(gen, "warn", "act_refused", "I wasn't able to do that"),
            // Nothing was sent. The same step is aimed again a few times, then the model chooses afresh. What the
            // person approved is never aimed anywhere else: it is asked again.
            _ if shifted => {
                moved += 1;
                queue.clear();
                if moved > MOVED_LIMIT { return pause(run, gen, "held_moving", "The window keeps changing, so I paused") }
                if risk == Risk::Ask {
                    voided += 1;
                    if voided >= VOIDED_LIMIT { return pause(run, gen, "held_moving", "The window keeps changing, so I paused") }
                }
                if risk != Risk::Ask && tries < AIM_LIMIT {
                    queue.push_front(Next { verb: wanted, seen: observation, frame: frame_before, tries: tries + 1, extra });
                }
            }
            _ => { queue.clear(); stuck += 1 }
        }
        if delivered { (moved, waits, shown) = (0, 0, Some(Instant::now())) }
        if !shifted { voided = 0 }
        last_receipt = Some(receipt);
    }
    wait_for_words(run, gen, "step_limit", "I've taken a lot of steps — tell me what to do next")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent review, 2026-12-22: a mail list hands a row's control to another message while it repaints, and one
    /// Play button can be about another title a moment later.
    #[test]
    fn only_a_control_whose_words_can_be_read_again_outlasts_a_repaint() {
        let e = |r: &str, role: &str, label: &str, value: Option<&str>, y: i64| Element { element_ref: r.into(), role: role.into(), label: label.into(),
            enabled: true, frame: [0, y, 9, 9], value: value.map(Into::into), actions: vec![], sidebar: false, focused: false, selected: false, caret: None, lines: false };
        let seen = Observation { view: 1, scene: 1, app: "A".into(), window_title: "W".into(), image_size: [100, 200], image: None, withheld: None, elements: vec![
            e("e1", "AXRow", "", None, 0), e("e2", "AXTextField", "", Some("Report Final.pdf"), 10), e("e3", "AXButton", "Play", None, 20),
            e("e4", "AXButton", "Open", None, 40), e("e5", "AXButton", "Open", None, 60), e("e6", "AXCell", " ", Some(" "), 80), e("e7", "AXRow", "Play", None, 100)] };
        let got: Vec<_> = seen.elements.iter().map(|x| outlasts_repaint(x, &seen)).collect();
        assert_eq!(got, [None, Some(vec![]), Some(vec!["e2".to_string(), "e4".to_string()]), None, None, None, Some(vec![])]);
    }

    #[test]
    fn only_the_persons_own_words_can_be_typed() {
        let request = "Search YouTube for Jazz Piano trio, then open the second one";
        assert_eq!(said(request, "jazz piano trio").as_deref(), Some("Jazz Piano trio"), "their spelling, not the model's");
        assert_eq!(said(request, "Jazz Piano trio,").as_deref(), Some("Jazz Piano trio,"));
        assert_eq!(said("tip them $20 now", "$20").as_deref(), Some("$20"));
        assert_eq!(said("write it's raining", "it’s raining").as_deref(), Some("it's raining"));
        for never_said in ["jazz piano", "jazz piano trios", "piano jazz", "rm -rf", "", " ", "jazz trio", "iano trio"] {
            let want = (never_said == "jazz piano").then_some("Jazz Piano");
            assert_eq!(said(request, never_said).as_deref(), want, "{never_said:?}");
        }
        assert_eq!(said("naïve café plan", "café").as_deref(), Some("café"));
    }

    #[test]
    fn a_handover_needs_a_known_reason_and_nothing_sent() {
        let mut plan = Plan::new("tidy up", 3);
        assert!(!plan.takes_over("access_changed", 3));
        assert!(!plan.takes_over("frame_stale", 3));
        assert!(!plan.takes_over("no_goal", 4), "something was already sent");
        assert!(plan.takes_over("no_goal", 3));
        assert!(!plan.takes_over("no_goal", 3), "once");
        assert!(!Plan::new("  ", 0).takes_over("no_goal", 0));
        let mut later = Plan::new("open Notes and tidy up", 0);
        later.did("Opened Notes.".into(), 1);
        assert!(later.takes_over("no_goal", 1));
        assert_eq!(later.history, ["Opened Notes."]);
    }

    #[test]
    fn a_step_that_never_left_keeps_the_earlier_one_on_record() {
        let act = |id: &str| Sent { id: id.into(), name: id.into(), screen: 1, lost: true, asked: None };
        let mut plan = Plan::new("tidy up", 0);
        plan.pending = Some((act("a"), "Clicked A".into()));
        plan.spend();
        plan.settle(false, false, false, None);
        // B was stopped by a repaint before the helper ever had it.
        plan.pending = Some((act("b"), "Clicked B".into()));
        plan.settle(true, false, true, Some("The window changed before the last step, so nothing was done.".into()));
        assert_eq!(plan.unproven.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(plan.too_late("a", "a", 1, false, false, false), "A is still not repeated");
        assert_eq!((plan.sent_acts.len(), plan.history.len()), (1, 2));
        assert!(plan.history[0].starts_with("Clicked A"));
        // C reached the helper, which sent nothing: it leaves no trace, and A stays.
        plan.pending = Some((act("c"), "Clicked C".into()));
        plan.spend();
        plan.settle(true, false, true, Some("The window changed before the last step, so nothing was done.".into()));
        assert_eq!((plan.unproven.len(), plan.sent_acts.len()), (1, 1));
    }

    #[test]
    fn a_label_never_closes_its_own_quote() {
        assert_eq!(quoted("a” b\n\"c“"), "“a bc”");
        assert_eq!(quoted(&"x".repeat(200)).chars().count(), 62);
    }
}
