//! One volatile Preview per host: a default-off, supervised driver. The only
//! unconditional effect is a desktop reservation; the model, the cue and any
//! act are each gated by a protected capability (see `decision.rs`).
mod agents;
mod decision;
mod driver_rpc;
mod navigation;
mod protocol;
mod qualify;
mod session;

use crate::helper_channel;
use decision::{ensure_cue_clear, mint_token, new_goal, run_goal, Deps, Run};
use driver_rpc::{DriverRpc, Note};
use protocol::{
    confirm_cleared, ended_event, event, phase_event, read, read_from, reply, state_line, write_line, Channel,
    Command, Opening,
};
use serde_json::{json, Value};
use session::{Effect, Phase, Preview, Shared};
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

async fn connect_helper() -> Option<Channel> {
    let bundle = helper_channel::verified_bundle().await.ok()?;
    let channel = match helper_channel::connect().await {
        Ok(stream) => stream,
        Err(_) => {
            helper_channel::launch(&bundle, false).await.ok()?;
            loop {
                sleep(Duration::from_millis(50)).await;
                if let Ok(stream) = helper_channel::connect().await {
                    break stream;
                }
            }
        }
    };
    authenticate(channel, true).await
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
        let mut deps = Deps::production(data.to_path_buf());
        deps.saved_agents = saved_agents;
        Arc::new(Self {
            settings,
            data: data.to_path_buf(),
            deps,
            enabled: watch::channel(enabled).0,
            slot: Mutex::new(()),
            qualify_lock: Mutex::new(()),
            writer: std::sync::Mutex::new(()),
        })
    }

    // Called on a blocking worker. A dropped settings client cannot cancel
    // revocation or either save. Enabling requires a successful protected write.
    fn change(&self, setting: Setting, cut_off_ucu: impl FnOnce() -> bool) -> &'static str {
        let _writer = self.writer.lock().unwrap();
        let enable = setting == Setting::Enable;
        if !enable {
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
        if capabilities::set(&self.data, name, on) {
            if on { "enabled" } else { "disabled" }
        } else {
            "save_failed"
        }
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
                let (cancel_tx, cancel_rx) = watch::channel(false);
                let work = qualify::run_qualification(&target, &saved, &qual_path, cancel_rx);
                tokio::pin!(work);
                let result = tokio::select! {
                    biased;
                    _ = app.fill_buf() => {
                        let _ = cancel_tx.send(true);
                        return None;
                    }
                    res = timeout(Duration::from_secs(120), &mut work) => match res {
                        Ok(val) => val,
                        Err(_) => {
                            let _ = cancel_tx.send(true);
                            json!({"version":1,"state":"qualify","ok":false,"error":"timeout"})
                        }
                    }
                };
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
            return reply(&mut app, "disabled", None, None).await;
        }
        let Ok(_slot) = self.slot.try_lock() else {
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
        let startup = async {
            let mut helper = connect_helper().await?;
            let held = reserve_helper(&mut helper, &preview.session).await?;
            Some((helper, held))
        };
        // Owner loss or pipelined input cancels even a cold start.
        let result = tokio::select! {
            biased;
            _ = app.fill_buf() => return None,
            result = timeout(Duration::from_secs(8), startup) => result.ok().flatten(),
        };
        match result {
            Some((helper, true)) => run(app, helper, preview).await,
            Some((_, false)) => reply(&mut app, "busy", None, None).await,
            None => reply(&mut app, "unavailable", None, None).await,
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
}

impl Ctx {
    fn say(&self, value: Value) {
        let _ = self.out.send(value);
    }

    /// §2 priority: the fence closes first (queued on the wire before
    /// anything else), then the generation moves on, inference is cancelled
    /// and the pending proposal and its cue are dropped.
    fn fence_closed(&self, bump: bool) {
        let (gen, intent, rects) = {
            let core = self.core.lock().unwrap();
            (core.planning_generation + u64::from(bump), core.intent_revision, core.rects.clone())
        };
        drop(self.rpc.fence_start(false, gen, intent, Some(&rects)));
    }

    fn interrupt(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.send_replace(true);
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
        let cleared = self.core.lock().unwrap().interrupt();
        if let Some(action) = cleared {
            self.say(confirm_cleared(&action, "invalidated"));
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
        };
        let receiver = cancel.subscribe();
        self.cancel = Some(cancel);
        self.task = Some(tokio::spawn(run_goal(run, gen, receiver)));
    }

    /// `driver/confirmed`: honoured only for the cue that is pending right now.
    fn confirmed(&mut self, action_id: &str, approved: bool) {
        let cue = {
            let mut core = self.core.lock().unwrap();
            let current = core.cue.as_ref().is_some_and(|c| {
                c.action_id == action_id && std::time::Instant::now() <= c.deadline
            });
            if !current {
                return;
            }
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

/// Ask the helper to bind the target window (once), when model decisions are allowed.
fn bind_target(
    deps: &Deps,
    rpc: &Arc<DriverRpc>,
    tx: &Arc<watch::Sender<Option<bool>>>,
    once: &Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    if !(deps.caps)().decide || once.swap(true, Ordering::SeqCst) {
        return;
    }
    let (rpc, tx) = (rpc.clone(), tx.clone());
    tokio::spawn(async move {
        let bound = rpc.target().await.is_ok();
        tx.send_replace(Some(bound));
    });
}

async fn run(app: Channel, helper: Channel, mut state: Preview) -> Option<()> {
    // Any malformed helper line, EOF or error ends the reservation. Dropping
    // either side never reconnects or retries a command.
    if !helper.buffer().is_empty() || !app.buffer().is_empty() {
        return None;
    }
    use std::os::fd::AsFd;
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
    // `driver/target` is the only place the helper chooses a window, and a second call ends the
    // reservation, so it is asked for at most once per session.
    let bound_once = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deps = state.deps.clone();
    let mut ctx = Ctx {
        core: state.core.clone(),
        rpc: rpc.clone(),
        out: out.clone(),
        task: None,
        cancel: None,
    };
    let session = state.session.clone();
    let deadline = sleep(state.total);
    tokio::pin!(deadline);
    ctx.say(state_line("reserved", Some(&session), None));

    let finished = 'session: loop {
        tokio::select! {
            biased;
            note = notes.recv() => match note {
                None => break 'session None,
                Some(Note::Ended) => {
                    ctx.interrupt();
                    ctx.say(ended_event("revoked"));
                }
                Some(Note::Takeover(reason)) => {
                    // The helper closed the fence itself; drop everything pending.
                    ctx.interrupt();
                    ctx.say(event("takeover", json!({"reason":reason})));
                    ctx.say(phase_event("held"));
                }
                Some(Note::Confirmed { action_id, approved }) => ctx.confirmed(&action_id, approved),
            },
            _ = &mut deadline => {
                // One-shot: an elapsed `Sleep` stays ready, so looping here would starve
                // the `lines` arm and never deliver `ended`. Queue it and leave; the
                // flush below writes it before both sockets close.
                ctx.interrupt();
                ctx.say(ended_event("timeout"));
                break 'session Some(());
            }
            Some(line) = lines.recv() => {
                if write_line(&mut write_half, &line).await.is_none() {
                    break 'session None;
                }
                if line["event"] == "ended" {
                    break 'session Some(());
                }
            }
            command = commands.recv() => {
                let Some(Some(command)) = command else { break 'session None };
                let Some(name) = state.advance(command) else { break 'session None };
                let seq = state.next - 1;
                let effect = state.effect.take();
                if state.phase == Phase::Ended {
                    ctx.interrupt();
                    // Best effort: the helper ends the reservation on stop.
                    let _ = timeout(Duration::from_millis(300), rpc.stop()).await;
                    ctx.say(state_line("ended", None, Some(seq)));
                    break 'session Some(());
                }
                let special = matches!(effect, Some(Effect::Dial { .. } | Effect::VoiceToken(_)));
                if !special {
                    let mut object = state_line(name, Some(&session), Some(seq));
                    if matches!(effect, Some(Effect::Consent)) {
                        // The consented voice route needs its protected capability right now.
                        // Otherwise the session continues with voice off and says so.
                        let caps = (deps.caps)();
                        let mut core = ctx.core.lock().unwrap();
                        let allowed = match core.voice.as_str() {
                            "local" => caps.voice_local,
                            "cloud" => caps.voice_cloud,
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
                    Some(Effect::Consent) => bind_target(&deps, &rpc, &target_tx, &bound_once),
                    Some(Effect::Goal { text }) => {
                        // Decisions may have been allowed after consent: bind then (still exactly once).
                        bind_target(&deps, &rpc, &target_tx, &bound_once);
                        ctx.fence_closed(true);
                        ctx.interrupt();
                        let (gen, cancel) = new_goal(&ctx.core, &text);
                        ctx.start_goal(&deps, &target_rx, gen, cancel);
                    }
                    Some(Effect::Continue) => {
                        ctx.fence_closed(true);
                        ctx.interrupt();
                        let (gen, has_goal) = {
                            let core = ctx.core.lock().unwrap();
                            (core.planning_generation, core.goal.is_some())
                        };
                        if has_goal {
                            ctx.start_goal(&deps, &target_rx, gen, watch::channel(false).0);
                        } else {
                            ctx.say(phase_event("ready"));
                        }
                    }
                    Some(Effect::Onset) => {
                        ctx.fence_closed(true);
                        ctx.interrupt();
                        ctx.say(phase_event("listening"));
                    }
                    Some(Effect::Interrupt) => {
                        ctx.fence_closed(true);
                        ctx.interrupt();
                        if name == "paused" {
                            ctx.say(phase_event("paused"));
                        }
                    }
                    Some(Effect::Resume) => ctx.say(phase_event("ready")),
                    Some(Effect::Rects(rects)) => {
                        let rects = {
                            let mut core = ctx.core.lock().unwrap();
                            core.rects = rects;
                            core.rects.clone()
                        };
                        drop(rpc.fence_rects(&rects));
                    }
                    Some(Effect::Dial { view, target, op, value }) => {
                        // End flushes a pending slider value or commits a numeric field.
                        // Revert can write too. A revoked dial must close without either.
                        let (busy, profile) = {
                            let core = ctx.core.lock().unwrap();
                            (core.cue.is_some() || core.acting, core.profile.clone())
                        };
                        let blocked = busy || !(deps.caps)().supervised
                            || !matches!((deps.profile)(profile.as_deref()), Some((_, decision::Level::Supervised)));
                        if blocked && !busy {
                            // Closing the helper fence aborts the open dial without a write.
                            // A stale dial request must never disturb a separate cue or act.
                            ctx.fence_closed(false);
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
        }
    };
    // Flush what was already queued (the final `ended`, a stop reply), then
    // close everything. Dropping the halves closes both sockets.
    ctx.interrupt();
    reader.abort();
    rpc.shutdown();
    if finished.is_some() {
        while let Ok(line) = lines.try_recv() {
            write_line(&mut write_half, &line).await?;
        }
    }
    finished
}

mod capabilities;
mod voice_token;

#[cfg(test)]
mod tests;

#[cfg(all(debug_assertions, feature = "driver-practice"))]
pub(crate) mod practice;
