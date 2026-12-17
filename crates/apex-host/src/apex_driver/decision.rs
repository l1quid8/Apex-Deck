//! The decision loop: observe → one model proposal → (preview) sentence or
//! (supervised) cue → approval → one act → receipt → next observation.
//! Every await is followed by a planning-generation re-check; the session
//! loop also aborts this task on any interrupt, so a stale task does nothing.
use super::driver_rpc::{DriverRpc, RpcError};
use super::protocol::{confirm_event, ended_event, phase_event, plain_label, shelf_event};
use super::session::{random_hex, Cue, Goal, Shared, CUE_WINDOW};
use serde_json::{json, Value};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{timeout, timeout_at, Instant};

/// Images stay off until a profile can say it may receive them (§3.2 asks for
/// a per-profile image allowance that §3.7 does not define). Fail closed.
pub(super) const ALLOW_IMAGE: bool = false;
const MAX_STEPS: usize = 12;

// ───────────────────────── SWARM-STUB(r1): apex_core::computer_live ─────────
// Minimal local shapes so the lane compiles alone. The integrator replaces
// this module with `apex_core::computer_live::{Proposal, Receipt, Observation,
// profile_id}` (see the report's Requests).
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // SWARM-STUB: constructed/read by r1/r2's real code
pub(super) enum Proposal {
    Inspect { view: u64 },
    Point { view: u64, target: Option<String> },
    Click { view: u64, target: String },
    Scroll { view: u64, target: String, down: bool, steps: u8 },
    ReplaceField { view: u64, target: String, value: String },
    Wait { view: u64, seconds: u8 },
    Ask { view: u64, reason: String },
    Finish { view: u64 },
    Stop { view: u64, reason: String },
}

impl Proposal {
    pub(super) fn view(&self) -> u64 {
        match self {
            Self::Inspect { view } | Self::Point { view, .. } | Self::Click { view, .. }
            | Self::Scroll { view, .. } | Self::ReplaceField { view, .. } | Self::Wait { view, .. }
            | Self::Ask { view, .. } | Self::Finish { view } | Self::Stop { view, .. } => *view,
        }
    }
    /// §3.1 wire form of the write verbs (the only ones sent to `driver/act`).
    fn act_json(&self) -> Option<Value> {
        Some(match self {
            Self::Click { view, target } => json!({"verb":"click","view":view,"ref":target}),
            Self::Scroll { view, target, down, steps } => json!({"verb":"scroll","view":view,
                "ref":target,"direction":if *down {"down"} else {"up"},"steps":steps}),
            Self::ReplaceField { view, target, value } => json!({"verb":"replace_field",
                "view":view,"ref":target,"value":value}),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ReceiptStatus {
    Verified,
    NoVisibleChange,
    NotChecked,
    Uncertain,
    Refused,
    Stale,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Receipt {
    pub action_id: String,
    pub view: u64,
    pub status: ReceiptStatus,
    pub effects: u8,
    pub detail: String,
}

impl Receipt {
    pub(super) fn from_value(v: &Value) -> Option<Self> {
        let status = match v["status"].as_str()? {
            "verified" => ReceiptStatus::Verified,
            "no_visible_change" => ReceiptStatus::NoVisibleChange,
            "not_checked" => ReceiptStatus::NotChecked,
            "uncertain" => ReceiptStatus::Uncertain,
            "refused" => ReceiptStatus::Refused,
            "stale" => ReceiptStatus::Stale,
            _ => return None,
        };
        let effects = u8::try_from(v["effects"].as_u64()?).ok().filter(|e| *e <= 1)?;
        Some(Self {
            action_id: v["action_id"].as_str()?.into(),
            view: v["view"].as_u64()?,
            status,
            effects,
            detail: v["detail"].as_str()?.chars().take(48).collect(),
        })
    }
}

/// The §3.2 projection as the helper sent it. Only what the host needs.
#[derive(Clone, Debug)]
pub(super) struct Observation(pub Value);

impl Observation {
    pub(super) fn from_value(v: Value, view: u64) -> Option<Self> {
        (v["view"].as_u64()? == view && v["elements"].is_array()).then_some(Self(v))
    }
    pub(super) fn withheld(&self) -> Option<&str> {
        self.0["withheld"].as_str()
    }
    fn element(&self, target: &str) -> Option<&Value> {
        self.0["elements"].as_array()?.iter().find(|e| e["ref"] == target)
    }
    pub(super) fn has_ref(&self, target: &str) -> bool {
        self.element(target).is_some()
    }
    pub(super) fn label(&self, target: &str) -> Option<String> {
        plain_label(self.element(target)?["label"].as_str()?)
    }
}

/// Lowercase hex SHA-256 of the four fields joined by `\n`, first 32 chars.
pub(super) fn profile_id(provider_id: &str, origin: &str, route: &str, model: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest([provider_id, origin, route, model].join("\n"));
    digest.iter().map(|b| format!("{b:02x}")).collect::<String>()[..32].to_string()
}

// ───────────────────────── SWARM-STUB(r2): live_decision / live_qualify ─────
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Route {
    ChatCompletions,
    Responses,
}
#[derive(Clone, Debug)]
#[allow(dead_code)] // SWARM-STUB: constructed/read by r1/r2's real code
pub(super) struct DecisionConfig {
    pub base_url: String,
    pub route: Route,
    pub model: String,
    pub key_name: Option<String>,
}
#[allow(dead_code)] // SWARM-STUB: constructed/read by r1/r2's real code
pub(super) struct DecisionRequest {
    pub goal: String,
    pub intent_revision: u64,
    pub last_receipt: Option<Receipt>,
    pub observation: Observation,
    pub allow_image: bool,
}
pub(super) struct Decision {
    pub proposal: Proposal,
}
#[derive(Debug)]
#[allow(dead_code)] // SWARM-STUB: constructed/read by r1/r2's real code
pub(super) enum DecisionError {
    Proposal,
    NoKey,
    Timeout,
    Http(u16),
    Transport,
    Cancelled,
}
#[derive(Clone, Debug, serde::Deserialize)]
pub(super) struct QualRecord {
    pub provider_id: String,
    pub origin: String,
    pub route: String,
    pub model: String,
    pub level: String,
    pub base_url: String,
}
/// Missing or malformed ⇒ empty. Accepts a bare array or `{"records":[…]}`.
pub(super) fn load_records(path: &std::path::Path) -> Vec<QualRecord> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let Ok(doc) = serde_json::from_slice::<Value>(&bytes) else { return Vec::new() };
    let list = if doc.is_array() { doc } else { doc["records"].clone() };
    serde_json::from_value(list).unwrap_or_default()
}
/// The production decider until r2's adapter is merged: never touches the network.
async fn adapter_decide(
    _config: &DecisionConfig,
    _request: DecisionRequest,
    _cancel: watch::Receiver<bool>,
) -> Result<Decision, DecisionError> {
    Err(DecisionError::Transport)
}

// ───────────────────────── SWARM-STUB(r4): capabilities ─────────────────────
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Capabilities {
    pub decide: bool,
    pub supervised: bool,
    pub voice_local: bool,
    pub voice_cloud: bool,
}
pub(crate) fn caps_current(data: &std::path::Path) -> Capabilities {
    let doc = crate::authority_file::read(&data.join("driver-capabilities.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let flag = |k: &str| doc.as_ref().is_some_and(|d| d[k] == true);
    let decide = flag("decide");
    Capabilities {
        decide,
        supervised: decide && flag("supervised"),
        voice_local: flag("voice_local"),
        voice_cloud: flag("voice_cloud"),
    }
}
pub(crate) fn caps_clear_all(data: &std::path::Path) -> bool {
    crate::authority_file::write(
        &data.join("driver-capabilities.json"),
        json!({"decide":false,"supervised":false,"voice_local":false,"voice_cloud":false})
            .to_string()
            .as_bytes(),
    )
    .is_ok()
}
pub(crate) fn caps_set(data: &std::path::Path, name: &str, on: bool) -> bool {
    if !matches!(name, "decide" | "supervised" | "voice_local" | "voice_cloud") {
        return false;
    }
    let path = data.join("driver-capabilities.json");
    let mut doc = crate::authority_file::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    doc[name] = json!(on);
    for key in ["decide", "supervised", "voice_local", "voice_cloud"] {
        let flag = doc[key] == true;
        doc[key] = json!(flag);
    }
    crate::authority_file::write(&path, doc.to_string().as_bytes()).is_ok()
}
pub(super) struct Minted {
    pub token: String,
    pub expires_at: u64,
    pub model: String,
}
async fn mint(_route: &str) -> Result<Minted, &'static str> {
    Err("unavailable")
}
// ──────────────────────────────────────────────────────────────────────────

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

struct AdapterDecider;
impl Decider for AdapterDecider {
    fn decide<'a>(
        &'a self,
        config: &'a DecisionConfig,
        request: DecisionRequest,
        cancel: watch::Receiver<bool>,
    ) -> BoxFut<'a, Result<Decision, DecisionError>> {
        Box::pin(adapter_decide(config, request, cancel))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Level {
    Preview,
    Supervised,
}

type CapsFn = Arc<dyn Fn() -> Capabilities + Send + Sync>;
type ProfileFn = Arc<dyn Fn(Option<&str>) -> Option<(DecisionConfig, Level)> + Send + Sync>;
type MintFn = Arc<dyn Fn(String) -> BoxFut<'static, Result<Minted, &'static str>> + Send + Sync>;

/// Everything the loop consults outside the session: all injectable.
#[derive(Clone)]
pub(super) struct Deps {
    pub decider: Arc<dyn Decider>,
    pub caps: CapsFn,
    pub profile: ProfileFn,
    pub mint: MintFn,
}

impl Deps {
    /// Nothing allowed, nothing qualified: the PR 1 shell behaviour.
    pub(super) fn inert() -> Self {
        Self {
            decider: Arc::new(AdapterDecider),
            caps: Arc::new(Capabilities::default),
            profile: Arc::new(|_| None),
            mint: Arc::new(|_| Box::pin(async { Err("unavailable") })),
        }
    }

    pub(super) fn production(data: PathBuf) -> Self {
        let caps_dir = data.clone();
        let profile_dir = data;
        Self {
            decider: Arc::new(AdapterDecider),
            caps: Arc::new(move || caps_current(&caps_dir)),
            profile: Arc::new(move |id| {
                let id = id?;
                resolve_profile(&load_records(&profile_dir.join("driver-qualifications.json")), id)
            }),
            mint: Arc::new(|route| Box::pin(async move { mint(&route).await })),
        }
    }
}

/// A profile must be recorded as `preview` or `supervised`; anything else
/// (including no record at all) refuses with `unqualified`.
pub(super) fn resolve_profile(records: &[QualRecord], id: &str) -> Option<(DecisionConfig, Level)> {
    let record = records
        .iter()
        .find(|r| profile_id(&r.provider_id, &r.origin, &r.route, &r.model) == id)?;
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
    ))
}

/// The settings-opening `profiles` reply: only preview/supervised records.
pub(super) fn list_profiles(path: &std::path::Path) -> Vec<Value> {
    load_records(path)
        .iter()
        .filter(|r| matches!(r.level.as_str(), "preview" | "supervised"))
        .map(|r| json!({"id":profile_id(&r.provider_id,&r.origin,&r.route,&r.model),
                        "name":r.model,"level":r.level}))
        .collect()
}

pub(super) async fn mint_token(deps: &Deps, route: &str) -> Option<Minted> {
    let caps = (deps.caps)();
    if !caps.voice_cloud {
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
}

impl Run {
    fn alive(&self, gen: u64) -> Option<()> {
        (self.core.lock().unwrap().planning_generation == gen).then_some(())
    }
    fn emit(&self, value: Value) {
        let _ = self.out.send(value);
    }
    /// Final sentence for this goal, then back to `ready`.
    fn end(&self, gen: u64, kind: &str, text: &str) -> Option<()> {
        self.alive(gen)?;
        self.emit(shelf_event(kind, text));
        self.emit(phase_event("ready"));
        None
    }
}

fn error_sentence(error: &DecisionError) -> Option<&'static str> {
    Some(match error {
        DecisionError::Cancelled => return None,
        DecisionError::Proposal => "I couldn't make sense of that answer — please try again",
        DecisionError::NoKey => "No key is saved for this model yet",
        DecisionError::Timeout => "The model took too long to answer",
        DecisionError::Http(_) | DecisionError::Transport => "I couldn't reach the model",
    })
}

fn withheld_sentence(reason: &str) -> &'static str {
    match reason {
        "modal_inserted" => "Something popped up over that window, so I stopped",
        "capture_unavailable" => "I can't see that window right now",
        "target_gone" => "That window went away",
        "occluded" => "Something is covering that window",
        _ => "The window changed while I was looking",
    }
}

/// Runs one goal to its end. Returns when the goal is finished, stopped,
/// interrupted or failed; shelf/phase events are emitted on the way.
pub(super) async fn run_goal(run: Run, gen: u64, cancel: watch::Receiver<bool>) {
    let _ = drive(&run, gen, cancel).await;
}

async fn drive(run: &Run, gen: u64, cancel: watch::Receiver<bool>) -> Option<()> {
    let mut last_receipt: Option<Receipt> = None;
    for _ in 0..MAX_STEPS {
        run.alive(gen)?;
        run.emit(phase_event("thinking"));

        let mut target = run.target.clone();
        let bound = timeout(Duration::from_secs(10), target.wait_for(|t| t.is_some()))
            .await
            .ok()
            .and_then(|r| r.ok().map(|v| *v == Some(true)))
            .unwrap_or(false);
        run.alive(gen)?;
        if !bound {
            return run.end(gen, "warn", "I couldn't find an app to work in");
        }
        ensure_cue_clear(&run.rpc, &run.core).await;
        run.alive(gen)?;

        let caps = (run.deps.caps)();
        if !caps.decide {
            return run.end(gen, "warn", "Model decisions are switched off");
        }
        let (profile, goal, rev) = {
            let core = run.core.lock().unwrap();
            (core.profile.clone(), core.goal.as_ref().map(|g| (g.text.clone(), g.handles.clone())), core.intent_revision)
        };
        let Some((config, level)) = (run.deps.profile)(profile.as_deref()) else {
            return run.end(gen, "warn", "Choose a qualified model first");
        };
        let Some((goal_text, handles)) = goal else {
            return run.end(gen, "steer", "Tell me what you'd like done");
        };

        let view = {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation != gen {
                return None;
            }
            let view = core.next_view;
            core.next_view += 1;
            view
        };
        let observed = run.rpc.observe(view, ALLOW_IMAGE).await;
        run.alive(gen)?;
        let Some(observation) = observed.ok().and_then(|v| Observation::from_value(v, view)) else {
            return run.end(gen, "warn", "I lost sight of the window");
        };
        if let Some(reason) = observation.withheld() {
            return run.end(gen, "warn", withheld_sentence(reason));
        }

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
                    allow_image: ALLOW_IMAGE,
                },
                cancel.clone(),
            )
            .await;
        run.alive(gen)?;
        let proposal = match decided {
            Ok(decision) => decision.proposal,
            Err(error) => {
                return match error_sentence(&error) {
                    Some(text) => run.end(gen, "warn", text),
                    None => None,
                }
            }
        };
        if proposal.view() != view {
            return run.end(gen, "warn", "The screen changed before I could act");
        }

        let (sentence, ask, value) = match &proposal {
            Proposal::Inspect { .. } => continue,
            Proposal::Wait { seconds, .. } => {
                tokio::time::sleep(Duration::from_secs(u64::from(*seconds).clamp(1, 10))).await;
                run.alive(gen)?;
                continue;
            }
            Proposal::Point { target, .. } => {
                let text = match target.as_deref().and_then(|t| observation.label(t)) {
                    Some(label) => format!("Pointing at “{label}”"),
                    None => "Pointing at it on your screen".to_string(),
                };
                return run.end(gen, "status", &text);
            }
            Proposal::Ask { reason, .. } => {
                let text = match reason.as_str() {
                    "ambiguous_target" => "I found more than one match — which one do you mean?",
                    "target_missing" => "I can't see what you're after — can you point me to it?",
                    "needs_value" => "What should I type?",
                    _ => "I need a little more from you",
                };
                return run.end(gen, "steer", text);
            }
            Proposal::Finish { .. } => return run.end(gen, "status", "All done"),
            Proposal::Stop { reason, .. } => {
                let text = match reason.as_str() {
                    "goal_impossible" => "I don't think that can be done here",
                    "unsafe" => "I stopped because that didn't look safe",
                    "user_requested" => "Stopped",
                    _ => "I stopped here",
                };
                return run.end(gen, "status", text);
            }
            Proposal::Click { target, .. } => {
                let who = observation.label(target);
                let ask = who.as_ref().map_or("Click that?".into(), |l| format!("Click “{l}”?"));
                let doing = who.map_or("Clicking that".into(), |l| format!("Clicking “{l}”"));
                (doing, ask, None)
            }
            Proposal::Scroll { down, .. } => {
                let way = if *down { "down" } else { "up" };
                (format!("Scrolling the list {way}"), format!("Scroll {way}?"), None)
            }
            Proposal::ReplaceField { value, .. } => {
                let literal = handles.get(value).filter(|v| {
                    !v.contains(['\n', '\r']) && v.encode_utf16().count() <= 512
                });
                let Some(literal) = literal else {
                    return run.end(gen, "warn", "I can't type that into a field");
                };
                ("Typing your note".into(), "Type your note?".into(), Some(literal.clone()))
            }
        };

        // Write verbs only. Preview level (or supervised switched off) never acts.
        let target = match &proposal {
            Proposal::Click { target, .. } | Proposal::Scroll { target, .. } | Proposal::ReplaceField { target, .. } => target,
            _ => return None,
        };
        let supervised = (run.deps.caps)().supervised && level == Level::Supervised;
        if !supervised {
            return run.end(gen, "warn", "I can show you where, but clicking needs supervised mode");
        }
        if !observation.has_ref(target) {
            return run.end(gen, "warn", "I couldn't find that on screen");
        }
        if !run.core.lock().unwrap().budget_left() {
            run.alive(gen)?;
            run.emit(shelf_event("status", "That's my limit for this session"));
            run.emit(ended_event("finished"));
            return None;
        }

        let receipt = confirm_and_act(run, gen, view, &proposal, &sentence, &ask, value.as_deref()).await?;
        match receipt.status {
            ReceiptStatus::Verified | ReceiptStatus::NotChecked => {}
            ReceiptStatus::NoVisibleChange => {
                run.emit(shelf_event("status", "That didn't seem to change anything"));
            }
            ReceiptStatus::Uncertain => return held(run, gen),
            ReceiptStatus::Refused => return run.end(gen, "warn", "I wasn't able to do that"),
            ReceiptStatus::Stale => return run.end(gen, "warn", "The screen moved on, so I didn't do it"),
        }
        last_receipt = Some(receipt);
    }
    run.end(gen, "steer", "I've taken a lot of steps — tell me what to do next")
}

/// Delivery may be partial: suspend, never retry.
fn held(run: &Run, gen: u64) -> Option<()> {
    run.alive(gen)?;
    run.emit(shelf_event("warn", "I'm not sure that worked — paused"));
    run.emit(phase_event("held"));
    None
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
) -> Option<Receipt> {
    let action_id = random_hex(16)?;
    let (answer, approval) = oneshot::channel();
    let deadline = Instant::now() + CUE_WINDOW;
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
    let on = run.rpc.cue(&action_id, true).await;
    run.alive(gen)?;
    if on.is_err() {
        run.end(gen, "warn", "I couldn't ask for your OK");
        return None;
    }
    run.emit(confirm_event(&action_id, ask));

    match timeout_at(deadline, approval).await {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => {
            run.end(gen, "status", "Okay, I won't do that");
            return None;
        }
        Ok(Err(_)) => return None, // invalidated; whoever took the cue reported it
        Err(_) => {
            let mut core = run.core.lock().unwrap();
            if core.planning_generation == gen && core.cue.as_ref().is_some_and(|c| c.action_id == action_id) {
                core.cue = None;
                drop(core);
                run.emit(super::protocol::confirm_cleared(&action_id, "expired"));
                run.end(gen, "status", "Nothing was changed — ask again whenever you're ready");
            }
            return None;
        }
    }
    run.alive(gen)?;
    let (rev, session) = {
        let mut core = run.core.lock().unwrap();
        core.acting = true;
        (core.intent_revision, core.session.clone())
    };
    run.emit(phase_event("acting"));
    run.emit(shelf_event("status", doing));

    let opened = run.rpc.fence(true, gen).await;
    if run.alive(gen).is_none() {
        return None;
    }
    if opened.is_err() {
        let _ = run.rpc.fence(false, gen).await;
        run.end(gen, "warn", "I couldn't start that");
        return None;
    }
    let binding = json!({"owner":{"kind":"driver_session","session":session},
        "planning_generation":gen,"intent_revision":rev,"view":view,"action_id":action_id});
    let result = run.rpc.act(binding, proposal.act_json()?, value).await;
    let receipt = match &result {
        Ok(v) => Receipt::from_value(v).filter(|r| r.action_id == action_id && r.view == view),
        _ => None,
    };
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
            run.end(gen, "warn", "That didn't go through, so I stopped");
            None
        }
        (Err(RpcError::Timeout), _) => {
            held(run, gen);
            None
        }
        (Err(RpcError::Closed), _) => None,
        (Err(RpcError::Refused(_)), _) => {
            run.end(gen, "warn", "I wasn't able to do that");
            None
        }
    }
}

pub(super) fn new_goal(core: &Shared, text: &str) -> (u64, watch::Sender<bool>) {
    let (clean, values) = super::protocol::extract_literals(text);
    let handles = values
        .into_iter()
        .enumerate()
        .map(|(i, v)| (format!("v{}", i + 1), v))
        .collect();
    let mut core = core.lock().unwrap();
    core.goal = Some(Goal { text: clean, handles });
    core.intent_revision += 1;
    // The caller has already interrupted; this is the generation to run under.
    (core.planning_generation, watch::channel(false).0)
}
