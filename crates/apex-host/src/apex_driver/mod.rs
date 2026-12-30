//! One volatile Preview per host: a default-off, supervised driver. The only
//! unconditional effect is a desktop reservation; the model, the cue and any
//! act are each gated by a protected capability (see `decision.rs`).
mod activity;
mod agents;
mod decision;
mod driver_rpc;
mod launch;
mod navigation;
mod protocol;
mod panel;
mod qualify;
mod screenshots;
mod session;

use crate::helper_channel;
use activity::{code as log_code, Activity};
use decision::{ensure_cue_clear, mint_token, new_goal, run_goal, Deps, Run};
use driver_rpc::{DriverRpc, Note};
use protocol::{
    confirm_cleared, ended_event, event, phase_event, read, read_from, reply, state_line, write_line, Channel,
    Command, Opening,
};
use serde_json::{json, Value};
use session::{Effect, Phase, Preview, Shared, TargetHint};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
#[cfg(test)]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

pub(crate) struct LiveSessionCoordinator {
    slot: Mutex<()>,
    qualify_lock: Mutex<()>,
    enabled: watch::Sender<bool>,
    settings: PathBuf,
    data: PathBuf,
    deps: Deps,
    writer: std::sync::Mutex<()>,
    // Cancels an in-flight model request when decisions or the driver are switched off.
    images: screenshots::Gate,
}

#[derive(Clone, Copy, PartialEq)]
enum Setting {
    Enable,
    Disable,
    Emergency,
}

// Signature checks run on blocking workers, never on a Tokio reactor. Move
// the entire channel so cancellation cannot invalidate or reuse its fd.
async fn authenticate(channel: Channel, helper: bool) -> Option<Channel> {
    tokio::task::spawn_blocking(move || {
        apex_provenance::preview_peer(channel.get_ref(), helper).then_some(channel)
    })
    .await
    .ok()
    .flatten()
}

async fn connect_helper(activity: &Activity) -> Option<Channel> {
    let bundle = match helper_channel::verified_bundle().await {
        Ok(bundle) => bundle,
        Err(_) => {
            activity.log("helper", json!({"step":"verify_bundle","ok":false}));
            return None;
        }
    };
    let channel = match helper_channel::connect().await {
        Ok(stream) => stream,
        Err(_) => {
            if helper_channel::launch(&bundle, false).await.is_err() {
                activity.log("helper", json!({"step":"launch","ok":false}));
                return None;
            }
            activity.log("helper", json!({"step":"launch","ok":true}));
            loop {
                sleep(Duration::from_millis(50)).await;
                if let Ok(stream) = helper_channel::connect().await {
                    break stream;
                }
            }
        }
    };
    let authed = authenticate(channel, true).await;
    activity.log("helper", json!({"step":"authenticate","ok":authed.is_some()}));
    authed
}

async fn reserve_helper(helper: &mut Channel, session: &str) -> Option<bool> {
    let value = helper_channel::rpc(
        helper,
        "driver/reserve",
        json!({"version":1,"session":session}),
    )
    .await
    .ok()?;
    if value["version"] != 1 {
        return None;
    }
    value["reserved"].as_bool()
}

impl LiveSessionCoordinator {
    #[cfg(test)]
    pub(crate) fn new(data: &Path) -> Arc<Self> {
        Self::new_with_agents(data, Arc::new(Vec::new))
    }

    pub(crate) fn new_with_agents(
        data: &Path,
        saved_agents: Arc<dyn Fn() -> Vec<apex_core::ParticipantConfig> + Send + Sync>,
    ) -> Arc<Self> {
        let settings = data.join("driver-preview-enabled.json");
        let enabled = crate::authority_file::read(&settings)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|doc| doc == json!({"enabled":true}));
        let images = screenshots::Gate::new(data.to_path_buf());
        let mut deps = Deps::production(data.to_path_buf(), images.clone());
        deps.saved_agents = saved_agents;
        Arc::new(Self {
            settings,
            data: data.to_path_buf(),
            deps,
            enabled: watch::channel(enabled).0,
            slot: Mutex::new(()),
            qualify_lock: Mutex::new(()),
            writer: std::sync::Mutex::new(()),
            images,
        })
    }

    // Called on a blocking worker. A dropped settings client cannot cancel
    // revocation or either save. Enabling requires a successful protected write.
    fn change(&self, setting: Setting, cut_off_ucu: impl FnOnce() -> bool) -> &'static str {
        let result = self.change_inner(setting, cut_off_ucu);
        let op = match setting { Setting::Enable => "enable", Setting::Disable => "disable", Setting::Emergency => "emergency" };
        self.deps.activity.log("setting_change", json!({"op":op,"result":result}));
        result
    }

    fn change_inner(&self, setting: Setting, cut_off_ucu: impl FnOnce() -> bool) -> &'static str {
        let _writer = self.writer.lock().unwrap();
        let enable = setting == Setting::Enable;
        if !enable {
            self.images.revoke();
            self.enabled.send_replace(false);
            // Wait for the cancelled attempt to drop both peer channels.
            // New reservations are already barred, even during a slow save.
            drop(self.slot.blocking_lock());
        }
        // UCU revokes all turns before its own first write. Always attempt
        // every write, even when an earlier protected ledger failed.
        let ucu_saved = setting != Setting::Emergency || cut_off_ucu();
        let saved = crate::authority_file::write(
            &self.settings,
            json!({"enabled":enable}).to_string().as_bytes(),
        )
        .is_ok();
        // Turning the driver off or pulling the emergency cord also withdraws
        // every capability (model decisions, supervised acts, voice).
        let caps_saved = enable || capabilities::clear_all(&self.data);
        if !saved || !ucu_saved || !caps_saved {
            return "save_failed";
        }
        if enable {
            self.enabled.send_if_modified(|value| {
                if *value {
                    return false;
                }
                *value = true;
                true
            });
            "enabled"
        } else {
            "disabled"
        }
    }

    fn set_capability(&self, name: &str, on: bool) -> &'static str {
        let _writer = self.writer.lock().unwrap();
        let result = if capabilities::set(&self.data, name, on) {
            if on { "enabled" } else { "disabled" }
        } else {
            "save_failed"
        };
        if !on && name == "decide" { self.images.revoke(); }
        self.deps.activity.log("capability_change", json!({"name":log_code(name),"on":on,"result":result}));
        result
    }

    pub(crate) async fn serve(
        self: &Arc<Self>,
        stream: UnixStream,
        cut_off_ucu: impl FnOnce() -> bool + Send + 'static,
    ) {
        let _ = self.start(stream, cut_off_ucu).await;
    }

    async fn start(
        self: &Arc<Self>,
        stream: UnixStream,
        cut_off_ucu: impl FnOnce() -> bool + Send + 'static,
    ) -> Option<()> {
        let mut app = authenticate(BufReader::new(stream), false).await?;
        let request: Opening = timeout(Duration::from_secs(2), read(&mut app))
            .await
            .ok()??;
        if !request.shape_ok() || !app.buffer().is_empty() {
            return None;
        }
        let setting = match request.op.as_str() {
            "enable" => Some(Setting::Enable),
            "disable" => Some(Setting::Disable),
            "emergency" => Some(Setting::Emergency),
            "reserve" => None,
            "capability" => {
                let (name, on) = (request.name?, request.on?);
                let this = self.clone();
                let state = tokio::task::spawn_blocking(move || this.set_capability(&name, on))
                    .await
                    .ok()?;
                return reply(&mut app, state, None, None).await;
            }
            "rules" => return write_line(app.get_mut(), &protocol::rules_reply()).await,
            "profiles" => {
                let path = self.data.join("driver-qualifications.json");
                let saved_agents = self.deps.saved_agents.clone();
                let (list, agents, targets) = tokio::task::spawn_blocking(move || {
                    let records = apex_adapters::live_qualify::load_records(&path);
                    let list = decision::profiles_from_records(&records);
                    let saved = (saved_agents)();
                    let (agents, targets) = agents::load_driver_agents(
                        &saved,
                        &records,
                        |k| apex_adapters::keys::lookup(k).is_some(),
                    );
                    (list, agents, targets)
                })
                .await
                .ok()?;
                self.deps.activity.log("profiles_read", json!({"qualified":list.len(),"agents":agents.len(),
                    "targets":targets.len(),"caps":caps_json(&(self.deps.caps)())}));
                let object = decision::profiles_reply_with_agents(
                    list,
                    &(self.deps.caps)(),
                    agents,
                    targets,
                );
                return write_line(app.get_mut(), &object).await;
            }
            "qualify" => {
                let target = request.target?;
                let Ok(_guard) = self.qualify_lock.try_lock() else {
                    let busy = json!({"version":1,"state":"qualify","ok":false,"error":"busy"});
                    return write_line(app.get_mut(), &busy).await;
                };
                let saved_agents = self.deps.saved_agents.clone();
                let saved = tokio::task::spawn_blocking(move || (saved_agents)())
                    .await
                    .ok()?;
                let qual_path = self.data.join("driver-qualifications.json");
                let route = agents::resolve_qual_target(&target, &saved, |_| true)
                    .map(|(cfg, _)| cfg.route);
                let deadline = qualify::qualification_deadline_for(route);
                let (cancel_tx, cancel_rx) = watch::channel(false);
                let work = qualify::run_qualification(&target, &saved, &qual_path, cancel_rx);
                tokio::pin!(work);
                let result = tokio::select! {
                    biased;
                    _ = app.fill_buf() => {
                        let _ = cancel_tx.send(true);
                        return None;
                    }
                    res = timeout(deadline, &mut work) => match res {
                        Ok(val) => val,
                        Err(_) => {
                            let _ = cancel_tx.send(true);
                            json!({"version":1,"state":"qualify","ok":false,"error":"timeout"})
                        }
                    }
                };
                self.deps.activity.log("qualify", json!({"ok":result["ok"].as_bool(),
                    "level":result["level"].as_str().map(log_code),"error":result["error"].as_str().map(log_code)}));
                return write_line(app.get_mut(), &result).await;
            }
            _ => return None,
        };
        if let Some(setting) = setting {
            let this = self.clone();
            let state = tokio::task::spawn_blocking(move || this.change(setting, cut_off_ucu))
                .await
                .ok()?;
            return reply(&mut app, state, None, None).await;
        }
        self.reserve(app, |channel| self.session(channel)).await
    }

    async fn reserve<F>(&self, mut app: Channel, begin: impl FnOnce(Channel) -> F) -> Option<()>
    where
        F: std::future::Future<Output = Option<()>>,
    {
        let mut policy = self.enabled.subscribe();
        if !*policy.borrow() {
            self.deps.activity.log("reserve", json!({"result":"disabled"}));
            return reply(&mut app, "disabled", None, None).await;
        }
        let Ok(_slot) = self.slot.try_lock() else {
            self.deps.activity.log("reserve", json!({"result":"busy"}));
            return reply(&mut app, "busy", None, None).await;
        };
        // A rapid off/on still invalidates the old subscription. Cover
        // startup, consent, pending reads and blocked replies with one fence.
        tokio::select! {
            biased;
            _ = policy.changed() => None,
            result = begin(app) => result,
        }
    }

    async fn session(&self, mut app: Channel) -> Option<()> {
        let mut preview = Preview::new()?;
        preview.deps = self.deps.clone();
        let activity = self.deps.activity.for_session(&preview.session);
        let startup = async {
            let mut helper = connect_helper(&activity).await?;
            let held = reserve_helper(&mut helper, &preview.session).await;
            activity.log("helper", json!({"step":"reserve","ok":held.is_some(),"held":held}));
            Some((helper, held?))
        };
        // Owner loss or pipelined input cancels even a cold start.
        let result = tokio::select! {
            biased;
            _ = app.fill_buf() => {
                activity.log("reserve", json!({"result":"app_left"}));
                return None;
            }
            result = timeout(Duration::from_secs(8), startup) => {
                if result.is_err() {
                    activity.log("reserve", json!({"result":"startup_timeout"}));
                }
                result.ok().flatten()
            }
        };
        match result {
            Some((helper, true)) => run(app, helper, preview).await,
            Some((_, false)) => {
                activity.log("reserve", json!({"result":"busy_helper"}));
                reply(&mut app, "busy", None, None).await
            }
            None => {
                activity.log("reserve", json!({"result":"unavailable"}));
                reply(&mut app, "unavailable", None, None).await
            }
        }
    }
}

/// What the loop owns besides the channels: the running goal and how to cut it.
struct Ctx {
    core: Shared,
    rpc: Arc<DriverRpc>,
    out: mpsc::UnboundedSender<Value>,
    task: Option<JoinHandle<()>>,
    cancel: Option<watch::Sender<bool>>,
    rebind: Arc<dyn Fn() + Send + Sync>,
    rebind_to: Arc<dyn Fn(TargetHint) + Send + Sync>,
    /// The timer that goes on with a planned task once the person leaves the Mac alone, and where it reports.
    resume: Option<JoinHandle<()>>,
    resume_tx: mpsc::UnboundedSender<(u64, u64)>,
    /// Counts timers and cancellations, so a report already on its way when it was cancelled is ignored.
    resume_id: u64,
}

/// How long the Mac must be left alone, how often that is asked, and how many times in a row without a confirmed act.
const RESUME_IDLE_MS: u64 = 2500;
const RESUME_POLL: Duration = Duration::from_millis(500);
const MAX_RESUMES: u32 = 5;

impl Ctx {
    fn say(&self, value: Value) {
        let _ = self.out.send(value);
    }

    fn interrupt(&mut self) {
        self.invalidate(false);
    }

    /// Queue the closing fence and retire the generation under the same
    /// lock as act admission. Aborting a task alone cannot stop a running
    /// poll on another worker. The helper already fenced a local takeover.
    fn invalidate(&mut self, close_fence: bool) {
        self.cancel_resume();
        let (cleared, published) = {
            let mut core = self.core.lock().unwrap();
            if close_fence {
                drop(self.rpc.fence_start(false, core.planning_generation + 1, core.intent_revision, Some(&core.rects)));
            }
            let published = core.cue.as_ref().is_some_and(|c| c.published);
            (core.interrupt(), published)
        };
        if let Some(cancel) = self.cancel.take() {
            cancel.send_replace(true);
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(action) = cleared {
            if published { self.say(confirm_cleared(&action, "invalidated")); }
            let (rpc, core) = (self.rpc.clone(), self.core.clone());
            tokio::spawn(async move { ensure_cue_clear(&rpc, &core).await });
        }
    }

    fn start_goal(&mut self, deps: &Deps, target: &watch::Receiver<Option<bool>>, gen: u64, cancel: watch::Sender<bool>) {
        let run = Run {
            rpc: self.rpc.clone(),
            core: self.core.clone(),
            out: self.out.clone(),
            deps: deps.clone(),
            target: target.clone(),
            rebind: self.rebind.clone(),
            rebind_to: self.rebind_to.clone(),
            back: Default::default(),
            search_origin: Default::default(),
            search_page: Default::default(),
        };
        let receiver = cancel.subscribe();
        self.cancel = Some(cancel);
        self.task = Some(tokio::spawn(run_goal(run, gen, receiver)));
    }

    fn cancel_resume(&mut self) {
        self.resume_id += 1;
        if let Some(timer) = self.resume.take() {
            timer.abort();
        }
    }

    /// After a pointer or keyboard takeover of a planned task: waits for the person to stop, then reports the
    /// takeover's generation. No idle answer, or another app in front once they stop, leaves the task held.
    fn arm_resume(&mut self) {
        self.cancel_resume();
        let (gen, begun) = {
            let core = self.core.lock().unwrap();
            if !core.goes_on_alone() || core.resumes >= MAX_RESUMES {
                return;
            }
            (core.planning_generation, core.begun)
        };
        let (rpc, core, tx, id) = (self.rpc.clone(), self.core.clone(), self.resume_tx.clone(), self.resume_id);
        self.resume = Some(tokio::spawn(async move {
            loop {
                sleep(RESUME_POLL).await;
                if core.lock().unwrap().planning_generation != gen {
                    return;
                }
                let Some(idle) = rpc.idle().await else { return };
                // Escape means stop, whenever it was pressed, before the takeover too.
                if idle.escaped || idle.escaped_since(begun) { return }
                if idle.ms < RESUME_IDLE_MS {
                    continue;
                }
                if idle.front {
                    let _ = tx.send((id, gen));
                }
                return;
            }
        }));
    }

    /// Goes on with the kept goal: the person's Continue, or the timer above.
    fn go_on(&mut self, deps: &Deps, target: &watch::Receiver<Option<bool>>) {
        self.invalidate(true);
        let (gen, has_goal) = {
            let core = self.core.lock().unwrap();
            (core.planning_generation, core.goal.is_some())
        };
        if has_goal {
            self.start_goal(deps, target, gen, watch::channel(false).0);
        } else {
            self.say(phase_event("ready"));
        }
    }

    /// `driver/confirmed`: honoured only for the cue that is pending right now.
    fn confirmed(&mut self, action_id: &str, approved: bool) {
        let cue = {
            let mut core = self.core.lock().unwrap();
            let Some(cue) = core.cue.as_ref().filter(|c| c.action_id == action_id) else { return };
            if !cue.published {
                // The listener has already consumed its only answer. Wake the
                // startup waiter and leave the matching cue-off for cleanup.
                core.cue = None;
                return;
            }
            if std::time::Instant::now() >= cue.deadline { return; }
            core.cue_off = None;
            core.cue.take()
        };
        if let Some(mut cue) = cue {
            self.say(confirm_cleared(action_id, if approved { "approved" } else { "declined" }));
            if let Some(answer) = cue.answer.take() {
                let _ = answer.send(approved);
            }
        }
    }
}

/// Closes both sockets synchronously when `run` ends *or is cancelled*
/// (revocation drops the future). Aborting the socket-owning tasks only
/// schedules their drop, so a blocking caller could still see an open peer;
/// `shutdown(Both)` on a dup'd fd reaches the peer immediately.
struct Closer {
    rpc: Arc<DriverRpc>,
    reader: tokio::task::AbortHandle,
    sockets: [std::os::unix::net::UnixStream; 2],
}

impl Closer {
    fn new(app: std::os::fd::OwnedFd, helper: std::os::fd::OwnedFd, rpc: Arc<DriverRpc>, reader: tokio::task::AbortHandle) -> Self {
        Self { rpc, reader, sockets: [app.into(), helper.into()] }
    }
}

impl Drop for Closer {
    fn drop(&mut self) {
        self.rpc.shutdown();
        self.reader.abort();
        for socket in &self.sockets {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn caps_json(caps: &decision::Capabilities) -> Value {
    json!({"decide":caps.decide,"supervised":caps.supervised,"autopilot":caps.autopilot,"voice_local":caps.voice_local,"voice_cloud":caps.voice_cloud})
}

/// Allocate the order synchronously. A new correction may arrive before the
/// consent task even runs. It must wait for that binding, not win a race
/// to choose the frontmost app. No lock is held across an RPC.
#[derive(Default)]
struct BindOrder {
    latest: u64,
    tail: Option<tokio::sync::oneshot::Receiver<()>>,
}

/// Fresh bindings are for consent, a new invocation or confirmed app handoff.
/// Unhinted corrections can only renew the helper's current window.
fn bind_target(
    deps: &Deps,
    core: &Arc<std::sync::Mutex<session::Core>>,
    rpc: &Arc<DriverRpc>,
    tx: &Arc<watch::Sender<Option<bool>>>,
    latest: &Arc<std::sync::Mutex<BindOrder>>,
    hint: Option<TargetHint>,
    preserve: bool,
) {
    if !(deps.caps)().decide {
        return;
    }
    let (done, wait) = tokio::sync::oneshot::channel();
    let (mine, prior) = {
        let mut order = latest.lock().unwrap();
        order.latest += 1;
        let mut c = core.lock().unwrap();
        c.target_failure = None;
        c.target_bundle = None;
        c.target_window = None;
        c.target_pid = None;
        drop(c);
        tx.send_replace(None);
        (order.latest, order.tail.replace(wait))
    };
    let (rpc, tx, activity, latest, core) = (rpc.clone(), tx.clone(), deps.activity.clone(), latest.clone(), core.clone());
    tokio::spawn(async move {
        if let Some(prior) = prior { let _ = prior.await; }
        let reply = rpc.target(hint.as_ref(), preserve).await;
        let bound = reply.is_ok();
        // App name, bundle id and pid only; never the window title.
        let pick = |key: &str| reply.as_ref().ok().and_then(|v| v[key].as_str()).map(|s| log_code(&s.replace(' ', "_")));
        activity.log("target", json!({"bound":bound,"code":match &reply {
                Ok(_) => "ok".to_string(),
                Err(driver_rpc::RpcError::Refused(c)) => format!("refused:{}", log_code(c)),
                Err(driver_rpc::RpcError::Timeout) => "timeout".into(),
                Err(driver_rpc::RpcError::Closed) => "closed".into(),
            },
            "app":pick("app"),"bundle_id":pick("bundle_id"),
            "pid":reply.as_ref().ok().and_then(|v| v["pid"].as_u64()),
            "hinted":hint.is_some()}));
        let order = latest.lock().unwrap();
        if order.latest == mine {
            let mut c = core.lock().unwrap();
            if let Err(driver_rpc::RpcError::Refused(code)) = &reply {
                c.target_failure = Some(log_code(code));
            }
            c.target_bundle = reply.as_ref().ok().and_then(|v| v["bundle_id"].as_str()).map(str::to_string);
            let number = |key: &str| reply.as_ref().ok().and_then(|v| v[key].as_u64()).and_then(|n| u32::try_from(n).ok());
            c.target_window = number("window");
            c.target_pid = number("pid");
            drop(c);
            tx.send_replace(Some(bound));
        }
        drop(order);
        let _ = done.send(());
    });
}

async fn run(app: Channel, helper: Channel, mut state: Preview) -> Option<()> {
    // Any malformed helper line, EOF or error ends the reservation. Dropping
    // either side never reconnects or retries a command.
    if !helper.buffer().is_empty() || !app.buffer().is_empty() {
        return None;
    }
    use std::os::fd::AsFd;
    state.deps.activity = state.deps.activity.for_session(&state.session);
    let (app, helper) = (app.into_inner(), helper.into_inner());
    let (app_fd, helper_fd) = (app.as_fd().try_clone_to_owned().ok()?, helper.as_fd().try_clone_to_owned().ok()?);
    let (read_half, mut write_half) = app.into_split();
    let (rpc, mut notes) = DriverRpc::start(helper, &state.session);
    let rpc = Arc::new(rpc);
    let (out, mut lines) = mpsc::unbounded_channel::<Value>();
    let (commands_tx, mut commands) = mpsc::unbounded_channel::<Option<Command>>();
    // A dedicated reader keeps partial lines safe across `select!` rounds.
    let reader = tokio::spawn(async move {
        let mut reader = BufReader::new(read_half);
        loop {
            let command = read_from::<Command, _>(&mut reader).await;
            let last = command.is_none();
            if commands_tx.send(command).is_err() || last {
                break;
            }
        }
    });
    let _closer = Closer::new(app_fd, helper_fd, rpc.clone(), reader.abort_handle());
    let (target_tx, target_rx) = watch::channel(None::<bool>);
    let target_tx = Arc::new(target_tx);
    let bind_latest = Arc::new(std::sync::Mutex::new(BindOrder::default()));
    let deps = state.deps.clone();
    let (resume_tx, mut resumes) = mpsc::unbounded_channel::<(u64, u64)>();
    let mut ctx = Ctx {
        core: state.core.clone(),
        rpc: rpc.clone(),
        out: out.clone(),
        task: None,
        cancel: None,
        rebind: {
            let (deps, core, rpc, tx, latest) = (deps.clone(), state.core.clone(), rpc.clone(), target_tx.clone(), bind_latest.clone());
            Arc::new(move || bind_target(&deps, &core, &rpc, &tx, &latest, None, false))
        },
        rebind_to: {
            let (deps, core, rpc, tx, latest) = (deps.clone(), state.core.clone(), rpc.clone(), target_tx.clone(), bind_latest.clone());
            Arc::new(move |hint| bind_target(&deps, &core, &rpc, &tx, &latest, Some(hint), false))
        },
        resume: None,
        resume_tx,
        resume_id: 0,
    };
    let session = state.session.clone();
    let activity = deps.activity.clone();
    activity.log("session_start", json!({"caps":caps_json(&(deps.caps)())}));
    let mut reason = "closed";
    let deadline = sleep(state.total);
    tokio::pin!(deadline);
    let mut streaming = false;
    let mut check_stream = tokio::time::interval(Duration::from_millis(500));
    check_stream.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ctx.say(state_line("reserved", Some(&session), None));

    let finished = 'session: loop {
        tokio::select! {
            biased;
            _ = check_stream.tick(), if streaming => {
                let caps = (deps.caps)();
                if !caps.voice_cloud || !caps.decide {
                    ctx.invalidate(true);
                    reason = "live_revoked";
                    break 'session None;
                }
            }
            note = notes.recv() => match note {
                None => { reason = "helper_closed"; break 'session None }
                Some(Note::Ended(cause)) => {
                    activity.log("note", json!({"kind":"ended_by_helper","reason":cause}));
                    // The helper closes immediately. The biased select would otherwise
                    // see EOF before it could deliver this terminal event to the app.
                    ctx.interrupt();
                    ctx.say(ended_event(match cause.as_str() { "escape" | "app_stop" => "stop", "deadline" => "timeout", _ => "revoked" }));
                    reason = "helper_revoked";
                    break 'session Some(());
                }
                Some(Note::Takeover(why)) => {
                    activity.log("note", json!({"kind":"takeover","reason":log_code(&why)}));
                    let reason = why;
                    // Only work that was running, or already waiting to resume, may go on by itself. So after
                    // Escape (or any other cause) a later touch of the mouse arms nothing.
                    let may_resume = !streaming && state.phase == Phase::Ready
                        && matches!(reason.as_str(), "pointer" | "keyboard")
                        && (ctx.resume.is_some() || ctx.task.as_ref().is_some_and(|t| !t.is_finished()));
                    // The helper closed the fence itself; drop everything pending.
                    ctx.interrupt();
                    ctx.say(event("takeover", json!({"reason":reason})));
                    ctx.say(phase_event("held"));
                    if may_resume {
                        ctx.arm_resume();
                    }
                }
                Some(Note::Confirmed { action_id, approved }) => ctx.confirmed(&action_id, approved),
                Some(Note::Frame { generation, revision }) => {
                    activity.log("note", json!({"kind":"frame","generation":generation,"revision":revision}));
                }
            },
            _ = &mut deadline => {
                // One-shot: an elapsed `Sleep` stays ready, so looping here would starve
                // the `lines` arm and never deliver `ended`. Queue it and leave; the
                // flush below writes it before both sockets close.
                ctx.interrupt();
                ctx.say(ended_event("timeout"));
                reason = "timeout";
                break 'session Some(());
            }
            Some(line) = lines.recv() => {
                if write_line(&mut write_half, &line).await.is_none() {
                    reason = "app_write_failed";
                    break 'session None;
                }
                if line["event"] == "ended" {
                    reason = "ended_event";
                    break 'session Some(());
                }
            }
            command = commands.recv() => {
                let Some(Some(command)) = command else { reason = "app_closed"; break 'session None };
                let Some(name) = state.advance(command) else { reason = "protocol_error"; break 'session None };
                activity.log("command", json!({"name":log_code(name)}));
                let seq = state.next - 1;
                let effect = state.effect.take();
                // Anything the person asked for ends the wait. The app's own panel and token traffic does not.
                if !matches!(effect, Some(Effect::Rects(_) | Effect::PanelReadback { .. } | Effect::VoiceToken(_))) {
                    ctx.cancel_resume();
                }
                if state.phase == Phase::Ended {
                    ctx.interrupt();
                    // Best effort: the helper ends the reservation on stop.
                    let _ = timeout(Duration::from_millis(300), rpc.stop()).await;
                    ctx.say(state_line("ended", None, Some(seq)));
                    reason = "stopped";
                    break 'session Some(());
                }
                let special = matches!(effect, Some(Effect::Dial { .. } | Effect::VoiceToken(_)));
                if !special {
                    let mut object = state_line(name, Some(&session), Some(seq));
                    if matches!(effect, Some(Effect::Consent)) {
                        // A stale Full selection cannot silently start under a different policy.
                        let selected = ctx.core.lock().unwrap().agent_id.is_some();
                        if selected && !deps.full_access_current(&ctx.core) {
                            ctx.say(ended_event("access_changed"));
                            reason = "access_changed";
                            break 'session Some(());
                        }
                        // The consented voice route needs its protected capability right now.
                        // Otherwise the session continues with voice off and says so.
                        let caps = (deps.caps)();
                        let mut core = ctx.core.lock().unwrap();
                        let allowed = match core.voice.as_str() {
                            "local" => caps.voice_local,
                            "cloud" => caps.voice_cloud,
                            "live" => {
                                streaming = caps.voice_cloud && caps.decide;
                                streaming
                            }
                            _ => true,
                        };
                        if !allowed {
                            core.voice = "off".into();
                            object["refused"] = json!("voice_unavailable");
                        }
                    }
                    ctx.say(object);
                }
                match effect {
                    Some(Effect::Consent) => {
                        let (profile, voice) = {
                            let core = ctx.core.lock().unwrap();
                            (core.profile.clone(), core.voice.clone())
                        };
                        let resolved = (deps.profile)(profile.as_deref());
                        activity.log("consent", json!({"voice":log_code(&voice),"caps":caps_json(&(deps.caps)()),
                            "profile_selected":profile.is_some(),"qualified":resolved.is_some(),
                            "provider":resolved.as_ref().and_then(|(c, _, _)| c.key_name.as_deref().map(log_code)),
                            "model":resolved.as_ref().map(|(c, _, _)| log_code(&c.model)),
                            "vision":resolved.as_ref().is_some_and(|(_, _, v)| *v),
                            "level":resolved.as_ref().map_or("none", |(_, l, _)| if *l == decision::Level::Supervised { "supervised" } else { "preview" })}));
                        // Initial binding also makes By Feel available before a goal.
                        bind_target(&deps, &ctx.core, &rpc, &target_tx, &bind_latest, None, false)
                    }
                    Some(Effect::Goal { text, app }) => {
                        // New words for an unfinished planned task join it. They start from the window in front: the
                        // person may have gone elsewhere to answer, and the planner can switch from there.
                        let unfinished = {
                            let mut core = ctx.core.lock().unwrap();
                            core.asked_again();
                            core.plan.unfinished()
                        };
                        ctx.invalidate(true);
                        let app = app.filter(|_| !unfinished);
                        let preserve = app.is_none() && !unfinished;
                        bind_target(&deps, &ctx.core, &rpc, &target_tx, &bind_latest, app, preserve);
                        let (gen, cancel) = new_goal(&ctx.core, &text);
                        {
                            let core = ctx.core.lock().unwrap();
                            activity.log("goal_start", json!({"parsed":core.goal.is_some() || core.launch.is_some() || matches!(core.navigation, Some(Ok(_))),
                                "launch":core.launch.is_some(),
                                "direct_field":core.goal.as_ref().is_some_and(|g| g.field.is_some()),"chars":text.chars().count()}));
                        }
                        ctx.start_goal(&deps, &target_rx, gen, cancel);
                    }
                    Some(Effect::Continue) => {
                        ctx.core.lock().unwrap().asked_again();
                        ctx.go_on(&deps, &target_rx)
                    }
                    Some(Effect::Onset) => {
                        ctx.invalidate(true);
                        ctx.say(phase_event("listening"));
                    }
                    Some(Effect::Typing) => {
                        // Nothing goes on under a correction being written. An idle or held session stays as it is.
                        if ctx.task.as_ref().is_some_and(|t| !t.is_finished()) {
                            ctx.invalidate(true);
                            ctx.say(phase_event("held"));
                        }
                    }
                    Some(Effect::Interrupt) => {
                        ctx.invalidate(true);
                        if name == "paused" {
                            ctx.say(phase_event("paused"));
                        }
                    }
                    Some(Effect::Resume) => {
                        // Play goes on with a planned task that was running. One that asked something still waits.
                        let goes_on = {
                            let mut core = ctx.core.lock().unwrap();
                            let on = core.plan.unfinished() && !core.plan.waiting();
                            if on { core.asked_again() }
                            on
                        };
                        if goes_on { ctx.go_on(&deps, &target_rx) } else { ctx.say(phase_event("ready")) }
                    }
                    Some(Effect::Rects(rects)) => {
                        let rects = {
                            let mut core = ctx.core.lock().unwrap();
                            if core.rects != rects { core.panel.changed(); }
                            core.rects = rects;
                            core.rects.clone()
                        };
                        drop(rpc.fence_rects(&rects));
                    }
                    Some(Effect::PanelReadback { id, rects }) => {
                        // An echo never installs exemptions or approves input.
                        let mut core = ctx.core.lock().unwrap();
                        if !rects.is_empty() && core.cue.as_ref().is_some_and(|c| c.published && c.action_id == id) {
                            core.shows_cues = true;
                            if core.cue_waits { rpc.cue_shown(&id) }
                        }
                        if core.acting && !rects.is_empty() && core.rects == rects {
                            let (gen, rev) = (core.planning_generation, core.intent_revision);
                            core.panel.accept(&id, gen, rev);
                        }
                    }
                    Some(Effect::Dial { view, target, op, value }) => {
                        // End flushes a pending slider value or commits a numeric field.
                        // Revert can write too. A revoked dial must close without either.
                        let (busy, profile) = {
                            let core = ctx.core.lock().unwrap();
                            (core.cue.is_some() || core.acting, core.profile.clone())
                        };
                        let blocked = busy || !(deps.caps)().supervised
                            || !matches!((deps.profile)(profile.as_deref()), Some((_, decision::Level::Supervised, _)));
                        if blocked && !busy {
                            // Closing the helper fence aborts the open dial without a write.
                            // A stale dial request must never disturb a separate cue or act.
                            let core = ctx.core.lock().unwrap();
                            drop(rpc.fence_start(false, core.planning_generation, core.intent_revision, Some(&core.rects)));
                        }
                        // The reply keeps the session's own state (`ready`) so the app's
                        // reply decoder never meets an unknown state; `value/min/max`
                        // ride along on success, `refused` on a refusal. The helper call
                        // runs off the loop (up to 3 s) so onset, Stop and takeover stay prompt.
                        let mut object = state_line(name, Some(&session), Some(seq));
                        let (out, rpc) = (ctx.out.clone(), rpc.clone());
                        tokio::spawn(async move {
                            let answer = if blocked {
                                None
                            } else {
                                timeout(Duration::from_secs(3), rpc.dial(view, &target, &op, value))
                                    .await
                                    .ok()
                                    .and_then(Result::ok)
                            };
                            match answer {
                                Some(v) if v["value"].is_number() && v["min"].is_number() && v["max"].is_number() => {
                                    for key in ["value", "min", "max"] {
                                        object[key] = v[key].clone();
                                    }
                                }
                                _ => object["refused"] = json!("not_allowed"),
                            }
                            let _ = out.send(object);
                        });
                    }
                    Some(Effect::VoiceToken(route)) => {
                        // Same reply form as `dial`: the session's own state, plus the fields.
                        // Minted off the loop so Stop, onset and takeover stay prompt.
                        let mut object = state_line(name, Some(&session), Some(seq));
                        let (out, deps, core) = (ctx.out.clone(), deps.clone(), ctx.core.clone());
                        tokio::spawn(async move {
                            match mint_token(&deps, &core, &route).await {
                                Some(m) => {
                                    object["token"] = json!(m.token);
                                    object["expires_at"] = json!(m.expires_at);
                                    object["model"] = json!(m.model);
                                }
                                None => object["refused"] = json!("unavailable"),
                            }
                            let _ = out.send(object);
                        });
                    }
                    None => {}
                }
            }
            Some((id, gen)) = resumes.recv() => {
                let due = {
                    let mut core = ctx.core.lock().unwrap();
                    let due = state.phase == Phase::Ready && ctx.resume_id == id && core.planning_generation == gen && core.cue.is_none()
                        && core.goes_on_alone();
                    core.resumes += u32::from(due);
                    due
                };
                if due {
                    activity.log("resume", json!({"after":"takeover"}));
                    ctx.go_on(&deps, &target_rx);
                }
            }
        }
    };
    // Flush what was already queued (the final `ended`, a stop reply), then
    // close everything. Dropping the halves closes both sockets.
    ctx.interrupt();
    reader.abort();
    rpc.shutdown();
    activity.log("session_end", json!({"reason":reason,"clean":finished.is_some()}));
    if finished.is_some() {
        while let Ok(line) = lines.try_recv() {
            write_line(&mut write_half, &line).await?;
            if line["event"] == "ended" { break; }
        }
    }
    finished
}

mod capabilities;
mod voice_token;

#[cfg(test)]
mod tests;
