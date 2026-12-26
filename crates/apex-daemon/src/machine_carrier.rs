//! Machine carrier: dials out from a linked project machine's own daemon to
//! Alfred's host using each saved link's per-link Ed25519 key (`personal_link_secret`).
//!
//! - Runs ONLY when `serve` is started without `--local-only`.
//! - Spawns ZERO tasks and ZERO endpoints when no thread link is saved.
//! - Notices links being added, changed, or removed live while the daemon runs.
//! - Uses one independent connection per saved link: turning one assistant off
//!   stops only that link's task without affecting any other assistant.
//! - Never logs, formats, or leaks any private key.
//! - Never falls back to the desktop key or ordinary device protocol.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use apex_host::personal_remote::{MachineChange, MachineSyncResponse};
use apex_host::personal_settings::{AllowedRemoteProject, MachineAllow};
use apex_remote::{Bridge, Mode};
use iroh::RelayUrl;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use crate::protocol::{Daemon, PROTOCOL};
use crate::remote;

/// Capability both ends must advertise before any thread-job sync runs.
pub const CAPABILITY: &str = "personal_machine_threads_v1";

/// Maximum consecutive immediate sync passes when `applied == true` before
/// yielding to the regular interval, preventing any runaway loop.
const MAX_IMMEDIATE_PASSES: usize = 16;

/// Configurable timings for production (real seconds) and tests (short injected times).
#[derive(Clone)]
pub struct CarrierTiming {
    /// Periodic sync interval while connected (production: 5 seconds).
    pub sync_interval: Duration,
    /// Initial reconnect delay after a lost connection (production: 1 second).
    pub backoff_initial: Duration,
    /// Maximum reconnect delay (production: 60 seconds).
    pub backoff_max: Duration,
    /// Wait after Alfred closes this connection because a newer one took over (production: 60 seconds).
    pub superseded_wait: Duration,
    /// Timeout waiting for `hello` or one `personal_machine_sync` reply (production: 15 seconds).
    pub rpc_timeout: Duration,
    /// Wall-clock jump beyond monotonic sleep that indicates the machine woke from sleep (production: 10 seconds).
    pub sleep_jump: Duration,
    /// Optional wall-clock override in ms for deterministic tests.
    pub clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
}

impl Default for CarrierTiming {
    fn default() -> Self {
        Self::production()
    }
}

impl CarrierTiming {
    pub fn production() -> Self {
        Self {
            sync_interval: Duration::from_secs(5),
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            superseded_wait: Duration::from_secs(60),
            rpc_timeout: Duration::from_secs(15),
            sleep_jump: Duration::from_secs(10),
            clock: None,
        }
    }

    pub fn now_ms(&self) -> u64 {
        if let Some(clock) = &self.clock {
            return clock();
        }
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
    }
}

/// Configuration for `MachineCarrier`.
#[derive(Clone)]
pub struct CarrierConfig {
    /// Relay URL (`Some(apex_pairing::RELAY)` in production; `None` in local loopback tests).
    pub relay: Option<RelayUrl>,
    pub timing: CarrierTiming,
}

impl CarrierConfig {
    pub fn production() -> Self {
        let relay = Some(
            apex_pairing::RELAY
                .parse::<RelayUrl>()
                .expect("our relay URL parses"),
        );
        Self {
            relay,
            timing: CarrierTiming::production(),
        }
    }

    pub fn direct_only(timing: CarrierTiming) -> Self {
        Self {
            relay: None,
            timing,
        }
    }
}

/// Detect whether the machine was asleep during a wait by comparing wall-clock
/// advancement against expected monotonic elapsed time.
pub fn detect_sleep_wake(
    wall_before_ms: u64,
    wall_after_ms: u64,
    monotonic_elapsed: Duration,
    sleep_jump: Duration,
) -> bool {
    let wall_elapsed_ms = wall_after_ms.saturating_sub(wall_before_ms);
    let mono_ms = monotonic_elapsed.as_millis().min(u64::MAX as u128) as u64;
    let jump_ms = sleep_jump.as_millis().min(u64::MAX as u128) as u64;
    wall_elapsed_ms >= mono_ms.saturating_add(jump_ms)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LinkKey {
    assistant_host_id: String,
    assistant_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkSpec {
    link_id: String,
    alfred_endpoint_id: String,
    alfred_addrs: Vec<String>,
    /// The assistant's saved host id: checked against the welcome, and shown when it needs an update.
    alfred_host_id: String,
}

struct RunningLink {
    worker_id: u64,
    spec: LinkSpec,
    projects: Vec<AllowedRemoteProject>,
    cancel_tx: watch::Sender<bool>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

/// Diagnostics snapshot for one link (never contains any key material).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkStatus {
    pub sync_passes: u64,
    pub last_close_code: Option<u32>,
    pub update_required: Option<String>,
    /// The machine answering is not the one this link was made with.
    pub relink_required: bool,
}

struct CarrierInner {
    daemon: Arc<Daemon>,
    config: CarrierConfig,
    runtime: tokio::runtime::Handle,
    stopped: AtomicBool,
    next_worker_id: AtomicU64,
    links: Mutex<HashMap<LinkKey, RunningLink>>,
    status: Mutex<HashMap<String, LinkStatus>>,
    reconcile_count: AtomicU64,
    /// Failed reads of the saved links in a row, and whether another try is already waiting.
    failed_reads: std::sync::atomic::AtomicU32,
    retry_waiting: AtomicBool,
}

/// Live machine-link carrier supervisor attached to a daemon.
/// Spawns zero background tasks when no thread link is saved.
pub struct MachineCarrier {
    inner: Arc<CarrierInner>,
}

impl MachineCarrier {
    /// Start the carrier only when `--local-only` is NOT set.
    pub fn start_if_enabled(
        daemon: Arc<Daemon>,
        local_only: bool,
        config: CarrierConfig,
    ) -> Option<Self> {
        if local_only {
            return None;
        }
        Some(Self::start(daemon, config))
    }

    /// Attach to `daemon`: spawns one worker per currently saved thread link (zero tasks
    /// if none exist), and registers passive listeners so live link additions, changes,
    /// removals, and local job/project updates take effect immediately without restart.
    pub fn start(daemon: Arc<Daemon>, config: CarrierConfig) -> Self {
        let inner = Arc::new(CarrierInner {
            daemon: Arc::clone(&daemon),
            config,
            runtime: tokio::runtime::Handle::current(),
            stopped: AtomicBool::new(false),
            next_worker_id: AtomicU64::new(1),
            links: Mutex::new(HashMap::new()),
            status: Mutex::new(HashMap::new()),
            reconcile_count: AtomicU64::new(0),
            failed_reads: std::sync::atomic::AtomicU32::new(0),
            retry_waiting: AtomicBool::new(false),
        });

        inner.reconcile();

        // When at least one thread link is saved, also run a startup inbox pass so
        // pending stops/repairs/ready jobs are processed even without an open window.
        if !inner.links.lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
            let host = Arc::clone(&inner.daemon.host);
            let start_now = inner.config.timing.now_ms();
            inner.runtime.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    host.personal_remote_process_inbox_at(start_now)
                })
                .await;
            });
        }

        // Listen for local permission/key/inbox changes synchronously (zero idle tasks).
        // Job, stop, and report changes emit `LocalInboxChanged { link_id }` and wake ONLY
        // that link immediately; project-list changes are cached and refreshed at most once
        // every 5 seconds instead of waking every link on every host event.
        let weak_change = Arc::downgrade(&inner);
        daemon.host.listen_machine_changes(move |change| {
            let Some(inner) = weak_change.upgrade() else {
                return;
            };
            if inner.stopped.load(Ordering::SeqCst) {
                return;
            }
            match change {
                MachineChange::LocalAllowChanged => inner.reconcile(),
                MachineChange::LocalInboxChanged { link_id } => inner.wake_link(link_id),
                _ => {}
            }
        });

        Self { inner }
    }

    /// Link ids currently running a carrier worker task.
    pub fn active_links(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .inner
            .links
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|r| r.spec.link_id.clone())
            .collect();
        out.sort();
        out
    }

    /// Current diagnostics for `link_id` (sync passes, close code, update-required message).
    pub fn link_status(&self, link_id: &str) -> Option<LinkStatus> {
        self.inner
            .status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(link_id)
            .cloned()
    }

    /// Wake all running link workers (e.g. after simulating a sleep/wake clock jump in tests).
    pub fn wake_all(&self) {
        self.inner.wake_all();
    }

    /// Force a reconciliation pass against saved permissions.
    pub fn reconcile(&self) {
        self.inner.reconcile();
    }

    /// Stop every running link worker and wait for their Bridges to shut down cleanly.
    pub async fn shutdown(self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        let tasks = self.inner.take_all_links();
        for task in tasks {
            let _ = task.await;
        }
    }
}

impl Drop for MachineCarrier {
    fn drop(&mut self) {
        self.inner.stopped.store(true, Ordering::SeqCst);
        let tasks = self.inner.take_all_links();
        for task in tasks {
            task.abort();
        }
    }
}

impl CarrierInner {
    fn take_all_links(&self) -> Vec<JoinHandle<()>> {
        let mut links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        let drained: Vec<RunningLink> = links.drain().map(|(_, v)| v).collect();
        drop(links);
        drained
            .into_iter()
            .map(|running| {
                let _ = running.cancel_tx.send(true);
                running.task
            })
            .collect()
    }

    fn wake_link(&self, link_id: &str) {
        let links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        for running in links.values() {
            if running.spec.link_id == link_id {
                running.wake.notify_one();
            }
        }
    }

    fn wake_all(&self) {
        let links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        for running in links.values() {
            running.wake.notify_one();
        }
    }

    fn reconcile(self: &Arc<Self>) {
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        self.reconcile_count.fetch_add(1, Ordering::SeqCst);
        let allows = match self.daemon.host.thread_link_allows() {
            Ok(allows) => allows,
            Err(error) => {
                // Nothing announces that the file can be read again, so look again by itself.
                let failed = self.failed_reads.fetch_add(1, Ordering::SeqCst).min(6);
                if !self.retry_waiting.swap(true, Ordering::SeqCst) {
                    eprintln!("Linked machines: {error}");
                    let weak = Arc::downgrade(self);
                    self.runtime.spawn(async move {
                        tokio::time::sleep(Duration::from_secs(1 << failed)).await;
                        if let Some(inner) = weak.upgrade() {
                            inner.retry_waiting.store(false, Ordering::SeqCst);
                            inner.reconcile();
                        }
                    });
                }
                return;
            }
        };
        self.failed_reads.store(0, Ordering::SeqCst);
        let desired: HashMap<LinkKey, (LinkSpec, Vec<AllowedRemoteProject>)> = allows
            .into_iter()
            .filter_map(spec_from_allow)
            .collect();

        let mut links = self.links.lock().unwrap_or_else(|p| p.into_inner());

        // Stop removed or changed links.
        let to_remove: Vec<LinkKey> = links
            .iter()
            .filter(|(k, running)| {
                desired
                    .get(*k)
                    .is_none_or(|(spec, _)| spec != &running.spec)
            })
            .map(|(k, _)| k.clone())
            .collect();
        let mut stopped = Vec::new();
        for key in to_remove {
            if let Some(running) = links.remove(&key) {
                let _ = running.cancel_tx.send(true);
                stopped.push(running.task);
            }
        }

        // Wake unchanged links only when their own allowed project list changed.
        for (key, running) in links.iter_mut() {
            if let Some((_, desired_projects)) = desired.get(key) {
                if &running.projects != desired_projects {
                    running.projects = desired_projects.clone();
                    running.wake.notify_one();
                }
            }
        }

        // Spawn newly added or replaced links.
        for (key, (spec, projects)) in desired {
            if links.contains_key(&key) {
                continue;
            }
            let worker_id = self.next_worker_id.fetch_add(1, Ordering::SeqCst);
            let (cancel_tx, cancel_rx) = watch::channel(false);
            let wake = Arc::new(Notify::new());
            let inner = Arc::clone(self);
            let task_key = key.clone();
            let task_spec = spec.clone();
            let task_wake = Arc::clone(&wake);
            let task = self.runtime.spawn(async move {
                run_link_worker(inner, task_key, worker_id, task_spec, cancel_rx, task_wake).await;
            });
            links.insert(
                key,
                RunningLink {
                    worker_id,
                    spec,
                    projects,
                    cancel_tx,
                    wake,
                    task,
                },
            );
        }
        drop(links);
        let _ = stopped;
    }

    fn remove_finished_worker(&self, key: &LinkKey, worker_id: u64) {
        let mut links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        if links.get(key).is_some_and(|r| r.worker_id == worker_id) {
            links.remove(key);
        }
    }

    fn update_status(&self, link_id: &str, f: impl FnOnce(&mut LinkStatus)) {
        let mut map = self.status.lock().unwrap_or_else(|p| p.into_inner());
        let entry = map.entry(link_id.to_owned()).or_default();
        f(entry);
    }
}

fn spec_from_allow(allow: MachineAllow) -> Option<(LinkKey, (LinkSpec, Vec<AllowedRemoteProject>))> {
    let endpoint = allow.alfred_endpoint_id?;
    if allow.link_id.is_empty() {
        return None;
    }
    let key = LinkKey {
        assistant_host_id: allow.assistant_host_id.clone(),
        assistant_id: allow.assistant_id.clone(),
    };
    let spec = LinkSpec {
        link_id: allow.link_id,
        alfred_endpoint_id: endpoint,
        alfred_addrs: allow.alfred_addrs,
        alfred_host_id: allow.assistant_host_id,
    };
    Some((key, (spec, allow.projects)))
}

struct WorkerCleanupGuard {
    inner: Arc<CarrierInner>,
    key: LinkKey,
    worker_id: u64,
}

impl Drop for WorkerCleanupGuard {
    fn drop(&mut self) {
        self.inner.remove_finished_worker(&self.key, self.worker_id);
    }
}

async fn cancelled(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|&c| c).await;
}

async fn run_link_worker(
    inner: Arc<CarrierInner>,
    key: LinkKey,
    worker_id: u64,
    spec: LinkSpec,
    mut cancel_rx: watch::Receiver<bool>,
    wake: Arc<Notify>,
) {
    let _cleanup = WorkerCleanupGuard {
        inner: Arc::clone(&inner),
        key,
        worker_id,
    };

    let mode = if inner.config.relay.is_some() {
        Mode::Automatic
    } else {
        Mode::DirectOnly
    };
    let timing = &inner.config.timing;
    let mut backoff = timing.backoff_initial;
    let mut bridge: Option<(Bridge, mpsc::UnboundedReceiver<Value>)> = None;

    while !*cancel_rx.borrow() && !inner.stopped.load(Ordering::SeqCst) {
        // Load ONLY this link's per-link secret key and verify permission.
        // End the worker ONLY when cancelled or the lookup succeeds and says the key or
        // permission is gone; treat any transient local error as a lost connection and retry.
        let seed = {
            let host = Arc::clone(&inner.daemon.host);
            let lid = spec.link_id.clone();
            match tokio::task::spawn_blocking(move || host.personal_link_active_secret(&lid)).await
            {
                Ok(Ok(Some(bytes))) => Zeroizing::new(bytes),
                Ok(Ok(None)) => break,
                Ok(Err(_)) | Err(_) => {
                    tracing::warn!(
                        link_id = %spec.link_id,
                        "machine carrier could not verify local link permission; retrying"
                    );
                    let woke_sleep = wait_delay(backoff, timing, &mut cancel_rx, &wake).await;
                    backoff = if woke_sleep {
                        timing.backoff_initial
                    } else {
                        (backoff * 2).min(timing.backoff_max)
                    };
                    continue;
                }
            }
        };

        if bridge.is_none() {
            let (ev_tx, ev_rx) = mpsc::unbounded_channel::<Value>();
            let candidate = Bridge::new(
                tokio::runtime::Handle::current(),
                inner.config.relay.clone(),
                Arc::new(move |raw| {
                    if let Ok(value) = serde_json::from_str::<Value>(raw) {
                        let _ = ev_tx.send(value);
                    }
                }),
            );
            if let Err(err) = candidate.set_mode(seed, mode).await {
                tracing::warn!(
                    link_id = %spec.link_id,
                    "machine carrier could not bind endpoint; retrying: {err}"
                );
                candidate.shutdown().await;
                let woke_sleep = wait_delay(backoff, timing, &mut cancel_rx, &wake).await;
                backoff = if woke_sleep {
                    timing.backoff_initial
                } else {
                    (backoff * 2).min(timing.backoff_max)
                };
                continue;
            }
            bridge = Some((candidate, ev_rx));
        } else {
            drop(seed);
        }

        let (active_bridge, ev_rx) = bridge.as_mut().expect("initialized above");

        // Drain stale bridge events from any earlier handle.
        while ev_rx.try_recv().is_ok() {}

        let handle = match active_bridge.connect(&spec.alfred_endpoint_id, &spec.alfred_addrs) {
            Ok(h) => h,
            Err(err) => {
                tracing::warn!(link_id = %spec.link_id, "machine carrier connect rejected: {err}");
                let woke_sleep = wait_delay(backoff, timing, &mut cancel_rx, &wake).await;
                backoff = if woke_sleep {
                    timing.backoff_initial
                } else {
                    (backoff * 2).min(timing.backoff_max)
                };
                continue;
            }
        };

        let outcome = run_single_connection(
            &inner,
            &spec,
            active_bridge,
            handle,
            ev_rx,
            &mut cancel_rx,
            &wake,
        )
        .await;
        active_bridge.close(handle);

        if *cancel_rx.borrow() || inner.stopped.load(Ordering::SeqCst) {
            break;
        }

        match outcome {
            ConnEnd::Cancelled => break,
            ConnEnd::Superseded => {
                inner.update_status(&spec.link_id, |s| {
                    s.last_close_code = Some(remote::close::SUPERSEDED);
                });
                backoff = timing.backoff_initial;
                let _ = wait_delay(timing.superseded_wait, timing, &mut cancel_rx, &wake).await;
            }
            ConnEnd::OlderPeer => {
                let _ = wait_delay(timing.backoff_max, timing, &mut cancel_rx, &wake).await;
            }
            ConnEnd::Disconnected { code, synced_ok, woke_from_sleep } => {
                if let Some(code) = code {
                    inner.update_status(&spec.link_id, |s| {
                        s.last_close_code = Some(code);
                    });
                }
                if synced_ok || woke_from_sleep {
                    backoff = timing.backoff_initial;
                }
                if woke_from_sleep {
                    continue;
                }
                let slept = wait_delay(backoff, timing, &mut cancel_rx, &wake).await;
                backoff = if slept {
                    timing.backoff_initial
                } else {
                    (backoff * 2).min(timing.backoff_max)
                };
            }
        }
    }

    if let Some((active_bridge, _)) = bridge {
        active_bridge.shutdown().await;
    }
}

enum ConnEnd {
    Cancelled,
    Superseded,
    OlderPeer,
    Disconnected {
        code: Option<u32>,
        synced_ok: bool,
        woke_from_sleep: bool,
    },
}

#[allow(clippy::too_many_arguments)]
async fn run_single_connection(
    inner: &Arc<CarrierInner>,
    spec: &LinkSpec,
    bridge: &Bridge,
    handle: u64,
    ev_rx: &mut mpsc::UnboundedReceiver<Value>,
    cancel_rx: &mut watch::Receiver<bool>,
    wake: &Arc<Notify>,
) -> ConnEnd {
    let timing = &inner.config.timing;

    // Wait for `opened` (or `closed`) for this handle.
    let opened = wait_for_open(handle, ev_rx, timing.rpc_timeout, cancel_rx).await;
    match opened {
        OpenOutcome::Opened => {}
        OpenOutcome::Cancelled => return ConnEnd::Cancelled,
        OpenOutcome::Closed(code) => {
            if code == Some(remote::close::SUPERSEDED) {
                return ConnEnd::Superseded;
            }
            return ConnEnd::Disconnected {
                code,
                synced_ok: false,
                woke_from_sleep: false,
            };
        }
    }

    // 1. Say `hello` once. Never fall back to desktop key or device protocol.
    let hello = json!({ "id": 1, "cmd": "hello", "args": { "protocol": PROTOCOL } });
    if bridge.send(handle, hello.to_string()).is_err() {
        return ConnEnd::Disconnected {
            code: None,
            synced_ok: false,
            woke_from_sleep: false,
        };
    }
    let welcome = match wait_for_reply(handle, 1, ev_rx, timing.rpc_timeout, cancel_rx).await {
        ReplyOutcome::Reply(val) => val,
        ReplyOutcome::Cancelled => return ConnEnd::Cancelled,
        ReplyOutcome::Closed(code) => {
            if code == Some(remote::close::SUPERSEDED) {
                return ConnEnd::Superseded;
            }
            return ConnEnd::Disconnected {
                code,
                synced_ok: false,
                woke_from_sleep: false,
            };
        }
    };

    let Some(ok) = welcome.get("ok") else {
        return ConnEnd::Disconnected {
            code: None,
            synced_ok: false,
            woke_from_sleep: false,
        };
    };

    // The key proves the endpoint. A restored or copied installation can answer there under
    // another identity, and nothing saved for the first one belongs to it.
    let same_host = ok.get("host_id").and_then(Value::as_str) == Some(spec.alfred_host_id.as_str());
    inner.update_status(&spec.link_id, |s| s.relink_required = !same_host);
    if !same_host {
        tracing::warn!(link_id = %spec.link_id, "the linked assistant's machine has a new identity; link it again");
        return ConnEnd::OlderPeer;
    }

    // Capability gate: without `personal_machine_threads_v1`, change NOTHING and record update line.
    let has_cap = ok
        .get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some(CAPABILITY)));
    if !has_cap {
        let line = format!("Update Deck on {}", spec.alfred_host_id);
        tracing::warn!(link_id = %spec.link_id, "{line}");
        inner.update_status(&spec.link_id, |s| {
            s.update_required = Some(line);
        });
        return ConnEnd::OlderPeer;
    }
    inner.update_status(&spec.link_id, |s| {
        s.update_required = None;
    });

    // 2. Sync pass loop.
    let mut next_id: u64 = 2;
    let mut last_projects_hash: Option<String> = None;
    let mut pending_confirmed_ids: Vec<String> = Vec::new();
    let mut synced_ok = false;

    'sync: loop {
        if *cancel_rx.borrow() || inner.stopped.load(Ordering::SeqCst) {
            return ConnEnd::Cancelled;
        }

        let mut immediate_passes = 0usize;
        loop {
            let now_ms = timing.now_ms();
            let pass = {
                let host = Arc::clone(&inner.daemon.host);
                let lid = spec.link_id.clone();
                let confirmed = pending_confirmed_ids.clone();
                let prev_hash = last_projects_hash.clone();
                match tokio::task::spawn_blocking(move || {
                    host.personal_remote_outbox_at(&lid, &confirmed, prev_hash.as_deref(), now_ms)
                })
                .await
                {
                    Ok(Ok(pass)) => pass,
                    Ok(Err(_)) | Err(_) => {
                        tracing::warn!(
                            link_id = %spec.link_id,
                            "machine carrier outbox failed; treating as lost connection"
                        );
                        return ConnEnd::Disconnected {
                            code: None,
                            synced_ok: false,
                            woke_from_sleep: false,
                        };
                    }
                }
            };
            let outbox_has_more = pass.has_more;

            let req_id = next_id;
            next_id = next_id.saturating_add(1);
            let frame = json!({
                "id": req_id,
                "cmd": "personal_machine_sync",
                "args": pass.request,
            });
            let text = frame.to_string();
            let Some(sent) = inner.daemon.host.personal_remote_send_current(&pass, || bridge.send(handle, text)) else {
                // A project or the link was turned off meanwhile: prepare it again.
                continue;
            };
            if sent.is_err() {
                return ConnEnd::Disconnected {
                    code: None,
                    synced_ok,
                    woke_from_sleep: false,
                };
            }

            let reply = match wait_for_reply(handle, req_id, ev_rx, timing.rpc_timeout, cancel_rx).await {
                ReplyOutcome::Reply(val) => val,
                ReplyOutcome::Cancelled => return ConnEnd::Cancelled,
                ReplyOutcome::Closed(code) => {
                    if code == Some(remote::close::SUPERSEDED) {
                        return ConnEnd::Superseded;
                    }
                    return ConnEnd::Disconnected {
                        code,
                        synced_ok,
                        woke_from_sleep: false,
                    };
                }
            };

            let Some(ok_val) = reply.get("ok").cloned() else {
                return ConnEnd::Disconnected {
                    code: None,
                    synced_ok,
                    woke_from_sleep: false,
                };
            };
            let response: MachineSyncResponse = match serde_json::from_value(ok_val) {
                Ok(r) => r,
                Err(_) => {
                    return ConnEnd::Disconnected {
                        code: None,
                        synced_ok,
                        woke_from_sleep: false,
                    };
                }
            };

            let server_has_more = response.more_stops || response.more_jobs;
            last_projects_hash = Some(pass.projects_hash);
            let confirmed_ids = response.confirmed_report_ids.clone();

            let apply_now = timing.now_ms();
            let apply_outcome = {
                let host = Arc::clone(&inner.daemon.host);
                let lid = spec.link_id.clone();
                match tokio::task::spawn_blocking(move || {
                    host.personal_remote_apply_at(&lid, response, apply_now)
                })
                .await
                {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(_)) | Err(_) => {
                        tracing::warn!(
                            link_id = %spec.link_id,
                            "machine carrier apply failed; treating as lost connection"
                        );
                        return ConnEnd::Disconnected {
                            code: None,
                            synced_ok: false,
                            woke_from_sleep: false,
                        };
                    }
                }
            };

            if !apply_outcome.stopped_job_ids.is_empty() {
                // Stopping a worker can take half a minute. The link keeps syncing meanwhile.
                let host = Arc::clone(&inner.daemon.host);
                let (lid, ids) = (spec.link_id.clone(), apply_outcome.stopped_job_ids.clone());
                inner.runtime.spawn(async move {
                    host.personal_remote_stop_local_tasks(&lid, &ids).await;
                });
            }
            if !apply_outcome.accepted_job_ids.is_empty()
                || apply_outcome.released_held
                || apply_outcome.unpaused
            {
                let host = Arc::clone(&inner.daemon.host);
                match tokio::task::spawn_blocking(move || {
                    host.personal_remote_process_inbox_at(apply_now)
                })
                .await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => {
                        tracing::warn!(
                            link_id = %spec.link_id,
                            "machine carrier process inbox failed: {err}"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            link_id = %spec.link_id,
                            "machine carrier process inbox panicked: {err}"
                        );
                    }
                }
            }
            let applied =
                apply_outcome.applied || apply_outcome.released_held || apply_outcome.unpaused;

            synced_ok = true;
            pending_confirmed_ids = confirmed_ids;

            inner.update_status(&spec.link_id, |s| {
                s.sync_passes = s.sync_passes.saturating_add(1);
            });

            if (applied || server_has_more || outbox_has_more)
                && immediate_passes < MAX_IMMEDIATE_PASSES
            {
                immediate_passes += 1;
                continue;
            }
            break;
        }

        // Wait for the next periodic sync, a local change wake, a disconnect, or cancellation.
        let wall_before = timing.now_ms();
        let mono_before = tokio::time::Instant::now();
        let sleep = tokio::time::sleep(timing.sync_interval);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = cancelled(cancel_rx) => return ConnEnd::Cancelled,
                _ = wake.notified() => break,
                _ = &mut sleep => break,
                ev = ev_rx.recv() => match ev {
                    None => {
                        let woke = detect_sleep_wake(wall_before, timing.now_ms(), mono_before.elapsed(), timing.sleep_jump);
                        return ConnEnd::Disconnected { code: None, synced_ok, woke_from_sleep: woke };
                    }
                    Some(v) if v.get("handle").and_then(Value::as_u64) == Some(handle) => {
                        if v.get("type").and_then(Value::as_str) == Some("closed") {
                            let code = v.get("code").and_then(Value::as_u64).and_then(|c| u32::try_from(c).ok());
                            if code == Some(remote::close::SUPERSEDED) {
                                return ConnEnd::Superseded;
                            }
                            let woke = detect_sleep_wake(wall_before, timing.now_ms(), mono_before.elapsed(), timing.sleep_jump);
                            return ConnEnd::Disconnected { code, synced_ok, woke_from_sleep: woke };
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        if detect_sleep_wake(wall_before, timing.now_ms(), mono_before.elapsed(), timing.sleep_jump) {
            continue 'sync;
        }
    }
}

enum OpenOutcome {
    Opened,
    Cancelled,
    Closed(Option<u32>),
}

async fn wait_for_open(
    handle: u64,
    ev_rx: &mut mpsc::UnboundedReceiver<Value>,
    timeout: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> OpenOutcome {
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = cancelled(cancel_rx) => return OpenOutcome::Cancelled,
            _ = &mut deadline => return OpenOutcome::Closed(None),
            ev = ev_rx.recv() => {
                let Some(v) = ev else { return OpenOutcome::Closed(None); };
                if v.get("handle").and_then(Value::as_u64) != Some(handle) {
                    continue;
                }
                match v.get("type").and_then(Value::as_str) {
                    Some("opened") => return OpenOutcome::Opened,
                    Some("closed") => {
                        let code = v.get("code").and_then(Value::as_u64).and_then(|c| u32::try_from(c).ok());
                        return OpenOutcome::Closed(code);
                    }
                    _ => {}
                }
            }
        }
    }
}

enum ReplyOutcome {
    Reply(Value),
    Cancelled,
    Closed(Option<u32>),
}

async fn wait_for_reply(
    handle: u64,
    expected_id: u64,
    ev_rx: &mut mpsc::UnboundedReceiver<Value>,
    timeout: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ReplyOutcome {
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            _ = cancelled(cancel_rx) => return ReplyOutcome::Cancelled,
            _ = &mut deadline => return ReplyOutcome::Closed(None),
            ev = ev_rx.recv() => {
                let Some(v) = ev else { return ReplyOutcome::Closed(None); };
                if v.get("handle").and_then(Value::as_u64) != Some(handle) {
                    continue;
                }
                match v.get("type").and_then(Value::as_str) {
                    Some("line") => {
                        let Some(raw) = v.get("line").and_then(Value::as_str) else { continue };
                        let Ok(parsed) = serde_json::from_str::<Value>(raw) else { continue };
                        if parsed.get("id").and_then(Value::as_u64) == Some(expected_id) {
                            return ReplyOutcome::Reply(parsed);
                        }
                    }
                    Some("closed") => {
                        let code = v.get("code").and_then(Value::as_u64).and_then(|c| u32::try_from(c).ok());
                        return ReplyOutcome::Closed(code);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Sleep for `delay`, returning `true` if a wall-clock sleep-wake jump occurred
/// so the caller should reset backoff and retry immediately.
async fn wait_delay(
    delay: Duration,
    timing: &CarrierTiming,
    cancel_rx: &mut watch::Receiver<bool>,
    wake: &Arc<Notify>,
) -> bool {
    let wall_before = timing.now_ms();
    let mono_before = tokio::time::Instant::now();
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = cancelled(cancel_rx) => return false,
            _ = wake.notified() => {
                if detect_sleep_wake(wall_before, timing.now_ms(), mono_before.elapsed(), timing.sleep_jump) {
                    return true;
                }
            }
            _ = &mut sleep => {
                return detect_sleep_wake(wall_before, timing.now_ms(), mono_before.elapsed(), timing.sleep_jump);
            }
        }
    }
}
