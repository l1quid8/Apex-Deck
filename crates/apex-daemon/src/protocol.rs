//! The remote protocol: newline-delimited JSON frames, the same on every
//! transport (stdio, the local socket, the WebSocket, an iroh stream).
//!
//! - Request: `{"id": n, "cmd": "...", "args": {...}}`, where `cmd`/`args`
//!   are an `apex_host::Command`, or one of the local-only `devices_*`,
//!   `pair_*` and `remote_*` (see `pair_commands`).
//! - Reply: `{"id": n, "ok": value}` or `{"id": n, "err": "message"}`; a
//!   `pair_*`/`remote_*` error also has `"reason"`, a word naming why.
//! - Event: `{"seq": n, "event": name, "payload": {...}}`, what the desktop
//!   window gets.
//!
//! The first frame must be `hello`. Commands run concurrently, so replies can
//! come out of order; a reply never comes before the events its command sent.
//!
//! A remote device (`Trust::Device`) is checked against the saved registry
//! when it connects, after `hello`, before every command and before every
//! frame sent to it, so a revoke or a narrower tier takes effect at once.

use std::sync::Arc;
use tracing::Instrument;
use std::time::Duration;

use apex_host::events::Envelope;
use apex_host::{Command, Host};
use futures::{Sink, SinkExt, Stream, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{broadcast, mpsc};
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};

use crate::authority;
use crate::devices::{Device, DeviceLookup, Devices};
use crate::gateway_keys::GatewayKeys;

/// The protocol version `hello` must name.
pub const PROTOCOL: u64 = 1;

/// What every daemon of this version can do. Clients gate features on these
/// names rather than on the version, so an older server degrades a feature at a
/// time. The retired `agent_full_access_v1` is intentionally no longer advertised:
/// Full configuration is the sole grant, so a separate revoke would be misleading.
/// `voice_server_v1` is added at
/// runtime where the platform supports local voice (see `OPTIONAL_CAPABILITIES`).
pub const CAPABILITIES: &[&str] = &["monitor", "monitor_profile_update", "monitor_watch_v1", "assistant_delegation", "plan_run_v1", "assistant_isolation", "assistant_workspace_v3", "assistant_workspace_v4", "assistant_task_lifecycle_v1", "assistant_task_purge_v1", "assistant_archive_v1", "assistant_task_revise_startup_v1", "assistant_voice_v1", "assistant_live_context_v1", "design_context_v1", "design_files_v1", "assistant_permissions_v1", "alfred_home_v1", "personal_machine_threads_v1", "alfred_delivery_v1", "alfred_worker_health_v1", "assistant_approval_grants_v1", "room_trash_v1", "sub_threads_v1", "sub_threads_anchor_v1", "project_lifecycle_v1", "assistant_provider_conversations_v1", "assistant_all_providers_v1", "assistant_project_folder_grant_v1", "assistant_avatar_generation_v1", "assistant_project_memory_v1", "assistant_legacy_import_v1", "personal_assistant", "assistant_conversation_handoff_v1", "voice_turn_correlation_v1", "model_metrics_v1", "chat_rooms", "work_profile_ids_v1", "chat_delivery_v1", "participant_holds_v1", "room_runner_v1", "attachment_chunks_v1", "search_v1", "reply_suggestions_v1", "telemetry_layer_v1", "git_settings_v1", "auto_compact_v1", "assistant_ship_v1", "tool_inventory_v1", "usage_v1", "auto_resets_v1", "finance_v1", "skills_v1", "push_gateway_v1"];
/// Capabilities a daemon lists only when it has them.
pub const OPTIONAL_CAPABILITIES: &[&str] = &["voice_server_v1", "maintenance_v1", "phone_thread_git_v1"];

/// The answer to `hello`. `apex-protocol-schema` prints its schema and
/// `scripts/gen-protocol-types.mjs` gives the clients the matching type.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct Welcome {
    /// The largest frame this connection accepts, in bytes.
    pub max_frame_bytes: usize,
    pub host_id: String,
    /// Changes every time the daemon starts; a resume from another boot is refused.
    pub boot_id: String,
    /// Always `PROTOCOL`; a hello with another number never gets this far.
    pub protocol: u64,
    /// The event number the client is at once the replay that follows is done.
    pub last_seq: u64,
    /// Whether the client's `since` was honoured, so missed events follow.
    pub resumed: bool,
    /// Which apex-daemon answered, so Deck can say when a server's helper is older than the app.
    pub version: &'static str,
    /// What this daemon can do; clients gate features on these names.
    pub capabilities: Vec<&'static str>,
    /// The exact build, so a UI can tell two builds of the same version apart.
    pub build_commit: &'static str,
    pub build_dirty: bool,
    /// Full Nightly release identity for Linux desktop readiness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_identity: Option<Value>,
    /// What a paired device may do now, so the phone can hide what it can't use; the host still checks everything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<DeviceAccess>,
    /// The addresses advertised for this machine, for a paired device to refresh its saved hints.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addrs: Option<Vec<String>>,
    /// The relay URL this machine uses, for a paired device to keep its saved relay current.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

fn linux_nightly_build_identity() -> Option<Value> {
    #[cfg(target_os = "linux")]
    if apex_provenance::channel::NIGHTLY {
        return Some(crate::build_info::linux_build_identity());
    }
    None
}

/// Wire tolerance: installed iPhone builds hide the Tasks tab without this.
/// Delete once every iPhone is on a TestFlight build containing Task 4.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct DeviceAccess {
    pub tier: &'static str,
    pub threads: &'static str,
}

impl DeviceAccess {
    pub const FULL: DeviceAccess = DeviceAccess { tier: "full", threads: "all" };
}

/// A frame longer than this closes the connection.
pub const MAX_FRAME: usize = 32 * 1024 * 1024;

/// The same for a remote device, which also bounds what one attachment may be.
pub const DEVICE_MAX_FRAME: usize = 8 * 1024 * 1024;

/// Maximum JSON line size for a `Trust::Machine` sync session.
pub const MACHINE_MAX_FRAME: usize = apex_host::personal_remote::MACHINE_MAX_FRAME_BYTES;

/// How long a WebSocket client may take to connect and say hello.
pub const HELLO_WAIT: Duration = Duration::from_secs(10);

/// After the client stops sending, how long replies already under way may
/// still take to arrive before the connection closes.
pub const DRAIN_GRACE: Duration = Duration::from_secs(10);

/// What every session on this daemon shares.
pub struct Daemon {
    pub voice: Arc<crate::voice::VoiceServer>,
    pub host: Arc<Host>,
    /// Stable for a data folder.
    pub host_id: String,
    /// New on every start; a `seq` only means something next to it.
    pub boot_id: String,
    /// What WebSocket clients must present in `hello`.
    pub token: Option<String>,
    /// The remote devices allowed in.
    pub devices: Arc<Devices>,
    /// Gateway API keys. One instance shared by the local socket (which issues
    /// and revokes) and the HTTP listener (which authenticates and streams), so
    /// a revocation reaches turns already in flight.
    pub gateway_keys: Arc<GatewayKeys>,
    pub gateway: tokio::sync::Mutex<crate::gateway_admin::Runtime>,
    /// The data folder (`remote.json` lives here).
    pub data: std::path::PathBuf,
    pub(crate) confinement: tokio::sync::OnceCell<Result<(), String>>,
    /// A harness that isn't testing the Linux device policy turns it off;
    /// `None` decides from the target OS. Only `for_harness` sets it, and that
    /// needs the `test-support` feature — which opts nothing in by itself.
    pub(crate) linux_device_policy: Option<bool>,
    /// Pairing invitations handed out since this daemon started.
    #[cfg(feature = "remote")]
    pub invites: Arc<crate::pairing::invites::Invites>,
    /// The iroh endpoint, on or off while this daemon keeps running.
    #[cfg(feature = "remote")]
    pub remote: crate::remote_control::RemoteController,
}

impl Daemon {
    pub(crate) async fn require_confinement(&self) -> Result<(), String> {
        if !self.uses_linux_device_policy() { return Ok(()); }
        self.confinement.get_or_init(|| async {
            #[cfg(target_os = "linux")]
            {
                use apex_adapters::linux_jail::{self, probe, JailState};
                let env = probe::ProbeEnv {
                    init: std::env::current_exe().map_err(|e| e.to_string())?,
                    home: dirs::home_dir().ok_or("The host home folder is unavailable.")?,
                    data: self.data.clone(),
                };
                let state = probe::run_installed(&env).await;
                linux_jail::record_probe_state(state.clone());
                match state { JailState::Works => Ok(()), JailState::Fails(why) => Err(why) }
            }
            #[cfg(not(target_os = "linux"))]
            { Err("Linux confinement is unavailable on this platform.".into()) }
        }).await.clone()
    }

    /// Re-read the live grant and trust record at the host mutation boundary.
    /// This closure's identity comes only from the authenticated transport.
    fn authorize_linux_device(&self, id: &str, command: &Command) -> Result<(), String> {
        let device = self.devices.get(id).ok_or("This device is no longer paired.")?;
        crate::trust_host::check_device_epoch(&self.data, &device)?;
        self.confinement.get().ok_or("The sandbox probe has not completed.")?.clone()?;
        authority::check(&authority::command_needs(command))
    }

    pub(crate) fn uses_linux_device_policy(&self) -> bool {
        if let Some(policy) = self.linux_device_policy { return policy; }
        // A test that spawns the daemon has no way to pair a device, so it can't
        // raise access on a Linux host. The fixture twin's own main opts in, and
        // no environment variable, CLI option or RPC does: compiling the feature
        // opts nothing in, and the production binary never calls it.
        #[cfg(all(not(test), feature = "test-support"))]
        if crate::test_support::assumed() { return false; }
        cfg!(target_os = "linux")
    }

    fn start_host(paths: &apex_host::HostPaths) -> Result<Arc<Host>, String> {
        #[cfg(test)]
        {
            return Ok(apex_host::test_support::isolated_host_assuming_verified_ui(
                paths.clone(),
                tokio::runtime::Handle::current(),
            ));
        }
        #[cfg(not(test))]
        {
            // Construction is broker-only unless this process's own main
            // (apex-daemon-fixture or apex-daemon-dev) opted in; compiling a
            // feature opts nothing in.
            #[cfg(feature = "test-support")]
            if crate::test_support::assumed() {
                return Ok(apex_host::test_support::isolated_host_assuming_verified_ui(
                    paths.clone(),
                    tokio::runtime::Handle::current(),
                ));
            }
            #[cfg(all(debug_assertions, feature = "dev-hmr"))]
            if crate::dev_hmr::enabled() {
                return apex_host::dev_hmr::unprivileged_host(
                    paths.clone(),
                    tokio::runtime::Handle::current(),
                );
            }
            Host::try_new(paths.clone(), tokio::runtime::Handle::current())
        }
    }

    /// Open the host on `paths` with a new boot id. Call inside the runtime.
    pub fn start(paths: &apex_host::HostPaths, token: Option<String>) -> Result<Arc<Daemon>, String> {
        let host = Self::start_host(paths)?;
        // The daemon's arguments (`--data-dir PATH`) are not workspaces.
        host.set_startup_folders(Vec::new());
        let devices = Arc::new(Devices::open(&paths.data));
        let gateway_keys = Arc::new(GatewayKeys::load(&paths.data)?);
        host.start_monitor_clock()?;
        // This spends real credits, so tests and fixtures never start it.
        #[cfg(not(test))]
        {
            #[cfg(feature = "test-support")]
            let fixture = crate::test_support::assumed();
            #[cfg(not(feature = "test-support"))]
            let fixture = false;
            if !fixture {
                host.start_auto_resets();
            }
        }
        // The worker stamps operations with this machine's id, so make it first.
        let host_id = crate::identity::host_id(&paths.data)?;
        #[cfg(feature="test-support")]
        if crate::test_support::assumed() && crate::test_support::deterministic_images(){
            apex_host::test_support::register_deterministic_avatar_adapter(&host)?;
        }
        // The worker needs the protected assistant list, which the broker only
        // serves to a build it has pinned (or local Dev-HMR ledgers). Exiting
        // here would happen before the socket is bound, leaving the window on
        // its splash screen with nothing to act on. Start without the worker
        // instead; it returns once the broker is installed or re-pinned.
        if let Err(why) = host.start_personal_worker() {
            eprintln!(
                "[apex-deck] personal assistant worker unavailable ({why}); starting without it. Install or re-pin the provenance broker for this build."
            );
        }
        Ok(Arc::new(Daemon { voice: crate::voice::VoiceServer::new(&paths.data), host, host_id, boot_id: crate::identity::boot_id(), token, devices, gateway_keys, gateway: Default::default(), data: paths.data.clone(), confinement: Default::default(), linux_device_policy: None,
            #[cfg(feature = "remote")] invites: Default::default(),
            #[cfg(feature = "remote")] remote: crate::remote_control::RemoteController::serving(),
        }))
    }

    /// A daemon for a harness in another crate that drives the real thing over a
    /// transport of its own (`crates/iroh-mobile` pairs a phone against it).
    ///
    /// The confinement probe, the Linux device policy and the invitation and
    /// remote controllers stay private to this crate, so a harness asks for the
    /// built-for-test defaults here instead of spelling out the struct literal.
    /// Adding another private field then can't break a crate that builds one.
    /// This is not a way in for the app: it needs the `test-support` feature,
    /// which no packaged build enables.
    #[cfg(feature = "test-support")]
    pub fn for_harness(host: Arc<Host>, paths: &apex_host::HostPaths) -> Result<Daemon, String> {
        Ok(Daemon {
            voice: crate::voice::VoiceServer::new(&paths.data),
            host,
            host_id: crate::identity::host_id(&paths.data)?,
            boot_id: crate::identity::boot_id(),
            token: None,
            devices: Arc::new(Devices::open(&paths.data)),
            gateway_keys: Arc::new(GatewayKeys::load(&paths.data)?),
            gateway: Default::default(),
            data: paths.data.clone(),
            confinement: Default::default(),
            linux_device_policy: Some(false),
            #[cfg(feature = "remote")]
            invites: Default::default(),
            #[cfg(feature = "remote")]
            remote: crate::remote_control::RemoteController::serving(),
        })
    }
}

/// How a connection proved who it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// stdio and the local socket: whoever can reach them is the user.
    Local,
    /// The WebSocket: `hello` must carry the daemon's token.
    Token,
    /// A remote device, by the endpoint ID its transport authenticated. It
    /// must be in the registry and not revoked; `hello`'s token is ignored.
    Device(String),
    /// A linked remote machine carrying thread jobs for one link. Enters its
    /// own separate loop before event subscription, replay, voice, and ordinary dispatch.
    Machine { link_id: String, endpoint_id: String },
}

/// How a session ended, so a transport can say why when it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The client left, or the connection failed.
    Closed,
    /// Refused at the start: a bad `hello`, or a device not in the registry.
    Refused,
    /// The device was revoked (or removed) while connected.
    Revoked,
    /// A newer carrier connection took over this machine link.
    Superseded,
}

/// Frames read from and written to a byte stream, one JSON value per line.
pub fn lines<R: AsyncRead, W: AsyncWrite>(reader: R, writer: W) -> (FramedRead<R, LinesCodec>, FramedWrite<W, LinesCodec>) {
    lines_up_to(reader, writer, MAX_FRAME)
}

/// `lines`, with frames longer than `max` closing the connection.
pub fn lines_up_to<R: AsyncRead, W: AsyncWrite>(reader: R, writer: W, max: usize) -> (FramedRead<R, LinesCodec>, FramedWrite<W, LinesCodec>) {
    (FramedRead::new(reader, LinesCodec::new_with_max_length(max)), FramedWrite::new(writer, LinesCodec::new()))
}

/// A reply, held back until the events sent before it are written.
struct Reply {
    after: u64,
    id: u64,
    /// The command it answers, so a reply too large to send can say which.
    cmd: String,
    result: Result<Value, String>,
}

/// Interval used by both `Guard` and `MachineGuard` for Linux host-trust epoch rechecks.
const LINUX_TRUST_POLL: Duration = Duration::from_millis(100);

/// A remote device's session: who it is, and word of revokes.
struct Guard {
    /// Present only for Linux host-trust policy; native Mac/Windows sessions
    /// keep their existing device-registry authority.
    linux_trust_data: Option<std::path::PathBuf>,
    devices: Arc<Devices>,
    id: String,
    revokes: broadcast::Receiver<String>,
}

impl Guard {
    /// The device as the registry has it right now; `None` once revoked.
    fn device(&self) -> Option<Device> {
        let device = self.devices.get(&self.id)?;
        if let Some(data) = &self.linux_trust_data {
            crate::trust_host::check_device_epoch(data, &device).ok()?;
        }
        Some(device)
    }

    /// Resolves once this device is no longer allowed. The channel is only a
    /// fast path: when it lags or closes, the registry decides.
    async fn revoked(&mut self) {
        loop {
            if self.device().is_none() { return; }
            // Trust can be reset by a separate shell process, so the in-memory
            // device revoke channel is insufficient. Poll while idle or stuck
            // writing, and recheck synchronously at every frame boundary too.
            tokio::select! {
                revoke = self.revokes.recv() => match revoke {
                    Ok(id) if id == self.id => return,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {},
                    Err(broadcast::error::RecvError::Closed) => {
                        tokio::time::sleep(LINUX_TRUST_POLL).await;
                    }
                },
                _ = tokio::time::sleep(LINUX_TRUST_POLL), if self.linux_trust_data.is_some() => {},
            }
        }
    }
}

/// Resolves when a device's session must end; never for other clients.
async fn cut_off(guard: &mut Option<Guard>) {
    match guard {
        Some(guard) => guard.revoked().await,
        None => std::future::pending().await,
    }
}

/// Why sending a frame failed.
enum Stop {
    Closed,
    Revoked,
}

impl From<Stop> for Ended {
    fn from(stop: Stop) -> Ended {
        match stop {
            Stop::Closed => Ended::Closed,
            Stop::Revoked => Ended::Revoked,
        }
    }
}

/// Send one frame. For a device, the registry is checked first and the
/// write is raced against a revoke, so a client that stopped reading can't
/// hold the session open.
async fn send<O: Sink<String> + Unpin>(output: &mut O, guard: &mut Option<Guard>, frame: String) -> Result<(), Stop> {
    if guard.as_ref().is_some_and(|g| g.device().is_none()) {
        return Err(Stop::Revoked);
    }
    let Some(frame) = fit(frame, if guard.is_some() { DEVICE_MAX_FRAME } else { MAX_FRAME }) else { return Ok(()) };
    tokio::select! {
        sent = output.send(frame) => sent.map_err(|_| Stop::Closed),
        _ = cut_off(guard) => Err(Stop::Revoked),
    }
}

/// `frame` if the client can read it. One longer than the client's limit
/// would make it close the connection, then reconnect and ask again, so a
/// reply becomes a refusal with the same id and anything else is skipped.
fn fit(frame: String, max: usize) -> Option<String> {
    if frame.len() <= max {
        return Some(frame);
    }
    let id = serde_json::from_str::<Value>(&frame).ok().and_then(|v| v.get("id").and_then(Value::as_u64));
    match id {
        Some(id) => Some(too_large(id, None, frame.len(), max)),
        None => {
            eprintln!("apex-daemon: a frame of {} not sent; the connection takes {} at most", mb(frame.len()), mb(max));
            None
        }
    }
}

fn mb(n: usize) -> String {
    format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
}

/// The refusal sent instead of a reply of `len` bytes, logged with the
/// command it answers so the next one can be traced to its cause.
fn too_large(id: u64, cmd: Option<&str>, len: usize, max: usize) -> String {
    let named = cmd.map_or(String::new(), |cmd| format!(" ({cmd})"));
    eprintln!("apex-daemon: the reply to request {id}{named} of {} not sent; the connection takes {} at most", mb(len), mb(max));
    refusal(json!(id), format!("This reply{named} is too large to send over this connection ({}; the limit is {}).", mb(len), mb(max)))
}

/// The frame for `reply` as this session may have it right now.
fn reply_frame(guard: &Option<Guard>, reply: Reply) -> Result<String, Stop> {
    if let Some(guard) = guard {
        guard.device().ok_or(Stop::Revoked)?;
    }
    let frame = match reply.result {
        Err(why) => refusal(json!(reply.id), why),
        Ok(value) => json!({ "id": reply.id, "ok": value }).to_string(),
    };
    let max = if guard.is_some() { DEVICE_MAX_FRAME } else { MAX_FRAME };
    Ok(if frame.len() > max { too_large(reply.id, Some(&reply.cmd), frame.len(), max) } else { frame })
}

/// Whether an event goes to this session: always for local and token
/// clients; for a paired device, every event allowed to remote devices.
fn delivers(guard: &Option<Guard>, envelope: &Envelope) -> Result<bool, Stop> {
    match guard {
        None => Ok(true),
        Some(guard) => {
            guard.device().ok_or(Stop::Revoked)?;
            Ok(authority::may_receive(&envelope.event))
        }
    }
}

/// RAII guard that unregisters a live machine connection's generation when the session ends.
struct MachineConnGuard {
    host: Arc<Host>,
    link_id: String,
    generation: u64,
}

impl Drop for MachineConnGuard {
    fn drop(&mut self) {
        self.host.unregister_machine_connection(&self.link_id, self.generation);
    }
}

/// Recheck inside `machine_lock` + `PERSONAL` right before saving a sync mutation:
/// device registry must be readable and never match a live or revoked device, and on Linux
/// both confinement and a matching nonempty trust epoch are required.
pub(crate) fn check_machine_pre_save(
    daemon: &Daemon,
    endpoint_id: &str,
    link: &apex_host::personal::MachineLink,
) -> Result<(), String> {
    match daemon.devices.lookup_status(endpoint_id) {
        Ok(DeviceLookup::Unknown) => {}
        Ok(DeviceLookup::Revoked) => return Err("This endpoint id is a revoked device.".into()),
        Ok(DeviceLookup::Live(_)) => return Err("A paired device id cannot authenticate as a machine link.".into()),
        Err(why) => return Err(format!("Paired device registry unavailable: {why}")),
    }
    if daemon.uses_linux_device_policy() {
        daemon
            .confinement
            .get()
            .ok_or_else(|| "The sandbox probe has not completed.".to_string())?
            .clone()?;
        crate::trust_host::check_machine_epoch(&daemon.data, link.confined_epoch.as_deref())?;
    }
    Ok(())
}

/// Check that a live `Trust::Machine` session is still authorized and still the newest
/// connection generation for `link_id`.
pub(crate) fn check_machine_live(
    daemon: &Daemon,
    link_id: &str,
    endpoint_id: &str,
    generation: u64,
) -> Result<(), Ended> {
    match daemon.devices.lookup_status(endpoint_id) {
        Ok(DeviceLookup::Unknown) => {}
        Ok(DeviceLookup::Revoked | DeviceLookup::Live(_)) | Err(_) => return Err(Ended::Revoked),
    }
    let auth = match daemon.host.lookup_machine_link(link_id, endpoint_id) {
        Ok(Some(auth)) => auth,
        Ok(None) | Err(_) => return Err(Ended::Revoked),
    };
    if daemon.uses_linux_device_policy() {
        if daemon.confinement.get().is_none_or(|res| res.is_err()) {
            return Err(Ended::Revoked);
        }
        if crate::trust_host::check_machine_epoch(&daemon.data, auth.confined_epoch.as_deref()).is_err() {
            return Err(Ended::Revoked);
        }
    }
    if !daemon.host.is_machine_generation_current(link_id, generation) {
        return Err(Ended::Superseded);
    }
    Ok(())
}

/// Live guard for a `Trust::Machine` session, using the same interval and approach as `Guard`:
/// checks in-memory device/generation/confinement state and (on Linux) `host-trust.json`
/// against the link's admitted `confined_epoch`, without running a full `lookup_machine_link`
/// on every 100 ms idle tick. Full `check_machine_live` and `check_machine_pre_save` still run
/// right before every save and every send.
pub(crate) struct MachineGuard {
    linux_trust_data: Option<std::path::PathBuf>,
    daemon: Arc<Daemon>,
    link_id: String,
    endpoint_id: String,
    confined_epoch: Option<String>,
    generation: u64,
    machine_changes: broadcast::Receiver<apex_host::personal_remote::MachineChange>,
    device_revokes: broadcast::Receiver<String>,
}

impl MachineGuard {
    pub(crate) fn new(
        daemon: Arc<Daemon>,
        link_id: String,
        endpoint_id: String,
        confined_epoch: Option<String>,
        generation: u64,
        machine_changes: broadcast::Receiver<apex_host::personal_remote::MachineChange>,
        device_revokes: broadcast::Receiver<String>,
    ) -> Self {
        Self {
            linux_trust_data: daemon.uses_linux_device_policy().then(|| daemon.data.clone()),
            daemon,
            link_id,
            endpoint_id,
            confined_epoch,
            generation,
            machine_changes,
            device_revokes,
        }
    }

    /// Return the broadcast receivers so `serve_machine_with_generation` can reuse them
    /// without any gap between `accept_bi` and the sync loop.
    #[cfg(feature = "remote")]
    pub(crate) fn into_receivers(
        self,
    ) -> (
        broadcast::Receiver<apex_host::personal_remote::MachineChange>,
        broadcast::Receiver<String>,
    ) {
        (self.machine_changes, self.device_revokes)
    }

    /// Idle check matching `Guard::device()`: in-memory device & generation check plus Linux
    /// `host-trust.json` epoch check, without reading `personal-assistants.json`.
    fn check_idle(&self) -> Result<(), Ended> {
        match self.daemon.devices.lookup_status(&self.endpoint_id) {
            Ok(DeviceLookup::Unknown) => {}
            Ok(DeviceLookup::Revoked | DeviceLookup::Live(_)) | Err(_) => {
                return Err(Ended::Revoked);
            }
        }
        if let Some(data) = &self.linux_trust_data {
            if self.daemon.confinement.get().is_none_or(|res| res.is_err()) {
                return Err(Ended::Revoked);
            }
            if crate::trust_host::check_machine_epoch(data, self.confined_epoch.as_deref())
                .is_err()
            {
                return Err(Ended::Revoked);
            }
        }
        if !self
            .daemon
            .host
            .is_machine_generation_current(&self.link_id, self.generation)
        {
            return Err(self.check_live().err().unwrap_or(Ended::Superseded));
        }
        Ok(())
    }

    /// Full check right before every send (re-reads link, device registry, confinement, epoch, generation).
    fn check_live(&self) -> Result<(), Ended> {
        check_machine_live(&self.daemon, &self.link_id, &self.endpoint_id, self.generation)
    }

    /// Resolves as soon as this machine link is unlinked, its trust epoch changes,
    /// its device registry check fails, or a newer carrier connection takes over.
    pub(crate) async fn cut_off(&mut self) -> Ended {
        use apex_host::personal_remote::MachineChange;
        loop {
            if let Err(end) = self.check_idle() {
                return end;
            }
            tokio::select! {
                change = self.machine_changes.recv() => match change {
                    Ok(MachineChange::LinkRevoked { link_id: lid, .. }) if lid == self.link_id => {
                        return Ended::Revoked;
                    }
                    Ok(MachineChange::ConnectionSuperseded { link_id: lid, generation: gen })
                        if lid == self.link_id && gen != self.generation =>
                    {
                        return self.check_live().err().unwrap_or(Ended::Superseded);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Err(end) = self.check_live() {
                            return end;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        tokio::time::sleep(LINUX_TRUST_POLL).await;
                        if let Err(end) = self.check_live() {
                            return end;
                        }
                    }
                },
                rev = self.device_revokes.recv() => match rev {
                    Ok(id) if id == self.endpoint_id => {
                        if let Err(end) = self.check_idle() {
                            return end;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if let Err(end) = self.check_idle() {
                            return end;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        tokio::time::sleep(LINUX_TRUST_POLL).await;
                    }
                },
                _ = tokio::time::sleep(LINUX_TRUST_POLL), if self.linux_trust_data.is_some() => {}
            }
        }
    }
}

/// Send one frame on a `Trust::Machine` session, rechecking full authorization and generation
/// right before sending and racing the write against revocation or takeover.
async fn machine_send<O: Sink<String> + Unpin>(
    guard: &mut MachineGuard,
    output: &mut O,
    frame: String,
) -> Result<(), Ended> {
    guard.check_live()?;
    if frame.len() > MACHINE_MAX_FRAME {
        return Err(Ended::Closed);
    }
    tokio::select! {
        sent = output.send(frame) => sent.map_err(|_| Ended::Closed),
        end = guard.cut_off() => Err(end),
    }
}

/// Parse the single `hello` frame accepted by a `Trust::Machine` session.
fn read_machine_hello(text: &str) -> Result<Value, String> {
    const EXAMPLE: &str = r#"{"id":0,"cmd":"hello","args":{"protocol":1}}"#;
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let id = value.get("id").cloned().unwrap_or(Value::Null);
    if value["cmd"] != "hello" {
        return Err(refusal(id, format!("say hello first, like {EXAMPLE}")));
    }
    let args = &value["args"];
    if args["protocol"] != json!(PROTOCOL) {
        return Err(refusal(id, format!("this daemon speaks protocol {PROTOCOL}, not {}", args["protocol"])));
    }
    Ok(id)
}

/// Dedicated protocol loop for `Trust::Machine`.
/// Never subscribes to host events, never replays events, never opens voice,
/// never uses `read_request` or ordinary command dispatch.
/// Accepts exactly one `hello`, then ONLY `personal_machine_sync`.
pub(crate) async fn serve_machine_with_generation<I, E, O>(
    daemon: Arc<Daemon>,
    link_id: String,
    endpoint_id: String,
    registered: Option<(u64, broadcast::Receiver<apex_host::personal_remote::MachineChange>)>,
    device_revokes: Option<broadcast::Receiver<String>>,
    mut input: I,
    mut output: O,
) -> Ended
where
    I: Stream<Item = Result<String, E>> + Unpin,
    E: std::fmt::Display,
    O: Sink<String> + Unpin,
{
    // Subscribe BEFORE looking up the link so an unlink in between is never missed.
    let (pre_gen, machine_changes) = match registered {
        Some((g, rx)) => (Some(g), rx),
        None => (None, daemon.host.subscribe_machine_changes()),
    };
    let device_revokes = device_revokes.unwrap_or_else(|| daemon.devices.subscribe());

    // Identity check: device registry must be readable and endpoint must not be a live or revoked device.
    match daemon.devices.lookup_status(&endpoint_id) {
        Ok(DeviceLookup::Unknown) => {}
        Ok(DeviceLookup::Revoked) => {
            let _ = output.send(refusal(Value::Null, "this device was revoked")).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
        Ok(DeviceLookup::Live(_)) => {
            let _ = output.send(refusal(Value::Null, "a paired device id cannot use a machine link")).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
        Err(why) => {
            let _ = output.send(refusal(Value::Null, format!("paired device registry unavailable: {why}"))).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    }

    // Look up the exact (link_id, carrier_id) pair.
    let auth = match daemon.host.lookup_machine_link(&link_id, &endpoint_id) {
        Ok(Some(auth)) => auth,
        Ok(None) | Err(_) => {
            let _ = output.send(refusal(Value::Null, "this machine isn't linked")).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    };

    // Linux admission requires both successful confinement and a matching nonempty trust epoch.
    if daemon.uses_linux_device_policy() {
        if let Err(why) = crate::trust_host::check_machine_epoch(&daemon.data, auth.confined_epoch.as_deref()) {
            let _ = output.send(refusal(Value::Null, why)).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
        if let Err(why) = daemon.require_confinement().await {
            let _ = output.send(refusal(Value::Null, why)).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    }

    let generation = match pre_gen {
        Some(gen) => gen,
        None => match daemon.host.register_machine_connection(&link_id, &endpoint_id) {
            Ok(gen) => gen,
            Err(why) => {
                let _ = output.send(refusal(Value::Null, why)).await;
                let _ = output.close().await;
                return Ended::Refused;
            }
        },
    };
    let _conn_guard = MachineConnGuard {
        host: Arc::clone(&daemon.host),
        link_id: link_id.clone(),
        generation,
    };
    let mut guard = MachineGuard::new(
        Arc::clone(&daemon),
        link_id.clone(),
        endpoint_id.clone(),
        auth.confined_epoch.clone(),
        generation,
        machine_changes,
        device_revokes,
    );

    // Expect exactly one `hello` frame within HELLO_WAIT.
    let first = tokio::select! {
        first = tokio::time::timeout(HELLO_WAIT, input.next()) => first.unwrap_or(None),
        end = guard.cut_off() => return end,
    };
    let Some(Ok(first)) = first else { return Ended::Closed };
    if first.len() > MACHINE_MAX_FRAME {
        let _ = output.send(refusal(Value::Null, "hello frame exceeds machine size limit")).await;
        let _ = output.close().await;
        return Ended::Refused;
    }
    let hello_id = match read_machine_hello(&first) {
        Ok(id) => id,
        Err(why) => {
            let _ = machine_send(&mut guard, &mut output, why).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    };

    // Re-verify right before sending Welcome. No host events are subscribed or replayed.
    if let Err(end) = guard.check_live() {
        return end;
    }
    let welcome = Welcome {
        max_frame_bytes: MACHINE_MAX_FRAME,
        host_id: daemon.host_id.clone(),
        boot_id: daemon.boot_id.clone(),
        protocol: PROTOCOL,
        last_seq: 0,
        resumed: false,
        version: env!("CARGO_PKG_VERSION"),
        capabilities: CAPABILITIES.to_vec(),
        build_commit: crate::build_info::commit(),
        build_dirty: crate::build_info::dirty(),
        build_identity: linux_nightly_build_identity(),
        access: None,
        addrs: None,
        relay: None,
    };
    let welcome_frame = json!({ "id": hello_id, "ok": welcome }).to_string();
    if let Err(end) = machine_send(&mut guard, &mut output, welcome_frame).await {
        return end;
    }

    // Machine sync loop: accepts ONLY `personal_machine_sync`. Every other request kind
    // ends in a refusal, and no host event is ever sent.
    loop {
        let frame = tokio::select! {
            frame = input.next() => frame,
            end = guard.cut_off() => return end,
        };
        match frame {
            None => {
                let _ = output.close().await;
                return Ended::Closed;
            }
            Some(Err(why)) => {
                let _ = machine_send(
                    &mut guard,
                    &mut output,
                    refusal(Value::Null, format!("closing the connection: a frame was too long or unreadable ({why})")),
                )
                .await;
                return Ended::Closed;
            }
            Some(Ok(text)) => {
                if let Err(end) = guard.check_live() {
                    return end;
                }
                if text.len() > MACHINE_MAX_FRAME {
                    let _ = machine_send(
                        &mut guard,
                        &mut output,
                        refusal(Value::Null, "Message exceeds the machine sync size limit."),
                    )
                    .await;
                    return Ended::Closed;
                }
                let value: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        if let Err(end) = machine_send(
                            &mut guard,
                            &mut output,
                            refusal(Value::Null, format!("not JSON: {e}")),
                        )
                        .await
                        {
                            return end;
                        }
                        continue;
                    }
                };
                let Some(obj) = value.as_object() else {
                    if let Err(end) = machine_send(
                        &mut guard,
                        &mut output,
                        refusal(Value::Null, "This machine connection may only call personal_machine_sync."),
                    )
                    .await
                    {
                        return end;
                    }
                    continue;
                };
                let id_val = obj.get("id").cloned().unwrap_or(Value::Null);
                let Some(req_id) = obj.get("id").and_then(Value::as_u64) else {
                    if let Err(end) = machine_send(
                        &mut guard,
                        &mut output,
                        refusal(id_val, "This machine connection may only call personal_machine_sync."),
                    )
                    .await
                    {
                        return end;
                    }
                    continue;
                };
                if obj.get("cmd").and_then(Value::as_str) != Some("personal_machine_sync") {
                    if let Err(end) = machine_send(
                        &mut guard,
                        &mut output,
                        refusal(json!(req_id), "This machine connection may only call personal_machine_sync."),
                    )
                    .await
                    {
                        return end;
                    }
                    continue;
                }
                // `MachineSyncRequest` has `deny_unknown_fields` and omits link/host/assistant/carrier,
                // so any attempt to pass link/host/assistant arguments is refused.
                let raw_args = obj.get("args").cloned().unwrap_or_else(|| json!({}));
                let sync_request: apex_host::personal_remote::MachineSyncRequest = match serde_json::from_value(raw_args) {
                    Ok(req) => req,
                    Err(e) => {
                        if let Err(end) = machine_send(
                            &mut guard,
                            &mut output,
                            refusal(json!(req_id), format!("Invalid personal_machine_sync arguments: {e}")),
                        )
                        .await
                        {
                            return end;
                        }
                        continue;
                    }
                };
                let _permit = match daemon.host.maintenance.enter() {
                    Ok(p) => p,
                    Err(why) => {
                        if let Err(end) = machine_send(
                            &mut guard,
                            &mut output,
                            refusal(json!(req_id), why),
                        )
                        .await
                        {
                            return end;
                        }
                        continue;
                    }
                };
                let d = Arc::clone(&daemon);
                let lid = link_id.clone();
                let ep = endpoint_id.clone();
                let sync_fut = tokio::task::spawn_blocking(move || {
                    d.host.personal_machine_sync_verified(&lid, &ep, Some(generation), sync_request, |link| {
                        check_machine_pre_save(&d, &ep, link)
                    })
                });
                let sync_res = tokio::select! {
                    res = sync_fut => res,
                    end = guard.cut_off() => return end,
                };
                // Recheck link id, carrier id, generation, devices, and Linux epoch just before sending.
                if let Err(end) = guard.check_live() {
                    return end;
                }
                let reply_frame = match sync_res {
                    Ok(Ok(response)) => json!({ "id": req_id, "ok": response }).to_string(),
                    Ok(Err(why)) => refusal(json!(req_id), why),
                    Err(_) => refusal(json!(req_id), "Machine sync failed unexpectedly."),
                };
                let reply_frame = if reply_frame.len() > MACHINE_MAX_FRAME {
                    refusal(json!(req_id), "Machine sync reply exceeds frame size limit.")
                } else {
                    reply_frame
                };
                if let Err(end) = machine_send(&mut guard, &mut output, reply_frame).await {
                    return end;
                }
            }
        }
    }
}

/// Serve one client until it goes away.
///
/// Every command runs on its own task, so a slow one never holds up the rest,
/// and keeps running if the client leaves. When the client stops sending,
/// replies already under way get `DRAIN_GRACE` to arrive.
pub async fn serve<I, E, O>(daemon: Arc<Daemon>, trust: Trust, mut input: I, mut output: O) -> Ended
where
    I: Stream<Item = Result<String, E>> + Unpin,
    E: std::fmt::Display,
    O: Sink<String> + Unpin,
{
    // Machine links run in a completely separate loop before event subscription,
    // replay, voice, search grants, or ordinary request dispatch.
    if let Trust::Machine { link_id, endpoint_id } = trust {
        return serve_machine_with_generation(daemon, link_id, endpoint_id, None, None, input, output).await;
    }
    // This connection's id. It is made here and handed to the host with every
    // command; nothing a client sends can name it, or another connection's.
    let session: Arc<str> = Arc::from(crate::identity::random_hex(16));
    let session_cancel = apex_host::SessionCancel::new();
    // However this function returns (closed, refused, revoked, a resync), the
    // connection's search grant goes with it and its scans / print turns are cancelled.
    let _search = SearchSession { host: Arc::clone(&daemon.host), session: Arc::clone(&session), cancel: Arc::clone(&session_cancel) };
    // A device hears of revokes from before its registry check, so one that
    // lands between the check and `hello` is caught by one or the other.
    let mut guard = match &trust {
        Trust::Device(id) => Some(Guard { linux_trust_data: daemon.uses_linux_device_policy().then(|| daemon.data.clone()), devices: Arc::clone(&daemon.devices), id: id.clone(), revokes: daemon.devices.subscribe() }),
        _ => None,
    };
    if guard.as_ref().is_some_and(|g| g.device().is_none()) {
        let _ = output.send(refusal(Value::Null, "this device isn't paired with this machine")).await;
        let _ = output.close().await;
        return Ended::Refused;
    }
    // Only a WebSocket client or a device has yet to prove itself; it gets HELLO_WAIT.
    let first = tokio::select! {
        first = async {
            match trust {
                Trust::Local => input.next().await,
                Trust::Token | Trust::Device(_) => tokio::time::timeout(HELLO_WAIT, input.next()).await.unwrap_or(None),
                Trust::Machine { .. } => unreachable!("handled by serve_machine_with_generation"),
            }
        } => first,
        _ = cut_off(&mut guard) => return Ended::Revoked,
    };
    let Some(Ok(first)) = first else { return Ended::Closed };
    let hello = match read_hello(&first, &trust, &daemon) {
        Ok(hello) => hello,
        Err(refusal) => {
            let _ = send(&mut output, &mut guard, refusal).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    };
    // Device admission covers every surface, including voice and replayed
    // events, before any request can rely on the confinement boundary.
    if guard.is_some() {
        if let Err(why) = daemon.require_confinement().await {
            let _ = send(&mut output, &mut guard, refusal(hello.id.clone(), why)).await;
            let _ = output.close().await;
            return Ended::Refused;
        }
    }
    if let Some(guard) = &guard {
        match guard.device() {
            None => return Ended::Revoked,
            Some(device) => {
                let _ = daemon.devices.seen(&device.endpoint_id);
            }
        }
    }
    // Subscribe before reading the buffer or `last_seq`, so no later event
    // is missed; live events at or before `written` are skipped.
    let bus = daemon.host.events();
    let mut events = bus.subscribe();
    let resume = hello.since.filter(|since| since.boot_id == daemon.boot_id).and_then(|since| Some((bus.since(since.seq)?, since.seq)));
    let resumed = resume.is_some();
    // Resuming, the client is at the last event replayed, or where it said
    // it was when there's nothing to replay; reading `last_seq` again here
    // would skip an event sent in between. Events a device may not have
    // still count, so its `seq` lines up with everyone else's.
    let (replay, mut written) = match resume {
        Some((replay, since)) => {
            let at = replay.last().map_or(since, |e| e.seq);
            (replay, at)
        }
        None => (Vec::new(), bus.last_seq()),
    };
    let mut capabilities: Vec<&'static str> = CAPABILITIES.to_vec();
    if daemon.voice.status().supported { capabilities.push("voice_server_v1"); }
    if cfg!(target_os = "linux") { capabilities.push("maintenance_v1"); }
    // A device also learns what it may do now (so the phone can hide what
    // it can't use; the host still checks everything) and the addresses
    // advertised for this machine, to refresh its saved hints.
    let device = guard.as_ref().and_then(Guard::device);
    if device.is_some() && cfg!(any(target_os = "macos", target_os = "windows")) {
        capabilities.push("phone_thread_git_v1");
    }
    let relay = if device.is_some() {
        #[cfg(feature = "remote")]
        {
            daemon.remote.active_relay().await
        }
        #[cfg(not(feature = "remote"))]
        {
            None
        }
    } else {
        None
    };
    let welcome = Welcome {
        max_frame_bytes: if guard.is_some() { DEVICE_MAX_FRAME } else { MAX_FRAME },
        host_id: daemon.host_id.clone(), boot_id: daemon.boot_id.clone(), protocol: PROTOCOL, last_seq: written, resumed,
        version: env!("CARGO_PKG_VERSION"), capabilities,
        build_commit: crate::build_info::commit(), build_dirty: crate::build_info::dirty(),
        build_identity: linux_nightly_build_identity(),
        // Wire tolerance: installed iPhone builds hide the Tasks tab without `"access": {"tier":"full","threads":"all"}`.
        // Delete once every iPhone is on a TestFlight build containing Task 4.
        access: device.as_ref().map(|_| DeviceAccess::FULL),
        addrs: device.is_some().then(|| crate::remote_config::advertised(&daemon.data)),
        relay,
    };
    let welcome = json!({ "id": hello.id, "ok": welcome });
    if let Err(stop) = send(&mut output, &mut guard, welcome.to_string()).await {
        return stop.into();
    }
    for envelope in &replay {
        match delivers(&guard, envelope) {
            Err(stop) => return stop.into(),
            Ok(false) => {}
            Ok(true) => {
                if let Err(stop) = send(&mut output, &mut guard, event_frame(envelope)).await {
                    return stop.into();
                }
            }
        }
    }

    static VOICE_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let owner = crate::voice::Owner {
        session: VOICE_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        device: match &trust {
            Trust::Device(id) => Some(id.clone()),
            _ => None,
        },
        label: guard
            .as_ref()
            .and_then(Guard::device)
            .map(|d| d.label)
            .unwrap_or_else(|| {
                if trust == Trust::Local {
                    "this machine".into()
                } else {
                    "a token connection".into()
                }
            }),
    };
    let mut voice = crate::voice::session::VoiceSession::new(daemon.voice.clone(), owner);
    type VoiceDone = (
        u64,
        String,
        Result<Option<(crate::voice::Lease, crate::voice::relay::Relay)>, String>,
    );
    let (voice_tx, mut voice_done) = mpsc::channel::<VoiceDone>(16);
    let (replies_tx, mut replies) = mpsc::unbounded_channel::<Reply>();
    // Answers to local pairing commands, ready to send.
    let (frames_tx, mut frames) = mpsc::unbounded_channel::<String>();
    let mut waiting: Vec<Reply> = Vec::new();
    let mut in_flight = 0usize;
    let mut reading = true;
    let drained = tokio::time::sleep(Duration::MAX);
    tokio::pin!(drained);
    while reading || in_flight > 0 || !waiting.is_empty() {
        tokio::select! {
            frame = input.next(), if reading => match frame {
                Some(Ok(text)) => {
                    if guard.as_ref().is_some_and(|g| g.device().is_none()) {
                        return Ended::Revoked;
                    }
                    let request = read_request(&text);
                    // Host requests transfer a permit to their worker in run().
                    // Maintenance itself must remain callable while sealed.
                    let request_admission = match &request {
                        Ok((_, Request::Maintenance(_) | Request::InputClosed | Request::Host(..))) | Err(_) => None,
                        Ok((id, _)) => match daemon.host.maintenance.enter() {
                            Ok(permit) => Some(permit),
                            Err(why) => {
                                if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), why)).await { return stop.into(); }
                                continue;
                            }
                        },
                    };
                    match request {
                    Ok((id, Request::Maintenance(request))) => {
                        let result = if trust == Trust::Local { crate::maintenance::run(&daemon, request) }
                            else { Err("not allowed from a remote connection".into()) };
                        let frame = match result { Ok(value) => json!({"id":id,"ok":value}), Err(why) => json!({"id":id,"err":why}) };
                        if let Err(stop) = send(&mut output, &mut guard, frame.to_string()).await { return stop.into(); }
                    }
                    Ok((id, Request::InputClosed)) => {
                        if trust != Trust::Local {
                            if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), "not allowed from a remote connection")).await {
                                return stop.into();
                            }
                            continue;
                        }
                        // Windows pipes cannot close only their write half.
                        // Treat this local relay frame exactly like input EOF:
                        // stop reading and drain replies already in flight.
                        daemon.host.search().close_session(&session);
                        session_cancel.cancel();
                        voice.close_all("connection closed");
                        reading = false;
                        drained.as_mut().reset(tokio::time::Instant::now() + DRAIN_GRACE);
                    }
                    Ok((_, Request::VoiceFrame(frame))) => {
                        if guard.as_ref().is_some_and(|g| g.device().is_none()) {
                            return Ended::Revoked;
                        }
                        voice.frame(&frame);
                    }
                    Ok((id, Request::Voice(request))) => {
                        use crate::voice::session::VoiceRequest::*;
                        let need = authority::voice_needs(&request);
                        if guard.as_ref().is_some_and(|g| g.device().is_none()) {
                            return Ended::Revoked;
                        }
                        if guard.is_some() {
                            if let Err(e) = authority::check(&need) {
                                if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), e)).await {
                                    return stop.into();
                                }
                                continue;
                            }
                        }
                        let is_open = matches!(request, VoiceServerOpen { .. });
                        let maybe_realtime = match &request {
                            crate::voice::session::VoiceRequest::VoiceRealtimeSession { model, voice, instructions, tools, room: _, participant: _ } => Some((model.clone(), voice.clone(), instructions.clone(), tools.clone())),
                            _ => None,
                        };
                        if let Some((model, voice_name, instructions, tools)) = maybe_realtime {
                            // An assistant id must name one on this machine; it is no room id.
                            let unknown = matches!(&request, crate::voice::session::VoiceRequest::VoiceRealtimeSession { room, .. }
                                if room.strip_prefix("assistant:").is_some_and(|assistant| daemon.host.personal_get(assistant).is_err()));
                            // Realtime session mint – never log key or secret.
                            let api_key = crate::voice::realtime::lookup_key();
                            let result = match api_key {
                                _ if unknown => Err("This assistant isn't on this machine.".to_string()),
                                None => Err("Missing OpenAI API key. Add OPENAI_API_KEY in Settings → Providers or environment.".to_string()),
                                Some(key) => {
                                    let args = crate::voice::realtime::MintArgs { model, voice: voice_name, instructions, tools };
                                    match crate::voice::realtime::mint(&key, args, None).await {
                                        Ok(session) => Ok(serde_json::to_value(session).unwrap()),
                                        Err(e) => Err(e),
                                    }
                                }
                            };
                            let frame = match result {
                                Ok(v) => json!({"id":id,"ok":v}).to_string(),
                                Err(e) => refusal(json!(id), e),
                            };
                            if let Err(stop) = send(&mut output, &mut guard, frame).await {
                                return stop.into();
                            }
                            continue;
                        }
                        let maybe_live = match &request {
                            crate::voice::session::VoiceRequest::VoiceLiveSession { sdp, model, voice, instructions, tools, room: _, participant: _ } => {
                                Some((sdp.clone(), model.clone(), voice.clone(), instructions.clone(), tools.clone()))
                            }
                            _ => None,
                        };
                        if let Some((sdp, model, voice_name, instructions, tools)) = maybe_live {
                            let unknown = matches!(&request, crate::voice::session::VoiceRequest::VoiceLiveSession { room, .. }
                                if room.strip_prefix("assistant:").is_some_and(|assistant| daemon.host.personal_get(assistant).is_err()));
                            // GPT-Live-1.2 SDP exchange – never log key or SDP body.
                            let api_key = crate::voice::live::lookup_key();
                            let result = match api_key {
                                _ if unknown => Err("This assistant isn't on this machine.".to_string()),
                                None => Err(format!("Missing OpenAI API key. {}", crate::voice::live::SUBSCRIPTION_REJECTED_HINT)),
                                Some(key) => {
                                    let args = crate::voice::live::LiveSessionArgs { sdp, model, voice: voice_name, instructions, tools };
                                    match crate::voice::live::create_session(&key, args, None).await {
                                        Ok(session) => Ok(serde_json::to_value(session).unwrap()),
                                        Err(e) => Err(e),
                                    }
                                }
                            };
                            let frame = match result {
                                Ok(v) => json!({"id":id,"ok":v}).to_string(),
                                Err(e) => refusal(json!(id), e),
                            };
                            if let Err(stop) = send(&mut output, &mut guard, frame).await {
                                return stop.into();
                            }
                            continue;
                        }
                        let maybe_meta = match &request {
                            crate::voice::session::VoiceRequest::VoiceMetaSession { model, room: _, participant: _ } => Some(model.clone()),
                            _ => None,
                        };
                        if let Some(model) = maybe_meta {
                            let unknown = matches!(&request, crate::voice::session::VoiceRequest::VoiceMetaSession { room, .. }
                                if room.strip_prefix("assistant:").is_some_and(|assistant| daemon.host.personal_get(assistant).is_err()));
                            let api_key = crate::voice::meta::lookup_key();
                            let result = match api_key {
                                _ if unknown => Err("This assistant isn't on this machine.".to_string()),
                                None => Err("Missing Meta API key. Add META_API_KEY in Settings → Providers or environment.".to_string()),
                                Some(key) => {
                                    let args = crate::voice::meta::MintArgs { model };
                                    match crate::voice::meta::mint(&key, args).await {
                                        Ok(session) => Ok(serde_json::to_value(session).unwrap()),
                                        Err(e) => Err(e),
                                    }
                                }
                            };
                            let frame = match result {
                                Ok(v) => json!({"id":id,"ok":v}).to_string(),
                                Err(e) => refusal(json!(id), e),
                            };
                            if let Err(stop) = send(&mut output, &mut guard, frame).await {
                                return stop.into();
                            }
                            continue;
                        }
                        let result = match request {
                            VoiceServerStatus {} => Ok(serde_json::to_value(daemon.voice.status()).unwrap()),
                            VoiceServerInstall {} => daemon.voice.install().map(|_| Value::Null),
                            VoiceServerInstallCancel {} => {
                                daemon.voice.cancel_install();
                                Ok(Value::Null)
                            }
                            VoiceServerClose { channel, reason } => {
                                voice.close(channel, &reason);
                                Ok(Value::Null)
                            }
                            VoiceServerWarm { room } | VoiceServerOpen { room } => {
                                let open = is_open;
                                let server = daemon.voice.clone();
                                let owner = voice.owner.clone();
                                let tx = voice_tx.clone();
                                in_flight += 1;
                                tokio::spawn(async move {
                                    let _maintenance = request_admission;
                                    let result = if open {
                                        match server.acquire(owner).await {
                                            Ok(lease) => crate::voice::relay::Relay::connect(lease.running())
                                                .await
                                                .and_then(|relay| {
                                                    if lease.bind_relay(&relay) {
                                                        Ok(Some((lease, relay)))
                                                    } else {
                                                        Err("taken over by a newer connection from this device"
                                                            .into())
                                                    }
                                                }),
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        server.warm().await.map(|_| None)
                                    };
                                    let _ = tx.send((id, room, result)).await;
                                });
                                continue;
                            }
                            crate::voice::session::VoiceRequest::VoiceRealtimeSession { .. } => unreachable!("realtime handled above"),
                            crate::voice::session::VoiceRequest::VoiceMetaSession { .. } => unreachable!("meta handled above"),
                            crate::voice::session::VoiceRequest::VoiceLiveSession { .. } => unreachable!("live handled above"),
                        };
                        let frame = match result {
                            Ok(v) => json!({"id":id,"ok":v}).to_string(),
                            Err(e) => refusal(json!(id), e),
                        };
                        if let Err(stop) = send(&mut output, &mut guard, frame).await {
                            return stop.into();
                        }
                    }
                    Ok((id, Request::ManagementReceipt(receipt))) => {
                        if matches!(trust, Trust::Local) {
                            in_flight += 1;
                            let (daemon, frames_tx) = (Arc::clone(&daemon), frames_tx.clone());
                            tokio::spawn(async move {
                                let _maintenance = request_admission;
                                let frame = match run_management_receipt(daemon, receipt).await {
                                    Ok(value) => json!({"id":id,"ok":value}),
                                    Err(refusal) => refusal.frame(id),
                                };
                                let _ = frames_tx.send(frame.to_string());
                            });
                        } else if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), "not allowed from a remote connection")).await {
                            return stop.into();
                        }
                    }
                    Ok((id, Request::Devices(request))) => {
                        let frame = match trust {
                            Trust::Local => match if daemon.devices.requires_ui_receipt() && !matches!(request, DevicesRequest::List {} | DevicesRequest::Revoke { .. }) {
                                Err("Changing a phone grant requires a protected receipt from the installed Mac UI".into())
                            } else {
                                let add = matches!(request, DevicesRequest::Add { .. });
                                if add {
                                    daemon.host.with_machine_lock(|| manage(&daemon.devices, request))
                                } else {
                                    manage(&daemon.devices, request)
                                }
                            } {
                                Ok(value) => json!({ "id": id, "ok": value }),
                                Err(why) => json!({ "id": id, "err": why }),
                            },
                            Trust::Token | Trust::Device(_) | Trust::Machine { .. } => json!({ "id": id, "err": "not allowed from a remote connection" }),
                        };
                        if let Err(stop) = send(&mut output, &mut guard, frame.to_string()).await {
                            return stop.into();
                        }
                    }
                    Ok((id, Request::GatewayAdmin(request))) => {
                        let frame = match trust {
                            Trust::Local => match crate::gateway_admin::run(&daemon, request).await {
                                Ok(value) => json!({ "id": id, "ok": value }),
                                Err(why) => json!({ "id": id, "err": why }),
                            },
                            _ => json!({ "id": id, "err": "not allowed from a remote connection" }),
                        };
                        if let Err(stop) = send(&mut output, &mut guard, frame.to_string()).await { return stop.into(); }
                    }
                    Ok((id, Request::Gateway(request))) => {
                        let frame = match trust {
                            Trust::Local => match crate::gateway_cli::execute(&daemon.gateway_keys, request.into_action()) {
                                Ok(value) => json!({ "id": id, "ok": value }),
                                Err(why) => json!({ "id": id, "err": why }),
                            },
                            Trust::Token | Trust::Device(_) | Trust::Machine { .. } => json!({ "id": id, "err": "not allowed from a remote connection" }),
                        };
                        if let Err(stop) = send(&mut output, &mut guard, frame.to_string()).await {
                            return stop.into();
                        }
                    }
                    Ok((id, Request::Pairing(request))) => match trust {
                        Trust::Local => {
                            if daemon.devices.requires_ui_receipt() && matches!(request, crate::pair_commands::PairRequest::PairApprove { .. }) {
                                if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), "Approving a phone requires a protected receipt from the installed Mac UI")).await { return stop.into(); }
                                continue;
                            }
                            in_flight += 1;
                            let (daemon, frames_tx) = (Arc::clone(&daemon), frames_tx.clone());
                            tokio::spawn(async move {
                                let _maintenance = request_admission;
                                let frame = match crate::pair_commands::run(daemon, request).await {
                                    Ok(value) => json!({ "id": id, "ok": value }),
                                    Err(refusal) => refusal.frame(id),
                                };
                                let _ = frames_tx.send(frame.to_string());
                            });
                        }
                        Trust::Token | Trust::Device(_) | Trust::Machine { .. } => {
                            if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), "not allowed from a remote connection")).await {
                                return stop.into();
                            }
                        }
                    },
                    Ok((id, Request::Host(command, context))) => {
                        let local_linux_cli = trust == Trust::Local && guard.is_none() && daemon.uses_linux_device_policy();
                        let confinement = if guard.is_some() && daemon.uses_linux_device_policy() {
                            daemon.require_confinement().await
                        } else { Ok(()) };
                        let allowed = match &guard {
                            _ if matches!(&*command, Command::PersonalMachineSync { .. }) => {
                                Err("personal_machine_sync is only allowed over a linked machine connection.".into())
                            }
                            _ if trust != Trust::Local && matches!(&*command, Command::PrintTurn { .. }
                                | Command::PrintGrantCreate { .. } | Command::PrintGrantRevoke { .. } | Command::PrintGrantList {}) => {
                                Err("Print mode requires a local terminal connection.".into())
                            }
                            // A LAN phone isn't a paired device, so `authority` never sees it.
                            _ if trust != Trust::Local && matches!(&*command, Command::SkillDraft { request, .. } if !request.urls.is_empty()) => {
                                Err("Links can only be read from the computer's own window. Add the text as a file instead.".into())
                            }
                            _ if trust != Trust::Local && matches!(&*command, Command::AgentSkill { .. }) => {
                                Err("not allowed from a remote connection".into())
                            }
                            _ if trust != Trust::Local && matches!(
                                &*command,
                                Command::PersonalRemoteProjectsSet { .. }
                                    | Command::PersonalMachineDisallow { .. }
                                    | Command::PersonalLinkKey { .. }
                            ) => {
                                Err("Machine thread link permissions and keys can only be changed on this machine itself.".into())
                            }
                            _ if trust != Trust::Local && matches!(
                                &*command,
                                Command::PersonalMachineAllow { link_id, alfred_endpoint_id, alfred_addrs, .. }
                                    if link_id.as_deref().is_some_and(|s| !s.trim().is_empty())
                                        || alfred_endpoint_id.as_deref().is_some_and(|s| !s.trim().is_empty())
                                        || !alfred_addrs.is_empty()
                            ) => {
                                Err("Another device cannot add or change a thread link on this machine.".into())
                            }
                            _ if trust == Trust::Token && matches!(&*command, Command::PersonalMachineAllow { .. }) => {
                                Err("Machine permissions cannot be changed over a token connection.".into())
                            }
                            _ if daemon.uses_linux_device_policy() && matches!(&*command, Command::PrintTurn { grant: Some(_), .. }) => {
                                Err(apex_host::print_mode::exit_error(10, apex_host::print_grants::LINUX_UNAVAILABLE))
                            }
                            // The downgrade classification relies on the device
                            // route checking old_level under the room lock. A
                            // local/token request cannot claim that exemption.
                            // A same-user local peer on Linux with a proven jail
                            // takes the terminal surface; the host re-checks it.
                            None if local_linux_cli && apex_host::local_linux_cli_surface(&command) => {
                                apex_host::local_linux_cli_admitted()
                            }
                            None if daemon.uses_linux_device_policy() && (authority::access_effect(&command) == authority::AccessEffect::Raises
                                || matches!(&*command, Command::RoomUpdateParticipant { .. })) => {
                                Err("Raising access is only allowed from a paired device on this Linux host; local socket, CLI and SSH calls cannot authorize it.".into())
                            }
                            None => Ok(()),
                            Some(guard) => match guard.device() {
                                None => return Ended::Revoked,
                                Some(device) => {
                                    if let Err(why) = &confinement {
                                        Err(why.clone())
                                    } else if daemon.uses_linux_device_policy() {
                                        daemon.authorize_linux_device(&device.endpoint_id, &command)
                                    } else {
                                        authority::allowed(&command)
                                    }
                                }
                            },
                        };
                        match allowed {
                            Ok(()) => {
                                in_flight += 1;
                                let device_intent = guard.as_ref().map(|g| {
                                    let frame: Value = serde_json::from_str(&text).expect("request already parsed");
                                    (g.id.clone(), session.to_string(), json!({"cmd":frame["cmd"],"args":frame.get("args").cloned().unwrap_or(json!({}))}))
                                });
                                let caller = apex_host::Caller { capability: hello.client_capability, session: Some(Arc::clone(&session)), cancel: Some(Arc::clone(&session_cancel)) };
                                run(Arc::clone(&daemon), id, *command, context, replies_tx.clone(), caller, device_intent, local_linux_cli);
                            }
                            Err(why) => {
                                if let Err(stop) = send(&mut output, &mut guard, refusal(json!(id), why)).await {
                                    return stop.into();
                                }
                            }
                        }
                    }
                    Err(refusal) => {
                        if let Err(stop) = send(&mut output, &mut guard, refusal).await {
                            return stop.into();
                        }
                    }
                }
                },
                Some(Err(why)) => {
                    let _ = send(&mut output, &mut guard, refusal(Value::Null, format!("closing the connection: a frame was too long or unreadable ({why})"))).await;
                    return Ended::Closed;
                }
                None => {
                    tracing::debug!(in_flight, waiting = waiting.len(), "the client stopped sending; draining replies");
                    daemon.host.search().close_session(&session);
                    session_cancel.cancel();
                    voice.close_all("connection closed");
                    reading = false;
                    drained.as_mut().reset(tokio::time::Instant::now() + DRAIN_GRACE);
                }
            },
            Some((id, room, result)) = voice_done.recv() => {
                in_flight -= 1;
                if guard.as_ref().is_some_and(|g| g.device().is_none()) {
                    return Ended::Revoked;
                }
                let result = if !reading {
                    Err("connection closed".into())
                } else {
                    result.map(|v| match v {
                        Some((lease, relay)) => {
                            json!({"channel":voice.attach(room,lease,relay),"protocolVersion":1})
                        }
                        None => Value::Null,
                    })
                };
                let frame = match result {
                    Ok(v) => json!({"id":id,"ok":v}).to_string(),
                    Err(e) => refusal(json!(id), e),
                };
                if let Err(stop) = send(&mut output, &mut guard, frame).await {
                    return stop.into();
                }
            }
            Some(line) = voice.next_line(), if reading => {
                if guard.as_ref().is_some_and(|g| g.device().is_none()) {
                    return Ended::Revoked;
                }
                if let Err(stop) = send(&mut output, &mut guard, line).await {
                    return stop.into();
                }
            }
            Some(frame) = frames.recv() => {
                in_flight -= 1;
                if let Err(stop) = send(&mut output, &mut guard, frame).await {
                    return stop.into();
                }
            }
            Some(reply) = replies.recv() => {
                in_flight -= 1;
                if reply.after <= written {
                    let frame = match reply_frame(&guard, reply) {
                        Ok(frame) => frame,
                        Err(stop) => return stop.into(),
                    };
                    if let Err(stop) = send(&mut output, &mut guard, frame).await {
                        return stop.into();
                    }
                } else {
                    waiting.push(reply);
                }
            }
            event = events.recv() => match event {
                Ok(envelope) if envelope.seq <= written => {}
                Ok(envelope) => {
                    // A skipped event still moves `written`, or replies
                    // waiting on it would stall.
                    written = envelope.seq;
                    match delivers(&guard, &envelope) {
                        Err(stop) => return stop.into(),
                        Ok(false) => {}
                        Ok(true) => {
                            if let Err(stop) = send(&mut output, &mut guard, event_frame(&envelope)).await {
                                return stop.into();
                            }
                        }
                    }
                    let (ready, later): (Vec<Reply>, Vec<Reply>) = waiting.drain(..).partition(|r| r.after <= written);
                    waiting = later;
                    for reply in ready {
                        let frame = match reply_frame(&guard, reply) {
                            Ok(frame) => frame,
                            Err(stop) => return stop.into(),
                        };
                        if let Err(stop) = send(&mut output, &mut guard, frame).await {
                            return stop.into();
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    let why = format!("resync: this connection fell {missed} events behind; reconnect and reload");
                    let _ = send(&mut output, &mut guard, refusal(Value::Null, why)).await;
                    return Ended::Closed;
                }
                Err(broadcast::error::RecvError::Closed) => return Ended::Closed,
            },
            _ = cut_off(&mut guard) => return Ended::Revoked,
            _ = &mut drained => return Ended::Closed,
        }
    }
    let _ = output.close().await;
    Ended::Closed
}

/// Ends a connection's search grant and cancels in-flight print turns when `serve` returns, whichever way.
struct SearchSession {
    host: Arc<Host>,
    session: Arc<str>,
    cancel: Arc<apex_host::SessionCancel>,
}

impl Drop for SearchSession {
    fn drop(&mut self) {
        self.host.search().close_session(&self.session);
        self.cancel.cancel();
    }
}

/// Run `command` on its own task and send its result to `replies`.
#[allow(clippy::too_many_arguments)]
fn run(daemon: Arc<Daemon>, id: u64, command: Command, context: CommandContext, replies: mpsc::UnboundedSender<Reply>, caller: apex_host::Caller, device_intent: Option<(String, String, Value)>, local_linux_cli: bool) {
    let host = Arc::clone(&daemon.host);
    // Every log line written while the command runs ends in `cmd=… room=…`.
    let span = tracing::info_span!("cmd", cmd = %context.cmd, room = tracing::field::Empty);
    if let Some(room) = &context.room { span.record("room", room.as_str()); }
    let cmd = context.cmd;
    let admission = host.maintenance.enter();
    let task = {
        let host = Arc::clone(&host);
        tokio::spawn(async move {
            let _maintenance = admission?;
            match device_intent {
                Some((endpoint, _session, intent)) if daemon.uses_linux_device_policy() => {
                    let check = Arc::new(move || daemon.authorize_linux_device(&endpoint, &command));
                    host.call_from_confined_device(intent, caller, check).await
                }
                Some((endpoint, session, intent)) => host.call_from_device(intent, endpoint, session, id, caller.capability).await,
                None if local_linux_cli => host.call_from_local_linux_cli(command, caller).await,
                None => host.call_from(command, caller).await,
            }
        }.instrument(span))
    };
    tokio::spawn(async move {
        let result = match task.await {
            Ok(result) => result,
            Err(_) => Err("the command failed unexpectedly".to_string()),
        };
        let _ = replies.send(Reply { after: host.events().last_seq(), id, cmd, result });
    });
}

fn management_grant(name: &str) -> bool {
    matches!(name, "devices_add" | "pair_approve")
}

async fn run_management_receipt(daemon: Arc<Daemon>, receipt: apex_provenance::Signed) -> Result<Value, crate::pair_commands::Refusal> {
    #[cfg(all(not(test), debug_assertions, feature = "dev-hmr"))]
    if crate::dev_hmr::enabled() {
        let _ = (&daemon, &receipt);
        return Err(crate::pair_commands::Refusal::new(
            "Protected management receipts are disabled in unprivileged Dev HMR mode.",
            "forbidden",
        ));
    }
    let admission = |why| crate::pair_commands::Refusal::new(why, "provenance");
    let folder = daemon.data.clone();
    let original = tokio::task::spawn_blocking(move || apex_provenance::io::consume(&receipt, &folder))
        .await.map_err(|_| admission("Phone grant admission failed".into()))?.map_err(admission)?;
    let result = execute_management_command(&daemon, original.command).await;
    let folder = daemon.data.clone();
    let reason = result.as_ref().err().map(|e| e.err.clone());
    let uncertain = |why| crate::pair_commands::Refusal::new(format!("The phone grant may have changed, but its protected outcome could not be recorded. Do not retry automatically: {why}"), "outcome_uncertain");
    tokio::task::spawn_blocking(move || apex_provenance::io::finish(&folder, &original.key, reason.as_deref()))
        .await.map_err(|_| uncertain("Phone grant outcome failed".into()))?.map_err(uncertain)?;
    result
}

// Called only after the original command's receipt has been consumed.
async fn execute_management_command(daemon: &Arc<Daemon>, mut command: Value) -> Result<Value, crate::pair_commands::Refusal> {
    let invalid = |why| crate::pair_commands::Refusal::new(why, "bad_request");
    if !management_grant(command["cmd"].as_str().unwrap_or("")) { return Err(invalid("Not a phone grant receipt".into())); }
    command.as_object_mut().ok_or_else(|| invalid("Invalid grant command".into()))?.remove("provenanceRequestId");
    command["id"] = json!(0);
    match read_request(&command.to_string()).map_err(invalid)? {
        (_, Request::Devices(request)) => {
            let devices = Arc::clone(&daemon.devices);
            let host = Arc::clone(&daemon.host);
            tokio::task::spawn_blocking(move || {
                if matches!(request, DevicesRequest::Add { .. }) {
                    host.with_machine_lock(|| manage(&devices, request))
                } else {
                    manage(&devices, request)
                }
            }).await
                .map_err(|_| crate::pair_commands::Refusal::new("Phone grant write failed unexpectedly", "registry"))?
                .map_err(|why| crate::pair_commands::Refusal::new(why, "registry"))
        }
        (_, Request::Pairing(request @ crate::pair_commands::PairRequest::PairApprove { .. })) => crate::pair_commands::run(Arc::clone(daemon), request).await,
        _ => Err(invalid("Not a phone grant command".into())),
    }
}

/// Managing remote devices: only from this machine (`Trust::Local`).
#[derive(schemars::JsonSchema, Debug, serde::Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum DevicesRequest {
    // The variants are named for the request and the wire command carries the
    // `devices_` prefix the CLI and the phone send.
    #[serde(rename = "devices_list")]
    List {},
    #[serde(rename = "devices_add")]
    Add { id: String, label: String, #[serde(default)] restore: bool },
    #[serde(rename = "devices_revoke")]
    Revoke { id: String },
}

/// Run a `devices_*` request given as `{ "cmd", "args" }`, as the CLI does
/// when no daemon is running.
pub fn manage_json(devices: &Devices, request: Value) -> Result<Value, String> {
    manage(devices, serde_json::from_value(request).map_err(|e| e.to_string())?)
}

fn manage(devices: &Devices, request: DevicesRequest) -> Result<Value, String> {
    let value = |v: Result<Device, String>| v.and_then(|d| serde_json::to_value(d).map_err(|e| e.to_string()));
    match request {
        DevicesRequest::List {} => serde_json::to_value(devices.list()?).map_err(|e| e.to_string()),
        DevicesRequest::Add { id, label, restore } => value(devices.add(&id, &label, restore)),
        DevicesRequest::Revoke { id } => devices.revoke(&id).map(|()| Value::Null),
    }
}

enum Request {
    Maintenance(crate::maintenance::Request),
    InputClosed,
    Voice(crate::voice::session::VoiceRequest),
    VoiceFrame(Value),
    // Boxed: `Command` carries every field of every host request, and this
    // enum is built for each frame the daemon reads. The context names the
    // command and its thread for the log lines written while it runs.
    Host(Box<Command>, CommandContext),
    Devices(DevicesRequest),
    ManagementReceipt(apex_provenance::Signed),
    Gateway(crate::gateway_cli::KeysRequest),
    GatewayAdmin(crate::gateway_admin::Request),
    Pairing(crate::pair_commands::PairRequest),
}

fn refusal(id: Value, why: impl Into<String>) -> String {
    json!({ "id": id, "err": why.into() }).to_string()
}

fn event_frame(envelope: &Envelope) -> String {
    json!({ "seq": envelope.seq, "event": envelope.event.name(), "payload": envelope.event.payload() }).to_string()
}

/// A request's id and command, or the refusal to send back.
fn read_request(text: &str) -> Result<(u64, Request), String> {
    let mut value: Value =
        serde_json::from_str(text).map_err(|e| refusal(Value::Null, format!("not JSON: {e}")))?;
    if value.get("voice").is_some() && value.get("id").is_none() {
        return Ok((0, Request::VoiceFrame(value["voice"].clone())));
    }
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| refusal(Value::Null, "every request needs a numeric id"))?;
    if let Value::Object(fields) = &mut value {
        fields.remove("id");
        fields
            .entry("args")
            .or_insert_with(|| Value::Object(Default::default()));
    }
    if value["cmd"]
        .as_str()
        .is_some_and(|c| c.starts_with("voice_server_") || c.starts_with("voice_realtime_") || c.starts_with("voice_meta_") || c.starts_with("voice_live_"))
    {
        return serde_json::from_value(value)
            .map(|r| (id, Request::Voice(r)))
            .map_err(|e| refusal(json!(id), e.to_string()));
    }
    if value["cmd"].as_str().is_some_and(|cmd| cmd.starts_with("maintenance_")) {
        return serde_json::from_value(value).map(|request| (id, Request::Maintenance(request)))
            .map_err(|error| refusal(json!(id), error.to_string()));
    }
    if value["cmd"] == "hello" {
        return Err(refusal(json!(id), "already said hello"));
    }
    if value["cmd"] == "input_closed" {
        return Ok((id, Request::InputClosed));
    }
    if value["cmd"] == "provenance_execute" {
        if let Ok(receipt) = serde_json::from_value::<apex_provenance::Signed>(value["args"]["receipt"].clone()) {
            // Unverified payload is used ONLY to route; execution verifies and
            // consumes the receipt before parsing its original command.
            if serde_json::from_str::<Value>(&receipt.payload).ok().is_some_and(|p| management_grant(p["receipt"]["command"]["cmd"].as_str().unwrap_or(""))) {
                return Ok((id, Request::ManagementReceipt(receipt)));
            }
        }
    }
    if value["cmd"]
        .as_str()
        .is_some_and(|cmd| cmd.starts_with("devices_"))
    {
        let request =
            serde_json::from_value(value).map_err(|e| refusal(json!(id), e.to_string()))?;
        return Ok((id, Request::Devices(request)));
    }
    if matches!(
        value["cmd"].as_str(),
        Some("gateway_status" | "gateway_configure" | "gateway_providers")
    ) {
        let request =
            serde_json::from_value(value).map_err(|e| refusal(json!(id), e.to_string()))?;
        return Ok((id, Request::GatewayAdmin(request)));
    }
    if value["cmd"]
        .as_str()
        .is_some_and(|cmd| cmd.starts_with("gateway_keys_"))
    {
        let request =
            serde_json::from_value(value).map_err(|e| refusal(json!(id), e.to_string()))?;
        return Ok((id, Request::Gateway(request)));
    }
    if value["cmd"]
        .as_str()
        .is_some_and(|cmd| cmd.starts_with("pair_") || cmd.starts_with("remote_"))
    {
        let request = serde_json::from_value(value).map_err(|e| {
            crate::pair_commands::Refusal::new(e.to_string(), "bad_request")
                .frame(id)
                .to_string()
        })?;
        return Ok((id, Request::Pairing(request)));
    }
    let context = CommandContext::from_frame(&value);
    let command = Command::from_json(value).map_err(|why| refusal(json!(id), why))?;
    Ok((id, Request::Host(Box::new(command), context)))
}

/// What a frame says about the command it carries, for the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandContext {
    /// The `cmd` name as sent.
    pub cmd: String,
    /// The thread it concerns (`args.id` or `args.room`), when the frame names one.
    pub room: Option<String>,
}

impl CommandContext {
    pub fn from_frame(value: &Value) -> Self {
        let args = &value["args"];
        let room = args["id"].as_str().or_else(|| args["room"].as_str()).map(str::to_string);
        CommandContext { cmd: value["cmd"].as_str().unwrap_or("?").to_string(), room }
    }
}

struct Hello {
    id: Value,
    since: Option<Since>,
    client_capability: apex_host::GeneratedUiCapability,
}

/// Where a returning client left off.
#[derive(serde::Deserialize)]
struct Since {
    boot_id: String,
    seq: u64,
}

/// Check the first frame, or say why the connection is refused.
fn read_hello(text: &str, trust: &Trust, daemon: &Daemon) -> Result<Hello, String> {
    const EXAMPLE: &str = r#"{"id":0,"cmd":"hello","args":{"protocol":1}}"#;
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let id = value.get("id").cloned().unwrap_or_default();
    if value["cmd"] != "hello" {
        return Err(refusal(id, format!("say hello first, like {EXAMPLE}")));
    }
    let args = &value["args"];
    if args["protocol"] != json!(PROTOCOL) {
        return Err(refusal(id, format!("this daemon speaks protocol {PROTOCOL}, not {}", args["protocol"])));
    }
    if *trust == Trust::Token {
        let presented = args["token"].as_str().unwrap_or_default();
        let expected = daemon.token.as_deref().unwrap_or_default();
        if expected.is_empty() || !same(presented, expected) {
            return Err(refusal(id, "wrong or missing token"));
        }
    }
    let since = serde_json::from_value(args["since"].clone()).ok();
    // Capabilities are informational, not authorization. Old, malformed,
    // unapproved-runtime and phone/browser hellos all retain comparison.
    let claimed = &args["client_capabilities"];
    let capabilities = if claimed.to_string().len() <= 1024 {
        serde_json::from_value::<apex_host::ClientCapabilities>(claimed.clone()).unwrap_or_default()
    } else { Default::default() };
    Ok(Hello { id, since, client_capability: capabilities.generated_ui_capability() })
}

/// Compare without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}


#[cfg(test)]
mod tests {
    use super::*;
    use apex_host::HostPaths;
    use tokio::io::{AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};

    include!("protocol_device_access_tests.rs");
    include!("protocol_search_tests.rs");

    struct Client {
        read: FramedRead<ReadHalf<DuplexStream>, LinesCodec>,
        write: FramedWrite<WriteHalf<DuplexStream>, LinesCodec>,
        _data: Option<TempDir>,
    }

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir() -> TempDir {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("apex-daemon-protocol-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        TempDir(dir)
    }

    fn daemon() -> (Arc<Daemon>, TempDir) {
        let data = temp_dir();
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(HostPaths { data: data.0.clone(), downloads: None }, tokio::runtime::Handle::current());
        let devices = Arc::new(Devices::open(&data.0));
        let daemon = Daemon {
            voice: crate::voice::VoiceServer::new(&data.0),
            host, host_id: "host-1".into(), boot_id: "boot-1".into(), token: Some("secret".into()), devices,
            gateway_keys: Arc::new(GatewayKeys::load(&data.0).unwrap()), gateway: Default::default(), data: data.0.clone(), linux_device_policy: Some(false), confinement: Default::default(),
            #[cfg(feature = "remote")] invites: Default::default(),
            #[cfg(feature = "remote")] remote: Default::default(),
        };
        (Arc::new(daemon), data)
    }

    fn connect(trust: Trust) -> Client {
        let (daemon, data) = daemon();
        let mut client = connect_to(&daemon, trust);
        client._data = Some(data);
        client
    }

    #[tokio::test]
    async fn design_edits_round_trip_and_preserve_an_external_change() {
        let dir = temp_dir();
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut client = connect(Trust::Local);
        let welcome = client.hello().await;
        assert!(welcome["ok"]["capabilities"].as_array().unwrap().contains(&json!("design_files_v1")));
        let args = json!({ "cwd": dir.0, "path": "A.dc.html" });
        let mut save = args.clone();
        save["expected"] = Value::Null;
        save["source"] = json!("<p>hello</p>");
        client.send(json!({ "id": 1, "cmd": "design_save", "args": save })).await;
        let saved = client.until_reply(1).await.pop().unwrap();
        assert_eq!(saved["ok"].as_str().unwrap().len(), 64);
        std::fs::write(dir.0.join("A.dc.html"), "<p>external</p>").unwrap();
        save["expected"] = saved["ok"].clone();
        save["source"] = json!("<p>local edit</p>");
        client.send(json!({ "id": 2, "cmd": "design_save", "args": save })).await;
        assert_eq!(client.until_reply(2).await.pop().unwrap()["err"], "changed-on-disk");
        client.send(json!({ "id": 3, "cmd": "design_read", "args": args })).await;
        assert_eq!(client.until_reply(3).await.pop().unwrap()["ok"], "<p>external</p>");
    }

    #[tokio::test]
    async fn maintenance_blocks_new_commands_and_only_local_connections_can_cancel() {
        let (daemon, _data) = daemon();
        let mut local = connect_to(&daemon, Trust::Local); local.hello().await;
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let now = apex_host::maintenance::now_ms();
                if daemon.host.maintenance.try_begin("lease".into(), now+60_000, now, || daemon.host.maintenance_blockers()).is_ok() { break; }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }).await.unwrap();
        local.send(json!({"id":1,"cmd":"session_save","args":{"session":{"version":1,"workspaces":[],"panes":[],"profiles":[]}}})).await;
        assert!(local.until_reply(1).await.last().unwrap()["err"].as_str().unwrap().starts_with("maintenance:"));
        assert!(daemon.host.session_load().unwrap().is_none());
        let mut token = connect_to(&daemon, Trust::Token);
        token.send(json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret"}})).await;
        assert!(token.next().await.unwrap().get("ok").is_some());
        token.send(json!({"id":2,"cmd":"maintenance_cancel","args":{"lease":"lease"}})).await;
        assert_eq!(token.until_reply(2).await.last().unwrap()["err"], "not allowed from a remote connection");
        token.send(json!({"id":3,"cmd":"maintenance_begin","args":{"nonce":"a".repeat(64)}})).await;
        assert_eq!(token.until_reply(3).await.last().unwrap()["err"], "not allowed from a remote connection");
        local.send(json!({"id":4,"cmd":"maintenance_cancel","args":{"lease":"wrong"}})).await;
        assert!(local.until_reply(4).await.last().unwrap().get("err").is_some());
        local.send(json!({"id":5,"cmd":"maintenance_cancel","args":{"lease":"lease"}})).await;
        assert_eq!(local.until_reply(5).await.last().unwrap()["ok"]["cancelled"], true);
        local.send(json!({"id":6,"cmd":"session_load"})).await;
        assert_eq!(local.until_reply(6).await.last().unwrap()["ok"], Value::Null);
    }

    #[tokio::test]
    async fn client_capabilities_never_enable_unreviewed_runtime_or_authorize_commands() {
        let (daemon, _data) = daemon();
        let claim = json!({ "generated_ui": { "protocolVersion": 1, "adapterVersion": "open-intelligent-ui-8391a94-deck-1", "securityPolicyVersion": "generated-ui-deny-all-1", "electronVersion": "44.5.1", "chromiumVersion": "152.0.7977.130" } });
        for capabilities in [Value::Null, json!({}), claim.clone(), json!({ "generated_ui": true }), json!({"generated_ui": {"verified":true}}), json!({"generated_ui":claim["generated_ui"],"unexpected":true})] {
            for trust in [Trust::Local, Trust::Token, Trust::Device("paired-desktop".into())] {
                let frame = json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret","client_capabilities":capabilities}});
                let hello = read_hello(&frame.to_string(), &trust, &daemon).unwrap();
                assert_eq!(hello.client_capability, apex_host::GeneratedUiCapability::Unsupported);
            }
        }
        // The reviewed registry tuple selects generated guidance, and it still authorizes nothing.
        let registry: Value = serde_json::from_str(include_str!("../../../shared/generated-ui-runtime.json")).unwrap();
        let build = &registry["verifiedRuntimeBuilds"][0];
        let reviewed = json!({ "generated_ui": { "protocolVersion": registry["protocolVersion"], "adapterVersion": registry["adapterVersion"], "securityPolicyVersion": registry["securityPolicyVersion"], "electronVersion": build["electronVersion"], "chromiumVersion": build["chromiumVersion"], "platform": build["platform"], "arch": build["arch"] } });
        let frame = json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret","client_capabilities":reviewed}});
        assert_eq!(read_hello(&frame.to_string(), &Trust::Token, &daemon).unwrap().client_capability, apex_host::GeneratedUiCapability::Verified);
        // A runtime on a platform whose native gates were not exercised stays comparison-only.
        let mut other_platform = reviewed.clone(); other_platform["generated_ui"]["arch"] = json!("x64");
        let frame = json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret","client_capabilities":other_platform}});
        assert_eq!(read_hello(&frame.to_string(), &Trust::Token, &daemon).unwrap().client_capability, apex_host::GeneratedUiCapability::Unsupported);
        for capabilities in [claim, reviewed] {
            let mut client = connect_to(&daemon, Trust::Token);
            client.send(json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret","client_capabilities":capabilities}})).await;
            assert!(client.next().await.unwrap().get("ok").is_some());
            client.send(json!({"id":1,"cmd":"devices_list","args":{}})).await;
            assert_eq!(client.next().await.unwrap()["err"], "not allowed from a remote connection");
        }
    }

    fn connect_to(daemon: &Arc<Daemon>, trust: Trust) -> Client {
        let daemon = Arc::clone(daemon);
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (their_read, their_write) = tokio::io::split(theirs);
        let (input, output) = lines(their_read, their_write);
        tokio::spawn(serve(daemon, trust, input, output));
        let (read, write) = tokio::io::split(ours);
        let (read, write) = lines(read, write);
        Client { read, write, _data: None }
    }

    #[test]
    fn pending_management_admission_does_not_block_other_requests() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all().max_blocking_threads(1).build().unwrap();
        runtime.block_on(async {
            let (daemon, _data) = daemon();
            let mut client = connect_to(&daemon, Trust::Local);
            client.hello().await;
            // Hold the blocking executor so receipt consumption remains pending,
            // without installing or replacing the real protected broker.
            let (release, held) = std::sync::mpsc::channel();
            let (started, ready) = tokio::sync::oneshot::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started.send(()).unwrap();
                let _ = held.recv();
            });
            ready.await.unwrap();
            let receipt = apex_provenance::Signed {
                payload: json!({"receipt":{"command":{"cmd":"devices_add","args":{}}}}).to_string(),
                signature: "forged".into(),
            };
            client.send(json!({"id":1,"cmd":"provenance_execute","args":{"receipt":receipt}})).await;
            client.send(json!({"id":2,"cmd":"session_load","args":{}})).await;
            let reply = tokio::time::timeout(Duration::from_secs(2), client.next()).await;
            // Release before asserting so failure cannot strand runtime shutdown.
            release.send(()).unwrap();
            blocker.await.unwrap();
            let reply = reply.expect("receipt admission blocked the connection loop").unwrap();
            assert_eq!(reply["id"], 2);
            assert!(reply.get("ok").is_some(), "{reply}");
            let refused = client.next().await.unwrap();
            assert_eq!(refused["id"], 1);
            assert!(refused.get("err").is_some(), "a forged receipt was accepted: {refused}");
        });
    }

    #[cfg(feature = "remote")]
    #[tokio::test]
    async fn management_pairing_refusals_preserve_reason_for_the_pairing_sheet() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
        use crate::pairing::invites::{HostInfo, LIFETIME_MS};
        let (daemon, _data) = daemon();
        let now = crate::devices::now_ms();
        let host = HostInfo { host: [1; 32], name: "Mac".into(), relay: "".into(), addrs: vec![] };
        let expired = daemon.invites.start(host.clone(), now);
        assert!(daemon.invites.secret(&expired.inv, now + LIFETIME_MS).is_err());
        let cancelled = daemon.invites.start(host, now);
        daemon.invites.cancel(&cancelled.inv).unwrap();
        for (invitation, expected) in [
            ("invalid".into(), "bad_request"), ("AAAAAAAAAAAAAAAAAAAAAA".into(), "unknown"),
            (B64.encode(expired.inv), "expired"), (B64.encode(cancelled.inv), "cancelled"),
        ] {
            let result = execute_management_command(&daemon, json!({
                "cmd":"pair_approve", "args":{"invitation":invitation,"claim_id":"AAAAAAAAAAAAAAAAAAAAAA"}
            })).await.unwrap_err().frame(7);
            assert_eq!(result["id"], 7);
            assert_eq!(result["reason"], expected, "{result}");
            assert!(result["err"].is_string());
        }
    }

    impl Client {
        async fn send(&mut self, frame: Value) {
            self.write.send(frame.to_string()).await.unwrap();
        }

        /// The next frame, or `None` when the daemon closed the connection.
        async fn next(&mut self) -> Option<Value> {
            let line = tokio::time::timeout(Duration::from_secs(20), self.read.next()).await.expect("a frame in time")?;
            Some(serde_json::from_str(&line.ok()?).unwrap())
        }

        async fn hello(&mut self) -> Value {
            self.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await;
            self.next().await.unwrap()
        }

        /// Frames up to and including the reply to `id`.
        async fn until_reply(&mut self, id: u64) -> Vec<Value> {
            let mut frames = Vec::new();
            loop {
                let frame = self.next().await.expect("the reply before the connection closed");
                let done = frame["id"] == json!(id);
                frames.push(frame);
                if done {
                    return frames;
                }
            }
        }
    }

    /// Linux: the local window may save layout without a receipt, but not a
    /// session that changes agent profiles, and not settings.
    #[tokio::test(flavor = "multi_thread")]
    async fn linux_local_layout_saves_pass_and_profile_changes_still_need_a_device() {
        let (daemon, _data) = daemon();
        let mut daemon = Arc::try_unwrap(daemon).ok().unwrap();
        daemon.linux_device_policy = Some(true);
        let daemon = Arc::new(daemon);
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        let full = json!([{"id":"worker","display_name":"Worker","persona":"","access":"full","backend":{"kind":"scripted","lines":[]}}]);
        let replies = |frames: Vec<Value>| frames.into_iter().last().unwrap();
        // The plain save is still refused at the gate, whatever it carries.
        local.send(json!({"id":1,"cmd":"session_save","args":{"session":{"version":1,"section":"threads"}}})).await;
        assert!(replies(local.until_reply(1).await)["err"].as_str().unwrap().contains("paired device"));
        local.send(json!({"id":2,"cmd":"settings_save","args":{"settings":{"version":1}}})).await;
        assert!(replies(local.until_reply(2).await)["err"].as_str().unwrap().contains("paired device"));
        // Adding a workspace is a layout save.
        local.send(json!({"id":3,"cmd":"session_save_layout","args":{"session":{"version":1,"workspaces":[{"id":"w","name":"w","path":"/tmp"}]}}})).await;
        assert!(replies(local.until_reply(3).await).get("ok").is_some());
        // A profile change through it is refused by the store and not written.
        local.send(json!({"id":4,"cmd":"session_save_layout","args":{"session":{"version":1,"profiles":full}}})).await;
        assert_eq!(replies(local.until_reply(4).await)["err"], apex_host::LAYOUT_SAVE_CHANGES_PROFILES);
        local.send(json!({"id":5,"cmd":"session_load"})).await;
        let saved = replies(local.until_reply(5).await);
        assert_eq!(saved["ok"]["workspaces"][0]["id"], "w");
        assert!(saved["ok"].get("profiles").is_none_or(|p| p.as_array().is_some_and(|p| p.is_empty())), "{saved}");
    }

    /// Linux: a same-user local peer reaches the terminal surface only after the
    /// recorded jail probe passed; a token connection never does.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn linux_local_cli_surface_follows_the_recorded_jail_probe() {
        use apex_adapters::linux_jail::{self, JailState};
        let _lock = linux_jail::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (daemon, _data) = daemon();
        let mut daemon = Arc::try_unwrap(daemon).ok().unwrap();
        daemon.linux_device_policy = Some(true);
        let daemon = Arc::new(daemon);
        let ask = |trust: Trust, cmd: Value| { let daemon = Arc::clone(&daemon); async move {
            let mut client = connect_to(&daemon, trust);
            client.send(json!({"id":0,"cmd":"hello","args":{"protocol":1,"token":"secret"}})).await;
            assert!(client.next().await.unwrap().get("ok").is_some());
            client.send(cmd).await;
            client.next().await.unwrap()
        }};
        let plan = json!({"id":1,"cmd":"room_set_plan","args":{"id":"missing","on":true}});
        let raise = json!({"id":1,"cmd":"room_update_participant","args":{"id":"missing","participant":{"id":"a","display_name":"A","backend":{"kind":"agent","tool":"codex"},"access":"full"}}});
        linux_jail::set_state_for_test(None);
        assert!(ask(Trust::Local, plan.clone()).await["err"].as_str().unwrap().contains("hasn't finished its startup check"));
        linux_jail::record_probe_state(JailState::Fails("no bubblewrap".into()));
        for cmd in [plan.clone(), raise.clone()] {
            assert!(ask(Trust::Local, cmd).await["err"].as_str().unwrap().contains("failed its startup check: no bubblewrap"));
        }
        linux_jail::record_probe_state(JailState::Works);
        // Admitted: the host itself answers (no such room), not the gate.
        for cmd in [plan.clone(), raise.clone()] {
            let err = ask(Trust::Local, cmd).await["err"].as_str().unwrap_or_default().to_string();
            assert!(!err.contains("startup check") && !err.contains("paired device") && !err.contains("receipt"), "{err}");
        }
        // Device grants stay outside the surface, and token peers can't raise.
        assert!(ask(Trust::Token, raise).await["err"].as_str().unwrap().contains("paired device"));
        linux_jail::set_state_for_test(None);
    }

    /// What a welcome lists; phone voice calls only where this daemon can run the helper.
    fn hello_capabilities() -> Value {
        let mut caps = json!(super::CAPABILITIES);
        if crate::voice::platform_support().is_ok() {
            caps.as_array_mut().unwrap().push(json!("voice_server_v1"));
        }
        if cfg!(target_os = "linux") { caps.as_array_mut().unwrap().push(json!("maintenance_v1")); }
        caps
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hello_names_the_host_and_this_boot() {
        let mut client = connect(Trust::Local);
        let reply = client.hello().await;
        let mut expected = json!({ "id": 0, "ok": { "host_id": "host-1", "boot_id": "boot-1", "protocol": 1, "max_frame_bytes": MAX_FRAME, "last_seq": 0, "resumed": false, "version": env!("CARGO_PKG_VERSION"), "capabilities": hello_capabilities(), "build_commit": crate::build_info::commit(), "build_dirty": crate::build_info::dirty() } });
        if let Some(identity) = linux_nightly_build_identity() {
            expected["ok"]["build_identity"] = identity;
        }
        assert_eq!(reply, expected);
    }

    /// The fields a client reads from a welcome; the build ones may be missing from an older daemon.
    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct WelcomeOk {
        host_id: String,
        protocol: u64,
        #[serde(default)]
        version: Option<String>,
        #[serde(default)]
        build_commit: String,
        #[serde(default)]
        build_dirty: bool,
    }

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Welcome {
        ok: WelcomeOk,
    }

    #[test]
    fn a_welcome_carries_its_build_and_an_older_one_still_parses() {
        let current = json!({ "id": 0, "ok": { "host_id": "host-1", "boot_id": "boot-1", "protocol": 1, "last_seq": 0, "resumed": false, "version": "0.5.1", "build_commit": "0754cb82d102", "build_dirty": true, "capabilities": [] } });
        let parsed: Welcome = serde_json::from_value(current.clone()).unwrap();
        assert_eq!(parsed.ok, WelcomeOk { host_id: "host-1".into(), protocol: 1, version: Some("0.5.1".into()), build_commit: "0754cb82d102".into(), build_dirty: true });

        let older = json!({ "id": 0, "ok": { "host_id": "host-1", "boot_id": "boot-1", "protocol": 1, "last_seq": 0, "resumed": false, "version": "0.5.1", "capabilities": [] } });
        let parsed: Welcome = serde_json::from_value(older).unwrap();
        assert_eq!(parsed.ok, WelcomeOk { host_id: "host-1".into(), protocol: 1, version: Some("0.5.1".into()), build_commit: String::new(), build_dirty: false });
    }

    async fn save_sessions(client: &mut Client, versions: std::ops::RangeInclusive<u64>) {
        for n in versions {
            client.send(json!({ "id": n, "cmd": "session_save", "args": { "session": { "version": n } } })).await;
            client.until_reply(n).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_that_comes_back_gets_exactly_the_events_it_missed() {
        let (daemon, _data) = daemon();
        let mut first = connect_to(&daemon, Trust::Local);
        first.hello().await;
        save_sessions(&mut first, 1..=3).await;

        let mut back = connect_to(&daemon, Trust::Local);
        back.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "since": { "boot_id": "boot-1", "seq": 1 } } })).await;
        let mut expected = json!({ "host_id": "host-1", "boot_id": "boot-1", "protocol": 1, "max_frame_bytes": MAX_FRAME, "last_seq": 3, "resumed": true, "version": env!("CARGO_PKG_VERSION"), "capabilities": hello_capabilities(), "build_commit": crate::build_info::commit(), "build_dirty": crate::build_info::dirty() });
        if let Some(identity) = linux_nightly_build_identity() {
            expected["build_identity"] = identity;
        }
        assert_eq!(back.next().await.unwrap()["ok"], expected);
        assert_eq!(back.next().await.unwrap(), json!({ "seq": 2, "event": "session-changed", "payload": { "version": 2 } }));
        assert_eq!(back.next().await.unwrap(), json!({ "seq": 3, "event": "session-changed", "payload": { "version": 3 } }));
        // Then live events, with nothing doubled.
        save_sessions(&mut first, 4..=4).await;
        assert_eq!(back.next().await.unwrap()["seq"], 4);
    }

    /// Resuming at the latest event while others keep coming: the client
    /// must see every event after the one it named. Events come about every
    /// 50 µs, so the replay is often empty and one can land just as the
    /// session sets up.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn resuming_at_the_latest_event_misses_nothing_that_follows() {
        let (daemon, _data) = daemon();
        let emitting = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let emitter = {
            let (daemon, emitting) = (Arc::clone(&daemon), Arc::clone(&emitting));
            std::thread::spawn(move || {
                while emitting.load(std::sync::atomic::Ordering::SeqCst) {
                    daemon.host.events().emit(apex_host::events::HostEvent::PtyData { id: "p".into(), data: "x".into(), cursor: 1 });
                    let pause = std::time::Instant::now();
                    while pause.elapsed() < Duration::from_micros(50) {
                        std::hint::spin_loop();
                    }
                }
            })
        };
        let mut skipped = Vec::new();
        for _ in 0..3000 {
            let mut back = connect_to(&daemon, Trust::Local);
            let at = daemon.host.events().last_seq();
            back.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "since": { "boot_id": "boot-1", "seq": at } } })).await;
            assert_eq!(back.next().await.unwrap()["ok"]["resumed"], true);
            let first = back.next().await.unwrap()["seq"].as_u64().unwrap();
            if first != at + 1 {
                skipped.push(at + 1);
            }
        }
        emitting.store(false, std::sync::atomic::Ordering::SeqCst);
        emitter.join().unwrap();
        assert!(skipped.is_empty(), "events skipped right after resuming: {skipped:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_seq_from_another_boot_is_never_resumed() {
        let (daemon, _data) = daemon();
        let mut first = connect_to(&daemon, Trust::Local);
        first.hello().await;
        save_sessions(&mut first, 1..=3).await;

        // seq 1 is in range for this boot, but it was counted by another one.
        let mut back = connect_to(&daemon, Trust::Local);
        back.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "since": { "boot_id": "boot-0", "seq": 1 } } })).await;
        assert_eq!(back.next().await.unwrap()["ok"]["resumed"], false);
        save_sessions(&mut first, 4..=4).await;
        assert_eq!(back.next().await.unwrap()["seq"], 4, "no replay, only live events");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_seq_that_fell_out_of_the_buffer_is_not_resumed() {
        let (daemon, _data) = daemon();
        for n in 0..=apex_host::events::REPLAY_EVENTS {
            daemon.host.events().emit(apex_host::events::HostEvent::PtyData { id: "p".into(), data: n.to_string(), cursor: n as u64 });
        }
        let mut back = connect_to(&daemon, Trust::Local);
        back.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "since": { "boot_id": "boot-1", "seq": 0 } } })).await;
        let ok = back.next().await.unwrap()["ok"].clone();
        assert_eq!((ok["resumed"].clone(), ok["last_seq"].clone()), (json!(false), json!(apex_host::events::REPLAY_EVENTS + 1)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_too_far_behind_is_told_to_resync_and_closed() {
        let (daemon, _data) = daemon();
        let mut slow = connect_to(&daemon, Trust::Local);
        slow.hello().await;
        // The client reads nothing while far more events than a subscriber
        // may fall behind are sent.
        for n in 0..apex_host::events::BUS_CAPACITY * 2 {
            daemon.host.events().emit(apex_host::events::HostEvent::PtyData { id: "p".into(), data: n.to_string(), cursor: n as u64 });
        }
        let mut last = Value::Null;
        while let Some(frame) = slow.next().await {
            last = frame;
        }
        assert!(last["err"].as_str().unwrap_or_default().starts_with("resync"), "{last}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn anything_before_hello_is_refused_and_closes_the_connection() {
        let mut client = connect(Trust::Local);
        client.send(json!({ "id": 4, "cmd": "data_folder" })).await;
        let reply = client.next().await.unwrap();
        assert_eq!(reply["id"], 4);
        assert!(reply["err"].as_str().unwrap().contains("hello"));
        assert_eq!(client.next().await, None);
    }

    /// A WebSocket client has to prove itself before it may hold a connection.
    #[tokio::test(start_paused = true)]
    async fn a_token_connection_that_never_says_hello_is_closed() {
        let mut client = connect(Trust::Token);
        let start = tokio::time::Instant::now();
        assert_eq!(client.next().await, None);
        assert_eq!(start.elapsed(), HELLO_WAIT);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn another_protocol_version_is_refused() {
        let mut client = connect(Trust::Local);
        client.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 2 } })).await;
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("protocol 1"));
        assert_eq!(client.next().await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_token_connection_needs_the_right_token() {
        let mut client = connect(Trust::Token);
        client.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await;
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("token"));
        assert_eq!(client.next().await, None);

        let mut client = connect(Trust::Token);
        client.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "wrong" } })).await;
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("token"));
        assert_eq!(client.next().await, None);

        let mut client = connect(Trust::Token);
        client.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        assert_eq!(client.next().await.unwrap()["ok"]["protocol"], 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn commands_are_answered_by_id() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "session_load" })).await;
        assert_eq!(client.next().await, Some(json!({ "id": 1, "ok": null })));
        client.send(json!({ "id": 2, "cmd": "room_post", "args": { "id": "nope", "text": "hi" } })).await;
        assert_eq!(client.next().await, Some(json!({ "id": 2, "err": "no group chat with id nope" })));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_command_does_not_hold_up_a_quick_one() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "mod_process_run", "args": { "argv": ["sleep", "1"] } })).await;
        client.send(json!({ "id": 2, "cmd": "session_load" })).await;
        assert_eq!(client.next().await.unwrap()["id"], 2);
        assert_eq!(client.next().await.unwrap()["id"], 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mistakes_are_answered_without_closing_the_connection() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "rm_rf" })).await;
        let reply = client.next().await.unwrap();
        assert_eq!(reply["id"], 1);
        assert!(reply["err"].as_str().unwrap().contains("unknown variant"));
        client.write.send("this is not json".to_string()).await.unwrap();
        let reply = client.next().await.unwrap();
        assert_eq!(reply["id"], Value::Null);
        assert!(reply["err"].as_str().unwrap().contains("JSON"));
        client.send(json!({ "cmd": "session_load" })).await;
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("id"));
        client.send(json!({ "id": 2, "cmd": "hello", "args": { "protocol": 1 } })).await;
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("hello"));
        client.send(json!({ "id": 3, "cmd": "session_load" })).await;
        assert_eq!(client.next().await, Some(json!({ "id": 3, "ok": null })));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_oversized_frame_closes_the_connection() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        let huge = format!("{{\"id\":1,\"cmd\":\"session_load\",\"pad\":\"{}\"}}", "x".repeat(MAX_FRAME));
        let _ = client.write.send(huge).await;
        loop {
            match client.next().await {
                None => break,
                Some(frame) => assert!(frame["err"].as_str().unwrap_or_default().contains("too long"), "{frame}"),
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_commands_events_arrive_before_its_reply() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        // The event and the reply travel different paths; repeat so a race shows.
        for n in 1..=20u64 {
            client.send(json!({ "id": n, "cmd": "session_save", "args": { "session": { "version": n } } })).await;
            let frames = client.until_reply(n).await;
            assert_eq!(frames, vec![
                json!({ "seq": n, "event": "session-changed", "payload": { "version": n } }),
                json!({ "id": n, "ok": null }),
            ]);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn replies_already_under_way_still_arrive_after_the_client_stops_sending() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "mod_process_run", "args": { "argv": ["sleep", "1"] } })).await;
        client.write.get_mut().shutdown().await.unwrap();
        assert_eq!(client.next().await.unwrap()["id"], 1);
        assert_eq!(client.next().await, None);
    }

    // A named pipe has no write-half EOF: the local relay must be able to
    // drain outstanding answers while keeping its read handle open.
    #[tokio::test]
    async fn local_input_closed_drains_replies_and_ignores_later_requests() {
        let mut client = connect(Trust::Local);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "session_load", "args": {} })).await;
        client.send(json!({ "id": 2, "cmd": "input_closed" })).await;
        client.send(json!({ "id": 3, "cmd": "session_load", "args": {} })).await;
        assert_eq!(client.next().await.unwrap()["id"], 1);
        assert_eq!(client.next().await, None);
    }

    #[tokio::test]
    async fn remote_local_only_commands_are_refused_without_ending_the_session() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let mut token = connect_to(&daemon, Trust::Token);
        token.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        token.next().await.unwrap();
        let (mut device, _session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        for client in [&mut token, &mut device] {
            client.send(json!({ "id": 1, "cmd": "input_closed" })).await;
            assert_eq!(client.next().await.unwrap(), json!({ "id": 1, "err": "not allowed from a remote connection" }));
            client.send(json!({ "id": 2, "cmd": "session_load", "args": {} })).await;
            assert_eq!(client.next().await.unwrap()["id"], 2);
            client.send(json!({ "id": 3, "cmd": "print_turn", "args": { "prompt": "hello" } })).await;
            assert_eq!(client.until_reply(3).await.last().unwrap()["err"], "Print mode requires a local terminal connection.");
        }
    }

    // ---- Remote devices ----

    use crate::devices::tests::id;
    use apex_host::events::HostEvent;

    fn add(daemon: &Daemon, n: u8) -> String {
        daemon.devices.add(&id(n), "Phone", false).unwrap();
        id(n)
    }

    /// A device's connection, with the session's task to see how it ended.
    fn connect_device(daemon: &Arc<Daemon>, device: &str, buffer: usize) -> (Client, tokio::task::JoinHandle<Ended>) {
        let (ours, theirs) = tokio::io::duplex(buffer);
        let (their_read, their_write) = tokio::io::split(theirs);
        let (input, output) = lines_up_to(their_read, their_write, DEVICE_MAX_FRAME);
        let session = tokio::spawn(serve(Arc::clone(daemon), Trust::Device(device.to_string()), input, output));
        let (read, write) = tokio::io::split(ours);
        let (read, write) = lines(read, write);
        (Client { read, write, _data: None }, session)
    }

    fn room(name: &str, n: u64) -> HostEvent {
        HostEvent::Room { room: name.into(), event: apex_core::RoomEvent::TurnStarted { id: apex_core::ParticipantId::new(format!("b{n}")) }, recovery_seq: None }
    }

    fn pty(data: &str) -> HostEvent {
        HostEvent::PtyData { id: "p".into(), data: data.into(), cursor: 0 }
    }

    /// Every frame that arrives within `wait`, until the connection closes.
    async fn frames_for(client: &mut Client, wait: Duration) -> Vec<Value> {
        let mut frames = Vec::new();
        let deadline = tokio::time::Instant::now() + wait;
        while let Ok(Some(Ok(line))) = tokio::time::timeout_at(deadline, client.read.next()).await {
            frames.push(serde_json::from_str(&line).unwrap());
        }
        frames
    }

    async fn ended_within(session: tokio::task::JoinHandle<Ended>, wait: Duration) -> Ended {
        tokio::time::timeout(wait, session).await.expect("the session ended in time").unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn connected_device_cannot_spawn_a_terminal_after_trust_reset() {
        // trust-host takes the data lock; a sibling test's fork can hold it until exec.
        if crate::trust_host::tests::isolated_process() { return; }
        for reset in ["epoch", "pending", "missing", "corrupt"] {
            let (mut daemon, _data) = daemon();
            Arc::get_mut(&mut daemon).unwrap().linux_device_policy = Some(true);
            daemon.confinement.set(Ok(())).unwrap();
            crate::trust_host::run_no_reboot(&daemon.data, true).unwrap();
            let phone = add(&daemon, 1);
            let (mut client, session) = connect_device(&daemon, &phone, 1 << 16);
            client.hello().await;
            match reset {
                "epoch" => { crate::trust_host::run_no_reboot(&daemon.data, true).unwrap(); }
                "pending" => {
                    let pending = json!({"trusted":false,"epoch":"","boot_id":"old"});
                    std::fs::write(daemon.data.join(crate::trust_host::FILE), pending.to_string()).unwrap();
                }
                "missing" => { std::fs::remove_file(daemon.data.join(crate::trust_host::FILE)).unwrap(); }
                _ => { std::fs::write(daemon.data.join(crate::trust_host::FILE), "broken").unwrap(); }
            }
            let _ = client.write.send(json!({"id":1,"cmd":"pty_spawn","args":{"id":"reset-terminal","cols":80,"rows":24}}).to_string()).await;
            let frames = frames_for(&mut client, Duration::from_millis(200)).await;
            daemon.host.shutdown();
            assert!(!frames.iter().any(|frame| frame["id"] == 1 && frame.get("ok").is_some()), "{reset}: stale device executed pty_spawn: {frames:?}");
            assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked, "{reset}");
            let mut local = connect_to(&daemon, Trust::Local);
            local.hello().await;
            local.send(json!({"id":2,"cmd":"pty_list","args":{}})).await;
            let reply = local.until_reply(2).await.pop().unwrap();
            assert!(!reply["ok"].as_array().unwrap().iter().any(|pty| pty["id"] == "reset-terminal"), "stale command must never create even a stopped PTY: {reply}");
        }
    }

    /// Gateway keys are the crown jewels: a paired phone or the WebSocket may
    /// never list, issue, or revoke one, whatever its tier.
    #[tokio::test(flavor = "multi_thread")]
    async fn gateway_keys_are_issued_only_from_this_machine() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let issue_frame = json!({ "id": 1, "cmd": "gateway_keys_issue", "args": { "label": "friend" } });

        let mut token = connect_to(&daemon, Trust::Token);
        token.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        token.next().await.unwrap();
        let (mut device, _session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        for client in [&mut token, &mut device] {
            for frame in [json!({ "id": 1, "cmd": "gateway_providers" }), json!({ "id": 1, "cmd": "gateway_status" }), json!({ "id": 1, "cmd": "gateway_configure", "args": { "enabled": true, "bind": "127.0.0.1", "port": 8787 } }), issue_frame.clone(), json!({ "id": 1, "cmd": "gateway_keys_list" }), json!({ "id": 1, "cmd": "gateway_keys_revoke", "args": { "id": "k1" } })] {
                client.send(frame).await;
                assert_eq!(client.next().await.unwrap(), json!({ "id": 1, "err": "not allowed from a remote connection" }));
            }
        }
        assert!(daemon.gateway_keys.list().is_empty(), "a refused request must not have issued anything");

        // The local socket issues against the very store the HTTP listener uses.
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 10, "cmd": "gateway_status" })).await;
        assert_eq!(local.next().await.unwrap()["ok"]["enabled"], false);
        local.send(json!({ "id": 11, "cmd": "gateway_configure", "args": { "enabled": false, "bind": "127.0.0.1", "port": 8787 } })).await;
        assert_eq!(local.next().await.unwrap()["ok"]["port"], 8787);
        local.send(issue_frame).await;
        let ok = local.next().await.unwrap();
        let token_plain = ok["ok"]["token"].as_str().expect("issue returns the raw token once").to_string();
        assert!(token_plain.starts_with(crate::gateway_keys::TOKEN_PREFIX));
        // Same `Arc`: authenticating here proves the HTTP side would see it too.
        assert!(daemon.gateway_keys.authenticate(&token_plain).is_ok());

        let key_id = ok["ok"]["key"]["id"].as_str().unwrap().to_string();
        local.send(json!({ "id": 2, "cmd": "gateway_keys_list" })).await;
        let list = local.next().await.unwrap();
        assert_eq!(list["ok"]["keys"].as_array().unwrap().len(), 1);
        assert!(list["ok"]["keys"][0].get("token_sha256").is_none());

        local.send(json!({ "id": 3, "cmd": "gateway_keys_revoke", "args": { "id": key_id } })).await;
        assert_eq!(local.next().await.unwrap()["ok"]["revoked"], true);
        assert!(matches!(daemon.gateway_keys.authenticate(&token_plain), Err(crate::gateway_keys::AuthError::Revoked)));
    }

    /// Test 2.
    #[tokio::test(flavor = "multi_thread")]
    async fn devices_are_managed_only_from_this_machine() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let add_frame = json!({ "id": 1, "cmd": "devices_add", "args": { "id": id(2), "label": "Tablet" } });

        let mut token = connect_to(&daemon, Trust::Token);
        token.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        token.next().await.unwrap();
        let (mut device, _session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        for client in [&mut token, &mut device] {
            for frame in [add_frame.clone(), json!({ "id": 1, "cmd": "devices_list" }), json!({ "id": 1, "cmd": "devices_revoke", "args": { "id": phone } })] {
                client.send(frame).await;
                assert_eq!(client.next().await.unwrap(), json!({ "id": 1, "err": "not allowed from a remote connection" }));
            }
        }
        assert_eq!(daemon.devices.list().unwrap().devices.len(), 1);

        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        local.send(add_frame).await;
        assert_eq!(local.next().await.unwrap()["ok"]["label"], "Tablet");
        local.send(json!({ "id": 3, "cmd": "devices_revoke", "args": { "id": id(2) } })).await;
        assert_eq!(local.next().await.unwrap(), json!({ "id": 3, "ok": null }));
        local.send(json!({ "id": 4, "cmd": "devices_list" })).await;
        let list = local.next().await.unwrap();
        assert_eq!(list["ok"]["revoked"][0]["endpointId"], id(2));
    }

    #[test]
    fn removed_device_commands_are_unknown() {
        let data = crate::devices::tests::folder();
        let devices = Devices::open(&data.0);
        for cmd in ["devices_set_tier", "devices_set_threads"] {
            assert!(manage_json(&devices, json!({ "cmd": cmd, "args": { "id": id(1), "tier": "full", "threads": "all" } })).is_err());
        }
    }

    /// Test 3.
    #[tokio::test(flavor = "multi_thread")]
    async fn unknown_and_revoked_devices_are_refused_before_any_frame() {
        let (daemon, _data) = daemon();
        let (mut stranger, session) = connect_device(&daemon, &id(9), 1 << 16);
        assert!(stranger.next().await.unwrap()["err"].as_str().unwrap().contains("isn't paired"));
        assert_eq!(stranger.next().await, None);
        assert_eq!(session.await.unwrap(), Ended::Refused);

        let phone = add(&daemon, 1);
        daemon.devices.revoke(&phone).unwrap();
        let (mut revoked, session) = connect_device(&daemon, &phone, 1 << 16);
        assert!(revoked.next().await.unwrap()["err"].as_str().unwrap().contains("isn't paired"));
        assert_eq!(session.await.unwrap(), Ended::Refused);
    }

    /// Test 4: a connected device, and one that never says hello.
    #[tokio::test(flavor = "multi_thread")]
    async fn revoking_a_device_closes_its_session_at_once() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let (mut client, session) = connect_device(&daemon, &phone, 1 << 16);
        client.hello().await;
        daemon.host.events().emit(pty("before"));
        assert_eq!(client.next().await.unwrap()["payload"]["data"], "before");
        daemon.devices.revoke(&phone).unwrap();
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
        daemon.host.events().emit(pty("after"));
        assert_eq!(frames_for(&mut client, Duration::from_millis(200)).await, Vec::<Value>::new());

        let tablet = add(&daemon, 2);
        let (_silent, session) = connect_device(&daemon, &tablet, 1 << 16);
        tokio::time::sleep(Duration::from_millis(50)).await;
        daemon.devices.revoke(&tablet).unwrap();
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
    }

    /// Test 4(b): the daemon's write is blocked on a client that stopped reading.
    #[tokio::test(flavor = "multi_thread")]
    async fn revoking_a_device_that_stopped_reading_still_closes_it() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let (mut client, session) = connect_device(&daemon, &phone, 256);
        client.hello().await;
        // Far more than the 256-byte pipe holds; nothing reads it.
        for n in 0..200 {
            daemon.host.events().emit(pty(&format!("{n:0>64}")));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!session.is_finished(), "the session is stuck writing");
        daemon.devices.revoke(&phone).unwrap();
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
    }

    /// Test 4f: the revoke is lost to a lagged receiver; the registry still ends it.
    /// One thread, so nothing runs the session while the revokes pile up.
    #[tokio::test]
    async fn a_revoke_missed_by_a_lagged_receiver_still_closes_the_session() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        for n in 10..(10 + crate::devices::REVOKE_CAPACITY as u8 + 4) {
            add(&daemon, n);
        }
        let (mut client, session) = connect_device(&daemon, &phone, 1 << 16);
        client.hello().await;
        daemon.devices.revoke(&phone).unwrap();
        // Push the revoke of `phone` out of the channel before the session reads it.
        for n in 10..(10 + crate::devices::REVOKE_CAPACITY as u8 + 4) {
            daemon.devices.revoke(&id(n)).unwrap();
        }
        // Nothing else happens on the connection: only the lag can end it.
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
        let _ = client.write.send(json!({ "id": 1, "cmd": "session_load" }).to_string()).await;
        assert_eq!(frames_for(&mut client, Duration::from_millis(200)).await, Vec::<Value>::new(), "no reply after the revoke");
    }

    /// Test 4f: revoked after the connect check, before `hello`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_revoke_between_connecting_and_hello_closes_the_session() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let (mut client, session) = connect_device(&daemon, &phone, 1 << 16);
        tokio::time::sleep(Duration::from_millis(50)).await;
        daemon.devices.revoke(&phone).unwrap();
        let _ = client.write.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } }).to_string()).await;
        let _ = client.write.send(json!({ "id": 1, "cmd": "session_load" }).to_string()).await;
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
        let frames = frames_for(&mut client, Duration::from_millis(200)).await;
        assert!(frames.iter().all(|f| f["id"] != 1), "{frames:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_formerly_limited_read_only_device_posts_anywhere_and_lists_terminals() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        let session = json!({ "version": 1, "workspaces": [{ "id": "w1" }, { "id": "w2" }], "panes": [
            { "id": "a", "kind": "chat", "workspaceId": "w1" }, { "id": "b", "kind": "chat", "workspaceId": "w2" } ] });
        local.send(json!({ "id": 1, "cmd": "session_save", "args": { "session": session } })).await;
        local.until_reply(1).await;
        local.send(json!({ "id": 2, "cmd": "room_create", "args": { "id": "b", "participants": [], "options": { "policy": "mention", "max_bot_hops": 0 } } })).await;
        assert!(local.until_reply(2).await.last().unwrap().get("ok").is_some());

        let (mut client, _session) = connect_device(&daemon, &phone, 1 << 16);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "room_post", "args": { "id": "b", "text": "hi" } })).await;
        assert!(client.until_reply(1).await.last().unwrap().get("ok").is_some());
        client.send(json!({ "id": 2, "cmd": "pty_list" })).await;
        assert!(client.until_reply(2).await.last().unwrap()["ok"].is_array());
        client.send(json!({ "id": 3, "cmd": "session_load" })).await;
        let loaded = client.until_reply(3).await.pop().unwrap();
        let panes: Vec<&str> = loaded["ok"]["panes"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(panes, vec!["a", "b"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_reply_under_way_is_dropped_when_the_device_is_revoked() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let guard = Some(Guard {
            linux_trust_data: daemon.uses_linux_device_policy().then(|| daemon.data.clone()),
            devices: Arc::clone(&daemon.devices),
            id: phone.clone(),
            revokes: daemon.devices.subscribe(),
        });
        let reply = Reply { after: 0, id: 7, cmd: "git_status".into(), result: Ok(json!({ "secret": true })) };
        daemon.devices.revoke(&phone).unwrap();
        assert!(matches!(reply_frame(&guard, reply), Err(Stop::Revoked)));

        // Also check over a live session while a reply is in flight.
        let phone2 = add(&daemon, 2);
        let (mut client, session) = connect_device(&daemon, &phone2, 1 << 16);
        client.hello().await;
        client.send(json!({ "id": 1, "cmd": "agents_detect" })).await;
        daemon.devices.revoke(&phone2).unwrap();
        assert_eq!(ended_within(session, Duration::from_secs(1)).await, Ended::Revoked);
        let frames = frames_for(&mut client, Duration::from_millis(200)).await;
        assert!(frames.iter().all(|f| f.get("ok").is_none()), "no ok frame after revoke: {frames:?}");
    }

    /// Test 5: a revoke survives a restart of the daemon.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_revoked_device_stays_out_after_a_restart() {
        let (daemon, data) = daemon();
        let phone = add(&daemon, 1);
        add(&daemon, 2);
        daemon.devices.revoke(&phone).unwrap();
        let restarted = Arc::new(Daemon {
            voice: crate::voice::VoiceServer::new(&data.0),
            host: apex_host::test_support::isolated_host_assuming_verified_ui(HostPaths { data: data.0.clone(), downloads: None }, tokio::runtime::Handle::current()),
            host_id: "host-1".into(), boot_id: "boot-2".into(), token: None, devices: Arc::new(Devices::open(&data.0)),
            gateway_keys: Arc::new(GatewayKeys::load(&data.0).unwrap()), gateway: Default::default(), data: data.0.clone(), linux_device_policy: Some(false), confinement: Default::default(),
            #[cfg(feature = "remote")]
            invites: Default::default(),
            #[cfg(feature = "remote")]
            remote: Default::default(),
        });
        let (mut client, session) = connect_device(&restarted, &phone, 1 << 16);
        assert!(client.next().await.unwrap()["err"].as_str().unwrap().contains("isn't paired"));
        assert_eq!(session.await.unwrap(), Ended::Refused);
        assert!(restarted.devices.get(&id(2)).is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_never_gets_quit_requests_or_local_only_commands() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let (mut client, _session) = connect_device(&daemon, &phone, 1 << 16);
        client.hello().await;
        daemon.host.events().emit(HostEvent::QuitRequested(7));
        daemon.host.events().emit(room("a", 1));
        assert_eq!(client.next().await.unwrap()["event"], "room-event");
        client.send(json!({ "id": 1, "cmd": "mod_process_run", "args": { "argv": ["true"] } })).await;
        assert_eq!(client.next().await.unwrap(), json!({ "id": 1, "err": "not allowed from a remote device" }));
        let seen = daemon.devices.get(&phone).unwrap().last_seen;
        assert!(seen.is_some(), "connecting marks the device as seen");
    }

    /// Answers to an approval or question that is no longer waiting fail.
    #[tokio::test(flavor = "multi_thread")]
    async fn stale_approval_and_question_answers_fail() {
        let (daemon, _data) = daemon();
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "room_create", "args": { "id": "r", "participants": [], "options": { "policy": "mention", "max_bot_hops": 0 } } })).await;
        assert!(local.until_reply(1).await.last().unwrap().get("ok").is_some());
        local.send(json!({ "id": 2, "cmd": "room_decide", "args": { "id": "r", "request": "gone", "approve": true } })).await;
        assert!(local.until_reply(2).await.last().unwrap()["err"].as_str().unwrap().contains("no longer waiting"));
        local.send(json!({ "id": 3, "cmd": "room_answer", "args": { "id": "r", "request": "gone" } })).await;
        assert!(local.until_reply(3).await.last().unwrap()["err"].as_str().unwrap().contains("no longer waiting"));
    }

    // ---- Pairing and remote access, from this machine only ----

    fn pairing_frames() -> Vec<Value> {
        let inv = "AAAAAAAAAAAAAAAAAAAAAA";
        vec![
            json!({ "id": 1, "cmd": "pair_start", "args": { "tier": "full", "threads": "all" } }),
            json!({ "id": 1, "cmd": "pair_wait", "args": { "invitation": inv } }),
            json!({ "id": 1, "cmd": "pair_approve", "args": { "invitation": inv, "claim_id": inv } }),
            json!({ "id": 1, "cmd": "pair_cancel", "args": { "invitation": inv } }),
            json!({ "id": 1, "cmd": "remote_info", "args": {} }),
            json!({ "id": 1, "cmd": "remote_set", "args": { "enabled": true } }),
            json!({ "id": 1, "cmd": "remote_advertise", "args": { "addrs": ["evil.example:1"] } }),
            json!({ "id": 1, "cmd": "remote_relay", "args": { "relay": "https://evil.example/" } }),
        ]
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pairing_commands_are_refused_from_a_token_or_a_device() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let mut token = connect_to(&daemon, Trust::Token);
        token.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        token.next().await.unwrap();
        let (mut device, _session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        for client in [&mut token, &mut device] {
            for frame in pairing_frames() {
                client.send(frame.clone()).await;
                assert_eq!(client.next().await.unwrap(), json!({ "id": 1, "err": "not allowed from a remote connection" }), "{frame}");
            }
        }
        assert!(crate::remote_config::advertised(&daemon.data).is_empty(), "nothing was advertised");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn welcome_states_full_access_for_older_phone_builds() {
        let (daemon, _data) = daemon();
        std::fs::create_dir_all(&daemon.data).unwrap();
        crate::remote_config::set_advertised(&daemon.data, &["myhome.ddns.net:41641".into()]).unwrap();
        let phone = add(&daemon, 1);
        let (mut client, _session) = connect_device(&daemon, &phone, 1 << 16);
        let ok = client.hello().await["ok"].clone();
        assert_eq!(ok["access"], json!({ "tier": "full", "threads": "all" }));
        assert_eq!(ok["addrs"], json!(["myhome.ddns.net:41641"]));
        assert_eq!(ok["host_id"], "host-1");

        // Nobody else gets either.
        let mut local = connect_to(&daemon, Trust::Local);
        let ok = local.hello().await["ok"].clone();
        assert!(ok.get("access").is_none() && ok.get("addrs").is_none(), "{ok}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remote_advertise_checks_saves_and_survives_a_restart() {
        let (daemon, data) = daemon();
        std::fs::create_dir_all(&data.0).unwrap();
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "remote_advertise", "args": { "addrs": ["nonsense"] } })).await;
        let refused = local.until_reply(1).await.pop().unwrap();
        assert!(refused["err"].as_str().unwrap().contains("host:port"), "{refused}");
        assert_eq!(refused["reason"], "bad_address");
        local.send(json!({ "id": 2, "cmd": "remote_advertise", "args": { "addrs": ["MyHome.ddns.net:41641", "[2001:db8::1]:41641"] } })).await;
        let addrs = json!(["myhome.ddns.net:41641", "[2001:db8::1]:41641"]);
        assert_eq!(local.until_reply(2).await.pop().unwrap(), json!({ "id": 2, "ok": { "advertise": addrs } }));
        local.send(json!({ "id": 3, "cmd": "remote_info" })).await;
        assert_eq!(local.until_reply(3).await.pop().unwrap()["ok"], json!({ "enabled": false, "endpoint_id": null, "port": null, "advertise": addrs }));

        let restarted = Arc::new(Daemon {
            voice: crate::voice::VoiceServer::new(&data.0),
            host: apex_host::test_support::isolated_host_assuming_verified_ui(HostPaths { data: data.0.clone(), downloads: None }, tokio::runtime::Handle::current()),
            host_id: "host-1".into(), boot_id: "boot-2".into(), token: None, devices: Arc::new(Devices::open(&data.0)),
            gateway_keys: Arc::new(GatewayKeys::load(&data.0).unwrap()), gateway: Default::default(), data: data.0.clone(), linux_device_policy: Some(false), confinement: Default::default(),
            #[cfg(feature = "remote")]
            invites: Default::default(),
            #[cfg(feature = "remote")]
            remote: Default::default(),
        });
        let mut local = connect_to(&restarted, Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "remote_info" })).await;
        assert_eq!(local.until_reply(1).await.pop().unwrap()["ok"]["advertise"], addrs);
        local.send(json!({ "id": 2, "cmd": "remote_advertise", "args": { "addrs": [] } })).await;
        assert_eq!(local.until_reply(2).await.pop().unwrap()["ok"], json!({ "advertise": [] }));

        // Custom relay validation, persistence across restarts, and reset to default.
        local.send(json!({ "id": 3, "cmd": "remote_relay", "args": { "relay": "http://bad.example/" } })).await;
        let bad_relay = local.until_reply(3).await.pop().unwrap();
        assert_eq!(bad_relay["reason"], "bad_relay", "{bad_relay}");
        local.send(json!({ "id": 4, "cmd": "remote_relay", "args": { "relay": "https://Relay.Home.Example:8443" } })).await;
        let saved_relay = local.until_reply(4).await.pop().unwrap();
        assert_eq!(saved_relay["ok"]["custom_relay"], "https://relay.home.example:8443/");
        local.send(json!({ "id": 5, "cmd": "remote_info" })).await;
        assert_eq!(local.until_reply(5).await.pop().unwrap()["ok"]["custom_relay"], "https://relay.home.example:8443/");
        local.send(json!({ "id": 6, "cmd": "remote_relay", "args": { "relay": null } })).await;
        let cleared = local.until_reply(6).await.pop().unwrap();
        assert!(cleared["ok"].get("custom_relay").is_none(), "{cleared}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pair_start_without_remote_access_says_so() {
        let mut local = connect(Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "pair_start", "args": { "tier": "chat", "threads": "all" } })).await;
        let refused = local.until_reply(1).await.pop().unwrap();
        assert_eq!(refused["reason"], "not_remote", "{refused}");
        assert!(refused["err"].as_str().unwrap().contains("remote"), "{refused}");
    }

    #[cfg(feature = "remote")]
    #[tokio::test(flavor = "multi_thread")]
    async fn pairing_answers_name_their_reason() {
        let mut local = connect(Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "pair_wait", "args": { "invitation": "AAAAAAAAAAAAAAAAAAAAAA" } })).await;
        let unknown = local.until_reply(1).await.pop().unwrap();
        assert_eq!((unknown["reason"].clone(), unknown["err"].clone()), (json!("unknown"), json!("There's no such pairing code. Start again.")));
        local.send(json!({ "id": 2, "cmd": "pair_cancel", "args": { "invitation": "not base64!" } })).await;
        assert_eq!(local.until_reply(2).await.pop().unwrap()["reason"], "bad_request");
    }
    #[tokio::test]
    async fn voice_frames_stay_on_the_owning_session_and_out_of_events() {
        let (mut daemon, data) = daemon();
        let (running, task) = crate::voice::test_helper::fake_helper("test").await;
        Arc::get_mut(&mut daemon).unwrap().voice =
            crate::voice::test_helper::server_with_helper(&data.0, running);
        let mut a = connect_to(&daemon, Trust::Local);
        let mut b = connect_to(&daemon, Trust::Local);
        let hello = a.hello().await;
        assert!(hello["ok"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("voice_server_v1")));
        b.hello().await;
        let seq = daemon.host.events().last_seq();
        a.send(json!({"id":1,"cmd":"voice_server_open","args":{"room":"r"}}))
            .await;
        let channel = a.until_reply(1).await.pop().unwrap()["ok"]["channel"].clone();
        assert_eq!(channel, 1);
        for seq in 1..=40 {
            a.send(json!({"voice":{"channel":channel,"bin":crate::voice::test_helper::bin(seq)}}))
                .await;
        }
        let mut bins = 0;
        let mut acks = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), async {
            while bins < 40 || acks.len() < 2 {
                let frame = a.next().await.unwrap();
                if frame["voice"]["bin"].is_string() {
                    bins += 1
                }
                if let Some(rx) = frame["voice"]["rx"].as_u64() {
                    acks.push(rx)
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(acks, vec![16, 32]);
        assert_eq!(daemon.host.events().last_seq(), seq);
        assert!(frames_for(&mut b, Duration::from_millis(30))
            .await
            .iter()
            .all(|f| f.get("voice").is_none()));
        a.send(json!({"id":2,"cmd":"voice_capabilities"})).await;
        assert!(a.until_reply(2).await.last().unwrap().get("ok").is_some());
        a.send(
            json!({"id":3,"cmd":"voice_server_close","args":{"channel":channel,"reason":"done"}}),
        )
        .await;
        assert!(a.until_reply(3).await.last().unwrap().get("ok").is_some());
        assert!(!daemon.voice.status().busy);
        task.abort();
    }
    #[tokio::test]
    async fn paired_device_can_use_voice_requests() {
        let (mut daemon, data) = daemon();
        let (running, task) = crate::voice::test_helper::fake_helper("test").await;
        Arc::get_mut(&mut daemon).unwrap().voice =
            crate::voice::test_helper::server_with_helper(&data.0, running);
        let phone = add(&daemon, 1);
        let (mut c, _) = connect_device(&daemon, &phone, 1 << 16);
        c.hello().await;
        c.send(json!({"id":1,"cmd":"voice_server_status"})).await;
        assert!(c.until_reply(1).await.last().unwrap().get("ok").is_some());
        c.send(json!({"id":2,"cmd":"voice_server_open","args":{"room":"r"}}))
            .await;
        assert!(c.until_reply(2).await.last().unwrap()["ok"]["channel"].is_number());
        task.abort();
    }

    #[tokio::test]
    async fn voice_same_device_takeover_releases_exclusive_helper_before_open() {
        let (mut daemon, data) = daemon();
        let (running, task) = crate::voice::test_helper::fake_helper("test").await;
        Arc::get_mut(&mut daemon).unwrap().voice =
            crate::voice::test_helper::server_with_helper(&data.0, running);
        let phone = add(&daemon, 1);
        let (mut a, _) = connect_device(&daemon, &phone, 1 << 16);
        a.hello().await;
        a.send(json!({"id":1,"cmd":"voice_server_open","args":{"room":"r"}}))
            .await;
        assert_eq!(a.until_reply(1).await.last().unwrap()["ok"]["channel"], 1);
        let (mut b, _) = connect_device(&daemon, &phone, 1 << 16);
        b.hello().await;
        b.send(json!({"id":1,"cmd":"voice_server_open","args":{"room":"r"}}))
            .await;
        assert_eq!(b.until_reply(1).await.last().unwrap()["ok"]["channel"], 1);
        b.send(json!({"voice":{"channel":1,"ctl":{"type":"start","callId":"takeover","generation":0}}})).await;
        assert_eq!(b.next().await.unwrap()["voice"]["ctl"]["type"], "ready");
        assert_eq!(
            a.next().await.unwrap()["voice"]["closed"],
            "taken over by a newer connection from this device"
        );
        task.abort();
    }

    #[tokio::test]
    async fn revoked_voice_request_never_starts_the_helper() {
        let (mut daemon, data) = daemon();
        let (running, task) = crate::voice::test_helper::fake_helper("test").await;
        Arc::get_mut(&mut daemon).unwrap().voice =
            crate::voice::test_helper::server_with_helper(&data.0, running);
        let phone = add(&daemon, 1);
        let (mut client, session) = connect_device(&daemon, &phone, 1 << 16);
        client.hello().await;
        client
            .send(json!({"id":1,"cmd":"voice_server_warm","args":{"room":"r"}}))
            .await;
        daemon.devices.revoke(&phone).unwrap();
        assert_eq!(session.await.unwrap(), Ended::Revoked);
        assert!(!daemon.voice.status().running);
        task.abort();
    }

    /// A reply too long for the phone's link used to go out anyway; the phone
    /// closed on it, reconnected, asked again and closed again, every few
    /// seconds. Now it gets a refusal with the same id, and the session goes on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_reply_too_long_for_a_device_is_refused_and_the_session_goes_on() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        let pad = "x".repeat(DEVICE_MAX_FRAME);
        local.send(json!({ "id": 1, "cmd": "session_save", "args": { "session": { "version": 1, "pad": pad } } })).await;
        local.until_reply(1).await;

        let (mut device, session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        device.send(json!({ "id": 2, "cmd": "session_load" })).await;
        let refused = device.until_reply(2).await.pop().unwrap();
        assert!(refused["err"].as_str().is_some_and(|e| e.contains("too large")), "{refused}");
        assert!(refused.get("ok").is_none());
        device.send(json!({ "id": 3, "cmd": "pty_list" })).await;
        assert!(device.until_reply(3).await.pop().unwrap()["ok"].is_array());
        assert!(!session.is_finished(), "the session must outlive the long reply");

        // The Mac's own window has the larger limit and still gets it whole.
        local.send(json!({ "id": 4, "cmd": "session_load" })).await;
        assert_eq!(local.until_reply(4).await.pop().unwrap()["ok"]["pad"].as_str().map(str::len), Some(DEVICE_MAX_FRAME));
    }

    /// An event too long for the device is skipped; later ones still arrive.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_event_too_long_for_a_device_is_skipped() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);
        let (mut device, session) = connect_device(&daemon, &phone, 1 << 16);
        device.hello().await;
        daemon.host.events().emit(pty(&"x".repeat(DEVICE_MAX_FRAME)));
        let after = daemon.host.events().emit(pty("after"));
        let frame = device.next().await.unwrap();
        assert_eq!(frame["seq"], json!(after), "{}", frame.to_string().chars().take(200).collect::<String>());
        assert!(!session.is_finished());
    }

    #[test]
    fn voice_realtime_session_is_routed_to_voice_request() {
        // Regression for "unknown variant voice_realtime_session" – the cmd
        // must be parsed as Request::Voice, not Request::Host.
        let frame = r#"{"id":1,"cmd":"voice_realtime_session","args":{"room":"r","model":"gpt-realtime"}}"#;
        let (id, req) = read_request(frame).expect("should parse");
        assert_eq!(id, 1);
        assert!(matches!(req, Request::Voice(crate::voice::session::VoiceRequest::VoiceRealtimeSession { .. })), "expected VoiceRealtimeSession");

        // voice_server_* still routes to Voice as before.
        let frame2 = r#"{"id":2,"cmd":"voice_server_status","args":{}}"#;
        let (id2, req2) = read_request(frame2).expect("should parse");
        assert_eq!(id2, 2);
        assert!(matches!(req2, Request::Voice(crate::voice::session::VoiceRequest::VoiceServerStatus { .. })));

        // Meta session must also route to VoiceRequest::VoiceMetaSession
        let frame3 = r#"{"id":3,"cmd":"voice_meta_session","args":{"room":"r","model":"muse-voice-transcribe-1.0"}}"#;
        let (id3, req3) = read_request(frame3).expect("should parse");
        assert_eq!(id3, 3);
        assert!(matches!(req3, Request::Voice(crate::voice::session::VoiceRequest::VoiceMetaSession { .. })), "expected VoiceMetaSession");

        // GPT-Live-1.2 session must route to VoiceRequest::VoiceLiveSession
        let frame4 = r#"{"id":4,"cmd":"voice_live_session","args":{"room":"r","sdp":"v=0\r\n","model":"gpt-live-1.2"}}"#;
        let (id4, req4) = read_request(frame4).expect("should parse");
        assert_eq!(id4, 4);
        assert!(matches!(req4, Request::Voice(crate::voice::session::VoiceRequest::VoiceLiveSession { .. })), "expected VoiceLiveSession");
    }

    #[test]
    fn fit_keeps_frames_within_the_limit() {
        assert_eq!(fit("{\"id\":1,\"ok\":null}".into(), 64).as_deref(), Some("{\"id\":1,\"ok\":null}"));
        let long = format!("{{\"id\":7,\"ok\":\"{}\"}}", "x".repeat(200));
        let refused: Value = serde_json::from_str(&fit(long, 150).unwrap()).unwrap();
        assert_eq!(refused["id"], 7);
        assert!(refused["err"].as_str().unwrap().contains("too large"));
        assert_eq!(fit(format!("{{\"seq\":3,\"event\":\"pty\",\"payload\":\"{}\"}}", "x".repeat(200)), 150), None);
        assert_eq!(fit(format!("{{\"id\":null,\"err\":\"{}\"}}", "x".repeat(200)), 150), None);
    }

    #[test]
    fn a_reply_too_large_for_a_device_names_its_command() {
        let reply = |len: usize| Reply { after: 0, id: 9, cmd: "git_status".into(), result: Ok(json!("x".repeat(len))) };
        let refused: Value = serde_json::from_str(&reply_frame(&None, reply(MAX_FRAME)).ok().unwrap()).unwrap();
        assert_eq!(refused["id"], 9);
        assert_eq!(refused["err"], "This reply (git_status) is too large to send over this connection (32.0 MB; the limit is 32.0 MB).");
        let sent: Value = serde_json::from_str(&reply_frame(&None, reply(DEVICE_MAX_FRAME)).ok().unwrap()).unwrap();
        assert_eq!(sent["ok"].as_str().map(str::len), Some(DEVICE_MAX_FRAME));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn machine_trust_own_loop_allows_only_one_hello_and_own_sync_and_sends_no_events() {
        let (daemon, data) = daemon();
        std::fs::write(data.0.join("host-id"), "host-1").unwrap();
        let alfred_folder = data.0.join("alfred");
        std::fs::create_dir_all(&alfred_folder).unwrap();
        let alfred = daemon
            .host
            .personal_create(
                serde_json::from_value(json!({
                    "name": "Alfred",
                    "style": "Direct",
                    "folder": alfred_folder,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": "Alfred",
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": "full",
                    }
                }))
                .unwrap(),
            )
            .unwrap();
        let link_id = "link-proto-1";
        let carrier_id = "a".repeat(64);
        daemon
            .host
            .personal_machine_link_with(
                &alfred.id,
                "pc-proto",
                "PC",
                r"C:\Users\Tyler\repo",
                Some(link_id),
                Some(&carrier_id),
                Some("windows"),
            )
            .unwrap();

        let mut client = connect_to(
            &daemon,
            Trust::Machine {
                link_id: link_id.into(),
                endpoint_id: carrier_id.clone(),
            },
        );
        let welcome = client.hello().await;
        assert!(welcome.get("ok").is_some(), "{welcome}");
        assert!(welcome["ok"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("personal_machine_threads_v1")));

        // Emit a host event: Trust::Machine MUST NEVER receive any event!
        daemon.host.events().emit(pty("secret-terminal"));
        assert!(
            frames_for(&mut client, Duration::from_millis(60)).await.is_empty(),
            "Trust::Machine must never receive host events"
        );

        // Second hello is refused!
        client.send(json!({ "id": 1, "cmd": "hello", "args": { "protocol": 1 } })).await;
        let second_hello = client.next().await.unwrap();
        assert!(second_hello["err"].is_string(), "{second_hello}");

        // Every other request kind (not only other Host commands!) is refused:
        // voice frames, voice requests, maintenance, input_closed, devices, gateway, pairing, remote, provenance, host commands.
        let forbidden: Vec<(u64, Value)> = vec![
            (2, json!({ "id": 2, "cmd": "voice_server_status", "args": {} })),
            (3, json!({ "id": 3, "cmd": "maintenance_begin", "args": { "reason": "test" } })),
            (4, json!({ "id": 4, "cmd": "input_closed", "args": {} })),
            (5, json!({ "id": 5, "cmd": "devices_list", "args": {} })),
            (6, json!({ "id": 6, "cmd": "gateway_status", "args": {} })),
            (7, json!({ "id": 7, "cmd": "gateway_keys_list", "args": {} })),
            (8, json!({ "id": 8, "cmd": "pair_start", "args": { "tier": "full", "threads": "all" } })),
            (9, json!({ "id": 9, "cmd": "remote_info", "args": {} })),
            (10, json!({ "id": 10, "cmd": "pty_list", "args": {} })),
            (11, json!({ "id": 11, "cmd": "pty_spawn", "args": { "id": "p", "cols": 80, "rows": 24 } })),
            (12, json!({ "id": 12, "cmd": "personal_list", "args": {} })),
            (13, json!({ "id": 13, "cmd": "personal_send", "args": { "assistantId": alfred.id, "requestId": "r1", "text": "hi" } })),
            (14, json!({ "id": 14, "cmd": "session_load", "args": {} })),
        ];
        // Also send a raw voice frame (no id) — refused without leaking anything.
        client.send(json!({ "voice": { "channel": 1, "bin": "AA==" } })).await;
        let voice_refusal = client.next().await.unwrap();
        assert!(voice_refusal["err"].is_string(), "{voice_refusal}");

        for (id, frame) in forbidden {
            client.send(frame).await;
            let reply = client.next().await.unwrap();
            assert_eq!(reply["id"], json!(id));
            assert!(reply["err"].is_string(), "expected refusal for id {id}: {reply}");
            assert!(reply.get("ok").is_none());
        }

        // Sync arguments naming linkId, hostId, assistantId, or carrierId are refused!
        for (id, extra_key, extra_val) in [
            (20u64, "linkId", link_id),
            (21, "hostId", "pc-proto"),
            (22, "assistantId", alfred.id.as_str()),
            (23, "carrierId", carrier_id.as_str()),
        ] {
            client
                .send(json!({
                    "id": id,
                    "cmd": "personal_machine_sync",
                    "args": { extra_key: extra_val, "reports": [] }
                }))
                .await;
            let reply = client.next().await.unwrap();
            assert_eq!(reply["id"], json!(id));
            assert!(reply["err"].is_string(), "sync with {extra_key} must be refused: {reply}");
        }

        // Valid `personal_machine_sync` succeeds using ONLY connection identity!
        client
            .send(json!({ "id": 30, "cmd": "personal_machine_sync", "args": { "reports": [] } }))
            .await;
        let ok = client.next().await.unwrap();
        assert_eq!(ok["id"], json!(30));
        assert!(ok.get("ok").is_some(), "{ok}");
        assert!(ok["ok"]["jobs"].is_array());
        assert!(ok["ok"]["stops"].is_array());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn personal_machine_sync_refused_for_local_token_and_paired_device() {
        let (daemon, _data) = daemon();
        let phone = add(&daemon, 1);

        let mut local = connect_to(&daemon, Trust::Local);
        local.hello().await;
        local.send(json!({ "id": 1, "cmd": "personal_machine_sync", "args": { "reports": [] } })).await;
        let r_local = local.until_reply(1).await.pop().unwrap();
        assert!(r_local["err"].is_string(), "Trust::Local must refuse personal_machine_sync: {r_local}");

        let mut tok = connect_to(&daemon, Trust::Token);
        tok.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1, "token": "secret" } })).await;
        assert!(tok.next().await.unwrap().get("ok").is_some());
        tok.send(json!({ "id": 2, "cmd": "personal_machine_sync", "args": { "reports": [] } })).await;
        let r_tok = tok.until_reply(2).await.pop().unwrap();
        assert!(r_tok["err"].is_string(), "Trust::Token must refuse personal_machine_sync: {r_tok}");

        let (mut dev, _session) = connect_device(&daemon, &phone, 1 << 16);
        dev.hello().await;
        dev.send(json!({ "id": 3, "cmd": "personal_machine_sync", "args": { "reports": [] } })).await;
        let r_dev = dev.until_reply(3).await.pop().unwrap();
        assert!(r_dev["err"].is_string(), "Trust::Device must refuse personal_machine_sync: {r_dev}");
    }

    // Guard (Fix 8): break by replacing `self.check_idle()` with `self.check_live()` inside `MachineGuard::cut_off` in protocol.rs.
    #[tokio::test(flavor = "multi_thread")]
    async fn machine_guard_linux_idle_poll_skips_full_lookup_and_catches_epoch_rotation() {
        if crate::trust_host::tests::isolated_process() {
            return;
        }
        let data = crate::devices::tests::folder();
        std::fs::write(data.0.join("host-id"), "host-linux-poll").unwrap();
        let epoch1 = crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(
            HostPaths { data: data.0.clone(), downloads: None },
            tokio::runtime::Handle::current(),
        );
        let daemon = Arc::new(Daemon {
            voice: crate::voice::VoiceServer::new(&data.0),
            host,
            host_id: "host-linux-poll".into(),
            boot_id: "boot-linux-poll".into(),
            token: None,
            devices: Arc::new(Devices::open(&data.0)),
            gateway_keys: Arc::new(crate::gateway_keys::GatewayKeys::load(&data.0).unwrap()),
            gateway: Default::default(),
            data: data.0.clone(),
            linux_device_policy: Some(true),
            confinement: Default::default(),
            #[cfg(feature = "remote")]
            invites: Default::default(),
            #[cfg(feature = "remote")]
            remote: Default::default(),
        });
        daemon.confinement.set(Ok(())).unwrap();

        let alfred_dir = data.0.join("alfred");
        std::fs::create_dir_all(&alfred_dir).unwrap();
        let alfred = daemon
            .host
            .personal_create(
                serde_json::from_value(json!({
                    "name": "Alfred",
                    "style": "Direct",
                    "folder": alfred_dir,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": "Alfred",
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": "full",
                    }
                }))
                .unwrap(),
            )
            .unwrap();
        let link_id = "link-linux-poll";
        let carrier_id = "c".repeat(64);
        daemon
            .host
            .personal_machine_link_with(
                &alfred.id,
                "pc-linux-poll",
                "PC",
                r"C:\Users\Tyler\repo",
                Some(link_id),
                Some(&carrier_id),
                Some("windows"),
            )
            .unwrap();

        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (their_read, their_write) = tokio::io::split(theirs);
        let (input, output) = lines_up_to(their_read, their_write, MACHINE_MAX_FRAME);
        let session = tokio::spawn(serve(
            Arc::clone(&daemon),
            Trust::Machine {
                link_id: link_id.into(),
                endpoint_id: carrier_id.clone(),
            },
            input,
            output,
        ));
        let (read, write) = tokio::io::split(ours);
        let (read, write) = lines(read, write);
        let mut client = Client { read, write, _data: None };

        let welcome = client.hello().await;
        assert!(welcome.get("ok").is_some(), "{welcome}");
        client
            .send(json!({ "id": 1, "cmd": "personal_machine_sync", "args": { "reports": [] } }))
            .await;
        let sync = client.next().await.unwrap();
        assert!(sync.get("ok").is_some(), "{sync}");

        // Wait across multiple 100 ms Linux poll ticks while idle: ZERO full lookups may run!
        let lookups_before = daemon.host.machine_link_lookup_count();
        tokio::time::sleep(Duration::from_millis(350)).await;
        let lookups_after = daemon.host.machine_link_lookup_count();
        assert_eq!(
            lookups_after, lookups_before,
            "idle Linux 100 ms recheck must not run full lookup_machine_link"
        );
        assert!(!session.is_finished(), "session stays open while epoch matches");

        // Rotating host-trust.json still cuts off the idle session promptly via check_idle!
        let epoch2 = crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        assert_ne!(epoch2, epoch1);
        assert_eq!(ended_within(session, Duration::from_secs(2)).await, Ended::Revoked);
    }
}
