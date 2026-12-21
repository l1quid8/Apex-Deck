//! A planned task: a request the Host has no exact command for. The model works out the steps; the Host judges every
//! step by what it does (`risk`), not by how the request was worded, and looks again after each one.
//!
//! Exact commands stay the fast path. When one can't read a request or can't prove its own target, and this goal has
//! sent nothing yet, the request comes here instead of ending ([`Plan::takes_over`]).
//!
//! What never changes: only the bound window, only listed elements, the helper's own live checks, ⌘↵ for anything
//! consequential or unclear (Autopilot included), only the person's own text is typed, one act at a time, and no act
//! whose outcome is unproven is sent again.
use super::risk::{box_key, Caret, Risk, Rules};
use super::*;
use std::hash::{Hash, Hasher};

/// Steps in a row that left the window as it was before the task stops.
const STUCK_LIMIT: u8 = 4;
/// Answers in a row that couldn't be used at all before the task stops, whatever the window did meanwhile.
const REJECT_LIMIT: u8 = 4;
/// Times the window may move between a decision and its act before the task stops.
const MOVED_LIMIT: u8 = 4;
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
    "free_request", "target_missing", "no_goal", "request_unclear", "submit_forbidden", "tail_unclear", "document_unclear", "action_unbound", "action_skipped",
    "step_skipped", "step_mismatch", "click_mismatch", "edit_mismatch", "target_unlisted", "web_source_unconfirmed",
    "source_unsupported", "bad_navigation", "search_site_unclear", "search_unavailable", "search_missing",
    "search_ambiguous", "search_mismatch", "query_unverifiable", "results_unavailable", "results_unclear",
    "selection_missing", "selection_mismatch", "scroll_mismatch", "field_not_found", "player_missing",
    "player_medium_unknown", "playback_unclear",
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
    /// Where the keyboard is, from the last act the helper confirmed.
    caret: Caret,
    /// Something in this task was done and confirmed.
    worked: bool,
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
}

impl Plan {
    pub(in super::super) fn new(request: &str, sent: u32) -> Self {
        Self { request: request.trim().to_string(), sent, ..Default::default() }
    }

    /// Whether this refusal becomes a planned task instead of an ending. Only when the goal sent nothing the Host
    /// didn't verify itself, so nothing is ever done twice.
    pub(in super::super) fn takes_over(&mut self, why: &str, sent: u32) -> bool {
        let yes = self.stage == Stage::Exact && self.sent == sent && !self.request.is_empty() && HANDOVER.contains(&why);
        if yes { self.stage = Stage::Queued }
        yes
    }

    /// Handed over or already planning.
    pub(in super::super) fn planned(&self) -> bool { self.stage != Stage::Exact }

    /// What Continue after a takeover restarts: the whole request, never one exact piece of it.
    pub(in super::super) fn goal(&self) -> Goal {
        Goal { guarded: None, field_state: None, text: self.request.clone(), handles: HashMap::new(), field: None, then: None }
    }

    /// The pending act is going to the helper now.
    pub(in super::super) fn spend(&mut self) {
        self.caret = Caret::Unknown;
        if let Some((sent, line)) = self.pending.take() {
            self.sent_acts.push((sent.id.clone(), sent.screen));
            self.unproven.push(sent);
            self.note(format!("{line}. It isn't confirmed: check the window for its effect, and don't repeat it."));
        }
    }

    /// The receipt of the act just spent. `proven`: it had its effect, or the helper says nothing was sent. `lost`: the
    /// helper couldn't tell whether it went in.
    fn settle(&mut self, proven: bool, lost: bool, line: Option<String>) {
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
    /// be empty, so a second time could double it.
    fn too_late(&self, id: &str, name: &str, screen: u64, asks: bool, typed: bool) -> bool {
        self.unproven.iter().any(|u| u.id == id && (asks || u.screen == screen) || u.name == name && (asks && u.lost || typed))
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
        (&e.role, &e.label, &e.value, e.enabled, e.frame).hash(&mut h);
    }
    h.finish()
}

/// A screen label quoted for the planner: one short line, never able to close its own quote.
fn quoted(label: &str) -> String {
    let clean: String = label.chars().filter(|c| !c.is_control() && !matches!(c, '“' | '”' | '"')).take(60).collect();
    format!("“{}”", clean.trim())
}

/// One step ready to go: what it is, what to say, and what it lands on.
struct Step {
    verb: Verb,
    target: Option<Element>,
    literal: Option<String>,
    doing: String,
    ask: String,
    /// Past tense, for the history.
    done: String,
}

/// Turns the model's step into one the helper can prove: a pixel becomes the listed element under it, and `words`
/// become a value of the person's own. `Err` is what to tell the planner; nothing was sent.
fn resolve(verb: Verb, obs: &Observation, masked: &str, handles: &HashMap<String, String>) -> Result<Step, String> {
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
            literal = Some(said(masked, &words)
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
        if !literal.as_ref().is_some_and(|v| type_text_literal_ok(v) && (!single || v.encode_utf16().count() <= 512)) {
            return Err("That text can't be typed, so nothing was done.".into());
        }
        if target.as_ref().is_some_and(|e| if single { !is_text_box(e) } else { NOT_TEXT_ROLES.contains(&e.role.as_str()) }) {
            return Err("That isn't a box that takes text, so nothing was typed.".into());
        }
    }
    let shown = target.as_ref().and_then(name);
    let seen = target.as_ref().map(|e| quoted(&e.label)).unwrap_or_default();
    let place = |fallback: &str| shown.as_ref().map_or(fallback.to_string(), |l| format!("“{l}”"));
    let (doing, ask, done) = match &verb {
        Verb::Click { .. } | Verb::ClickAt { .. } => {
            // An approval must say so when the control's name can't be shown.
            let role = target.as_ref().map_or("AXButton", |e| e.role.as_str());
            let kind = match role { "AXLink" => "a link", "AXButton" => "a button", "AXImage" => "a picture", _ => "something" };
            (format!("Clicking {}", place("that")), match &shown {
                Some(l) => format!("Click “{l}”?"),
                None => format!("Click {kind} whose name I can't show?"),
            }, format!("Clicked {} {seen}", role.trim_start_matches("AX")))
        }
        Verb::Scroll { direction, .. } => {
            let way = if *direction == Direction::Down { "down" } else { "up" };
            (format!("Scrolling {way}"), format!("Scroll {way}?"), format!("Scrolled {way} in {seen}"))
        }
        Verb::ReplaceField { .. } | Verb::TypeText { .. } => {
            let text = type_preview(literal.as_deref().unwrap_or_default());
            let over = matches!(verb, Verb::ReplaceField { .. })
                && target.as_ref().is_some_and(|e| e.value.as_deref() != Some(""));
            let what = literal.as_deref().map(quoted).unwrap_or_default();
            let into = if target.is_some() { format!(" into {}", place("that box")) } else { String::new() };
            let went = if target.is_some() { format!("into {seen}") } else { "at the cursor".into() };
            (format!("Typing “{text}”"),
             if over { format!("Replace what's in {} with “{text}”?", place("that box")) } else { format!("Type “{text}”{into}?") },
             format!("Typed {what} {went}"))
        }
        Verb::PressKey { keys } => {
            let key = key_label(keys);
            (format!("Pressing {key}"), format!("Press {key}?"), format!("Pressed {keys}"))
        }
        _ => return Err("That isn't a step this task can take, so nothing was done.".into()),
    };
    Ok(Step { verb, target, literal, doing, ask, done })
}

/// The same act on the same thing, however it was aimed: in the same place, and by name alone.
fn act_id(step: &Step) -> (String, String) {
    let what = match &step.verb {
        Verb::Click { .. } | Verb::ClickAt { .. } => "click".to_string(),
        Verb::Scroll { direction, .. } => format!("scroll {direction:?}"),
        Verb::PressKey { keys } => format!("key {keys}"),
        _ => format!("type {}", step.literal.as_deref().unwrap_or_default()),
    };
    let name = format!("{what}\u{1f}{}", step.target.as_ref().map(box_key).unwrap_or_default());
    (format!("{name}\u{1f}{:?}", step.target.as_ref().map(|e| e.frame)), name)
}

/// Bring forward an app the person named. `Some(Err)` is what to tell the planner; `None` means the goal ended.
async fn open_app(run: &Run, gen: u64, rules: &Rules, masked: &str, handles: &HashMap<String, String>, asked: &str) -> Option<Result<String, String>> {
    let quoted_name = handles.values().find(|v| v.trim().eq_ignore_ascii_case(asked.trim())).cloned();
    let Some(name) = quoted_name.or_else(|| said(masked, asked)) else {
        return Some(Err("The goal doesn't name that app, so it wasn't opened.".into()));
    };
    if rules.rules_out(&name) { return Some(Err("Not allowed: the person said not to use that app. It wasn't opened.".into())) }
    let resolved = run.rpc.resolve_app(&name.to_ascii_lowercase()).await;
    run.alive(gen)?;
    let (bundle, app) = match &resolved {
        Ok(v) => match (v["bundle_id"].as_str(), v["app"].as_str().and_then(plain_label)) {
            (Some(b), Some(n)) if !b.is_empty() && b.len() <= 255 => (b.to_string(), n),
            _ => return Some(Err("That app couldn't be verified, so it wasn't opened.".into())),
        },
        Err(RpcError::Refused(c)) if c == "target_refused" => {
            run.end(gen, "warn", "no_target", "I can't work in that app");
            return None;
        }
        Err(RpcError::Refused(c)) if c == "app_ambiguous" => return Some(Err("More than one app has that name, so none was opened.".into())),
        Err(_) => return Some(Err("No installed app has that name.".into())),
    };
    if run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&bundle))
        && *run.target.borrow() == Some(true) {
        return Some(Err(format!("{app} is already the app in front.")));
    }
    forward_app(run, gen, &bundle, &app).await?;
    bind_app(run, gen, &bundle, &app).await?;
    Some(Ok(format!("Opened {app}.")))
}

pub(super) async fn drive(run: &Run, gen: u64, cancel: watch::Receiver<bool>) -> Option<()> {
    let request = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None }
        core.plan.stage = Stage::Active;
        // An act from before a takeover whose receipt never came stays unproven.
        core.fold_sent();
        // The person may have moved the cursor anywhere since.
        core.plan.caret = Caret::Unknown;
        // Kept while the task runs, so Continue after a takeover comes back here.
        core.goal = Some(core.plan.goal());
        core.plan.request.clone()
    };
    run.deps.activity.log("planned", json!({}));
    let (masked, values) = super::super::protocol::extract_literals(&request);
    let rules = Rules::read(&masked, &values);
    let handles: HashMap<String, String> = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
    let mut last_receipt: Option<Receipt> = None;
    let mut before: Option<u64> = None;
    let (mut stuck, mut rejected, mut moved, mut waits, mut stale_frames) = (0u8, 0u8, 0u8, 0u8, 0usize);
    let mut acted = false;
    // Work this task did before a takeover, or a handoff the Host verified.
    let resumed = { let core = run.core.lock().unwrap(); !core.plan.sent_acts.is_empty() || core.plan.worked };

    for step_no in 0..MAX_STEPS_AUTOPILOT {
        run.alive(gen)?;
        if step_no >= if (run.deps.caps)().autopilot { MAX_STEPS_AUTOPILOT } else { MAX_STEPS } { break }
        run.emit(phase_event("thinking"));
        let (config, level, vision, profile) = ready(run, gen, step_no).await?;
        let (view, frame_before, rev) = {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None }
            let view = core.next_view;
            core.next_view += 1;
            (view, run.rpc.frame(), core.intent_revision)
        };
        let mut allow_image = vision;
        let started = std::time::Instant::now();
        let mut observed = run.rpc.observe_for_action(view, allow_image, gen, None, true, None).await;
        let observed_at = std::time::Instant::now();
        run.alive(gen)?;
        if let Ok(raw) = observed.as_mut() { let _ = take_visual_timing(raw, view, allow_image); }
        let rpc = match &observed { Ok(_) => "ok".to_string(), Err(e) => rpc_code(e) };
        let observation = observed.ok().and_then(|v| parse_observation(v, view));
        run.deps.activity.log("observe", json!({"view":view,"rpc":rpc,"parsed":observation.is_some(),"planned":true,
            "observe_ms":observed_at.duration_since(started).as_millis() as u64,
            "elements":observation.as_ref().map(|o| o.elements.len()),
            "withheld":observation.as_ref().and_then(|o| o.withheld).map(withheld_code)}));
        let Some(mut observation) = observation else {
            return run.end(gen, "warn", "observe_failed", "I lost sight of the window");
        };
        if let Some(reason) = observation.withheld {
            return run.end(gen, "warn", withheld_code(reason), withheld_sentence(reason));
        }
        if !allow_image {
            observation.image = None;
        } else {
            if !(run.deps.profile)(profile.as_deref()).is_some_and(|(_, now, sees)| now == level && sees) {
                return run.end(gen, "warn", "screenshots_off", "Window sharing changed. Please try again");
            }
            if !observation.image.as_ref().is_some_and(|i| i.format == "jpeg" && !i.base64.is_empty() && i.base64.len() <= 2_000_000) {
                run.deps.activity.log("screenshot_withheld", json!({"step":step_no}));
                observation.image = None;
                allow_image = false;
            }
        }
        let screen = fingerprint(&observation);
        if before.replace(screen).is_some_and(|old| old != screen) { stuck = 0 }
        if stuck >= STUCK_LIMIT || rejected >= REJECT_LIMIT {
            return run.end(gen, "steer", "no_progress", "I'm not getting any further with this, so I stopped. Tell me the next step");
        }

        let history = run.core.lock().unwrap().plan.history.clone();
        let asked = Asked { step: step_no, view, allow_image, frame_before, observed_at, native: false, kept: stale_frames };
        let decided = ask_model(run, gen, &config, DecisionRequest {
            goal: masked.clone(),
            intent_revision: rev,
            last_receipt: last_receipt.take(),
            observation: observation.clone(),
            allow_image,
            planned: Some(history),
        }, asked, cancel.clone()).await?;
        let Some(decided) = decided else {
            if stale_frames < MAX_STALE_FRAMES && wait_for_repaint(run, gen, cancel.clone()).await? {
                stale_frames += 1;
                continue;
            }
            return run.end(gen, "steer", "frame_stale", "The window kept changing while I was thinking, so I didn't act. Try again");
        };
        stale_frames = 0;
        let proposal = match decided {
            Ok(decision) => decision.proposal,
            // One malformed answer is not the end of a long task: nothing was accepted, so ask again from a fresh look.
            Err(DecisionError::Proposal(code)) if rejected + 1 < REJECT_LIMIT => {
                eprintln!("[apex-driver] model answer unusable: {code}");
                run.core.lock().unwrap().plan.note("Your last answer wasn't a valid step, so nothing was done.".into());
                rejected += 1;
                continue;
            }
            Err(error) => {
                if let DecisionError::Proposal(code) = &error { eprintln!("[apex-driver] model answer unusable: {code}"); }
                return match error_sentence(&error, acted) {
                    Some(text) => run.end(gen, "warn", "model_error", text),
                    None => None,
                };
            }
        };
        {
            let (verb, role, enabled) = verb_facts(&proposal.verb, &observation);
            run.deps.activity.log("decision", json!({"verb":verb,"role":role,"enabled":enabled,"planned":true}));
        }
        if proposal.view != view {
            return run.end(gen, "warn", "view_changed", "The screen changed before I could act");
        }
        // Tells the planner why nothing was sent and lets it choose again, a bounded number of times.
        let refuse = |why: &str, code: &str| {
            run.deps.activity.log("notice", json!({"code":code}));
            run.core.lock().unwrap().plan.note(why.to_string());
        };
        if let Some(at) = at_of(&proposal.verb) {
            let inside = at[0] < observation.image_size[0] && at[1] < observation.image_size[1];
            if !(allow_image && observation.image.is_some() && inside) {
                refuse("There was no picture of that spot, so nothing was done.", "at_without_screenshot");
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
            Verb::Ask { reason, .. } => return run.end(gen, "steer", "ask", ask_sentence(*reason)),
            Verb::Stop { reason } => return run.end(gen, "status", "stop", stop_sentence(*reason)),
            Verb::Point { target } => return run.end(gen, "status", "point", &point_sentence(target, &observation)),
            Verb::Wait { seconds, .. } => {
                waits += 1;
                if waits > WAIT_LIMIT { rejected = REJECT_LIMIT }
                tokio::time::sleep(Duration::from_secs(u64::from(*seconds).clamp(1, 10))).await;
                continue;
            }
            Verb::Inspect { target } => {
                if inspect(run, gen, view, &observation, target, level).await? { return None }
                refuse("That can't be adjusted by dragging.", "not_adjustable");
                rejected += 1;
                continue;
            }
            _ => {}
        }
        if !((run.deps.caps)().supervised && level == Level::Supervised) {
            return run.end(gen, "warn", "needs_supervised", "I can show you where, but clicking needs supervised mode");
        }
        if let Verb::OpenApp { name } = &proposal.verb {
            match open_app(run, gen, &rules, &masked, &handles, name).await? {
                Ok(opened) => {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation != gen { return None }
                    core.plan.note(opened);
                    core.plan.caret = Caret::Unknown;
                    core.plan.worked = true;
                    acted = true;
                    (stuck, rejected) = (0, 0);
                    before = None;
                }
                Err(why) => { refuse(&why, "app_not_opened"); rejected += 1 }
            }
            continue;
        }

        let step = match resolve(proposal.verb, &observation, &masked, &handles) {
            Ok(step) => step,
            Err(why) => { refuse(&why, "step_unusable"); rejected += 1; continue }
        };
        let (bundle, caret) = {
            let core = run.core.lock().unwrap();
            (core.target_bundle.clone(), core.plan.caret.clone())
        };
        let mut risk = rules.judge(&step.verb, step.target.as_ref(), bundle.as_deref(), &caret);
        // A row or group is pressed at its middle, where a control of its own may sit: that one counts too.
        if let (Verb::Click { .. }, Some(e)) = (&step.verb, &step.target) {
            let [x, y, w, h] = e.frame;
            let middle = [x + w / 2, y + h / 2].map(|v| u32::try_from(v).unwrap_or(0));
            if let Some(inner) = admission::innermost(&observation, middle).filter(|i| i.element_ref != e.element_ref) {
                risk = risk.worst(rules.judge(&step.verb, Some(inner), bundle.as_deref(), &caret));
            }
        }
        run.deps.activity.log("risk", json!({"risk":match risk { Risk::Routine => "routine", Risk::Ask => "ask", Risk::Never(_) => "never" }}));
        if let Risk::Never(why) = risk {
            refuse(&format!("Not allowed: {why}. Nothing was done."), "ruled_out");
            rejected += 1;
            continue;
        }
        let (id, name) = act_id(&step);
        let typed = matches!(step.verb, Verb::TypeText { .. }) && step.target.as_ref().is_none_or(|e| e.value.as_deref() != Some(""));
        // An act whose outcome was never proven is not sent again: a consequential one ever, text that could go in
        // twice ever, any other until the window shows something new.
        if run.core.lock().unwrap().plan.too_late(&id, &name, screen, risk == Risk::Ask, typed) {
            refuse("That was already tried once and couldn't be confirmed, so it wasn't done again.", "not_repeated");
            rejected += 1;
            continue;
        }
        // The person asked for it once, and the first click may well have worked, wherever the control is now.
        if let (Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) = (&step.verb, &step.target) {
            let before = format!("{name}\u{1f}");
            if run.core.lock().unwrap().plan.sent_acts.iter().any(|(act, _)| act.starts_with(&before)) { risk = risk.worst(rules.repeat(e)) }
        }
        let again = if matches!(step.verb, Verb::PressKey { .. } | Verb::Scroll { .. }) { SAME_KEY } else { SAME_CLICK };
        if run.core.lock().unwrap().plan.sent_acts.iter().filter(|(act, on)| *act == id && *on == screen).count() >= again {
            refuse("That was already done more than once here without getting further, so it wasn't done again.", "circling");
            rejected += 1;
            continue;
        }
        if !run.core.lock().unwrap().room_for_effects((run.deps.caps)().autopilot, 1) {
            run.alive(gen)?;
            run.deps.activity.log("goal_end", json!({"kind":"status","code":"budget_limit"}));
            run.emit(shelf_event("status", "That's my limit for this session"));
            run.emit(ended_event("finished"));
            return None;
        }
        let ready_step = Proposal { view, verb: step.verb.clone(), note: None };
        let Some(bound) = admission::Bound::planned(&ready_step, &observation) else {
            refuse("That target isn't clear enough to act on, so nothing was done.", "step_unbound");
            rejected += 1;
            continue;
        };
        let scroll = matches!(step.verb, Verb::Scroll { .. });
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None }
            core.pending_scroll = scroll;
            core.plan.pending = Some((Sent { id, name, screen, lost: true }, step.done.clone()));
        }
        let receipt = confirm_and_act(run, gen, view, Dispatch::Planned(bound, risk == Risk::Ask), &step.doing, &step.ask,
            step.literal.as_deref(), None, false, frame_before, None).await;
        let receipt = receipt?;
        let confirmed = receipt.status == ReceiptStatus::Verified && receipt.effects >= 1;
        let delivered = receipt.effects >= 1 || matches!(receipt.status, ReceiptStatus::Verified | ReceiptStatus::Uncertain);
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None }
            core.settle_sent(scroll, confirmed, delivered);
            if delivered || confirmed { acted = true }
            if confirmed {
                core.plan.worked = true;
                core.plan.caret = caret.after(&step.verb, step.target.as_ref());
            }
            // `spend` already recorded it as sent and unconfirmed; the receipt settles it.
            let nothing_sent = !delivered && matches!(receipt.status, ReceiptStatus::Stale | ReceiptStatus::Refused);
            core.plan.settle(confirmed || nothing_sent, receipt.status == ReceiptStatus::Uncertain, match receipt.status {
                _ if confirmed => Some(format!("{}.", step.done)),
                ReceiptStatus::Stale if nothing_sent => Some("The window changed before the last step, so nothing was done.".into()),
                ReceiptStatus::Refused if nothing_sent => Some(format!("This couldn't be done, and nothing was sent: {}.", step.done)),
                _ => None,
            });
            if nothing_sent { rejected += u8::from(receipt.status == ReceiptStatus::Refused) } else { rejected = 0 }
        }
        match receipt.status {
            _ if confirmed => (stuck, moved, waits) = (0, 0, 0),
            // Delivery may be partial: pause for the person, never go on by itself.
            ReceiptStatus::Uncertain => return held(run, gen),
            ReceiptStatus::Refused if receipt.detail.starts_with("fence_closed") || receipt.detail.starts_with("not_approved") =>
                return run.end(gen, "warn", "act_refused", "I wasn't able to do that"),
            // Nothing was sent. Pages that load or play move by themselves, so this has its own, wider limit.
            ReceiptStatus::Stale => {
                moved += 1;
                if moved > MOVED_LIMIT { return run.end(gen, "warn", "act_stale", "The screen kept moving, so I stopped") }
            }
            _ => stuck += 1,
        }
        last_receipt = Some(receipt);
    }
    run.end(gen, "steer", "step_limit", "I've taken a lot of steps — tell me what to do next")
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_label_never_closes_its_own_quote() {
        assert_eq!(quoted("a” b\n\"c“"), "“a bc”");
        assert_eq!(quoted(&"x".repeat(200)).chars().count(), 62);
    }
}
