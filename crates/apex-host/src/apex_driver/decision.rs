//! The decision loop: observe → one model proposal → (preview) sentence or
//! (supervised) cue → approval → one act → receipt → next observation.
//! Every await is followed by a planning-generation re-check; the session
//! loop also aborts this task on any interrupt, so a stale task does nothing.
use super::activity::{code, Activity};
use super::driver_rpc::{DriverRpc, RpcError};
use super::protocol::{adjust_event, adjust_message, confirm_event, ended_event, phase_event, plain_label, shelf_event};
use super::session::{random_hex, Cue, Goal, Shared, Spend, Submit};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{timeout, timeout_at, Instant};

use super::screenshots;
const MAX_STEPS: usize = 12;
/// Autopilot acts without a per-action OK, so a real task needs more room.
const MAX_STEPS_AUTOPILOT: usize = 60;

// The shared types, the adapter and the capability store are the real ones.
pub(super) use apex_adapters::live_decision::{
    decide as adapter_decide, Decision, DecisionConfig, DecisionError, DecisionRequest, Route, ADAPTER_VERSION,
    ProposalError, SCHEMA_VERSION,
};
pub(super) use apex_adapters::live_qualify::{load_records, QualRecord};
pub(super) use apex_core::computer_live::{
    profile_id, AskReason, Direction, Element, Observation, Proposal, Receipt, ReceiptStatus, StopReason, Target, Verb,
    Withheld,
};
pub(crate) use super::capabilities::Capabilities;
use super::voice_token::{self, Minted};

/// The §3.2 projection as the helper sent it, parsed strictly. The helper
/// stamps the view we asked for; any other view (or shape) is refused.
pub(super) fn parse_observation(v: Value, view: u64) -> Option<Observation> {
    serde_json::from_value::<Observation>(v).ok().filter(|o| o.view == view)
}

fn find_element<'a>(o: &'a Observation, target: &str) -> Option<&'a apex_core::computer_live::Element> {
    o.elements.iter().find(|e| e.element_ref == target)
}

pub(super) fn has_ref(o: &Observation, target: &str) -> bool {
    find_element(o, target).is_some()
}

pub(super) fn label(o: &Observation, target: &str) -> Option<String> {
    plain_label(&find_element(o, target)?.label)
}

/// §3.1 wire form of the write verbs (the only ones sent to `driver/act`).
fn act_json(p: &Proposal) -> Option<Value> {
    let view = p.view;
    Some(match &p.verb {
        Verb::Click { target } => json!({"verb":"click","view":view,"ref":target}),
        Verb::ClickAt { at } => json!({"verb":"click","view":view,"at":at}),
        Verb::ScrollAt { at, direction, steps } => json!({"verb":"scroll","view":view,"at":at,
            "direction":match direction { Direction::Up => "up", Direction::Down => "down" },"steps":steps}),
        Verb::TypeTextAt { at, value } => json!({"verb":"type_text","view":view,"at":at,"value":value}),
        Verb::Scroll { target, direction, steps } => json!({"verb":"scroll","view":view,"ref":target,
            "direction":match direction { Direction::Up => "up", Direction::Down => "down" },"steps":steps}),
        Verb::ReplaceField { target, value } => json!({"verb":"replace_field","view":view,"ref":target,"value":value}),
        Verb::TypeText { target: Some(target), value } => json!({"verb":"type_text","view":view,"ref":target,"value":value}),
        Verb::TypeText { target: None, value } => json!({"verb":"type_text","view":view,"value":value}),
        Verb::PressKey { keys } => json!({"verb":"press_key","view":view,"keys":keys}),
        _ => return None,
    })
}

/// The screenshot pixel a verb targets, if it targets one.
fn at_of(verb: &Verb) -> Option<[u32; 2]> {
    match verb {
        Verb::ClickAt { at } | Verb::ScrollAt { at, .. } | Verb::TypeTextAt { at, .. } => Some(*at),
        _ => None,
    }
}

/// `type_text` may carry `\n` and `\t` but no other control character, within 4,000 UTF-16 units.
pub(super) fn type_text_literal_ok(v: &str) -> bool {
    !v.is_empty()
        && v.encode_utf16().count() <= apex_core::computer_live::TYPE_TEXT_MAX_UNITS
        && !v.chars().any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\u{2028}' || c == '\u{2029}')
}

/// The first ~30 characters for the shelf, on one line, with an ellipsis when cut.
fn type_preview(v: &str) -> String {
    let flat: String = v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.trim();
    let mut out: String = flat.chars().take(30).collect();
    if flat.chars().count() > 30 {
        out.push('…');
    }
    out
}

/// `cmd+shift+n` → `⌘⇧N`; `return` → `Return`. Input already passed `is_key_combo`.
#[cfg(test)]
pub(super) fn key_label_for_test(keys: &str) -> String {
    key_label(keys)
}

fn key_label(keys: &str) -> String {
    let mut out = String::new();
    for part in keys.split('+') {
        match part {
            "cmd" => out.push('⌘'),
            "shift" => out.push('⇧'),
            "option" => out.push('⌥'),
            "ctrl" => out.push('⌃'),
            "fn" => out.push_str("fn "),
            "up" => out.push('↑'),
            "down" => out.push('↓'),
            "left" => out.push('←'),
            "right" => out.push('→'),
            "escape" => out.push_str("Esc"),
            "forwarddelete" => out.push_str("Forward Delete"),
            "pageup" => out.push_str("Page Up"),
            "pagedown" => out.push_str("Page Down"),
            k => {
                let mut c = k.chars();
                if let Some(first) = c.next() {
                    out.extend(first.to_uppercase());
                    out.push_str(c.as_str());
                }
            }
        }
    }
    out
}

pub(super) type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The model call, behind a trait so tests never touch the network.
pub(super) trait Decider: Send + Sync {
    fn decide<'a>(
        &'a self,
        config: &'a DecisionConfig,
        request: DecisionRequest,
        cancel: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>>;
}

/// Every real model request goes through the gate (it cancels on revocation and never sends an
/// image for a profile without `vision`). Without one (inert deps) nothing is sent.
struct AdapterDecider(Option<screenshots::Gate>);
impl Decider for AdapterDecider {
    fn decide<'a>(
        &'a self,
        config: &'a DecisionConfig,
        request: DecisionRequest,
        cancel: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>> {
        match &self.0 {
            Some(gate) => Box::pin(gate.decide(config, request, cancel)),
            None if request.allow_image => Box::pin(async { Err(DecisionError::Cancelled) }),
            None => Box::pin(adapter_decide(config, request, cancel)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Level {
    Preview,
    Supervised,
}

type CapsFn = Arc<dyn Fn() -> Capabilities + Send + Sync>;
/// A qualified profile: how to call it, how far it may act, and whether its steps may carry a
/// screenshot (it passed the click-by-pixel test at qualification).
pub(super) type Resolved = (DecisionConfig, Level, bool);
type ProfileFn = Arc<dyn Fn(Option<&str>) -> Option<Resolved> + Send + Sync>;
type MintFn = Arc<dyn Fn(String) -> BoxFut<'static, Result<Minted, &'static str>> + Send + Sync>;

/// Everything the loop consults outside the session: all injectable.
#[derive(Clone)]
pub(super) struct Deps {
    pub decider: Arc<dyn Decider>,
    pub caps: CapsFn,
    pub profile: ProfileFn,
    pub mint: MintFn,
    pub saved_agents: Arc<dyn Fn() -> Vec<apex_core::ParticipantConfig> + Send + Sync>,
    pub activity: Activity,
}

impl Deps {
    /// Nothing allowed, nothing qualified: the PR 1 shell behaviour.
    pub(super) fn inert() -> Self {
        Self {
            decider: Arc::new(AdapterDecider(None)),
            caps: Arc::new(Capabilities::default),
            profile: Arc::new(|_| None),
            mint: Arc::new(|_| Box::pin(async { Err("unavailable") })),
            saved_agents: Arc::new(Vec::new),
            activity: Activity::off(),
        }
    }

    pub(super) fn production(data: PathBuf, images: screenshots::Gate) -> Self {
        let caps_dir = data.clone();
        let activity = Activity::new(&data);
        let profile_dir = data;
        Self {
            decider: Arc::new(AdapterDecider(Some(images))),
            caps: Arc::new(move || super::capabilities::current(&caps_dir)),
            profile: Arc::new(move |id| {
                let id = id?;
                resolve_profile(&load_records(&profile_dir.join("driver-qualifications.json")), id)
            }),
            mint: Arc::new(|route| Box::pin(async move { voice_token::mint(&route).await })),
            saved_agents: Arc::new(Vec::new),
            activity,
        }
    }
}

/// A profile must be recorded as `preview` or `supervised`; anything else
/// (including no record at all) refuses with `unqualified`.
pub(super) fn resolve_profile(records: &[QualRecord], id: &str) -> Option<Resolved> {
    // Profile IDs span versions, and older records can precede a fresh qualification.
    let record = records.iter().find(|r| {
        r.adapter_version == ADAPTER_VERSION
            && r.schema_version == SCHEMA_VERSION
            && profile_id(&r.provider_id, &r.origin, &r.route, &r.model) == id
    })?;
    // The id covers `origin`; the call goes to `base_url`. They must agree, or editing
    // the file would move the key and the screen text without changing the id.
    if apex_adapters::live_qualify::origin_of(&record.base_url).as_deref() != Some(record.origin.as_str()) {
        return None;
    }
    let level = match record.level.as_str() {
        "preview" => Level::Preview,
        "supervised" => Level::Supervised,
        _ => return None,
    };
    let route = match record.route.as_str() {
        "chat_completions" => Route::ChatCompletions,
        "responses" => Route::Responses,
        _ => return None,
    };
    Some((
        DecisionConfig {
            base_url: record.base_url.clone(),
            route,
            model: record.model.clone(),
            key_name: (!record.provider_id.is_empty()).then(|| record.provider_id.clone()),
        },
        level,
        record.vision,
    ))
}

/// The settings-opening `profiles` reply: only preview/supervised records.
pub(super) fn profiles_from_records(records: &[QualRecord]) -> Vec<Value> {
    records
        .iter()
        .filter(|r| matches!(r.level.as_str(), "preview" | "supervised"))
        .filter(|r| r.adapter_version == ADAPTER_VERSION && r.schema_version == SCHEMA_VERSION)
        .filter(|r| !r.model.trim().is_empty())
        .take(32)
        .map(|r| {
            let name: String = r.model.chars().take(80).collect();
            let id = profile_id(&r.provider_id,&r.origin,&r.route,&r.model);
            json!({"id":id, "name":name,"level":r.level,"vision":r.vision})
        })
        .collect()
}

#[cfg(test)]
pub(super) fn list_profiles(path: &std::path::Path) -> Vec<Value> {
    profiles_from_records(&load_records(path))
}

/// A token is minted only when the capability is on *and* this session consented to cloud voice.
/// The `profiles` reply: the menu list plus the four protected flags, so the app's menu shows the
/// host's real state on every launch (the app keeps only a mirror).
pub(super) fn profiles_reply(profiles: Vec<Value>, caps: &Capabilities) -> Value {
    let mut object = super::protocol::state_line("profiles", None, None);
    object["profiles"] = json!(profiles);
    object["capabilities"] = json!({"decide":caps.decide,"supervised":caps.supervised,"autopilot":caps.autopilot,
        "voice_local":caps.voice_local,"voice_cloud":caps.voice_cloud});
    object
}

pub(super) fn profiles_reply_with_agents(
    profiles: Vec<Value>,
    caps: &Capabilities,
    agents: impl serde::Serialize,
    qualify_targets: impl serde::Serialize,
) -> Value {
    let mut object = profiles_reply(profiles, caps);
    object["agents"] = json!(agents);
    object["qualify_targets"] = json!(qualify_targets);
    object
}

pub(super) async fn mint_token(deps: &Deps, core: &Shared, route: &str) -> Option<Minted> {
    let caps = (deps.caps)();
    if !caps.voice_cloud || core.lock().unwrap().voice != "cloud" {
        return None;
    }
    timeout(Duration::from_secs(10), (deps.mint)(route.to_string()))
        .await
        .ok()?
        .ok()
}

/// Send any pending cue-off to the helper (once). Safe to call repeatedly.
pub(super) async fn ensure_cue_clear(rpc: &DriverRpc, core: &Shared) {
    let id = core.lock().unwrap().cue_off.take();
    if let Some(id) = id {
        let _ = rpc.cue(&id, false).await;
    }
}

pub(super) struct Run {
    pub rpc: Arc<DriverRpc>,
    pub core: Shared,
    pub out: mpsc::UnboundedSender<Value>,
    pub deps: Deps,
    /// `Some(true)` once the helper bound a target, `Some(false)` if it refused.
    pub target: watch::Receiver<Option<bool>>,
    /// Re-binds the front-most window (after an app was opened); publishes through `target`.
    pub rebind: Arc<dyn Fn() + Send + Sync>,
}

impl Run {
    fn alive(&self, gen: u64) -> Option<()> {
        (self.core.lock().unwrap().planning_generation == gen).then_some(())
    }
    fn emit(&self, value: Value) {
        let _ = self.out.send(value);
    }
    /// Final sentence for this goal, then back to `ready`. The goal is over (finished,
    /// stopped, asked, declined, expired or failed), so a later `continue` must not restart
    /// it. Takeover, `held`, onset and pause never come here and keep the goal.
    fn end(&self, gen: u64, kind: &str, why: &str, text: &str) -> Option<()> {
        {
            let mut core = self.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            core.goal = None;
            // An edit's pending Return ends with the request (declined, expired, refused or finished): the helper
            // stops listening for it, so moving the mouse afterwards is not a takeover (review of e3d9064b).
            // Spent too (review of ca416569): `submit` spends the Return before it observes or asks, so a declined,
            // expired, refused or unobserved Return ends here with the helper still listening. Closing an idle
            // helper's fence for this same generation changes nothing else.
            if core.submit != Submit::None {
                core.submit = Submit::Spent;
                let _ = self.rpc.fence_start(false, gen, core.intent_revision, None);
            }
        }
        self.deps.activity.log("goal_end", json!({"kind":kind,"code":why}));
        // `ready` first: the app clears the shelf on `ready`, so the final sentence must land after it.
        self.emit(phase_event("ready"));
        self.emit(shelf_event(kind, text));
        None
    }
}

/// `acted`: this goal already sent an act, so "nothing changed" would no longer be true.
fn error_sentence(error: &DecisionError, acted: bool) -> Option<&'static str> {
    Some(match error {
        DecisionError::Cancelled => return None,
        DecisionError::Proposal(_) if acted => "I couldn't use the model's next answer, so I stopped",
        DecisionError::Proposal(_) => "The model gave an answer I can't use, so nothing changed — try again",
        DecisionError::NoKey => "No key is saved for this model yet",
        DecisionError::Timeout => "The model took too long to answer",
        DecisionError::Http(_) | DecisionError::Transport => "I couldn't reach the model",
    })
}

/// The app has this control disabled. The helper would refuse it only after ⌘↵,
/// so say it before any cue: `what` is "click", "scroll" or "type into".
fn disabled_sentence(name: Option<String>, what: &str) -> String {
    match name {
        Some(name) => format!("“{name}” is disabled, so I didn't {what} it"),
        None => format!("That's disabled, so I didn't {what} it"),
    }
}

fn is_text_box(e: &Element) -> bool {
    matches!(e.role.as_str(), "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox")
}

/// A box's name as the model may be given it in the goal: one short line with no quotes.
fn goal_label(label: &str) -> Option<&str> {
    let label = label.trim();
    let usable = !label.is_empty() && label.chars().count() <= 60
        && !label.chars().any(|c| c.is_control() || matches!(c, '"' | '“' | '”' | '`' | '\u{2028}' | '\u{2029}'));
    usable.then_some(label)
}

fn name_words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// The text boxes a spoken name means, in the first of these that finds any: the exact name (as
/// before); the name without its box words ("search box" is "Search"); the boxes whose names hold the
/// most of those words ("message box" is "Message the room"). More than one is a question, never a guess.
/// Only boxes whose names can be put in the goal count beyond the exact name: the model matches a box
/// only by its exact name, so it is told that name.
fn named_fields<'a>(elements: &'a [Element], name: &str) -> Vec<&'a Element> {
    const BOX_WORDS: [&str; 11] = ["the", "this", "that", "my", "box", "field", "bar", "area", "input", "text", "textbox"];
    let exact: Vec<&Element> = elements.iter()
        .filter(|e| is_text_box(e) && e.label.trim().eq_ignore_ascii_case(name.trim()))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let boxes: Vec<&Element> = elements.iter().filter(|e| is_text_box(e) && goal_label(&e.label).is_some()).collect();
    let wanted: Vec<String> = name_words(name).into_iter().filter(|w| !BOX_WORDS.contains(&w.as_str())).collect();
    if wanted.is_empty() {
        // "the text box": the window's only box, when it has just one.
        return boxes;
    }
    // A plural matches its singular: "messages field", "Comment".
    let same = |a: &str, b: &str| a == b || a.strip_suffix('s') == Some(b) || b.strip_suffix('s') == Some(a);
    let hits = |e: &Element| {
        let have = name_words(&e.label);
        wanted.iter().filter(|w| have.iter().any(|h| same(h, w))).count()
    };
    let named: Vec<&Element> = boxes.iter().copied()
        .filter(|e| name_words(&e.label).len() == wanted.len() && hits(e) == wanted.len())
        .collect();
    if !named.is_empty() {
        return named;
    }
    // Beyond that, a box is meant only if its name holds EVERY word said ("message box" is "Message the
    // room"). One shared word is not enough: "first name" must never land in "Last Name".
    boxes.into_iter().filter(|e| hits(e) == wanted.len()).collect()
}

/// Which Return the person's own words ask for, binding any Return the model proposes for the goal.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum AskedReturn {
    /// No Return or Enter named: the model's own choice (a search box's Return).
    Unnamed,
    /// Exactly this combo, modifiers in the Host's order ("return", "shift+return", "fn+shift+return"). Once per goal,
    /// and nothing goes before it.
    Chord(String),
    /// The same, named after one step ("press - then enter", "type hello and press enter"): only that step goes first,
    /// once, and the Return only once it was verified.
    After(String),
}

/// A request read whole (review of 36583478). Once the words mention a Return, Enter, sending or submitting, every
/// clause must be one the Host reads exactly, and the steps they name are the only acts allowed. Nothing the Host
/// can't read is handed to the model to interpret: a prohibition, a correction, a condition, a place ("in the search
/// box,") or an unknown verb stops the request before any input. Words never widen what may go; they can only name
/// it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Request {
    /// Nothing that sends: no Return or Enter, no clause that is sending or submitting. The model's own plan.
    Free,
    /// Exactly these steps in this order and nothing else: at most one before the Return, at most one after.
    Plan { prior: Option<Prior>, chord: String, tail: Option<Prior> },
    /// Words that send, read whole, naming one step and no Return ("click Send"): exactly that step, once, then the
    /// request is over.
    Only(Prior),
    /// Every clause read, no Return asked for, and one says not to do something ("but don't send it"): nothing goes,
    /// with the reason said. Leaving a draft is its own request (a named edit with nothing after it).
    Draft,
    /// Anything else: nothing goes.
    Unclear,
}

impl Request {
    pub(super) fn asked(&self) -> AskedReturn {
        match self {
            Request::Plan { prior: Some(_), chord, .. } => AskedReturn::After(chord.clone()),
            Request::Plan { chord, .. } => AskedReturn::Chord(chord.clone()),
            _ => AskedReturn::Unnamed,
        }
    }
}

/// Words that open a clause of their own after "and", "then" or "but".
const STEP_VERBS: &[&str] = &["type", "write", "enter", "press", "hit", "tap", "push", "click", "select", "choose",
    "pick", "send", "submit", "return"];
/// Joiners and courtesy that may open a clause without being part of its step ("and then please press …", "can you
/// type …").
const CLAUSE_LEAD: &[&str] = &["and", "then", "but", "&", "so", "also", "finally", "next", "first", "please", "just",
    "now", "kindly", "ok", "okay", "hey", "can", "could", "would", "will", "you", "pls", "plz"];
/// Courtesy that may close a typing, key or Return clause. Never read off a click's name: "click Pay Now" is a click
/// on "Pay Now", never on "Pay" (review of 36583478).
const CLAUSE_TRAIL: &[&str] = &["please", "now", "thanks", "thank", "you", "for", "me", "once", "only", "too", "right",
    "away", "pls", "plz"];
/// Words that make a clause a prohibition, a correction or a condition. Such a clause never names a step, and next
/// to a Return it makes the whole request unclear ("press Enter, no, cancel that", "but not until I say go").
const NEG_WORDS: &[&str] = &["not", "no", "never", "without", "avoid", "nor", "dont", "nothing", "none", "cancel",
    "unsent", "unless", "until", "instead", "wait", "later", "yet", "hold", "draft", "cannot", "skip", "except",
    // Conditions: "only send it after I confirm", "ask before sending" (review of c83f2a78).
    "after", "before", "if", "when", "whenever"];
/// Any of these anywhere in the person's words, a quoted name they click included, makes the request one the Host
/// reads whole (review of c83f2a78: "Only send it after I confirm" and "Do not click “Send”" were left to the model).
const SEND_WORDS: &[&str] = &["send", "sends", "sending", "submit", "submits", "submitting", "unsent"];
/// Words that name sending anywhere in a prohibition ("but don't send it").
const SENT_WORDS: &[&str] = &["send", "sends", "sending", "sent", "unsent", "submit", "submits", "submitting",
    "submitted", "post", "posting", "publish", "publishing", "deliver", "delivering"];

/// The goal's words lowercase, glyphs standing alone and dashes, plus signs and apostrophes folded as `key_tokens`
/// folds them.
fn fold_keys(text: &str) -> String {
    text.chars().flat_map(|c| match c {
        '⌘' | '⇧' | '⌥' | '⌃' | '↩' | '⏎' | '⌤' | '↵' => vec![' ', c, ' '],
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' | '\u{FE63}' | '\u{FF0D}' => vec!['-'],
        '\u{FF0B}' | '\u{FE62}' => vec!['+'],
        '\u{2018}' | '\u{2019}' => vec!['\''],
        c => vec![c],
    }).collect::<String>().to_lowercase()
}

const WORD_TRIM: &[char] = &['.', ',', '!', '?', ';', ':', '(', ')', '[', ']', '{', '}', '"', '\'', '“', '”', '«', '»',
    '`', '\u{FE0F}'];

/// One folded word without surrounding punctuation; punctuation alone stays as it is (a literal key: "press , then
/// enter").
fn bare(raw: &str) -> String {
    let t = raw.trim_matches(WORD_TRIM);
    if t.is_empty() { raw.to_string() } else { t.to_string() }
}

/// Whether a word names a Return in any spelling: "enter", "[Enter]", "kp_enter", "(re)enter", "↩".
fn names_return(w: &str) -> bool {
    w.chars().any(|c| matches!(c, '↩' | '⏎' | '⌤' | '↵')) || w.split(|c: char| !c.is_alphanumeric()).any(is_return_word)
}

fn is_neg(w: &str) -> bool {
    subwords(w).any(|w| NEG_WORDS.contains(&w) || w.ends_with("n't"))
}

/// A word's parts between punctuation, apostrophes kept: "send—wait" is "send" and "wait" (review of c83f2a78).
fn subwords(w: &str) -> impl Iterator<Item = &str> {
    w.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|p| !p.is_empty())
}

/// A clause's words as the person meant them, for what they ask: a quoted name they click ("click “Send”", "do not
/// click on the “Send” button") is read for its own words; any other quote is data ("type “send it”", "search for
/// “enter sandman”") and never is.
fn spoken(words: &[String], handles: &HashMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let clicked = words[..i].iter().rev().find(|w| !matches!(w.as_str(), "on" | "the"))
            .is_some_and(|v| matches!(v.as_str(), "click" | "select" | "choose" | "pick"));
        // Each word whole ("↩") and in its parts ("send—wait").
        let mut put = |w: &str| {
            out.push(w.to_string());
            out.extend(subwords(w).map(str::to_string));
        };
        match handle(w, handles) {
            Some(lit) if clicked => fold_keys(lit).split_whitespace().for_each(&mut put),
            Some(_) => {}
            None => put(w),
        }
    }
    out
}

/// Whether these words send: a Return in any spelling, or sending or submitting.
fn sends_in(words: &[String]) -> bool {
    words.iter().any(|w| SEND_WORDS.contains(&w.as_str()) || names_return(w))
}

/// Whether typed-at-the-cursor text the person didn't quote is really instructions about sending ("type hello but do
/// not submit and press Enter"): such text is never typed (review of c83f2a78).
pub(super) fn dictation_sends(text: &str) -> bool {
    let folded = fold_keys(text);
    let words: Vec<String> = folded.split_whitespace().flat_map(|w| std::iter::once(w).chain(subwords(w))).map(str::to_string).collect();
    sends_in(&words)
}

/// Whether a clause starts in `rest`: past joiners and courtesy, a step verb, a key or Return, or a prohibition.
fn starts_clause(rest: &[String]) -> bool {
    let Some(w) = rest.iter().find(|w| !CLAUSE_LEAD.contains(&w.as_str())) else { return false };
    STEP_VERBS.contains(&w.as_str()) || is_neg(w) || w == "do" || modifier(w).is_some() || names_return(w)
}

/// The goal's clauses: split at every comma or semicolon that ends a word, and at "and", "then" or "but" when a step
/// or a prohibition follows. "click Save and Stop" stays one clause; "click Pay Now and press Enter" is two. `None`
/// when a click's name could run on: "click Save and Send" is "Save and Send", or "Save" then sending (review of
/// c83f2a78); a quoted name or "then" says which.
fn clauses(text: &str, handles: &HashMap<String, String>) -> Option<Vec<Vec<String>>> {
    let folded = fold_keys(text);
    let raw: Vec<&str> = folded.split_whitespace().collect();
    let words: Vec<String> = raw.iter().map(|r| bare(r)).collect();
    let mut out: Vec<Vec<String>> = vec![Vec::new()];
    for (i, w) in words.iter().enumerate() {
        let joiner = matches!(w.as_str(), "and" | "then" | "but" | "&");
        let begun = out.last().is_some_and(|c| c.iter().any(|w| !CLAUSE_LEAD.contains(&w.as_str())));
        if joiner && begun && starts_clause(&words[i..]) {
            let cur = out.last().unwrap();
            let mut lead = cur.iter().skip_while(|w| CLAUSE_LEAD.contains(&w.as_str()));
            let clicks = lead.next().is_some_and(|v| matches!(v.as_str(), "click" | "select" | "choose" | "pick"));
            let quoted = lead.all(|w| handle(w, handles).is_some() || matches!(w.as_str(), "on" | "the" | "button"));
            let next = words[i + 1..].iter().find(|w| !CLAUSE_LEAD.contains(&w.as_str()));
            let runs_on = next.is_some_and(|n| SEND_WORDS.contains(&n.as_str()) || names_return(n) || modifier(n).is_some());
            if clicks && !quoted && w != "then" && runs_on {
                return None;
            }
            out.push(Vec::new());
        }
        out.last_mut().unwrap().push(w.clone());
        let r = raw[i];
        if (r.len() > 1 && r.ends_with([',', ';'])) || r == ";" {
            out.push(Vec::new());
        }
    }
    // Courtesy on its own ("…, please", "…, thanks") is no clause.
    out.retain(|c| c.iter().any(|w| !CLAUSE_LEAD.contains(&w.as_str()) && !CLAUSE_TRAIL.contains(&w.as_str())));
    Some(out)
}

/// One clause, read exactly.
enum Clause {
    /// A prohibition, correction or condition, and whether it names sending.
    Neg(bool),
    Step(Prior),
    Return(String),
}

fn handle<'a>(w: &str, handles: &'a HashMap<String, String>) -> Option<&'a String> {
    (w.len() > 1 && w.starts_with('v') && w[1..].chars().all(|c| c.is_ascii_digit())).then(|| handles.get(w)).flatten()
}

/// The Return chord these words are and nothing else ("the shift+enter key", "⇧ enter"), or `None`.
fn return_chord(words: &[String]) -> Option<String> {
    let mut w = words;
    if let [first, rest @ ..] = w { if first == "the" { w = rest } }
    if let [rest @ .., last] = w { if matches!(last.as_str(), "key" | "keys" | "button") { w = rest } }
    chord(&key_tokens(&w.join(" ")))
}

/// Every reading of a click's object: the words as said, and the same without "on", "the" or "button" around them.
/// A click goes only when exactly one control on screen has any of these names, so "click On Hold" never lands on
/// "Hold" while "On Hold" is there too (review of 36583478). A quoted name is the quote's words only.
fn click_names(rest: &[String], handles: &HashMap<String, String>) -> Option<Vec<Vec<String>>> {
    let syntax = |w: &str| matches!(w, "on" | "the" | "button");
    if let Some(lit) = rest.iter().find_map(|w| handle(w, handles)) {
        let quoted = rest.iter().filter(|w| handle(w, handles).is_some()).count() == 1
            && rest.iter().all(|w| handle(w, handles).is_some() || syntax(w));
        let words = label_words(lit);
        return (quoted && !words.is_empty()).then(|| vec![words]);
    }
    let words: Vec<String> = rest.iter().flat_map(|w| label_words(w)).collect();
    let mut names: Vec<Vec<String>> = Vec::new();
    for on in [false, true] {
        for the in [false, true] {
            for button in [false, true] {
                let mut w: &[String] = &words;
                if on { match w { [f, r @ ..] if f == "on" => w = r, _ => continue } }
                if the { match w { [f, r @ ..] if f == "the" => w = r, _ => continue } }
                if button { match w { [r @ .., l] if l == "button" => w = r, _ => continue } }
                if !w.is_empty() && !names.iter().any(|n| n == w) {
                    names.push(w.to_vec());
                }
            }
        }
    }
    (!names.is_empty()).then_some(names)
}

fn read_clause(words: &[String], handles: &HashMap<String, String>) -> Option<Clause> {
    if words.iter().any(|w| is_neg(w)) || words.windows(2).any(|p| p[0] == "do" && p[1] == "not") {
        return Some(Clause::Neg(spoken(words, handles).iter().any(|w| SENT_WORDS.contains(&w.as_str()) || names_return(w))));
    }
    let mut w = words;
    while let [first, rest @ ..] = w {
        if !CLAUSE_LEAD.contains(&first.as_str()) { break }
        w = rest;
    }
    let (verb, rest) = w.split_first()?;
    if matches!(verb.as_str(), "click" | "select" | "choose" | "pick") {
        return click_names(rest, handles).map(|names| Clause::Step(Prior::Click(names)));
    }
    let mut w = w;
    while let [rest @ .., last] = w {
        if !CLAUSE_TRAIL.contains(&last.as_str()) || rest.is_empty() { break }
        w = rest;
    }
    let (verb, rest) = w.split_first()?;
    match (verb.as_str(), rest) {
        ("type" | "write" | "enter", [h]) if handle(h, handles).is_some() => Some(Clause::Step(Prior::Typed(h.clone()))),
        ("send" | "submit", [] | [_]) if rest.iter().all(|r| matches!(r.as_str(), "it" | "this" | "that" | "message")) =>
            Some(Clause::Return("return".into())),
        ("send" | "submit", [the, message]) if the == "the" && message == "message" => Some(Clause::Return("return".into())),
        ("press" | "hit" | "tap" | "push", _) => match return_chord(rest) {
            Some(c) => Some(Clause::Return(c)),
            None => spoken_key(rest).filter(|k| submits(k).is_none()).map(|k| Clause::Step(Prior::Key(k))),
        },
        _ => return_chord(w).map(Clause::Return),
    }
}

/// `Request` for a goal's words, handles in place: typed text is a handle, so its words never name or forbid a key.
pub(super) fn read_request(text: &str, handles: &HashMap<String, String>) -> Request {
    let text = keys_unquoted(text, handles);
    // Any word that sends, anywhere and in any punctuation, a clicked quoted name included, means the request is read
    // whole: no clause and no first word decides that alone (review of c83f2a78).
    let folded = fold_keys(&text);
    let all: Vec<String> = folded.split_whitespace().map(bare).collect();
    let sends = sends_in(&spoken(&all, handles));
    let Some(parts) = clauses(&text, handles) else {
        return if sends { Request::Unclear } else { Request::Free };
    };
    let read: Vec<Option<Clause>> = parts.iter().map(|c| read_clause(c, handles)).collect();
    // A prohibition that names posting or publishing ("but don't post it") is read whole too.
    if !sends && !read.iter().any(|c| matches!(c, Some(Clause::Neg(true)))) {
        return Request::Free;
    }
    let mut steps: Vec<Clause> = Vec::new();
    let mut negative = false;
    for c in read {
        match c {
            None => return Request::Unclear,
            Some(Clause::Neg(_)) => negative = true,
            Some(c) => steps.push(c),
        }
    }
    let returns: Vec<usize> = steps.iter().enumerate().filter(|(_, c)| matches!(c, Clause::Return(_))).map(|(i, _)| i).collect();
    let step = |c: &Clause| match c { Clause::Step(p) => Some(p.clone()), _ => None };
    match (returns.as_slice(), negative) {
        ([], true) => Request::Draft,
        // No Return: one step that sends, exactly ("click Send", "click “Save and Send”"), and nothing else, ever
        // (review of c83f2a78: "Click Send" was the model's to plan, and it clicked Delete and pressed Return).
        ([], false) => match steps.as_slice() {
            [c] => step(c).map_or(Request::Unclear, Request::Only),
            _ => Request::Unclear,
        },
        ([r], false) if *r <= 1 && steps.len() - r <= 2 => {
            let Clause::Return(chord) = &steps[*r] else { return Request::Unclear };
            Request::Plan { prior: (*r == 1).then(|| step(&steps[0])).flatten(), chord: chord.clone(), tail: steps.get(r + 1).and_then(step) }
        }
        _ => Request::Unclear,
    }
}

/// `text` with each quoted piece that is one whole Return chord put back in place of its handle (see
/// `asked_return_in`); every other handle stays as it is. `prior_step` reads the same words, so press “Shift+Enter”
/// after typing finds its step (review of f2fa1fd7: it saw "press v2" and refused the right chord).
fn keys_unquoted(text: &str, handles: &HashMap<String, String>) -> String {
    let mut words: Vec<String> = Vec::new();
    for raw in text.split_whitespace() {
        let core = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let pressed = words.last().is_some_and(|w| {
            matches!(w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str(), "press" | "hit" | "tap" | "push" | "the")
        });
        let literal = handles.get(core).filter(|lit| {
            let tokens = key_tokens(lit);
            chord(&tokens).is_some_and(|c| pressed || c.contains('+'))
        });
        words.push(match literal {
            Some(lit) => raw.replacen(core, lit, 1),
            None => raw.to_string(),
        });
    }
    words.join(" ")
}

/// The one step a Return named after it must follow ("type “hi” and press enter", "press - then enter"). Only
/// these are recognised; any other chain leaves no Return at all (review of d2d1d6ff: a click instead of typing,
/// or Tab instead of minus, was enough to unlock Return).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Prior {
    /// Typing exactly this handle's text.
    Typed(String),
    /// Pressing exactly this key combo, in the shared grammar.
    Key(String),
    /// Clicking the one control on screen whose name is exactly one of these readings of the words, no more and no
    /// fewer, with no other control named by any of them.
    Click(Vec<Vec<String>>),
}

/// What was last delivered in this goal, for `Prior` to be checked against.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Done {
    /// Typed this text at the cursor: an untargeted `type_text`, never a replacement or a box the model picked.
    Typed(String),
    Key(String),
    /// Clicked a listed control: its name's words, and the names of every control listed on screen then.
    Click(Option<(Vec<String>, Vec<Vec<String>>)>),
    /// Something that may have gone in but wasn't verified (not checked, no visible change, uncertain): never proof
    /// for a Return, Continue included (review of f2fa1fd7).
    Unverified,
    Other,
}

/// What a click on `target` proves: its name's words, and every listed control's name.
fn clicked(o: &Observation, target: &str) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let have = label_words(&find_element(o, target)?.label);
    if have.is_empty() { return None }
    Some((have, o.elements.iter().map(|e| label_words(&e.label)).collect()))
}

/// Whether a control named `have` is the one the words mean: its name is one of their readings, and no other
/// control on screen is named by any of them.
fn names_one(names: &[Vec<String>], have: &[String], screen: &[Vec<String>]) -> bool {
    names.iter().any(|n| n == have) && screen.iter().filter(|l| names.contains(l)).count() == 1
}

/// Before anything is sent: only the step the words name before a Return goes before it, and only exactly that step
/// (reviews of f2fa1fd7, 41693d25 and 36583478). After "type “hello” and press Enter" the text goes in at the cursor
/// only, never as a replacement or into a box the model picked; after "click Blue and press enter" a click on "Blue
/// adapter", or on one of two "Blue" buttons, never goes; nothing else goes first, a
/// scroll included (review of c83f2a78). The Return itself is judged where Return is handled; `return_gate` judges
/// everything once the
/// step is done.
pub(super) fn prior_mismatch(prior: &Prior, verb: &Verb, o: &Observation) -> Option<&'static str> {
    if !is_effect(verb) {
        return None;
    }
    let exact = match (prior, verb) {
        (_, Verb::PressKey { keys }) if submits(keys).is_some() => true,
        _ => is_step(prior, verb, o),
    };
    (!exact).then_some(match (prior, verb) {
        (Prior::Typed(_), Verb::ReplaceField { .. } | Verb::TypeText { .. } | Verb::TypeTextAt { .. }) => "edit_mismatch",
        (Prior::Click(_), Verb::Click { .. }) => "click_mismatch",
        _ => "step_mismatch",
    })
}

/// Whether `verb` is exactly the step the words name: the text at the cursor, the key combo, or a click on the one
/// control the words name.
pub(super) fn is_step(step: &Prior, verb: &Verb, o: &Observation) -> bool {
    match (step, verb) {
        (Prior::Typed(h), Verb::TypeText { target: None, value }) => value == h,
        (Prior::Key(k), Verb::PressKey { keys }) => keys == k,
        (Prior::Click(names), Verb::Click { target }) => clicked(o, target).is_some_and(|(have, screen)| names_one(names, &have, &screen)),
        _ => false,
    }
}

/// A verb that can put something into an app. Looking, pointing, waiting, asking and stopping are never gated.
fn is_effect(verb: &Verb) -> bool {
    matches!(verb, Verb::Click { .. } | Verb::ClickAt { .. } | Verb::Scroll { .. } | Verb::ScrollAt { .. }
        | Verb::ReplaceField { .. } | Verb::TypeText { .. } | Verb::TypeTextAt { .. } | Verb::PressKey { .. })
}

/// Where a request that names a Return stands, for `return_gate`. Every "spent" mark is set only once the act was
/// sent to the helper, so a decline, Stop or takeover before approval spends nothing (review of 7f4ac432).
#[derive(Clone, Debug, Default)]
pub(super) struct ReturnState {
    /// The step named before the Return was sent.
    pub prior_spent: bool,
    /// The Return was sent.
    pub return_spent: bool,
    /// The one step named after the Return was sent.
    pub tail_spent: bool,
    /// The step before the Return is verified as the last thing delivered (or none is named).
    pub met: bool,
    /// The Return was verified as the last thing delivered.
    pub return_ok: bool,
    /// The step after the Return was verified as the last thing delivered.
    pub tail_ok: bool,
}

/// What a Return the person named (`want`) allows of the next proposal (reviews of 41693d25 and 7f4ac432), as a
/// refusal code and sentence, or `None` to let the usual checks judge it:
/// - the step before it goes once: if it went but wasn't verified, nothing else goes (no retry, no Return);
/// - once the Return is due, the only act is a Return key; whether it is the right one is checked where Return is
///   handled; it is never skipped: Finish before it is not success;
/// - after it, only the one step the words name after it goes, and only once the Return was verified; with none
///   named, nothing more goes and nothing is reported as done again (Continue included).
pub(super) fn return_gate(want: &str, st: &ReturnState, tail: &Tail, verb: &Verb, o: &Observation) -> Option<(&'static str, String)> {
    let key = key_label(want);
    // Sent once and never again; "already did" only when it was seen to go in (review of 26332ff5: a takeover or an
    // uncertain receipt, then Continue, said "I already pressed Return for that").
    if st.tail_spent {
        return Some(if st.tail_ok {
            ("request_spent", "I already did the steps you asked for".to_string())
        } else {
            ("tail_unconfirmed", format!("I tried the step after {key} once but couldn't confirm it went in, so I didn't do it again"))
        });
    }
    if st.return_spent {
        let Tail::Next(next) = tail else {
            return Some(if st.return_ok {
                ("submit_spent", format!("I already pressed {key} for that"))
            } else {
                ("submit_unconfirmed", format!("I tried {key} once but couldn't confirm it went in, so I didn't press it again"))
            });
        };
        if matches!(verb, Verb::Finish { .. }) {
            return Some(("tail_skipped", format!("I didn't do the step after {key}, so that isn't done")));
        }
        if !is_effect(verb) {
            return None;
        }
        if !st.return_ok {
            return Some(("submit_unverified", format!("I couldn't confirm {key} went in, so I didn't go on")));
        }
        return (!is_step(next, verb, o))
            .then(|| ("tail_mismatch", format!("That wasn't the step you asked for after {key}, so I didn't do it")));
    }
    if matches!(verb, Verb::Finish { .. }) {
        return Some(("submit_skipped", format!("I didn't press {key}, so that isn't done")));
    }
    let returns = matches!(verb, Verb::PressKey { keys } if submits(keys).is_some());
    if st.met && is_effect(verb) && !returns {
        return Some(("submit_due", format!("{key} was next, so I didn't do anything else")));
    }
    (st.prior_spent && !st.met && is_effect(verb))
        .then(|| ("prior_unverified", format!("I couldn't confirm the step before {key} went in, so I didn't do anything more")))
}

/// A control name's words, lowercase, as `read_request` reads the person's words.
/// Symbols stay: "$10" is never "€10", "C++" never "C#", "Pay +" never "Pay" (review of c83f2a78). Only a decorative
/// mark on its own ("➤", "•", "›") and punctuation around a word are no part of the name.
pub(super) fn label_words(label: &str) -> Vec<String> {
    fold_keys(label).split_whitespace()
        .map(|w| w.trim_matches(|c: char| WORD_TRIM.contains(&c) || c == '…'))
        .filter(|w| w.chars().any(|c| c.is_alphanumeric() || c.is_ascii_punctuation()))
        .map(str::to_string)
        .collect()
}

impl Prior {
    pub(super) fn met_by(&self, done: Option<&Done>, handles: &HashMap<String, String>) -> bool {
        match (self, done) {
            (Prior::Typed(h), Some(Done::Typed(t))) => handles.get(h).is_some_and(|v| v == t),
            (Prior::Key(k), Some(Done::Key(d))) => k == d,
            // Exactly the named control and the only one with that name (review of f2fa1fd7: "click Blue" accepted
            // "Blue adapter", and could accept "Delete Blue").
            (Prior::Click(names), Some(Done::Click(Some((have, screen))))) => names_one(names, have, screen),
            _ => false,
        }
    }
}

/// What the words ask for after the Return they name.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tail {
    /// Nothing: the Return is the request's last step.
    Ends,
    /// Exactly this one step, then nothing ("press enter then press tab").
    Next(Prior),
}

/// "minus", "-", "cmd + a", "shift+tab", "the escape key" as one combo in the shared grammar, or `None`.
fn spoken_key(words: &[String]) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let n = words.len();
    for (i, w) in words.iter().enumerate() {
        let w = w.as_str();
        if matches!(w, "the" | "key" | "button") || (matches!(w, "+" | "plus") && i + 1 < n) {
            continue;
        }
        if w.len() > 1 && w.contains('+') {
            parts.extend(w.split('+').filter(|p| !p.is_empty()));
            if w.ends_with("++") { parts.push("+") }
        } else {
            parts.push(w);
        }
    }
    let (key, mods) = parts.split_last()?;
    // "+" alone is a shifted "=", as the planner presses it.
    if mods.is_empty() && matches!(*key, "+" | "plus") {
        return Some("shift+equal".into());
    }
    let mut combo: Vec<&str> = Vec::new();
    for m in mods {
        combo.push(modifier(m)?);
    }
    let key = match *key {
        "-" | "minus" | "hyphen" | "dash" => "minus",
        "=" | "equal" | "equals" => "equal",
        "," | "comma" => "comma",
        "." | "period" | "dot" => "period",
        "/" | "slash" => "slash",
        "\\" | "backslash" => "backslash",
        ";" | "semicolon" => "semicolon",
        "'" | "quote" | "apostrophe" => "quote",
        "`" | "grave" | "backtick" => "grave",
        "[" => "leftbracket",
        "]" => "rightbracket",
        "esc" | "escape" => "escape",
        "space" | "spacebar" => "space",
        "backspace" | "delete" => "delete",
        k => k,
    };
    let mut ordered: Vec<&str> = apex_core::computer_live::KEY_MODIFIERS.into_iter().filter(|m| combo.contains(m)).collect();
    if ordered.len() != combo.len() { return None }
    ordered.push(key);
    let out = ordered.join("+");
    apex_core::computer_live::is_key_combo(&out).then_some(out)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    /// `+`, `-` or "plus", standing between key names.
    Sep,
}

/// Lowercase words split on spaces, with ⌘⇧⌥⌃ and ↩⏎⌤ standing alone and surrounding punctuation trimmed. Dashes,
/// full-width plus and curly apostrophes are folded to their plain forms first. `+` and `-` separate only key names
/// ("shift+return", "shift - enter", "⇧+Return", "Shift +Enter", "shift plus return"), even at a word's edge (review
/// of 3e875f5f: "⇧+Return" left a "+return" word and became plain Return); anywhere else they are a literal key or
/// part of a word and stay one token ("-", "e-mail"), so they never vanish.
fn key_tokens(text: &str) -> Vec<Tok> {
    const TRIM: &[char] = &['.', ',', '!', '?', ';', ':', '(', ')', '[', ']', '{', '}', '"', '\'', '“', '”', '«', '»', '`', '\u{FE0F}'];
    let spaced: String = text.chars().flat_map(|c| match c {
        '⌘' | '⇧' | '⌥' | '⌃' | '↩' | '⏎' | '⌤' | '↵' => vec![' ', c, ' '],
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' | '\u{FE63}' | '\u{FF0D}' => vec!['-'],
        '\u{FF0B}' | '\u{FE62}' => vec!['+'],
        '\u{2018}' | '\u{2019}' => vec!['\''],
        c => vec![c],
    }).collect();
    let mut out = Vec::new();
    for raw in spaced.split_whitespace() {
        let word = raw.to_lowercase();
        if matches!(word.as_str(), "+" | "-" | "plus") {
            out.push(Tok::Sep);
            continue;
        }
        let trimmed = word.trim_matches(TRIM);
        // Only punctuation: a literal key ("press , then enter"), kept whole.
        let word = if trimmed.is_empty() { word.as_str() } else { trimmed };
        let parts: Vec<&str> = word.split(['+', '-']).collect();
        let named = parts.iter().filter(|p| !p.is_empty()).count();
        if parts.len() > 1 && named > 0 && parts.iter().all(|p| p.is_empty() || modifier(p).is_some() || is_return_word(p)) {
            for (n, p) in parts.iter().enumerate() {
                if n > 0 { out.push(Tok::Sep) }
                if !p.is_empty() { out.push(Tok::Word((*p).to_string())) }
            }
        } else {
            out.push(Tok::Word(word.to_string()));
        }
    }
    out
}

fn is_return_word(w: &str) -> bool {
    matches!(w, "return" | "enter" | "↩" | "⏎" | "⌤" | "↵")
}

/// Exactly one chord: modifiers, each once, joined by separators or spaces, ending in Return or Enter.
fn chord(tokens: &[Tok]) -> Option<String> {
    let (Tok::Word(key), body) = tokens.split_last()? else { return None };
    if !is_return_word(key) {
        return None;
    }
    let mut mods: Vec<&'static str> = Vec::new();
    let mut after_sep = false;
    for t in body {
        match t {
            Tok::Sep if !mods.is_empty() && !after_sep => after_sep = true,
            Tok::Word(w) => {
                let m = modifier(w)?;
                if mods.contains(&m) { return None }
                mods.push(m);
                after_sep = false;
            }
            Tok::Sep => return None,
        }
    }
    if after_sep && mods.is_empty() { return None }
    Some(return_combo(&mods))
}

fn modifier(word: &str) -> Option<&'static str> {
    Some(match word {
        "shift" | "⇧" => "shift",
        "cmd" | "command" | "⌘" => "cmd",
        "option" | "opt" | "alt" | "⌥" => "option",
        "ctrl" | "control" | "⌃" => "ctrl",
        "fn" | "function" | "globe" => "fn",
        _ => return None,
    })
}

/// "cmd+shift+return" in the shared grammar's modifier order (`KEY_MODIFIERS`), each modifier once, fn kept.
fn return_combo(mods: &[&str]) -> String {
    let mut out: Vec<&str> = apex_core::computer_live::KEY_MODIFIERS.into_iter().filter(|m| mods.contains(m)).collect();
    out.push("return");
    out.join("+")
}

/// A key the model proposes that would submit the box: Return or Enter, with or without modifiers. Returns the
/// exact combo, every modifier kept in the Host's order and Enter spelled as Return, so the same set of modifiers
/// always compares equal however it was written (review of 0a6cd613: "shift+cmd+return" and "fn+shift+return"
/// were refused against the same request).
fn submits(keys: &str) -> Option<String> {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let key = parts.pop()?;
    if !matches!(key, "return" | "enter" | "kp_enter" | "keypad_enter") {
        return None;
    }
    Some(return_combo(&parts))
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// A combo the Host may send `into` a field: Return, with or without modifiers.
fn is_return(keys: &str) -> bool {
    keys.rsplit('+').next() == Some("return")
}

/// The box still shows what was typed into it (as the helper cleans a shown value: trimmed, at most 120
/// characters). The helper checks the exact text again on the same native field before Return; this only keeps a
/// box with the same name but another draft in it from ever being proposed. A box that shows no value passes here.
fn shows_typed(shown: Option<&str>, typed: &str) -> bool {
    let typed = typed.trim();
    match shown {
        None => true,
        Some(v) => v == typed || (typed.chars().count() > 100 && !v.is_empty() && typed.starts_with(v)),
    }
}

/// Box names the app can show (`plain_label`), each once, after `head`, within the 160 characters it shows.
fn box_list(boxes: &[&Element], head: &str, tail: &str) -> (String, usize) {
    let mut names: Vec<String> = Vec::new();
    for e in boxes {
        if let Some(label) = plain_label(&e.label) {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&label)) {
                names.push(label);
            }
        }
    }
    let mut sentence = head.to_string();
    let mut listed = 0;
    for name in names {
        let piece = if listed == 0 { name } else { format!(", {name}") };
        if sentence.chars().count() + piece.chars().count() + tail.chars().count() > 160 {
            break;
        }
        sentence.push_str(&piece);
        listed += 1;
    }
    sentence.push_str(tail);
    (sentence, listed)
}

/// "I couldn't find “chat box”. Boxes I can see: Message the room, Search threads"
fn missing_field_sentence(elements: &[Element], name: &str) -> String {
    let boxes: Vec<&Element> = elements.iter().filter(|e| is_text_box(e)).collect();
    if boxes.is_empty() {
        return "I couldn't find a box to type into here".into();
    }
    match box_list(&boxes, &format!("I couldn't find “{name}”. Boxes I can see: "), "") {
        (sentence, 1..) => sentence,
        _ => format!("I couldn't find “{name}” here"),
    }
}

fn ambiguous_field_sentence(found: &[&Element], name: &str) -> String {
    match box_list(found, &format!("More than one box fits “{name}”: "), ". Say its full name") {
        (sentence, 2..) => sentence,
        _ => "I found more than one field with that name".into(),
    }
}

fn rpc_code(error: &RpcError) -> String {
    match error {
        RpcError::Timeout => "timeout".into(),
        RpcError::Closed => "closed".into(),
        RpcError::Refused(c) => format!("refused:{}", code(c)),
    }
}

fn outcome_code(result: &Result<Decision, DecisionError>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(DecisionError::Proposal(p)) => format!("parse_error:{}", p.code()),
        Err(DecisionError::NoKey) => "no_key".into(),
        Err(DecisionError::Timeout) => "timeout".into(),
        Err(DecisionError::Http(n)) => format!("http_{n}"),
        Err(DecisionError::Transport) => "transport".into(),
        Err(DecisionError::Cancelled) => "cancelled".into(),
    }
}

fn verb_name(verb: &Verb) -> &'static str {
    match verb {
        Verb::Inspect { .. } => "inspect",
        Verb::Point { .. } => "point",
        Verb::Click { .. } => "click",
        Verb::ClickAt { .. } => "click_at",
        Verb::Scroll { .. } => "scroll",
        Verb::ScrollAt { .. } => "scroll_at",
        Verb::ReplaceField { .. } => "replace_field",
        Verb::TypeText { .. } => "type_text",
        Verb::TypeTextAt { .. } => "type_text_at",
        Verb::PressKey { .. } => "press_key",
        Verb::Wait { .. } => "wait",
        Verb::Ask { .. } => "ask",
        Verb::Finish { .. } => "finish",
        Verb::Stop { .. } => "stop",
    }
}

/// The verb name, and for ref-targeted verbs the target's AX role and enabled flag. No titles or values.
fn verb_facts(verb: &Verb, o: &Observation) -> (&'static str, Option<String>, Option<bool>) {
    let (name, target) = match verb {
        Verb::Inspect { target: Target::Ref(t) } => ("inspect", Some(t)),
        Verb::Inspect { .. } => ("inspect", None),
        Verb::Point { target: Target::Ref(t) } => ("point", Some(t)),
        Verb::Point { .. } => ("point", None),
        Verb::Click { target } => ("click", Some(target)),
        Verb::ClickAt { .. } => ("click_at", None),
        Verb::Scroll { target, .. } => ("scroll", Some(target)),
        Verb::ScrollAt { .. } => ("scroll_at", None),
        Verb::TypeTextAt { .. } => ("type_text_at", None),
        Verb::ReplaceField { target, .. } => ("replace_field", Some(target)),
        Verb::TypeText { target, .. } => ("type_text", target.as_ref()),
        Verb::PressKey { .. } => ("press_key", None),
        Verb::Wait { .. } => ("wait", None),
        Verb::Ask { .. } => ("ask", None),
        Verb::Finish { .. } => ("finish", None),
        Verb::Stop { .. } => ("stop", None),
    };
    let element = target.and_then(|t| find_element(o, t));
    (name, element.map(|e| code(&e.role)), element.map(|e| e.enabled))
}

fn withheld_code(reason: Withheld) -> &'static str {
    match reason {
        Withheld::ModalInserted => "withheld_modal",
        Withheld::CaptureUnavailable => "withheld_capture_unavailable",
        Withheld::TargetGone => "withheld_target_gone",
        Withheld::Occluded => "withheld_occluded",
        Withheld::Incoherent => "withheld_incoherent",
    }
}

fn withheld_sentence(reason: Withheld) -> &'static str {
    match reason {
        Withheld::ModalInserted => "Something popped up over that window, so I stopped",
        Withheld::CaptureUnavailable => "I can't see that window right now",
        Withheld::TargetGone => "That window went away",
        Withheld::Occluded => "Something is covering that window",
        Withheld::Incoherent => "The window changed while I was looking",
    }
}

/// Runs one goal to its end. Returns when the goal is finished, stopped,
/// interrupted or failed; shelf/phase events are emitted on the way.
pub(super) async fn run_goal(run: Run, gen: u64, cancel: watch::Receiver<bool>) {
    let (navigation, launch) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return; }
        (core.navigation.take(), core.launch.take())
    };
    if let Some(request) = navigation {
        let _ = navigate(&run, gen, cancel, request).await;
    } else if let Some(plan) = launch {
        let _ = launch_app(&run, gen, cancel, plan).await;
    } else {
        let _ = drive(&run, gen, cancel).await;
    }
}

async fn drive(run: &Run, gen: u64, cancel: watch::Receiver<bool>) -> Option<()> {
    let mut last_receipt: Option<Receipt> = None;
    // Set once an act is sent; `last_receipt` can't tell, as each decision takes it.
    let mut acted = false;
    // `at` acts whose pixels changed before the press, re-planned from a fresh look (twice at most).
    let mut replans = 0u8;
    // The box a direct typing command named, by label and role, for a following Return (`submit`).
    let mut bound_field: Option<(String, String)> = None;
    for step in 0..MAX_STEPS_AUTOPILOT {
        run.alive(gen)?;
        if step >= if (run.deps.caps)().autopilot { MAX_STEPS_AUTOPILOT } else { MAX_STEPS } { break; }
        run.emit(phase_event("thinking"));

        // Checked before the target wait: with decisions off no window is ever
        // bound, so waiting would only end in a misleading "no app" message.
        if !(run.deps.caps)().decide {
            return run.end(gen, "warn", "decisions_off", "Model decisions are switched off");
        }
        let mut target = run.target.clone();
        let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
            .await
            .ok()
            .and_then(|r| r.ok().map(|v| *v == Some(true)))
            .unwrap_or(false);
        run.alive(gen)?;
        run.deps.activity.log("target_wait", json!({"bound":bound,"step":step}));
        if !bound {
            let why = run.core.lock().unwrap().target_failure.clone();
            return match why.as_deref() {
                Some("target_refused") => run.end(gen, "warn", "no_target", "I can't work in that app"),
                Some("target_gone") => run.end(gen, "warn", "no_target", "The app you were in has no window I can use"),
                _ => run.end(gen, "warn", "no_target", "I couldn't find an app to work in"),
            };
        }
        ensure_cue_clear(&run.rpc, &run.core).await;
        run.alive(gen)?;

        let caps = (run.deps.caps)();
        if !caps.decide {
            return run.end(gen, "warn", "decisions_off", "Model decisions are switched off");
        }
        let (profile, goal, rev) = {
            let core = run.core.lock().unwrap();
            (core.profile.clone(), core.goal.clone(), core.intent_revision)
        };
        let resolved = (run.deps.profile)(profile.as_deref());
        run.deps.activity.log("profile", match &resolved {
            Some((c, level, vision)) => json!({"found":true,"vision":vision,"level":format!("{level:?}").to_lowercase(),"provider":c.key_name.as_deref().map(code),
                "model":code(&c.model),"route":format!("{:?}",c.route).to_lowercase()}),
            None => json!({"found":false,"level":"none","why":if profile.is_none() {"none_selected"} else {"unqualified_or_stale"}}),
        });
        let Some((config, level, vision)) = resolved else {
            return run.end(gen, "warn", "no_profile", "Choose a qualified model first");
        };
        let Some(Goal { text: goal_text, handles, field, then }) = goal else {
            return run.end(gen, "steer", "no_goal", "Try Type “your text” into Field Name");
        };
        // The request read whole (review of 36583478): once it mentions a Return, Enter, sending or submitting, the
        // steps its words name are the only acts allowed, and anything the Host can't read exactly stops it before
        // any input. A named edit is its own checked replacement; its next step is read below.
        let request = if field.is_some() { Request::Free } else { read_request(&goal_text, &handles) };
        match request {
            Request::Unclear => {
                run.deps.activity.log("notice", json!({"code":"request_unclear"}));
                return run.end(gen, "steer", "request_unclear",
                    "I couldn't tell exactly what to do around Return, so I didn't do anything. Ask for one step and Return, like type “hi” and press enter");
            }
            Request::Draft => {
                run.deps.activity.log("notice", json!({"code":"submit_forbidden"}));
                return run.end(gen, "steer", "submit_forbidden",
                    "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message");
            }
            Request::Free | Request::Plan { .. } | Request::Only(_) => {}
        }
        let asked_key = request.asked();
        let only = match &request { Request::Only(p) => Some(p.clone()), _ => None };
        let (prior, tail) = match &request {
            Request::Plan { prior, tail, .. } => (prior.clone(), tail.clone().map_or(Tail::Ends, Tail::Next)),
            _ => (None, Tail::Ends),
        };
        let named_return = matches!(request, Request::Plan { .. });
        // After a named edit, a next step that sends is one clear Return, or one step and then the Return; decided
        // before the box is touched (reviews of 26332ff5 and 36583478: "…and press [Enter] twice" or "…and send it
        // only after I confirm" replaced the text first). A prohibition or condition there stops it too: the box is
        // never changed for a request the Host can't finish as said.
        let mut host_return = None;
        // A click that sends after a named edit ("…and click Send") must name one control on this screen before the
        // box is touched (review of c83f2a78: "…and click Send twice" edited, then refused).
        let mut then_click = None;
        if let Some(t) = then.as_deref() {
            match read_request(t, &handles) {
                Request::Only(Prior::Click(names)) => then_click = Some(names),
                Request::Unclear | Request::Plan { tail: Some(_), .. } => {
                    run.deps.activity.log("notice", json!({"code":"tail_unclear"}));
                    return run.end(gen, "steer", "tail_unclear",
                        "I couldn't tell exactly what you want after typing, so I didn't do anything. Ask for one step after it, like type “hi” into Message and press enter");
                }
                Request::Draft => {
                    run.deps.activity.log("notice", json!({"code":"submit_forbidden"}));
                    return run.end(gen, "steer", "submit_forbidden",
                        "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message");
                }
                Request::Plan { prior: None, chord, tail: None } => host_return = Some(chord),
                // A step that sends with no Return ("…and click Send") is read the same way once the edit went in,
                // as a goal of its own: exactly that step, once.
                Request::Plan { .. } | Request::Free | Request::Only(_) => {}
            }
        }
        // The Return the words name is the request's last step: once it goes, the request is over.
        let return_last = named_return && tail == Tail::Ends;

        let view = {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            let view = core.next_view;
            core.next_view += 1;
            view
        };
        // Only a model that passed the click-by-pixel test at qualification is sent a screenshot.
        let mut allow_image = vision;
        let observed = run.rpc.observe(view, allow_image).await;
        run.alive(gen)?;
        let observed_code = match &observed {
            Ok(_) => "ok".to_string(),
            Err(e) => rpc_code(e),
        };
        let observation = observed.ok().and_then(|v| parse_observation(v, view));
        run.deps.activity.log("observe", json!({"view":view,"rpc":observed_code,"parsed":observation.is_some(),
            "elements":observation.as_ref().map(|o| o.elements.len()),
            "withheld":observation.as_ref().and_then(|o| o.withheld).map(withheld_code)}));
        let Some(mut observation) = observation else {
            return run.end(gen, "warn", "observe_failed", "I lost sight of the window");
        };
        if let Some(reason) = observation.withheld {
            return run.end(gen, "warn", withheld_code(reason), withheld_sentence(reason));
        }
        if let Some(names) = &then_click {
            let screen: Vec<Vec<String>> = observation.elements.iter().map(|e| label_words(&e.label)).collect();
            if !screen.iter().any(|l| names_one(names, l, &screen)) {
                run.deps.activity.log("notice", json!({"code":"tail_unclear"}));
                return run.end(gen, "steer", "tail_unclear",
                    "I couldn't find exactly the one control you named after typing, so I didn't do anything");
            }
        }

        // Bind the direct command to one text control, never a nearby label or a
        // second field. The helper revalidates the same ref after approval.
        let (direct_target, goal_text) = if let Some(name) = &field {
            let found = named_fields(&observation.elements, name);
            let element = match found.as_slice() {
                [] => return run.end(gen, "steer", "field_not_found", &missing_field_sentence(&observation.elements, name)),
                [one] => *one,
                several => return run.end(gen, "steer", "field_ambiguous", &ambiguous_field_sentence(several, name)),
            };
            if !element.enabled {
                return run.end(gen, "steer", "field_disabled", &disabled_sentence(plain_label(&element.label), "type into"));
            }
            // The model matches a field only by its exact name, so a box found by its words ("the
            // message box") is named to it as it is on screen ("Message the room").
            let goal_text = match goal_label(&element.label) {
                Some(label) if !label.eq_ignore_ascii_case(name.trim()) => {
                    let rest = if goal_text.ends_with(" without submitting") { " without submitting" } else { "" };
                    format!("Type v1 into {label}{rest}")
                }
                _ => goal_text,
            };
            bound_field = Some((element.label.clone(), element.role.clone()));
            (Some(&element.element_ref), goal_text)
        } else {
            (None, goal_text)
        };

        // Never forward unexpected pixels. Re-read the protected profile after the potentially
        // slow capture and OCR: the image goes only while the same profile still has vision.
        if !allow_image {
            observation.image = None;
        } else {
            if !(run.deps.profile)(profile.as_deref())
                .is_some_and(|(_, current_level, current_vision)| current_level == level && current_vision) {
                return run.end(gen, "warn", "screenshots_off", "Window sharing changed. Please try again");
            }
            if !observation.image.as_ref().is_some_and(|i| i.format == "jpeg" && !i.base64.is_empty() && i.base64.len() <= 2_000_000) {
                // The helper withheld the picture (a password field, a sheet, anything unsafe): this
                // step is planned from the text list alone, and `at` is not allowed in it.
                run.deps.activity.log("screenshot_withheld", json!({"step":step}));
                observation.image = None;
                allow_image = false;
            }
        }
        run.alive(gen)?;
        let asked = std::time::Instant::now();
        let decided = run
            .deps
            .decider
            .decide(
                &config,
                DecisionRequest {
                    goal: goal_text,
                    intent_revision: rev,
                    last_receipt: last_receipt.take(),
                    observation: observation.clone(),
                    allow_image,
                },
                cancel.clone(),
            )
            .await;
        run.alive(gen)?;
        run.deps.activity.log("model_request", json!({"step":step,"provider":config.key_name.as_deref().map(code),
            "model":code(&config.model),"screenshot":allow_image,"latency_ms":asked.elapsed().as_millis() as u64,
            "outcome":outcome_code(&decided),"status":match &decided { Err(DecisionError::Http(n)) => Some(*n), _ => None }}));
        let proposal = match decided {
            Ok(decision) => decision.proposal,
            Err(error) => {
                if let DecisionError::Proposal(code) = &error {
                    // Daemon log only: the reason code, never the model's words.
                    eprintln!("[apex-driver] model answer unusable: {code}");
                }
                return match error_sentence(&error, acted) {
                    Some(text) => run.end(gen, "warn", "model_error", text),
                    None => None,
                }
            }
        };
        {
            let (verb, role, enabled) = verb_facts(&proposal.verb, &observation);
            run.deps.activity.log("decision", json!({"verb":verb,"role":role,"enabled":enabled}));
        }
        if proposal.view != view {
            return run.end(gen, "warn", "view_changed", "The screen changed before I could act");
        }
        // A pixel is meaningful only in the picture this step actually sent, and only inside it.
        if let Some(at) = at_of(&proposal.verb) {
            let inside = at[0] < observation.image_size[0] && at[1] < observation.image_size[1];
            if !(allow_image && observation.image.is_some() && inside) {
                run.deps.activity.log("notice", json!({"code":if inside { "at_without_screenshot" } else { "at_outside_image" }}));
                let text = error_sentence(&DecisionError::Proposal(ProposalError::BadValue), acted).unwrap_or("The model gave an answer I can't use");
                return run.end(gen, "warn", "model_error", text);
            }
        }
        if let Some(expected) = direct_target {
            if !matches!(&proposal.verb, Verb::ReplaceField { target, .. } if target == expected) {
                return run.end(gen, "steer", "field_mismatch", "I couldn't confirm the requested field");
            }
        }
        // A Return the words name gates the whole request, not just Return keys (review of 41693d25: Tab, Escape,
        // Backspace or a click went in its place or after it, and Finish reported "All done" with nothing pressed).
        let mut return_state = ReturnState::default();
        if let AskedReturn::Chord(want) | AskedReturn::After(want) = &asked_key {
            return_state = {
                let core = run.core.lock().unwrap();
                let done = if core.acts_since_edit == 0 { None } else { core.last_act.as_ref() };
                let met = match &asked_key {
                    AskedReturn::After(_) => prior.as_ref().is_some_and(|p| p.met_by(done, &handles)),
                    _ => true,
                };
                ReturnState {
                    prior_spent: core.prior_spent,
                    return_spent: core.return_spent,
                    tail_spent: core.tail_spent,
                    met,
                    return_ok: matches!(done, Some(Done::Key(k)) if submits(k).is_some()),
                    tail_ok: matches!(&tail, Tail::Next(n) if n.met_by(done, &handles)),
                }
            };
            if let Some((code, say)) = return_gate(want, &return_state, &tail, &proposal.verb, &observation) {
                run.deps.activity.log("notice", json!({"code":code}));
                let kind = match code {
                    "submit_spent" | "request_spent" => "status",
                    "submit_unconfirmed" | "tail_unconfirmed" => "warn",
                    _ => "steer",
                };
                return run.end(gen, kind, code, &say);
            }
        }
        // One step that sends and no Return: only exactly it, once; skipping it is not success, and nothing goes
        // after it (review of c83f2a78).
        if let Some(p) = &only {
            let (spent, ok) = {
                let core = run.core.lock().unwrap();
                let done = if core.acts_since_edit == 0 { None } else { core.last_act.as_ref() };
                (core.prior_spent, p.met_by(done, &handles))
            };
            let refused = if spent {
                Some(if ok { ("status", "request_spent", "I already did the step you asked for") }
                    else { ("warn", "step_unconfirmed", "I tried that once but couldn't confirm it went in, so I didn't do it again") })
            } else if matches!(proposal.verb, Verb::Finish { .. }) {
                Some(("steer", "step_skipped", "I didn't do the step you asked for, so that isn't done"))
            } else if is_effect(&proposal.verb) && !is_step(p, &proposal.verb, &observation) {
                Some(("steer", "step_mismatch", "That wasn't exactly the step you asked for, so I didn't do it"))
            } else {
                None
            };
            if let Some((kind, code, say)) = refused {
                run.deps.activity.log("notice", json!({"code":code}));
                return run.end(gen, kind, code, say);
            }
        }
        // The step before the Return is judged only until the Return went; after it, `return_gate` binds the one
        // step named after it.
        if let (AskedReturn::After(_), Some(p), false) = (&asked_key, &prior, return_state.return_spent) {
            if let Some(code) = prior_mismatch(p, &proposal.verb, &observation) {
                run.deps.activity.log("notice", json!({"code":code}));
                let say = match code {
                    "edit_mismatch" => "I'd have typed somewhere other than the cursor, so I didn't. Say which box, like type “hi” into Message",
                    "step_mismatch" => "That wasn't the step you named before Return, so I didn't do it",
                    _ => "I couldn't find exactly the one control you named, so I didn't click it",
                };
                return run.end(gen, "steer", code, say);
            }
        }

        let (sentence, ask, value) = match &proposal.verb {
            Verb::Inspect { target } => {
                // By Feel: inspecting a slider, stepper or number field hands the control to the
                // person's own hand. A refused or slow probe changes nothing: the loop goes on.
                let Target::Ref(target) = target else { continue };
                if !has_ref(&observation, target) { continue }
                if let Some(message) = probe_adjustable(run, gen, view, &observation, target).await? {
                    // A word is draggable only when the drag would be allowed: `dial` writes need
                    // supervised (read now). Otherwise say so in plain words instead of a dead word.
                    if !((run.deps.caps)().supervised && level == Level::Supervised) {
                        return run.end(gen, "warn", "adjust_needs_supervised", "I found it, but adjusting it needs supervised mode");
                    }
                    // The goal is handed to the person's hand, so `continue` must not restart it.
                    {
                        let mut core = run.core.lock().unwrap();
                        if core.planning_generation != gen {
                            return None;
                        }
                        core.goal = None;
                    }
                    // `ready` first, or the app's `ready` would wipe the draggable word on arrival.
                    run.emit(phase_event("ready"));
                    run.emit(adjust_event(message));
                    return None;
                }
                continue;
            }
            Verb::Wait { seconds, .. } => {
                tokio::time::sleep(Duration::from_secs(u64::from(*seconds).clamp(1, 10))).await;
                run.alive(gen)?;
                continue;
            }
            Verb::Point { target } => {
                let text = match (match target { Target::Ref(t) => Some(t.as_str()), _ => None }).and_then(|t| label(&observation, t)) {
                    Some(label) => format!("Pointing at “{label}”"),
                    None => "Pointing at it on your screen".to_string(),
                };
                return run.end(gen, "status", "point", &text);
            }
            Verb::Ask { reason, .. } => {
                let text = match reason {
                    AskReason::AmbiguousTarget => "I found more than one match — which one do you mean?",
                    AskReason::TargetMissing => "I can't see what you're after — can you point me to it?",
                    AskReason::NeedsValue => "What should I type?",
                    AskReason::Other => "I need a little more from you",
                };
                return run.end(gen, "steer", "ask", text);
            }
            Verb::Finish { .. } => return run.end(gen, "status", "finish", "All done"),
            Verb::Stop { reason } => {
                let text = match reason {
                    StopReason::GoalImpossible => "I don't think that can be done here",
                    StopReason::Unsafe => "I stopped because that didn't look safe",
                    StopReason::UserRequested => "Stopped",
                    StopReason::Other => "I stopped here",
                };
                return run.end(gen, "status", "stop", text);
            }
            Verb::Click { target } => {
                let who = label(&observation, target);
                let ask = who.as_ref().map_or("Click that?".into(), |l| format!("Click “{l}”?"));
                let doing = who.map_or("Clicking that".into(), |l| format!("Clicking “{l}”"));
                (doing, ask, None)
            }
            Verb::ClickAt { .. } => ("Clicking there".into(), "Click here?".into(), None),
            Verb::ScrollAt { direction, .. } => {
                let way = if *direction == Direction::Down { "down" } else { "up" };
                (format!("Scrolling {way} there"), format!("Scroll {way} here?"), None)
            }
            Verb::Scroll { direction, target, .. } => {
                let way = if *direction == Direction::Down { "down" } else { "up" };
                match label(&observation, target) {
                    Some(l) => (format!("Scrolling “{l}” {way}"), format!("Scroll “{l}” {way}?"), None),
                    None => (format!("Scrolling the list {way}"), format!("Scroll {way}?"), None),
                }
            }
            Verb::ReplaceField { value, target } => {
                let literal = handles.get(value).filter(|v| {
                    !v.chars().any(char::is_control) && !v.contains(['\u{2028}', '\u{2029}'])
                        && v.encode_utf16().count() <= 512
                });
                let Some(literal) = literal else {
                    return run.end(gen, "steer", "bad_literal", "Put one line of text in double quotes and try again");
                };
                let ask = label(&observation, target).map_or("Type into this field?".into(), |l| format!("Type into “{l}”?"));
                ("Typing into the field".into(), ask, Some(literal.clone()))
            }
            Verb::TypeText { value, .. } => {
                // Multi-line text is allowed here only: \n (Return) and \t (Tab), nothing else.
                let literal = handles.get(value).filter(|v| type_text_literal_ok(v));
                let Some(literal) = literal else {
                    return run.end(gen, "steer", "bad_literal", "That text can't be typed — keep it to plain text under 4,000 characters");
                };
                let preview = type_preview(literal);
                (format!("Typing “{preview}”"), format!("Type “{preview}”?"), Some(literal.clone()))
            }
            Verb::TypeTextAt { value, .. } => {
                let literal = handles.get(value).filter(|v| type_text_literal_ok(v));
                let Some(literal) = literal else {
                    return run.end(gen, "steer", "bad_literal", "That text can't be typed — keep it to plain text under 4,000 characters");
                };
                let preview = type_preview(literal);
                (format!("Typing “{preview}” there"), format!("Type “{preview}” there?"), Some(literal.clone()))
            }
            Verb::PressKey { keys } => {
                if let Some(combo) = submits(keys) {
                    let armed = run.core.lock().unwrap().submit != Submit::None;
                    let typed = if armed { "Typed, but " } else { "" };
                    // Words that name a Return bind it: the model's answer can't turn "shift+return" (a new line in
                    // many chats) into a plain Return that sends, Autopilot included. Words that name one unclearly
                    // allow none (review of 0a6cd613).
                    if let AskedReturn::Chord(want) | AskedReturn::After(want) = &asked_key {
                        if *want != combo {
                            run.deps.activity.log("notice", json!({"code":"submit_key_mismatch"}));
                            let say = format!("{typed}that wasn't the key you asked for, so I didn't press it");
                            return run.end(gen, "steer", "submit_key_mismatch", &capitalized(&say));
                        }
                    }
                    // A Return the person named goes once per goal, whatever came of it: a second proposal, or one
                    // after Continue, is refused before anything is sent (review of 3e875f5f). One named after another
                    // step waits for something to have gone in first ("press - then enter" never Returns before the -).
                    if let AskedReturn::Chord(_) | AskedReturn::After(_) = &asked_key {
                        let mut core = run.core.lock().unwrap();
                        if core.planning_generation != gen {
                            return None;
                        }
                        if core.return_spent {
                            drop(core);
                            run.deps.activity.log("notice", json!({"code":"submit_repeat"}));
                            return run.end(gen, "status", "submit_spent", "I already tried Return for that, so I didn't press it again");
                        }
                        if matches!(asked_key, AskedReturn::After(_)) {
                            // Bound to the step the words name, not to a count of acts: a click instead of the typing,
                            // or Tab instead of minus, never unlocks it (review of d2d1d6ff).
                            let done = if core.acts_since_edit == 0 { None } else { core.last_act.as_ref() };
                            let met = prior.as_ref().is_some_and(|p| p.met_by(done, &handles));
                            if !met {
                                let code = match (&prior, core.acts_since_edit, &core.last_act) {
                                    (None, ..) => "submit_unsupported",
                                    (Some(_), 0, _) => "submit_early",
                                    (_, _, Some(Done::Unverified)) => "submit_unverified",
                                    _ => "submit_out_of_order",
                                };
                                drop(core);
                                run.deps.activity.log("notice", json!({"code":code}));
                                let say = match code {
                                    "submit_unsupported" => format!("{typed}I can't tell which step Return comes after, so I didn't press it. Ask for Return on its own"),
                                    "submit_early" => format!("{typed}Return comes after another step, so I didn't press it yet"),
                                    "submit_unverified" => format!("{typed}I couldn't confirm the step before Return went in, so I didn't press it"),
                                    _ => format!("{typed}the step before Return wasn't the one you asked for, so I didn't press it"),
                                };
                                return run.end(gen, "steer", code, &capitalized(&say));
                            }
                        }
                        // Spent when the act is sent, not here: a takeover before approval sends nothing.
                        core.pending_spend = Some(Spend::Return);
                    }
                    // After a named edit in this goal, the model never sends Return or Enter itself: it goes through
                    // the Host's one-use `submit` into that box, and once tried never again, Continue included
                    // (review of 69b7809d).
                    if armed {
                        return submit(run, gen, &combo).await;
                    }
                }
                let label = key_label(keys);
                (format!("Pressing {label}"), format!("Press {label}?"), None)
            }
        };

        // Write verbs only. Preview level (or supervised switched off) never acts.
        // `PressKey` and an untargeted `TypeText` act on whatever has keyboard focus: no element to look up.
        let target: Option<&String> = match &proposal.verb {
            Verb::Click { target } | Verb::Scroll { target, .. } | Verb::ReplaceField { target, .. } => Some(target),
            Verb::TypeText { target, .. } => target.as_ref(),
            // A pixel has no listed element: the helper checks the spot itself.
            Verb::PressKey { .. } | Verb::ClickAt { .. } | Verb::ScrollAt { .. } | Verb::TypeTextAt { .. } => None,
            _ => return None,
        };
        let supervised = (run.deps.caps)().supervised && level == Level::Supervised;
        if !supervised {
            return run.end(gen, "warn", "needs_supervised", "I can show you where, but clicking needs supervised mode");
        }
        if let Some(target) = target {
            let Some(element) = find_element(&observation, target) else {
                return run.end(gen, "warn", "element_missing", "I couldn't find that on screen");
            };
            if !element.enabled {
                let what = match &proposal.verb {
                    Verb::Click { .. } => "click",
                    Verb::Scroll { .. } => "scroll",
                    _ => "type into",
                };
                return run.end(gen, "steer", "element_disabled", &disabled_sentence(plain_label(&element.label), what));
            }
        }
        if !run.core.lock().unwrap().budget_left_for((run.deps.caps)().autopilot) {
            run.alive(gen)?;
            run.deps.activity.log("goal_end", json!({"kind":"status","code":"budget_limit"}));
            run.emit(shelf_event("status", "That's my limit for this session"));
            run.emit(ended_event("finished"));
            return None;
        }

        let at_act = at_of(&proposal.verb).is_some();
        // Only an edit the request goes on from arms the helper's one Return into it; with nothing after it, the
        // edit is the end of the request and leaves nothing pending (review of e3d9064b).
        let arm = bound_field.is_some() && then.is_some();
        // Which one-use step of a named Return this act is, spent the moment it is sent (review of 7f4ac432: an
        // unverified first step could be retried and then submitted).
        let spend = if let Some(p) = &only {
            is_step(p, &proposal.verb, &observation).then_some(Spend::Prior)
        } else if !named_return {
            None
        } else if matches!(&proposal.verb, Verb::PressKey { keys } if submits(keys).is_some()) {
            Some(Spend::Return)
        } else if return_state.return_spent {
            matches!(&tail, Tail::Next(n) if is_step(n, &proposal.verb, &observation)).then_some(Spend::Tail)
        } else if matches!(asked_key, AskedReturn::After(_)) && prior.as_ref().is_some_and(|p| is_step(p, &proposal.verb, &observation)) {
            Some(Spend::Prior)
        } else {
            None
        };
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            core.pending_spend = spend;
        }
        let receipt = confirm_and_act(run, gen, view, &proposal, &sentence, &ask, value.as_deref(), None, arm).await;
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation == gen {
                core.pending_spend = None;
            }
        }
        let receipt = receipt?;
        acted = true;
        if receipt.effects > 0 || receipt.status == ReceiptStatus::Uncertain {
            // Only a verified act is proof of the step a named Return follows; anything else that may have gone in
            // replaces the proof, so neither a later proposal nor Continue can lean on it (review of f2fa1fd7).
            let done = match &proposal.verb {
                _ if receipt.status != ReceiptStatus::Verified => Done::Unverified,
                Verb::TypeText { target: None, .. } => Done::Typed(value.clone().unwrap_or_default()),
                Verb::PressKey { keys } => Done::Key(keys.clone()),
                Verb::Click { target } => Done::Click(clicked(&observation, target)),
                Verb::ClickAt { .. } => Done::Click(None),
                _ => Done::Other,
            };
            let mut core = run.core.lock().unwrap();
            if core.planning_generation == gen {
                core.acts_since_edit += 1;
                core.last_act = Some(done);
            }
        }
        // The Return that ends the request ends it here, on its own receipt: nothing is planned after it, and
        // success is said only when it was seen to go in (review of 41693d25).
        // A zero-effect receipt never says it went (review of 7f4ac432).
        let went = receipt.effects >= 1;
        match spend {
            Some(Spend::Return) => {
                let key = match &proposal.verb { Verb::PressKey { keys } => key_label(keys), _ => "Return".into() };
                match receipt.status {
                    ReceiptStatus::Verified | ReceiptStatus::NotChecked if went && return_last =>
                        return run.end(gen, "status", "pressed", &format!("Pressed {key}")),
                    ReceiptStatus::NoVisibleChange if went && return_last =>
                        return run.end(gen, "warn", "pressed_no_change", &format!("Pressed {key}, but nothing seemed to change")),
                    // The one step after it goes only on a verified Return.
                    ReceiptStatus::Verified if went => {}
                    ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange =>
                        return run.end(gen, "warn", "submit_unverified", &format!("I couldn't confirm {key} went in, so I stopped")),
                    _ => {}
                }
            }
            // The one step of a request with no Return ends it on its own receipt.
            Some(Spend::Prior) if only.is_some() => match receipt.status {
                ReceiptStatus::Verified if went => return run.end(gen, "status", "finish", "All done"),
                ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange =>
                    return run.end(gen, "warn", "step_unverified", "I tried that once but couldn't confirm it went in"),
                _ => {}
            },
            // The step before the Return goes once: unverified, nothing more goes, Return included.
            Some(Spend::Prior) => match receipt.status {
                ReceiptStatus::Verified if went => {}
                ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange =>
                    return run.end(gen, "warn", "prior_unverified", "I couldn't confirm that went in, so I didn't press Return"),
                _ => {}
            },
            // The step named after the Return ends the request on its own receipt.
            Some(Spend::Tail) => match receipt.status {
                ReceiptStatus::Verified if went => return run.end(gen, "status", "finish", "All done"),
                ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange =>
                    return run.end(gen, "warn", "tail_unverified", "Pressed Return, but I couldn't confirm the step after it went in"),
                _ => {}
            },
            None => {}
        }
        match receipt.status {
            // The helper re-checked the pixels at the spot right before pressing and they had
            // changed (a page loaded, a list moved): nothing was done. Look again and re-plan.
            ReceiptStatus::Stale if at_act && receipt.detail == "content_changed" && replans < 2 => {
                replans += 1;
                run.deps.activity.log("notice", json!({"code":"content_changed","replan":replans}));
                last_receipt = Some(receipt);
                continue;
            }
            // A single-field command is complete. Don't send the edited field
            // back to the provider or let it propose a follow-up submit.
            ReceiptStatus::Verified if field.is_some() && receipt.effects == 1 => {
                // From here until a new goal, Return goes only through `submit`, once, into this box.
                if let Some((label, role)) = bound_field.take().filter(|_| then.is_some()) {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation != gen {
                        return None;
                    }
                    core.submit = Submit::Armed(label, role, value.clone().unwrap_or_default());
                }
                {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation == gen {
                        core.acts_since_edit = 0;
                        core.last_act = None;
                    }
                }
                // "…and press enter": sent by the Host, never planned.
                if let Some(combo) = host_return.as_deref() {
                    return submit(run, gen, combo).await;
                }
                // Anything else is a goal of its own, in the person's words, planned from a fresh look.
                let Some(next) = then.as_deref().and_then(Goal::parse) else {
                    return run.end(gen, "status", "typed", "Typed without submitting");
                };
                run.deps.activity.log("typed_then", json!({}));
                {
                    let mut core = run.core.lock().unwrap();
                    if core.planning_generation != gen {
                        return None;
                    }
                    core.goal = Some(next);
                }
                last_receipt = Some(receipt);
                continue;
            }
            ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange if field.is_some() =>
                return run.end(gen, "warn", "edit_unverified", "I couldn't verify the edit — check the field"),
            ReceiptStatus::Verified | ReceiptStatus::NotChecked => {}
            ReceiptStatus::NoVisibleChange => {
                run.deps.activity.log("notice", json!({"code":"no_visible_change"}));
                run.emit(shelf_event("status", "That didn't seem to change anything"));
            }
            ReceiptStatus::Uncertain => return held(run, gen),
            ReceiptStatus::Refused => return run.end(gen, "warn", "act_refused", "I wasn't able to do that"),
            ReceiptStatus::Stale => return run.end(gen, "warn", "act_stale", "The screen moved on, so I didn't do it"),
        }
        last_receipt = Some(receipt);
    }
    run.end(gen, "steer", "step_limit", "I've taken a lot of steps — tell me what to do next")
}

/// The Return after a verified direct edit ("…and press enter"). The goal is already spent (`confirm_and_act`
/// cleared it before the edit), so Continue after an uncertain Return never sends a second one. A fresh look must
/// still show exactly one enabled box with the same name and role; the helper then sends Return only while that
/// box holds keyboard focus, unprotected, with its app in front. No model is asked.
async fn submit(run: &Run, gen: u64, keys: &str) -> Option<()> {
    let (view, field) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        // Spent before anything else: whatever happens next, this goal sends no second Return.
        core.return_spent = true;
        let field = match std::mem::replace(&mut core.submit, Submit::Spent) {
            Submit::Armed(label, role, text) => Some((label, role, text)),
            _ => None,
        };
        core.goal = None;
        let Some(field) = field else {
            drop(core);
            return run.end(gen, "status", "submit_spent", "I already tried Return for that, so I didn't press it again");
        };
        let view = core.next_view;
        core.next_view += 1;
        (view, field)
    };
    let observed = run.rpc.observe(view, false).await;
    run.alive(gen)?;
    let Some(observation) = observed.ok().and_then(|v| parse_observation(v, view)) else {
        return run.end(gen, "warn", "observe_failed", "Typed, but I lost sight of the window, so I didn't press Return");
    };
    if observation.withheld.is_some() {
        return run.end(gen, "warn", "submit_withheld", "Typed, but the window changed, so I didn't press Return");
    }
    let found: Vec<&Element> = observation.elements.iter()
        .filter(|e| is_text_box(e) && e.role == field.1 && e.label == field.0 && shows_typed(e.value.as_deref(), &field.2))
        .collect();
    let target = match found.as_slice() {
        [one] if one.enabled => one.element_ref.clone(),
        _ => {
            run.deps.activity.log("notice", json!({"code":"submit_field_gone","found":found.len()}));
            return run.end(gen, "steer", "submit_field_gone", "Typed, but the box changed, so I didn't press Return");
        }
    };
    if !run.core.lock().unwrap().budget_left_for((run.deps.caps)().autopilot) {
        return run.end(gen, "status", "budget_limit", "That's my limit for this session");
    }
    let key = key_label(keys);
    let ask = match plain_label(&field.0) {
        Some(l) => format!("Press {key} in “{l}”?"),
        None => format!("Press {key} in this field?"),
    };
    run.deps.activity.log("submit", json!({}));
    let proposal = Proposal { view, verb: Verb::PressKey { keys: keys.into() }, note: None };
    let doing = format!("Pressing {key}");
    let receipt = confirm_and_act(run, gen, view, &proposal, &doing, &ask, None, Some(&target), false).await?;
    match receipt.status {
        // Said only when the Return was seen to go in (review of 26332ff5: a verified receipt with no effect).
        ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange if receipt.effects >= 1 =>
            run.end(gen, "status", "submitted", &format!("Typed and pressed {key}")),
        ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange =>
            run.end(gen, "warn", "submit_unverified", &format!("Typed, but I couldn't confirm {key} went in")),
        // Never retried: the goal is spent, so Continue only says so.
        ReceiptStatus::Uncertain => held(run, gen),
        ReceiptStatus::Refused if receipt.detail.starts_with("field_focus_changed") =>
            run.end(gen, "steer", "submit_unfocused", "Typed, but the box lost focus, so I didn't press Return"),
        // The helper's own record of the edit is gone (you moved or typed, or something else acted) or no longer
        // matches this box, or its text changed: never a Return into anything else.
        ReceiptStatus::Refused if receipt.detail.starts_with("submit_unarmed") =>
            run.end(gen, "steer", "submit_unarmed", "Typed, but something changed after typing, so I didn't press Return"),
        ReceiptStatus::Refused if receipt.detail.starts_with("field_value_changed") =>
            run.end(gen, "steer", "submit_changed", "Typed, but the text in the box changed, so I didn't press Return"),
        ReceiptStatus::Refused => run.end(gen, "warn", "act_refused", "Typed, but I couldn't press Return"),
        ReceiptStatus::Stale => run.end(gen, "warn", "act_stale", "Typed, but the screen moved on, so I didn't press Return"),
    }
}

/// Read-only `driver/dial` probe for one ref. `Some(Some(message))` when it is a numeric control;
/// `Some(None)` when the helper refuses, times out or answers badly; `None` once this goal is stale.
/// Bounded like the app's own dial path (3 s), and the whole decision task is aborted on
/// Stop/onset/takeover, so it can never hold any of those up.
async fn probe_adjustable(run: &Run, gen: u64, view: u64, observation: &Observation, target: &str) -> Option<Option<Value>> {
    let reading = timeout(Duration::from_secs(3), run.rpc.dial(view, target, "probe", None))
        .await
        .ok()
        .and_then(Result::ok);
    run.alive(gen)?;
    let number = |key: &str| reading.as_ref().and_then(|v| v[key].as_f64());
    let (Some(value), Some(min), Some(max)) = (number("value"), number("min"), number("max")) else {
        return Some(None);
    };
    Some(adjust_message(label(observation, target).as_deref(), view, target, value, min, max))
}

/// Delivery may be partial: suspend, never retry.
fn held(run: &Run, gen: u64) -> Option<()> {
    run.alive(gen)?;
    run.deps.activity.log("goal_end", json!({"kind":"warn","code":"held_uncertain"}));
    run.emit(shelf_event("warn", "I'm not sure that worked — paused"));
    run.emit(phase_event("held"));
    None
}

/// How a native handoff (open a URL in a browser, or open an app) ended once it was sent.
enum Handoff {
    Front,
    Behind,
    FocusUnknown,
    Refused,
    Unverified,
}

/// One native open: supervised access, budget, ⌘↵ (or Autopilot), the helper's prepared request,
/// then `driver/navigate`. It neither needs a bound window nor authorizes a keystroke, and never
/// exposes the request or any window to a model. `None` means the goal already ended.
async fn handoff(run: &Run, gen: u64, fields: Value, ask: &str, verb: &str) -> Option<Handoff> {
    let initial_caps = (run.deps.caps)();
    let (profile, rev, budget) = {
        let core = run.core.lock().unwrap();
        (core.profile.clone(), core.intent_revision, core.budget_left_for(initial_caps.autopilot))
    };
    let allowed = || {
        let caps = (run.deps.caps)();
        caps.decide && caps.supervised && matches!((run.deps.profile)(profile.as_deref()), Some((_, Level::Supervised, _)))
    };
    if !allowed() {
        let text = if verb == "launch" { "Opening an app needs supervised access" } else { "Opening a website needs supervised access" };
        run.end(gen, "warn", "needs_supervised", text);
        return None;
    }
    if !budget {
        run.end(gen, "warn", "budget_limit", "That's my limit for this session");
        return None;
    }
    run.emit(phase_event("thinking"));
    ensure_cue_clear(&run.rpc, &run.core).await;
    run.alive(gen)?;
    // The interrupt precedes new_goal, so sync the new revision with input still closed.
    let closed = run.rpc.fence(false, gen, rev).await;
    run.alive(gen)?;
    if !matches!(closed, Ok(ref reply) if reply["open"] == false && reply["planning_generation"] == gen) {
        run.end(gen, "warn", "navigate_prepare_failed", "I couldn't prepare that request");
        return None;
    }
    let (id, autopilot) = confirm_action(run, gen, ask, Some((fields, rev)), false).await?;
    if !allowed() || (autopilot && !(run.deps.caps)().autopilot) {
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "access_changed", "Access changed, so I stopped");
        return None;
    }
    let admitted = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        if core.budget_left_for(autopilot) {
            core.acting = true;
            core.effects += 1; // A lost response must never make the action free or replayable.
            true
        } else { false }
    };
    if !admitted {
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "budget_limit", "That's my limit for this session");
        return None;
    }
    run.emit(phase_event("acting"));
    run.deps.activity.log("act_sent", json!({"verb":verb}));
    let result = run.rpc.navigate(&id, gen, rev).await;
    run.deps.activity.log("act_result", json!({"verb":verb,"accepted":matches!(&result, Ok(v) if v["action_id"] == id && v["accepted"] == true),
        "frontmost":result.as_ref().ok().and_then(|v| v["frontmost"].as_bool())}));
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        core.acting = false;
    }
    Some(match result {
        Ok(v) if v["action_id"] == id && v["accepted"] == true => match v["frontmost"].as_bool() {
            Some(true) => Handoff::Front,
            Some(false) => Handoff::Behind,
            None => Handoff::FocusUnknown,
        },
        Err(RpcError::Refused(_)) => Handoff::Refused,
        _ => Handoff::Unverified,
    })
}

async fn navigate(run: &Run, gen: u64, cancel: watch::Receiver<bool>, request: Result<super::navigation::Navigation, ()>) -> Option<()> {
    let Ok(nav) = request else {
        return run.end(gen, "steer", "bad_navigation", "Use one website name or HTTPS address and one browser");
    };
    let Some(domain) = nav.url.domain() else {
        return run.end(gen, "warn", "bad_navigation", "I couldn't verify the website address");
    };
    // "go to youtube and search for jazz": the rest becomes the goal once the page is open.
    // Check it before anything is opened, so a request we can't carry out never starts.
    let rest_goal = match nav.rest.as_deref() {
        None => None,
        Some(text) => {
            if !(run.deps.caps)().decide {
                return run.end(gen, "warn", "decisions_off", "Model decisions are switched off");
            }
            match Goal::parse(text) {
                Some(goal) => Some(goal),
                None => return run.end(gen, "steer", "no_goal", &format!("I can open {domain}, but I couldn't tell what to do there")),
            }
        }
    };
    let ask = format!("Open {domain} in {}?", nav.browser);
    let fields = json!({"browser":nav.browser, "url":nav.url.as_str()});
    match handoff(run, gen, fields, &ask, "navigate").await? {
        Handoff::Front => {}
        Handoff::Behind => return run.end(gen, "warn", "navigate_background", &format!("Opened in {}, but it's behind other windows", nav.browser)),
        Handoff::FocusUnknown => return run.end(gen, "warn", "navigate_focus_unknown", &format!("I couldn't verify that {} came forward", nav.browser)),
        Handoff::Refused => return run.end(gen, "warn", "navigate_refused", &format!("I couldn't open the address in {}", nav.browser)),
        Handoff::Unverified => return run.end(gen, "warn", "navigate_unverified", "I couldn't verify the browser handoff"),
    }
    let Some(goal) = rest_goal else {
        return run.end(gen, "status", "navigate_sent", &format!("Sent the address to {}", nav.browser));
    };
    run.deps.activity.log("navigate_rest", json!({"browser":code(nav.browser)}));
    // Bind the window now in front and check it really is the browser just opened.
    (run.rebind)();
    let mut target = run.target.clone();
    let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
        .await.ok().and_then(|r| r.ok().map(|v| *v == Some(true))).unwrap_or(false);
    run.alive(gen)?;
    let same = super::navigation::bundle_id(nav.browser).is_some_and(|want| {
        run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(want))
    });
    if !bound || !same {
        return run.end(gen, "warn", "navigate_target_mismatch", &format!("Opened {domain} in {}, but I couldn't work in its window", nav.browser));
    }
    // Wait for the page itself, never a fixed time (review of d4c0365a): the bound window must show the
    // requested site and, when the browser says, have finished loading. A page that doesn't get there stops
    // the goal before anything is done in it. Stops at once if this goal is no longer the current one.
    let asked = Instant::now();
    let ready = loop {
        run.alive(gen)?;
        let page = run.rpc.page().await;
        run.alive(gen)?;
        if page.as_ref().is_ok_and(|v| page_shows(v, domain)) {
            break true;
        }
        match page {
            Err(RpcError::Closed) => return None,
            // A helper that didn't answer may still be busy: ask it nothing more in this goal.
            Err(RpcError::Timeout) => break false,
            _ => {}
        }
        if asked.elapsed() >= PAGE_WAIT {
            break false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    // Whether and how fast, never the address.
    run.deps.activity.log("page_wait", json!({"ready":ready,"ms":asked.elapsed().as_millis() as u64}));
    if !ready {
        return run.end(gen, "warn", "navigate_not_loaded", &format!("Opened {domain} in {}, but the page didn't finish loading", nav.browser));
    }
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        core.goal = Some(goal);
    }
    drive(run, gen, cancel).await
}

/// How long a browser handoff with more to do waits for the requested page.
const PAGE_WAIT: Duration = if cfg!(test) { Duration::from_millis(800) } else { Duration::from_secs(15) };

/// The bound window shows the site asked for, and the browser doesn't say it is still loading. Only a "www."
/// in front may differ (youtube.com shows www.youtube.com; www.example.org shows example.org). Any other
/// subdomain or parent is another site, so the rest of the goal never runs there (review of a40dba3c): Gmail
/// (mail.google.com) is not Google, YouTube Studio (studio.youtube.com) is not YouTube. A site that sends you
/// somewhere else (twitter.com to x.com) stops the goal. A browser that doesn't report loading is taken at
/// its address.
fn page_shows(page: &Value, domain: &str) -> bool {
    let Some(host) = page["host"].as_str().map(str::to_ascii_lowercase) else { return false };
    let site = |name: &str| name.strip_prefix("www.").filter(|rest| rest.contains('.')).unwrap_or(name).to_string();
    site(&host) == site(&domain.to_ascii_lowercase()) && page["loaded"].as_bool() != Some(false)
}

/// "open <app> [and …]": find the installed app, bring it forward (⌘↵ or Autopilot), bind its
/// window, then hand the rest of the goal to the planner in that app. A name that isn't an
/// installed app is an ordinary goal ("open the second message").
async fn launch_app(run: &Run, gen: u64, cancel: watch::Receiver<bool>, plan: super::session::LaunchPlan) -> Option<()> {
    if !(run.deps.caps)().decide {
        return run.end(gen, "warn", "decisions_off", "Model decisions are switched off");
    }
    // Let the goal-start bind settle first: a later driver/target would drop a prepared open.
    let mut target = run.target.clone();
    let _ = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some())).await;
    run.alive(gen)?;
    let resolved = run.rpc.resolve_app(&plan.app).await;
    run.alive(gen)?;
    run.deps.activity.log("resolve_app", json!({"rpc":match &resolved { Ok(_) => "ok".to_string(), Err(e) => rpc_code(e) },
        "bundle_id":resolved.as_ref().ok().and_then(|v| v["bundle_id"].as_str()).map(code)}));
    let (bundle, name) = match &resolved {
        Ok(v) => match (v["bundle_id"].as_str(), v["app"].as_str().and_then(plain_label)) {
            (Some(b), Some(n)) if !b.is_empty() && b.len() <= 255 => (b.to_string(), n),
            _ => return run.end(gen, "warn", "launch_unverified", "I couldn't verify that app"),
        },
        Err(RpcError::Refused(c)) if c == "target_refused" => {
            return run.end(gen, "warn", "no_target", "I can't work in that app");
        }
        Err(RpcError::Refused(c)) if c == "app_ambiguous" => {
            return run.end(gen, "warn", "launch_ambiguous", "More than one app has that name. Say its full name");
        }
        Err(RpcError::Refused(c)) if c == "app_not_found" => {
            // Not an installed app: the whole request is an ordinary goal in the current app.
            run.core.lock().unwrap().goal = plan.full;
            return drive(run, gen, cancel).await;
        }
        // Any other refusal stops: a request meant for another app never runs in this one.
        Err(_) => return run.end(gen, "warn", "launch_unverified", "I couldn't look up that app"),
    };
    let already = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&bundle))
        && *run.target.borrow() == Some(true);
    if !already {
        let fields = json!({"app_bundle":bundle});
        match handoff(run, gen, fields, &format!("Open {name}?"), "launch").await? {
            Handoff::Front => {}
            Handoff::Behind => return run.end(gen, "warn", "launch_background", &format!("Opened {name}, but it's behind other windows")),
            Handoff::FocusUnknown => return run.end(gen, "warn", "launch_focus_unknown", &format!("I couldn't verify that {name} came forward")),
            Handoff::Refused => return run.end(gen, "warn", "launch_refused", &format!("I couldn't open {name}")),
            Handoff::Unverified => return run.end(gen, "warn", "launch_unverified", &format!("I couldn't verify that {name} opened")),
        }
        if !plan.has_rest {
            return run.end(gen, "status", "launch_sent", &format!("Opened {name}"));
        }
        // Bind the window now in front and check it really is the app just opened.
        (run.rebind)();
        let mut target = run.target.clone();
        let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
            .await.ok().and_then(|r| r.ok().map(|v| *v == Some(true))).unwrap_or(false);
        run.alive(gen)?;
        let same = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&bundle));
        if !bound || !same {
            return run.end(gen, "warn", "launch_target_mismatch", &format!("Opened {name}, but I couldn't work in its window"));
        }
    } else if !plan.has_rest {
        return run.end(gen, "status", "launch_already", &format!("You're already in {name}"));
    }
    let Some(rest) = plan.rest else {
        return run.end(gen, "steer", "no_goal", &format!("{name} is open. Try Type “your text” into Field Name"));
    };
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        core.goal = Some(rest);
    }
    drive(run, gen, cancel).await
}

/// `typed`: this is the Return after a verified edit, so a declined or expired cue says the text stayed typed.
async fn confirm_action(
    run: &Run, gen: u64, ask: &str, navigation: Option<(Value, u64)>, typed: bool,
) -> Option<(String, bool)> {
    let action_id = random_hex(16)?;
    // Autopilot (owner-enabled): no cue and no ⌘↵ wait; the rest of admission is unchanged.
    let autopilot = (run.deps.caps)().autopilot;
    if autopilot {
        run.alive(gen)?;
        if let Some((fields, rev)) = &navigation {
            let reply = run.rpc.navigation_cue(&action_id, gen, *rev, fields.clone(), true).await;
            run.alive(gen)?;
            if !matches!(reply, Ok(v) if v["prepared"] == true && v["pending"] == false) {
                run.end(gen, "warn", "navigate_prepare_failed", "I couldn't prepare the browser request");
                return None;
            }
        }
        run.deps.activity.log("approval", json!({"outcome":"autopilot"}));
    } else {
        let (answer, approval) = oneshot::channel();
        let window = run.core.lock().unwrap().cue_window;
        let deadline = Instant::now() + window;
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen || core.cue.is_some() {
                return None;
            }
            core.cue = Some(Cue {
                action_id: action_id.clone(),
                deadline: deadline.into_std(),
                answer: Some(answer),
            });
            core.cue_off = Some(action_id.clone());
        }
        let on = match navigation {
            Some((fields, rev)) => run.rpc.navigation_cue(&action_id, gen, rev, fields, false).await,
            None => run.rpc.cue(&action_id, true).await,
        };
        if on.is_err() {
            // The helper may have armed its tap even though the reply failed: switch it off.
            {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation == gen && core.cue.as_ref().is_some_and(|c| c.action_id == action_id) {
                    core.cue = None;
                }
            }
            ensure_cue_clear(&run.rpc, &run.core).await;
        }
        run.alive(gen)?;
        run.deps.activity.log("cue", json!({"shown":on.is_ok(),"rpc":match &on { Ok(_) => "ok".to_string(), Err(e) => rpc_code(e) }}));
        if on.is_err() {
            run.end(gen, "warn", "cue_failed", "I couldn't ask for your OK");
            return None;
        }
        run.emit(confirm_event(&action_id, ask));

        let waited = timeout_at(deadline, approval).await;
        run.deps.activity.log("approval", json!({"outcome":match &waited {
            Ok(Ok(true)) => "approved", Ok(Ok(false)) => "declined", Ok(Err(_)) => "invalidated", Err(_) => "timeout" }}));
        match waited {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => {
                run.end(gen, "status", "declined", if typed { "Typed, but I didn't press Return" } else { "Okay, I won't do that" });
                return None;
            }
            Ok(Err(_)) => return None, // invalidated; whoever took the cue reported it
            Err(_) => {
                let expired = {
                    let mut core = run.core.lock().unwrap();
                    let ours = core.planning_generation == gen && core.cue.as_ref().is_some_and(|c| c.action_id == action_id);
                    if ours {
                        core.cue = None;
                    }
                    ours
                };
                if expired {
                    // The helper's ⌘↵/Esc tap must not outlive the cue the person was shown.
                    ensure_cue_clear(&run.rpc, &run.core).await;
                    run.emit(super::protocol::confirm_cleared(&action_id, "expired"));
                    // Only the Return expired: the edit before it was made and verified (review of 69b7809d).
                    let note = if typed { "Typed, but I didn't press Return" } else { "Nothing was changed — ask again whenever you're ready" };
                    run.end(gen, "status", "approval_expired", note);
                }
                return None;
            }
        }
    }
    run.alive(gen)?;
    // A capability pulled while the cue was pending voids the approval.
    let caps = (run.deps.caps)();
    if !(caps.decide && caps.supervised) {
        let rev = run.core.lock().unwrap().intent_revision;
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "supervised_revoked", "Supervised mode was switched off, so I didn't do it");
        return None;
    }
    if autopilot && !caps.autopilot {
        let rev = run.core.lock().unwrap().intent_revision;
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "autopilot_revoked", "Autopilot was switched off, so I didn't do it");
        return None;
    }
    Some((action_id, autopilot))
}

/// Cue → wait for the helper's key capture → fence open → act → receipt.
/// `None` ends the goal (declined, expired, interrupted or already reported).
async fn confirm_and_act(
    run: &Run,
    gen: u64,
    view: u64,
    proposal: &Proposal,
    doing: &str,
    ask: &str,
    value: Option<&str>,
    submit_into: Option<&str>,
    arm: bool,
) -> Option<Receipt> {
    let wire = act_json(proposal)?;
    // Only the Host's own Return names a field (`into`, outside the model's proposal grammar): the helper sends it
    // only while that field holds focus.
    if submit_into.is_some() && !matches!(&proposal.verb, Verb::PressKey { keys } if is_return(keys)) {
        return None;
    }
    if arm && !matches!(&proposal.verb, Verb::ReplaceField { .. }) {
        return None;
    }
    let (action_id, autopilot) = confirm_action(run, gen, ask, None, submit_into.is_some()).await?;
    let (rev, session) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        // A timeout or takeover after dispatch must not make a single edit
        // replayable via Continue, even if we never get its receipt.
        if core.goal.as_ref().is_some_and(|goal| goal.field.is_some()) {
            core.goal = None;
        }
        core.acting = true;
        (core.intent_revision, core.session.clone())
    };
    run.emit(phase_event("acting"));
    run.emit(shelf_event("status", doing));

    let opened = if autopilot { run.rpc.fence_autopilot(gen, rev).await } else { run.rpc.fence(true, gen, rev).await };
    if run.alive(gen).is_none() {
        return None;
    }
    if opened.is_err() {
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "fence_failed", "I couldn't start that");
        return None;
    }
    let binding = json!({"owner":{"kind":"driver_session","session":session},
        "planning_generation":gen,"intent_revision":rev,"view":view,"action_id":action_id});
    {
        // A one-use step is spent the moment its act goes, never before: a decline, Stop or takeover before this
        // point sent nothing (review of 7f4ac432).
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        core.spend_pending();
    }
    let verb = verb_name(&proposal.verb);
    run.deps.activity.log("act_sent", json!({"verb":verb}));
    let result = run.rpc.act(binding, wire, value, submit_into, arm).await;
    let receipt = match &result {
        Ok(v) => serde_json::from_value::<Receipt>(v.clone())
            .ok()
            .filter(|r| r.action_id == action_id && r.view == view && r.effects <= 1),
        _ => None,
    };
    run.deps.activity.log("act_result", match (&result, &receipt) {
        (_, Some(r)) => json!({"code":"ok","effects":r.effects}),
        (Ok(_), None) => json!({"code":"foreign_receipt"}),
        (Err(e), None) => json!({"code":rpc_code(e)}),
    });
    if let Some(r) = &receipt {
        run.deps.activity.log("verdict", json!({"status":format!("{:?}",r.status).to_lowercase(),"effects":r.effects}));
    }
    {
        // The effect happened even if the person interrupted meanwhile.
        let mut core = run.core.lock().unwrap();
        if let Some(r) = &receipt {
            core.effects += u32::from(r.effects);
        }
        if core.planning_generation == gen {
            core.acting = false;
        }
    }
    run.alive(gen)?;
    match (result, receipt) {
        (_, Some(receipt)) => Some(receipt),
        // A reply that is not ours (stale / foreign receipt) must never lead to another act.
        (Ok(_), None) => {
            run.end(gen, "warn", "foreign_receipt", "That didn't go through, so I stopped");
            None
        }
        (Err(RpcError::Timeout), _) => {
            held(run, gen);
            None
        }
        (Err(RpcError::Closed), _) => None,
        (Err(RpcError::Refused(_)), _) => {
            run.end(gen, "warn", "act_refused", "I wasn't able to do that");
            None
        }
    }
}

pub(super) fn new_goal(core: &Shared, text: &str) -> (u64, watch::Sender<bool>) {
    let navigation = super::navigation::parse(text);
    let launch = if navigation.is_none() { super::launch::parse(text) } else { None };
    let goal = if navigation.is_none() && launch.is_none() { Goal::parse(text) } else { None };
    let launch = launch.map(|l| super::session::LaunchPlan {
        app: l.app,
        has_rest: l.rest.is_some(),
        rest: l.rest.as_deref().and_then(Goal::parse),
        full: Goal::parse(text),
    });
    let mut core = core.lock().unwrap();
    core.goal = goal;
    core.submit = Submit::None;
    core.return_spent = false;
    core.prior_spent = false;
    core.tail_spent = false;
    core.pending_spend = None;
    core.acts_since_edit = 0;
    core.last_act = None;
    core.navigation = navigation;
    core.launch = launch;
    core.intent_revision += 1;
    // The caller has already interrupted; this is the generation to run under.
    (core.planning_generation, watch::channel(false).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(r: &str, role: &str, label: &str) -> Element {
        Element { element_ref: r.into(), role: role.into(), label: label.into(), enabled: true, frame: [0, 0, 1, 1],
                  value: None, actions: vec![] }
    }
    fn refs(elements: &[Element], name: &str) -> Vec<String> {
        named_fields(elements, name).iter().map(|e| e.element_ref.clone()).collect()
    }

    #[test]
    fn a_spoken_box_name_finds_the_one_box_it_means() {
        // Deck's message box is called "Message the room": "the message box" failed with "use its exact name".
        let deck = [el("e1", "AXButton", "Send"), el("e2", "AXTextArea", "Message the room"),
                    el("e3", "AXTextField", "Search threads")];
        assert_eq!(refs(&deck, "message box"), ["e2"]);
        assert_eq!(refs(&deck, "Message the room"), ["e2"], "the exact name still works");
        assert_eq!(refs(&deck, "messages field"), ["e2"]);
        assert!(refs(&deck, "chat message box").is_empty(), "every word said must be in the name");
        assert_eq!(refs(&deck, "search bar"), ["e3"]);
        assert!(refs(&deck, "chat box").is_empty(), "no word in common is no box");
        // YouTube in Brave: the page's own "Search" before the browser's address bar.
        let brave = [el("e1", "AXTextField", "Address and search bar"), el("e2", "AXComboBox", "Search")];
        assert_eq!(refs(&brave, "search box"), ["e2"]);
        assert_eq!(refs(&brave, "search bar"), ["e2"]);
        assert_eq!(refs(&brave, "address bar"), ["e1"]);
        // Two boxes that both hold every word come back, so the caller asks instead of guessing.
        let form = [el("e1", "AXTextField", "Email"), el("e2", "AXTextField", "Confirm email"),
                    el("e3", "AXTextField", "Name"), el("e4", "AXTextField", "Recipient email")];
        assert_eq!(refs(&form, "email field"), ["e1"]);
        assert_eq!(refs(&form, "confirm box"), ["e2"]);
        assert!(refs(&form, "recipient name box").is_empty(), "half the words is no box");
        assert_eq!(refs(&[el("e1", "AXTextField", "Work email"), el("e2", "AXTextField", "Home email")], "email box"), ["e1", "e2"]);
        assert_eq!(refs(&form, "text box").len(), 4);
        // "the text box" is the window's only box, when it has one. A box with no name can't be named
        // to the model, which matches a box only by its exact name.
        assert_eq!(refs(&[el("e1", "AXButton", "OK"), el("e2", "AXTextField", "Notes")], "text box"), ["e2"]);
        assert!(refs(&[el("e1", "AXButton", "OK"), el("e2", "AXTextField", "")], "text box").is_empty());
        assert!(refs(&[el("e2", "AXTextField", "Say “hi” message")], "message box").is_empty());
        // Only boxes count: never a button or visible words with the same name.
        assert!(refs(&[el("e1", "AXStaticText", "Message"), el("e2", "AXButton", "Message")], "message box").is_empty());
    }

    #[test]
    fn every_spoken_word_must_be_in_the_box_name() {
        let form = [el("e1", "AXTextField", "Last Name"), el("e2", "AXTextArea", "Message the room")];
        assert!(refs(&form, "first name field").is_empty());
        assert!(refs(&form, "name field").len() == 1);
        assert_eq!(refs(&form, "message box"), ["e2"]);
        assert!(refs(&form, "room message draft").is_empty());
    }

    #[test]
    fn only_a_bare_return_enter_send_or_submit_is_the_hosts_own_submit() {
        let own = |t: &str| read_request(t, &HashMap::new()) == Request::Plan { prior: None, chord: "return".into(), tail: None };
        for yes in ["press enter", "hit return", "press the Enter key", "press Return!", "hit enter.", "send it", "submit"] {
            assert!(own(yes), "{yes}");
        }
        for no in ["press enter twice", "press tab", "click send", "press cmd+tab", "send it to Bob"] {
            assert!(!own(no), "{no}");
        }
    }

    #[test]
    fn a_missing_or_doubled_box_names_the_boxes_in_one_short_sentence() {
        let deck = [el("e1", "AXButton", "Send"), el("e2", "AXTextArea", "Message the room"),
                    el("e3", "AXTextField", "Search threads"), el("e4", "AXTextField", "Draft 2")];
        assert_eq!(missing_field_sentence(&deck, "chat box"),
                   "I couldn't find “chat box”. Boxes I can see: Message the room, Search threads");
        assert_eq!(missing_field_sentence(&[el("e1", "AXButton", "Send")], "chat box"),
                   "I couldn't find a box to type into here");
        let long = "Abcdefghij klmnopqrs tuvwxyzabc defghijkl";
        let many: Vec<_> = (0..6).map(|i| el(&format!("e{i}"), "AXTextField", &long[..40 - i])).collect();
        let sentence = missing_field_sentence(&many, "chat box");
        assert!(sentence.chars().count() <= 160 && sentence.starts_with("I couldn't find “chat box”. Boxes I can see: "), "{sentence}");
        let form = [el("e3", "AXTextField", "Name"), el("e4", "AXTextField", "Recipient email")];
        assert_eq!(ambiguous_field_sentence(&form.iter().collect::<Vec<_>>(), "recipient name box"),
                   "More than one box fits “recipient name box”: Name, Recipient email. Say its full name");
        let twins = [el("e1", "AXTextField", "Note"), el("e2", "AXTextField", "Note")];
        assert_eq!(ambiguous_field_sentence(&twins.iter().collect::<Vec<_>>(), "Note"),
                   "I found more than one field with that name");
    }

    #[test]
    fn a_page_shows_exactly_the_site_asked_for_and_never_while_loading() {
        let shows = |host: Value, loaded: Value, domain: &str| page_shows(&json!({"host":host,"loaded":loaded}), domain);
        assert!(shows(json!("youtube.com"), json!(true), "youtube.com"));
        assert!(shows(json!("www.youtube.com"), json!(true), "youtube.com"));
        assert!(shows(json!("WWW.YouTube.com"), json!(null), "youtube.com"), "a browser that doesn't say is taken at its address");
        assert!(shows(json!("example.org"), json!(true), "www.example.org"));
        assert!(shows(json!("www.google.com"), json!(true), "google.com"));
        // Review of a40dba3c: another subdomain, or the parent, is another site.
        for (host, asked) in [
            ("mail.google.com", "google.com"),
            ("studio.youtube.com", "youtube.com"),
            ("music.youtube.com", "www.youtube.com"),
            ("www2.youtube.com", "youtube.com"),
            ("google.com", "mail.google.com"),
            ("www.youtube.com", "studio.youtube.com"),
            ("x.com", "twitter.com"),
        ] {
            assert!(!shows(json!(host), json!(true), asked), "{host} for {asked}");
        }
        assert!(!shows(json!("notyoutube.com"), json!(true), "youtube.com"));
        assert!(!shows(json!("youtube.com.example.org"), json!(true), "youtube.com"));
        assert!(!shows(json!("search.brave.com"), json!(true), "youtube.com"));
        assert!(!shows(json!("www.youtube.com"), json!(false), "youtube.com"));
        assert!(!shows(json!(null), json!(true), "youtube.com"));
        assert!(!shows(json!("com"), json!(true), "youtube.com"));
        assert!(!page_shows(&json!({}), "youtube.com"));
    }

    #[test]
    fn default_deps_start_with_empty_saved_agents() {
        assert!((Deps::inert().saved_agents)().is_empty());
        let tmp = tempfile::tempdir().unwrap();
        assert!((Deps::production(tmp.path().to_path_buf(), screenshots::Gate::new(tmp.path().to_path_buf())).saved_agents)().is_empty());
    }

    #[test]
    fn profiles_reply_with_agents_includes_agents_and_qualify_targets() {
        let caps = Capabilities {
            decide: true,
            supervised: false,
            autopilot: false,
            voice_local: true,
            voice_cloud: false,
        };
        let plain = profiles_reply(vec![json!({"id":"p1","name":"m","level":"preview"})], &caps);
        assert!(plain.get("agents").is_none());
        assert!(plain.get("qualify_targets").is_none());

        let rich = profiles_reply_with_agents(
            vec![json!({"id":"p1","name":"m","level":"preview"})],
            &caps,
            vec![json!({"id":"claude","name":"Claude","full_access":true})],
            vec![json!({"id":"agent:claude","name":"Claude","model":"m","qualified":"preview"})],
        );
        assert_eq!(rich["version"], 1);
        assert_eq!(rich["state"], "profiles");
        assert_eq!(rich["profiles"].as_array().unwrap().len(), 1);
        assert_eq!(rich["capabilities"]["decide"], true);
        assert_eq!(rich["capabilities"]["voice_local"], true);
        assert_eq!(rich["agents"][0]["id"], "claude");
        assert_eq!(rich["agents"][0]["full_access"], true);
        assert_eq!(rich["qualify_targets"][0]["id"], "agent:claude");
    }
}
