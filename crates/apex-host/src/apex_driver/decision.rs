//! The decision loop: observe → one model proposal → (preview) sentence or
//! (supervised) cue → approval → one act → receipt → next observation.
//! Every await is followed by a planning-generation re-check; the session
//! loop also aborts this task on any interrupt, so a stale task does nothing.
mod abroad;
mod admission;
mod carry;
mod consent;
mod desk;
mod direct;
mod explain;
mod native_action;
mod planned;
pub(super) use planned::Plan;
mod playback;
mod progress;
mod question;
mod risk;

use super::activity::{code, Activity};
use super::driver_rpc::{DriverRpc, NotQueued, RpcError};
use super::protocol::{adjust_event, adjust_message, confirm_event, ended_event, phase_event, plain_label, shelf_event};
use super::session::{random_hex, ActCharge, Cue, Goal, Shared, Submit, TargetHint};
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
/// Maximum replans before asking the user to try again on a stable window.
const MAX_STALE_FRAMES: usize = 3;

// The shared types, the adapter and the capability store are the real ones.
pub(super) use apex_adapters::live_decision::{
    decide_with_path as adapter_decide_with_path, Decision, DecisionConfig, DecisionError,
    DecisionRequest, ProposalError, Route,
};
#[cfg(test)]
pub(super) use apex_adapters::live_decision::{ADAPTER_VERSION, SCHEMA_VERSION};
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

/// Optional local diagnostics. Strip this field before the strict projection
/// decoder. Rebuild from typed values so unknown fields, timestamps, sample
/// identifiers and arbitrary strings cannot be forwarded or logged.
fn take_visual_timing(raw: &mut Value, view: u64, requested_image: bool) -> Option<Value> {
    // Native drafts have a distinct closed envelope with no timing field.
    if raw.get("native_kind").is_some() { return None; }
    let timing = raw.as_object_mut()?.remove("visual_timing")?;
    if raw["view"].as_u64()? != view || !raw["withheld"].is_null()
        || timing.as_object()?.len() != 4 || timing["view"].as_u64()? != view {
        return None;
    }
    let age = |name: &str| timing[name].as_u64().filter(|n| *n <= 600_000);
    match timing["source"].as_str()? {
        "one_shot" if requested_image && !raw["image"].is_null() => {
            let request = age("request_age_ms")?;
            let completion = age("completion_age_ms")?;
            (completion <= request).then(|| json!({"source":"one_shot",
                "request_age_ms":request,"completion_age_ms":completion}))
        }
        "stream_ocr" if raw["image"].is_null() => {
            let displayed = age("display_age_ms")?;
            let reused = timing["reused"].as_bool()?;
            Some(json!({"source":"stream_ocr","display_age_ms":displayed,"reused":reused}))
        }
        _ => None,
    }
}

/// Optional non-sensitive reason why a requested screenshot was omitted.
/// Stripped before strict `Observation` decoding; only allowlisted codes pass.
fn take_image_skip_reason(raw: &mut Value, view: u64, requested_image: bool) -> Option<&'static str> {
    if raw.get("native_kind").is_some() { return None; }
    let value = raw.as_object_mut()?.remove("image_skip_reason")?;
    if !requested_image || raw["view"].as_u64()? != view || !raw["withheld"].is_null() || !raw["image"].is_null() {
        return None;
    }
    match value.as_str()? {
        "screen_recording_off" => Some("screen_recording_off"),
        "protected_role" => Some("protected_role"),
        "timeout" => Some("timeout"),
        "node_limit" => Some("node_limit"),
        "depth_limit" => Some("depth_limit"),
        "incomplete_ax" => Some("incomplete_ax"),
        "missing_web_area" => Some("missing_web_area"),
        "child_surface" => Some("child_surface"),
        "capture_not_started" => Some("capture_not_started"),
        "minimized" => Some("minimized"),
        "capture_failed" => Some("capture_failed"),
        "coherence_failed" => Some("coherence_failed"),
        "window_changed" => Some("window_changed"),
        "jpeg_encode_failed" => Some("jpeg_encode_failed"),
        "os_unsupported" => Some("os_unsupported"),
        _ => None,
    }
}

pub(super) fn image_skip_sentence(reason: Option<&str>) -> &'static str {
    match reason {
        Some("screen_recording_off") => "Screenshots unavailable — running text-only. Enable Screen Recording in System Settings",
        Some("protected_role") => "Screenshot withheld for privacy (protected field in window) — running text-only",
        Some("timeout") => "Screenshot skipped (window check timed out) — running text-only",
        Some("node_limit") => "Screenshot skipped (window has too many elements to check) — running text-only",
        Some("depth_limit") => "Screenshot skipped (window layout too deep to check) — running text-only",
        Some("incomplete_ax") => "Screenshot skipped (could not finish checking window controls) — running text-only",
        Some("missing_web_area") => "Screenshot skipped (page content not visible to accessibility yet) — running text-only",
        Some("child_surface") => "Screenshot withheld (sheet or popover attached) — running text-only",
        Some("capture_not_started") => "Screenshot unavailable (capture did not start) — running text-only",
        Some("minimized") => "Screenshot unavailable (window is minimized) — running text-only",
        Some("capture_failed") => "Screenshot unavailable (capture failed) — running text-only",
        Some("coherence_failed") => "Screenshot withheld (window changed during safety check) — running text-only",
        Some("window_changed") => "Screenshot skipped (window changed during capture) — running text-only",
        Some("jpeg_encode_failed") => "Screenshot unavailable (image encoding failed) — running text-only",
        Some("os_unsupported") => "Screenshot unavailable (requires macOS 14 or later) — running text-only",
        _ => "Screenshots unavailable — running text-only",
    }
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
        Verb::OpenItem { target } => json!({"verb":"open_item","view":view,"ref":target}),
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

/// `type_text` is literal text only, within 4,000 UTF-16 units: no control character at all, so typing never
/// carries a hidden Return or Tab (primitive review of c83f2a78: "hello\n\n" previewed as "hello" and sent two
/// Returns). A key is always its own step.
pub(super) fn type_text_literal_ok(v: &str) -> bool {
    !v.is_empty()
        && v.encode_utf16().count() <= apex_core::computer_live::TYPE_TEXT_MAX_UNITS
        && !v.chars().any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}')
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
            Some(gate) => Box::pin(gate.decide(config, request, cancel, crate::agents::login_path())),
            None if request.allow_image => Box::pin(async { Err(DecisionError::Cancelled) }),
            None => Box::pin(adapter_decide_with_path(config, request, cancel, crate::agents::login_path())),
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
    /// Plan a request no exact command can read (`planned`). Off only where the exact path is tested by itself.
    pub general: bool,
}

impl Deps {
    /// Resolve the same identity as the picker. Never upgrade an unbound profile.
    pub(super) fn full_access_current(&self, core: &Shared) -> bool {
        self.full_access_profile(core).is_some()
    }

    fn full_access_profile(&self, core: &Shared) -> Option<Resolved> {
        let caps = (self.caps)();
        if !caps.decide || !caps.supervised { return None }
        let (id, profile) = {
            let core = core.lock().unwrap();
            (core.agent_id.clone()?, core.profile.clone()?)
        };
        let (qualified, Level::Supervised, vision) = (self.profile)(Some(&profile))? else { return None };
        super::agents::full_access_matches(&(self.saved_agents)(), &id, &profile, &qualified)
            .then_some((qualified, Level::Supervised, vision))
    }

    /// Nothing allowed, nothing qualified: the PR 1 shell behaviour.
    pub(super) fn inert() -> Self {
        Self {
            decider: Arc::new(AdapterDecider(None)),
            caps: Arc::new(Capabilities::default),
            profile: Arc::new(|_| None),
            mint: Arc::new(|_| Box::pin(async { Err("unavailable") })),
            saved_agents: Arc::new(Vec::new),
            activity: Activity::off(),
            general: false,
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
            general: true,
        }
    }
}

/// A profile must be recorded as `preview` or `supervised`; anything else
/// (including no record at all) refuses with `unqualified`.
pub(super) fn resolve_profile(records: &[QualRecord], id: &str) -> Option<Resolved> {
    // Profile IDs span versions, and older records can precede a fresh qualification.
    let record = records.iter().find(|r| {
        r.current_version()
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
        "subscription" => {
            let m = record.model.trim();
            if m.is_empty() || m.eq_ignore_ascii_case("default") {
                return None;
            }
            Route::Subscription
        }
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
        .filter(|r| r.current_version())
        .filter(|r| !r.model.trim().is_empty())
        .filter(|r| !(r.route == "subscription" && r.model.trim().eq_ignore_ascii_case("default")))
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
    let permitted = || {
        let caps = (deps.caps)();
        let core = core.lock().unwrap();
        caps.voice_cloud && match route {
            "gemini_live" => core.voice == "live" && caps.decide,
            "openai" | "gemini" => core.voice == "cloud",
            _ => false,
        }
    };
    if !permitted() { return None; }
    let token = timeout(Duration::from_secs(10), (deps.mint)(route.to_string())).await.ok()?.ok()?;
    permitted().then_some(token)
}

/// Send any pending cue-off to the helper (once). Safe to call repeatedly.
pub(super) async fn ensure_cue_clear(rpc: &DriverRpc, core: &Shared) {
    let id = {
        let core = core.lock().unwrap();
        if core.cue.is_some() { return; }
        let Some(id) = core.cue_off.clone() else { return };
        id
    };
    let slot = rpc.act_slot().await;
    let reply = {
        let mut core = core.lock().unwrap();
        if core.cue.is_some() || core.cue_off.as_ref() != Some(&id) { return; }
        let Ok(reply) = rpc.cue_off_start(slot, &id) else { return };
        core.cue_off = None;
        reply
    };
    let _ = DriverRpc::wait(reply).await;
}

pub(super) struct BackRequest {
    app: String,
    bundle: String,
}

/// Bind a qualified search to the requested site and original document.
/// The complete address stays inside the helper.
#[derive(PartialEq)]
pub(super) struct SearchOrigin {
    site: String,
    bundle: String,
    revision: u32,
}

impl SearchOrigin {
    fn read(page: &Value, site: &str, bundle: Option<String>) -> Option<Self> {
        let bundle = bundle.filter(|b| super::navigation::browser_bundle(b))?;
        if page["loaded"] != true || !page_shows(page,site) { return None; }
        // Pin the actual hostname once the requested domain matches.
        Some(Self { site:page["host"].as_str()?.into(), bundle, revision:page_revision(page)? })
    }
}

/// A search followed by an ordinal selection requires a new results revision.
pub(super) struct SearchPage {
    app: String,
    bundle: String,
    submit_view: u64,
    video: Option<usize>,
    baseline: std::sync::OnceLock<u32>,
    results: std::sync::OnceLock<u32>,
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
    /// Bind one exact window, never another of the app.
    pub(super) rebind_to: Arc<dyn Fn(super::session::TargetHint) + Send + Sync>,
    /// Set once for an explicit Back in this generation. An ordinary shortcut
    /// in an editor must never trigger a page read.
    pub back: std::sync::OnceLock<BackRequest>,
    pub search_origin: std::sync::OnceLock<SearchOrigin>,
    pub search_page: std::sync::OnceLock<SearchPage>,
}

impl Run {
    /// Session choice, checked at consent. Re-read the grant before observation, inference and dispatch.
    fn is_full_access(&self) -> bool {
        self.core.lock().unwrap().agent_id.is_some()
    }

    fn full_access_model(&self, gen: u64, request: Option<(&DecisionConfig, bool)>) -> Option<Resolved> {
        let current = self.deps.full_access_profile(&self.core);
        // The saved agent and qualification may both have moved to a different
        // path on the same origin while the helper was taking the picture.
        if current.as_ref().is_some_and(|(now, _, vision)| request.is_none_or(|(config, image)| {
            now.base_url == config.base_url && now.route == config.route
                && now.model == config.model && now.key_name == config.key_name && (!image || *vision)
        })) {
            return current;
        }
        let (code, message) = Approval::Full.revoked();
        self.end(gen, "warn", code, message);
        None
    }

    fn automatic_budget(&self) -> bool {
        (self.deps.caps)().autopilot || self.is_full_access()
    }

    fn alive(&self, gen: u64) -> Option<()> {
        (self.core.lock().unwrap().planning_generation == gen).then_some(())
    }
    fn emit(&self, value: Value) {
        let _ = self.out.send(value);
    }
    /// An exact command that can't read or prove this request passes it to the planned path instead of ending, with
    /// nothing said. Only while the goal has sent nothing the Host didn't verify itself (`Core::hand_over`).
    fn hand_over(&self, gen: u64, why: &str) -> bool {
        {
            let mut core = self.core.lock().unwrap();
            if !self.deps.general || core.planning_generation != gen || !core.hand_over(why) {
                return false;
            }
            drop(self.rpc.fence_start(false, gen, core.intent_revision, None));
        }
        self.deps.activity.log("handover", json!({"code":why}));
        true
    }
    /// Final sentence for this goal, then back to `ready`. The goal is over (finished,
    /// stopped, asked, declined, expired or failed), so a later `continue` must not restart
    /// it. Takeover, `held`, onset and pause never come here and keep the goal.
    fn end(&self, gen: u64, kind: &str, why: &str, text: &str) -> Option<()> {
        if self.hand_over(gen, why) {
            return None;
        }
        {
            let mut core = self.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            core.goal = None;
            core.plan.close();
            // An edit's pending Return ends with the request (declined, expired, refused or finished): the helper
            // stops listening for it, so moving the mouse afterwards is not a takeover (review of e3d9064b).
            // Spent too (review of ca416569): `submit` spends the Return before it observes or asks, so a declined,
            // expired, refused or unobserved Return ends here with the helper still listening. Closing an idle
            // helper's fence for this same generation changes nothing else.
            if core.submit != Submit::None {
                core.submit = Submit::Spent;
            }
            // An observation also watches for real input during inference. Disarm
            // that watch on every terminal response, even when no action ran.
            drop(self.rpc.fence_start(false, gen, core.intent_revision, None));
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
        DecisionError::SignIn => "This model's sign-in can't be used, so sign in to it again",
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
/// full set of requested words ("message box" is "Message the room"). More than one is a question, never a guess.
/// Only boxes whose names can be put in the goal count beyond the exact name: the model matches a box
/// only by its exact name, so it is told that name.
fn named_fields<'a>(elements: &'a [Element], name: &str) -> Vec<&'a Element> {
    const BOX_WORDS: [&str; 11] = ["the", "this", "that", "my", "box", "field", "bar", "area", "input", "text", "textbox"];
    // "Search messages" and "Filter by subject" are not places to draft a message.
    // A search control is still a valid target when the request actually names it.
    let requested = name_words(name);
    let drafts = requested.iter().any(|w| matches!(w.as_str(), "message" | "messages" | "subject" | "draft"))
        && !requested.iter().any(|w| matches!(w.as_str(), "search" | "filter" | "find"));
    let eligible = |e: &Element| is_text_box(e) && !(drafts && (e.role == "AXSearchField"
        || name_words(&e.label).iter().any(|w| matches!(w.as_str(), "search" | "filter" | "find"))));
    let exact: Vec<&Element> = elements.iter()
        .filter(|e| eligible(e) && e.label.trim().eq_ignore_ascii_case(name.trim()))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    let boxes: Vec<&Element> = elements.iter().filter(|e| eligible(e) && goal_label(&e.label).is_some()).collect();
    let wanted: Vec<String> = requested.into_iter().filter(|w| !BOX_WORDS.contains(&w.as_str())).collect();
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
    // Never give a partial match (such as Last Name for First Name) to the planner.
    if !boxes.iter().any(|e| hits(e) == wanted.len()) {
        return vec![];
    }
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

/// A request read whole (review of 36583478). Once the words mention a Return, Enter, sending or submitting, every
/// clause must be one the Host reads exactly, and the steps they name are the only acts allowed. Nothing the Host
/// can't read is handed to the model to interpret: a prohibition, a correction, a condition, a place ("in the search
/// box,") or an unknown verb stops the request before any input. Words never widen what may go; they can only name
/// it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Request {
    /// No delivery clause. Action authority is still required at dispatch.
    Free,
    /// Exactly these steps in this order and nothing else, each once: at most one step before a Return and at most
    /// one after it, or one step that sends and no Return ("click Send"). Each goes only once the one before it was
    /// seen to go in, and the last ends the request on its own receipt.
    Steps(Vec<Step>),
    /// Every clause read, no Return asked for, and one says not to do something ("but don't send it"): nothing goes,
    /// with the reason said. Leaving a draft is its own request (a named edit with nothing after it).
    Draft,
    /// Anything else: nothing goes.
    Unclear,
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

/// Inspect the masked syntax before an app switch. The same
/// prohibitions used for keys and Return apply to every follow-up,
/// including a bare label or unquoted dictated operand.
pub(super) fn restricted_handoff(masked: &str) -> bool {
    fold_keys(masked).split_whitespace().any(|word| {
        is_neg(word) || subwords(word).any(|part| matches!(part, "must" | "required"))
    })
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
    Step(Step),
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
        return click_names(rest, handles).map(|names| Clause::Step(Step::Click(names)));
    }
    let mut w = w;
    while let [rest @ .., last] = w {
        if !CLAUSE_TRAIL.contains(&last.as_str()) || rest.is_empty() { break }
        w = rest;
    }
    let (verb, rest) = w.split_first()?;
    match (verb.as_str(), rest) {
        ("type" | "write" | "enter", [h]) if handle(h, handles).is_some() => Some(Clause::Step(Step::Typed(h.clone()))),
        ("send" | "submit", [] | [_]) if rest.iter().all(|r| matches!(r.as_str(), "it" | "this" | "that" | "message")) =>
            Some(Clause::Step(Step::Return("return".into()))),
        ("send" | "submit", [the, message]) if the == "the" && message == "message" => Some(Clause::Step(Step::Return("return".into()))),
        ("press" | "hit" | "tap" | "push", _) => match return_chord(rest) {
            Some(c) => Some(Clause::Step(Step::Return(c))),
            None => spoken_key(rest).filter(|k| submits(k).is_none()).map(|k| Clause::Step(Step::Key(k))),
        },
        _ => return_chord(w).map(|c| Clause::Step(Step::Return(c))),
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
    let mut steps: Vec<Step> = Vec::new();
    let mut negative = false;
    for c in read {
        match c {
            None => return Request::Unclear,
            Some(Clause::Neg(_)) => negative = true,
            Some(Clause::Step(step)) => steps.push(step),
        }
    }
    let returns: Vec<usize> = steps.iter().enumerate().filter(|(_, s)| matches!(s, Step::Return(_))).map(|(i, _)| i).collect();
    match (returns.as_slice(), negative) {
        ([], true) => Request::Draft,
        // No Return: one step that sends, exactly ("click Send", "click “Save and Send”"), and nothing else, ever
        // (review of c83f2a78: "Click Send" was the model's to plan, and it clicked Delete and pressed Return).
        ([], false) if steps.len() == 1 => Request::Steps(steps),
        // One Return, at most one step before it and at most one after it.
        ([r], false) if *r <= 1 && steps.len() - r <= 2 => Request::Steps(steps),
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

/// One step of a request read whole: the only act it allows, exactly as the words name it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    /// Typing exactly this handle's text at the cursor.
    Typed(String),
    /// Pressing exactly this key combo, in the shared grammar; never a Return.
    Key(String),
    /// Clicking the one control on screen whose name is exactly one of these readings of the words, no more and no
    /// fewer, with no other control named by any of them.
    Click(Vec<Vec<String>>),
    /// Pressing exactly this Return chord ("return", "shift+return").
    Return(String),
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

/// Whether `verb` is exactly the step the words name: the text at the cursor, the key combo, a click on the one
/// control the words name, or the Return chord itself.
pub(super) fn is_step(step: &Step, verb: &Verb, o: &Observation) -> bool {
    match (step, verb) {
        (Step::Typed(h), Verb::TypeText { target: None, value }) => value == h,
        (Step::Key(k), Verb::PressKey { keys }) => keys == k,
        (Step::Click(names), Verb::Click { target }) => clicked(o, target).is_some_and(|(have, screen)| names_one(names, &have, &screen)),
        (Step::Return(want), Verb::PressKey { keys }) => submits(keys).is_some_and(|c| c == *want),
        _ => false,
    }
}

/// A step in plain words, for what was or wasn't done ("press Return", "type that").
fn step_words(step: &Step) -> String {
    match step {
        Step::Typed(_) => "type that".into(),
        Step::Key(k) | Step::Return(k) => format!("press {}", key_label(k)),
        Step::Click(_) => "click it".into(),
    }
}

/// The one check on a request read whole (`Request::Steps`). `done` steps were seen to go in; `tried` says the next
/// one was sent and not seen to go in. Only exactly the next step goes; nothing is retried; skipping a step is never
/// success; and once the last went, nothing more goes (Continue included). Whether a step went in is the helper's
/// proof on its receipt, never the words. Returns the refusal (kind, code, sentence), or `None` to go on.
pub(super) fn step_gate(steps: &[Step], done: usize, tried: bool, verb: &Verb, o: &Observation)
    -> Option<(&'static str, &'static str, String)> {
    let Some(next) = steps.get(done) else {
        return Some(("status", "request_spent", "I already did what you asked".into()));
    };
    let what = step_words(next);
    if tried {
        return Some(("warn", "step_unconfirmed", format!("I tried to {what} once but couldn't confirm it went in, so I didn't go on")));
    }
    if matches!(verb, Verb::Finish { .. }) {
        return Some(("steer", "step_skipped", format!("I didn't {what}, so that isn't done")));
    }
    if !is_effect(verb) || is_step(next, verb, o) {
        return None;
    }
    let returns = matches!(verb, Verb::PressKey { keys } if submits(keys).is_some());
    Some(match (next, returns, verb) {
        (Step::Return(_), true, _) => ("steer", "submit_key_mismatch", "That wasn't the key you asked for, so I didn't press it".into()),
        (Step::Return(k), false, _) => ("steer", "submit_due", format!("{} was next, so I didn't do anything else", key_label(k))),
        (_, true, _) => ("steer", "submit_early", "Return comes after another step, so I didn't press it yet".into()),
        (Step::Typed(_), _, Verb::ReplaceField { .. } | Verb::TypeText { .. } | Verb::TypeTextAt { .. }) => ("steer", "edit_mismatch",
            "I'd have typed somewhere other than the cursor, so I didn't. Say which box, like type “hi” into Message".into()),
        (Step::Click(_), _, Verb::Click { .. }) => ("steer", "click_mismatch",
            "I couldn't find exactly the one control you named, so I didn't click it".into()),
        _ => ("steer", "step_mismatch", "That wasn't exactly the step you asked for, so I didn't do it".into()),
    })
}

/// A verb that can put something into an app. Looking, pointing, waiting, asking and stopping are never gated.
fn is_effect(verb: &Verb) -> bool {
    matches!(verb, Verb::Click { .. } | Verb::ClickAt { .. } | Verb::Scroll { .. } | Verb::ScrollAt { .. }
        | Verb::ReplaceField { .. } | Verb::TypeText { .. } | Verb::TypeTextAt { .. } | Verb::PressKey { .. })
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

/// Never log arbitrary helper detail, even if it looks like a harmless token.
fn verdict_detail<'a>(verb: &Verb, receipt: &'a Receipt) -> Option<&'a str> {
    match receipt.detail.as_str() {
        "title_matched" if matches!(verb,Verb::Click { .. }) && receipt.status == ReceiptStatus::NotChecked
            && receipt.effects == 1 => Some("title_matched"),
        // A replacement can fail before the first key, while checking focus, selection or the approved draft.
        known @ ("not_a_text_field" | "field_not_readable" | "field_not_editable" | "field_already_matches"
            | "field_focus_failed" | "field_focus_changed" | "selection_failed" | "selection_unverified"
            | "field_changed" | "field_changed_before_dispatch" | "target_changed" | "window_moved_or_closed"
            | "moved" | "app_would_not_come_forward" | "stale" | "cancelled_or_stopped" | "human_input_during_action"
            | "human_event_tap_unavailable" | "bad_value" | "bad_proposal" | "not_approved" | "not_allowed"
            | "cue_pending" | "action_replayed" | "fence_closed")
            if matches!(verb, Verb::ReplaceField { .. }) && receipt.status == ReceiptStatus::Refused
                && receipt.effects == 0 => Some(known),
        known @ ("ax_target_gone" | "ax_element_changed" | "ax_role_changed" | "ax_disabled"
            | "ax_content_changed" | "ax_moved" | "ax_outside_window" | "ax_island_area"
            | "ax_occluded" | "ax_protected_field" | "ax_capture_unavailable" | "ax_unknown_ref"
            | "ax_stale" | "frame_changed" | "view_mismatch" | "binding_mismatch" | "revalidate_failed" | "content_changed"
            | "scroll_owner_unknown" | "point_outside_window") => Some(known),
        // Any other step the helper refused before it sent anything: why, as its own short code.
        known @ ("target_changed" | "moved" | "disabled" | "bad_proposal" | "not_approved" | "not_allowed" | "fence_closed"
            | "app_would_not_come_forward" | "window_moved_or_closed" | "human_input_during_action")
            if receipt.status == ReceiptStatus::Refused && receipt.effects == 0 => Some(known),
        _ => None,
    }
}

fn outcome_code(result: &Result<Decision, DecisionError>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(DecisionError::Proposal(p)) => format!("parse_error:{}", p.code()),
        Err(DecisionError::NoKey) => "no_key".into(),
        Err(DecisionError::SignIn) => "sign_in".into(),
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
        Verb::TypeWords { .. } => "type_words",
        Verb::OpenApp { .. } => "open_app",
        Verb::SwitchWindow { .. } => "switch_window",
        Verb::AskPerson { .. } => "ask_person",
        Verb::NotFound { .. } => "not_found",
        Verb::NewLine => "new_line",
        Verb::OpenItem { .. } => "open_item",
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
        Verb::TypeWords { target, .. } => ("type_words", target.as_ref()),
        Verb::OpenApp { .. } => ("open_app", None),
        Verb::SwitchWindow { .. } => ("switch_window", None),
        Verb::AskPerson { .. } => ("ask_person", None),
        Verb::NotFound { .. } => ("not_found", None),
        Verb::NewLine => ("new_line", None),
        Verb::OpenItem { target } => ("open_item", Some(target)),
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
pub(super) async fn run_goal(mut run: Run, gen: u64, cancel: watch::Receiver<bool>) {
    let (navigation, launch, planned, halted) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return; }
        // `new_goal` leaves nothing at all behind a bare halt: not even the words.
        let halted = core.goal.is_none() && core.navigation.is_none() && core.launch.is_none()
            && !core.plan.planned() && core.plan.goal().text.is_empty();
        (core.navigation.take(), core.launch.take(), core.plan.planned() || core.plan.unfinished(), halted)
    };
    if halted {
        run.end(gen, "status", "stop", stop_sentence(StopReason::UserRequested));
        return;
    }
    // Continue on a planned task goes on planning; its exact reading is over.
    if planned {
        let _ = planned::drive(&run, gen, cancel).await;
        return;
    }
    if let Some(request) = navigation {
        let _ = navigate(&run, gen, cancel.clone(), request).await;
    } else if let Some(plan) = launch {
        let _ = launch_app(&run, gen, cancel.clone(), plan).await;
    } else {
        let _ = drive(&run, gen, cancel.clone()).await;
    }
    let queued = {
        let core = run.core.lock().unwrap();
        core.planning_generation == gen && core.plan.planned()
    };
    if queued {
        // Proofs an exact command pinned to its own page don't apply to the planned steps.
        run.back = Default::default();
        run.search_origin = Default::default();
        run.search_page = Default::default();
        let _ = planned::drive(&run, gen, cancel).await;
    }
}

/// Coalesce a burst after a stale decision. Quiet only schedules a new observation.
/// It never certifies the old picture, grants approval or extends the retry budget.
async fn wait_for_repaint(run: &Run, gen: u64, mut cancel: watch::Receiver<bool>) -> Option<bool> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(2);
    let mut quiet_since = started;
    let mut latest = run.rpc.frame();
    let mut changes = 0;
    loop {
        run.alive(gen)?;
        if *cancel.borrow() { return None; }
        let current = run.rpc.frame();
        let now = Instant::now();
        if current != latest {
            latest = current;
            quiet_since = now;
            changes += 1;
        }
        let settled = now.duration_since(quiet_since) >= Duration::from_millis(350) && now < deadline;
        if settled || now >= deadline {
            run.deps.activity.log("frame_wait", json!({"ms":now.duration_since(started).as_millis() as u64,
                "changes":changes,"settled":settled}));
            return Some(settled);
        }
        tokio::select! {
            _ = cancel.changed() => return None,
            _ = tokio::time::sleep_until(deadline.min(now + Duration::from_millis(30))) => (),
        }
    }
}

/// What every step needs before it looks: decisions on, a bound window, no cue left over and a qualified model.
/// Ends the goal and returns `None` when one is missing.
async fn ready(run: &Run, gen: u64, step: usize) -> Option<(DecisionConfig, Level, bool, Option<String>)> {
    // Checked before the target wait: with decisions off no window is ever
    // bound, so waiting would only end in a misleading "no app" message.
    if !(run.deps.caps)().decide {
        { run.end(gen, "warn", "decisions_off", "Model decisions are switched off"); return None; }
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
        // The planner may still find a window for it in the list.
        if run.hand_over(gen, "no_window") { return None }
        let why = run.core.lock().unwrap().target_failure.clone();
        match why.as_deref() {
            Some("target_refused") => run.end(gen, "warn", "no_target", "I can't work in that app"),
            Some("target_gone") => run.end(gen, "warn", "no_target", "The app you were in has no window I can use"),
            _ => run.end(gen, "warn", "no_target", "I couldn't find an app to work in"),
        };
        return None;
    }
    ensure_cue_clear(&run.rpc, &run.core).await;
    model_ready(run, gen)
}

/// The rest of `ready`, which needs no window.
fn model_ready(run: &Run, gen: u64) -> Option<(DecisionConfig, Level, bool, Option<String>)> {
    run.alive(gen)?;
    let caps = (run.deps.caps)();
    if !caps.decide {
        { run.end(gen, "warn", "decisions_off", "Model decisions are switched off"); return None; }
    }
    let profile = run.core.lock().unwrap().profile.clone();
    let resolved = if run.is_full_access() {
        Some(run.full_access_model(gen, None)?)
    } else {
        (run.deps.profile)(profile.as_deref())
    };
    run.deps.activity.log("profile", match &resolved {
        Some((c, level, vision)) => json!({"found":true,"vision":vision,"level":format!("{level:?}").to_lowercase(),"provider":c.key_name.as_deref().map(code),
            "model":code(&c.model),"route":format!("{:?}",c.route).to_lowercase()}),
        None => json!({"found":false,"level":"none","why":if profile.is_none() {"none_selected"} else {"unqualified_or_stale"}}),
    });
    let Some((config, level, vision)) = resolved else {
        { run.end(gen, "warn", "no_profile", "Choose a qualified model first"); return None; }
    };
    Some((config, level, vision, profile))
}

/// One request to the model, about one frozen picture.
struct Asked {
    step: usize,
    view: u64,
    allow_image: bool,
    /// The window's generation and paint revision right before it was observed.
    frame_before: (u64, u64),
    observed_at: std::time::Instant,
    /// A native draft carries no picture, so a repaint alone doesn't outdate it.
    native: bool,
    kept: usize,
}

/// Asks the model for one step. `Some(None)`: the window moved first, so any answer is unusable.
async fn ask_model(run: &Run, gen: u64, config: &DecisionConfig, request: DecisionRequest, about: Asked,
    cancel: watch::Receiver<bool>) -> Option<Option<Result<Decision, DecisionError>>> {
    let Asked { step, view, allow_image, frame_before, observed_at, native, kept } = about;
    if run.is_full_access() {
        run.full_access_model(gen, Some((config, allow_image)))?;
    }
    run.alive(gen)?;
    let asked = std::time::Instant::now();
    // The model is raced against the window: a material repaint while it thinks drops the
    // request there and then, rather than waiting out an answer that describes a picture
    // no longer on screen. That answer is never used, so nothing stale can act. Bounded;
    // once the budget is spent and the window moves again, ask instead of acting on a
    // picture already known to be out of date.
    let current = run.rpc.frame();
    // A qualified native draft has no screenshot or OCR. A repaint
    // alone cannot change its input, but it still needs a new bound
    // view before any approval. A different window always cancels.
    let invalidated = |now: (u64, u64)| now.0 != frame_before.0
        || (!native && now.1 != frame_before.1);
    let decided = if invalidated(current) {
        // An observation can itself straddle a repaint. Do not send that image.
        run.deps.activity.log("frame_stale", json!({"step":step,"from":frame_before.1,
            "to":current.1,"kept":kept,"dropped":true,"before_request":true}));
        None
    } else {
        run.deps.activity.log("model_start", json!({"step":step,"view":view,"screenshot":allow_image,
            "since_observe_ms":observed_at.elapsed().as_millis() as u64,
            "frame_generation":frame_before.0,"frame_revision":frame_before.1}));
        let watching = run.deps.decider.decide(
            config,
            request,
            cancel,
        );
        let repainted = async {
            loop {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let now = run.rpc.frame();
                if invalidated(now) {
                    return now;
                }
            }
        };
        let answer = tokio::select! {
            answer = watching => Some(answer),
            now = repainted => {
                run.deps.activity.log("frame_stale", json!({"step":step,
                    "view":view,"abandoned_after_ms":asked.elapsed().as_millis() as u64,
                    "from":frame_before.1,"to":now.1,"kept":kept,"dropped":true}));
                None
            }
        };
        // The watcher only looks every 30 ms, so an answer landing in that gap would
        // otherwise be used although the window already moved. Read the counter again the
        // instant the answer is in hand: whatever changed before this read is still a
        // stale picture (review of 2f4756d9).
        match answer {
            Some(answer) => {
                let now = run.rpc.frame();
                if invalidated(now) {
                    run.deps.activity.log("frame_stale", json!({"step":step,
                        "from":frame_before.1,"to":now.1,"kept":kept,"dropped":true,
                        "view":view,"answer_after_ms":asked.elapsed().as_millis() as u64,
                        "on_arrival":true}));
                    None
                } else {
                    Some(answer)
                }
            }
            None => None,
        }
    };
    run.alive(gen)?;
    if let Some(answer) = &decided {
        run.deps.activity.log("model_request", json!({"step":step,"provider":config.key_name.as_deref().map(code),
            "view":view,"since_observe_ms":observed_at.elapsed().as_millis() as u64,
            "model":code(&config.model),"screenshot":allow_image,"latency_ms":asked.elapsed().as_millis() as u64,
            "outcome":outcome_code(answer),"status":match answer { Err(DecisionError::Http(n)) => Some(*n), _ => None }}));
    }
    Some(decided)
}

/// By Feel: inspecting a slider, stepper or number field hands the control to the person's own hand. `Some(true)`:
/// handed over, or refused with the reason said, and the goal is over. A refused or slow probe changes nothing.
async fn inspect(run: &Run, gen: u64, view: u64, observation: &Observation, target: &Target, level: Level) -> Option<bool> {
    let Target::Ref(target) = target else { return Some(false) };
    if !has_ref(observation, target) { return Some(false) }
    let Some(message) = probe_adjustable(run, gen, view, observation, target).await? else { return Some(false) };
    // A word is draggable only when the drag would be allowed: `dial` writes need
    // supervised (read now). Otherwise say so in plain words instead of a dead word.
    if !((run.deps.caps)().supervised && level == Level::Supervised) {
        run.end(gen, "warn", "adjust_needs_supervised", "I found it, but adjusting it needs supervised mode");
        return Some(true);
    }
    // The goal is handed to the person's hand, so `continue` must not restart it.
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        core.goal = None;
        core.plan.close();
        drop(run.rpc.fence_start(false, gen, core.intent_revision, None));
    }
    // `ready` first, or the app's `ready` would wipe the draggable word on arrival.
    run.emit(phase_event("ready"));
    run.emit(adjust_event(message));
    Some(true)
}

fn point_sentence(target: &Target, observation: &Observation) -> String {
    match (match target { Target::Ref(t) => Some(t.as_str()), _ => None }).and_then(|t| label(observation, t)) {
        Some(label) => format!("Pointing at “{label}”"),
        None => "Pointing at it on your screen".to_string(),
    }
}

fn ask_sentence(reason: AskReason) -> &'static str {
    match reason {
        AskReason::AmbiguousTarget => "I found more than one match — which one do you mean?",
        AskReason::TargetMissing => "I can't see what you're after — can you point me to it?",
        AskReason::NeedsValue => "What should I type?",
        AskReason::Other => "I need a little more from you",
    }
}

fn stop_sentence(reason: StopReason) -> &'static str {
    match reason {
        StopReason::GoalImpossible => "I don't think that can be done here",
        StopReason::Unsafe => "I stopped because that didn't look safe",
        StopReason::UserRequested => "Stopped",
        StopReason::Other => "I stopped here",
    }
}

async fn drive(run: &Run, gen: u64, cancel: watch::Receiver<bool>) -> Option<()> {
    // After the first query edit, Continue cannot replay the search. Only this
    // still-live generation owns its remaining steps.
    let mut local_goal: Option<Goal> = None;
    let mut edited_search: Option<(progress::Form, String)> = None;
    let mut previous_results: Option<progress::Results> = None;
    let mut confirmation: Option<progress::Confirmation> = None;
    let mut waited_for_player = false;
    let mut retried_scroll = false;
    let mut last_receipt: Option<Receipt> = None;
    // Set once an act is sent; `last_receipt` can't tell, as each decision takes it.
    let mut acted = false;
    // `at` acts whose pixels changed before the press, re-planned from a fresh look (twice at most).
    let mut replans = 0u8;
    // The box a direct typing command named, by label and role, for a following Return (`submit`).
    let mut bound_field: Option<(String, String)> = None;
    // An act whose effect the helper couldn't confirm (`Core::unproven`): the goal never ends as "All done" after it
    // (primitive review of 0a262acf: typing aimed at a button, or two blind scrolls, then Finish, said "All done").
    // A scroll the helper couldn't confirm (`Core::blind_scroll`): no other scroll follows it in this goal, only the
    // helper's own proof (the bound scroll bar moving the way it was scrolled) lets scrolling go on. The Host reading
    // progress off the screen was routed around in four reviews running (0a262acf, ab9f59fb, 9c8bb0f3 and the 011479e5
    // candidate). Both belong to the goal, not this generation: Continue keeps them, and an act sent in an earlier
    // generation whose receipt never settled counts as unproven here (primitive review of 94d1cfe1).
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        core.fold_sent();
    }
    // A moving window can exhaust this budget, never authorize a stale answer.
    let mut stale_frames = 0;
    for step in 0..MAX_STEPS_AUTOPILOT {
        run.alive(gen)?;
        if step >= if run.automatic_budget() { MAX_STEPS_AUTOPILOT } else { MAX_STEPS } { break; }
        run.emit(phase_event("thinking"));

        let (config, level, vision, profile) = ready(run, gen, step).await?;
        let (goal, rev) = {
            let core = run.core.lock().unwrap();
            (core.goal.clone(), core.intent_revision)
        };
        let goal = local_goal.clone().or(goal);
        let search_request = match goal.as_ref().map(progress::search_request).transpose() {
            Ok(request) => request.flatten(),
            Err(()) => return run.end(gen,"steer","search_site_unclear","I couldn't verify the search location"),
        };
        let home_video = search_request.as_ref().and_then(|request| request.home_video);
        let scoped_search = home_video.is_some() || search_request.as_ref().is_some_and(|request| request.source.is_some());
        let submitted_video = run.search_page.get().and_then(|page| page.video);
        let result_position = submitted_video.or_else(|| goal.as_ref().and_then(progress::scoped_position));
        if scoped_search && (!run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle)
            || (acted || local_goal.is_some() || edited_search.is_some())
                && !(acted && local_goal.is_some() && edited_search.is_some())) {
            return run.end(gen,"steer","web_source_unconfirmed","I couldn't verify the search results in this browser");
        }
        if result_position.is_some() && (acted != submitted_video.is_some() || local_goal.is_some() != submitted_video.is_some()
            || submitted_video.is_some() && (edited_search.is_some() || run.search_origin.get().is_none())
            || !run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle)) {
            return run.end(gen,"steer","web_source_unconfirmed","I couldn't verify the original results in a browser");
        }
        if let Some(request) = &goal {
            let source = super::session::WebSource::requested(&request.text);
            match direct::parse(request) {
                Ok(Some(operation)) if !acted && local_goal.is_none()
                    && (!source || matches!(operation,direct::Operation::OpenLink(_,Some(_)) | direct::Operation::Address(..))) => {
                    return direct::execute(run,gen,rev,level,operation).await;
                }
                Ok(None) if source && result_position.is_none() && !scoped_search =>
                    return run.end(gen,"steer","web_source_unconfirmed","I couldn't verify the starting page for this action"),
                Ok(None) => {}
                _ => return run.end(gen,"steer","document_unclear","Give me one exact action"),
            }
        }
        let player = match goal.as_ref().map(playback::Playback::parse).transpose() {
            Ok(value) => value.flatten(),
            Err(playback::Refusal::Medium) => return run.end(gen, "steer", "player_medium_unknown",
                "I couldn't verify that type of media, so I left playback alone"),
            Err(playback::Refusal::Unclear) => return run.end(gen, "steer", "playback_unclear",
                "Ask for one playback change that matches the current player"),
        };
        let scrolling = goal.as_ref().is_some_and(progress::latest_message);
        let replaces_selection = goal.as_ref().is_some_and(Goal::selection_only);
        let cursor_only = replaces_selection || goal.as_ref().is_some_and(Goal::cursor_only);
        // Only this generation's verified replacement can request a native
        // submit. Neither a proposed click nor an existing field value can.
        let submit_read = edited_search.is_some() && local_goal.is_some() && acted
            && run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle);
        let native_request = if let Some(rank) = submitted_video { Some(native_action::Kind::SearchVideo(rank)) }
        else if let Some(rank) = result_position { Some(native_action::Kind::ResultLink(rank)) }
        else if submit_read { Some(native_action::Kind::SearchSubmit) }
        else if home_video.is_some() { Some(native_action::Kind::HomeQuery) }
        else if scoped_search { Some(native_action::Kind::ResultQuery) } else {
            goal.as_ref().filter(|_| !acted && local_goal.is_none())
            .and_then(|goal| match player.map(|p| p.transition) {
                Some(playback::Transition::PausePlaying) => Some(native_action::Kind::Pause),
                Some(playback::Transition::ResumePaused) => Some(native_action::Kind::Resume),
                None => native_action::Kind::for_goal(goal),
            })
            .filter(|kind| kind.playback().is_none()
                || run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle))
        };
        let needs_player = player.is_some_and(|p| p.needs_state) && confirmation.is_none();
        if needs_player && !matches!(native_request, Some(native_action::Kind::Pause | native_action::Kind::Resume)) {
            return run.end(gen, "steer", "player_missing", "I couldn't check the state of the player in this window");
        }
        let search_site = search_request.as_ref().and_then(|request| request.site.as_deref());
        let search_tail = search_request.as_ref().map(|request| request.tail.clone());
        let resume = goal.as_ref().filter(|_| native_request == Some(native_action::Kind::Resume)).cloned();
        let Some(Goal { text: goal_text, handles, field, then, field_state, guarded: None }) = goal else {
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
            Request::Free | Request::Steps(_) => {}
        }
        // The only acts this request allows, in order, when its words were read whole.
        let browser_target = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle);
        let intent = admission::Intent::read(&goal_text,&handles,browser_target);
        let steps = match request {
            Request::Steps(s) => Some(s),
            Request::Free if field.is_none() => match &intent {
                admission::Intent::Ordered(step) => Some(vec![step.clone()]),
                _ => None,
            },
            _ => None,
        };
        if steps.as_deref().is_some_and(click_then_return) {
            return click_return(run, gen);
        }
        // After a named edit, a next step that sends is one clear Return, or one step and then the Return; decided
        // before the box is touched (reviews of 26332ff5 and 36583478: "…and press [Enter] twice" or "…and send it
        // only after I confirm" replaced the text first). A prohibition or condition there stops it too: the box is
        // never changed for a request the Host can't finish as said.
        let mut host_return = None;
        // A click that sends after a named edit ("…and click Send") must name one control on this screen before the
        // box is touched (review of c83f2a78: "…and click Send twice" edited, then refused).
        let mut then_click = None;
        if let Some(t) = then.as_deref() {
            let read = read_request(t, &handles);
            let then_steps = match &read { Request::Steps(s) => s.as_slice(), _ => &[] };
            match (&read, then_steps) {
                // Refused before the box is touched, as on its own.
                _ if click_then_return(then_steps) => return click_return(run, gen),
                (_, [Step::Click(names)]) => then_click = Some(names.clone()),
                (_, [Step::Return(chord)]) => host_return = Some(chord.clone()),
                // One step then the Return ("…and press - then enter"), or one step that sends: a goal of its own
                // once the edit went in, read the same way.
                (_, [_] | [_, Step::Return(_)]) | (Request::Free, _) => {}
                (Request::Draft, _) => {
                    run.deps.activity.log("notice", json!({"code":"submit_forbidden"}));
                    return run.end(gen, "steer", "submit_forbidden",
                        "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message");
                }
                _ => {
                    run.deps.activity.log("notice", json!({"code":"tail_unclear"}));
                    return run.end(gen, "steer", "tail_unclear",
                        "I couldn't tell exactly what you want after typing, so I didn't do anything. Ask for one step after it, like type “hi” into Message and press enter");
                }
            }
        }

        let (mut view, mut frame_before) = {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            let view = core.next_view;
            core.next_view += 1;
            (view, run.rpc.frame())
        };
        // Only a model that passed the click-by-pixel test at qualification is sent a screenshot.
        if replaces_selection && native_request != Some(native_action::Kind::Selection) {
            return run.end(gen, "steer", "selection_missing", "I couldn't confirm one selection to replace");
        }
        if let Some(condition) = field_state {
            if native_request != Some(native_action::Kind::Conditional(condition))
                || field.is_none() || then.is_some() || submit_read || search_request.is_some() {
                return run.end(gen, "steer", "field_unbound", "I couldn't check the field before editing");
            }
        }
        let mut allow_image = vision && !replaces_selection && !submit_read && !needs_player
            && field_state.is_none() && result_position.is_none() && !scoped_search;
        let mut observe_started = std::time::Instant::now();
        let mut again = 0;
        let mut observed = loop {
            let seen = run.rpc.observe_for_action(view, allow_image, gen,
                native_request.map(native_action::Kind::name), !submit_read && field_state.is_none() && result_position.is_none() && !scoped_search,
                result_position).await;
            run.alive(gen)?;
            // It was still drawing: nothing was shown to anyone and nothing was done, so look once it has settled.
            again += 1;
            if again >= planned::LOOK_LIMIT || !seen.as_ref().is_ok_and(|raw| raw["withheld"] == "incoherent") { break seen }
            tokio::time::sleep(planned::LOOK_AGAIN).await;
            run.alive(gen)?;
            let mut core = run.core.lock().unwrap();
            view = core.next_view;
            core.next_view += 1;
            drop(core);
            frame_before = run.rpc.frame();
            observe_started = std::time::Instant::now();
        };
        let observed_at = std::time::Instant::now();
        let timing = observed.as_mut().ok().and_then(|raw| take_visual_timing(raw, view, allow_image));
        let image_skip = observed.as_mut().ok().and_then(|raw| take_image_skip_reason(raw, view, allow_image));
        let observed_code = match &observed {
            Ok(_) => "ok".to_string(),
            Err(e) => rpc_code(e),
        };
        let (observation, mut draft) = match observed.ok().and_then(|v| native_action::Draft::read(v, view, native_request)) {
            Some((o, draft)) => (Some(o), draft),
            None => (None, None),
        };
        if draft.is_some() { allow_image = false; }
        run.deps.activity.log("observe", json!({"view":view,"rpc":observed_code,"parsed":observation.is_some(),
            "observe_ms":observed_at.duration_since(observe_started).as_millis() as u64,
            "visual_timing":timing.filter(|_| observation.is_some() && draft.is_none()),
            "elements":observation.as_ref().map(|o| o.elements.len()),
            "withheld":observation.as_ref().and_then(|o| o.withheld).map(withheld_code)}));
        if scoped_search && draft.is_none() {
            return run.end(gen,"steer","search_unavailable","I couldn't verify the search form on the requested page");
        }
        if result_position.is_some() && draft.is_none() {
            return run.end(gen,"steer","results_unclear","I couldn't confirm the order of the results");
        }
        if field_state.is_some() && draft.is_none() {
            return run.end(gen, "steer", "field_state_unknown", "I couldn't verify the focused field and its contents");
        }
        if replaces_selection && draft.is_none() {
            return run.end(gen, "steer", "selection_missing", "Select text in a local document first");
        }
        if needs_player && draft.is_none() {
            return run.end(gen, "steer", "player_missing", "I couldn't confirm the player was in the requested state");
        }
        if edited_search.is_some() && (!submit_read ||
            !matches!(draft.as_ref().map(|d| d.kind), Some(native_action::Kind::SearchSubmit))) {
            return run.end(gen, "steer", "search_changed", "I couldn't verify the edited search form");
        }
        let Some(mut observation) = observation else {
            return run.end(gen, "warn", "observe_failed", "I lost sight of the window");
        };
        if let Some(reason) = observation.withheld {
            return run.end(gen, "warn", withheld_code(reason), withheld_sentence(reason));
        }
        let mut revealed_goal = None;
        if let Some(initial) = draft.as_ref().filter(|d| d.kind == native_action::Kind::Reveal) {
            // Dispatching the move clears the shared goal. Only this live
            // generation may continue with the newly exposed control.
            let goal = resume?;
            let (fresh,proof,frame) = direct::expose(run,gen,rev,level,frame_before,&observation,initial).await?;
            run.alive(gen)?;
            revealed_goal = Some(goal);
            frame_before = frame;
            view = fresh.view;
            observation = fresh;
            draft = Some(proof);
            run.emit(phase_event("thinking"));
        }
        if let Some(names) = &then_click {
            let screen: Vec<Vec<String>> = observation.elements.iter().map(|e| label_words(&e.label)).collect();
            if !screen.iter().any(|l| names_one(names, l, &screen)) {
                run.deps.activity.log("notice", json!({"code":"tail_unclear"}));
                return run.end(gen, "steer", "tail_unclear",
                    "I couldn't find exactly the one control you named after typing, so I didn't do anything");
            }
        }

        if let Some(check) = &confirmation {
            if let progress::Selection::Playback { pause, .. } = &check.selection {
                if check.same_player(&observation, !pause) {
                    let message = if *pause { "Clicked Pause and the button now says Play" }
                        else { "Clicked Play and the button now says Pause" };
                    return run.end(gen, "status", "playback_changed", message);
                }
                if !waited_for_player && check.same_player(&observation, *pause) {
                    // An unchanged control can lag. Observe once more without
                    // another proposal, approval or input.
                    waited_for_player = true;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    run.alive(gen)?;
                    continue;
                }
                return run.end(gen, "warn", "playback_unverified", "I couldn't confirm the playback control changed");
            }
            return if check.changed(&observation) {
                run.end(gen, "status", "navigation_changed", "The view changed")
            } else {
                run.end(gen, "warn", "navigation_unverified", "I couldn't confirm the switch, so I stopped")
            };
        }
        let browser = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(super::navigation::browser_bundle);
        if let Some(site) = search_site {
            let page = if browser { run.rpc.page().await.ok() } else { None };
            run.alive(gen)?;
            let bundle = run.core.lock().unwrap().target_bundle.clone();
            let origin = page.as_ref().and_then(|page| SearchOrigin::read(page,site,bundle));
            if !origin.is_some_and(|o| match run.search_origin.get() {
                Some(bound) => *bound == o,
                None => run.search_origin.set(o).is_ok(),
            }) {
                return run.end(gen,"steer","search_site_changed","I couldn't verify the requested site in this window");
            }
        }
        if submitted_video.is_some() || previous_results.is_some() {
            let request = run.search_page.get()?;
            let page = run.rpc.page().await;
            run.alive(gen)?;
            let revision = page.ok().filter(|p| p["loaded"] == true
                && run.search_origin.get().is_none_or(|origin| p["host"] == origin.site)).as_ref().and_then(page_revision);
            if observation.app != request.app || run.core.lock().unwrap().target_bundle.as_ref() != Some(&request.bundle)
                || !revision.zip(request.baseline.get()).is_some_and(|(r, before)| r > *before
                    && *request.results.get_or_init(|| r) == r)
            {
                return run.end(gen, "steer", "search_page_changed", "I couldn't verify the new results page");
            }
        }
        let selection = if let Some(rank) = result_position {
            let Some(checked) = draft.as_ref().filter(|d|
                browser && d.kind.position() == Some(rank) && Some(d.kind) == native_request) else {
                return run.end(gen,"steer","results_unclear","I couldn't confirm the requested result");
            };
            Some(progress::Selection::Ordinal { target:checked.field.clone() })
        } else if let Some(results) = &mut previous_results {
            match results.observe(&observation) {
                Ok(None) => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    run.alive(gen)?;
                    continue;
                }
                Ok(Some(target)) => Some(progress::Selection::Ordinal { target }),
                Err(()) => return run.end(gen, "steer", "results_unclear", "I couldn't confirm the order of the results"),
            }
        } else if scoped_search || field.is_some() || then.is_some() { None } else {
            match progress::Selection::resolve(&goal_text, &handles, &observation, browser, player.map(|p| p.transition)) {
                Ok(step) => step,
                Err(why) => return run.end(gen, "steer", "selection_missing", why),
            }
        };
        // Bind the direct command to one text control, never a nearby label or a
        // second field. The helper revalidates the same ref after approval.
        let no_return = goal_text.ends_with(" without pressing Return");
        let (direct_target, goal_text) = if let Some(name) = &field {
            let found = named_fields(&observation.elements, name);
            if field_state.is_some() && !matches!(found.as_slice(), [one]
                if super::session::FieldState::names(name,&one.label)
                    && draft.as_ref().is_some_and(|d|d.field == one.element_ref)) {
                return run.end(gen, "steer","field_unbound","I couldn't confirm which field to edit");
            }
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
                    let rest = if no_return || goal_text.ends_with(" without submitting") { " without submitting" } else { "" };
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
                run.deps.activity.log("screenshot_withheld", json!({"step":step,"reason":image_skip.unwrap_or("capture_unavailable_or_withheld")}));
                observation.image = None;
                allow_image = false;
            }
        }
        run.alive(gen)?;
        // Reject an unprovable follow-up before editing the original field.
        if let Some(tail) = search_tail.as_deref().filter(|tail| !tail.is_empty()) {
            if !browser || progress::result_position(tail).is_none() {
                return run.end(gen, "steer", "results_unavailable", "I need a browser and a position from first to fifth");
            }
        }
        let search = if let Some((form, tail)) = &edited_search {
            let submit = local_goal.as_ref()
                .and_then(|goal| progress::Search::after_edit(goal, &observation, form, tail));
            if submit.is_none() {
                return run.end(gen, "warn", "search_changed", "I couldn't verify the search field, so I stopped");
            }
            submit
        } else {
            match search_tail.map(|tail| progress::Search::start(tail, &observation)) {
                Some(Ok(None)) if search_site.is_some() || scoped_search =>
                    return run.end(gen,"steer","search_missing","I couldn't identify the search field on this site"),
                Some(Err(())) => return run.end(gen, "steer", "search_ambiguous", "I couldn't identify one search field and button"),
                Some(Ok(step)) => step,
                None => None,
            }
        };
        // The Mac projection trims field values and limits them to 120 characters.
        // Never leave a partial edit behind if the full query cannot be checked.
        if matches!(search, Some(progress::Search::Edit { .. }))
            && !handles.get("v1").is_some_and(|v| v.trim() == v && v.chars().count() <= 120)
        {
            return run.end(gen, "steer", "query_unverifiable",
                "Use up to 120 characters with no spaces at either end so I can check the search");
        }
        let mut proposal = if scoped_search && !submit_read {
            let Some(progress::Search::Edit { field,.. }) = &search else {
                return run.end(gen,"steer","search_missing","I couldn't verify the existing query");
            };
            if !browser || !draft.as_ref().is_some_and(|d| Some(d.kind) == native_request && &d.field == field) {
                return run.end(gen,"steer","search_changed","The search field changed, so I stopped");
            }
            Proposal { view, verb:Verb::ReplaceField { target:field.clone(), value:"v1".into() }, note:None }
        } else if result_position.is_some() {
            // The Host's independently ordered visible links and native
            // proof agree on exactly one ref. Never let the planner pick
            // another row, send the search query, or try a pixel fallback.
            Proposal { view, verb: Verb::Click { target:draft.as_ref()?.field.clone() }, note:None }
        } else if field_state.is_some() {
            // Neither the previous draft nor the typed literal goes to the planner.
            Proposal { view, verb: Verb::ReplaceField { target:direct_target?.clone(), value:"v1".into() }, note:None }
        } else if let Some(progress::Search::Submit { button, .. }) = &search {
            // The explicit query has been verified. The only permitted action is
            // a click on this fresh ref, subject to the same approval as any click.
            run.deps.activity.log("search_submit", json!({"step":step}));
            Proposal { view, verb: Verb::Click { target: button.clone() }, note: None }
        } else {
            // Nothing in this request reads as an exact command: plan it rather than ask the exact policy, which may
            // only answer for a control the request names word for word.
            let exact = steps.is_some() || direct_target.is_some() || selection.is_some() || search.is_some() || scrolling
                || cursor_only || !matches!(intent, admission::Intent::Observe);
            if !exact && run.hand_over(gen, "free_request") { return None; }
            let planner_goal = match (&search, &selection) {
                (Some(progress::Search::Edit { field, .. }), _) =>
                    format!("{goal_text}. First use replace_field on the search field {field} with value v1. No other action yet."),
                (_, Some(step)) => step.prompt(&goal_text),
                _ if scrolling => format!("{goal_text}. If the newest message is visible, finish. Otherwise scroll down 5 steps using the ref of the active conversation's scrollable list. Never use coordinates. If you cannot identify that list, ask. Omit notes."),
                _ => progress::draft_goal(goal_text, direct_target.map(String::as_str).filter(|_| then.is_none()), cursor_only),
            };
            let decided = ask_model(run, gen, &config, DecisionRequest {
                goal: planner_goal,
                intent_revision: rev,
                last_receipt: last_receipt.clone(),
                observation: observation.clone(),
                allow_image,
                planned: None,
                desktop: None,
                desktop_image: None,
            }, Asked { step, view, allow_image, frame_before, observed_at, native: draft.is_some(), kept: stale_frames },
                cancel.clone()).await?;
            let Some(decided) = decided else {
                if stale_frames < MAX_STALE_FRAMES && wait_for_repaint(run, gen, cancel.clone()).await? {
                    stale_frames += 1;
                    continue;
                }
                return run.end(gen, "steer", "frame_stale",
                    "The window kept changing while I was thinking, so I didn't act. Try again");
            };
            stale_frames = 0;
            match decided {
                Ok(decision) => {
                    last_receipt = None;
                    decision.proposal
                }
                Err(DecisionError::Proposal(apex_core::computer_live::ProposalError::Incomplete))
                    if scrolling && !retried_scroll => {
                    // No proposal was accepted. A new step must observe again;
                    // keep the last actual receipt, never replay its input.
                    retried_scroll = true;
                    continue;
                }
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
        let mut refreshed = None;
        if let Some(draft) = draft {
            if draft.kind == native_action::Kind::SearchSubmit && (!submit_read || !browser
                || !matches!(&search,Some(progress::Search::Submit { button,.. }) if *button == draft.field)) {
                return run.end(gen,"steer","search_changed","I couldn't verify the search button");
            }
            let playback = draft.kind.playback();
            if let Some(expected) = playback {
                if !browser || !matches!(&selection,Some(progress::Selection::Playback{pause,..}) if *pause == expected) {
                    return run.end(gen,"steer","player_changed","I couldn't verify the same player");
                }
            }
            if !draft.allows(&proposal.verb) {
                if playback.is_some() { return run.end(gen,"steer","player_changed","I couldn't confirm the playback control"); }
                return run.end(gen, "steer", "field_mismatch", "I couldn't confirm a single edit in the focused field");
            }
            // A document Return needs an uninterrupted read. If a paint
            // is pending, coalesce it before that one read. Only the fresh
            // proof and the helper's final checks can authorize the key.
            let started = Instant::now();
            let prior = run.rpc.frame();
            let mut changed = cancel.clone();
            while let Some(delay) = draft.kind.next_poll(frame_before,prior,run.rpc.frame(),started.elapsed()) {
                run.alive(gen)?;
                if *changed.borrow() { return None; }
                tokio::select! {
                    _ = changed.changed() => return None,
                    _ = tokio::time::sleep(delay) => (),
                }
            }
            let slot = run.rpc.act_slot().await;
            let (fresh,baseline,pending) = {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen || core.intent_revision != rev || *cancel.borrow() { return None; }
                let next = core.next_view;
                core.next_view += 1;
                let (baseline,pending) = run.rpc.refresh_start(slot,frame_before.0,next,gen,draft.kind.name(),view,draft.kind.position());
                (next,baseline,pending)
            };
            let queued = Instant::now();
            let response = match pending {
                Ok(rx) => DriverRpc::wait(rx).await,
                Err(_) => Err(RpcError::Closed),
            };
            run.alive(gen)?;
            let current = run.rpc.frame();
            let result = draft.validate_refresh(frame_before.0,baseline,current,response,fresh,&observation);
            run.deps.activity.log("native_refresh", json!({"view":fresh,"matched":result.is_ok(),
                "repainted":frame_before.1 != baseline.1,"detail":result.err().unwrap_or("ok"),
                "ms":queued.duration_since(started).as_millis() as u64}));
            if result.is_err() {
                if draft.kind.position().is_some() {
                    return run.end(gen,"steer","results_changed","The list of results changed, so I stopped");
                }
                if playback.is_some() { return run.end(gen,"steer","player_changed","The player changed, so I stopped"); }
                return run.end(gen, "steer", "field_changed", "I couldn't verify the same field and selection, so I stopped");
            }
            // No approval or effect has been issued for the draft. Everything
            // downstream uses the newly minted view and exact action.
            let literal = if draft.kind == native_action::Kind::SearchSubmit { None } else { handles.get("v1") };
            refreshed = native_action::Refreshed::bind(draft, fresh, literal);
            proposal.view = fresh;
            observation.view = fresh;
            view = fresh;
            frame_before = baseline;
        }
        // A request read whole allows exactly its steps, in order, each once, and nothing else; whether a step went
        // in is the helper's proof on its receipt (see `step_gate`).
        if let Some(steps) = &steps {
            let (done, tried) = {
                let core = run.core.lock().unwrap();
                (core.steps_done, core.step_tried)
            };
            if let Some((kind, code, say)) = step_gate(steps, done, tried, &proposal.verb, &observation) {
                run.deps.activity.log("notice", json!({"code":code}));
                return run.end(gen, kind, code, &say);
            }
        }

        if selection.as_ref().is_some_and(|step| !step.permits(&proposal.verb)) {
            return run.end(gen, "steer", "selection_mismatch", "I couldn't confirm that action");
        }
        if scrolling && !progress::scroll_step(&proposal.verb, &observation) {
            return run.end(gen, "steer", "scroll_mismatch", "I couldn't confirm where to scroll");
        }
        if search.as_ref().is_some_and(|step| !step.permits(&proposal.verb)) {
            return run.end(gen, "steer", "search_mismatch", "I couldn't confirm the next search step");
        }
        if cursor_only && !matches!(&proposal.verb, Verb::TypeText { target: None, value } if value == "v1") {
            return run.end(gen, "steer", "cursor_mismatch", "I couldn't confirm typing at the current cursor");
        }
        let (sentence, ask, value) = match &proposal.verb {
            Verb::Inspect { target } => {
                if inspect(run, gen, view, &observation, target, level).await? { return None }
                continue;
            }
            Verb::Wait { seconds, .. } => {
                tokio::time::sleep(Duration::from_secs(u64::from(*seconds).clamp(1, 10))).await;
                run.alive(gen)?;
                continue;
            }
            Verb::Point { target } => return run.end(gen, "status", "point", &point_sentence(target, &observation)),
            Verb::Ask { reason, .. } => {
                // The exact policy asks whenever nothing on screen carries the request's own words. The planner may look
                // further before anyone is asked.
                if *reason == AskReason::TargetMissing && run.hand_over(gen, "target_missing") { return None; }
                return run.end(gen, "steer", "ask", ask_sentence(*reason));
            }
            // Never decoded for an exact command (`decode_proposal`).
            Verb::TypeWords { .. } | Verb::OpenApp { .. } | Verb::SwitchWindow { .. }
                | Verb::AskPerson { .. } | Verb::NotFound { .. } | Verb::NewLine | Verb::OpenItem { .. } =>
                return run.end(gen, "steer", "action_unbound", "I couldn't match that action to your request, so I stopped"),
            Verb::Finish { .. } if run.core.lock().unwrap().unproven => {
                return run.end(gen, "warn", "finish_unconfirmed", "I stopped there, but I couldn't confirm every step went in")
            }
            Verb::Finish { .. } if intent.action(run.core.lock().unwrap().steps_done).is_some() => {
                return run.end(gen, "steer", "action_skipped", "I didn't complete every requested action")
            }
            Verb::Finish { .. } => return run.end(gen, "status", "finish", "All done"),
            Verb::Stop { reason } => return run.end(gen, "status", "stop", stop_sentence(*reason)),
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
                let ask = match (field_state,label(&observation,target)) {
                    (Some(super::session::FieldState::Empty),Some(l)) => format!("Type into the empty “{l}” field?"),
                    (Some(super::session::FieldState::Draft),Some(l)) => format!("Replace the draft in “{l}”?"),
                    (Some(super::session::FieldState::SearchVisible),Some(l)) =>
                        format!("Type into the empty “{l}” field and leave search unchanged?"),
                    (Some(_),None) => return run.end(gen,"steer","field_unbound","I couldn't verify the field name"),
                    (None,Some(l)) => format!("Type into “{l}”?"),
                    (None,None) => "Type into this field?".into(),
                };
                ("Typing into the field".into(), ask, Some(literal.clone()))
            }
            Verb::TypeText { value, .. } => {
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
                    // A previous field edit can arm a destination. It cannot
                    // authorize a Return the person never requested.
                    if steps.is_none() {
                        return run.end(gen,"steer","submit_not_requested","I didn't press Return because you didn't ask me to");
                    }
                    let armed = run.core.lock().unwrap().submit != Submit::None;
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
            // Typing is never aimed at a control that doesn't take text (primitive review of 0a262acf: the helper
            // clicked a button or a link to focus it). The helper proves the field itself; this refuses the plain cases
            // before anything is asked.
            if matches!(&proposal.verb, Verb::TypeText { .. }) && NOT_TEXT_ROLES.contains(&element.role.as_str()) {
                return run.end(gen, "steer", "not_a_text_box", "That isn't somewhere I can type, so I didn't type anything");
            }
        }
        let scroll_act = matches!(&proposal.verb, Verb::Scroll { .. } | Verb::ScrollAt { .. });
        if scroll_act && run.core.lock().unwrap().blind_scroll {
            run.deps.activity.log("notice", json!({"code":"scroll_no_progress"}));
            return run.end(gen, "steer", "scroll_no_progress", "I couldn't confirm the last scroll moved anything, so I stopped");
        }
        use admission::Authority;
        let source = if let Some(steps) = &steps {
            Authority::Ordered(steps.get(run.core.lock().unwrap().steps_done)?)
        } else if let Some(field) = direct_target {
            Authority::Field(field)
        } else if let Some(step) = &selection {
            Authority::Selection(step)
        } else if let Some(step) = &search {
            Authority::Search(step)
        } else if scrolling { Authority::Latest }
        else if cursor_only { Authority::Cursor }
        else {
            let action = {
                let core = run.core.lock().unwrap();
                if core.step_tried { None } else { intent.action(core.steps_done) }
            };
            let Some(action) = action else {
                return run.end(gen,"steer","action_unbound","I couldn't match that action to your request, so I stopped");
            };
            Authority::General(action)
        };
        let ordinary = matches!(source,Authority::General(_));
        let Some(bound) = admission::Bound::check(&proposal,&observation,source) else {
            return run.end(gen,"steer","action_unbound","I couldn't match that action to your request, so I stopped");
        };
        if let Some(progress::Search::Submit { tail, .. }) = &search {
            if !tail.is_empty() {
                let bundle = run.core.lock().unwrap().target_bundle.clone();
                let Some(bundle) = bundle.filter(|_| browser) else {
                    return run.end(gen, "steer", "results_unavailable", "I couldn't verify the browser search");
                };
                // A home-page transaction continues only with a one-shot
                // native proof of that submission's exact results.
                if home_video.is_none() {
                    let Some(results) = progress::Results::new(&observation, tail) else {
                        return run.end(gen, "steer", "results_unavailable", "I couldn't verify the requested position");
                    };
                    previous_results = Some(results);
                }
                run.search_page.set(SearchPage { app: observation.app.clone(), bundle, submit_view: view,
                    video:home_video, baseline:Default::default(), results:Default::default() }).ok()?;
            }
        }
        if selection.is_some() || matches!(search, Some(progress::Search::Edit { .. })) {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen { return None; }
            // A verified reveal already took the shared goal. Retain its
            // local copy only for the final opposing-control observation.
            local_goal = core.goal.take().or(revealed_goal);
            if matches!(selection, Some(progress::Selection::Back)) {
                let armed = core.target_bundle.as_ref().is_some_and(|bundle| {
                    super::navigation::browser_bundle(bundle)
                        && run.back.set(BackRequest { app: observation.app.clone(), bundle: bundle.clone() }).is_ok()
                });
                if !armed {
                    drop(core);
                    return run.end(gen, "warn", "back_unavailable", "I couldn't verify the browser, so I didn't press Back");
                }
            }
        }
        let video_submit = run.search_page.get().filter(|p| p.video.is_some()).map(|p| p.submit_view);
        let required = refreshed.as_ref().map_or(1,|proof| proof.remaining(video_submit));
        let automatic = run.automatic_budget();
        if !run.core.lock().unwrap().room_for_effects(automatic, required) {
            run.alive(gen)?;
            run.deps.activity.log("goal_end", json!({"kind":"status","code":"budget_limit"}));
            run.emit(shelf_event("status", "That's my limit for this session"));
            run.emit(ended_event("finished"));
            return None;
        }

        let at_act = at_of(&proposal.verb).is_some();
        // Only an edit the request goes on from arms the helper's one Return into it; with nothing after it, the
        // edit is the end of the request and leaves nothing pending (review of e3d9064b).
        // A step of a request read whole that a Return follows arms the helper the same way (primitive review of
        // 9b2760b5): the Return then goes only into the very field that step changed, still holding what it left
        // there, with real input in between ending the goal.
        // A click never does: no Return follows one (`click_then_return`).
        let feeds_return = steps.as_ref().is_some_and(|s| {
            let done = run.core.lock().unwrap().steps_done;
            matches!(s.get(done + 1), Some(Step::Return(_)))
                && matches!((s.get(done), &proposal.verb), (Some(Step::Typed(_)), Verb::TypeText { target: None, .. })
                    | (Some(Step::Key(_)), Verb::PressKey { .. }))
        });
        let arm = (bound_field.is_some() && then.is_some()) || feeds_return;
        // Past `step_gate`, an act of a request read whole is its next step: spent the moment it is sent, never
        // before (review of 7f4ac432: a takeover before approval sends nothing).
        let step_act = steps.is_some() && is_effect(&proposal.verb);
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            core.pending_step = step_act || ordinary;
            core.pending_scroll = scroll_act;
        }
        // Playing, going back and choosing a result are looking around. A press or a Return the words name may be the one that pays.
        let pays = matches!(selection, None | Some(progress::Selection::Switch { .. })) && search.is_none() && {
            let pressed = match &proposal.verb {
                Verb::Click { target } => find_element(&observation, target),
                Verb::ClickAt { at } => admission::innermost(&observation, *at),
                _ => None,
            };
            risk::may_pay(&proposal.verb, pressed, &observation, run.is_full_access())
        };
        let receipt = confirm_and_act(run, gen, view, Dispatch::Model(bound, pays.then_some(&observation)), &sentence, &ask, value.as_deref(), None, arm, frame_before, refreshed).await;
        {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation == gen {
                core.pending_step = false;
                core.pending_scroll = false;
            }
        }
        let receipt = receipt?;
        acted = true;
        let confirmed = receipt.status == ReceiptStatus::Verified && receipt.effects >= 1;
        {
            // Only this generation's own receipt settles the act it sent; with no receipt (`receipt?` above) the act
            // stays sent and unproven for the next generation.
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            core.settle_sent(scroll_act, confirmed,
                receipt.effects >= 1 || matches!(receipt.status, ReceiptStatus::Verified | ReceiptStatus::Uncertain));
            if ordinary && confirmed && receipt.effects == 1 {
                core.steps_done += 1;
                core.step_tried = false;
                // Keep the read-only follow-up for a clicked control
                // (including its adjustable handle), never for typed text.
                if matches!(proposal.verb,Verb::TypeText{..} | Verb::TypeTextAt{..})
                    && intent.action(core.steps_done).is_none() {
                    let unproven = core.unproven;
                    drop(core);
                    if unproven {
                        return run.end(gen,"warn","finish_unconfirmed","I stopped there, but I couldn't confirm every step went in");
                    }
                    return run.end(gen,"status","done","All done");
                }
            }
        }
        // A step of a request read whole counts only on the helper's verified receipt with an effect: nothing else
        // (not checked, no visible change, uncertain) is success or lets the next step go, and nothing is retried.
        if let (Some(steps), true) = (&steps, step_act) {
            let verified = receipt.status == ReceiptStatus::Verified && receipt.effects >= 1;
            let (index, last) = {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen {
                    return None;
                }
                let index = core.steps_done;
                if verified {
                    core.steps_done += 1;
                    core.step_tried = false;
                }
                (index, core.steps_done == steps.len())
            };
            let step = &steps[index.min(steps.len() - 1)];
            if verified && last {
                let say = match step { Step::Return(k) => format!("Pressed {}", key_label(k)), _ => "All done".into() };
                return run.end(gen, "status", "done", &say);
            }
            if !verified && matches!(receipt.status, ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange) {
                run.deps.activity.log("notice", json!({"code":"step_unconfirmed"}));
                return run.end(gen, "warn", "step_unconfirmed",
                    &format!("I tried to {} once but couldn't confirm it went in, so I stopped", step_words(step)));
            }
        }
        match receipt.status {
            // The helper re-checked the pixels at the spot right before pressing and they had
            // changed (a page loaded, a list moved): nothing was done. Look again and re-plan.
            ReceiptStatus::Stale if ordinary && at_act && receipt.effects==0 && receipt.detail == "content_changed" && replans < 2 => {
                // Only the synchronous, definitive no-input pixel receipt
                // permits a fresh look. A late reply never rearms a step.
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen { return None; }
                core.step_tried = false;
                drop(core);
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
                // "…and press enter": sent by the Host, never planned.
                if let Some(combo) = host_return.as_deref() {
                    return submit(run, gen, combo).await;
                }
                // Anything else is a goal of its own, in the person's words, planned from a fresh look.
                let Some(next) = then.as_deref().and_then(Goal::parse) else {
                    let message = if no_return { "Typed, but you said not to press Return, so I didn't" } else { "Typed without submitting" };
                    return run.end(gen, "status", "typed", message);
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
            ReceiptStatus::Verified if selection.is_some() && receipt.effects == 1 => {
                if let Some(step) = selection {
                    if matches!(step, progress::Selection::Draft { .. }) {
                        return run.end(gen, "status", "typed", "Typed without submitting");
                    }
                    if matches!(step, progress::Selection::Ordinal { .. }) {
                        if result_position.is_some() {
                            if receipt.detail == "playback_advanced" {
                                return run.end(gen, "status", "playback_advanced", "The requested video is playing");
                            }
                            return run.end(gen, "warn", "playback_unverified", "I couldn't confirm the video started");
                        }
                        if previous_results.is_some() {
                            return run.end(gen, "status", "result_clicked", "Clicked the result");
                        }
                        return run.end(gen, "status", "link_clicked", "Clicked a link");
                    }
                    if matches!(step, progress::Selection::Play { .. }) {
                        return run.end(gen, "status", "item_clicked", "Clicked the item");
                    }
                    confirmation = Some(progress::Confirmation { selection: step, before: observation });
                }
            }
            ReceiptStatus::NotChecked if browser && receipt.effects == 1 && receipt.detail == "title_matched"
                && matches!(proposal.verb,Verb::Click { .. })
                && matches!(selection,Some(progress::Selection::Play { .. } | progress::Selection::Ordinal { .. })) =>
                return run.end(gen,"status","title_matched","A page with the matching title is open. Playback is unverified."),
            ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange if selection.is_some() =>
                return run.end(gen, "warn", "selection_unverified", "I couldn't verify that action, so I stopped"),
            ReceiptStatus::Verified if search.is_some() && receipt.effects == 1 => {
                match search? {
                    progress::Search::Edit { form, tail, .. } => edited_search = Some((form, tail)),
                    progress::Search::Submit { tail, .. } if tail.is_empty() =>
                        return run.end(gen, "status", "search_sent", "Clicked Search"),
                    progress::Search::Submit { tail, .. } => {
                        edited_search = None;
                        local_goal = Some(Goal { text: format!("Search was submitted. {tail}. Use only the new result ref."),
                            handles: Default::default(), field: None, then: None, field_state: None, guarded: None });
                    }
                }
            }
            ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange if search.is_some() =>
                return run.end(gen, "warn", "search_unverified", "I couldn't verify the search step, so I stopped"),
            ReceiptStatus::Verified if cursor_only && receipt.effects == 1 => {
                let message = if replaces_selection { "Replaced the selection" }
                    else if no_return { "You said not to press Return, so I didn't" } else { "Typed at the cursor" };
                return run.end(gen, "status", "typed", message);
            }
            ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange if cursor_only =>
                return run.end(gen, "warn", "edit_unverified", "I couldn't verify the edit — check the text"),
            ReceiptStatus::Verified | ReceiptStatus::NotChecked | ReceiptStatus::NoVisibleChange
                if ordinary && matches!(proposal.verb,Verb::TypeText{..} | Verb::TypeTextAt{..}) =>
                    return run.end(gen,"warn","finish_unconfirmed","I stopped there, but I couldn't confirm every step went in"),
            ReceiptStatus::Verified | ReceiptStatus::NotChecked => {}
            // A scroll after this one is stopped before it goes (`blind_scroll`).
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

/// A Return straight after a click. Nothing can prove where it would go (primitive review of 9c8bb0f3): a click is
/// confirmed only by a change in the clicked control itself, and a field whose name, role or state changed is not the
/// field that was approved. Such a request is refused before anything is sent.
fn click_then_return(steps: &[Step]) -> bool {
    steps.windows(2).any(|w| matches!(w, [Step::Click(_), Step::Return(_)]))
}

fn click_return(run: &Run, gen: u64) -> Option<()> {
    run.deps.activity.log("notice", json!({"code":"click_return"}));
    run.end(gen, "steer", "click_return",
        "I can't confirm where Return would go right after a click, so I didn't do anything. Try something like type “hi” and press enter")
}

/// Controls that never take typed text. Typing aimed at one is refused before anything is asked.
const NOT_TEXT_ROLES: &[&str] = &[
    "AXButton", "AXLink", "AXCheckBox", "AXSwitch", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXSlider",
    "AXIncrementor", "AXStepper", "AXDisclosureTriangle", "AXMenuItem", "AXSegmentedControl", "AXColorWell", "AXTab",
    "AXImage", "AXScrollArea", "AXList", "AXTable", "AXOutline", "AXRow", "AXCell",
];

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
    let frame_before = run.rpc.frame();
    let observed = run.rpc.observe(view, false, gen).await;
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
    let automatic = run.automatic_budget();
    if !run.core.lock().unwrap().budget_left_for(automatic) {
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
    let pays = risk::may_pay(&proposal.verb, None, &observation, run.is_full_access());
    let receipt = confirm_and_act(run, gen, view, Dispatch::Submit(&proposal, pays.then_some(&observation)), &doing, &ask, None, Some(&target), false, frame_before, None).await?;
    match receipt.status {
        // Said only when the Return was seen to go in (review of 26332ff5: a verified receipt with no effect).
        ReceiptStatus::Verified if receipt.effects >= 1 =>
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
    let automatic = run.automatic_budget();
    let (profile, rev, budget) = {
        let core = run.core.lock().unwrap();
        (core.profile.clone(), core.intent_revision, core.budget_left_for(automatic))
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
    let (id, approval) = confirm_action(run, gen, ask, Some((fields, rev)), false, false).await?;
    let slot = run.rpc.act_slot().await;
    run.alive(gen)?;
    if !allowed() || !approval.current(run, &(run.deps.caps)()) {
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "access_changed", "Access changed, so I stopped");
        return None;
    }
    let pending = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        if core.budget_left_for(approval != Approval::Manual) {
            core.acting = true;
            core.effects += 1; // A lost response must never make the action free or replayable.
            Some(run.rpc.navigate_start(slot, &id, gen, rev))
        } else { None }
    };
    let Some(pending) = pending else {
        let _ = run.rpc.fence(false, gen, rev).await;
        run.end(gen, "warn", "budget_limit", "That's my limit for this session");
        return None;
    };
    run.emit(phase_event("acting"));
    run.deps.activity.log("act_sent", json!({"verb":verb}));
    let result = DriverRpc::wait(pending).await;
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

async fn navigate(run: &Run, gen: u64, cancel: watch::Receiver<bool>, request: Result<super::session::PagePlan, ()>) -> Option<()> {
    let Ok(super::session::PagePlan { nav, rest:rest_goal }) = request else {
        return run.end(gen, "steer", "bad_navigation", "Use one website name or HTTPS address and one browser");
    };
    let Some(domain) = nav.url.domain() else {
        return run.end(gen, "warn", "bad_navigation", "I couldn't verify the website address");
    };
    if rest_goal.is_some() && !(run.deps.caps)().decide {
        return run.end(gen, "warn", "decisions_off", "Model decisions are switched off");
    }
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
        core.plan_did(format!("Opened {domain} in {}.", nav.browser));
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
    page["host"].as_str().is_some_and(|host| same_site(host,domain))
        && page["loaded"].as_bool() != Some(false)
}

fn same_site(host: &str, domain: &str) -> bool {
    let site = |name: &str| name.strip_prefix("www.").filter(|rest| rest.contains('.')).unwrap_or(name).to_string();
    site(&host.to_ascii_lowercase()) == site(&domain.to_ascii_lowercase())
}

fn page_revision(page: &Value) -> Option<u32> {
    let host = page["host"].as_str()?;
    if host.is_empty() || host.len() > 253 || !host.split('.').all(|part| {
        !part.is_empty() && part.len() <= 63 && !part.starts_with('-') && !part.ends_with('-')
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) { return None; }
    u32::try_from(page["revision"].as_u64()?).ok().filter(|v| *v > 0)
}

/// A changed title can be an unread count. Read the bound page after one
/// verified Back and report only a loaded address change. No second key.
async fn finish_back(run: &Run, gen: u64, request: &BackRequest, baseline: u32) -> Option<()> {
    let unverified = || run.end(gen, "warn", "back_unverified", "I pressed Back but couldn't confirm the page changed");
    let view = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        let view = core.next_view;
        core.next_view += 1;
        view
    };
    let fresh = run.rpc.observe(view, false, gen).await;
    run.alive(gen)?;
    if !fresh.ok().and_then(|v| parse_observation(v, view))
        .is_some_and(|o| o.app == request.app && o.withheld.is_none()) {
        return unverified();
    }
    let deadline = Instant::now() + PAGE_WAIT.min(Duration::from_secs(3));
    loop {
        run.alive(gen)?;
        if Instant::now() >= deadline { return unverified(); }
        let result = timeout_at(deadline, run.rpc.page()).await;
        run.alive(gen)?;
        let Ok(Ok(page)) = result else { return unverified() };
        if run.core.lock().unwrap().target_bundle.as_ref() != Some(&request.bundle) { return unverified(); }
        if let Some(revision) = page_revision(&page) {
            if revision < baseline { return unverified(); }
            if revision > baseline && page["loaded"] == true {
                return run.end(gen, "status", "back_changed", "The page changed");
            }
        }
        tokio::time::sleep_until(deadline.min(Instant::now() + Duration::from_millis(200))).await;
    }
}

/// Bring an installed app forward (⌘↵, or Autopilot). Ends the goal and returns `None` unless it came to the front.
async fn forward_app(run: &Run, gen: u64, bundle: &str, name: &str) -> Option<()> {
    let fields = json!({"app_bundle":bundle});
    match handoff(run, gen, fields, &format!("Open {name}?"), "launch").await? {
        Handoff::Front => {}
        Handoff::Behind => return run.end(gen, "warn", "launch_background", &format!("Opened {name}, but it's behind other windows")),
        Handoff::FocusUnknown => return run.end(gen, "warn", "launch_focus_unknown", &format!("I couldn't verify that {name} came forward")),
        Handoff::Refused => return run.end(gen, "warn", "launch_refused", &format!("I couldn't open {name}")),
        Handoff::Unverified => return run.end(gen, "warn", "launch_unverified", &format!("I couldn't verify that {name} opened")),
    }
    Some(())
}

/// Bring exactly one listed window forward. `Some(false)`: it was refused, is behind, or can't be told, and the
/// planner looks again. `None`: the goal already ended (access, budget, a declined ⌘↵).
async fn forward_window(run: &Run, gen: u64, bundle: &str, name: &str, pid: u32, window: u32) -> Option<bool> {
    let fields = json!({"app_bundle":bundle,"pid":pid,"window":window});
    let done = handoff(run, gen, fields, &format!("Switch to {name}?"), "launch").await?;
    Some(matches!(done, Handoff::Front))
}

/// Bind the hinted window and check the helper bound that app and window. A mismatch never ends the goal.
async fn bind_window(run: &Run, gen: u64, hint: TargetHint) -> Option<bool> {
    (run.rebind_to)(hint.clone());
    let mut target = run.target.clone();
    let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
        .await.ok().and_then(|r| r.ok().map(|v| *v == Some(true))).unwrap_or(false);
    run.alive(gen)?;
    let core = run.core.lock().unwrap();
    Some(bound && core.target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&hint.bundle))
        && hint.window.is_none_or(|w| core.target_window == Some(w)))
}

/// Bind the window now in front and check it really is the app just opened.
async fn bind_app(run: &Run, gen: u64, bundle: &str, name: &str) -> Option<()> {
    (run.rebind)();
    let mut target = run.target.clone();
    let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
        .await.ok().and_then(|r| r.ok().map(|v| *v == Some(true))).unwrap_or(false);
    run.alive(gen)?;
    let same = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(bundle));
    if !bound || !same {
        return run.end(gen, "warn", "launch_target_mismatch", &format!("Opened {name}, but I couldn't work in its window"));
    }
    Some(())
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
        Ok(v) => match (v["bundle_id"].as_str(), v["app"].as_str().and_then(super::protocol::app_label)) {
            (Some(b), Some(n)) if !b.is_empty() && b.len() <= 255 => (b.to_string(), n),
            _ => return run.end(gen, "warn", "launch_unverified", "I couldn't verify that app"),
        },
        Err(RpcError::Refused(c)) if c == "target_refused" => {
            return run.end(gen, "warn", "no_target", "I can't work in that app");
        }
        Err(RpcError::Refused(c)) if c == "app_ambiguous" => {
            return run.end(gen, "warn", "launch_ambiguous", "More than one app has that name. Say its full name");
        }
        Err(RpcError::Refused(c)) if c == "app_not_found" && plan.expected_bundle.is_none() => {
            // Not an installed app: the whole request is an ordinary goal in the current app.
            run.core.lock().unwrap().goal = plan.full;
            return drive(run, gen, cancel).await;
        }
        // Any other refusal stops: a request meant for another app never runs in this one.
        Err(_) => return run.end(gen, "warn", "launch_unverified", "I couldn't look up that app"),
    };
    if plan.expected_bundle.is_some_and(|expected| !bundle.eq_ignore_ascii_case(expected)) {
        return run.end(gen, "steer", "launch_target_mismatch", "I couldn't verify the requested application");
    }
    if plan.destination_only {
        return run.end(gen, "steer", "destination_unclear", "That name also matches an app. Choose the draft destination first");
    }
    let already = run.core.lock().unwrap().target_bundle.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(&bundle))
        && *run.target.borrow() == Some(true);
    if !already {
        forward_app(run, gen, &bundle, &name).await?;
        if plan.rest.is_none() {
            return run.end(gen, "status", "launch_sent", &format!("Opened {name}"));
        }
        bind_app(run, gen, &bundle, &name).await?;
        run.core.lock().unwrap().plan_did(format!("Opened {name}."));
    } else if plan.rest.is_none() {
        return run.end(gen, "status", "launch_already", &format!("You're already in {name}"));
    }
    let rest = plan.rest?;
    {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen { return None; }
        core.goal = Some(rest);
    }
    drive(run, gen, cancel).await
}

/// What an app that doesn't say when a question is on screen shows of one, and how long it gets to draw it.
const SHELF_CHARS: usize = 160;
const DRAWN_BY: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 1000 });

/// Keep the source of authority through every await. Ordinary Autopilot
/// cannot rescue a payment when the saved agent loses Full access.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Approval { Manual, Autopilot, Full }

impl Approval {
    fn current(self, run: &Run, caps: &Capabilities) -> bool {
        match self {
            Self::Manual => true,
            Self::Autopilot => caps.autopilot,
            Self::Full => run.deps.full_access_current(&run.core),
        }
    }

    fn revoked(self) -> (&'static str, &'static str) {
        match self {
            Self::Full => ("access_changed", "Full access changed, so I stopped"),
            _ => ("autopilot_revoked", "Autopilot was switched off, so I didn't do it"),
        }
    }
}

/// `must_ask`: a payment waits under ordinary Autopilot. Only an explicitly
/// selected Full agent can act without that cue, within the person's request.
/// `typed`: this is the Return after a verified edit, so a declined or expired cue says the text stayed typed.
async fn confirm_action(
    run: &Run, gen: u64, ask: &str, navigation: Option<(Value, u64)>, typed: bool, must_ask: bool,
) -> Option<(String, Approval)> {
    // Everything done for the person starts here. The helper tells of a takeover only while it watches a window, so an
    // Escape pressed while none was bound yet is asked for.
    let begun = run.core.lock().unwrap().begun;
    let idle = run.rpc.idle().await;
    run.alive(gen)?;
    if idle.is_none_or(|i| i.escaped_since(begun)) {
        if run.core.lock().unwrap().plan.planned() {
            planned::pause(run, gen, "held_input", "Paused while you work · Type to continue");
        } else {
            run.end(gen, "status", "escaped", "Stopped, because you pressed Escape");
        }
        return None;
    }
    let action_id = random_hex(16)?;
    // The session's own limit is Autopilot's even for a step that asks.
    let full = run.is_full_access();
    let budget = full || (run.deps.caps)().autopilot;
    let source = if full { Approval::Full } else if budget && !must_ask { Approval::Autopilot } else { Approval::Manual };
    let autopilot = source != Approval::Manual;
    if !autopilot || navigation.is_some() {
        let slot = run.rpc.act_slot().await;
        let (answer, mut approval) = oneshot::channel();
        let (queued, deadline) = {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen || core.cue.is_some() || core.cue_off.is_some()
                || navigation.as_ref().is_some_and(|(_, rev)| *rev != core.intent_revision) {
                return None;
            }
            if !core.budget_left_for(budget) {
                drop(core);
                run.end(gen, "warn", "budget_limit", "That's my limit for this session");
                return None;
            }
            // No await separates the final check, enqueue and installation.
            let deadline = Instant::now() + core.cue_window;
            let queued = run.rpc.cue_start(slot, &action_id, gen, navigation, autopilot);
            if !autopilot && queued.is_ok() {
                core.cue = Some(Cue {
                    action_id: action_id.clone(),
                    published: false,
                    fits_unseen: ask.chars().count() <= SHELF_CHARS,
                    deadline: deadline.into_std(),
                    answer: Some(answer),
                });
                core.cue_off = Some(action_id.clone());
            }
            (queued, deadline)
        };
        let on = match queued {
            Ok(reply) if autopilot => DriverRpc::wait(reply).await,
            Ok(reply) => tokio::select! {
                biased;
                _ = &mut approval => Err(RpcError::Closed),
                result = timeout_at(deadline, DriverRpc::wait(reply)) => result.unwrap_or(Err(RpcError::Timeout)),
            },
            Err(_) => Err(RpcError::Closed),
        };
        run.alive(gen)?;
        if autopilot {
            if !matches!(on, Ok(v) if v["prepared"] == true && v["pending"] == false) {
                run.end(gen, "warn", "navigate_prepare_failed", "I couldn't prepare the browser request");
                return None;
            }
        } else {
            let shown = {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen { return None; }
                core.cue_waits = matches!(&on, Ok(v) if v["waits"] == true);
                let shown = if let Some(cue) = core.cue.as_mut().filter(|c| c.action_id == action_id) {
                    // A takeover already read by the RPC task owns the next
                    // transition. Preserve the goal for the session loop.
                    cue.published = run.rpc.publish_cue(&action_id, || {
                        matches!(&on, Ok(v) if v["pending"] == true)
                            && std::time::Instant::now() < cue.deadline
                            && run.out.send(confirm_event(&action_id, ask)).is_ok()
                    })?;
                    cue.published
                } else { false };
                if !shown && core.cue.as_ref().is_some_and(|c| c.action_id == action_id) {
                    core.cue = None;
                }
                shown
            };
            run.deps.activity.log("cue", json!({"shown":shown,"rpc":match &on {
                Ok(_) => "ok".to_string(), Err(e) => rpc_code(e) }}));
            if !shown {
                // Close immediately even when the ordinary RPC slot is
                // still awaiting a late or missing helper reply.
                run.end(gen, "warn", "cue_failed", "I couldn't ask for your OK");
                let (rpc, core) = (run.rpc.clone(), run.core.clone());
                tokio::spawn(async move { ensure_cue_clear(&rpc, &core).await });
                return None;
            }
            // An app from before this says nothing about its screen. Once it has had time to draw the question, it counts
            // as shown, unless it is longer than that app shows.
            let unseen = {
                let core = run.core.lock().unwrap();
                core.cue_waits && !core.shows_cues && core.cue.as_ref().is_some_and(|c| c.fits_unseen)
            };
            if unseen {
                let (rpc, core, id) = (run.rpc.clone(), run.core.clone(), action_id.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(DRAWN_BY).await;
                    let core = core.lock().unwrap();
                    if !core.shows_cues && core.cue.as_ref().is_some_and(|c| c.published && c.action_id == id) { rpc.cue_shown(&id) }
                });
            }
            await_published_cue(run, gen, &action_id, typed, deadline, approval).await?;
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
    if !source.current(run, &caps) {
        let rev = run.core.lock().unwrap().intent_revision;
        let _ = run.rpc.fence(false, gen, rev).await;
        let (code, say) = source.revoked();
        run.end(gen, "warn", code, say);
        return None;
    }
    if autopilot {
        run.deps.activity.log("approval", json!({"outcome":if full { "full_access" } else { "autopilot" }}));
    }
    Some((action_id, source))
}

async fn await_published_cue(run: &Run, gen: u64, action_id: &str, typed: bool,
    deadline: Instant, approval: oneshot::Receiver<bool>) -> Option<()> {
    let waited = timeout_at(deadline, approval).await;
    run.deps.activity.log("approval", json!({"outcome":match &waited {
        Ok(Ok(true)) => "approved", Ok(Ok(false)) => "declined", Ok(Err(_)) => "invalidated", Err(_) => "timeout" }}));
    match waited {
        Ok(Ok(true)) => Some(()),
        Ok(Ok(false)) => run.end(gen, "status", "declined",
            if typed { "Typed, but I didn't press Return" } else { "Okay, I won't do that" }),
        Ok(Err(_)) => None, // invalidated; whoever took the cue reported it
        Err(_) => {
            let planned = {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen || !core.cue.as_ref().is_some_and(|c| c.action_id == action_id) {
                    return None;
                }
                core.cue = None;
                run.emit(super::protocol::confirm_cleared(action_id, "expired"));
                let planned = core.plan.planned();
                if planned { core.plan.unanswered() }
                planned
            };
            // Only this step was skipped: a planned task may have done others, and keeps its place.
            if planned {
                planned::pause(run, gen, "approval_expired", "I waited for your OK and didn't do that step · Type to continue");
                ensure_cue_clear(&run.rpc, &run.core).await;
                return None;
            }
            // Only the Return expired: the edit before it was made and verified.
            let note = if typed { "Typed, but I didn't press Return" } else { "Nothing was changed — ask again whenever you're ready" };
            run.end(gen, "status", "approval_expired", note);
            ensure_cue_clear(&run.rpc, &run.core).await;
            None
        }
    }
}

enum Dispatch<'a> {
    /// An exact command. A potential payment carries the fresh view for matching the requested terms.
    Model(admission::Bound<'a>, Option<&'a Observation>),
    /// A planned step the person asked for (`risk`). The flag identifies a potential payment
    /// already checked against the plan. Then what else a repaint must leave as it is
    /// (`outlasts_repaint`).
    Planned(admission::Bound<'a>, bool, Option<Vec<String>>),
    Submit(&'a Proposal, Option<&'a Observation>),
    Direct(&'a direct::Ready),
}

/// The approval shelf may cover the approved control. A UI echo names
/// only the current geometry. Require the helper to report it installed
/// with the same generation still closed before opening the action fence.
async fn displayed_panel(run: &Run, gen: u64, rev: u64, response: oneshot::Receiver<u64>) -> Option<u64> {
    let layout = response.await.ok()?;
    let queued = {
        let core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev || !core.acting
            || core.rects.is_empty() || !core.panel.current(layout) { return None; }
        run.rpc.fence_rects(&core.rects)
    };
    let reply = DriverRpc::wait(queued).await.ok()?;
    (reply["open"] == false && reply["planning_generation"] == gen).then_some(layout)
}

/// Cue → wait for the helper's key capture → fence open → act → receipt.
/// `None` ends the goal (declined, expired, interrupted or already reported).
async fn confirm_and_act(
    run: &Run,
    gen: u64,
    view: u64,
    dispatch: Dispatch<'_>,
    doing: &str,
    ask: &str,
    value: Option<&str>,
    submit_into: Option<&str>,
    arm: bool,
    frame_before: (u64, u64),
    refreshed: Option<native_action::Refreshed>,
) -> Option<Receipt> {
    let local = match &dispatch { Dispatch::Direct(request) => Some(request.kind), _ => None };
    let planned = matches!(&dispatch, Dispatch::Planned(..));
    let payment_view = match &dispatch {
        Dispatch::Model(_, view) | Dispatch::Submit(_, view) => *view,
        _ => None,
    };
    let must_ask = payment_view.is_some() || matches!(&dispatch, Dispatch::Planned(_, true, _));
    let beside = if let Dispatch::Planned(_, _, beside) = &dispatch { beside.clone() } else { None };
    let (wire, verb) = match dispatch {
        Dispatch::Planned(bound, ..) if submit_into.is_none() && !arm && refreshed.is_none() => {
            let (wire,verb) = bound.wire()?;
            (wire,Some(verb))
        }
        Dispatch::Model(bound, _) if submit_into.is_none() => {
            let (wire,verb) = bound.wire()?;
            (wire,Some(verb))
        }
        Dispatch::Submit(p, _) if submit_into.is_some() && value.is_none() && !arm && refreshed.is_none() =>
            (act_json(p)?,Some(&p.verb)),
        Dispatch::Submit(..) | Dispatch::Model(..) | Dispatch::Planned(..) => return None,
        Dispatch::Direct(d) if value.is_none() && !arm && submit_into.is_none() && refreshed.is_none()
            && run.search_origin.get().is_none() && run.search_page.get().is_none() && run.back.get().is_none() =>
                (d.proposal(view)?,None),
        Dispatch::Direct(_) => return None,
    };
    // Only the Host's own Return names a field (`into`, outside the model's proposal grammar): the helper sends it
    // only while that field holds focus.
    if submit_into.is_some() && !matches!(verb, Some(Verb::PressKey { keys }) if is_return(keys)) {
        return None;
    }
    if arm && !matches!(verb, Some(Verb::ReplaceField { .. } | Verb::TypeText { target: None, .. } | Verb::Click { .. }))
        && !matches!(verb, Some(Verb::PressKey { keys }) if submits(keys).is_none())
    {
        return None;
    }
    // The exact-command path can encounter a price on an otherwise routine
    // Return. Neither a price on screen nor a quoted draft is permission to pay.
    let mut spends_payment = false;
    if let Some(obs) = payment_view.filter(|_| run.is_full_access()) {
        let (request, spent) = {
            let core = run.core.lock().unwrap();
            (core.plan.goal().text, core.exact_payment_sent)
        };
        let (masked, quoted) = super::protocol::extract_literals(&request);
        let pressed = match verb {
            Some(Verb::Click { target }) => find_element(obs, target),
            Some(Verb::ClickAt { at }) => admission::innermost(obs, *at),
            _ => None,
        };
        let rules = [risk::Rules::read(&masked, &quoted)];
        let label = pressed.map(|e| e.label.as_str());
        spends_payment = !label.is_some_and(risk::checkout_navigation);
        if spent && spends_payment || risk::payment_refusal(&rules, &[], label, obs).is_some() {
            run.end(gen, "warn", "payment_not_requested", "I couldn't verify this payment against your request, so I stopped");
            return None;
        }
    }
    let (action_id, approval) = confirm_action(run, gen, ask, None, submit_into.is_some(), must_ask).await?;
    let autopilot = approval != Approval::Manual;
    let (rev, session, panel) = {
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen {
            return None;
        }
        // A timeout or takeover after dispatch must not make a single edit
        // replayable via Continue, even if we never get its receipt.
        // A planned task keeps its own record of what was sent (`Plan`), so it stays continuable.
        if verb.is_none() || !planned && core.goal.as_ref().is_some_and(|goal| goal.field.is_some() || goal.cursor_only() || goal.selection_only()) {
            core.goal = None;
        }
        core.acting = true;
        let rev = core.intent_revision;
        let panel = (!autopilot && local.is_some()).then(|| core.panel.begin(&action_id, gen, rev));
        (rev, core.session.clone(), panel)
    };
    let panel_deadline = Instant::now() + Duration::from_secs(1);
    run.emit(phase_event("acting"));
    // Only the direct operation descriptors are fixed, local progress.
    // Model-driven actions may name the target and keep their full shelf.
    // Older shells ignore the optional event and retain the acting phase.
    run.emit(if local.is_some() {
        let mut progress = super::protocol::event("progress", json!({"message":super::protocol::shelf_message("status", doing)}));
        if panel.is_some() { progress["panel_id"] = json!(action_id); }
        progress
    } else {
        shelf_event("status", doing)
    });

    let layout = if let Some(panel) = panel {
        let layout = timeout_at(panel_deadline, displayed_panel(run, gen, rev, panel)).await.ok().flatten();
        run.alive(gen)?;
        if layout.is_none() || Instant::now() >= panel_deadline {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen || core.intent_revision != rev { return None; }
            core.panel.cancel();
            core.acting = false;
            drop(run.rpc.fence_start(false, gen, rev, None));
            drop(core);
            run.end(gen, "warn", "panel_unverified", "I couldn't verify the window after approval, so I stopped");
            return None;
        }
        layout
    } else { None };
    let opened = if let Some(layout) = layout {
        let queued = {
            let core = run.core.lock().unwrap();
            if core.planning_generation != gen || core.intent_revision != rev { return None; }
            (core.acting && core.panel.current(layout) && Instant::now() < panel_deadline)
                .then(|| run.rpc.fence_start(true, gen, rev, None))
        };
        match queued {
            Some(q) => timeout_at(panel_deadline, DriverRpc::wait(q)).await.unwrap_or(Err(RpcError::Timeout)),
            None => Err(RpcError::Closed),
        }
    } else if autopilot { run.rpc.fence_autopilot(gen, rev).await } else { run.rpc.fence(true, gen, rev).await };
    if run.alive(gen).is_none() {
        return None;
    }
    // The helper must say its fence is open for this very generation: an Ok reply that left it closed, or one for
    // another generation, sends nothing (primitive review of c83f2a78).
    if !matches!(&opened, Ok(v) if v["open"] == true && v["planning_generation"] == gen)
        || (layout.is_some() && Instant::now() >= panel_deadline) {
        if layout.is_some() {
            let core = run.core.lock().unwrap();
            if core.planning_generation != gen || core.intent_revision != rev { return None; }
            drop(run.rpc.fence_start(false, gen, rev, None));
        } else { let _ = run.rpc.fence(false, gen, rev).await; }
        run.alive(gen)?;
        run.core.lock().unwrap().acting = false;
        run.end(gen, "warn", "fence_failed", "I couldn't start that");
        return None;
    }
    if let Some(origin) = run.search_origin.get().filter(|_| run.search_page.get().is_none()) {
        let page = run.rpc.page().await;
        run.alive(gen)?;
        let bundle = run.core.lock().unwrap().target_bundle.clone();
        let caps = (run.deps.caps)();
        let verified = matches!(verb, Some(Verb::ReplaceField { .. } | Verb::Click { .. }))
            && caps.decide && caps.supervised && approval.current(run, &caps)
            && page.ok().and_then(|p| SearchOrigin::read(&p,&origin.site,bundle)).as_ref() == Some(origin);
        if !verified {
            let _ = run.rpc.fence(false,gen,rev).await;
            run.alive(gen)?;
            run.core.lock().unwrap().acting = false;
            run.end(gen,"warn","search_site_changed","The page changed, so I stopped");
            return None;
        }
    }
    if let Some(request) = run.search_page.get() {
        let page = run.rpc.page().await;
        run.alive(gen)?;
        let caps = (run.deps.caps)();
        let verified = matches!(verb, Some(Verb::Click { .. }))
            && caps.decide && caps.supervised && approval.current(run, &caps)
            && run.core.lock().unwrap().target_bundle.as_ref() == Some(&request.bundle)
            && page.ok().filter(|p| p["loaded"] == true
                && run.search_origin.get().is_none_or(|origin| p["host"] == origin.site
                    && (view != request.submit_view || page_revision(p) == Some(origin.revision))))
                .as_ref().and_then(page_revision).is_some_and(|r| {
                if view == request.submit_view { request.baseline.set(r).is_ok() }
                else { request.results.get() == Some(&r) }
            });
        if !verified {
            let _ = run.rpc.fence(false, gen, rev).await;
            run.alive(gen)?;
            run.core.lock().unwrap().acting = false;
            run.end(gen, "warn", "search_unavailable", "I couldn't verify the page, so I didn't click");
            return None;
        }
    }
    let back = if let Some(request) = run.back.get() {
        // The approval wait may have outlasted the page. Read the baseline
        // after approval and recheck generation and permissions before input.
        let page = run.rpc.page().await;
        run.alive(gen)?;
        let caps = (run.deps.caps)();
        let baseline = page.ok().as_ref().and_then(page_revision).filter(|_| {
            matches!(verb, Some(Verb::PressKey { keys }) if keys == "cmd+leftbracket")
                && caps.decide && caps.supervised && approval.current(run, &caps)
                && run.core.lock().unwrap().target_bundle.as_ref() == Some(&request.bundle)
        });
        let Some(revision) = baseline else {
            let _ = run.rpc.fence(false, gen, rev).await;
            run.alive(gen)?;
            run.core.lock().unwrap().acting = false;
            run.end(gen, "warn", "back_unavailable", "I couldn't verify the page, so I didn't press Back");
            return None;
        };
        Some((request, revision))
    } else { None };
    let slot = run.rpc.act_slot().await;
    run.alive(gen)?;
    // A capability pulled while the fence request was outstanding voids the act, read again right before it goes.
    let caps = (run.deps.caps)();
    let current = approval.current(run, &caps);
    if !(caps.decide && caps.supervised) || !current {
        let _ = run.rpc.fence(false, gen, rev).await;
        let (code, say) = if !current {
            approval.revoked()
        } else {
            ("supervised_revoked", "Supervised mode was switched off, so I didn't do it")
        };
        run.alive(gen)?;
        run.core.lock().unwrap().acting = false;
        run.end(gen, "warn", code, say);
        return None;
    }
    let binding = json!({"owner":{"kind":"driver_session","session":session},
        "planning_generation":gen,"intent_revision":rev,"view":view,"action_id":action_id});
    let pending = {
        // No await or logging between the last generation/frame checks and enqueue.
        let mut core = run.core.lock().unwrap();
        if core.planning_generation != gen || core.intent_revision != rev { return None; }
        if layout.is_some_and(|id| !core.panel.current(id) || Instant::now() >= panel_deadline) {
            core.acting = false;
            drop(run.rpc.fence_start(false, gen, rev, None));
            drop(core);
            run.end(gen, "warn", "panel_changed", "The window changed after approval, so I stopped");
            return None;
        }
        let video_submit = run.search_page.get().filter(|p| p.video.is_some()).map(|p| p.submit_view);
        let required = refreshed.as_ref().map_or(1,|proof| proof.remaining(video_submit));
        if !core.room_for_effects(caps.autopilot || approval == Approval::Full, required) {
            core.acting = false;
            drop(run.rpc.fence_start(false, gen, rev, None));
            drop(core);
            run.end(gen, "warn", "budget_limit", "That's my limit for this session");
            return None;
        }
        let rechecked = match (refreshed,verb) {
            (None,None) => true, // the two matching observations in direct::Ready
            (Some(proof),Some(action)) => proof.matches(view,action,value) && !arm && submit_into.is_none(),
            _ => false,
        };
        let frame = if rechecked {
            let current = run.rpc.frame();
            if current.0 == frame_before.0 { current } else { frame_before }
        } else { frame_before };
        let charge = ActCharge::new(&run.core, &action_id, view);
        // A routine step on a listed control was matched in a fresh look, and the helper checks that control once more.
        // It can only tell a control by words: its own, and those beside it that say what it acts on.
        let repaints = match verb {
            _ if must_ask || !autopilot || !planned => None,
            Some(Verb::Click { .. }) => beside.as_deref(),
            Some(Verb::Scroll { .. }) => Some(&[][..]),
            _ => None,
        };
        let queued = run.rpc.act_start(slot, frame, binding, wire, value, submit_into, arm, repaints, charge);
        if queued.is_ok() {
            core.exact_payment_sent |= spends_payment;
            core.spend_pending();
        }
        queued
    };
    let pending = match pending {
        Ok(receiver) => receiver,
        Err(reason) => {
            let _ = run.rpc.fence(false, gen, rev).await;
            {
                let mut core = run.core.lock().unwrap();
                if core.planning_generation != gen { return None; }
                core.acting = false;
            }
            match reason {
                // A repaint never ends a planned task: nothing went, so it looks again.
                NotQueued::FrameChanged if planned => return Some(Receipt {
                    action_id, view, status: ReceiptStatus::Stale, effects: 0, detail: "frame_changed".into(), next_view: None,
                }),
                NotQueued::FrameChanged => run.end(gen, "steer", "frame_changed_before_act", "The window changed before I could act, so I stopped"),
                NotQueued::Unavailable => run.end(gen, "warn", "act_not_queued", "I couldn't send the action to the helper"),
            };
            return None;
        }
    };
    run.deps.activity.log("act_sent", json!({"verb":verb.map(verb_name).or(local)}));
    let result = DriverRpc::wait(pending).await;
    let receipt = match &result {
        Ok(v) => ActCharge::receipt(v, &action_id, view),
        _ => None,
    };
    run.deps.activity.log("act_result", match (&result, &receipt) {
        (_, Some(r)) => json!({"code":"ok","effects":r.effects}),
        (Ok(_), None) => json!({"code":"foreign_receipt"}),
        (Err(e), None) => json!({"code":rpc_code(e)}),
    });
    if let Some(r) = &receipt {
        let detail = verb.and_then(|v| verdict_detail(v,r));
        run.deps.activity.log("verdict", json!({"status":format!("{:?}",r.status).to_lowercase(),"effects":r.effects,"detail":detail}));
    }
    {
        // The wire reader accounted for delivery before waking this goal.
        let mut core = run.core.lock().unwrap();
        if core.planning_generation == gen {
            core.acting = false;
        }
    }
    run.alive(gen)?;
    match (result, receipt) {
        (_, Some(r)) if back.is_some() && r.status == ReceiptStatus::Verified && r.effects == 1 => {
            let (request, baseline) = back?;
            finish_back(run, gen, request, baseline).await;
            None
        }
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

/// A handoff changes the user's foreground app or page. Validate an
/// independent follow-up before that first effect and carry the exact
/// parsed goal forward. The destination still has to prove each action.
fn handoff_goal(tail: &str, bundle: Option<&str>, domain: Option<&str>) -> Option<Goal> {
    if Goal::qualified_handoff(tail) { return None; }
    let browser = bundle.is_some_and(super::navigation::browser_bundle);
    let goal = Goal::parse(tail)?;
    if goal.guarded.is_some() || goal.field_state.is_some() || goal.then.is_some() {
        return None;
    }
    // A current-surface condition cannot move to the destination.
    if let Some(search) = progress::search_request(&goal).ok()? {
        if search.home_video.is_some() || search.source.is_some() || (!search.tail.is_empty() && !browser) { return None; }
        if let Some(site) = search.site.as_deref() {
            if !browser || !same_site(site,domain?) { return None; }
        }
        return Some(goal);
    }
    if let Some(op) = direct::parse(&goal).ok()? {
        let supported = match op {
            direct::Operation::Tab(_,None) | direct::Operation::OpenLink(_,None) => browser,
            direct::Operation::Item(_,_,None) | direct::Operation::OpenDocument { .. } =>
                bundle == Some("com.apple.finder"),
            direct::Operation::Focus(_,None) => bundle.is_none(),
            _ => false,
        };
        return supported.then_some(goal);
    }
    if goal.field.is_none() && !matches!(read_request(&goal.text,&goal.handles),Request::Free) {
        return None;
    }
    if native_action::Kind::for_goal(&goal).is_some() { return Some(goal); }
    if goal.field.is_some() { return None; }
    match admission::Intent::read(&goal.text,&goal.handles,browser) {
        admission::Intent::Ordered(_) => Some(goal),
        admission::Intent::Actions(steps) if steps.len() == 1 => {
            // A launch needs a closed label boundary before a visible
            // destination exists. Longer phrases can be quoted verbatim.
            if matches!(steps[0],admission::Action::Activate { .. }) && goal.handles.is_empty() {
                let lower = goal.text.trim().trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
                let words: Vec<_> = lower.split_whitespace().collect();
                let (_, name) = words.strip_prefix(&["please"]).unwrap_or(&words).split_first()?;
                let name = name.strip_prefix(&["on"]).unwrap_or(name);
                let introduced = name.first() == Some(&"the");
                let name = name.strip_prefix(&["the"]).unwrap_or(name);
                let name = name.strip_suffix(&["button"]).unwrap_or(name);
                if name.is_empty() || name.len() > if introduced { 2 } else { 1 }
                    || name.iter().any(|word| !word.chars().all(char::is_alphanumeric)) {
                    return None;
                }
            }
            Some(goal)
        },
        _ => None,
    }
}

pub(super) fn new_goal(core: &Shared, text: &str) -> (u64, watch::Sender<bool>) {
    {
        // Words said while a planned task is unfinished belong to it; the exact parser never reads them.
        let mut core = core.lock().unwrap();
        if core.plan.unfinished() {
            core.fold_sent();
            if question::halts(text) {
                core.plan = Plan::default();
                core.goal = None;
            } else {
                core.plan.follow_up(text);
                core.goal = Some(core.plan.goal());
            }
            core.submit = Submit::None;
            core.pending_step = false;
            core.navigation = None;
            core.launch = None;
            core.intent_revision += 1;
            return (core.planning_generation, watch::channel(false).0);
        }
    }
    // An unsupported condition must not first launch an app or change pages.
    let conditional = super::session::FieldState::requested(text)
        || super::session::WebSource::requested(text)
        || super::session::ItemSource::requested(text)
        || super::session::InventoryCount::requested(text)
        || super::session::DocumentMenu::unsupported(text);
    let navigation = if conditional { None } else { super::navigation::parse(text) };
    // A literal file and its destination cannot be looked up as one
    // application. Keep the entire request for local item admission.
    let launch = if !conditional && navigation.is_none() {
        super::launch::parse(text).filter(|l| !direct::names_document(&l.app))
    } else { None };
    // No ordinary planner fallback after a failed follow-up check.
    let goal = if navigation.is_none() && launch.is_none() { Goal::parse(text) } else { None };
    let navigation = navigation.and_then(|result| {
        let Ok(mut nav) = result else { return Some(Err(())) };
        let rest = match nav.rest.take() {
            Some(tail) => Some(handoff_goal(&tail,super::navigation::bundle_id(nav.browser),nav.url.domain())?),
            None => None,
        };
        Some(Ok(super::session::PagePlan { nav, rest }))
    });
    let launch = launch.and_then(|l| {
        let full = Goal::parse(text);
        let destination_only = l.rest.as_deref().zip(full.as_ref())
            .is_some_and(|(tail,goal)| progress::destination_only(goal,&l.app,tail));
        let expected_bundle = super::navigation::named_browser_bundle(&l.app)
            .or_else(|| (l.app == "finder").then_some("com.apple.finder"));
        let rest = match l.rest {
            Some(tail) if !destination_only => Some(handoff_goal(&tail,expected_bundle,None)?),
            _ => None,
        };
        Some(super::session::LaunchPlan { app:l.app, destination_only, expected_bundle, rest, full })
    });
    let mut core = core.lock().unwrap();
    core.goal = goal;
    core.plan = Plan::new(text, core.acts_sent());
    core.exact_payment_sent = false;
    core.submit = Submit::None;
    core.steps_done = 0;
    core.step_tried = false;
    core.pending_step = false;
    core.unproven = false;
    core.blind_scroll = false;
    core.pending_scroll = false;
    core.sent = None;
    core.navigation = navigation;
    core.launch = launch;
    core.intent_revision += 1;
    // The caller has already interrupted; this is the generation to run under.
    (core.planning_generation, watch::channel(false).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_up_requires_a_compatible_application_and_named_site() {
        let browser = Some("com.apple.Safari");
        let tail = "search for “violin” on example.org";
        assert!(handoff_goal(tail,browser,Some("www.example.org")).is_some());
        assert!(handoff_goal(tail,browser,None).is_none());
        assert!(handoff_goal(tail,browser,Some("news.example.org")).is_none());
        assert!(handoff_goal("select notes.txt",Some("com.apple.finder"),None).is_some());
        assert!(handoff_goal("select notes.txt",browser,None).is_none());
        for label in ["Badge required","the Badge required","the blue adapter a green badge required",
            "don't continue","never","required reading"] {
            let click = format!("click “{label}”");
            assert!(handoff_goal(&click,browser,None).is_some(),"{click}");
        }
        for label in ["Badge required","the Badge required","the blue adapter a green badge required"] {
            let click = format!("click {label}");
            assert!(handoff_goal(&click,browser,None).is_none(),"{click}");
        }
        for statement in ["click blue adapter","click upon approval","click on approval needed"] {
            assert!(handoff_goal(statement,browser,None).is_none(),"{statement}");
        }
        for statement in ["click “blue adapter”","click on the blue adapter button","click “upon approval”",
            "search for “required reading”", "type “don't continue”"] {
            assert!(handoff_goal(statement,browser,None).is_some(),"{statement}");
        }
    }

    #[test]
    fn handoff_keeps_the_full_parsed_action_and_quoted_data() {
        for tail in ["type hello", "click the blue adapter", "search for jazz",
            "press Escape", "type “Hello” in the Note box", "open a new tab",
            "search for lofi beats and play the first video"] {
            assert!(handoff_goal(tail,Some("com.apple.Safari"),None).is_some(),"{tail}");
        }
        for verb in ["click","type","search for"] {
            let literal = "if needed, the green icon must be visible";
            let tail = format!("{verb} “{literal}”");
            let goal = handoff_goal(&tail,Some("com.apple.Safari"),None).expect(&tail);
            assert_eq!(goal.handles["v1"],literal);
        }
        for tail in ["open a new tab","the Play button is visible","wait for approval",
            "if a green icon appears","click Save if available", "type “hi” and press Enter"] {
            assert!(handoff_goal(tail,None,None).is_none(),"{tail}");
        }
    }

    #[test]
    fn replacement_verdict_logs_only_known_zero_effect_refusals() {
        let replace = Verb::ReplaceField { target: "e2".into(), value: "v1".into() };
        let mut r = Receipt {
            action_id: "action".into(), view: 1, status: ReceiptStatus::Refused, effects: 0,
            detail: String::new(), next_view: None,
        };
        for code in ["field_focus_failed", "field_focus_changed", "field_not_editable", "field_not_readable",
            "selection_failed", "selection_unverified", "field_changed", "field_changed_before_dispatch",
            "field_already_matches", "not_a_text_field", "fence_closed", "target_changed", "bad_value"] {
            r.detail = code.into();
            assert_eq!(verdict_detail(&replace, &r), Some(code));
        }
        for text in ["private_draft", "field_changed:secret", "field_focus_failed; private", "field_changed\n"] {
            r.detail = text.into();
            assert_eq!(verdict_detail(&replace, &r), None);
        }
        r.detail = "field_focus_changed".into();
        assert_eq!(verdict_detail(&Verb::Click { target: "e2".into() }, &r), None);
        r.effects = 1;
        assert_eq!(verdict_detail(&replace, &r), None);
        r.effects = 0;
        r.status = ReceiptStatus::Stale;
        assert_eq!(verdict_detail(&replace, &r), None);
        r.detail = "frame_changed".into();
        assert_eq!(verdict_detail(&replace, &r), Some("frame_changed"));
    }

    fn el(r: &str, role: &str, label: &str) -> Element {
        Element { element_ref: r.into(), role: role.into(), label: label.into(), enabled: true, frame: [0, 0, 1, 1],
                  value: None, actions: vec![], sidebar: false, focused: false, selected: false, caret: None, lines: false }
    }
    fn refs(elements: &[Element], name: &str) -> Vec<String> {
        named_fields(elements, name).iter().map(|e| e.element_ref.clone()).collect()
    }

    #[test]
    fn a_spoken_box_name_finds_the_one_box_it_means() {
        // Deck's message box is called "Message the room": "the message box" failed with "use its exact name".
        let deck = [el("e1", "AXButton", "Send"), el("e2", "AXTextArea", "Message the room"),
                    el("e3", "AXTextField", "Search threads")];
        assert!(refs(&[el("e1", "AXTextField", "Last Name")], "first name field").is_empty());
        let searches = [el("e1", "AXSearchField", "Message"), el("e2", "AXTextField", "Search messages"),
                        el("e3", "AXComboBox", "Filter by subject")];
        assert!(refs(&searches, "message").is_empty());
        assert!(refs(&searches, "subject").is_empty());
        assert_eq!(refs(&searches, "search messages"), ["e2"]);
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
        let own = |t: &str| read_request(t, &HashMap::new()) == Request::Steps(vec![Step::Return("return".into())]);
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
