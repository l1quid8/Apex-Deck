//! Remote machine thread links, per-link keys, and Alfred-owned remote jobs.
//!
//! Alfred's host keeps the conversation, the `RemoteJob` record and the frozen
//! ceiling of Alfred's own limits. The machine that owns the project keeps its
//! own permission (`personal-machine.json`), its per-link private keys
//! (`personal-link-keys-v1.json`), and (in later steps) the execution thread.
//!
//! Remote jobs are stored on `PersonalAssistant.remote_jobs`, never in
//! `AssistantTasks` on Alfred's host, so Alfred's reply announcement and the
//! remote job commit in one atomic save and Alfred's local dispatcher never
//! tries to run a remote machine's job.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::assistant_tasks::{TaskDestination, TaskMode, TaskStatus};
use crate::personal::{now, MachineLink, OutsideSource, PersonalAssistant};
use crate::personal_settings::{AllowedRemoteProject, MachineAllow, RemoteProjectTools};
use crate::personal_workspace::{AssistantRef, ProjectRef};
use crate::Host;

/// A remote job not accepted within 24 hours expires on both ends.
pub const REMOTE_JOB_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// Maximum tolerated wall-clock skew between Alfred's host and a linked machine.
/// Beyond this bound neither end trusts the other's clock for first-time acceptance
/// or post-expiry acceptance claims.
pub const MAX_CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;

/// A linked machine counts as online if it synced within the last 20 seconds.
pub const MACHINE_ONLINE_WINDOW_MS: u64 = 20_000;

/// Persist `MachineLink.last_seen` to disk at most once per minute.
pub const MACHINE_LAST_SEEN_PERSIST_MS: u64 = 60_000;

/// Maximum wire frame size (bytes) accepted on a `Trust::Machine` connection.
pub const MACHINE_MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Maximum JSON payload budget (bytes) for one sync request or response,
/// leaving headroom below `MACHINE_MAX_FRAME_BYTES` for frame wrapper overhead.
pub const MACHINE_SYNC_JSON_BUDGET: usize = 900_000;

/// Maximum JSON size (bytes) of a single `RemoteJob` so it can always fit
/// inside a `MachineSyncResponse` within `MACHINE_SYNC_JSON_BUDGET`.
pub const MAX_SINGLE_REMOTE_JOB_BYTES: usize = MACHINE_SYNC_JSON_BUDGET - 4_096;

/// Minimum interval between rebuilding a link's cached remote projects catalog.
pub const REMOTE_PROJECTS_REBUILD_INTERVAL_MS: u64 = 5_000;

/// Maximum pending (unactivated) per-link keys kept on a machine at once.
const MAX_PENDING_LINK_KEYS: usize = 64;

/// Maximum remote projects a machine can enable for one assistant.
const MAX_REMOTE_PROJECTS: usize = 100;

/// Strict limits on every collection and text a linked machine can send.
/// Over any limit is refused, never silently truncated.
pub const MAX_SYNC_PROJECTS: usize = MAX_REMOTE_PROJECTS;
pub const MAX_SYNC_THREADS_PER_PROJECT: usize = 200;
pub const MAX_SYNC_AGENTS_PER_PROJECT: usize = 100;
pub const MAX_SYNC_WORKERS_PER_THREAD: usize = 32;
pub const MAX_SYNC_REPORTS: usize = 64;
pub const MAX_SYNC_JOBS_PER_RESPONSE: usize = 64;
pub const MAX_SYNC_STOPS_PER_RESPONSE: usize = 64;
pub const MAX_SYNC_CONFIRMED_IDS: usize = 128;
pub const MAX_SYNC_NAME_LEN: usize = 128;
pub const MAX_SYNC_TITLE_LEN: usize = 200;
pub const MAX_SYNC_REASON_LEN: usize = 1000;
pub const MAX_SYNC_REPORT_TEXT_LEN: usize = 16_000;

/// Authenticated identity of a linked machine looked up from its transport key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineLinkAuth {
    pub assistant_id: String,
    pub host_id: String,
    pub link_id: String,
    pub carrier_id: String,
    pub confined_epoch: Option<String>,
    pub name: String,
}

/// Live notifications for machine link revocation, takeover, and local permission changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineChange {
    /// A link on Alfred's host was unlinked or replaced.
    LinkRevoked {
        link_id: String,
        carrier_id: Option<String>,
    },
    /// A newer carrier connection superseded an older generation for `link_id`.
    ConnectionSuperseded {
        link_id: String,
        generation: u64,
    },
    /// Local `personal-machine.json` or link keys changed on this machine.
    LocalAllowChanged,
    /// Local `personal-remote-inbox-v1.json` changed on this machine.
    LocalInboxChanged {
        link_id: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CachedProjectsCatalog {
    pub(crate) projects: Vec<RemoteProjectInfo>,
    pub(crate) projects_hash: String,
    pub(crate) catalog_version: u64,
    pub(crate) built_at_ms: u64,
}

#[derive(Default)]
pub(crate) struct MachineLockState {
    pub(crate) next_generation: u64,
    pub(crate) active_generations: HashMap<String, u64>,
    pub(crate) last_seen_saved: HashMap<String, u64>,
    pub(crate) projects_cache: HashMap<String, CachedProjectsCatalog>,
    pub(crate) report_send_seq: u64,
    pub(crate) report_last_sent_seq: HashMap<(String, String), u64>,
}

type MachineChangeListener = std::sync::Arc<dyn Fn(&MachineChange) + Send + Sync>;

/// Host-local state for machine link permissions, keys, connection generations and sync/unlink serialization.
///
/// Full lock order: `machine_lock`, then `PERSONAL`, then `MONITORS`, then `assistant_tasks`,
/// then `project_memory`, then `last_seen`.
/// `last_seen` is always taken last and never held while calling anything else.
/// `personal_list` must never take `machine_lock`.
/// None of these locks may ever be held across an `.await`.
pub(crate) struct PersonalRemoteState {
    /// Serializes machine permission, key, disallow, unlink, generation and sync changes on this host.
    pub(crate) machine_lock: Mutex<MachineLockState>,
    /// Counts changes to what this machine allows. Held only to compare it and hand a frame to
    /// the connection, so nothing prepared before a change leaves after it.
    pub(crate) allow_version: Mutex<u64>,
    /// In-memory `last_seen` times per link id; always taken last and never held while calling anything else.
    pub(crate) last_seen: Mutex<HashMap<String, u64>>,
    /// Fresh per-boot nonce so accepted unstarted remote jobs stay held after a restart
    /// until a fresh sync confirms there is no stop.
    pub(crate) boot_nonce: String,
    /// Local tasks whose stop is being carried out right now, so a repeated stop starts no second one.
    pub(crate) stopping_tasks: Mutex<BTreeSet<String>>,
    /// Jobs stopped partway since this start of the service so a person's message could go in:
    /// the try that was stopped, and until when that message may still come. After that, or
    /// after a restart, nothing carries them on by itself.
    pub(crate) steered_tasks: Mutex<HashMap<String, (String, std::time::Instant)>>,
    /// Broadcast channel for revocation, takeover, and live carrier reload.
    pub(crate) changes: tokio::sync::broadcast::Sender<MachineChange>,
    /// Synchronous listeners invoked after `machine_lock` is released, so the carrier
    /// needs zero background tasks when nothing is linked.
    pub(crate) listeners: Mutex<Vec<MachineChangeListener>>,
    /// Counts full link lookups against `personal-assistants.json` (used in tests).
    pub(crate) link_lookups: std::sync::atomic::AtomicU64,
    /// Deterministic synchronization hooks for race tests (never compiled in production).
    #[cfg(test)]
    pub(crate) test_hooks: Mutex<HashMap<&'static str, Box<dyn FnOnce() + Send>>>,
    /// Deterministic crash-point switches for recovery tests (never compiled in production).
    #[cfg(test)]
    pub(crate) skip_inbox_save_after_create: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(crate) skip_inbox_save_after_claim: std::sync::atomic::AtomicBool,
}

impl Default for PersonalRemoteState {
    fn default() -> Self {
        let mut bytes = [0u8; 16];
        let _ = SystemRandom::new().fill(&mut bytes);
        let (changes, _) = tokio::sync::broadcast::channel(128);
        Self {
            machine_lock: Mutex::new(MachineLockState::default()),
            allow_version: Mutex::new(0),
            last_seen: Mutex::new(HashMap::new()),
            boot_nonce: hex_encode(&bytes),
            stopping_tasks: Mutex::new(BTreeSet::new()),
            steered_tasks: Mutex::new(HashMap::new()),
            changes,
            listeners: Mutex::new(Vec::new()),
            link_lookups: std::sync::atomic::AtomicU64::new(0),
            #[cfg(test)]
            test_hooks: Mutex::new(HashMap::new()),
            #[cfg(test)]
            skip_inbox_save_after_create: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            skip_inbox_save_after_claim: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// Two distinct sorts of "no" for delegated work:
/// - `Denied`: permanent refusal (permission removed, link gone, project unticked,
///   stop saved, hash/link mismatch, ceiling/mode/agent refusal, expired unstarted).
///   The job may not start, ever.
/// - `Wait`: temporary hold (offline, held after restart awaiting fresh sync,
///   Alfred paused, local assistant paused, local cost in flight). Must NEVER
///   cancel, refuse, or mark the job as failed.
/// - `DowngradeToProposal`: remote project moved from Full to Ask before first
///   start; the queued job becomes a proposal waiting for Start instead of failing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DelegationBlock {
    Denied(String),
    Wait(WaitReason),
    DowngradeToProposal(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitReason {
    AssistantPaused,
    AlfredPaused,
    HeldUntilFreshSync,
    /// The money it would spend may have been handed to other work since.
    LimitUnchecked,
    Offline,
    CostInFlight,
    /// This machine could not read or save its own data just now.
    LocalData,
}

impl WaitReason {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::AssistantPaused => "The owning assistant is paused.",
            Self::AlfredPaused => "The owning remote assistant is paused.",
            Self::HeldUntilFreshSync => {
                "Waiting for a fresh sync with Alfred after restart before starting."
            }
            Self::LimitUnchecked => {
                "This computer hasn't reached Alfred for a day, so it can't check his spending limit. The job starts once they are connected again."
            }
            Self::Offline => "Waiting for Alfred's host to reconnect.",
            Self::LocalData => "This machine could not read its saved data. It will try again.",
            Self::CostInFlight => {
                "Waiting for the current assistant reply or helper to finish and record its cost before reserving the daily budget."
            }
        }
    }
}

impl DelegationBlock {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Denied(reason) | Self::DowngradeToProposal(reason) => reason.clone(),
            Self::Wait(reason) => reason.message().to_owned(),
        }
    }
}

/// This machine's verified local permission + inbox authority for a remote-owned task.
/// Never synthesizes a `PersonalAssistant`.
#[derive(Clone, Debug)]
pub(crate) struct RemoteTaskOwner {
    pub allow: MachineAllow,
    pub project: AllowedRemoteProject,
    pub inbox_entry: RemoteInboxJob,
    pub ceiling: AlfredCeiling,
    pub alfred_paused: bool,
    /// When this machine last had an answer from Alfred on this link.
    pub reached_at: u64,
}

/// Resolved owner of a delegated task: either a real local `PersonalAssistant`
/// on this machine, or this machine's own verified permission for a remote one.
#[derive(Clone, Debug)]
pub(crate) enum DelegatedOwner {
    Local(PersonalAssistant),
    Remote(RemoteTaskOwner),
}

/// Public identity returned by `personal_link_key`. Never includes the secret key.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkKeyInfo {
    pub link_id: String,
    pub public_id: String,
    /// The asked-for command folder as this machine writes it. Alfred's host must
    /// save exactly this, or this machine refuses every command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Receipt returned by `personal_machine_disallow`.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DisallowReceipt {
    pub removed: bool,
    pub cancelled_tasks: Vec<String>,
    pub detached_tasks: Vec<String>,
}

/// One per-link Ed25519 key pair stored in this machine's protected ledger.
/// The private half (`secret_hex`) never leaves the daemon and is redacted from Debug.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalLinkKeyRecord {
    pub assistant_host_id: String,
    pub assistant_id: String,
    pub link_id: String,
    /// 64 lowercase hex characters: 32-byte Ed25519 seed (`iroh::SecretKey::from_bytes`).
    pub secret_hex: String,
    /// 64 lowercase hex characters: 32-byte Ed25519 public key (`iroh::EndpointId`).
    pub public_id: String,
    pub active: bool,
    pub created_at: u64,
}

impl std::fmt::Debug for PersonalLinkKeyRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalLinkKeyRecord")
            .field("assistant_host_id", &self.assistant_host_id)
            .field("assistant_id", &self.assistant_id)
            .field("link_id", &self.link_id)
            .field("secret_hex", &"[REDACTED]")
            .field("public_id", &self.public_id)
            .field("active", &self.active)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Protected ledger of per-link carrier keys on this machine.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalLinkKeys {
    #[serde(default)]
    pub keys: Vec<PersonalLinkKeyRecord>,
}

/// A remote project advertised by a linked machine on Alfred's host.
/// `cwd` is opaque plain text owned by that remote machine; Alfred's host
/// never calls `canonicalize`, `file_name` or `same_project_path` on it.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProjectInfo {
    pub workspace_id: String,
    pub cwd: String,
    pub name: String,
    pub tools: RemoteProjectTools,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<RemoteThreadInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<RemoteAgentInfo>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteThreadInfo {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<RemoteAgentInfo>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAgentInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub isolated_capable: bool,
}

/// Lifecycle state of a `RemoteJob` on Alfred's host.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteJobState {
    /// Never handed over to the remote machine.
    Waiting,
    /// Handed over at least once, no accept or refuse answer yet.
    Sent,
    /// The remote machine accepted it; `machine_status` carries that machine's job status.
    Accepted,
    /// Finished normally on the remote machine.
    Settled,
    /// Refused by the remote machine.
    Refused,
    /// Stopped after being sent or accepted.
    Stopped,
    /// Cancelled on Alfred's host before sending.
    Cancelled,
    /// Not accepted before `expires_at` (24 hours).
    Expired,
}

impl RemoteJobState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Settled | Self::Refused | Self::Stopped | Self::Cancelled | Self::Expired
        )
    }

    pub fn is_unaccepted(self) -> bool {
        matches!(self, Self::Waiting | Self::Sent)
    }
}

/// Alfred's own limits frozen at job creation. Full on the remote machine can
/// never override these: automatic start requires both sides, and recovery
/// may only tighten this ceiling.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AlfredCeiling {
    /// True only when Alfred's own standing access permits automatic start.
    #[serde(default)]
    pub auto_start: bool,
    /// True when Alfred's profile or the human restricted this job to read-only.
    #[serde(default)]
    pub read_only: bool,
    /// Alfred's local-only privacy setting.
    #[serde(default)]
    pub local_only: bool,
    /// `None` means any endpoint (subject to `local_only`). `Some(vec)` restricts
    /// to those lowercase endpoints (`Some([])` allows no endpoint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_endpoints: Option<Vec<String>>,
    /// Maximum number of workers permitted for this job.
    #[serde(default)]
    pub max_workers: usize,
    /// Exact worker ids frozen from the admitted destination.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_workers: Vec<String>,
    /// Alfred's daily budget ceiling in micros, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_limit_micros: Option<u64>,
    /// Spend limit reserved for this job in micros, if Alfred has a daily budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_limit_micros: Option<u64>,
    /// Local day start on Alfred's host for budget accounting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_day: Option<u64>,
    /// Whether unknown-cost models are allowed under Alfred's budget settings.
    #[serde(default)]
    pub unknown_cost_ok: bool,
    /// What a worker may not do without the user, from Alfred's Always ask
    /// list. A job without it never starts by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always_ask: Option<BTreeSet<crate::alfred::policy::Ask>>,
}

fn min_opt(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

fn is_local_endpoint(endpoint: &str) -> bool {
    if endpoint == "scripted" || endpoint == "localhost" {
        return true;
    }
    match endpoint
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => false,
    }
}

impl AlfredCeiling {
    pub fn from_assistant(
        assistant: &PersonalAssistant,
        mode: TaskMode,
        workers: &[String],
        standing_allowed: bool,
        budget_day: Option<u64>,
        spend_limit_micros: Option<u64>,
    ) -> Self {
        let profile_read_only = assistant.workspace_config_version.is_some()
            && assistant
                .profile
                .as_ref()
                .is_some_and(|p| p.access == apex_core::Access::Read);
        let read_only = profile_read_only || mode == TaskMode::ReadOnly;
        let auto_start = standing_allowed
            && crate::personal::permissions::full_access(assistant)
            && !assistant.paused
            && assistant.archived_at.is_none()
            // Starting work on the Always ask list stays a proposal, here as on Alfred's own machine.
            && !crate::alfred::policy::holds(assistant, crate::alfred::policy::Ask::Work)
            // No worker asks before each file it reads, so a person has to start the job.
            && !crate::alfred::policy::holds(assistant, crate::alfred::policy::Ask::Reading);
        let allowed_endpoints = if assistant.privacy.allowed_endpoints.is_empty() {
            None
        } else {
            Some(
                assistant
                    .privacy
                    .allowed_endpoints
                    .iter()
                    .map(|e| e.trim().to_lowercase())
                    .filter(|e| !e.is_empty())
                    .collect(),
            )
        };
        let max_workers = workers.len().min(10);
        Self {
            auto_start,
            read_only,
            local_only: assistant.privacy.local_only,
            allowed_endpoints,
            max_workers,
            allowed_workers: workers.iter().take(max_workers).cloned().collect(),
            daily_limit_micros: assistant.budget.daily_limit_micros,
            spend_limit_micros,
            budget_day,
            unknown_cost_ok: assistant.budget.unknown_cost_ok,
            always_ask: Some(crate::alfred::policy::worker_asks(assistant).into_iter().collect()),
        }
    }

    /// Combine with a newer ceiling during recovery: may ONLY tighten, never loosen.
    pub fn tighten(&self, other: &Self) -> Self {
        let allowed_endpoints = match (&self.allowed_endpoints, &other.allowed_endpoints) {
            (None, None) => None,
            (Some(a), None) => Some(a.clone()),
            (None, Some(b)) => Some(b.clone()),
            (Some(a), Some(b)) => Some(
                a.iter()
                    .filter(|e| b.iter().any(|x| x.eq_ignore_ascii_case(e)))
                    .cloned()
                    .collect(),
            ),
        };
        let max_workers = self.max_workers.min(other.max_workers);
        let allowed_workers = self
            .allowed_workers
            .iter()
            .filter(|w| other.allowed_workers.contains(w))
            .take(max_workers)
            .cloned()
            .collect();
        Self {
            auto_start: self.auto_start && other.auto_start,
            read_only: self.read_only || other.read_only,
            local_only: self.local_only || other.local_only,
            allowed_endpoints,
            max_workers,
            allowed_workers,
            daily_limit_micros: min_opt(self.daily_limit_micros, other.daily_limit_micros),
            spend_limit_micros: min_opt(self.spend_limit_micros, other.spend_limit_micros),
            budget_day: self.budget_day.or(other.budget_day),
            unknown_cost_ok: self.unknown_cost_ok && other.unknown_cost_ok,
            always_ask: match (&self.always_ask, &other.always_ask) {
                (Some(a), Some(b)) => Some(a | b),
                _ => None,
            },
        }
    }

    /// Automatic start on the remote machine requires BOTH Alfred's frozen
    /// ceiling AND Full on the remote machine's project, with Alfred not paused.
    pub fn may_auto_start(&self, machine_tools: RemoteProjectTools, alfred_paused: bool) -> bool {
        self.auto_start
            && self
                .always_ask
                .as_ref()
                .is_some_and(|asks| !asks.contains(&crate::alfred::policy::Ask::Reading))
            && machine_tools == RemoteProjectTools::Full
            && !alfred_paused
    }

    pub fn check_mode(&self, mode: TaskMode) -> Result<(), String> {
        if !matches!(mode, TaskMode::Isolated | TaskMode::ReadOnly) {
            return Err("Remote jobs only allow isolated or read-only mode.".into());
        }
        if self.read_only && mode != TaskMode::ReadOnly {
            return Err("Alfred's frozen ceiling only allows read-only work for this job.".into());
        }
        Ok(())
    }

    pub fn check_workers(&self, workers: &[String]) -> Result<(), String> {
        if workers.is_empty() || workers.len() > self.max_workers || workers.len() > 10 {
            return Err("Worker count exceeds Alfred's frozen worker limit.".into());
        }
        let mut seen = BTreeSet::new();
        for id in workers {
            if !seen.insert(id) {
                return Err("Duplicate worker ids are not allowed.".into());
            }
            if !self.allowed_workers.contains(id) {
                return Err(format!("Worker `{id}` is outside Alfred's frozen worker list."));
            }
        }
        Ok(())
    }

    pub fn check_worker_profile(&self, profile: &apex_core::ParticipantConfig) -> Result<(), String> {
        if !self.allowed_workers.iter().any(|w| w == profile.id.as_str()) {
            return Err(format!(
                "Worker `{}` is outside Alfred's frozen worker list.",
                profile.id
            ));
        }
        let host = crate::personal_worker::endpoint(profile);
        if self.local_only && !is_local_endpoint(&host) {
            return Err(format!(
                "Alfred's local-only mode forbids model endpoint {host}."
            ));
        }
        if let Some(allowed) = &self.allowed_endpoints {
            if !allowed.iter().any(|a| a.eq_ignore_ascii_case(&host)) {
                return Err(format!(
                    "{host} is not on Alfred's frozen list of allowed model endpoints."
                ));
            }
        }
        if (self.daily_limit_micros.is_some() || self.spend_limit_micros.is_some())
            && !self.unknown_cost_ok
            && matches!(profile.backend, apex_core::Backend::OpenAiCompatible { .. })
        {
            return Err(
                "This worker may not report cost, and Alfred's frozen budget does not allow unknown cost."
                    .into(),
            );
        }
        Ok(())
    }
}

/// Frozen remote delegation metadata saved inside `FrozenDelegation`.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrozenRemoteDelegation {
    pub link_id: String,
    pub ceiling: AlfredCeiling,
}

/// Typed result from personal handoff admission: either a local `AssistantTask`
/// or a `RemoteJob` saved on `PersonalAssistant.remote_jobs`.
#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HandoffOutcome {
    LocalTask {
        #[serde(rename = "taskId")]
        task_id: String,
        #[serde(rename = "taskRevision", default, skip_serializing_if = "Option::is_none")]
        task_revision: Option<u64>,
        #[serde(rename = "standingTrust", default)]
        standing_trust: bool,
    },
    RemoteJob {
        #[serde(rename = "jobId")]
        job_id: String,
        #[serde(rename = "hostId")]
        host_id: String,
        #[serde(rename = "linkId")]
        link_id: String,
    },
}

impl HandoffOutcome {
    pub fn id(&self) -> &str {
        match self {
            Self::LocalTask { task_id, .. } => task_id,
            Self::RemoteJob { job_id, .. } => job_id,
        }
    }
}

/// A remote thread job saved on Alfred's host (`PersonalAssistant.remote_jobs`).
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteJob {
    /// Stable id from `delegation_request_id`.
    pub id: String,
    pub link_id: String,
    pub host_id: String,
    pub project: ProjectRef,
    pub source_event_id: String,
    pub delegation_id: String,
    pub original_request: String,
    pub brief: String,
    pub destination: TaskDestination,
    pub mode: TaskMode,
    #[serde(default)]
    pub review_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_limit_micros: Option<u64>,
    pub created_at: u64,
    pub expires_at: u64,
    pub state: RemoteJobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Latest state/status snapshot revision from the remote machine.
    /// Kept strictly separate from result and question receipts.
    #[serde(default)]
    pub machine_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_requested_at: Option<u64>,
    /// Timestamp when the linked machine confirmed receiving the stop order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_confirmed_at: Option<u64>,
    /// Frozen Alfred-side limits; the remote machine may only tighten them.
    #[serde(default)]
    pub ceiling: AlfredCeiling,
    /// Local day start on Alfred's host when budget was reserved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_day: Option<u64>,
    /// When Alfred heard that this job had ended, so its cost counts on that day in whatever
    /// time zone he keeps by then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<u64>,
    /// Its computer was unlinked before the job had ended. It holds its share through the day
    /// of this moment, because that computer may start it until then (`UNREACHED_START_MS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unlinked_hold_until: Option<u64>,
    /// Actual reported cost from the remote machine once settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost_micros: Option<u64>,
    /// Count of remote turns whose cost wasn't reported.
    #[serde(default)]
    pub unknown_cost_turns: u64,
    /// The remote machine's own job status while `state == Accepted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_status: Option<TaskStatus>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub announcement_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<String>,
    /// Result receipt ids already delivered; independent of `machine_revision`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub delivered_result_ids: BTreeSet<String>,
    /// Question receipt ids already delivered; independent of `machine_revision`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub delivered_question_ids: BTreeSet<String>,
    /// Currently open worker question request ids for the active run; cleared
    /// when the job leaves `Accepted`/`NeedsYou` or moves to a new run.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub open_question_requests: BTreeSet<String>,
    /// Canonical SHA-256 of the immutable job payload, so a changed job under
    /// an already-used id is always detected and refused.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_hash: String,
}

/// Parameters for creating a new `RemoteJob`.
pub(crate) struct NewRemoteJob {
    pub id: String,
    pub link_id: String,
    pub host_id: String,
    pub project: ProjectRef,
    pub source_event_id: String,
    pub delegation_id: String,
    pub announcement_id: String,
    pub original_request: String,
    pub brief: String,
    pub destination: TaskDestination,
    pub mode: TaskMode,
    pub review_criteria: Vec<String>,
    pub ceiling: AlfredCeiling,
    pub budget_day: Option<u64>,
    pub spend_limit_micros: Option<u64>,
    pub created_at: u64,
}

/// Status snapshot update from a remote machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteStatusUpdate {
    pub revision: u64,
    pub state: RemoteJobState,
    pub machine_task_id: Option<String>,
    pub thread_id: Option<String>,
    pub run_id: Option<String>,
    pub machine_status: Option<TaskStatus>,
    pub accepted_at: Option<u64>,
    pub refusal_reason: Option<String>,
    pub reported_cost_micros: Option<u64>,
    pub unknown_cost_turns: Option<u64>,
}

impl RemoteJob {
    pub(crate) fn new(input: NewRemoteJob) -> Self {
        let expires_at = input.created_at.saturating_add(REMOTE_JOB_TTL_MS);
        let mut job = Self {
            id: input.id,
            link_id: input.link_id,
            host_id: input.host_id,
            project: input.project,
            source_event_id: input.source_event_id,
            delegation_id: input.delegation_id,
            original_request: input.original_request,
            brief: input.brief,
            destination: input.destination,
            mode: input.mode,
            review_criteria: input.review_criteria,
            spend_limit_micros: input.spend_limit_micros,
            created_at: input.created_at,
            expires_at,
            state: RemoteJobState::Waiting,
            sent_at: None,
            machine_task_id: None,
            thread_id: None,
            machine_revision: 0,
            run_id: None,
            stop_requested_at: None,
            stop_confirmed_at: None,
            ceiling: input.ceiling,
            budget_day: input.budget_day,
            settled_at: None,
            unlinked_hold_until: None,
            reported_cost_micros: None,
            unknown_cost_turns: 0,
            machine_status: None,
            announcement_id: input.announcement_id,
            accepted_at: None,
            refusal_reason: None,
            delivered_result_ids: BTreeSet::new(),
            delivered_question_ids: BTreeSet::new(),
            open_question_requests: BTreeSet::new(),
            content_hash: String::new(),
        };
        job.content_hash = job.compute_content_hash();
        job
    }

    /// Hold a job that is about to be handed over to what Alfred's settings allow
    /// now. It may only get stricter. `Ok(false)`: an earlier copy already went
    /// out with wider limits, and a saved id never carries a changed job.
    /// `left_today` is the budget day and what is left of its limit without this job's share.
    pub(crate) fn take_current_limits(
        &mut self,
        assistant: &PersonalAssistant,
        left_today: Option<(u64, u64)>,
    ) -> Result<bool, String> {
        let waiting = self.state == RemoteJobState::Waiting;
        let left_today = left_today.filter(|_| waiting);
        if left_today.is_some_and(|(_, left)| left == 0) {
            return Err("Today's daily spending limit is used up or reserved by other jobs.".into());
        }
        // A pause only holds a job back; it takes no permission away.
        let resumed = PersonalAssistant { paused: false, ..assistant.clone() };
        let live = AlfredCeiling::from_assistant(
            &resumed,
            self.mode,
            &self.destination.workers,
            true,
            None,
            left_today.map(|(_, left)| left),
        );
        let mut limits = self.ceiling.tighten(&live);
        if let Some((day, _)) = left_today {
            // It is reserved on the day it goes out.
            limits.budget_day = Some(day);
        }
        if limits == self.ceiling {
            return Ok(true);
        }
        if !waiting {
            return Ok(false);
        }
        if limits.check_mode(self.mode).is_err() {
            return Err("Alfred can only read now, and this job makes changes.".into());
        }
        self.spend_limit_micros = min_opt(self.spend_limit_micros, limits.spend_limit_micros);
        self.budget_day = limits.budget_day;
        self.ceiling = limits;
        self.content_hash = self.compute_content_hash();
        Ok(true)
    }

    /// Check that this single job can fit inside one sync answer frame.
    pub fn check_fits_wire_budget(&self) -> Result<(), String> {
        let size = json_byte_len(self);
        if size > MAX_SINGLE_REMOTE_JOB_BYTES {
            return Err(format!(
                "This remote job is too large to send to the linked machine ({size} bytes; maximum is {MAX_SINGLE_REMOTE_JOB_BYTES} bytes). Shorten the request or brief and try again."
            ));
        }
        Ok(())
    }

    /// Canonical SHA-256 of the job's immutable definition.
    pub fn compute_content_hash(&self) -> String {
        let payload = serde_json::to_vec(&(
            &self.id,
            &self.link_id,
            &self.host_id,
            &self.project,
            &self.source_event_id,
            &self.delegation_id,
            &self.original_request,
            &self.brief,
            &self.destination,
            self.mode,
            &self.review_criteria,
            &self.ceiling,
            self.spend_limit_micros,
            self.created_at,
            self.expires_at,
        ))
        .unwrap_or_default();
        format!("sha256:{:x}", Sha256::digest(payload))
    }

    /// Returns Ok(()) only if `other` has the exact same immutable content.
    pub fn verify_same_content(&self, other: &Self) -> Result<(), String> {
        if self.id != other.id || self.compute_content_hash() != other.compute_content_hash() {
            return Err("A changed remote job cannot reuse an existing job id.".into());
        }
        Ok(())
    }

    /// True if this job matches the immutable fields of a handoff request.
    pub fn matches_handoff(
        &self,
        project: &ProjectRef,
        source_event_id: &str,
        brief: &str,
        destination: &TaskDestination,
        mode: TaskMode,
    ) -> bool {
        self.project == *project
            && self.source_event_id == source_event_id
            && self.brief == brief
            && self.destination == *destination
            && self.mode == mode
    }

    /// It was handed over, and nobody has said since whether it started.
    pub fn outcome_unknown(&self) -> bool {
        self.state == RemoteJobState::Expired
            && self.sent_at.is_some()
            && self.accepted_at.is_none()
            && self.stop_confirmed_at.is_none()
    }

    /// Whether this job counts against the daily limit for the day that started at `day`. One
    /// that hasn't ended holds its share whatever the day, because it can still spend it. Only
    /// moments are compared: a midnight moves when Alfred's time zone changes.
    fn counts_on(&self, day: u64) -> bool {
        let Some(reserved) = self.budget_day else { return false };
        if let Some(until) = self.unlinked_hold_until {
            return day <= until;
        }
        !self.state.is_terminal() || self.outcome_unknown() || day <= self.settled_at.unwrap_or(reserved)
    }

    /// Whether a transition from `self.state` to `next` is valid.
    /// `Sent -> Settled` is permitted when `accepted_at` is present and before `expires_at`
    /// (enforced in `apply_status_update`), so a lost `accepted` reply cannot wedge a finished job.
    pub fn can_transition_to(&self, next: RemoteJobState) -> bool {
        use RemoteJobState::*;
        match (self.state, next) {
            (Waiting, Sent | Cancelled | Expired) => true,
            (Sent, Accepted | Settled | Refused | Stopped | Expired) => true,
            (Accepted, Accepted | Settled | Stopped) => true,
            _ => false,
        }
    }

    /// Mark the job handed over to the remote machine. Refuses expired or stopped jobs.
    pub fn mark_sent(&mut self, at: u64) -> Result<(), String> {
        if self.stop_requested_at.is_some() {
            return Err("Stop was already requested for this remote job.".into());
        }
        if at >= self.expires_at {
            if self.state.is_unaccepted() {
                self.state = RemoteJobState::Expired;
            }
            return Err("This remote job expired before it could be accepted.".into());
        }
        match self.state {
            RemoteJobState::Waiting => {
                self.state = RemoteJobState::Sent;
                self.sent_at = Some(at);
                Ok(())
            }
            RemoteJobState::Sent => {
                self.sent_at.get_or_insert(at);
                Ok(())
            }
            _ => Err(format!("Cannot send remote job in state {:?}.", self.state)),
        }
    }

    /// Request stopping this job on Alfred's host.
    /// `Waiting` cancels at once; `Sent` and `Accepted` record `stop_requested_at`.
    pub fn request_stop(&mut self, at: u64) -> Result<bool, String> {
        match self.state {
            RemoteJobState::Waiting => {
                self.state = RemoteJobState::Cancelled;
                self.stop_requested_at.get_or_insert(at);
                Ok(true)
            }
            RemoteJobState::Sent | RemoteJobState::Accepted => {
                self.stop_requested_at.get_or_insert(at);
                Ok(false)
            }
            // It may have started there, so the machine has to answer.
            RemoteJobState::Expired if self.outcome_unknown() => {
                self.stop_requested_at.get_or_insert(at);
                Ok(false)
            }
            _ => Ok(true),
        }
    }

    /// Apply a latest-state snapshot update from the remote machine.
    /// Older revisions (`update.revision <= self.machine_revision`) are ignored
    /// so latest state never regresses. Result and question receipts are tracked
    /// separately and are NEVER blocked by `machine_revision`.
    /// On error, `self` is left completely untouched so a bad update can never
    /// advance `machine_revision` or block subsequent valid updates.
    pub fn apply_status_update(&mut self, update: RemoteStatusUpdate) -> Result<bool, String> {
        if update.revision <= self.machine_revision {
            return Ok(false);
        }
        let check_pre_expiry = |accepted_at: Option<u64>, sent_at: Option<u64>, expires_at: u64| -> Result<u64, String> {
            let t = accepted_at.ok_or("Acceptance timestamp is required for this transition.")?;
            if t >= expires_at {
                return Err("Remote acceptance timestamp is past job expiry.".into());
            }
            if sent_at.is_some_and(|s| t.saturating_add(MAX_CLOCK_SKEW_MS) < s) {
                return Err("Remote acceptance timestamp precedes when the job was sent.".into());
            }
            Ok(t)
        };
        // After expiry, a job may never be accepted for the first time,
        // though a receipt proving acceptance BEFORE `expires_at` is allowed.
        let next_state = if self.state == RemoteJobState::Expired {
            check_pre_expiry(self.accepted_at.or(update.accepted_at), self.sent_at, self.expires_at)?;
            if matches!(
                update.state,
                RemoteJobState::Accepted | RemoteJobState::Settled | RemoteJobState::Stopped
            ) {
                update.state
            } else {
                return Ok(false);
            }
        } else {
            if !self.can_transition_to(update.state) {
                return Err(format!(
                    "Invalid remote job transition from {:?} to {:?}.",
                    self.state, update.state
                ));
            }
            if self.state == RemoteJobState::Sent && update.state == RemoteJobState::Settled {
                check_pre_expiry(self.accepted_at.or(update.accepted_at), self.sent_at, self.expires_at)?;
            } else if matches!(
                update.state,
                RemoteJobState::Accepted | RemoteJobState::Settled | RemoteJobState::Stopped
            ) && self.accepted_at.is_none()
            {
                if let Some(t) = update.accepted_at {
                    check_pre_expiry(Some(t), self.sent_at, self.expires_at)?;
                }
            }
            update.state
        };
        let prev_run_id = self.run_id.clone();
        self.state = next_state;
        self.machine_revision = update.revision;
        if let Some(task_id) = update.machine_task_id {
            self.machine_task_id = Some(task_id);
        }
        if let Some(thread_id) = update.thread_id {
            self.thread_id = Some(thread_id);
        }
        if let Some(run_id) = update.run_id {
            self.run_id = Some(run_id);
        }
        if let Some(status) = update.machine_status {
            self.machine_status = Some(status);
        }
        if self.state != RemoteJobState::Accepted
            || self.machine_status != Some(TaskStatus::NeedsYou)
            || self.run_id != prev_run_id
        {
            self.open_question_requests.clear();
        }
        if let Some(accepted_at) = update.accepted_at {
            self.accepted_at.get_or_insert(accepted_at);
        }
        if let Some(reason) = update.refusal_reason {
            self.refusal_reason = Some(reason);
        }
        if let Some(cost) = update.reported_cost_micros {
            self.reported_cost_micros = Some(cost);
        }
        if let Some(unknown) = update.unknown_cost_turns {
            self.unknown_cost_turns = self.unknown_cost_turns.max(unknown);
        }
        Ok(true)
    }

    /// Record a result receipt independently of `machine_revision`.
    /// Returns `Ok(true)` the first time this receipt is seen (even if its
    /// source revision was older than `self.machine_revision`), `Ok(false)` on duplicate.
    pub fn record_result_receipt(
        &mut self,
        receipt_id: &str,
        accepted_at: Option<u64>,
    ) -> Result<bool, String> {
        if receipt_id.trim().is_empty() {
            return Err("Result receipt id is required.".into());
        }
        if matches!(
            self.state,
            RemoteJobState::Waiting | RemoteJobState::Cancelled | RemoteJobState::Refused
        ) {
            return Err("Cannot record a result for a job that was never sent or was refused.".into());
        }
        // After expiry, only a receipt from a job accepted before `expires_at` may be recorded.
        if self.state == RemoteJobState::Expired {
            let known_accepted = self.accepted_at.or(accepted_at);
            if !known_accepted.is_some_and(|t| t < self.expires_at) {
                return Err("Cannot record a result for an expired unaccepted job.".into());
            }
        }
        Ok(self.delivered_result_ids.insert(receipt_id.to_owned()))
    }

    /// Record a question receipt independently of `machine_revision`.
    /// Returns `Ok(true)` the first time this question receipt is seen, `Ok(false)` on duplicate.
    pub fn record_question_receipt(
        &mut self,
        receipt_id: &str,
        accepted_at: Option<u64>,
    ) -> Result<bool, String> {
        if receipt_id.trim().is_empty() {
            return Err("Question receipt id is required.".into());
        }
        if matches!(
            self.state,
            RemoteJobState::Waiting | RemoteJobState::Cancelled | RemoteJobState::Refused
        ) {
            return Err("Cannot record a question for a job that was never sent or was refused.".into());
        }
        if self.state == RemoteJobState::Expired {
            let known_accepted = self.accepted_at.or(accepted_at);
            if !known_accepted.is_some_and(|t| t < self.expires_at) {
                return Err("Cannot record a question for an expired unaccepted job.".into());
            }
        }
        Ok(self.delivered_question_ids.insert(receipt_id.to_owned()))
    }
}

/// Expiry guard shared by both ends: after `job.expires_at`, an existing
/// receipt may still be reported, but the job may NEVER be created for the
/// first time.
pub fn check_remote_job_expiry(
    job: &RemoteJob,
    existing_receipt: bool,
    now_ms: u64,
) -> Result<(), String> {
    if existing_receipt {
        return Ok(());
    }
    if now_ms >= job.expires_at {
        return Err("This remote job expired before it was accepted, so it will not be created.".into());
    }
    Ok(())
}

/// Validate a remote path as plain text without calling filesystem path APIs.
/// Accepts POSIX absolute paths (`/a/b`), Windows drive paths (`C:\a`, `D:/a`),
/// Windows verbatim paths (`\\?\C:\a`, `\\?\UNC\server\share\a`), and Windows
/// UNC paths (`\\server\share\a`).
pub fn is_valid_remote_absolute_path(path: &str) -> bool {
    if path.is_empty() || path.len() > 4096 || path.bytes().any(|b| b == 0) || path.chars().any(char::is_control) {
        return false;
    }
    if path.starts_with('/') {
        return true;
    }
    fn is_win_drive(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
    }
    fn is_unc_tail(s: &str) -> bool {
        let Some((server, rest)) = s.split_once('\\') else { return false };
        if server.is_empty() || matches!(server, "." | ".." | "?") || server.contains('/') {
            return false;
        }
        let share = rest.split('\\').next().unwrap_or("");
        !share.is_empty() && !matches!(share, "." | "..") && !share.contains('/')
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            return is_unc_tail(unc);
        }
        return is_win_drive(rest);
    }
    if is_win_drive(path) {
        return true;
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        return is_unc_tail(rest);
    }
    false
}

/// True when `id` is a valid 64-character lowercase hex iroh endpoint ID.
pub fn is_valid_endpoint_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// True when `id` is a valid bounded link identifier.
pub fn is_valid_link_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id == id.trim()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn bounded_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value == value.trim()
        && !value.chars().any(char::is_control)
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode_32(hex: &str) -> Result<[u8; 32], String> {
    if hex.len() != 64 {
        return Err("Key must be 64 hex characters.".into());
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| "Key must be valid hexadecimal.".to_string())?;
    }
    Ok(out)
}

/// Generate a fresh random link id (32 hex) and Ed25519 keypair whose public id
/// matches `iroh::SecretKey::from_bytes(&seed).public().to_string()`.
pub(crate) fn generate_link_keypair() -> Result<(String, String, String), String> {
    let rng = SystemRandom::new();
    let mut link_bytes = [0u8; 16];
    rng.fill(&mut link_bytes)
        .map_err(|_| "Could not generate link id.")?;
    let mut seed = [0u8; 32];
    rng.fill(&mut seed)
        .map_err(|_| "Could not generate link key.")?;
    let keypair = Ed25519KeyPair::from_seed_unchecked(&seed)
        .map_err(|_| "Could not derive Ed25519 public key.")?;
    let link_id = hex_encode(&link_bytes);
    let secret_hex = hex_encode(&seed);
    let public_id = hex_encode(keypair.public_key().as_ref());
    Ok((link_id, secret_hex, public_id))
}

/// Look up an allowed remote project on `assistant.machines` by plain text
/// exact identity (never calling `canonicalize` or `same_project_path`).
pub fn find_remote_project<'a>(
    assistant: &'a PersonalAssistant,
    project: &ProjectRef,
) -> Option<(&'a MachineLink, &'a RemoteProjectInfo)> {
    if project.host_id == assistant.host_id {
        return None;
    }
    if !is_valid_remote_absolute_path(&project.cwd) {
        return None;
    }
    let link = assistant.machines.iter().find(|m| {
        m.host_id == project.host_id && m.link_id.as_deref().is_some_and(is_valid_link_id)
    })?;
    let rp = link
        .projects
        .iter()
        .find(|p| p.workspace_id == project.workspace_id && p.cwd == project.cwd)?;
    Some((link, rp))
}

/// Project display name for a remote project, taken strictly from what the
/// remote machine sent (never calling `Path::file_name` on a remote path).
pub fn remote_project_label(assistant: &PersonalAssistant, project: &ProjectRef) -> String {
    find_remote_project(assistant, project)
        .map(|(_, rp)| rp.name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| project.workspace_id.clone())
}

/// Machine display name for a remote host id on `assistant`.
pub fn remote_machine_name(assistant: &PersonalAssistant, host_id: &str) -> String {
    assistant
        .machines
        .iter()
        .find(|m| m.host_id == host_id)
        .map(|m| m.name.clone())
        .unwrap_or_else(|| host_id.to_owned())
}

/// Total daily budget currently committed or spent by remote jobs for `day`.
pub fn remote_budget_committed(
    assistant: &PersonalAssistant,
    day: u64,
    exclude_job_id: Option<&str>,
) -> u64 {
    assistant
        .remote_jobs
        .iter()
        .filter(|job| exclude_job_id != Some(job.id.as_str()) && job.counts_on(day))
        .map(|job| {
            if job.unlinked_hold_until.is_some() {
                return job.spend_limit_micros.unwrap_or(0).max(job.reported_cost_micros.unwrap_or(0));
            }
            if matches!(
                job.state,
                RemoteJobState::Cancelled | RemoteJobState::Expired | RemoteJobState::Refused
            ) && !job.outcome_unknown()
            {
                return 0;
            }
            if matches!(job.state, RemoteJobState::Stopped | RemoteJobState::Settled)
                && job.reported_cost_micros.is_none()
                && job.unknown_cost_turns == 0
                && (job.accepted_at.is_none() || job.run_id.is_none())
            {
                return 0;
            }
            if matches!(job.state, RemoteJobState::Settled | RemoteJobState::Stopped)
                && job.unknown_cost_turns == 0
            {
                if let Some(cost) = job.reported_cost_micros {
                    return cost;
                }
            }
            let reserved = job.spend_limit_micros.unwrap_or(0);
            if job.unknown_cost_turns > 0 {
                reserved.max(job.reported_cost_micros.unwrap_or(0))
            } else {
                reserved
            }
        })
        .fold(0u64, u64::saturating_add)
}

// Alfred's lines for remote machine jobs — one place for every message and notice.

/// Format a saved machine link name for prose ("on your PC", "on Studio Mac", "on the PC").
/// Adds "your " only for bare generic machine nouns (PC, Mac, MacBook, laptop)
/// that do not already begin with "the ", "my ", or "your ".
pub fn machine_phrase(name: &str) -> String {
    let cleaned = clean_inline_label(name, MAX_SYNC_NAME_LEN);
    if cleaned.is_empty() {
        return "that machine".into();
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower.starts_with("the ") || lower.starts_with("my ") || lower.starts_with("your ") {
        return cleaned;
    }
    if matches!(lower.as_str(), "pc" | "mac" | "macbook" | "laptop") {
        return format!("your {cleaned}");
    }
    cleaned
}

/// Sentence-start version of `machine_phrase` ("Your PC", "Your MacBook", "Studio Mac", "The PC").
pub fn machine_subject(name: &str) -> String {
    let phrase = machine_phrase(name);
    for prefix in ["your ", "the ", "my "] {
        if let Some(rest) = phrase.strip_prefix(prefix) {
            let mut chars = prefix.chars();
            let cap = chars.next().unwrap().to_uppercase();
            return format!("{cap}{}{rest}", chars.as_str());
        }
    }
    phrase
}

/// Flatten a label to one bounded line and neutralize quoted-evidence markers.
fn clean_inline_label(raw: &str, max_chars: usize) -> String {
    let single: String = raw
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\r' | '\n' | '\t') { ' ' } else { c })
        .collect();
    let mut collapsed = single.split_whitespace().collect::<Vec<_>>().join(" ");
    while collapsed.contains("<<<") {
        collapsed = collapsed.replace("<<<", "< < <");
    }
    while collapsed.contains(">>>") {
        collapsed = collapsed.replace(">>>", "> > >");
    }
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        format!(
            "{}…",
            collapsed
                .chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
                .trim_end()
        )
    }
}

/// Shorten and strip markdown and line breaks from a job title before placing it in bold.
pub fn clean_job_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter_map(|c| {
            if c.is_control() || matches!(c, '\r' | '\n' | '\t' | '_') {
                Some(' ')
            } else if matches!(c, '*' | '`' | '~' | '[' | ']' | '<' | '>' | '\\') {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    let trimmed = cleaned.trim_start_matches('#');
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "this job".into();
    }
    const MAX_TITLE_CHARS: usize = 80;
    if collapsed.chars().count() <= MAX_TITLE_CHARS {
        collapsed
    } else {
        format!(
            "{}…",
            collapsed
                .chars()
                .take(MAX_TITLE_CHARS - 1)
                .collect::<String>()
                .trim_end()
        )
    }
}

fn clean_outside_reason(raw: &str, max_chars: usize) -> String {
    let cleaned = clean_inline_label(raw, max_chars);
    if cleaned.is_empty() {
        "The machine gave no reason.".into()
    } else {
        cleaned
    }
}

fn join_list_names(names: &[String], last: &str) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., end] => format!("{} {last} {end}", rest.join(", ")),
    }
}

/// Clean title for a remote job: explicit thread title when present, else original request/brief.
pub(crate) fn remote_job_title(assistant: &PersonalAssistant, job: &RemoteJob) -> String {
    let explicit = if job.destination.new_thread {
        job.destination
            .new_thread_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    } else {
        job.destination.thread_id.as_deref().and_then(|tid| {
            find_remote_project(assistant, &job.project)
                .and_then(|(_, rp)| rp.threads.iter().find(|t| t.id == tid))
                .map(|t| t.title.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
    };
    let raw = explicit
        .as_deref()
        .or_else(|| {
            let req = job.original_request.trim();
            (!req.is_empty()).then_some(req)
        })
        .unwrap_or(job.brief.as_str());
    clean_job_title(raw)
}

fn remote_worker_names(assistant: &PersonalAssistant, job: &RemoteJob) -> String {
    let rp = find_remote_project(assistant, &job.project).map(|(_, rp)| rp);
    let names: Vec<String> = job
        .destination
        .workers
        .iter()
        .map(|id| {
            let resolved = rp
                .and_then(|proj| {
                    proj.agents
                        .iter()
                        .find(|a| a.id == *id)
                        .map(|a| a.name.as_str())
                        .or_else(|| {
                            proj.threads
                                .iter()
                                .flat_map(|t| t.workers.iter())
                                .find(|w| w.id == *id)
                                .map(|w| w.name.as_str())
                        })
                })
                .unwrap_or(id.as_str());
            clean_inline_label(resolved, 60)
        })
        .filter(|s| !s.is_empty())
        .collect();
    if names.is_empty() {
        "an agent".into()
    } else {
        join_list_names(&names, "and")
    }
}

/// One line per saved remote job. Never claims a job started when the project
/// is on Ask first (or Always ask holds work) or the machine is offline.
pub(crate) fn remote_job_start_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    online: bool,
) -> String {
    let title = remote_job_title(assistant, job);
    let project = clean_inline_label(&remote_project_label(assistant, &job.project), MAX_SYNC_NAME_LEN);
    let machine_raw = remote_machine_name(assistant, &job.host_id);
    let place = machine_phrase(&machine_raw);
    let subject = machine_subject(&machine_raw);
    let workers = remote_worker_names(assistant, job);
    let will_auto_start = find_remote_project(assistant, &job.project)
        .is_some_and(|(_, rp)| job.ceiling.may_auto_start(rp.tools, assistant.paused));
    match (online, will_auto_start) {
        (true, true) => {
            format!("Starting **{title}** in {project} on {place} with {workers}.")
        }
        (true, false) => {
            format!("**{title}** in {project} is waiting on {place}. Open Deck there and press Start.")
        }
        (false, true) => {
            format!(
                "**{title}** in {project} with {workers}. {subject} is offline. This starts when it's back. If that takes more than 24 hours, I'll ask you again."
            )
        }
        (false, false) => {
            format!(
                "**{title}** in {project} is waiting on {place}. {subject} is offline. Open Deck there and press Start when it's back. If that takes more than 24 hours, I'll ask you again."
            )
        }
    }
}

/// Stopping on a remote machine while waiting for confirmation.
pub(crate) fn remote_job_stopping_line(machine_name: &str) -> String {
    format!("Stopping on {}.", machine_phrase(machine_name))
}

/// Stopping on multiple remote machines while waiting for confirmation.
pub(crate) fn remote_jobs_stopping_line(machine_names: &[String]) -> String {
    let places: Vec<String> = machine_names.iter().map(|m| machine_phrase(m)).collect();
    format!("Stopping on {}.", join_list_names(&places, "and"))
}

/// Posted once when the remote machine confirms a requested stop.
pub(crate) fn remote_job_stopped_line(machine_name: &str) -> String {
    format!("Stopped on {}.", machine_phrase(machine_name))
}

/// A remote job cancelled before it was ever sent to the machine.
pub(crate) fn remote_job_cancelled_line() -> String {
    "Cancelled. It never started.".into()
}

/// Refused by the remote machine (or blocked by stricter limits).
/// The refusal reason is outside text: cleaned, bounded, and posted via the outside-text path.
pub(crate) fn remote_job_refused_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    machine_name: &str,
) -> String {
    let subject = machine_subject(machine_name);
    let title = remote_job_title(assistant, job);
    let reason = clean_outside_reason(job.refusal_reason.as_deref().unwrap_or(""), 400);
    format!("{subject} didn't start **{title}**: {reason}")
}

/// Expired after 24 hours without acceptance.
pub(crate) fn remote_job_expired_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    machine_name: &str,
) -> String {
    let title = remote_job_title(assistant, job);
    let place = machine_phrase(machine_name);
    if job.outcome_unknown() {
        return format!("I sent **{title}** to {place} but never heard whether it started. Check Deck there before you ask for it again.");
    }
    format!("**{title}** waited 24 hours for {place}, so I didn't start it. Want me to try again?")
}

/// The machine came back and confirmed that a job it was sent never started.
fn remote_job_never_started_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    machine_name: &str,
) -> String {
    let title = remote_job_title(assistant, job);
    let place = machine_phrase(machine_name);
    format!("**{title}** never started on {place}. Want me to try again?")
}

/// Notice wording for `alfred::interruptions::remote_job_report`.
pub(crate) fn remote_job_notice_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    machine_name: &str,
    outcome: TaskStatus,
) -> Option<(&'static str, String, bool)> {
    let (prefix, words, urgent) = match outcome {
        TaskStatus::NeedsYou => ("remote-needs", "needs you", true),
        TaskStatus::Failed | TaskStatus::Interrupted => ("remote-failed", "didn't finish", true),
        TaskStatus::ReadyForReview | TaskStatus::Done => ("remote-done", "is done", false),
        _ => return None,
    };
    let project = clean_inline_label(&remote_project_label(assistant, &job.project), MAX_SYNC_NAME_LEN);
    let place = machine_phrase(machine_name);
    let asked = clean_job_title(&job.original_request);
    Some((prefix, format!("A job in {project} on {place} {words}: {asked}"), urgent))
}

/// Notice wording for a worker question on another machine.
pub(crate) fn remote_job_question_notice_line(
    assistant: &PersonalAssistant,
    job: &RemoteJob,
    machine_name: &str,
) -> String {
    let project = clean_inline_label(&remote_project_label(assistant, &job.project), MAX_SYNC_NAME_LEN);
    let place = machine_phrase(machine_name);
    format!("A worker in {project} on {place} has a question for you. Open Deck on {place}.")
}

/// Expire every unaccepted remote job (`Waiting` AND `Sent`) past `expires_at`.
/// Posts Alfred's follow-up question once per job and returns the earliest
/// upcoming `expires_at` among remaining unaccepted jobs.
pub(crate) fn expire_remote_jobs(assistant: &mut PersonalAssistant, at: u64) -> Option<u64> {
    let mut expired_ids: Vec<(String, String)> = Vec::new();
    let mut next_due: Option<u64> = None;
    for job in &mut assistant.remote_jobs {
        if !job.state.is_unaccepted() {
            continue;
        }
        if at >= job.expires_at {
            job.state = RemoteJobState::Expired;
            expired_ids.push((job.id.clone(), job.source_event_id.clone()));
        } else {
            next_due = Some(next_due.map_or(job.expires_at, |cur| cur.min(job.expires_at)));
        }
    }
    for (job_id, source_event_id) in expired_ids {
        let ledger_key = format!("remote-expired:{job_id}");
        if !assistant.delegated_result_receipts.insert(ledger_key) {
            continue;
        }
        let Some(text) = assistant
            .remote_jobs
            .iter()
            .find(|j| j.id == job_id)
            .map(|job| {
                let machine = remote_machine_name(assistant, &job.host_id);
                remote_job_expired_line(assistant, job, &machine)
            })
        else {
            continue;
        };
        assistant.post(
            "assistant",
            "update",
            text.clone(),
            Some(job_id.clone()),
            Some(source_event_id),
            at,
        );
        crate::personal_worker::notify::notify(
            assistant,
            text,
            Some(job_id.clone()),
            false,
            format!("remote-expired:{job_id}"),
            at,
        );
    }
    next_due
}

/// Say in the conversation that a job won't run, and why. The reason may come
/// from the other machine, so it is outside text. True when a notice was saved.
fn tell_refused(assistant: &mut PersonalAssistant, job_id: &str, machine: &str, at: u64) -> bool {
    let Some((text, source)) = assistant
        .remote_jobs
        .iter()
        .find(|j| j.id == job_id)
        .map(|job| (remote_job_refused_line(assistant, job, machine), job.source_event_id.clone()))
    else {
        return false;
    };
    crate::personal_worker::delegation_reports::post(
        assistant,
        text,
        job_id.to_owned(),
        source,
        at,
    );
    crate::alfred::interruptions::remote_job_report(
        assistant, job_id, machine, "refused", Some(TaskStatus::Failed), at,
    )
}

/// Apply the stops a machine confirmed, ONLY for this link's own jobs. An id that is unknown
/// or belongs elsewhere is ignored without failing the sync or leaking ownership. A job in
/// `held` has a status still to be judged, so its stop is confirmed on a later sync.
#[allow(clippy::too_many_arguments)]
fn apply_stop_confirmations(
    assistant: &mut PersonalAssistant,
    link_id: &str,
    host_id: &str,
    machine: &str,
    confirmed: &[String],
    held: &BTreeSet<String>,
    acked: &mut Vec<String>,
    at: u64,
) -> bool {
    let mut wake = false;
    for stop_id in confirmed.iter().filter(|id| !held.contains(*id)) {
        if !acked.contains(stop_id) {
            acked.push(stop_id.clone());
        }
        let Some(job) = assistant
            .remote_jobs
            .iter_mut()
            .find(|j| j.id == *stop_id && j.link_id == link_id && j.host_id == host_id)
        else {
            continue;
        };
        if job.outcome_unknown() {
            job.stop_confirmed_at = Some(at);
            if job.stop_requested_at.is_some() {
                wake |= tell_stopped(assistant, link_id, stop_id, machine, at);
                continue;
            }
            let (id, source) = (job.id.clone(), job.source_event_id.clone());
            let Some(job) = assistant.remote_jobs.iter().find(|j| j.id == id) else { continue };
            let text = remote_job_never_started_line(assistant, job, machine);
            assistant.post("assistant", "update", text.clone(), Some(id.clone()), Some(source), at);
            wake |= crate::personal_worker::notify::notify(
                assistant,
                text,
                Some(id.clone()),
                false,
                format!("remote-never-started:{id}"),
                at,
            );
        } else if job.stop_requested_at.is_some() {
            job.stop_confirmed_at.get_or_insert(at);
            if job.state == RemoteJobState::Sent {
                job.state = RemoteJobState::Stopped;
                wake |= tell_stopped(assistant, link_id, stop_id, machine, at);
            }
        }
    }
    wake
}

/// Confirm once in the conversation that a requested stop completed on the remote machine.
/// Guarded by `delegated_result_receipts` so repeated syncs and restarts never repost it.
fn tell_stopped(
    assistant: &mut PersonalAssistant,
    link_id: &str,
    job_id: &str,
    machine: &str,
    at: u64,
) -> bool {
    let Some(source) = assistant
        .remote_jobs
        .iter()
        .find(|j| j.id == job_id)
        .map(|job| job.source_event_id.clone())
    else {
        return false;
    };
    let ledger_key = format!("remote-stopped:{link_id}:{job_id}");
    if !assistant.delegated_result_receipts.insert(ledger_key) {
        return false;
    }
    let text = remote_job_stopped_line(machine);
    assistant.post(
        "assistant",
        "update",
        text.clone(),
        Some(job_id.to_owned()),
        Some(source),
        at,
    );
    crate::personal_worker::notify::notify(
        assistant,
        text,
        Some(job_id.to_owned()),
        false,
        format!("remote-stopped:{job_id}"),
        at,
    )
}

/// Stop/cancel remote jobs created for a stopped reply event (`personal_voice.rs`
/// and `reconcile_personal_handoff_announcements`).
pub(crate) fn cancel_unstarted_remote_jobs_for_event(
    assistant: &mut PersonalAssistant,
    event_id: &str,
    at: u64,
) -> usize {
    let mut count = 0;
    for job in assistant
        .remote_jobs
        .iter_mut()
        .filter(|job| job.source_event_id == event_id && !job.state.is_terminal())
    {
        match job.state {
            RemoteJobState::Waiting => {
                job.state = RemoteJobState::Cancelled;
                job.stop_requested_at.get_or_insert(at);
                count += 1;
            }
            RemoteJobState::Sent => {
                if job.stop_requested_at.is_none() {
                    job.stop_requested_at = Some(at);
                    count += 1;
                }
            }
            RemoteJobState::Accepted => {
                let unstarted = job.run_id.is_none()
                    && matches!(
                        job.machine_status,
                        None | Some(
                            TaskStatus::Proposed | TaskStatus::NeedsClarification | TaskStatus::Queued
                        )
                    );
                if unstarted && job.stop_requested_at.is_none() {
                    job.stop_requested_at = Some(at);
                    count += 1;
                }
            }
            _ => {}
        }
    }
    count
}

/// Settle non-terminal remote jobs for a host that was unlinked (or re-linked
/// with a different `link_id`).
pub(crate) fn settle_remote_jobs_for_unlinked_host(
    assistant: &mut PersonalAssistant,
    host_id: &str,
    keep_link_id: Option<&str>,
    at: u64,
) {
    // Nobody is left to say what became of these. That computer may start one for up to a day
    // after it last reached this one, so their money stays put for longer than that, with room
    // for a clock change or two clocks that differ.
    let until = at.saturating_add(UNREACHED_START_MS + UNREACHED_START_MS / 2);
    for job in assistant.remote_jobs.iter_mut().filter(|job| {
        job.host_id == host_id
            && (matches!(job.state, RemoteJobState::Sent | RemoteJobState::Accepted) || job.outcome_unknown())
            && keep_link_id.is_none_or(|keep| job.link_id != keep)
    }) {
        job.unlinked_hold_until = Some(until);
    }
    for job in assistant.remote_jobs.iter_mut().filter(|job| {
        job.host_id == host_id
            && job.outcome_unknown()
            && keep_link_id.is_none_or(|keep| job.link_id != keep)
    }) {
        job.stop_confirmed_at = Some(at);
    }
    for job in assistant.remote_jobs.iter_mut().filter(|job| {
        job.host_id == host_id
            && !job.state.is_terminal()
            && keep_link_id.is_none_or(|keep| job.link_id != keep)
    }) {
        match job.state {
            RemoteJobState::Waiting => {
                job.state = RemoteJobState::Cancelled;
                job.stop_requested_at.get_or_insert(at);
            }
            RemoteJobState::Sent | RemoteJobState::Accepted => {
                job.state = RemoteJobState::Stopped;
                job.stop_requested_at.get_or_insert(at);
                job.refusal_reason
                    .get_or_insert_with(|| "The machine was unlinked.".into());
            }
            _ => {}
        }
    }
}

/// Durable disposition of a remote job on the project machine (`personal-remote-inbox-v1.json`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteInboxDisposition {
    /// Validated and accepted. Step 5 will create the thread / start execution once not held.
    Accepted,
    /// Refused by this machine.
    Refused,
    /// Stopped (either before arriving or after acceptance).
    Stopped,
}

/// One remote job record persisted in `personal-remote-inbox-v1.json` on the project machine.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInboxJob {
    pub link_id: String,
    pub assistant_host_id: String,
    pub assistant_id: String,
    pub job_id: String,
    pub content_hash: String,
    pub disposition: RemoteInboxDisposition,
    /// Monotonic latest-state revision reported to Alfred's host (`machine_revision`).
    pub revision: u64,
    /// Latest revision confirmed by Alfred's host.
    #[serde(default)]
    pub confirmed_revision: u64,
    /// Latest status revision rejected by Alfred's host; kept in inbox and never re-sent.
    #[serde(default)]
    pub rejected_revision: u64,
    /// Job's own expiry timestamp from Alfred's host, used for safe post-expiry pruning.
    #[serde(default)]
    pub expires_at: u64,
    pub reported_state: RemoteJobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal_reason: Option<String>,
    /// Step 5 seam: local execution metadata populated once Step 5 starts work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_status: Option<TaskStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost_micros: Option<u64>,
    #[serde(default)]
    pub unknown_cost_turns: u64,
    pub project: ProjectRef,
    pub mode: TaskMode,
    pub tools: RemoteProjectTools,
    /// True after a restart for any accepted job that has not started (`run_id.is_none()`),
    /// cleared only after a fresh sync on this boot confirms there is no stop for it.
    #[serde(default)]
    pub held_until_fresh_sync: bool,
    /// Its project was turned off here after it was accepted. What it writes stays on this
    /// machine, also if the project is turned on again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    /// The start problem it had when it ended for Alfred, by when that was noted. Whatever a
    /// later try here runs into is this machine's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_problem: Option<u64>,
    /// Step 5 seam: true once Step 5 has created the thread / started execution.
    #[serde(default)]
    pub started: bool,
    /// Per-boot nonce recorded when accepted or refreshed by a live sync on this boot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_boot_id: Option<String>,
    /// Whole verified `RemoteJob` saved in the same save that accepts it, so job
    /// creation and authority rechecks survive restarts. Cleared when finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<RemoteJob>,
    /// Receipt ids already queued for this job so confirmed receipts are never
    /// re-queued after restart or repeat reconciliation.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub queued_receipt_ids: BTreeSet<String>,
    pub updated_at: u64,
}

/// Durable stop tombstone persisted even when the stopped `job_id` has not been seen yet,
/// so a late or reordered copy of that job can never start.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStopTombstone {
    pub link_id: String,
    pub job_id: String,
    pub stopped_at: u64,
    #[serde(default)]
    pub confirmed: bool,
    /// Job's own `expires_at` when known; unknown jobs prune at `stopped_at + REMOTE_JOB_TTL_MS + MAX_CLOCK_SKEW_MS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

/// Unconfirmed result or question receipt queued on the project machine.
/// Tracked completely independently of latest-state `revision`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePendingReceipt {
    pub link_id: String,
    pub report: MachineSyncReport,
    /// True once Alfred's host rejected this receipt; kept in inbox and never re-sent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rejected: bool,
    /// When this receipt was rejected (fallback pruning anchor when no job entry exists).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected_at: Option<u64>,
}

impl RemoteInboxJob {
    pub(crate) fn prune_after_ms(&self) -> u64 {
        let base = if self.expires_at > 0 {
            self.expires_at
        } else {
            self.updated_at.saturating_add(REMOTE_JOB_TTL_MS)
        };
        base.saturating_add(MAX_CLOCK_SKEW_MS)
    }

    /// It failed before its first try, so a person here can still try it again.
    fn may_retry_start(&self) -> bool {
        self.reported_state == RemoteJobState::Settled
            && self.machine_status == Some(TaskStatus::Failed)
            && !self.started
            && self.run_id.is_none()
    }

    pub(crate) fn is_finished(&self) -> bool {
        // A stop that is still ending its worker is not finished yet.
        self.disposition == RemoteInboxDisposition::Refused || self.reported_state.is_terminal()
    }

    pub(crate) fn last_revision_settled(&self) -> bool {
        self.confirmed_revision.max(self.rejected_revision) >= self.revision
    }
}

/// Protected durable inbox saved in `personal-remote-inbox-v1.json` on the project machine.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalRemoteInbox {
    #[serde(default)]
    pub jobs: Vec<RemoteInboxJob>,
    #[serde(default)]
    pub stopped_jobs: Vec<RemoteStopTombstone>,
    #[serde(default)]
    pub pending_receipts: Vec<RemotePendingReceipt>,
    #[serde(default)]
    pub alfred_paused: BTreeMap<String, bool>,
    /// When each link last had an answer from Alfred, to within `REACHED_SAVE_MS`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reached_at: BTreeMap<String, u64>,
}

/// How long after its last contact with Alfred this machine may still start a job that spends
/// his money. Alfred holds the job's share this long after an unlink.
const UNREACHED_START_MS: u64 = 24 * 60 * 60 * 1000;

/// How long a job stopped partway for a person's message waits for that message.
const STEER_WAIT: std::time::Duration = std::time::Duration::from_secs(2 * 60);
const REACHED_SAVE_MS: u64 = 10 * 60 * 1000;

/// One report sent by a linked machine inside `personal_machine_sync`.
/// Latest-state `Status` snapshots are strictly separate from `Result` and `Question` receipts.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum MachineSyncReport {
    Status {
        report_id: String,
        job_id: String,
        revision: u64,
        state: RemoteJobState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine_task_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        machine_status: Option<TaskStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accepted_at: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refusal_reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reported_cost_micros: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unknown_cost_turns: Option<u64>,
    },
    Result {
        report_id: String,
        job_id: String,
        receipt_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accepted_at: Option<u64>,
        /// How that run ended; none when the job couldn't start.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<TaskStatus>,
        text: String,
    },
    Question {
        report_id: String,
        job_id: String,
        receipt_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accepted_at: Option<u64>,
        text: String,
    },
}

impl MachineSyncReport {
    pub fn report_id(&self) -> &str {
        match self {
            Self::Status { report_id, .. }
            | Self::Result { report_id, .. }
            | Self::Question { report_id, .. } => report_id,
        }
    }

    pub fn job_id(&self) -> &str {
        match self {
            Self::Status { job_id, .. }
            | Self::Result { job_id, .. }
            | Self::Question { job_id, .. } => job_id,
        }
    }

    pub fn receipt_id(&self) -> Option<&str> {
        match self {
            Self::Status { .. } => None,
            Self::Result { receipt_id, .. } | Self::Question { receipt_id, .. } => {
                Some(receipt_id)
            }
        }
    }
}

pub(crate) fn remote_result_receipt_id(job_id: &str, task_id: &str, run_id: &str) -> String {
    let payload = serde_json::to_vec(&("result", job_id, task_id, run_id)).unwrap_or_default();
    let hex = hex_encode(&Sha256::digest(payload)[..16]);
    format!("res:{hex}")
}

pub(crate) fn remote_start_problem_receipt_id(
    job_id: &str,
    task_id: &str,
    at_ms: Option<u64>,
) -> String {
    let payload = serde_json::to_vec(&("start", job_id, task_id, at_ms)).unwrap_or_default();
    let hex = hex_encode(&Sha256::digest(payload)[..16]);
    format!("start:{hex}")
}

pub(crate) fn remote_question_receipt_id(
    job_id: &str,
    task_id: &str,
    run_id: &str,
    request_id: &str,
) -> String {
    let payload =
        serde_json::to_vec(&("question", job_id, task_id, run_id, request_id)).unwrap_or_default();
    let hex = hex_encode(&Sha256::digest(payload)[..16]);
    format!("q:{hex}")
}

fn redact_pem_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN ") {
        out.push_str(&rest[..start]);
        let after_begin = &rest[start..];
        if let Some(end_marker) = after_begin.find("-----END ") {
            let after_end = &after_begin[end_marker..];
            let block_end = after_end
                .find('\n')
                .map(|nl| end_marker + nl + 1)
                .unwrap_or(after_begin.len());
            out.push_str("[redacted secret]");
            rest = &after_begin[block_end..];
        } else {
            out.push_str("[redacted secret]");
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn replace_case_aware(text: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return text.to_owned();
    }
    #[cfg(windows)]
    {
        let hay_lower = text.to_ascii_lowercase();
        let needle_lower = needle.to_ascii_lowercase();
        if hay_lower.len() != text.len() {
            return text.replace(needle, replacement);
        }
        let mut out = String::with_capacity(text.len());
        let mut idx = 0;
        while let Some(pos) = hay_lower[idx..].find(&needle_lower) {
            let abs = idx + pos;
            if text.is_char_boundary(abs) && text.is_char_boundary(abs + needle.len()) {
                out.push_str(&text[idx..abs]);
                out.push_str(replacement);
                idx = abs + needle.len();
            } else {
                break;
            }
        }
        out.push_str(&text[idx..]);
        out
    }
    #[cfg(not(windows))]
    {
        text.replace(needle, replacement)
    }
}

fn path_is_inside_allowed(candidate: &str, allowed_norm: &str) -> bool {
    if allowed_norm.is_empty() {
        return false;
    }
    let cand_norm = candidate.replace('\\', "/");
    let cand_trimmed = cand_norm.trim_end_matches('/');
    let allow_trimmed = allowed_norm.trim_end_matches('/');
    if allow_trimmed.is_empty() {
        return false;
    }
    #[cfg(windows)]
    let (c_cmp, a_cmp) = (
        cand_trimmed.to_ascii_lowercase(),
        allow_trimmed.to_ascii_lowercase(),
    );
    #[cfg(not(windows))]
    let (c_cmp, a_cmp) = (cand_trimmed.to_owned(), allow_trimmed.to_owned());
    c_cmp == a_cmp
        || c_cmp
            .strip_prefix(&a_cmp)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn looks_like_absolute_path_token(core: &str) -> bool {
    let b = core.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return true;
    }
    if core.starts_with(r"\\") && core.len() >= 4 {
        return true;
    }
    if let Some(rest) = core.strip_prefix('/') {
        if rest.is_empty() || rest.starts_with('/') {
            return false;
        }
        let first = rest.split('/').next().unwrap_or("");
        if first.is_empty()
            || !first
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        {
            return false;
        }
        // Only real top-level folders: "/api/users" is a web address, not a path.
        matches!(
            first,
            "etc"
                | "var"
                | "tmp"
                | "Users"
                | "home"
                | "root"
                | "private"
                | "opt"
                | "Volumes"
                | "mnt"
                | "Library"
                | "Applications"
                | "System"
                | "usr"
                | "proc"
                | "srv"
                | "data"
                | "run"
                | "bin"
                | "sbin"
                | "nix"
                | "media"
                | "Network"
                | "sys"
                | "dev"
        )
    } else {
        false
    }
}

fn is_secret_token(core: &str) -> bool {
    let has_tail = |prefix: &str, min_tail: usize| -> bool {
        core.strip_prefix(prefix).is_some_and(|tail| {
            tail.len() >= min_tail
                && tail
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    };
    has_tail("sk-ant-", 12)
        || has_tail("sk-proj-", 12)
        || has_tail("sk-", 20)
        || has_tail("ghp_", 16)
        || has_tail("gho_", 16)
        || has_tail("ghu_", 16)
        || has_tail("ghs_", 16)
        || has_tail("github_pat_", 16)
        || has_tail("xoxb-", 16)
        || has_tail("xoxp-", 16)
        || has_tail("AIza", 20)
        || has_tail("AKIA", 16)
}

fn scrub_token_value(val: &str, allowed_norm: &str, prev_was_bearer: bool) -> String {
    let lead_len = val
        .bytes()
        .take_while(|&b| matches!(b, b'"' | b'\'' | b'`' | b'(' | b'[' | b'{'))
        .count();
    let rest = &val[lead_len..];
    let trail_len = rest
        .bytes()
        .rev()
        .take_while(|&b| {
            matches!(
                b,
                b'"' | b'\'' | b'`' | b')' | b']' | b'}' | b',' | b';' | b'.' | b':' | b'!' | b'?'
            )
        })
        .count();
    let core_end = rest.len().saturating_sub(trail_len);
    let lead = &val[..lead_len];
    let core = &rest[..core_end];
    let tail = &rest[core_end..];
    if core.is_empty() {
        return val.to_owned();
    }
    if prev_was_bearer
        && core.len() >= 20
        && core.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=')
        })
    {
        return format!("{lead}[redacted secret]{tail}");
    }
    if is_secret_token(core) {
        return format!("{lead}[redacted secret]{tail}");
    }
    if let Some(file_path) = core.strip_prefix("file://") {
        let stripped = if file_path.len() >= 4
            && file_path.starts_with('/')
            && file_path.as_bytes()[1].is_ascii_alphabetic()
            && file_path.as_bytes()[2] == b':'
        {
            &file_path[1..]
        } else {
            file_path
        };
        if !path_is_inside_allowed(stripped, allowed_norm) {
            return format!("{lead}[outside path]{tail}");
        }
    } else if looks_like_absolute_path_token(core) && !path_is_inside_allowed(core, allowed_norm) {
        return format!("{lead}[outside path]{tail}");
    }
    val.to_owned()
}

fn scrub_outside_paths_and_secrets(
    text: &str,
    data_dir: &str,
    allowed_project_cwd: &str,
    worktree_path: Option<&str>,
) -> String {
    let mut cleaned = redact_pem_blocks(text);
    if let Some(wt) = worktree_path.filter(|w| !w.trim().is_empty()) {
        cleaned = replace_case_aware(&cleaned, wt, "[worktree]");
        let wt_slash = wt.replace('\\', "/");
        if wt_slash != wt {
            cleaned = replace_case_aware(&cleaned, &wt_slash, "[worktree]");
        }
    }
    if !data_dir.trim().is_empty() {
        cleaned = replace_case_aware(&cleaned, data_dir, "[local path]");
        let dd_slash = data_dir.replace('\\', "/");
        if dd_slash != data_dir {
            cleaned = replace_case_aware(&cleaned, &dd_slash, "[local path]");
        }
    }
    let allowed_norm = allowed_project_cwd.replace('\\', "/");
    let mut out = String::with_capacity(cleaned.len());
    let mut prev_was_bearer = false;
    let mut iter = cleaned.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        if ch.is_whitespace() {
            let mut end = start + ch.len_utf8();
            while let Some(&(idx, next_ch)) = iter.peek() {
                if next_ch.is_whitespace() {
                    end = idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            if cleaned[start..end].contains('\n') {
                prev_was_bearer = false;
            }
            out.push_str(&cleaned[start..end]);
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(idx, next_ch)) = iter.peek() {
            if !next_ch.is_whitespace() {
                end = idx + next_ch.len_utf8();
                iter.next();
            } else {
                break;
            }
        }
        let token = &cleaned[start..end];
        if let Some((lhs, rhs)) = token.split_once('=') {
            if !lhs.is_empty()
                && !rhs.is_empty()
                && lhs
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                let scrubbed_rhs = scrub_token_value(rhs, &allowed_norm, false);
                out.push_str(lhs);
                out.push('=');
                out.push_str(&scrubbed_rhs);
                prev_was_bearer = false;
                continue;
            }
        }
        let scrubbed = scrub_token_value(token, &allowed_norm, prev_was_bearer);
        out.push_str(&scrubbed);
        prev_was_bearer = token
            .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | ':' | ','))
            .eq_ignore_ascii_case("bearer");
    }
    out
}

/// Arguments for `personal_machine_sync`. Deliberately carries NO `linkId`, `hostId`,
/// `assistantId`, or `carrierId`: `deny_unknown_fields` refuses any attempt to supply them.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineSyncRequest {
    /// Sent only when the project list changed since the previous pass on this connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<RemoteProjectInfo>>,
    /// True when threads were dropped from the end of `projects` to stay within the wire budget.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub projects_shortened: bool,
    /// Unconfirmed status snapshots, result receipts, and question receipts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<MachineSyncReport>,
    /// Stop job ids this machine has durably tombstoned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed_stop_ids: Vec<String>,
    /// Project machine's wall clock in ms, for bounded clock-skew validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_ms: Option<u64>,
}

/// A stop order returned by Alfred's host in `MachineSyncResponse`.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineSyncStop {
    pub job_id: String,
    pub stop_requested_at: u64,
}

/// Answer returned by Alfred's host for `personal_machine_sync`.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MachineSyncResponse {
    #[serde(default)]
    pub stops: Vec<MachineSyncStop>,
    /// True when additional stops were left out due to count or size budget.
    /// While true, no held job is released, no new job is offered/accepted, and
    /// no stop record is marked confirmed merely because it is missing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more_stops: bool,
    #[serde(default)]
    pub jobs: Vec<RemoteJob>,
    /// True when additional waiting/sent jobs remain for an immediate next pass.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more_jobs: bool,
    #[serde(default)]
    pub confirmed_report_ids: Vec<String>,
    /// Report ids permanently refused (unknown/other-link job or invalid transition/receipt).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_report_ids: Vec<String>,
    /// Stop ids from the request's `confirmedStopIds` that this sync processed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acked_stop_ids: Vec<String>,
    pub alfred_paused: bool,
    pub server_now_ms: u64,
}

/// Output of `Host::personal_remote_outbox`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteOutboxPass {
    pub request: MachineSyncRequest,
    pub projects_hash: String,
    /// True when reports or confirmed stop ids were deferred for count or size budget
    /// and the carrier should run an immediate next pass.
    pub has_more: bool,
    /// What this machine allowed when the pass was made, for `personal_remote_send_current`.
    pub allow_version: u64,
}

/// Output of `Host::personal_remote_apply`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteApplyOutcome {
    pub applied: bool,
    /// Step 5 seam: newly accepted job ids (not held) ready for thread creation / execution in Step 5.
    pub accepted_job_ids: Vec<String>,
    pub refused_job_ids: Vec<String>,
    pub stopped_job_ids: Vec<String>,
    pub rejected_changed_job_ids: Vec<String>,
    /// True when a complete fresh sync cleared at least one restart hold on this link.
    pub released_held: bool,
    /// True when `alfred_paused` moved from true to false on this link.
    pub unpaused: bool,
}

/// Shorten `text` to at most `max_bytes` UTF-8 bytes on a valid character boundary,
/// stripping disallowed control characters and trimming outer whitespace.
pub(crate) fn shorten_utf8_bytes(text: &str, max_bytes: usize, allow_newlines: bool) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_control() && !(allow_newlines && matches!(c, '\n' | '\r' | '\t')) {
            continue;
        }
        if out.is_empty() && c.is_whitespace() {
            continue;
        }
        if out.len() + c.len_utf8() > max_bytes {
            break;
        }
        out.push(c);
    }
    while out.chars().last().is_some_and(char::is_whitespace) {
        out.pop();
    }
    out
}

/// Exact serialized JSON length in bytes without allocating a string.
pub(crate) fn json_byte_len<T: Serialize + ?Sized>(value: &T) -> usize {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    match serde_json::to_writer(&mut counter, value) {
        Ok(()) => counter.0,
        Err(_) => usize::MAX,
    }
}

/// Shorten `projects` to fit within `budget` JSON bytes by dropping threads from the end.
/// Returns `true` if anything was dropped.
fn shorten_projects_to_budget(projects: &mut Vec<RemoteProjectInfo>, budget: usize) -> bool {
    let mut cur_bytes = json_byte_len(projects);
    if cur_bytes <= budget {
        return false;
    }
    let mut shortened = false;
    for project in projects.iter_mut().rev() {
        while cur_bytes > budget {
            let Some(dropped) = project.threads.pop() else {
                break;
            };
            cur_bytes = cur_bytes.saturating_sub(json_byte_len(&dropped) + 1);
            shortened = true;
        }
        if cur_bytes <= budget {
            break;
        }
    }
    // Re-measure exactly and drop any remaining threads from the end if rounding left us over.
    while json_byte_len(projects) > budget {
        if let Some(project) = projects.iter_mut().rev().find(|p| !p.threads.is_empty()) {
            project.threads.pop();
            shortened = true;
        } else if let Some(project) = projects.iter_mut().rev().find(|p| !p.agents.is_empty()) {
            project.agents.pop();
            shortened = true;
        } else if projects.pop().is_some() {
            shortened = true;
        } else {
            break;
        }
    }
    shortened
}

/// Shared rule deciding whether a saved thread belongs to `project` (already validated and
/// canonicalized by `validate_project_identity`). Used by both `build_remote_projects_catalog`
/// and `validate_incoming_remote_job`, so anything offered is accepted. Work starts only in a
/// thread with a folder, so a chat without one is never offered.
fn thread_belongs_to_project(saved: &crate::storage::SavedRoom, project: &ProjectRef) -> bool {
    saved
        .cwd
        .as_deref()
        .and_then(|cwd| std::path::Path::new(cwd).canonicalize().ok())
        .as_deref()
        == Some(std::path::Path::new(&project.cwd))
}

/// Whether one folder is the other or holds it.
pub(crate) fn folders_overlap(a: &str, b: &str) -> bool {
    let full = |p: &str| {
        std::path::Path::new(p).canonicalize().unwrap_or_else(|_| std::path::PathBuf::from(p))
    };
    let (a, b) = (full(a), full(b));
    a.starts_with(&b) || b.starts_with(&a)
}

fn validate_plain_label(value: &str, max_len: usize, field: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max_len || value.chars().any(char::is_control) {
        return Err(format!("{field} is empty, contains control characters, or exceeds the limit."));
    }
    Ok(())
}

fn validate_report_text(value: &str, max_len: usize, field: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max_len {
        return Err(format!("{field} is empty or exceeds the size limit."));
    }
    if value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(format!("{field} contains disallowed control characters."));
    }
    Ok(())
}

/// Strictly validate all counts, ids, paths, and text lengths in a `MachineSyncRequest`.
/// Over any limit is refused immediately, never silently truncated.
pub fn validate_sync_request(request: &MachineSyncRequest) -> Result<(), String> {
    if let Some(projects) = &request.projects {
        if projects.len() > MAX_SYNC_PROJECTS {
            return Err(format!(
                "Too many projects in sync request (max {MAX_SYNC_PROJECTS})."
            ));
        }
        let mut seen_projects = BTreeSet::new();
        for p in projects {
            if !bounded_id(&p.workspace_id) {
                return Err("Invalid project workspace id in sync request.".into());
            }
            if !is_valid_remote_absolute_path(&p.cwd) {
                return Err("Invalid project path in sync request.".into());
            }
            validate_plain_label(&p.name, MAX_SYNC_NAME_LEN, "Project name")?;
            if !seen_projects.insert((p.workspace_id.as_str(), p.cwd.as_str())) {
                return Err("Duplicate project entry in sync request.".into());
            }
            if p.threads.len() > MAX_SYNC_THREADS_PER_PROJECT {
                return Err(format!(
                    "Too many threads for one project (max {MAX_SYNC_THREADS_PER_PROJECT})."
                ));
            }
            for t in &p.threads {
                if !bounded_id(&t.id) {
                    return Err("Invalid thread id in sync request.".into());
                }
                validate_plain_label(&t.title, MAX_SYNC_TITLE_LEN, "Thread title")?;
                if t.workers.len() > MAX_SYNC_WORKERS_PER_THREAD {
                    return Err(format!(
                        "Too many workers in one thread (max {MAX_SYNC_WORKERS_PER_THREAD})."
                    ));
                }
                for w in &t.workers {
                    if !bounded_id(&w.id) {
                        return Err("Invalid thread worker id in sync request.".into());
                    }
                    validate_plain_label(&w.name, MAX_SYNC_NAME_LEN, "Worker name")?;
                }
            }
            if p.agents.len() > MAX_SYNC_AGENTS_PER_PROJECT {
                return Err(format!(
                    "Too many agents for one project (max {MAX_SYNC_AGENTS_PER_PROJECT})."
                ));
            }
            for a in &p.agents {
                if !bounded_id(&a.id) {
                    return Err("Invalid agent id in sync request.".into());
                }
                validate_plain_label(&a.name, MAX_SYNC_NAME_LEN, "Agent name")?;
            }
        }
    }
    if request.reports.len() > MAX_SYNC_REPORTS {
        return Err(format!(
            "Too many reports in sync request (max {MAX_SYNC_REPORTS})."
        ));
    }
    for report in &request.reports {
        if !bounded_id(report.report_id()) || !bounded_id(report.job_id()) {
            return Err("Invalid report id or job id in sync request.".into());
        }
        match report {
            MachineSyncReport::Status {
                machine_task_id,
                thread_id,
                run_id,
                refusal_reason,
                ..
            } => {
                if let Some(id) = machine_task_id {
                    if !bounded_id(id) {
                        return Err("Invalid machine task id in status report.".into());
                    }
                }
                if let Some(id) = thread_id {
                    if !bounded_id(id) {
                        return Err("Invalid thread id in status report.".into());
                    }
                }
                if let Some(id) = run_id {
                    if !bounded_id(id) {
                        return Err("Invalid run id in status report.".into());
                    }
                }
                if let Some(reason) = refusal_reason {
                    validate_report_text(reason, MAX_SYNC_REASON_LEN, "Refusal reason")?;
                }
            }
            MachineSyncReport::Result {
                receipt_id,
                run_id,
                text,
                ..
            } => {
                if !bounded_id(receipt_id) {
                    return Err("Invalid result receipt id.".into());
                }
                if let Some(id) = run_id {
                    if !bounded_id(id) {
                        return Err("Invalid run id in result report.".into());
                    }
                }
                validate_report_text(text, MAX_SYNC_REPORT_TEXT_LEN, "Result report text")?;
            }
            MachineSyncReport::Question {
                receipt_id,
                run_id,
                thread_id,
                request_id,
                text,
                ..
            } => {
                if !bounded_id(receipt_id) {
                    return Err("Invalid question receipt id.".into());
                }
                for opt in [run_id, thread_id, request_id] {
                    if let Some(id) = opt {
                        if !bounded_id(id) {
                            return Err("Invalid identifier in question report.".into());
                        }
                    }
                }
                validate_report_text(text, MAX_SYNC_REPORT_TEXT_LEN, "Question report text")?;
            }
        }
    }
    if request.confirmed_stop_ids.len() > MAX_SYNC_CONFIRMED_IDS {
        return Err(format!(
            "Too many confirmed stop ids in sync request (max {MAX_SYNC_CONFIRMED_IDS})."
        ));
    }
    for id in &request.confirmed_stop_ids {
        if !bounded_id(id) {
            return Err("Invalid confirmed stop id in sync request.".into());
        }
    }
    Ok(())
}

fn parse_status_report_id(report_id: &str) -> Option<(&str, u64)> {
    let rest = report_id.strip_prefix("status:")?;
    let (job_id, rev) = rest.rsplit_once(':')?;
    Some((job_id, rev.parse().ok()?))
}

fn check_registry_bytes_for_carrier(bytes: &[u8], carrier_id: &str) -> Result<(), String> {
    let registry: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("Could not parse paired device list: {e}"))?;
    if !registry.is_object() {
        return Err("Paired device list is not a valid JSON object.".into());
    }
    let live = registry["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|d| d["endpointId"].as_str() == Some(carrier_id));
    let revoked = registry["revoked"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|d| d["endpointId"].as_str() == Some(carrier_id));
    if live || revoked {
        return Err("A machine carrier key may never match a paired or revoked device id.".into());
    }
    Ok(())
}

/// Fail-closed check used when pairing or adding a device: refuses any `endpoint_id`
/// that is currently in use as a live machine link's `carrier_id` in `data_dir`.
pub fn check_id_not_live_carrier_in_dir(
    data_dir: &std::path::Path,
    endpoint_id: &str,
) -> Result<(), String> {
    // The same folder `Host::new` keeps its store in, not `data_dir` itself.
    let store = crate::storage::Store::new(data_dir.join("saved-chats-v1"));
    let doc = store.personal()?;
    let Some(doc) = doc else {
        return Ok(());
    };
    let in_use = doc.assistants.iter().any(|a| {
        a.machines
            .iter()
            .any(|m| m.carrier_id.as_deref() == Some(endpoint_id))
    });
    if in_use {
        return Err("That endpoint id is already in use as a linked machine carrier key.".into());
    }
    Ok(())
}

/// Check that a remote `MachineAllow` permits starting a job for `(assistant, link_id, project)`.
pub fn check_machine_allow_for_job(
    allow: &MachineAllow,
    assistant: &AssistantRef,
    link_id: &str,
    project: &ProjectRef,
) -> Result<RemoteProjectTools, String> {
    if allow.assistant_id != assistant.assistant_id || allow.assistant_host_id != assistant.host_id {
        return Err("This machine is not linked to that assistant.".into());
    }
    if allow.link_id.is_empty() || allow.link_id != link_id {
        return Err("That job belongs to an old or unknown link id.".into());
    }
    let allowed = allow
        .projects
        .iter()
        .find(|p| p.workspace_id == project.workspace_id && p.cwd == project.cwd)
        .ok_or("That project is not allowed for this assistant on this machine.")?;
    Ok(allowed.tools)
}

impl Host {
    pub(crate) fn notify_machine_change(&self, change: MachineChange) {
        let _ = self.personal_remote.changes.send(change.clone());
        let listeners = self
            .personal_remote
            .listeners
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        for listener in listeners {
            listener(&change);
        }
    }

    /// Register a synchronous listener for machine changes (called after `machine_lock` is released).
    pub fn listen_machine_changes(
        &self,
        listener: impl Fn(&MachineChange) + Send + Sync + 'static,
    ) {
        self.personal_remote
            .listeners
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(std::sync::Arc::new(listener));
    }

    /// Subscribe to machine link revocations, connection takeovers, and live permission updates.
    pub fn subscribe_machine_changes(&self) -> tokio::sync::broadcast::Receiver<MachineChange> {
        self.personal_remote.changes.subscribe()
    }

    /// Run `f` under this host's `machine_lock` (never across an await or network call).
    pub fn with_machine_lock<T>(&self, f: impl FnOnce() -> T) -> T {
        let _guard = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        f()
    }

    /// Fail-closed check: refuse pairing/adding a device whose id is a live carrier id.
    pub fn check_not_live_carrier(&self, endpoint_id: &str) -> Result<(), String> {
        let doc = self.store().personal()?;
        let Some(doc) = doc else {
            return Ok(());
        };
        let in_use = doc.assistants.iter().any(|a| {
            a.machines
                .iter()
                .any(|m| m.carrier_id.as_deref() == Some(endpoint_id))
        });
        if in_use {
            return Err("That endpoint id is already in use as a linked machine carrier key.".into());
        }
        Ok(())
    }

    /// Ensure a `carrier_id` does not match any paired device (live or revoked)
    /// in `devices.json` on this host. Fails closed if the registry cannot be read.
    pub(crate) fn check_carrier_not_device(&self, carrier_id: &str) -> Result<(), String> {
        let mut checked_any = false;
        match crate::read_device_registry(self.data_dir()) {
            Ok(bytes) => {
                check_registry_bytes_for_carrier(&bytes, carrier_id)?;
                checked_any = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not read paired device list: {e}")),
        }
        let check_plain = !checked_any
            || cfg!(any(test, feature = "test-support", target_os = "linux"))
            || crate::authority_file::plain(self.data_dir());
        if check_plain {
            match std::fs::read(self.data_dir().join("devices.json")) {
                Ok(bytes) => check_registry_bytes_for_carrier(&bytes, carrier_id)?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Could not read paired device list: {e}")),
            }
        }
        Ok(())
    }

    /// Overlay fresher in-memory `last_seen` timestamps onto `personal_list` views.
    /// Locks ONLY `last_seen` (leaf lock; never takes `machine_lock`).
    pub(crate) fn overlay_machine_last_seen(&self, assistants: &mut [PersonalAssistant]) {
        let seen = self
            .personal_remote
            .last_seen
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for assistant in assistants {
            for link in &mut assistant.machines {
                if let Some(lid) = link.link_id.as_deref() {
                    if let Some(&mem_seen) = seen.get(lid) {
                        if link.last_seen.is_none_or(|saved| mem_seen > saved) {
                            link.last_seen = Some(mem_seen);
                        }
                    }
                }
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn machine_link_lookup_count(&self) -> u64 {
        self.personal_remote
            .link_lookups
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Look up an active, unarchived machine link by its authenticated transport `carrier_id`.
    pub fn lookup_machine_link_by_carrier(
        &self,
        carrier_id: &str,
    ) -> Result<Option<MachineLinkAuth>, String> {
        if !is_valid_endpoint_id(carrier_id) {
            return Ok(None);
        }
        self.personal_remote
            .link_lookups
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _guard = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(doc) = self.store().personal()? else {
            return Ok(None);
        };
        for assistant in &doc.assistants {
            if assistant.archived_at.is_some() {
                continue;
            }
            for link in &assistant.machines {
                if link.carrier_id.as_deref() == Some(carrier_id) {
                    let Some(link_id) = link.link_id.as_deref().filter(|id| is_valid_link_id(id)) else {
                        continue;
                    };
                    return Ok(Some(MachineLinkAuth {
                        assistant_id: assistant.id.clone(),
                        host_id: link.host_id.clone(),
                        link_id: link_id.to_owned(),
                        carrier_id: carrier_id.to_owned(),
                        confined_epoch: link.confined_epoch.clone(),
                        name: link.name.clone(),
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Look up an exact `(link_id, carrier_id)` on an active, unarchived assistant.
    pub fn lookup_machine_link(
        &self,
        link_id: &str,
        carrier_id: &str,
    ) -> Result<Option<MachineLinkAuth>, String> {
        if !is_valid_link_id(link_id) || !is_valid_endpoint_id(carrier_id) {
            return Ok(None);
        }
        self.personal_remote
            .link_lookups
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _guard = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(doc) = self.store().personal()? else {
            return Ok(None);
        };
        for assistant in &doc.assistants {
            if assistant.archived_at.is_some() {
                continue;
            }
            for link in &assistant.machines {
                if link.link_id.as_deref() == Some(link_id)
                    && link.carrier_id.as_deref() == Some(carrier_id)
                {
                    return Ok(Some(MachineLinkAuth {
                        assistant_id: assistant.id.clone(),
                        host_id: link.host_id.clone(),
                        link_id: link_id.to_owned(),
                        carrier_id: carrier_id.to_owned(),
                        confined_epoch: link.confined_epoch.clone(),
                        name: link.name.clone(),
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Register a new live carrier connection for `(link_id, carrier_id)`, returning its
    /// monotonic generation and notifying any older live connection on `link_id` to close.
    pub fn register_machine_connection(
        &self,
        link_id: &str,
        carrier_id: &str,
    ) -> Result<u64, String> {
        let generation = {
            let mut state = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let doc = self.store().personal()?.ok_or("This machine link is not active.")?;
            let found = doc.assistants.iter().any(|a| {
                a.archived_at.is_none()
                    && a.machines.iter().any(|m| {
                        m.link_id.as_deref() == Some(link_id)
                            && m.carrier_id.as_deref() == Some(carrier_id)
                    })
            });
            if !found {
                return Err("This machine link is no longer active.".into());
            }
            state.next_generation = state.next_generation.saturating_add(1);
            let gen = state.next_generation;
            state.active_generations.insert(link_id.to_owned(), gen);
            gen
        };
        self.notify_machine_change(MachineChange::ConnectionSuperseded {
            link_id: link_id.to_owned(),
            generation,
        });
        Ok(generation)
    }

    /// Unregister `generation` for `link_id` if it is still the active generation.
    pub fn unregister_machine_connection(&self, link_id: &str, generation: u64) {
        let mut state = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if state.active_generations.get(link_id) == Some(&generation) {
            state.active_generations.remove(link_id);
        }
    }

    /// True if `generation` is still the active connection generation for `link_id`.
    pub fn is_machine_generation_current(&self, link_id: &str, generation: u64) -> bool {
        let state = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        state.active_generations.get(link_id) == Some(&generation)
    }

    /// Latest `last_seen` timestamp for `link_id` (in-memory first, falling back to persisted).
    pub fn machine_last_seen(&self, link_id: &str) -> Option<u64> {
        let mem = {
            let seen = self
                .personal_remote
                .last_seen
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            seen.get(link_id).copied()
        };
        if mem.is_some() {
            return mem;
        }
        let doc = self.store().personal().ok()??;
        doc.assistants
            .iter()
            .flat_map(|a| a.machines.iter())
            .find(|m| m.link_id.as_deref() == Some(link_id))
            .and_then(|m| m.last_seen)
    }

    /// True when `link_id` synced within the last `MACHINE_ONLINE_WINDOW_MS` (20 seconds).
    pub fn is_machine_online(&self, link_id: &str, now_ms: u64) -> bool {
        self.machine_last_seen(link_id)
            .is_some_and(|seen| now_ms.saturating_sub(seen) < MACHINE_ONLINE_WINDOW_MS)
    }

    /// True when `link` synced within `MACHINE_ONLINE_WINDOW_MS`, checking live in-memory
    /// timestamps first without touching disk.
    pub(crate) fn is_link_online_in(&self, link: &MachineLink, now_ms: u64) -> bool {
        let live = link.link_id.as_deref().and_then(|lid| {
            self.personal_remote
                .last_seen
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(lid)
                .copied()
        });
        live.or(link.last_seen)
            .is_some_and(|seen| now_ms.saturating_sub(seen) < MACHINE_ONLINE_WINDOW_MS)
    }

    /// All saved thread-capable links on this project machine (for the local daemon carrier).
    pub fn thread_link_allows(&self) -> Result<Vec<MachineAllow>, String> {
        let _guard = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let allows = self.store().personal_machine()?.unwrap_or_default();
        let local_host_id = self.local_host_id()?;
        Ok(allows
            .allows
            .into_iter()
            // A permission saved under another identity (a copied or restored folder) needs a new link.
            .filter(|a| a.host_id == local_host_id)
            .filter(|a| is_valid_link_id(&a.link_id) && a.alfred_endpoint_id.is_some())
            .collect())
    }

    /// Alfred's host side of `personal_machine_sync`.
    /// Called ONLY from the dedicated `Trust::Machine` protocol loop (never from `Host::call*`).
    /// `link_id`, `carrier_id`, and `generation` come exclusively from the authenticated transport.
    pub fn personal_machine_sync_verified<F>(
        &self,
        link_id: &str,
        carrier_id: &str,
        generation: Option<u64>,
        request: MachineSyncRequest,
        pre_save_check: F,
    ) -> Result<MachineSyncResponse, String>
    where
        F: Fn(&MachineLink) -> Result<(), String>,
    {
        self.personal_machine_sync_verified_at(
            link_id,
            carrier_id,
            generation,
            request,
            now(),
            pre_save_check,
        )
    }

    /// Time-injectable version of `personal_machine_sync_verified` for deterministic tests.
    pub fn personal_machine_sync_verified_at<F>(
        &self,
        link_id: &str,
        carrier_id: &str,
        generation: Option<u64>,
        request: MachineSyncRequest,
        now_ms: u64,
        pre_save_check: F,
    ) -> Result<MachineSyncResponse, String>
    where
        F: Fn(&MachineLink) -> Result<(), String>,
    {
        if !is_valid_link_id(link_id) || !is_valid_endpoint_id(carrier_id) {
            return Err("Invalid authenticated machine identity.".into());
        }
        validate_sync_request(&request)?;

        let mut lock_state = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(gen) = generation {
            if lock_state.active_generations.get(link_id) != Some(&gen) {
                return Err("This machine connection was replaced by a newer connection.".into());
            }
        }
        let persist_last_seen = lock_state
            .last_seen_saved
            .get(link_id)
            .is_none_or(|&prev| now_ms.saturating_sub(prev) >= MACHINE_LAST_SEEN_PERSIST_MS);

        let mut persisted_seen = false;
        let mut wake_personal = false;
        let response = self.change_personal(|assistants| {
            // Find the exact (link_id, carrier_id) pair across all unarchived assistants.
            let mut found_idx: Option<(usize, usize)> = None;
            for (ai, assistant) in assistants.iter().enumerate() {
                for (mi, m) in assistant.machines.iter().enumerate() {
                    if m.link_id.as_deref() == Some(link_id)
                        && m.carrier_id.as_deref() == Some(carrier_id)
                    {
                        found_idx = Some((ai, mi));
                        break;
                    }
                }
                if found_idx.is_some() {
                    break;
                }
            }
            let Some((ai, mi)) = found_idx else {
                return Err("This machine link is no longer active.".into());
            };
            if assistants[ai].archived_at.is_some() {
                return Err("This assistant is archived.".into());
            }
            // Recheck device registry, carrier separation, Linux epoch, and confinement
            // inside machine_lock + PERSONAL before saving anything.
            pre_save_check(&assistants[ai].machines[mi])?;

            let link_host_id = assistants[ai].machines[mi].host_id.clone();
            let link_name = {
                let trimmed = assistants[ai].machines[mi].name.trim();
                if trimmed.is_empty() {
                    link_host_id.clone()
                } else {
                    trimmed.to_owned()
                }
            };

            let assistant = &mut assistants[ai];
            let before = assistant.clone();

            // Enforce 24-hour expiry on Waiting and Sent jobs before offering or processing reports.
            expire_remote_jobs(assistant, now_ms);

            // Check clock skew against Alfred's authoritative wall clock.
            let clock_skew_bad = request
                .clock_ms
                .is_some_and(|peer| peer.abs_diff(now_ms) > MAX_CLOCK_SKEW_MS);

            // Apply reports one by one, processing Status snapshots ahead of Result/Question
            // receipts so reordered reports in the same pass still see updated thread/run ids.
            // Unknown/other-link jobs and permanently refused updates are returned in
            // `rejected_report_ids` (using the same answer whether unknown or belonging to
            // another link) without failing the sync or changing anything.
            // Reports held back ONLY because of clock skew are neither confirmed nor rejected.
            let mut confirmed_report_ids: Vec<String> = Vec::new();
            let mut rejected_report_ids: Vec<String> = Vec::new();
            let (status_reports, receipt_reports): (Vec<_>, Vec<_>) = request
                .reports
                .into_iter()
                .partition(|r| matches!(r, MachineSyncReport::Status { .. }));
            // A status held back for clock skew holds that job's receipts too: judged against
            // the old status they would be refused for good.
            let mut held_jobs: BTreeSet<String> = BTreeSet::new();
            let caught_up = status_reports.is_empty() && receipt_reports.is_empty();
            let mut acked_stop_ids: Vec<String> = Vec::new();
            for report in status_reports
                .into_iter()
                .map(Some)
                .chain(std::iter::once(None))
                .chain(receipt_reports.into_iter().map(Some))
            {
                // Between the statuses and the receipts: how a job really ended always
                // counts before a bare "stopped".
                let Some(report) = report else {
                    wake_personal |= apply_stop_confirmations(
                        assistant,
                        link_id,
                        &link_host_id,
                        &link_name,
                        &request.confirmed_stop_ids,
                        &held_jobs,
                        &mut acked_stop_ids,
                        now_ms,
                    );
                    continue;
                };
                if !matches!(report, MachineSyncReport::Status { .. }) && held_jobs.contains(report.job_id()) {
                    continue;
                }
                match report {
                    MachineSyncReport::Status {
                        report_id,
                        job_id,
                        revision,
                        state,
                        machine_task_id,
                        thread_id,
                        run_id,
                        machine_status,
                        accepted_at,
                        refusal_reason,
                        reported_cost_micros,
                        unknown_cost_turns,
                    } => {
                        let Some(job) = assistant.remote_jobs.iter_mut().find(|j| {
                            j.id == job_id && j.link_id == link_id && j.host_id == link_host_id
                        }) else {
                            rejected_report_ids.push(report_id);
                            continue;
                        };
                        if revision <= job.machine_revision {
                            confirmed_report_ids.push(report_id);
                            continue;
                        }
                        let first_time_acceptance = job.accepted_at.is_none()
                            && matches!(state, RemoteJobState::Accepted | RemoteJobState::Settled);
                        if first_time_acceptance && clock_skew_bad {
                            // Held back ONLY because of clock skew: do NOT reject, try again later.
                            held_jobs.insert(job_id);
                            continue;
                        }
                        if let Some(t) = accepted_at {
                            if t > now_ms.saturating_add(MAX_CLOCK_SKEW_MS) {
                                // Held back for clock skew: do NOT reject, try again later.
                                held_jobs.insert(job_id);
                                continue;
                            }
                        }
                        let update = RemoteStatusUpdate {
                            revision,
                            state,
                            machine_task_id,
                            thread_id,
                            run_id,
                            machine_status,
                            accepted_at,
                            refusal_reason,
                            reported_cost_micros,
                            unknown_cost_turns,
                        };
                        let was_refused = job.state == RemoteJobState::Refused;
                        let was_stopped = job.state == RemoteJobState::Stopped;
                        let was_ended = job.state.is_terminal();
                        // An expired job hadn't ended for the money: it may still have run.
                        let was_open = !was_ended || job.outcome_unknown();
                        match job.apply_status_update(update) {
                            Ok(_) => {
                                if was_open && job.state.is_terminal() {
                                    job.settled_at = Some(now_ms);
                                }
                                confirmed_report_ids.push(report_id);
                                if !was_refused && job.state == RemoteJobState::Refused && job.stop_requested_at.is_none() {
                                    let id = job.id.clone();
                                    wake_personal |= tell_refused(assistant, &id, &link_name, now_ms);
                                } else if !was_stopped && job.state == RemoteJobState::Stopped && job.stop_requested_at.is_some() {
                                    job.stop_confirmed_at.get_or_insert(now_ms);
                                    let id = job.id.clone();
                                    wake_personal |= tell_stopped(assistant, link_id, &id, &link_name, now_ms);
                                } else if !was_ended && job.state == RemoteJobState::Stopped && job.run_id.is_none() && job.refusal_reason.is_some() {
                                    // Accepted, then it couldn't start.
                                    let id = job.id.clone();
                                    wake_personal |= tell_refused(assistant, &id, &link_name, now_ms);
                                }
                            }
                            Err(_) => rejected_report_ids.push(report_id),
                        }
                    }
                    MachineSyncReport::Result {
                        report_id,
                        job_id,
                        receipt_id,
                        run_id: _,
                        accepted_at,
                        outcome,
                        text,
                    } => {
                        let Some(job_idx) = assistant.remote_jobs.iter().position(|j| {
                            j.id == job_id && j.link_id == link_id && j.host_id == link_host_id
                        }) else {
                            rejected_report_ids.push(report_id);
                            continue;
                        };
                        let needs_clock_check = assistant.remote_jobs[job_idx].state
                            == RemoteJobState::Expired
                            && assistant.remote_jobs[job_idx].accepted_at.is_none();
                        if needs_clock_check && clock_skew_bad {
                            continue;
                        }
                        if let Some(t) = accepted_at {
                            if t > now_ms.saturating_add(MAX_CLOCK_SKEW_MS) {
                                continue;
                            }
                        }
                        let source_event_id = assistant.remote_jobs[job_idx].source_event_id.clone();
                        let jid = assistant.remote_jobs[job_idx].id.clone();
                        match assistant.remote_jobs[job_idx].record_result_receipt(&receipt_id, accepted_at) {
                            Ok(true) => {
                                // Save receipt and conversation change together as outside text,
                                // naming the link's own saved machine name.
                                let ledger_key = format!("remote:{link_id}:{jid}:{receipt_id}");
                                if assistant.delegated_result_receipts.insert(ledger_key) {
                                    let attributed = format!("From {link_name}:\n{text}");
                                    crate::personal_worker::delegation_reports::post(
                                        assistant,
                                        attributed,
                                        jid.clone(),
                                        source_event_id,
                                        now_ms,
                                    );
                                    if crate::alfred::interruptions::remote_job_report(
                                        assistant, &jid, &link_name, &receipt_id, outcome, now_ms,
                                    ) {
                                        wake_personal = true;
                                    }
                                }
                                confirmed_report_ids.push(report_id);
                            }
                            Ok(false) => {
                                confirmed_report_ids.push(report_id);
                            }
                            Err(_) => {
                                rejected_report_ids.push(report_id);
                            }
                        }
                    }
                    MachineSyncReport::Question {
                        report_id,
                        job_id,
                        receipt_id,
                        run_id,
                        thread_id,
                        request_id,
                        accepted_at,
                        text,
                    } => {
                        let Some(job_idx) = assistant.remote_jobs.iter().position(|j| {
                            j.id == job_id && j.link_id == link_id && j.host_id == link_host_id
                        }) else {
                            rejected_report_ids.push(report_id);
                            continue;
                        };
                        let needs_clock_check = assistant.remote_jobs[job_idx].state
                            == RemoteJobState::Expired
                            && assistant.remote_jobs[job_idx].accepted_at.is_none();
                        if needs_clock_check && clock_skew_bad {
                            continue;
                        }
                        if let Some(t) = accepted_at {
                            if t > now_ms.saturating_add(MAX_CLOCK_SKEW_MS) {
                                continue;
                            }
                        }
                        let (Some(q_thread), Some(q_run), Some(q_req)) =
                            (thread_id, run_id, request_id)
                        else {
                            rejected_report_ids.push(report_id);
                            continue;
                        };
                        let job_ref = &assistant.remote_jobs[job_idx];
                        if job_ref.thread_id.as_deref() != Some(q_thread.as_str())
                            || job_ref.run_id.as_deref() != Some(q_run.as_str())
                        {
                            rejected_report_ids.push(report_id);
                            continue;
                        }
                        let source_event_id = job_ref.source_event_id.clone();
                        let jid = job_ref.id.clone();
                        match assistant.remote_jobs[job_idx].record_question_receipt(&receipt_id, accepted_at) {
                            // It ended before the question got here, so there is nothing to answer.
                            Ok(true) if assistant.remote_jobs[job_idx].state.is_terminal() => {
                                confirmed_report_ids.push(report_id);
                            }
                            Ok(true) => {
                                let job_mut = &mut assistant.remote_jobs[job_idx];
                                if job_mut.state == RemoteJobState::Accepted
                                    && job_mut.machine_status == Some(TaskStatus::NeedsYou)
                                {
                                    job_mut.open_question_requests.insert(q_req.clone());
                                }
                                let notice_text = remote_job_question_notice_line(
                                    assistant,
                                    &assistant.remote_jobs[job_idx],
                                    &link_name,
                                );
                                // Save question receipt and outside-text update/notice together!
                                let attributed = format!("From {link_name}:\n{text}");
                                assistant.post_outside(
                                    OutsideSource::Report,
                                    attributed,
                                    Some(source_event_id),
                                    now_ms,
                                );
                                if let Some(msg) = assistant.messages.last_mut() {
                                    msg.kind = "update".into();
                                    msg.task_id = Some(jid.clone());
                                }
                                let target = Some(crate::personal_questions::WorkerQuestionNotice {
                                    task_id: jid.clone(),
                                    room_id: q_thread,
                                    host_id: link_host_id.clone(),
                                    request: q_req,
                                    run_id: q_run,
                                });
                                if crate::personal_worker::notify::save_notice(
                                    assistant,
                                    notice_text,
                                    Some(jid),
                                    true,
                                    format!("remote-question:{job_id}:{receipt_id}"),
                                    target,
                                    now_ms,
                                ) {
                                    wake_personal = true;
                                }
                                confirmed_report_ids.push(report_id);
                            }
                            Ok(false) => {
                                confirmed_report_ids.push(report_id);
                            }
                            Err(_) => {
                                rejected_report_ids.push(report_id);
                            }
                        }
                    }
                }
            }

            // Update advertised project list only when the machine sent a new one.
            if let Some(projects) = request.projects {
                assistant.machines[mi].projects = projects;
                assistant.machines[mi].threads_capable = true;
            }

            // Persist last_seen at most once a minute (or on first ever sync).
            if persist_last_seen || assistant.machines[mi].last_seen.is_none() {
                assistant.machines[mi].last_seen = Some(now_ms);
                persisted_seen = true;
            }

            // Build the response within `MACHINE_SYNC_JSON_BUDGET` (900,000 bytes).
            // Collect unconfirmed stops FIRST; if any stop is left out for count or size,
            // set `more_stops = true` and offer ZERO jobs in this answer.
            let alfred_paused = assistant.paused;
            let base_response = MachineSyncResponse {
                stops: Vec::new(),
                more_stops: true,
                jobs: Vec::new(),
                more_jobs: true,
                confirmed_report_ids,
                rejected_report_ids,
                acked_stop_ids,
                alfred_paused,
                server_now_ms: now_ms,
            };
            let mut used_bytes = json_byte_len(&base_response);
            let mut stops: Vec<MachineSyncStop> = Vec::new();
            let mut more_stops = false;

            for job in &assistant.remote_jobs {
                if job.link_id != link_id || job.host_id != link_host_id {
                    continue;
                }
                // Once the machine has nothing left to report, a job it never mentioned can
                // be called off for good. Its answer settles what became of it.
                let unheard = job.outcome_unknown() && (caught_up || job.stop_requested_at.is_some());
                let Some(stop_at) = job.stop_requested_at.or(unheard.then_some(job.expires_at)) else {
                    continue;
                };
                if job.stop_confirmed_at.is_some()
                    || !(unheard || matches!(job.state, RemoteJobState::Sent | RemoteJobState::Accepted))
                {
                    continue;
                }
                if stops.len() >= MAX_SYNC_STOPS_PER_RESPONSE {
                    more_stops = true;
                    break;
                }
                let stop = MachineSyncStop {
                    job_id: job.id.clone(),
                    stop_requested_at: stop_at,
                };
                let stop_bytes = json_byte_len(&stop) + 1;
                if used_bytes.saturating_add(stop_bytes) > MACHINE_SYNC_JSON_BUDGET {
                    more_stops = true;
                    break;
                }
                used_bytes = used_bytes.saturating_add(stop_bytes);
                stops.push(stop);
            }

            // Only offer jobs when all pending stops fit in this answer.
            // Call `mark_sent` ONLY on a job that fits in this answer!
            let mut outbound_jobs: Vec<RemoteJob> = Vec::new();
            let mut more_jobs = false;
            if !more_stops {
                let mut refused: Vec<String> = Vec::new();
                for index in 0..assistant.remote_jobs.len() {
                    let job = &assistant.remote_jobs[index];
                    if job.link_id != link_id
                        || job.host_id != link_host_id
                        || job.state.is_terminal()
                        || job.stop_requested_at.is_some()
                        || !job.state.is_unaccepted()
                    {
                        continue;
                    }
                    if job.state == RemoteJobState::Waiting && alfred_paused {
                        continue;
                    }
                    // What a running reply or helper costs isn't known yet, so nothing new
                    // is promised from the daily limit until it is.
                    if job.state == RemoteJobState::Waiting
                        && assistant.budget.daily_limit_micros.is_some()
                        && crate::assistant_delegation::personal_cost_inflight(assistant, None)
                    {
                        continue;
                    }
                    // Every other job still counts here, so two machines never get the same money.
                    let left_today = self.left_of_daily_limit(assistant, &job.id, now_ms);
                    let mut taken = job.clone();
                    let limits = taken.take_current_limits(assistant, left_today);
                    let job = &mut assistant.remote_jobs[index];
                    *job = taken;
                    match limits {
                        Ok(true) => {}
                        // The machine may hold the earlier copy already. If it does it
                        // reports it by itself; if it doesn't, it must not get it now.
                        Ok(false) => continue,
                        Err(reason) => {
                            job.state = RemoteJobState::Refused;
                            job.refusal_reason = Some(reason);
                            refused.push(job.id.clone());
                            continue;
                        }
                    }
                    if outbound_jobs.len() >= MAX_SYNC_JOBS_PER_RESPONSE {
                        more_jobs = true;
                        break;
                    }
                    let mut candidate = job.clone();
                    if candidate.mark_sent(now_ms).is_err() {
                        if now_ms >= job.expires_at && job.state.is_unaccepted() {
                            job.state = RemoteJobState::Expired;
                        }
                        continue;
                    }
                    let candidate_bytes = json_byte_len(&candidate) + 1;
                    if used_bytes.saturating_add(candidate_bytes) > MACHINE_SYNC_JSON_BUDGET {
                        if outbound_jobs.is_empty()
                            && stops.is_empty()
                            && candidate.check_fits_wire_budget().is_err()
                        {
                            job.state = RemoteJobState::Refused;
                            job.refusal_reason = Some(
                                "This remote job is too large to send to the linked machine."
                                    .into(),
                            );
                            refused.push(job.id.clone());
                            continue;
                        }
                        more_jobs = true;
                        break;
                    }
                    job.mark_sent(now_ms).expect("candidate already validated");
                    used_bytes = used_bytes.saturating_add(candidate_bytes);
                    outbound_jobs.push(job.clone());
                }
                for id in refused {
                    wake_personal |= tell_refused(assistant, &id, &link_name, now_ms);
                }
            }

            if *assistant != before {
                assistant.revision += 1;
            }

            Ok(MachineSyncResponse {
                stops,
                more_stops,
                jobs: outbound_jobs,
                more_jobs,
                confirmed_report_ids: base_response.confirmed_report_ids,
                rejected_report_ids: base_response.rejected_report_ids,
                acked_stop_ids: base_response.acked_stop_ids,
                alfred_paused,
                server_now_ms: now_ms,
            })
        })?;

        // Update in-memory last_seen after the save succeeded (lock order: machine_lock -> last_seen).
        {
            let mut seen = self
                .personal_remote
                .last_seen
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            seen.insert(link_id.to_owned(), now_ms);
        }
        if persisted_seen {
            lock_state.last_seen_saved.insert(link_id.to_owned(), now_ms);
        }
        drop(lock_state);
        if wake_personal {
            self.personal_wake.notify_one();
        }
        Ok(response)
    }

    /// Today and what is left of Alfred's daily limit, leaving out what `job_id` holds itself.
    fn left_of_daily_limit(
        &self,
        assistant: &PersonalAssistant,
        job_id: &str,
        at: u64,
    ) -> Option<(u64, u64)> {
        let limit = assistant.budget.daily_limit_micros?;
        let day = assistant.local_day_start(at);
        let own = AssistantRef {
            host_id: assistant.host_id.clone(),
            assistant_id: assistant.id.clone(),
        };
        let used = assistant
            .spent_today(at)
            .saturating_add(self.assistant_tasks.standing_spent_or_reserved(&own, day))
            .saturating_add(remote_budget_committed(assistant, day, Some(job_id)));
        Some((day, limit.saturating_sub(used)))
    }

    /// Plain function (never a command): build the sync outbox for `link_id` on this project machine.
    /// Applies `confirmed_report_ids` first, emits ONLY ticked projects (and only when changed),
    /// plus unconfirmed status/result/question reports and stop confirmations.
    pub fn personal_remote_outbox(
        &self,
        link_id: &str,
        confirmed_report_ids: &[String],
        last_projects_hash: Option<&str>,
    ) -> Result<RemoteOutboxPass, String> {
        self.personal_remote_outbox_at(link_id, confirmed_report_ids, last_projects_hash, now())
    }

    /// Time-injectable version of `personal_remote_outbox`.
    pub fn personal_remote_outbox_at(
        &self,
        link_id: &str,
        confirmed_report_ids: &[String],
        last_projects_hash: Option<&str>,
        now_ms: u64,
    ) -> Result<RemoteOutboxPass, String> {
        if !is_valid_link_id(link_id) {
            return Err("Invalid link id.".into());
        }
        let local_host_id = self.local_host_id()?;
        let mut lock_state = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let allows = self.store().personal_machine()?.unwrap_or_default();
        let allow = allows
            .allows
            .iter()
            .find(|a| {
                a.link_id == link_id && a.alfred_endpoint_id.is_some() && a.host_id == local_host_id
            })
            .cloned()
            .ok_or("No saved link permission for this link id.")?;
        let allow_version = *self.personal_remote.allow_version.lock().unwrap_or_else(|p| p.into_inner());

        let mut inbox = self.store().personal_remote_inbox()?.unwrap_or_default();
        let mut inbox_changed = false;
        if !confirmed_report_ids.is_empty() {
            inbox_changed |= apply_confirmed_report_ids(&mut inbox, link_id, confirmed_report_ids);
            for id in confirmed_report_ids {
                lock_state
                    .report_last_sent_seq
                    .remove(&(link_id.to_owned(), id.clone()));
            }
        }
        inbox_changed |= prune_remote_inbox(&mut inbox, now_ms);
        inbox_changed |= drop_receipts_outside_projects(&mut inbox, link_id, &allow.projects);
        if inbox_changed {
            self.store().save_personal_remote_inbox(&inbox)?;
        }

        // Keep the project list cached in memory per link. Rebuild only after a dependency
        // changed and at most once every 5 seconds.
        let catalog_version = self.store().remote_catalog_version();
        let cached = lock_state.projects_cache.get(link_id).cloned();
        let should_rebuild = match &cached {
            None => true,
            Some(entry) => {
                entry.catalog_version != catalog_version
                    && now_ms.abs_diff(entry.built_at_ms)
                        >= REMOTE_PROJECTS_REBUILD_INTERVAL_MS
            }
        };
        let (projects, projects_hash) = if should_rebuild {
            let built = self.build_remote_projects_catalog(&local_host_id, &allow.projects)?;
            let projects_bytes = serde_json::to_vec(&built).unwrap_or_default();
            let hash = format!("sha256:{:x}", Sha256::digest(&projects_bytes));
            lock_state.projects_cache.insert(
                link_id.to_owned(),
                CachedProjectsCatalog {
                    projects: built.clone(),
                    projects_hash: hash.clone(),
                    catalog_version,
                    built_at_ms: now_ms,
                },
            );
            (built, hash)
        } else {
            let entry = cached.expect("checked above");
            (entry.projects, entry.projects_hash)
        };

        let mut request = MachineSyncRequest {
            projects: None,
            projects_shortened: false,
            reports: Vec::new(),
            confirmed_stop_ids: Vec::new(),
            clock_ms: Some(now_ms),
        };
        let mut used_bytes = json_byte_len(&request);
        let mut has_more = false;

        // 1. Add unconfirmed stop ids first (bounded by count and size budget).
        let unconfirmed_stops: Vec<String> = inbox
            .stopped_jobs
            .iter()
            .filter(|s| s.link_id == link_id && !s.confirmed)
            // Confirmed only once the worker has ended.
            .filter(|s| {
                !inbox.jobs.iter().any(|j| {
                    j.link_id == link_id
                        && j.job_id == s.job_id
                        && !j.reported_state.is_terminal()
                })
            })
            .map(|s| s.job_id.clone())
            .collect();
        // How a stopped job ended goes with its stop or before it, never after.
        let status_waiting: BTreeSet<String> = inbox
            .jobs
            .iter()
            .filter(|j| {
                j.link_id == link_id
                    && j.revision > j.confirmed_revision.max(j.rejected_revision)
                    && unconfirmed_stops.contains(&j.job_id)
            })
            .map(|j| j.job_id.clone())
            .collect();
        for stop_id in unconfirmed_stops.iter().filter(|id| !status_waiting.contains(*id)) {
            if request.confirmed_stop_ids.len() >= MAX_SYNC_CONFIRMED_IDS {
                has_more = true;
                break;
            }
            let extra = json_byte_len(stop_id)
                + if request.confirmed_stop_ids.is_empty() {
                    24
                } else {
                    1
                };
            if used_bytes.saturating_add(extra) > MACHINE_SYNC_JSON_BUDGET {
                has_more = true;
                break;
            }
            used_bytes = used_bytes.saturating_add(extra);
            request.confirmed_stop_ids.push(stop_id.clone());
        }

        // 2. Include projects only when changed; drop threads from the end and set
        //    `projectsShortened: true` if the project list does not fit the budget.
        if last_projects_hash != Some(projects_hash.as_str()) {
            let mut send_projects = projects;
            let project_budget = MACHINE_SYNC_JSON_BUDGET.saturating_sub(used_bytes + 48);
            if shorten_projects_to_budget(&mut send_projects, project_budget) {
                request.projects_shortened = true;
            }
            request.projects = Some(send_projects);
            used_bytes = json_byte_len(&request);
        }

        // 3. Collect unconfirmed, non-rejected status snapshots and receipts.
        //    Rotate previously attempted reports (e.g. held back by clock skew) behind
        //    unsent reports so a skewed report can never starve other reports.
        let mut candidates: Vec<MachineSyncReport> = Vec::new();
        for job in inbox.jobs.iter().filter(|j| j.link_id == link_id) {
            let settled_rev = job.confirmed_revision.max(job.rejected_revision);
            if job.revision > settled_rev {
                let refusal_reason = job
                    .refusal_reason
                    .as_deref()
                    .map(|r| shorten_utf8_bytes(r, MAX_SYNC_REASON_LEN, true))
                    .filter(|r| !r.is_empty());
                candidates.push(MachineSyncReport::Status {
                    report_id: format!("status:{}:{}", job.job_id, job.revision),
                    job_id: job.job_id.clone(),
                    revision: job.revision,
                    state: job.reported_state,
                    machine_task_id: job.machine_task_id.clone(),
                    thread_id: job.thread_id.clone(),
                    run_id: job.run_id.clone(),
                    machine_status: job.machine_status,
                    accepted_at: job.accepted_at,
                    refusal_reason,
                    reported_cost_micros: job.reported_cost_micros,
                    unknown_cost_turns: if job.unknown_cost_turns > 0 {
                        Some(job.unknown_cost_turns)
                    } else {
                        None
                    },
                });
            }
        }
        for pending in inbox
            .pending_receipts
            .iter()
            .filter(|p| p.link_id == link_id && !p.rejected)
        {
            candidates.push(pending.report.clone());
        }

        let live_candidate_ids: BTreeSet<String> = candidates
            .iter()
            .map(|r| r.report_id().to_owned())
            .collect();
        lock_state
            .report_last_sent_seq
            .retain(|(lid, rid), _| lid != link_id || live_candidate_ids.contains(rid));

        let last_seq_snapshot = &lock_state.report_last_sent_seq;
        candidates.sort_by_key(|r| {
            last_seq_snapshot
                .get(&(link_id.to_owned(), r.report_id().to_owned()))
                .copied()
                .unwrap_or(0)
        });

        for report in candidates {
            if request.reports.len() >= MAX_SYNC_REPORTS {
                has_more = true;
                break;
            }
            let item_bytes =
                json_byte_len(&report) + if request.reports.is_empty() { 14 } else { 1 };
            if used_bytes.saturating_add(item_bytes) > MACHINE_SYNC_JSON_BUDGET {
                has_more = true;
                break;
            }
            used_bytes = used_bytes.saturating_add(item_bytes);
            request.reports.push(report);
        }

        for stop_id in &status_waiting {
            let sent = request.reports.iter().any(|r| {
                matches!(r, MachineSyncReport::Status { .. }) && r.job_id() == stop_id
            });
            let extra = json_byte_len(stop_id) + 24;
            if sent
                && request.confirmed_stop_ids.len() < MAX_SYNC_CONFIRMED_IDS
                && used_bytes.saturating_add(extra) <= MACHINE_SYNC_JSON_BUDGET
            {
                used_bytes = used_bytes.saturating_add(extra);
                request.confirmed_stop_ids.push(stop_id.clone());
            } else {
                has_more = true;
            }
        }

        // Exact final check so serialized JSON never exceeds `MACHINE_SYNC_JSON_BUDGET`.
        while json_byte_len(&request) > MACHINE_SYNC_JSON_BUDGET && !request.reports.is_empty() {
            request.reports.pop();
            has_more = true;
        }

        for report in &request.reports {
            lock_state.report_send_seq = lock_state.report_send_seq.saturating_add(1);
            let seq = lock_state.report_send_seq;
            lock_state
                .report_last_sent_seq
                .insert((link_id.to_owned(), report.report_id().to_owned()), seq);
        }

        Ok(RemoteOutboxPass {
            request,
            projects_hash,
            allow_version,
            has_more,
        })
    }

    fn build_remote_projects_catalog(
        &self,
        local_host_id: &str,
        allowed_projects: &[AllowedRemoteProject],
    ) -> Result<Vec<RemoteProjectInfo>, String> {
        let mut checked_projects: Vec<(AllowedRemoteProject, ProjectRef, String)> = Vec::new();
        for ap in allowed_projects.iter().take(MAX_SYNC_PROJECTS) {
            let candidate = ProjectRef {
                host_id: local_host_id.to_owned(),
                workspace_id: ap.workspace_id.clone(),
                cwd: ap.cwd.clone(),
            };
            let Ok(checked) = self.validate_project_identity(candidate) else {
                continue;
            };
            // The saved folder now leads somewhere else, so it isn't the project that was
            // allowed. Nothing of the other one is told until it is allowed itself.
            if checked.workspace_id != ap.workspace_id || checked.cwd != ap.cwd {
                continue;
            }
            let raw_name = ap
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| self.delegation_project(&checked));
            let name = shorten_utf8_bytes(&raw_name, MAX_SYNC_NAME_LEN, false);
            if name.is_empty() {
                continue;
            }
            checked_projects.push((ap.clone(), checked, name));
        }
        if checked_projects.is_empty() {
            return Ok(Vec::new());
        }

        let saved_profiles = self.saved_handoff_profiles()?;
        let agents: Vec<RemoteAgentInfo> = saved_profiles
            .iter()
            .take(MAX_SYNC_AGENTS_PER_PROJECT)
            .map(|p| RemoteAgentInfo {
                id: p.id.to_string(),
                name: shorten_utf8_bytes(&p.display_name, MAX_SYNC_NAME_LEN, false),
                isolated_capable: crate::assistant_isolation::isolated_capable(p),
            })
            .filter(|a| bounded_id(&a.id) && !a.name.is_empty())
            .collect();

        let session = self.store().session()?;
        let mut pane_titles: HashMap<String, String> = HashMap::new();
        let mut archived_panes: BTreeSet<String> = BTreeSet::new();
        for pane in session
            .as_ref()
            .and_then(|s| s["panes"].as_array())
            .into_iter()
            .flatten()
        {
            if pane["archived"] == true {
                if let Some(id) = pane["id"].as_str() {
                    archived_panes.insert(id.to_owned());
                }
            } else if pane["kind"] == "chat" {
                if let (Some(id), Some(title)) = (pane["id"].as_str(), pane["title"].as_str()) {
                    let trimmed = title.trim();
                    if !trimmed.is_empty() {
                        pane_titles.insert(id.to_owned(), trimmed.to_owned());
                    }
                }
            }
        }

        let saved_ids = self.store().room_ids()?;
        let reader = self.store().room_reader()?;
        let mut threads_by_project: Vec<Vec<RemoteThreadInfo>> =
            vec![Vec::new(); checked_projects.len()];

        // Read each saved room AT MOST ONCE per rebuild (never once per project),
        // skipping any room that cannot be read cleanly.
        for thread_id in &saved_ids {
            if threads_by_project
                .iter()
                .all(|list| list.len() >= MAX_SYNC_THREADS_PER_PROJECT)
            {
                break;
            }
            if !bounded_id(thread_id)
                || archived_panes.contains(thread_id)
                || reader.meta(thread_id).is_some_and(|m| m.archived)
                || self.require_not_trashed(thread_id).is_err()
            {
                continue;
            }
            let saved = match reader.room(thread_id) {
                Ok(Some(r)) => r,
                Ok(None) | Err(_) => continue,
            };

            let mut matched_idx: Option<usize> = None;
            for (idx, (_, checked, _)) in checked_projects.iter().enumerate() {
                if threads_by_project[idx].len() >= MAX_SYNC_THREADS_PER_PROJECT {
                    continue;
                }
                if thread_belongs_to_project(&saved, checked) {
                    matched_idx = Some(idx);
                    break;
                }
            }
            let Some(idx) = matched_idx else {
                continue;
            };

            let workers: Vec<RemoteAgentInfo> = saved
                .snapshot
                .participants
                .iter()
                .filter(|p| crate::assistant_service::task_worker_eligible(p))
                .take(MAX_SYNC_WORKERS_PER_THREAD)
                .map(|p| RemoteAgentInfo {
                    id: p.id.to_string(),
                    name: shorten_utf8_bytes(&p.display_name, MAX_SYNC_NAME_LEN, false),
                    isolated_capable: crate::assistant_isolation::isolated_capable(p),
                })
                .filter(|w| bounded_id(&w.id) && !w.name.is_empty())
                .collect();
            let raw_title = reader
                .meta(thread_id)
                .map(|m| m.title.clone())
                .filter(|t| !t.trim().is_empty())
                .or_else(|| pane_titles.get(thread_id).cloned())
                .unwrap_or_else(|| thread_id.clone());
            let title = shorten_utf8_bytes(&raw_title, MAX_SYNC_TITLE_LEN, false);
            if title.is_empty() {
                continue;
            }
            threads_by_project[idx].push(RemoteThreadInfo {
                id: thread_id.clone(),
                title,
                workers,
            });
        }

        let out = checked_projects
            .into_iter()
            .zip(threads_by_project)
            .map(|((ap, checked, name), threads)| RemoteProjectInfo {
                workspace_id: checked.workspace_id,
                cwd: checked.cwd,
                name,
                tools: ap.tools,
                threads,
                agents: agents.clone(),
            })
            .collect();
        Ok(out)
    }

    /// Plain function (never a command): apply a `MachineSyncResponse` on this project machine.
    /// Applies stops BEFORE jobs, checks every permission/expiry/clock/mode/agent guard,
    /// and saves durable inbox outcomes in `personal-remote-inbox-v1.json`.
    ///
    /// Step 4 boundary: does NOT create a thread or start work yet; Step 5 hooks into
    /// `RemoteApplyOutcome.accepted_job_ids` and `RemoteInboxJob` where `!started && !held_until_fresh_sync`.
    pub fn personal_remote_apply(
        &self,
        link_id: &str,
        response: MachineSyncResponse,
    ) -> Result<RemoteApplyOutcome, String> {
        self.personal_remote_apply_at(link_id, response, now())
    }

    /// Time-injectable version of `personal_remote_apply`.
    pub fn personal_remote_apply_at(
        &self,
        link_id: &str,
        response: MachineSyncResponse,
        now_ms: u64,
    ) -> Result<RemoteApplyOutcome, String> {
        if !is_valid_link_id(link_id) {
            return Err("Invalid link id.".into());
        }
        if response.stops.len() > MAX_SYNC_STOPS_PER_RESPONSE {
            return Err("Too many stops in sync answer.".into());
        }
        if response.jobs.len() > MAX_SYNC_JOBS_PER_RESPONSE {
            return Err("Too many jobs in sync answer.".into());
        }
        if response.confirmed_report_ids.len() > MAX_SYNC_CONFIRMED_IDS {
            return Err("Too many confirmed report ids in sync answer.".into());
        }
        if response.rejected_report_ids.len() > MAX_SYNC_CONFIRMED_IDS {
            return Err("Too many rejected report ids in sync answer.".into());
        }
        if response.acked_stop_ids.len() > MAX_SYNC_CONFIRMED_IDS {
            return Err("Too many acknowledged stop ids in sync answer.".into());
        }
        let local_host_id = self.local_host_id()?;
        let mut outcome = RemoteApplyOutcome::default();
        let mut inbox_changed = false;

        {
            let mut lock_state = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let allows = self.store().personal_machine()?.unwrap_or_default();
            let allow = allows
                .allows
                .iter()
                .find(|a| {
                    a.link_id == link_id
                        && a.alfred_endpoint_id.is_some()
                        && a.host_id == local_host_id
                })
                .cloned()
                .ok_or("This machine has no saved permission for that link id.")?;
            let assistant_ref = AssistantRef {
                host_id: allow.assistant_host_id.clone(),
                assistant_id: allow.assistant_id.clone(),
            };

            let mut inbox = self.store().personal_remote_inbox()?.unwrap_or_default();

            if !response.confirmed_report_ids.is_empty() {
                inbox_changed |=
                    apply_confirmed_report_ids(&mut inbox, link_id, &response.confirmed_report_ids);
                for id in &response.confirmed_report_ids {
                    lock_state
                        .report_last_sent_seq
                        .remove(&(link_id.to_owned(), id.clone()));
                }
            }
            if !response.rejected_report_ids.is_empty() {
                inbox_changed |= apply_rejected_report_ids(
                    &mut inbox,
                    link_id,
                    &response.rejected_report_ids,
                    now_ms,
                );
                for id in &response.rejected_report_ids {
                    lock_state
                        .report_last_sent_seq
                        .remove(&(link_id.to_owned(), id.clone()));
                }
            }
            let prev_paused = inbox.alfred_paused.get(link_id).copied().unwrap_or(false);
            if inbox.alfred_paused.get(link_id).copied() != Some(response.alfred_paused) {
                inbox
                    .alfred_paused
                    .insert(link_id.to_owned(), response.alfred_paused);
                inbox_changed = true;
                if prev_paused && !response.alfred_paused {
                    outcome.unpaused = true;
                }
            }

            // 1. Apply ALL stops BEFORE jobs, saving tombstones even for unknown ids
            //    so a late or reordered job copy can never start.
            let mut active_stop_ids: BTreeSet<String> = BTreeSet::new();
            for stop in &response.stops {
                if !bounded_id(&stop.job_id) {
                    continue;
                }
                active_stop_ids.insert(stop.job_id.clone());
                let known_expires = inbox
                    .jobs
                    .iter()
                    .find(|j| j.link_id == link_id && j.job_id == stop.job_id && j.expires_at > 0)
                    .map(|j| j.expires_at);
                if let Some(existing_tomb) = inbox
                    .stopped_jobs
                    .iter_mut()
                    .find(|s| s.link_id == link_id && s.job_id == stop.job_id)
                {
                    if existing_tomb.confirmed {
                        existing_tomb.confirmed = false;
                        inbox_changed = true;
                    }
                    if existing_tomb.expires_at.is_none() && known_expires.is_some() {
                        existing_tomb.expires_at = known_expires;
                        inbox_changed = true;
                    }
                } else {
                    inbox.stopped_jobs.push(RemoteStopTombstone {
                        link_id: link_id.to_owned(),
                        job_id: stop.job_id.clone(),
                        stopped_at: now_ms,
                        confirmed: false,
                        expires_at: known_expires,
                    });
                    inbox_changed = true;
                    outcome.applied = true;
                }
                if let Some(entry) = inbox
                    .jobs
                    .iter_mut()
                    .find(|j| j.link_id == link_id && j.job_id == stop.job_id)
                {
                    if entry.disposition == RemoteInboxDisposition::Accepted
                        && !entry.reported_state.is_terminal()
                    {
                        let ending = self.remote_job_has_live_task(link_id, &stop.job_id);
                        stop_inbox_entry_in(entry, ending, now_ms);
                        inbox_changed = true;
                        outcome.applied = true;
                        outcome.stopped_job_ids.push(stop.job_id.clone());
                    } else if entry.disposition == RemoteInboxDisposition::Stopped
                        && !entry.reported_state.is_terminal()
                    {
                        // Alfred repeats the stop until the worker has really ended.
                        outcome.stopped_job_ids.push(stop.job_id.clone());
                    }
                }
            }
            if !response.more_stops {
                for tomb in inbox.stopped_jobs.iter_mut().filter(|s| s.link_id == link_id) {
                    if !active_stop_ids.contains(&tomb.job_id) && !tomb.confirmed {
                        tomb.confirmed = true;
                        inbox_changed = true;
                    }
                }
            } else if !response.acked_stop_ids.is_empty() {
                // While `moreStops` is true, NEVER mark a stop record confirmed merely because it
                // is missing from this partial stop batch; only mark stops the host explicitly
                // acknowledged from our `confirmedStopIds` (and did not re-send).
                let acked: BTreeSet<&str> = response
                    .acked_stop_ids
                    .iter()
                    .map(String::as_str)
                    .collect();
                for tomb in inbox.stopped_jobs.iter_mut().filter(|s| s.link_id == link_id) {
                    if !active_stop_ids.contains(&tomb.job_id)
                        && acked.contains(tomb.job_id.as_str())
                        && !tomb.confirmed
                    {
                        tomb.confirmed = true;
                        inbox_changed = true;
                    }
                }
            }

            if now_ms.abs_diff(inbox.reached_at.get(link_id).copied().unwrap_or(0)) >= REACHED_SAVE_MS {
                inbox.reached_at.insert(link_id.to_owned(), now_ms);
                inbox_changed = true;
            }

            // 2. While `moreStops` is true, DO NOT release held jobs and DO NOT accept new jobs.
            if !response.more_stops {
                // Release restart-held accepted unstarted jobs on this link that survived
                // this complete fresh sync without being stopped.
                for entry in inbox.jobs.iter_mut().filter(|j| {
                    j.link_id == link_id
                        && j.disposition == RemoteInboxDisposition::Accepted
                        && !j.started
                        && j.run_id.is_none()
                }) {
                    if entry.held_until_fresh_sync
                        || entry.accepted_boot_id.as_deref()
                            != Some(self.personal_remote.boot_nonce.as_str())
                    {
                        entry.held_until_fresh_sync = false;
                        entry.accepted_boot_id = Some(self.personal_remote.boot_nonce.clone());
                        entry.updated_at = now_ms;
                        inbox_changed = true;
                        outcome.released_held = true;
                    }
                }

                // 3. Process offered jobs AFTER stops.
                for job in response.jobs {
                    if !bounded_id(&job.id) {
                        continue;
                    }
                    let content_hash = job.compute_content_hash();

                    // A saved stop always beats a late copy of the job!
                    if let Some(tomb) = inbox
                        .stopped_jobs
                        .iter_mut()
                        .find(|s| s.link_id == link_id && s.job_id == job.id)
                    {
                        if tomb.expires_at.is_none() && job.expires_at > 0 {
                            tomb.expires_at = Some(job.expires_at);
                            inbox_changed = true;
                        }
                        if !inbox
                            .jobs
                            .iter()
                            .any(|j| j.link_id == link_id && j.job_id == job.id)
                        {
                            inbox.jobs.push(RemoteInboxJob {
                                link_id: link_id.to_owned(),
                                assistant_host_id: allow.assistant_host_id.clone(),
                                assistant_id: allow.assistant_id.clone(),
                                job_id: job.id.clone(),
                                content_hash,
                                disposition: RemoteInboxDisposition::Stopped,
                                revision: 1,
                                confirmed_revision: 0,
                                rejected_revision: 0,
                                expires_at: job.expires_at,
                                reported_state: RemoteJobState::Stopped,
                                accepted_at: None,
                                refusal_reason: Some("Stopped before starting.".into()),
                                machine_task_id: None,
                                thread_id: None,
                                run_id: None,
                                machine_status: Some(TaskStatus::Cancelled),
                                reported_cost_micros: None,
                                unknown_cost_turns: 0,
                                project: job.project.clone(),
                                mode: job.mode,
                                tools: RemoteProjectTools::Ask,
                                held_until_fresh_sync: false,
                                detached: false,
                                ended_problem: None,
                                started: false,
                                accepted_boot_id: None,
                                job: None,
                                queued_receipt_ids: BTreeSet::new(),
                                updated_at: now_ms,
                            });
                            inbox_changed = true;
                            outcome.applied = true;
                            outcome.stopped_job_ids.push(job.id.clone());
                        }
                        continue;
                    }

                    // Existing receipt for this job_id (even across re-links): refuse a mutated
                    // job or link mismatch under a used id, otherwise stay idempotent and ensure
                    // our outcome gets re-reported (unless Alfred already rejected it).
                    if let Some(existing) = inbox.jobs.iter_mut().find(|j| j.job_id == job.id) {
                        if existing.link_id != link_id || existing.content_hash != content_hash {
                            outcome.rejected_changed_job_ids.push(job.id.clone());
                            continue;
                        }
                        if existing.expires_at == 0 && job.expires_at > 0 {
                            existing.expires_at = job.expires_at;
                            inbox_changed = true;
                        }
                        if existing.confirmed_revision >= existing.revision
                            && existing.rejected_revision < existing.revision
                        {
                            existing.confirmed_revision = existing.revision.saturating_sub(1);
                            inbox_changed = true;
                            outcome.applied = true;
                        }
                        continue;
                    }

                    // Brand-new job: validate every machine-side rule before accepting!
                    match self.validate_incoming_remote_job(
                        &allow,
                        &assistant_ref,
                        link_id,
                        &local_host_id,
                        &job,
                        &content_hash,
                        now_ms,
                        response.server_now_ms,
                    ) {
                        Ok(tools) => {
                            let auto_start =
                                job.ceiling.may_auto_start(tools, response.alfred_paused);
                            let initial_status = if auto_start {
                                TaskStatus::Queued
                            } else {
                                TaskStatus::Proposed
                            };
                            let accepted_id = job.id.clone();
                            let expires_at = job.expires_at;
                            let project = job.project.clone();
                            let mode = job.mode;
                            inbox.jobs.push(RemoteInboxJob {
                                link_id: link_id.to_owned(),
                                assistant_host_id: allow.assistant_host_id.clone(),
                                assistant_id: allow.assistant_id.clone(),
                                job_id: accepted_id.clone(),
                                content_hash,
                                disposition: RemoteInboxDisposition::Accepted,
                                revision: 1,
                                confirmed_revision: 0,
                                rejected_revision: 0,
                                expires_at,
                                reported_state: RemoteJobState::Accepted,
                                accepted_at: Some(now_ms),
                                refusal_reason: None,
                                machine_task_id: None,
                                thread_id: None,
                                run_id: None,
                                machine_status: Some(initial_status),
                                reported_cost_micros: None,
                                unknown_cost_turns: 0,
                                project,
                                mode,
                                tools,
                                held_until_fresh_sync: false,
                                detached: false,
                                ended_problem: None,
                                started: false,
                                accepted_boot_id: Some(self.personal_remote.boot_nonce.clone()),
                                job: Some(job),
                                queued_receipt_ids: BTreeSet::new(),
                                updated_at: now_ms,
                            });
                            inbox_changed = true;
                            outcome.applied = true;
                            outcome.accepted_job_ids.push(accepted_id);
                        }
                        Err(reason) => {
                            let bounded_reason =
                                shorten_utf8_bytes(&reason, MAX_SYNC_REASON_LEN, true);
                            let bounded_reason = if bounded_reason.is_empty() {
                                "Job refused.".into()
                            } else {
                                bounded_reason
                            };
                            inbox.jobs.push(RemoteInboxJob {
                                link_id: link_id.to_owned(),
                                assistant_host_id: allow.assistant_host_id.clone(),
                                assistant_id: allow.assistant_id.clone(),
                                job_id: job.id.clone(),
                                content_hash,
                                disposition: RemoteInboxDisposition::Refused,
                                revision: 1,
                                confirmed_revision: 0,
                                rejected_revision: 0,
                                expires_at: job.expires_at,
                                reported_state: RemoteJobState::Refused,
                                accepted_at: None,
                                refusal_reason: Some(bounded_reason),
                                machine_task_id: None,
                                thread_id: None,
                                run_id: None,
                                machine_status: None,
                                reported_cost_micros: None,
                                unknown_cost_turns: 0,
                                project: job.project.clone(),
                                mode: job.mode,
                                tools: RemoteProjectTools::Ask,
                                held_until_fresh_sync: false,
                                detached: false,
                                ended_problem: None,
                                started: false,
                                accepted_boot_id: None,
                                job: None,
                                queued_receipt_ids: BTreeSet::new(),
                                updated_at: now_ms,
                            });
                            inbox_changed = true;
                            outcome.applied = true;
                            outcome.refused_job_ids.push(job.id.clone());
                        }
                    }
                }
            }

            inbox_changed |= prune_remote_inbox(&mut inbox, now_ms);

            if inbox_changed {
                self.store().save_personal_remote_inbox(&inbox)?;
            }
        }

        if inbox_changed {
            self.notify_machine_change(MachineChange::LocalInboxChanged {
                link_id: link_id.to_owned(),
            });
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_incoming_remote_job(
        &self,
        allow: &MachineAllow,
        assistant_ref: &AssistantRef,
        link_id: &str,
        local_host_id: &str,
        job: &RemoteJob,
        computed_hash: &str,
        local_now_ms: u64,
        server_now_ms: u64,
    ) -> Result<RemoteProjectTools, String> {
        if job.link_id != link_id {
            return Err("That job belongs to an old or unknown link id.".into());
        }
        if job.host_id != local_host_id || job.project.host_id != local_host_id {
            return Err("That job targets a different machine.".into());
        }
        if !job.content_hash.is_empty() && job.content_hash != computed_hash {
            return Err("That job's content hash does not match its payload.".into());
        }
        let tools = check_machine_allow_for_job(allow, assistant_ref, link_id, &job.project)?;
        let checked_project = self.validate_project_identity(job.project.clone())?;

        // Bounded clock skew & 24-hour expiry check on the receiving machine.
        if job.expires_at <= job.created_at
            || job.expires_at > job.created_at.saturating_add(REMOTE_JOB_TTL_MS)
        {
            return Err("That job has an invalid expiry window.".into());
        }
        if local_now_ms.abs_diff(server_now_ms) > MAX_CLOCK_SKEW_MS {
            return Err(
                "Clock difference between machines exceeds 5 minutes; fix system time before starting remote jobs."
                    .into(),
            );
        }
        check_remote_job_expiry(job, false, local_now_ms)?;
        check_remote_job_expiry(job, false, server_now_ms)?;

        // Frozen Alfred ceiling: mode & workers.
        job.ceiling.check_mode(job.mode)?;
        job.ceiling.check_workers(&job.destination.workers)?;

        // Destination and agent validation on this machine.
        let available_profiles = if job.destination.new_thread {
            if job.destination.thread_id.is_some() {
                return Err("A new thread job cannot also name an existing thread.".into());
            }
            if let Some(title) = &job.destination.new_thread_title {
                validate_plain_label(title, MAX_SYNC_TITLE_LEN, "New thread title")?;
            }
            self.saved_handoff_profiles()?
        } else {
            if job.destination.new_thread_title.is_some() {
                return Err("An existing thread job cannot include a new-thread title.".into());
            }
            let thread_id = job
                .destination
                .thread_id
                .as_deref()
                .filter(|id| bounded_id(id))
                .ok_or("Missing destination thread id.")?;
            self.require_not_trashed(thread_id)?;
            let reader = self.store().room_reader()?;
            let room = reader
                .room(thread_id)?
                .ok_or("The destination thread is unavailable on this machine.")?;
            if !thread_belongs_to_project(&room, &checked_project) {
                return Err("The destination thread is outside the allowed project.".into());
            }
            room.snapshot.participants
        };

        let effective_ceiling = effective_ceiling_for_job(job);
        if min_opt(
            effective_ceiling.spend_limit_micros,
            effective_ceiling.daily_limit_micros,
        ) == Some(0)
        {
            return Err("This remote job's spend limit is exhausted.".into());
        }
        for worker_id in &job.destination.workers {
            let mut matches = available_profiles
                .iter()
                .filter(|p| p.id.as_str() == worker_id.as_str());
            let profile = matches
                .next()
                .ok_or_else(|| format!("Unknown agent `{worker_id}` on this machine."))?;
            if matches.next().is_some() {
                return Err(format!("Agent `{worker_id}` is ambiguous on this machine."));
            }
            if !crate::assistant_service::task_worker_eligible(profile) {
                return Err(format!("Agent `{worker_id}` cannot run delegated work."));
            }
            effective_ceiling.check_worker_profile(profile)?;
            if job.mode == TaskMode::Isolated
                && !crate::assistant_isolation::isolated_capable(profile)
            {
                return Err(format!(
                    "Agent `{worker_id}` cannot run isolated work on this machine."
                ));
            }
        }
        Ok(tools)
    }

    #[cfg(test)]
    pub(crate) fn set_remote_test_hook(
        &self,
        step: &'static str,
        hook: impl FnOnce() + Send + 'static,
    ) {
        self.personal_remote
            .test_hooks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(step, Box::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn run_remote_test_hook(&self, step: &'static str) {
        let hook = self
            .personal_remote
            .test_hooks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(step);
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Read `personal-remote-inbox-v1.json` and apply this boot's restart hold to any
    /// accepted unstarted entry from an earlier boot.
    pub(crate) fn load_remote_inbox_with_boot_hold(&self) -> Result<PersonalRemoteInbox, String> {
        let mut inbox = self.store().personal_remote_inbox()?.unwrap_or_default();
        for entry in &mut inbox.jobs {
            if entry.disposition == RemoteInboxDisposition::Accepted
                && !entry.started
                && entry.run_id.is_none()
                && entry.accepted_boot_id.as_deref()
                    != Some(self.personal_remote.boot_nonce.as_str())
            {
                entry.held_until_fresh_sync = true;
            }
        }
        Ok(inbox)
    }

    /// Plain function (never a command): read this machine's durable remote inbox.
    /// Any accepted unstarted job from a previous daemon boot is marked
    /// `held_until_fresh_sync = true` until a fresh sync on this boot confirms no stop.
    pub fn personal_remote_inbox(&self) -> Result<PersonalRemoteInbox, String> {
        let _guard = self
            .personal_remote
            .machine_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.load_remote_inbox_with_boot_hold()
    }

    /// Single authoritative owner lookup for any delegated task lineage.
    ///
    /// - If `lineage.assistant.host_id == local_host_id`: looks ONLY among local
    ///   assistants. Never falls back to remote.
    /// - If `lineage.assistant.host_id != local_host_id`: never looks among local
    ///   assistants and never fabricates a `PersonalAssistant`. Requires a valid
    ///   `RemoteTaskOrigin`, a matching `MachineAllow` with a non-empty `link_id`,
    ///   a matching `RemoteInboxJob` with matching `job_id` and `content_hash`, no
    ///   stop record, and the project still ticked in `allow.projects`.
    ///
    /// Does not take `machine_lock` or `PERSONAL` itself so callers holding them
    /// (or holding `MONITORS`) never deadlock. Callers performing a claim MUST hold
    /// `machine_lock` (remote) or `PERSONAL` (local).
    pub(crate) fn resolve_delegated_owner_in(
        &self,
        assistants_override: Option<&[PersonalAssistant]>,
        lineage: &crate::assistant_tasks::AssistantLineage,
        remote_origin: Option<&crate::assistant_tasks::RemoteTaskOrigin>,
        task_request_id: Option<&str>,
        detached: bool,
    ) -> Result<DelegatedOwner, DelegationBlock> {
        let local_host_id = self
            .local_host_id()
            .map_err(|_| DelegationBlock::Wait(WaitReason::LocalData))?;
        if lineage.assistant.host_id == local_host_id && remote_origin.is_some() {
            return Err(DelegationBlock::Denied(
                "A remote job cannot belong to an assistant on this machine.".into(),
            ));
        }
        if lineage.assistant.host_id == local_host_id {
            let owned;
            let assistants = match assistants_override {
                Some(slice) => slice,
                None => {
                    owned = self
                        .store()
                        .personal()
                        .map_err(DelegationBlock::Denied)?
                        .unwrap_or_default()
                        .assistants;
                    &owned
                }
            };
            let assistant = assistants
                .iter()
                .find(|a| {
                    a.id == lineage.assistant.assistant_id
                        && a.host_id == lineage.assistant.host_id
                })
                .cloned()
                .ok_or_else(|| {
                    DelegationBlock::Denied("The owning assistant is unavailable.".into())
                })?;
            return Ok(DelegatedOwner::Local(assistant));
        }

        if detached {
            return Err(DelegationBlock::Denied(
                "This remote job was detached when this machine turned off the remote assistant."
                    .into(),
            ));
        }
        let origin = remote_origin.ok_or_else(|| {
            DelegationBlock::Denied(
                "This task has a foreign assistant host id without verified remote provenance."
                    .into(),
            )
        })?;
        if origin.job_id.is_empty()
            || !is_valid_link_id(&origin.link_id)
            || origin.content_hash.is_empty()
        {
            return Err(DelegationBlock::Denied(
                "This remote task has incomplete provenance.".into(),
            ));
        }
        if let Some(req_id) = task_request_id {
            if req_id != origin.job_id {
                return Err(DelegationBlock::Denied(
                    "This task's request id does not match its remote job id.".into(),
                ));
            }
        }
        let allows = self
            .store()
            .personal_machine()
            .map_err(|_| DelegationBlock::Wait(WaitReason::LocalData))?
            .unwrap_or_default();
        let allow = allows
            .allows
            .into_iter()
            .find(|a| {
                a.assistant_id == lineage.assistant.assistant_id
                    && a.assistant_host_id == lineage.assistant.host_id
                    && !a.link_id.is_empty()
                    && a.link_id == origin.link_id
                    && a.alfred_endpoint_id.is_some()
            })
            .ok_or_else(|| {
                DelegationBlock::Denied(
                    "This machine no longer permits that remote assistant or link.".into(),
                )
            })?;
        let inbox = self
            .load_remote_inbox_with_boot_hold()
            .map_err(|_| DelegationBlock::Wait(WaitReason::LocalData))?;
        // A stop that arrives after the job had ended for Alfred is about the try that ended.
        // A later one here is this machine's own.
        let stopped = inbox
            .stopped_jobs
            .iter()
            .any(|s| s.link_id == origin.link_id && s.job_id == origin.job_id)
            && !inbox.jobs.iter().any(|j| {
                j.link_id == origin.link_id
                    && j.job_id == origin.job_id
                    && j.content_hash == origin.content_hash
                    && j.disposition == RemoteInboxDisposition::Accepted
                    && j.reported_state == RemoteJobState::Settled
            });
        if stopped {
            return Err(DelegationBlock::Denied(
                "This remote job was stopped.".into(),
            ));
        }
        let entry = inbox
            .jobs
            .into_iter()
            .find(|j| j.link_id == origin.link_id && j.job_id == origin.job_id)
            .ok_or_else(|| {
                DelegationBlock::Denied(
                    "No matching remote inbox entry exists for this task.".into(),
                )
            })?;
        if entry.assistant_id != lineage.assistant.assistant_id
            || entry.assistant_host_id != lineage.assistant.host_id
            || entry.content_hash != origin.content_hash
        {
            return Err(DelegationBlock::Denied(
                "This task's saved hash or link does not match the remote inbox.".into(),
            ));
        }
        if let Some(saved_job) = &entry.job {
            if saved_job.id != origin.job_id
                || saved_job.link_id != origin.link_id
                || saved_job.compute_content_hash() != origin.content_hash
            {
                return Err(DelegationBlock::Denied(
                    "This task's saved remote job payload does not match its hash.".into(),
                ));
            }
        }
        match entry.disposition {
            RemoteInboxDisposition::Accepted => {}
            RemoteInboxDisposition::Stopped => {
                return Err(DelegationBlock::Denied(
                    "This remote job was stopped.".into(),
                ));
            }
            RemoteInboxDisposition::Refused => {
                return Err(DelegationBlock::Denied(
                    entry
                        .refusal_reason
                        .unwrap_or_else(|| "This remote job was refused.".into()),
                ));
            }
        }
        let project = allow
            .projects
            .iter()
            .find(|p| p.workspace_id == lineage.project.workspace_id && p.cwd == lineage.project.cwd)
            .cloned()
            .ok_or_else(|| {
                DelegationBlock::Denied(
                    "That project is no longer enabled for this remote assistant on this machine."
                        .into(),
                )
            })?;
        let alfred_paused = inbox
            .alfred_paused
            .get(&origin.link_id)
            .copied()
            .unwrap_or(false);
        let reached_at = inbox
            .reached_at
            .get(&origin.link_id)
            .copied()
            .or(entry.accepted_at)
            .unwrap_or(0);
        let ceiling = match &entry.job {
            Some(saved_job) => effective_ceiling_for_job(saved_job).tighten(&origin.ceiling),
            None => origin.ceiling.clone(),
        };
        Ok(DelegatedOwner::Remote(RemoteTaskOwner {
            allow,
            project,
            inbox_entry: entry,
            ceiling,
            alfred_paused,
            reached_at,
        }))
    }

    pub(crate) fn resolve_task_owner_in(
        &self,
        assistants_override: Option<&[PersonalAssistant]>,
        task: &crate::assistant_tasks::AssistantTask,
    ) -> Result<DelegatedOwner, DelegationBlock> {
        let lineage = task
            .lineage
            .as_ref()
            .ok_or_else(|| DelegationBlock::Denied("This task has no owning assistant.".into()))?;
        let req_id = task
            .result_data
            .as_ref()
            .and_then(|d| d["requestId"].as_str());
        let detached = task
            .result_data
            .as_ref()
            .is_some_and(|d| d["remoteDetached"] == true);
        self.resolve_delegated_owner_in(
            assistants_override,
            lineage,
            task.remote_origin.as_ref(),
            req_id,
            detached,
        )
    }

    /// True when `task` is a remote-owned task (either carrying `remote_origin` or a foreign `host_id`).
    pub(crate) fn is_remote_owned_task(&self, task: &crate::assistant_tasks::AssistantTask) -> bool {
        if task.remote_origin.is_some() {
            return true;
        }
        let Some(lineage) = &task.lineage else {
            return false;
        };
        self.local_host_id()
            .ok()
            .is_some_and(|local| lineage.assistant.host_id != local)
    }

    /// Alfred's Always ask list for a remote task, ONLY when BOTH Alfred's frozen
    /// ceiling AND this machine's current project permission are Full and the
    /// task is not read-only. `None`: Full access doesn't reach its workers.
    pub(crate) fn remote_task_full_access(
        &self,
        task: &crate::assistant_tasks::AssistantTask,
    ) -> Option<Vec<crate::alfred::policy::Ask>> {
        if task.mode == TaskMode::ReadOnly {
            return None;
        }
        let Ok(DelegatedOwner::Remote(remote)) = self.resolve_task_owner_in(None, task) else {
            return None;
        };
        if remote.ceiling.read_only || !remote.ceiling.may_auto_start(remote.project.tools, false) {
            return None;
        }
        remote.ceiling.always_ask.map(|asks| asks.into_iter().collect())
    }

    /// Core Item D authority check for a remote-owned task. Callers performing a
    /// claim MUST hold `machine_lock`.
    pub(crate) fn check_remote_task_allowed_locked(
        &self,
        remote: &RemoteTaskOwner,
        task: &crate::assistant_tasks::AssistantTask,
        mode: TaskMode,
        profiles: &[apex_core::ParticipantConfig],
        require_running: bool,
        check_standing_auto_start: bool,
        now_ms: u64,
    ) -> Result<(), DelegationBlock> {
        let lineage = task
            .lineage
            .as_ref()
            .ok_or_else(|| DelegationBlock::Denied("Missing task lineage.".into()))?;
        let checked = self
            .validate_project_identity(lineage.project.clone())
            .map_err(DelegationBlock::Denied)?;
        if checked != lineage.project
            || !works_in_project(&task.owner.cwd, &task.owner.host_id, &checked)
        {
            return Err(DelegationBlock::Denied("Project identity changed.".into()));
        }
        if require_running {
            if remote.inbox_entry.held_until_fresh_sync {
                return Err(DelegationBlock::Wait(WaitReason::HeldUntilFreshSync));
            }
            if remote.alfred_paused {
                return Err(DelegationBlock::Wait(WaitReason::AlfredPaused));
            }
        }
        let never_started = task.attempts.is_empty()
            && !remote.inbox_entry.started
            && remote.inbox_entry.run_id.is_none();
        if never_started {
            // The deadline stops an old job from starting by itself. A proposal this
            // machine already accepted stays open until a person here answers it.
            let starts_itself = task
                .result_data
                .as_ref()
                .is_some_and(|d| d["standingTrust"] == true && d["humanApproved"] != true);
            if starts_itself
                && (remote.inbox_entry.expires_at == 0
                    || now_ms >= remote.inbox_entry.expires_at)
            {
                return Err(DelegationBlock::Denied(
                    "This remote job expired before starting.".into(),
                ));
            }
            if remote.inbox_entry.job.is_none() {
                return Err(DelegationBlock::Denied(
                    "This accepted remote job has no saved job details, so it cannot start.".into(),
                ));
            }
            if require_running
                && (remote.ceiling.spend_limit_micros.is_some() || remote.ceiling.daily_limit_micros.is_some())
                // A last contact in the future means this clock was set back, so nobody knows how long ago it was.
                && now_ms.checked_sub(remote.reached_at).is_none_or(|since| since > UNREACHED_START_MS)
            {
                return Err(DelegationBlock::Wait(WaitReason::LimitUnchecked));
            }
        }
        remote
            .ceiling
            .check_mode(mode)
            .map_err(DelegationBlock::Denied)?;
        let worker_ids: Vec<String> = profiles.iter().map(|p| p.id.to_string()).collect();
        remote
            .ceiling
            .check_workers(&worker_ids)
            .map_err(DelegationBlock::Denied)?;
        for profile in profiles {
            if !crate::assistant_service::task_worker_eligible(profile) {
                return Err(DelegationBlock::Denied(format!(
                    "Worker `{}` cannot run delegated work.",
                    profile.id
                )));
            }
            remote
                .ceiling
                .check_worker_profile(profile)
                .map_err(DelegationBlock::Denied)?;
            if mode == TaskMode::Isolated
                && !crate::assistant_isolation::isolated_capable(profile)
            {
                return Err(DelegationBlock::Denied(format!(
                    "Worker `{}` cannot run isolated work on this machine.",
                    profile.id
                )));
            }
        }
        let effective_spend_limit = min_opt(
            remote.ceiling.spend_limit_micros,
            remote.ceiling.daily_limit_micros,
        );
        if effective_spend_limit == Some(0) {
            return Err(DelegationBlock::Denied(
                "This remote job's spend limit is exhausted.".into(),
            ));
        }
        let standing = check_standing_auto_start
            && task.attempts.is_empty()
            && task
                .result_data
                .as_ref()
                .is_some_and(|d| d["standingTrust"] == true && d["humanApproved"] != true);
        if standing {
            if effective_spend_limit.is_some()
                && !remote.ceiling.unknown_cost_ok
                && profiles.iter().any(|p| {
                    matches!(
                        p.backend,
                        apex_core::Backend::OpenAiCompatible { .. } | apex_core::Backend::Cli { .. }
                    )
                })
            {
                return Err(DelegationBlock::DowngradeToProposal(
                    "This worker may not report cost, and Alfred's frozen budget does not allow unknown cost."
                        .into(),
                ));
            }
            if !remote.ceiling.auto_start || remote.ceiling.always_ask.is_none() {
                return Err(DelegationBlock::Denied(
                    "Alfred's frozen ceiling does not allow automatic start.".into(),
                ));
            }
            if remote.project.tools == RemoteProjectTools::Full && !remote.ceiling.may_auto_start(remote.project.tools, false) {
                return Err(DelegationBlock::DowngradeToProposal(
                    "Alfred must ask before reading files, so press Start to run it.".into(),
                ));
            }
            if remote.project.tools != RemoteProjectTools::Full {
                return Err(DelegationBlock::DowngradeToProposal(
                    "This project changed from Full to Ask before the job started; press Start to run it."
                        .into(),
                ));
            }
            if let Some(saved_hash) = task
                .result_data
                .as_ref()
                .and_then(|d| d["standingWorkerHash"].as_str())
            {
                let current_hash =
                    crate::assistant_delegation::standing_worker_hash(profiles, mode);
                if saved_hash != current_hash {
                    return Err(DelegationBlock::Denied(
                        "The saved worker configuration changed; this queued remote job is no longer authorized to auto-start."
                            .into(),
                    ));
                }
            }
            if let (Some(daily), Some(day)) =
                (remote.ceiling.daily_limit_micros, remote.ceiling.budget_day)
            {
                if task
                    .result_data
                    .as_ref()
                    .and_then(|d| d["budgetDay"].as_u64())
                    != Some(day)
                    || !self.assistant_tasks.standing_budget_available(task, day, daily)
                {
                    return Err(DelegationBlock::Denied(
                        "This remote job no longer fits Alfred's frozen daily budget.".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Item F + Item D check when a person presses Start (`approve`) on a remote proposal.
    /// The caller holds `machine_lock` until the approval is saved.
    pub(crate) fn check_remote_approval_allowed_held(
        &self,
        task: &crate::assistant_tasks::AssistantTask,
        mode: TaskMode,
        profiles: &[apex_core::ParticipantConfig],
    ) -> Result<(), DelegationBlock> {
        let DelegatedOwner::Remote(remote) = self.resolve_task_owner_in(None, task)? else {
            return Ok(());
        };
        self.check_remote_task_allowed_locked(&remote, task, mode, profiles, true, false, now())
    }

    /// A person's message is on its way into a job that was stopped partway for it. If it never
    /// arrives (Deck was closed, the connection dropped), the job ends when the wait is over.
    pub(crate) fn wait_for_steer(self: &std::sync::Arc<Self>, task_id: &str, run_id: &str) {
        {
            let mut steered = self.personal_remote.steered_tasks.lock().unwrap_or_else(|p| p.into_inner());
            let at = std::time::Instant::now();
            steered.retain(|_, (_, until)| at < *until);
            steered.insert(task_id.to_owned(), (run_id.to_owned(), at + STEER_WAIT));
        }
        if !matches!(self.assistant_tasks.get(task_id), Ok(Some(task)) if task.remote_origin.is_some()) {
            return;
        }
        let host = std::sync::Arc::downgrade(self);
        self.runtime().spawn(async move {
            tokio::time::sleep(STEER_WAIT + std::time::Duration::from_millis(100)).await;
            let Some(host) = host.upgrade() else { return };
            if let Err(error) = host.personal_remote_process_inbox() {
                eprintln!("Linked machine job status: {error}");
            }
        });
    }

    /// Sync a remote-owned task's latest status, ids, and cost into `personal-remote-inbox-v1.json`.
    /// Calls `personal_remote_update_job_status` OUTSIDE `machine_lock`, and reports Settled once
    /// when no run is active.
    pub(crate) fn sync_remote_task_status_to_inbox(
        &self,
        task: &crate::assistant_tasks::AssistantTask,
    ) -> Result<bool, String> {
        let Some(origin) = &task.remote_origin else {
            return Ok(false);
        };
        if task
            .result_data
            .as_ref()
            .is_some_and(|d| d["remoteDetached"] == true)
        {
            return Ok(false);
        }
        let last_attempt = task.attempts.last();
        let active_run = self
            .assistant_runs
            .lock()
            .unwrap()
            .get(&task.id)
            .is_some_and(|r| !r.finished.load(std::sync::atomic::Ordering::SeqCst))
            || last_attempt.is_some_and(|a| a.finished_at_ms.is_none());
        let transient_interrupt = task.status == TaskStatus::Interrupted
            && task.result.as_deref() == Some(crate::assistant_service::STEERED_RESULT)
            && self
                .personal_remote
                .steered_tasks
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&task.id)
                .is_some_and(|(run_id, until)| {
                    last_attempt.is_some_and(|a| a.run_id == *run_id) && std::time::Instant::now() < *until
                });
        let ended = !active_run
            && matches!(
                task.status,
                TaskStatus::ReadyForReview
                    | TaskStatus::Done
                    | TaskStatus::Failed
                    | TaskStatus::Interrupted
            );
        let cancelling =
            task.control.desired_state == crate::assistant_tasks::DesiredState::Cancelled;
        let stop_in_progress = self
            .personal_remote
            .stopping_tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&task.id);
        let reported_state = |stopped: bool| {
            if task.status == TaskStatus::Cancelled {
                RemoteJobState::Stopped
            } else if !ended || (stopped && stop_in_progress) {
                RemoteJobState::Accepted
            } else if stopped && (cancelling || transient_interrupt) {
                // Nothing resumes a stopped job, so an interrupted one is over.
                RemoteJobState::Stopped
            } else if transient_interrupt {
                RemoteJobState::Accepted
            } else {
                RemoteJobState::Settled
            }
        };
        let thread_id = task.execution_thread_id.clone();
        let run_id = last_attempt.map(|a| a.run_id.clone());
        let started = !task.attempts.is_empty();
        let cost_micros = task.usage.as_ref().and_then(|u| u.cost_micros);
        let unknown_cost_turns = task
            .usage
            .as_ref()
            .map(|u| u.unknown_cost_turns)
            .filter(|&n| n > 0);

        let (needs_update, reported_state) = {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let inbox = self.store().personal_remote_inbox()?.unwrap_or_default();
            let Some(entry) = inbox
                .jobs
                .iter()
                .find(|j| j.link_id == origin.link_id && j.job_id == origin.job_id)
            else {
                return Ok(false);
            };
            if entry.content_hash != origin.content_hash || entry.reported_state.is_terminal() {
                return Ok(false);
            }
            let reported_state =
                reported_state(entry.disposition == RemoteInboxDisposition::Stopped);
            let needs_update = entry.reported_state != reported_state
                || entry.machine_task_id.as_deref() != Some(task.id.as_str())
                || (thread_id.is_some() && entry.thread_id != thread_id)
                || (run_id.is_some() && entry.run_id != run_id)
                || (started && !entry.started)
                || entry.machine_status != Some(task.status)
                || (cost_micros.is_some() && entry.reported_cost_micros != cost_micros)
                || unknown_cost_turns.is_some_and(|u| u > entry.unknown_cost_turns);
            (needs_update, reported_state)
        };
        if !needs_update {
            return Ok(false);
        }
        self.personal_remote_update_job_status(
            &origin.link_id,
            &origin.job_id,
            reported_state,
            Some(task.id.clone()),
            thread_id,
            run_id,
            Some(task.status),
            cost_micros,
            unknown_cost_turns,
        )?;
        Ok(true)
    }

    pub(crate) fn sync_remote_workspace_tasks_to_inbox(
        &self,
        workspace_id: &str,
    ) -> Result<(), String> {
        let mut tasks = self
            .assistant_tasks
            .list(Some(workspace_id))
            .map_err(|e| e.to_string())?;
        tasks.retain(|task| task.remote_origin.is_some());
        if tasks.is_empty() {
            return Ok(());
        }
        // Read the inbox once and leave out jobs that were already settled.
        let inbox = self.personal_remote_inbox()?;
        tasks.retain(|task| {
            task.remote_origin.as_ref().is_some_and(|origin| {
                inbox.jobs.iter().any(|j| {
                    j.link_id == origin.link_id
                        && j.job_id == origin.job_id
                        && !j.reported_state.is_terminal()
                })
            })
        });
        for task in tasks {
            if let Err(error) = self.sync_remote_task_status_to_inbox(&task) {
                eprintln!("Linked machine job status: {error}");
            }
        }
        Ok(())
    }

    /// Demote an unstarted standing-trust remote task to `Proposed` when its project
    /// moved from Full to Ask before start, and report `Proposed` back to Alfred's host.
    pub(crate) fn demote_remote_task_to_proposal(
        &self,
        task: &crate::assistant_tasks::AssistantTask,
        reason: &str,
    ) -> Result<bool, String> {
        let demoted = {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut tries = 0;
            loop {
                let Some(current) = self
                    .assistant_tasks
                    .get(&task.id)
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(false);
                };
                if current.status != TaskStatus::Queued || !current.attempts.is_empty() {
                    return Ok(false);
                }
                tries += 1;
                match self.assistant_tasks.demote_queued_remote_to_proposal(
                    &current.id,
                    current.revision,
                    &current.owner,
                    reason,
                ) {
                    Ok(demoted) => break demoted,
                    // Its start saved a note just now. Look again, it still waits.
                    Err(error) if error.kind == crate::assistant_tasks::TaskErrorKind::StaleRevision && tries < 5 => {}
                    Err(error)
                        if matches!(
                            error.kind,
                            crate::assistant_tasks::TaskErrorKind::StaleRevision
                                | crate::assistant_tasks::TaskErrorKind::InvalidTransition
                        ) =>
                    {
                        return Ok(false);
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
        };
        let _ = self.sync_remote_task_status_to_inbox(&demoted);
        // A start still ending removes its own thread when it is done.
        if !self.assistant_runs.lock().unwrap().contains_key(&demoted.id) {
            self.drop_prepared_thread(crate::assistant_tasks::execution_thread_for(task));
        }
        self.assistant_changed(&demoted.owner.workspace_id);
        Ok(true)
    }

    /// Plain function (never a command): process accepted, non-held, unstarted inbox jobs,
    /// repair existing tasks, cancel stopped local tasks, and dispatch ready queued jobs.
    pub fn personal_remote_process_inbox(self: &std::sync::Arc<Self>) -> Result<(), String> {
        self.personal_remote_process_inbox_at(now())
    }

    /// Time-injectable version of `personal_remote_process_inbox`.
    pub fn personal_remote_process_inbox_at(
        self: &std::sync::Arc<Self>,
        now_ms: u64,
    ) -> Result<(), String> {
        // Nothing is saved inside an update's sealed window; the next pass looks again.
        let Ok(_maintenance) = self.maintenance.enter() else {
            return Ok(());
        };
        let ready_queued = self.personal_remote_process_inbox_only_at(now_ms)?;
        for task in ready_queued {
            // One job must not keep the others from starting.
            if let Err(error) = self.redispatch_queued(&task) {
                eprintln!("Linked machine job start: {error}");
            }
        }
        // A result or question that could not be saved when it happened is tried again here.
        let tasks = self.assistant_tasks.list(None).map_err(|e| e.to_string())?;
        self.reconcile_remote_delegation_results(&tasks);
        Ok(())
    }

    /// Internal non-recursive inbox processing pass called by both
    /// `personal_remote_process_inbox_at` and `redispatch_recovered_queued`.
    /// Returns ready queued remote tasks (caller dispatches them).
    pub(crate) fn personal_remote_process_inbox_only_at(
        self: &std::sync::Arc<Self>,
        now_ms: u64,
    ) -> Result<Vec<crate::assistant_tasks::AssistantTask>, String> {
        self.finish_project_removals();
        let (stopped_pairs, accepted_pairs) = {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let inbox = self.load_remote_inbox_with_boot_hold()?;
            let mut stopped: Vec<(String, String)> = Vec::new();
            let mut seen_stopped: BTreeSet<(String, String)> = BTreeSet::new();
            for s in &inbox.stopped_jobs {
                if seen_stopped.insert((s.link_id.clone(), s.job_id.clone())) {
                    stopped.push((s.link_id.clone(), s.job_id.clone()));
                }
            }
            for j in &inbox.jobs {
                if j.disposition == RemoteInboxDisposition::Stopped
                    && seen_stopped.insert((j.link_id.clone(), j.job_id.clone()))
                {
                    stopped.push((j.link_id.clone(), j.job_id.clone()));
                }
            }
            let accepted: Vec<(String, String)> = inbox
                .jobs
                .iter()
                .filter(|j| {
                    j.disposition == RemoteInboxDisposition::Accepted
                        && !j.reported_state.is_terminal()
                })
                .map(|j| (j.link_id.clone(), j.job_id.clone()))
                .collect();
            (stopped, accepted)
        };

        // 1. Finish any pending local stop/cancellation (including recovery after a crash
        //    between saving a stop in the inbox and cancelling the local task).
        for (link_id, job_id) in stopped_pairs {
            if let Err(error) = self.cancel_or_signal_stopped_remote_task(&link_id, &job_id) {
                eprintln!("Linked machine job stop: {error}");
            }
        }

        // 2. Repair existing tasks and create newly accepted non-held jobs.
        let mut ready_queued = Vec::new();
        for (link_id, job_id) in accepted_pairs {
            match self.process_one_remote_inbox_job(&link_id, &job_id, now_ms) {
                Ok(Some(task)) => ready_queued.push(task),
                Ok(None) => {}
                Err(error) => eprintln!("Linked machine job: {error}"),
            }
        }
        Ok(ready_queued)
    }

    /// Finish turning projects off where the permission was saved and the rest wasn't, because
    /// the service ended or a save failed. Every pass tries again until nothing is left.
    fn finish_project_removals(&self) {
        let mut called_off = Vec::new();
        let mut affected = BTreeSet::new();
        let mut links = Vec::new();
        let finished = (|| -> Result<(), String> {
            let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            let Some(allows) = self.store().personal_machine()? else { return Ok(()) };
            let Some(inbox) = self.store().personal_remote_inbox()? else { return Ok(()) };
            for allow in allows.allows.iter().filter(|allow| !allow.link_id.is_empty()) {
                let left = inbox.jobs.iter().any(|j| {
                    j.link_id == allow.link_id
                        && !j.detached
                        && j.disposition == RemoteInboxDisposition::Accepted
                        && !j.reported_state.is_terminal()
                        && !allow.projects.iter().any(|p| p.workspace_id == j.project.workspace_id && p.cwd == j.project.cwd)
                });
                if left {
                    self.close_removed_projects_locked(allow, &mut called_off, &mut affected)?;
                    links.push(allow.link_id.clone());
                }
            }
            Ok(())
        })();
        if let Err(error) = finished {
            eprintln!("Linked machine project turned off: {error}");
        }
        self.stop_preparing(&called_off);
        for workspace_id in affected {
            self.assistant_changed(&workspace_id);
        }
        for link_id in links {
            self.notify_machine_change(MachineChange::LocalInboxChanged { link_id });
        }
    }

    fn cancel_or_signal_stopped_remote_task(
        self: &std::sync::Arc<Self>,
        link_id: &str,
        job_id: &str,
    ) -> Result<(), String> {
        let Some((_, task)) = self
            .assistant_tasks
            .handoff_for_request(job_id)
            .map_err(|e| e.to_string())?
        else {
            return Ok(());
        };
        if task
            .remote_origin
            .as_ref()
            .is_none_or(|o| o.job_id != job_id || o.link_id != link_id)
        {
            return Ok(());
        }
        if task
            .result_data
            .as_ref()
            .is_some_and(|d| d["remoteDetached"] == true)
        {
            return Ok(());
        }
        if matches!(
            task.status,
            TaskStatus::Done
                | TaskStatus::ReadyForReview
                | TaskStatus::Applying
                | TaskStatus::Failed
                | TaskStatus::Interrupted
                | TaskStatus::Cancelled
        ) {
            // It ended already; the inbox may not say so yet.
            self.sync_remote_task_status_to_inbox(&task)?;
            return Ok(());
        }
        // Once the job has ended for Alfred, a later try here is this machine's own.
        let entry = {
            let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            self.store()
                .personal_remote_inbox()?
                .unwrap_or_default()
                .jobs
                .into_iter()
                .find(|j| j.link_id == link_id && j.job_id == job_id)
        };
        if entry.is_some_and(|entry| {
            entry.reported_state == RemoteJobState::Settled
                || (entry.reported_state.is_terminal()
                    && task.attempts.last().map(|a| &a.run_id) != entry.run_id.as_ref())
        }) {
            return Ok(());
        }
        let active_run = self.assistant_runs.lock().unwrap().get(&task.id).cloned();
        if task.attempts.is_empty() && active_run.is_none() {
            // Unstarted task with no active run: cancel synchronously.
            let controlled = match self.assistant_tasks.control(
                &task.id,
                task.revision,
                &task.owner,
                crate::assistant_tasks::DesiredState::Cancelled,
                None,
            ) {
                Ok(t) => t,
                Err(_) => return Ok(()),
            };
            if controlled.status != TaskStatus::Cancelled {
                let _ = self.assistant_tasks.transition(
                    &controlled.id,
                    controlled.revision,
                    &controlled.owner,
                    TaskStatus::Cancelled,
                    Some("Stopped by remote assistant.".into()),
                );
            }
            self.assistant_changed(&task.owner.workspace_id);
        } else {
            // Started or dispatching task: signal stop immediately and finish cancellation via
            // the same path as `personal_handoff_control_impl` Stop.
            if let Some(run) = active_run {
                run.stop.store(true, std::sync::atomic::Ordering::SeqCst);
                run.stop_tx.send_replace(true);
            }
            if let Some(child) = &task.execution_thread_id {
                if let Ok(handle) = self.handle(child) {
                    handle.runtime.stop(None);
                }
            }
            let host = std::sync::Arc::clone(self);
            let tid = task.id.clone();
            self.runtime().spawn(async move { host.finish_remote_stop(&tid).await });
        }
        Ok(())
    }

    /// Async stop pass called right after `personal_remote_apply_at` releases its locks.
    /// Uses the same cancellation path as Stop today, split out so it needs no local assistant.
    pub async fn personal_remote_stop_local_tasks(
        self: &std::sync::Arc<Self>,
        link_id: &str,
        job_ids: &[String],
    ) {
        for job_id in job_ids {
            let task = match self.assistant_tasks.handoff_for_request(job_id) {
                Ok(Some((_, task))) => task,
                _ => continue,
            };
            if task
                .remote_origin
                .as_ref()
                .is_none_or(|o| o.job_id != *job_id || o.link_id != link_id)
            {
                continue;
            }
            if task
                .result_data
                .as_ref()
                .is_some_and(|d| d["remoteDetached"] == true)
            {
                continue;
            }
            self.finish_remote_stop(&task.id).await;
        }
    }

    /// Whether this job has a local task that hasn't been cancelled yet. Unreadable
    /// tasks count as live, so a stop is never confirmed on a guess.
    fn remote_job_has_live_task(&self, link_id: &str, job_id: &str) -> bool {
        match self.assistant_tasks.handoff_for_request(job_id) {
            Ok(Some((_, task))) => {
                task.status != TaskStatus::Cancelled
                    && task
                        .remote_origin
                        .as_ref()
                        .is_some_and(|o| o.job_id == job_id && o.link_id == link_id)
            }
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// End a stopped remote job's worker, then report how it ended. What fails here
    /// is tried again when Alfred repeats the stop, and after a restart.
    async fn finish_remote_stop(self: &std::sync::Arc<Self>, task_id: &str) {
        let first = self
            .personal_remote
            .stopping_tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(task_id.to_owned());
        if !first {
            return;
        }
        let stopped = self.stop_delegated_task_retrying(task_id).await;
        self.personal_remote
            .stopping_tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(task_id);
        if let Err(error) = stopped {
            eprintln!("Linked machine job stop: {error}");
        }
        if let Ok(Some(task)) = self.assistant_tasks.get(task_id) {
            if let Err(error) = self.sync_remote_task_status_to_inbox(&task) {
                eprintln!("Linked machine job stop: {error}");
            }
        }
    }

    async fn stop_delegated_task_retrying(
        self: &std::sync::Arc<Self>,
        task_id: &str,
    ) -> Result<(), String> {
        for attempt in 0..4 {
            match self.stop_delegated_task(task_id).await {
                Ok((_, crate::personal_handoff::ControlOutcome::Stopping, error)) => {
                    return Err(error.unwrap_or_else(|| "The worker is still stopping.".into()));
                }
                Ok(_) => return Ok(()),
                Err(error)
                    if attempt < 3
                        && (error.contains("revision is stale")
                            || error == crate::assistant_tasks::TASK_CHANGED) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn process_one_remote_inbox_job(
        self: &std::sync::Arc<Self>,
        link_id: &str,
        job_id: &str,
        now_ms: u64,
    ) -> Result<Option<crate::assistant_tasks::AssistantTask>, String> {
        enum Action {
            Done,
            NotifyInbox,
            SyncExisting {
                task: crate::assistant_tasks::AssistantTask,
                ready_queued: bool,
            },
            Created {
                task: crate::assistant_tasks::AssistantTask,
                workspace_id: String,
                ready_queued: bool,
            },
            CancelStopped,
        }

        let action = {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut inbox = self.load_remote_inbox_with_boot_hold()?;
            let Some(idx) = inbox
                .jobs
                .iter()
                .position(|j| j.link_id == link_id && j.job_id == job_id)
            else {
                return Ok(None);
            };
            if inbox.jobs[idx].disposition != RemoteInboxDisposition::Accepted
                || inbox.jobs[idx].reported_state.is_terminal()
            {
                return Ok(None);
            }
            let alfred_paused = inbox.alfred_paused.get(link_id).copied().unwrap_or(false);

            // A saved stop tombstone always wins.
            if inbox
                .stopped_jobs
                .iter()
                .any(|s| s.link_id == link_id && s.job_id == job_id)
            {
                let ending = self.remote_job_has_live_task(link_id, job_id);
                stop_inbox_entry_in(&mut inbox.jobs[idx], ending, now_ms);
                self.store().save_personal_remote_inbox(&inbox)?;
                Action::CancelStopped
            } else if let Some((_, existing_task)) = self
                .assistant_tasks
                .handoff_for_request(job_id)
                .map_err(|e| e.to_string())?
            {
                // Existing task check runs BEFORE building a new preparation (even if the
                // project's monitor revision changed or the job expired after creation).
                let entry = &inbox.jobs[idx];
                let origin_matches = existing_task.remote_origin.as_ref().is_some_and(|o| {
                    o.job_id == entry.job_id
                        && o.link_id == entry.link_id
                        && o.content_hash == entry.content_hash
                });
                if !origin_matches {
                    refuse_inbox_entry_in(
                        &mut inbox.jobs[idx],
                        "An existing task with this request id does not match the remote job's hash or link.",
                        now_ms,
                    );
                    self.store().save_personal_remote_inbox(&inbox)?;
                    Action::NotifyInbox
                } else {
                    let ready_queued = existing_task.status == TaskStatus::Queued
                        && existing_task.attempts.is_empty()
                        && !entry.held_until_fresh_sync
                        && !alfred_paused
                        && !existing_task
                            .result_data
                            .as_ref()
                            .is_some_and(|d| d["remoteDetached"] == true);
                    Action::SyncExisting {
                        task: existing_task,
                        ready_queued,
                    }
                }
            } else if inbox.jobs[idx].held_until_fresh_sync
                || inbox.jobs[idx].started
                || inbox.jobs[idx].run_id.is_some()
            {
                Action::Done
            } else {
                // Brand-new task creation for an accepted, non-held, unstarted inbox job.
                let entry_snapshot = inbox.jobs[idx].clone();
                match self.create_task_for_remote_inbox_entry_locked(
                    &entry_snapshot,
                    alfred_paused,
                    now_ms,
                ) {
                    Ok(Some(task)) => {
                        let ready_queued =
                            task.status == TaskStatus::Queued && task.attempts.is_empty();
                        let workspace_id = task.owner.workspace_id.clone();
                        Action::Created {
                            task,
                            workspace_id,
                            ready_queued,
                        }
                    }
                    Ok(None) => Action::Done, // Waiting (e.g., Alfred paused for an auto-start job)
                    // The job stays accepted and is tried again until it expires.
                    Err(DelegationBlock::Wait(_)) => Action::Done,
                    Err(DelegationBlock::Denied(reason))
                    | Err(DelegationBlock::DowngradeToProposal(reason)) => {
                        refuse_inbox_entry_in(&mut inbox.jobs[idx], &reason, now_ms);
                        self.store().save_personal_remote_inbox(&inbox)?;
                        Action::NotifyInbox
                    }
                }
            }
        };

        match action {
            Action::Done => Ok(None),
            Action::NotifyInbox => {
                self.notify_machine_change(MachineChange::LocalInboxChanged {
                    link_id: link_id.to_owned(),
                });
                Ok(None)
            }
            Action::CancelStopped => {
                self.notify_machine_change(MachineChange::LocalInboxChanged {
                    link_id: link_id.to_owned(),
                });
                self.cancel_or_signal_stopped_remote_task(link_id, job_id)?;
                Ok(None)
            }
            Action::SyncExisting { task, ready_queued } => {
                let _ = self.sync_remote_task_status_to_inbox(&task)?;
                Ok(ready_queued.then_some(task))
            }
            Action::Created {
                task,
                workspace_id,
                ready_queued,
            } => {
                #[cfg(test)]
                if self
                    .personal_remote
                    .skip_inbox_save_after_create
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    return Ok(None);
                }
                let _ = self.sync_remote_task_status_to_inbox(&task)?;
                self.assistant_changed(&workspace_id);
                Ok(ready_queued.then_some(task))
            }
        }
    }

    /// Must be called while holding `self.personal_remote.machine_lock`.
    /// Returns `Ok(Some(task))` when created, `Ok(None)` when temporarily waiting (Alfred paused),
    /// `Err(Denied)` when permanently refused, or `Err(Wait)` when this machine could not read
    /// or save its own data just now.
    fn create_task_for_remote_inbox_entry_locked(
        &self,
        entry: &RemoteInboxJob,
        alfred_paused: bool,
        now_ms: u64,
    ) -> Result<Option<crate::assistant_tasks::AssistantTask>, DelegationBlock> {
        let denied = DelegationBlock::Denied;
        let busy = |error: String| {
            eprintln!("Linked machine job waits: {error}");
            DelegationBlock::Wait(WaitReason::LocalData)
        };
        let Some(saved_job) = entry.job.clone() else {
            return Err(denied(
                "This accepted remote job has no saved job details, so it cannot be created."
                    .into(),
            ));
        };
        if saved_job.id != entry.job_id
            || saved_job.link_id != entry.link_id
            || saved_job.compute_content_hash() != entry.content_hash
        {
            return Err(denied(
                "This remote job's saved payload does not match its content hash.".into(),
            ));
        }
        if entry.expires_at == 0 || now_ms >= entry.expires_at || now_ms >= saved_job.expires_at {
            return Err(denied("This remote job expired before it could be created.".into()));
        }

        let local_host_id = self.local_host_id().map_err(busy)?;
        if saved_job.host_id != local_host_id || saved_job.project.host_id != local_host_id {
            return Err(denied("That job targets a different machine.".into()));
        }
        let allows = self.store().personal_machine().map_err(busy)?.unwrap_or_default();
        let allow = allows
            .allows
            .into_iter()
            .find(|a| {
                a.assistant_id == entry.assistant_id
                    && a.assistant_host_id == entry.assistant_host_id
                    && !a.link_id.is_empty()
                    && a.link_id == entry.link_id
                    && a.alfred_endpoint_id.is_some()
                    && a.host_id == local_host_id
            })
            .ok_or_else(|| {
                denied("This machine no longer permits that remote assistant or link.".into())
            })?;
        let allowed_project = allow
            .projects
            .iter()
            .find(|p| p.workspace_id == saved_job.project.workspace_id && p.cwd == saved_job.project.cwd)
            .cloned()
            .ok_or_else(|| {
                denied(
                    "That project is no longer enabled for this remote assistant on this machine."
                        .into(),
                )
            })?;

        // Validate project strictly from this machine's own saved data.
        let checked_project = self.validate_project_identity(ProjectRef {
            host_id: local_host_id.clone(),
            workspace_id: allowed_project.workspace_id.clone(),
            cwd: allowed_project.cwd.clone(),
        })
        .map_err(denied)?;
        if checked_project.workspace_id != saved_job.project.workspace_id
            || checked_project.cwd != saved_job.project.cwd
        {
            return Err(denied("Project identity changed on this machine.".into()));
        }

        // What this machine allowed when it accepted the job, or allows now, whichever is stricter:
        // turning Full on later never starts a job that was accepted as a proposal.
        let tools = if entry.tools == RemoteProjectTools::Full {
            allowed_project.tools
        } else {
            RemoteProjectTools::Ask
        };

        let effective_ceiling = effective_ceiling_for_job(&saved_job);
        effective_ceiling.check_mode(saved_job.mode).map_err(denied)?;
        effective_ceiling
            .check_workers(&saved_job.destination.workers)
            .map_err(denied)?;
        let effective_spend_limit = min_opt(
            effective_ceiling.spend_limit_micros,
            effective_ceiling.daily_limit_micros,
        );
        if effective_spend_limit == Some(0) {
            return Err(denied("This remote job's spend limit is exhausted.".into()));
        }

        // If BOTH sides want automatic start and Alfred is currently paused, WAIT
        // (do not refuse, cancel, or permanently demote to an Ask proposal).
        if alfred_paused && effective_ceiling.may_auto_start(tools, false) {
            return Ok(None);
        }

        // Connect the project coordinator on this machine if newly ticked.
        let monitor = self.project_coordinator(&checked_project).map_err(busy)?;
        // The coordinator is found by workspace id alone, and a workspace can have moved.
        if !works_in_project(&monitor.cwd, &monitor.host_id, &checked_project) {
            return Err(denied(
                "This project's saved folder changed on this machine. Open the project there, then try again."
                    .into(),
            ));
        }
        let owner = crate::assistant_tasks::TaskOwner {
            workspace_id: monitor.workspace_id.clone(),
            cwd: monitor.cwd.clone(),
            host_id: monitor.host_id.clone(),
            conversation_id: monitor.conversation_id.clone(),
        };

        // Resolve worker profiles strictly from this machine's saved profiles/threads.
        let profiles = self
            .selected_handoff_profiles(&saved_job.destination, &owner)
            .map_err(denied)?;
        for profile in &profiles {
            if !crate::assistant_service::task_worker_eligible(profile) {
                return Err(denied(format!(
                    "Worker `{}` cannot run delegated work.",
                    profile.id
                )));
            }
            effective_ceiling
                .check_worker_profile(profile)
                .map_err(denied)?;
            if saved_job.mode == TaskMode::Isolated
                && !crate::assistant_isolation::isolated_capable(profile)
            {
                return Err(denied(format!(
                    "Worker `{}` cannot run isolated work on this machine.",
                    profile.id
                )));
            }
        }
        let has_unknown_cost_worker = profiles.iter().any(|p| {
            matches!(
                p.backend,
                apex_core::Backend::OpenAiCompatible { .. } | apex_core::Backend::Cli { .. }
            )
        });
        let auto_start = effective_ceiling.may_auto_start(tools, alfred_paused)
            && !(effective_spend_limit.is_some()
                && !effective_ceiling.unknown_cost_ok
                && has_unknown_cost_worker);

        let lineage = crate::assistant_tasks::AssistantLineage {
            assistant: AssistantRef {
                host_id: entry.assistant_host_id.clone(),
                assistant_id: entry.assistant_id.clone(),
            },
            project: checked_project,
            source_event_id: saved_job.source_event_id.clone(),
            delegation_id: saved_job.delegation_id.clone(),
        };
        let preparation = crate::assistant_tasks::HandoffPreparation {
            request_id: saved_job.id.clone(),
            batch_id: saved_job.delegation_id.clone(),
            owner,
            revision: monitor.revision,
            original_request: saved_job.original_request.clone(),
            brief: saved_job.brief.clone(),
            destination: saved_job.destination.clone(),
            mode: saved_job.mode,
            review_criteria: saved_job.review_criteria.clone(),
            lineage: Some(lineage),
            context: None,
        };
        let remote_origin = crate::assistant_tasks::RemoteTaskOrigin {
            job_id: saved_job.id.clone(),
            link_id: entry.link_id.clone(),
            content_hash: entry.content_hash.clone(),
            ceiling: effective_ceiling.clone(),
        };
        let authority = if auto_start {
            Some(crate::assistant_tasks::StandingHandoffAuthority {
                policy_hash: remote_standing_policy_hash(
                    &allow,
                    &allowed_project,
                    &effective_ceiling,
                ),
                worker_hash: crate::assistant_delegation::standing_worker_hash(
                    &profiles,
                    saved_job.mode,
                ),
                budget_day: saved_job
                    .budget_day
                    .or(effective_ceiling.budget_day)
                    .unwrap_or(0),
                remaining_budget_micros: effective_spend_limit,
                unknown_cost_accepted: effective_ceiling.unknown_cost_ok,
                always_ask: effective_ceiling.always_ask.iter().flatten().copied().collect(),
            })
        } else {
            None
        };

        let response = self.prepare_project_handoff_authorized_gated_remote(
            preparation,
            authority,
            None,
            Some(remote_origin),
        )
        .map_err(busy)?;
        let task: crate::assistant_tasks::AssistantTask =
            serde_json::from_value(response["task"].clone()).map_err(|e| busy(e.to_string()))?;
        Ok(Some(task))
    }

    /// Scrub outside paths, local data/worktree paths, and secrets from text
    /// sent back to Alfred's host, bounding it to `MAX_SYNC_REPORT_TEXT_LEN`.
    pub(crate) fn sanitize_remote_report_text(
        &self,
        raw: &str,
        allowed_project_cwd: &str,
        worktree_path: Option<&str>,
        fallback: &str,
    ) -> String {
        let data_dir = self.data_dir().to_string_lossy();
        let cleaned =
            scrub_outside_paths_and_secrets(raw, &data_dir, allowed_project_cwd, worktree_path);
        let bounded = shorten_utf8_bytes(&cleaned, MAX_SYNC_REPORT_TEXT_LEN, true);
        if bounded.is_empty() {
            shorten_utf8_bytes(fallback, MAX_SYNC_REPORT_TEXT_LEN, true)
        } else {
            bounded
        }
    }

    /// Queue bounded, sanitized result receipts for finished remote-owned attempts
    /// and start/checkout-wait problems into `personal-remote-inbox-v1.json`.
    /// Must be called OUTSIDE `PERSONAL` lock (takes `machine_lock` -> `assistant_tasks`).
    /// Never fails local reconciliation if the remote inbox cannot be read or saved.
    pub(crate) fn reconcile_remote_delegation_results(
        &self,
        snapshots: &[crate::assistant_tasks::AssistantTask],
    ) {
        let remote_snapshots: Vec<&crate::assistant_tasks::AssistantTask> = snapshots
            .iter()
            .filter(|t| t.remote_origin.is_some())
            .collect();
        if remote_snapshots.is_empty() {
            return;
        }
        let mut changed_links: BTreeSet<String> = BTreeSet::new();
        {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let allows = match self.store().personal_machine() {
                Ok(v) => v.unwrap_or_default(),
                Err(error) => {
                    eprintln!("Linked machine results: {error}");
                    return;
                }
            };
            let mut inbox = match self.store().personal_remote_inbox() {
                Ok(v) => v.unwrap_or_default(),
                Err(error) => {
                    eprintln!("Linked machine results: {error}");
                    return;
                }
            };
            let mut inbox_changed = false;

            for snapshot in remote_snapshots {
                let task = match self.assistant_tasks.get(&snapshot.id) {
                    Ok(Some(t)) => t,
                    Ok(None) => continue,
                    Err(error) => {
                        eprintln!("Linked machine results: {error}");
                        continue;
                    }
                };
                if task.result_data.as_ref().is_some_and(|d| {
                    d["deletedAtMs"].is_number() || d["remoteDetached"] == true
                }) {
                    continue;
                }
                let Some(lineage) = &task.lineage else {
                    continue;
                };
                let Some(origin) = &task.remote_origin else {
                    continue;
                };
                let allowed = allows.allows.iter().any(|a| {
                    a.assistant_id == lineage.assistant.assistant_id
                        && a.assistant_host_id == lineage.assistant.host_id
                        && !a.link_id.is_empty()
                        && a.link_id == origin.link_id
                        && a.alfred_endpoint_id.is_some()
                });
                if !allowed {
                    continue;
                }
                let stopped = inbox
                    .stopped_jobs
                    .iter()
                    .any(|s| s.link_id == origin.link_id && s.job_id == origin.job_id);
                let Some(entry_idx) = inbox.jobs.iter().position(|j| {
                    j.link_id == origin.link_id
                        && j.job_id == origin.job_id
                        && j.content_hash == origin.content_hash
                        && j.assistant_id == lineage.assistant.assistant_id
                        && j.assistant_host_id == lineage.assistant.host_id
                }) else {
                    continue;
                };
                let entry = &inbox.jobs[entry_idx];
                if entry.disposition == RemoteInboxDisposition::Refused
                    || entry.detached
                    // A job that finished before the stop reached it still tells its result.
                    || (stopped && entry.reported_state != RemoteJobState::Settled)
                {
                    continue;
                }
                // Once the job has ended for Alfred, a later try here is this machine's own.
                // One that ended before its first try has no attempt to report at all.
                let ended = entry.reported_state.is_terminal();
                let ended_problem = entry.ended_problem;
                let reportable = if ended {
                    task.attempts
                        .iter()
                        .rposition(|a| Some(&a.run_id) == entry.run_id.as_ref())
                        .map_or(0, |last| last + 1)
                } else {
                    task.attempts.len()
                };
                let accepted_at = inbox.jobs[entry_idx].accepted_at;
                let worktree_path = task
                    .result_data
                    .as_ref()
                    .and_then(|d| d["worktreePath"].as_str());

                for (index, attempt) in task.attempts.iter().enumerate() {
                    if attempt.finished_at_ms.is_none()
                        || attempt.status == TaskStatus::Cancelled
                        || index >= reportable
                    {
                        continue;
                    }
                    let receipt_id =
                        remote_result_receipt_id(&origin.job_id, &task.id, &attempt.run_id);
                    let already_pending = inbox.pending_receipts.iter().any(|p| {
                        p.link_id == origin.link_id
                            && (p.report.report_id() == receipt_id
                                || p.report.receipt_id() == Some(receipt_id.as_str()))
                    });
                    if inbox.jobs[entry_idx].queued_receipt_ids.contains(&receipt_id)
                        || already_pending
                    {
                        continue;
                    }
                    let raw = crate::personal_worker::delegation_reports::factual(&task, attempt);
                    let text = self.sanitize_remote_report_text(
                        &raw,
                        &lineage.project.cwd,
                        worktree_path,
                        "The remote job finished.",
                    );
                    inbox.jobs[entry_idx]
                        .queued_receipt_ids
                        .insert(receipt_id.clone());
                    inbox.pending_receipts.push(RemotePendingReceipt {
                        link_id: origin.link_id.clone(),
                        report: MachineSyncReport::Result {
                            report_id: receipt_id.clone(),
                            job_id: origin.job_id.clone(),
                            receipt_id,
                            run_id: Some(attempt.run_id.clone()),
                            accepted_at,
                            outcome: Some(attempt.status),
                            text,
                        },
                        rejected: false,
                        rejected_at: None,
                    });
                    inbox_changed = true;
                    changed_links.insert(origin.link_id.clone());
                }

                if let Some(reason) =
                    crate::personal_worker::delegation_reports::start_problem(&task)
                {
                    let at = task
                        .result_data
                        .as_ref()
                        .and_then(|d| d["startProblem"]["atMs"].as_u64());
                    if ended && (ended_problem.is_none() || at != ended_problem) {
                        continue;
                    }
                    let receipt_id =
                        remote_start_problem_receipt_id(&origin.job_id, &task.id, at);
                    let already_pending = inbox.pending_receipts.iter().any(|p| {
                        p.link_id == origin.link_id
                            && (p.report.report_id() == receipt_id
                                || p.report.receipt_id() == Some(receipt_id.as_str()))
                    });
                    if !inbox.jobs[entry_idx].queued_receipt_ids.contains(&receipt_id)
                        && !already_pending
                    {
                        let raw = crate::personal_worker::delegation_reports::start_report(
                            &task, &reason,
                        );
                        let text = self.sanitize_remote_report_text(
                            &raw,
                            &lineage.project.cwd,
                            worktree_path,
                            "The remote job couldn't start.",
                        );
                        inbox.jobs[entry_idx]
                            .queued_receipt_ids
                            .insert(receipt_id.clone());
                        inbox.pending_receipts.push(RemotePendingReceipt {
                            link_id: origin.link_id.clone(),
                            report: MachineSyncReport::Result {
                                report_id: receipt_id.clone(),
                                job_id: origin.job_id.clone(),
                                receipt_id,
                                run_id: None,
                                accepted_at,
                                outcome: None,
                                text,
                            },
                            rejected: false,
                            rejected_at: None,
                        });
                        inbox_changed = true;
                        changed_links.insert(origin.link_id.clone());
                    }
                }
            }

            if inbox_changed {
                if let Err(error) = self.store().save_personal_remote_inbox(&inbox) {
                    eprintln!("Linked machine results: {error}");
                    return;
                }
            }
        }
        for link_id in changed_links {
            self.notify_machine_change(MachineChange::LocalInboxChanged { link_id });
        }
        // Questions still open; one already queued is not queued again.
        for task in snapshots.iter().filter(|t| t.remote_origin.is_some() && t.status == TaskStatus::NeedsYou) {
            let (Some(room), Some(attempt)) = (task.execution_thread_id.as_deref(), task.attempts.last()) else { continue };
            for wait in task.result_data.as_ref().and_then(|d| d["pendingQuestions"].as_array()).into_iter().flatten() {
                if let Some(request) = wait["request"].as_str() {
                    self.record_worker_question(task, room, &attempt.run_id, request);
                }
            }
        }
    }

    /// Plain function (never a command): queue an unconfirmed result or question
    /// receipt for `link_id` in `personal-remote-inbox-v1.json` and wake the carrier.
    pub fn personal_remote_queue_receipt(
        &self,
        link_id: &str,
        report: MachineSyncReport,
    ) -> Result<(), String> {
        if !is_valid_link_id(link_id) {
            return Err("Invalid link id.".into());
        }
        let Some(receipt_id) = report.receipt_id().map(str::to_owned) else {
            return Err("Use personal_remote_update_job_status for status snapshots.".into());
        };
        let mut queued = false;
        {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut inbox = self.store().personal_remote_inbox()?.unwrap_or_default();
            let already_pending = inbox.pending_receipts.iter().any(|p| {
                p.link_id == link_id
                    && (p.report.report_id() == report.report_id()
                        || p.report.receipt_id() == Some(receipt_id.as_str()))
            });
            let job_id = report.job_id().to_owned();
            if let Some(entry) = inbox
                .jobs
                .iter_mut()
                .find(|j| j.link_id == link_id && j.job_id == job_id)
            {
                if !entry.detached && !entry.queued_receipt_ids.contains(&receipt_id) && !already_pending {
                    entry.queued_receipt_ids.insert(receipt_id);
                    inbox.pending_receipts.push(RemotePendingReceipt {
                        link_id: link_id.to_owned(),
                        report,
                        rejected: false,
                        rejected_at: None,
                    });
                    self.store().save_personal_remote_inbox(&inbox)?;
                    queued = true;
                }
            } else if !already_pending {
                inbox.pending_receipts.push(RemotePendingReceipt {
                    link_id: link_id.to_owned(),
                    report,
                    rejected: false,
                    rejected_at: None,
                });
                self.store().save_personal_remote_inbox(&inbox)?;
                queued = true;
            }
        }
        if queued {
            self.notify_machine_change(MachineChange::LocalInboxChanged {
                link_id: link_id.to_owned(),
            });
        }
        Ok(())
    }

    /// Step 5 seam (plain function, never a command): advance a durable inbox job's status
    /// and bump its latest-state revision so the carrier sends it to Alfred's host.
    #[allow(clippy::too_many_arguments)]
    pub fn personal_remote_update_job_status(
        &self,
        link_id: &str,
        job_id: &str,
        reported_state: RemoteJobState,
        machine_task_id: Option<String>,
        thread_id: Option<String>,
        run_id: Option<String>,
        machine_status: Option<TaskStatus>,
        reported_cost_micros: Option<u64>,
        unknown_cost_turns: Option<u64>,
    ) -> Result<RemoteInboxJob, String> {
        let (updated, changed) = {
            let _guard = self
                .personal_remote
                .machine_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut inbox = self.store().personal_remote_inbox()?.unwrap_or_default();
            let entry = inbox
                .jobs
                .iter_mut()
                .find(|j| j.link_id == link_id && j.job_id == job_id)
                .ok_or("That remote inbox job does not exist.")?;
            if entry.reported_state.is_terminal() {
                (entry.clone(), false)
            } else {
                entry.reported_state = reported_state;
                if let Some(v) = machine_task_id {
                    entry.machine_task_id = Some(v);
                }
                if let Some(v) = thread_id {
                    entry.thread_id = Some(v);
                }
                if let Some(v) = run_id {
                    entry.run_id = Some(v);
                    entry.started = true;
                    entry.held_until_fresh_sync = false;
                }
                if let Some(v) = machine_status {
                    entry.machine_status = Some(v);
                }
                if let Some(v) = reported_cost_micros {
                    entry.reported_cost_micros = Some(v);
                }
                if let Some(v) = unknown_cost_turns {
                    entry.unknown_cost_turns = entry.unknown_cost_turns.max(v);
                }
                if reported_state == RemoteJobState::Stopped {
                    entry.disposition = RemoteInboxDisposition::Stopped;
                }
                if reported_state.is_terminal() {
                    entry.ended_problem = self
                        .assistant_tasks
                        .handoff_for_request(job_id)
                        .ok()
                        .flatten()
                        .and_then(|(_, task)| task.result_data?["startProblem"]["atMs"].as_u64());
                }
                if reported_state.is_terminal() && !entry.may_retry_start() {
                    entry.job = None;
                }
                entry.revision = entry.revision.saturating_add(1);
                entry.updated_at = now();
                let out = entry.clone();
                self.store().save_personal_remote_inbox(&inbox)?;
                (out, true)
            }
        };
        if changed {
            self.notify_machine_change(MachineChange::LocalInboxChanged {
                link_id: link_id.to_owned(),
            });
        }
        Ok(updated)
    }

    /// Plain local command: generate a fresh per-link Ed25519 key for
    /// `(assistant_host_id, assistant_id)` and return ONLY `{ linkId, publicId }`.
    /// Never overwrites an already-active link's key and never returns the secret.
    pub fn personal_link_key(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
    ) -> Result<LinkKeyInfo, String> {
        let assistant_id = assistant_id.trim();
        let assistant_host_id = assistant_host_id.trim();
        if !bounded_id(assistant_id) || !bounded_id(assistant_host_id) {
            return Err("Linking requires a valid assistant id and host id.".into());
        }
        let local = self.local_host_id()?;
        if assistant_host_id == local {
            return Err("Cannot create a remote machine link for an assistant on this same machine.".into());
        }
        let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut ledger = self.store().personal_link_keys()?.unwrap_or_default();
        let (link_id, secret_hex, public_id) = generate_link_keypair()?;
        // Replace only any prior unactivated pending key for this same assistant;
        // never clobber an active link's key!
        ledger.keys.retain(|k| {
            k.active || !(k.assistant_id == assistant_id && k.assistant_host_id == assistant_host_id)
        });
        let pending_count = ledger.keys.iter().filter(|k| !k.active).count();
        if pending_count >= MAX_PENDING_LINK_KEYS {
            if let Some(pos) = ledger.keys.iter().position(|k| !k.active) {
                ledger.keys.remove(pos);
            }
        }
        ledger.keys.push(PersonalLinkKeyRecord {
            assistant_host_id: assistant_host_id.to_owned(),
            assistant_id: assistant_id.to_owned(),
            link_id: link_id.clone(),
            secret_hex,
            public_id: public_id.clone(),
            active: false,
            created_at: now(),
        });
        self.store().save_personal_link_keys(&ledger)?;
        Ok(LinkKeyInfo { link_id, public_id, folder: None })
    }

    /// `personal_link_key`, with the folder for Alfred's own commands made ready here.
    pub(crate) fn personal_link_key_for(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
        folder: Option<&str>,
    ) -> Result<LinkKeyInfo, String> {
        let folder = folder
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(crate::personal_settings::expand_local_folder)
            .transpose()?;
        Ok(LinkKeyInfo { folder, ..self.personal_link_key(assistant_id, assistant_host_id)? })
    }

    /// Daemon-internal helper (never a command): read the 32-byte Ed25519 seed
    /// for an active `link_id`.
    pub fn personal_link_secret(&self, link_id: &str) -> Result<Option<[u8; 32]>, String> {
        if !is_valid_link_id(link_id) {
            return Ok(None);
        }
        let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
        let ledger = self.store().personal_link_keys()?.unwrap_or_default();
        let Some(entry) = ledger.keys.iter().find(|k| k.active && k.link_id == link_id) else {
            return Ok(None);
        };
        hex_decode_32(&entry.secret_hex).map(Some)
    }

    /// Daemon-internal helper (never a command): verify BOTH a saved thread-link permission
    /// and an active per-link key exist for `link_id`.
    /// Returns `Ok(Some(seed))` when active, `Ok(None)` when the lookup succeeded and either
    /// permission or key is gone, and `Err(_)` on any transient local read error.
    pub fn personal_link_active_secret(&self, link_id: &str) -> Result<Option<[u8; 32]>, String> {
        if !is_valid_link_id(link_id) {
            return Ok(None);
        }
        let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
        let allows = self.store().personal_machine()?.unwrap_or_default();
        let has_allow = allows
            .allows
            .iter()
            .any(|a| a.link_id == link_id && a.alfred_endpoint_id.is_some());
        if !has_allow {
            return Ok(None);
        }
        let ledger = self.store().personal_link_keys()?.unwrap_or_default();
        let Some(entry) = ledger.keys.iter().find(|k| k.active && k.link_id == link_id) else {
            return Ok(None);
        };
        hex_decode_32(&entry.secret_hex).map(Some)
    }

    /// Promote a pending (or already-active) key for `(assistant_host_id, assistant_id, link_id)`
    /// to active, or generate a fresh active key if `link_id` is `None`.
    /// Must be called while holding `self.personal_remote.machine_lock`.
    pub(crate) fn activate_link_key_locked(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
        requested_link_id: Option<&str>,
    ) -> Result<String, String> {
        let mut ledger = self.store().personal_link_keys()?.unwrap_or_default();
        let link_id = match requested_link_id {
            Some(id) => {
                if !is_valid_link_id(id) {
                    return Err("Invalid link id.".into());
                }
                let found = ledger.keys.iter().any(|k| {
                    k.link_id == id
                        && k.assistant_id == assistant_id
                        && k.assistant_host_id == assistant_host_id
                });
                if !found {
                    return Err("That link id has no matching key on this machine. Request a link key first.".into());
                }
                // Remove any older key for this same assistant, keeping ONLY the newly activated one.
                ledger.keys.retain(|k| {
                    !(k.assistant_id == assistant_id && k.assistant_host_id == assistant_host_id)
                        || k.link_id == id
                });
                for entry in &mut ledger.keys {
                    if entry.link_id == id
                        && entry.assistant_id == assistant_id
                        && entry.assistant_host_id == assistant_host_id
                    {
                        entry.active = true;
                    }
                }
                id.to_owned()
            }
            None => {
                let (link_id, secret_hex, public_id) = generate_link_keypair()?;
                ledger.keys.retain(|k| {
                    !(k.assistant_id == assistant_id && k.assistant_host_id == assistant_host_id)
                });
                ledger.keys.push(PersonalLinkKeyRecord {
                    assistant_host_id: assistant_host_id.to_owned(),
                    assistant_id: assistant_id.to_owned(),
                    link_id: link_id.clone(),
                    secret_hex,
                    public_id,
                    active: true,
                    created_at: now(),
                });
                link_id
            }
        };
        self.store().save_personal_link_keys(&ledger)?;
        Ok(link_id)
    }

    /// Delete ONLY this assistant's link keys on this machine.
    /// Must be called while holding `self.personal_remote.machine_lock`.
    pub(crate) fn remove_link_keys_locked(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
    ) -> Result<(), String> {
        let mut ledger = self.store().personal_link_keys()?.unwrap_or_default();
        let before = ledger.keys.len();
        ledger
            .keys
            .retain(|k| !(k.assistant_id == assistant_id && k.assistant_host_id == assistant_host_id));
        if ledger.keys.len() != before {
            self.store().save_personal_link_keys(&ledger)?;
        }
        Ok(())
    }

    /// Protected local-only command: choose which projects on THIS machine a
    /// linked remote assistant may start threads in, and whether each is Ask or Full.
    /// Every project is validated with this machine's `validate_project_identity`.
    /// `expected_link_id` and `expected_projects` are what the caller last read. A window that
    /// missed a change made elsewhere is refused, so it can't bring back access taken away since.
    pub fn personal_remote_projects_set(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
        expected_link_id: &str,
        expected_projects: &[AllowedRemoteProject],
        projects: Vec<AllowedRemoteProject>,
    ) -> Result<MachineAllow, String> {
        let assistant_id = assistant_id.trim();
        let assistant_host_id = assistant_host_id.trim();
        if !bounded_id(assistant_id) || !bounded_id(assistant_host_id) {
            return Err("Choose a valid remote assistant.".into());
        }
        if projects.len() > MAX_REMOTE_PROJECTS {
            return Err("Too many allowed projects.".into());
        }
        let local = self.local_host_id()?;
        let mut called_off = Vec::new();
        let mut affected = BTreeSet::new();
        let out = {
            let mut lock_state = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut allows = self.store().personal_machine()?.unwrap_or_default();
            let existing = allows
                .allows
                .iter()
                .find(|a| a.assistant_id == assistant_id && a.assistant_host_id == assistant_host_id)
                .cloned()
                .ok_or("This machine is not linked to that assistant.")?;
            if existing.link_id.is_empty() || existing.alfred_endpoint_id.is_none() {
                return Err(
                    "This saved permission only allows single commands. Link this machine for threads first."
                        .into(),
                );
            }
            if existing.link_id != expected_link_id || existing.projects != expected_projects {
                return Err("These settings changed in another window. Check them and try again.".into());
            }
            let mut validated: Vec<AllowedRemoteProject> = Vec::with_capacity(projects.len());
            for entry in projects {
                let candidate = ProjectRef {
                    host_id: local.clone(),
                    workspace_id: entry.workspace_id,
                    cwd: entry.cwd,
                };
                // Something already allowed that stays the same or gets stricter needs no new
                // look at its folder, so a missing drive never blocks turning another one off.
                // Every job checks the folder again before it starts.
                let kept = existing.projects.iter().any(|p| {
                    p.workspace_id == candidate.workspace_id
                        && p.cwd == candidate.cwd
                        && (p.tools == entry.tools || entry.tools == RemoteProjectTools::Ask)
                });
                let checked = if kept { candidate } else { self.validate_project_identity(candidate)? };
                if validated
                    .iter()
                    .any(|p| p.workspace_id == checked.workspace_id || p.cwd == checked.cwd)
                {
                    return Err("The same project was listed twice.".into());
                }
                let newly_allowed = !existing.projects.iter().any(|p| p.cwd == checked.cwd);
                if newly_allowed && folders_overlap(&existing.folder, &checked.cwd) {
                    return Err(format!(
                        "Single commands already run in {}, which overlaps this project. Turn this assistant off on this machine, then link it again to give commands their own folder.",
                        existing.folder.trim_start_matches(r"\\?\")
                    ));
                }
                let name = entry
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty() && n.len() <= MAX_SYNC_NAME_LEN && !n.chars().any(char::is_control))
                    .map(str::to_owned)
                    .unwrap_or_else(|| shorten_utf8_bytes(&self.delegation_project(&checked), MAX_SYNC_NAME_LEN, false));
                validated.push(AllowedRemoteProject {
                    workspace_id: checked.workspace_id,
                    cwd: checked.cwd,
                    tools: entry.tools,
                    name: Some(name),
                });
            }
            let updated = allows
                .allows
                .iter_mut()
                .find(|a| a.assistant_id == assistant_id && a.assistant_host_id == assistant_host_id)
                .ok_or("This machine is not linked to that assistant.")?;
            let mut kept = existing.clone();
            kept.projects.retain(|p| validated.iter().any(|v| v.workspace_id == p.workspace_id && v.cwd == p.cwd));
            // Jobs left from an earlier time a project was on, because the clean-up below never
            // finished, must be gone before it is on again.
            if kept.projects.len() < validated.len() {
                self.close_removed_projects_locked(&existing, &mut called_off, &mut affected)?;
            }
            updated.projects = validated;
            let out = updated.clone();
            // The permission goes first, and nothing about its jobs can keep it on. Whatever is
            // left of them can't start without it.
            self.store().save_personal_machine(&allows)?;
            // The project list Alfred is sent must not wait for its usual refresh.
            lock_state.projects_cache.remove(&out.link_id);
            self.bump_allow_version();
            #[cfg(test)]
            self.run_remote_test_hook("after_projects_save");
            if let Err(error) = self.close_removed_projects_locked(&kept, &mut called_off, &mut affected) {
                eprintln!("Linked machine project turned off: {error}");
            }
            out
        };
        self.stop_preparing(&called_off);
        for workspace_id in affected {
            self.assistant_changed(&workspace_id);
        }
        self.notify_machine_change(MachineChange::LocalAllowChanged);
        self.personal_wake.notify_one();
        Ok(out)
    }

    /// End the setup of jobs that were just called off, so no more of a project's own setup
    /// commands run for them.
    fn stop_preparing(&self, task_ids: &[String]) {
        let runs = self.assistant_runs.lock().unwrap();
        for run in task_ids.iter().filter_map(|id| runs.get(id)) {
            run.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            run.stop_tx.send_replace(true);
        }
    }

    pub(crate) fn bump_allow_version(&self) {
        *self.personal_remote.allow_version.lock().unwrap_or_else(|p| p.into_inner()) += 1;
    }

    /// Hand over what a pass prepared, unless this machine's permissions changed since. `send`
    /// must not block: a change waits for it. `None` means prepare the pass again.
    pub fn personal_remote_send_current<T>(&self, pass: &RemoteOutboxPass, send: impl FnOnce() -> T) -> Option<T> {
        let version = self.personal_remote.allow_version.lock().unwrap_or_else(|p| p.into_inner());
        (*version == pass.allow_version).then(send)
    }

    /// After projects were turned off: what hasn't started there is called off, and what has
    /// carries on as this machine's own, telling Alfred only when it ended. Holds `machine_lock`.
    /// Adds the jobs it called off, and the workspaces whose jobs changed.
    fn close_removed_projects_locked(
        &self,
        allow: &MachineAllow,
        called_off: &mut Vec<String>,
        affected: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        let allowed = |project: &ProjectRef| {
            allow.projects.iter().any(|p| p.workspace_id == project.workspace_id && p.cwd == project.cwd)
        };
        let owner = AssistantRef {
            host_id: allow.assistant_host_id.clone(),
            assistant_id: allow.assistant_id.clone(),
        };
        let (cancelled, workspaces) = self
            .assistant_tasks
            .cancel_unstarted_outside_projects(&owner, &allowed, "Cancelled because this project was turned off for the assistant.")
            .map_err(|e| e.to_string())?;
        called_off.extend(cancelled);
        affected.extend(workspaces);
        let Some(mut inbox) = self.store().personal_remote_inbox()? else { return Ok(()) };
        let mut changed = drop_receipts_outside_projects(&mut inbox, &allow.link_id, &allow.projects);
        let ts = now();
        for job in inbox.jobs.iter_mut().filter(|j| j.link_id == allow.link_id && !j.detached && !allowed(&j.project)) {
            job.detached = true;
            changed = true;
            if job.reported_state.is_terminal() || job.disposition != RemoteInboxDisposition::Accepted {
                continue;
            }
            // A job whose task was deleted here has nothing left to run.
            let started = job.started
                || job.run_id.is_some()
                || self
                    .assistant_tasks
                    .handoff_for_request(&job.job_id)
                    .ok()
                    .flatten()
                    .is_some_and(|(_, task)| !task.attempts.is_empty());
            if !started {
                refuse_inbox_entry_in(job, "The project was turned off there.", ts);
            }
        }
        if changed {
            self.store().save_personal_remote_inbox(&inbox)?;
        }
        Ok(())
    }

    /// Protected local-only command: turn a remote assistant off on THIS machine.
    /// Works completely offline: refuses this machine's own host id before changing
    /// anything, removes this machine's own permission and ONLY this assistant's
    /// link key first, cancels unstarted jobs for this remote assistant, and lets
    /// already-running jobs carry on as ordinary threads that stop reporting to Alfred.
    pub fn personal_machine_disallow(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
    ) -> Result<DisallowReceipt, String> {
        let assistant_id = assistant_id.trim();
        let assistant_host_id = assistant_host_id.trim();
        if !bounded_id(assistant_id) || !bounded_id(assistant_host_id) {
            return Err("Choose a valid remote assistant.".into());
        }
        let local = self.local_host_id()?;
        if assistant_host_id == local {
            return Err("Cannot disallow an assistant that lives on this machine.".into());
        }
        let owner = AssistantRef {
            host_id: assistant_host_id.to_owned(),
            assistant_id: assistant_id.to_owned(),
        };
        let (removed, cancelled_tasks, detached_tasks, affected_workspaces) = {
            let mut lock_state = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut allows = self.store().personal_machine()?.unwrap_or_default();
            let before = allows.allows.len();
            let mut removed_link_ids: Vec<String> = Vec::new();
            allows.allows.retain(|a| {
                let drop_it =
                    a.assistant_id == assistant_id && a.assistant_host_id == assistant_host_id;
                if drop_it && !a.link_id.is_empty() {
                    removed_link_ids.push(a.link_id.clone());
                }
                !drop_it
            });
            let removed = allows.allows.len() != before;
            // Remembered apart from the permission and its key, so putting back older
            // copies of those never turns the link on again.
            self.store().revoke_links(&removed_link_ids)?;
            if removed {
                self.store().save_personal_machine(&allows)?;
            }
            self.bump_allow_version();
            self.remove_link_keys_locked(assistant_id, assistant_host_id)?;
            for lid in &removed_link_ids {
                lock_state.projects_cache.remove(lid);
                lock_state.report_last_sent_seq.retain(|(k, _), _| k != lid);
            }
            if !removed_link_ids.is_empty() {
                if let Some(mut inbox) = self.store().personal_remote_inbox()? {
                    let mut changed = false;
                    let ts = now();
                    for job in &mut inbox.jobs {
                        if removed_link_ids.contains(&job.link_id)
                            && job.disposition == RemoteInboxDisposition::Accepted
                            && !job.started
                            && job.run_id.is_none()
                        {
                            job.disposition = RemoteInboxDisposition::Stopped;
                            job.reported_state = RemoteJobState::Stopped;
                            job.machine_status = Some(TaskStatus::Cancelled);
                            job.held_until_fresh_sync = false;
                            job.job = None;
                            job.updated_at = ts;
                            changed = true;
                        }
                    }
                    let before_receipts = inbox.pending_receipts.len();
                    inbox
                        .pending_receipts
                        .retain(|r| !removed_link_ids.contains(&r.link_id));
                    if inbox.pending_receipts.len() != before_receipts {
                        changed = true;
                    }
                    if changed {
                        self.store().save_personal_remote_inbox(&inbox)?;
                    }
                }
            }
            // Cancel unstarted tasks and detach running tasks atomically under `machine_lock`
            // (lock order: machine_lock -> assistant_tasks) so a disallow racing a claim always wins
            // or cleanly detaches an already-claimed run.
            let (cancelled_tasks, detached_tasks, affected_workspaces) = self
                .assistant_tasks
                .cancel_unstarted_for_remote_owner(
                    &owner,
                    "Cancelled because this machine turned off the remote assistant.",
                )
                .map_err(|e| e.to_string())?;
            (removed, cancelled_tasks, detached_tasks, affected_workspaces)
        };
        self.stop_preparing(&cancelled_tasks);
        self.notify_machine_change(MachineChange::LocalAllowChanged);
        for workspace_id in affected_workspaces {
            self.assistant_changed(&workspace_id);
        }
        Ok(DisallowReceipt {
            removed,
            cancelled_tasks,
            detached_tasks,
        })
    }

    /// Stop a single remote job on Alfred's host.
    /// Returns `Ok(true)` if immediately cancelled/already terminal, `Ok(false)` if Stopping.
    pub fn stop_remote_job(&self, assistant_id: &str, job_id: &str) -> Result<(RemoteJob, bool), String> {
        self.change_assistant(assistant_id, |assistant| {
            let job = assistant
                .remote_jobs
                .iter_mut()
                .find(|j| j.id == job_id)
                .ok_or("That remote job doesn't exist.")?;
            let settled = job.request_stop(now())?;
            Ok((job.clone(), settled))
        })
    }
}

/// What a worker wrote leaves this machine only while its project is still turned on here.
fn drop_receipts_outside_projects(
    inbox: &mut PersonalRemoteInbox,
    link_id: &str,
    projects: &[AllowedRemoteProject],
) -> bool {
    let before = inbox.pending_receipts.len();
    let jobs = &inbox.jobs;
    inbox.pending_receipts.retain(|pending| {
        pending.link_id != link_id
            || jobs
                .iter()
                .find(|j| j.link_id == link_id && j.job_id == pending.report.job_id())
                .is_some_and(|j| {
                    !j.detached && projects
                        .iter()
                        .any(|p| p.workspace_id == j.project.workspace_id && p.cwd == j.project.cwd)
                })
    });
    inbox.pending_receipts.len() != before
}

fn apply_confirmed_report_ids(
    inbox: &mut PersonalRemoteInbox,
    link_id: &str,
    confirmed_report_ids: &[String],
) -> bool {
    let mut changed = false;
    for id in confirmed_report_ids {
        if let Some((job_id, rev)) = parse_status_report_id(id) {
            if let Some(job) = inbox
                .jobs
                .iter_mut()
                .find(|j| j.link_id == link_id && j.job_id == job_id)
            {
                let next = job.confirmed_revision.max(rev.min(job.revision));
                if next != job.confirmed_revision {
                    job.confirmed_revision = next;
                    changed = true;
                }
            }
        } else {
            let before = inbox.pending_receipts.len();
            inbox
                .pending_receipts
                .retain(|p| !(p.link_id == link_id && p.report.report_id() == id));
            if inbox.pending_receipts.len() != before {
                changed = true;
            }
        }
    }
    changed
}

fn apply_rejected_report_ids(
    inbox: &mut PersonalRemoteInbox,
    link_id: &str,
    rejected_report_ids: &[String],
    now_ms: u64,
) -> bool {
    let mut changed = false;
    for id in rejected_report_ids {
        if let Some((job_id, rev)) = parse_status_report_id(id) {
            if let Some(job) = inbox
                .jobs
                .iter_mut()
                .find(|j| j.link_id == link_id && j.job_id == job_id)
            {
                let next = job.rejected_revision.max(rev.min(job.revision));
                if next != job.rejected_revision {
                    job.rejected_revision = next;
                    changed = true;
                }
            }
        } else {
            for pending in inbox
                .pending_receipts
                .iter_mut()
                .filter(|p| p.link_id == link_id && p.report.report_id() == id)
            {
                if !pending.rejected {
                    pending.rejected = true;
                    pending.rejected_at.get_or_insert(now_ms);
                    changed = true;
                }
            }
        }
    }
    changed
}

fn prune_remote_inbox(inbox: &mut PersonalRemoteInbox, now_ms: u64) -> bool {
    let mut changed = false;

    for tomb in &mut inbox.stopped_jobs {
        if tomb.expires_at.is_none() {
            if let Some(job) = inbox
                .jobs
                .iter()
                .find(|j| j.link_id == tomb.link_id && j.job_id == tomb.job_id && j.expires_at > 0)
            {
                tomb.expires_at = Some(job.expires_at);
                changed = true;
            }
        }
    }

    let before_stops = inbox.stopped_jobs.len();
    inbox.stopped_jobs.retain(|s| {
        if !s.confirmed {
            return true;
        }
        let prune_after = match s.expires_at {
            Some(exp) => exp.saturating_add(MAX_CLOCK_SKEW_MS),
            None => s
                .stopped_at
                .saturating_add(REMOTE_JOB_TTL_MS)
                .saturating_add(MAX_CLOCK_SKEW_MS),
        };
        now_ms < prune_after
    });
    if inbox.stopped_jobs.len() != before_stops {
        changed = true;
    }

    let job_prune_times: HashMap<(String, String), u64> = inbox
        .jobs
        .iter()
        .map(|j| ((j.link_id.clone(), j.job_id.clone()), j.prune_after_ms()))
        .collect();
    let before_receipts = inbox.pending_receipts.len();
    inbox.pending_receipts.retain(|p| {
        if !p.rejected {
            return true;
        }
        let prune_after = job_prune_times
            .get(&(p.link_id.clone(), p.report.job_id().to_owned()))
            .copied()
            .unwrap_or_else(|| {
                p.rejected_at
                    .unwrap_or(0)
                    .saturating_add(REMOTE_JOB_TTL_MS)
                    .saturating_add(MAX_CLOCK_SKEW_MS)
            });
        now_ms < prune_after
    });
    if inbox.pending_receipts.len() != before_receipts {
        changed = true;
    }

    for j in &mut inbox.jobs {
        if j.is_finished() && j.job.is_some() && !j.may_retry_start() {
            j.job = None;
            changed = true;
        }
    }

    let active_receipt_jobs: BTreeSet<(String, String)> = inbox
        .pending_receipts
        .iter()
        .filter(|p| !p.rejected)
        .map(|p| (p.link_id.clone(), p.report.job_id().to_owned()))
        .collect();
    let before_jobs = inbox.jobs.len();
    inbox.jobs.retain(|j| {
        if !j.is_finished()
            || !j.last_revision_settled()
            || active_receipt_jobs.contains(&(j.link_id.clone(), j.job_id.clone()))
        {
            return true;
        }
        now_ms < j.prune_after_ms()
    });
    if inbox.jobs.len() != before_jobs {
        changed = true;
    }

    changed
}

/// Whether a coordinator or task that works in `cwd` on `host_id` works in `project` on this machine.
fn works_in_project(cwd: &str, host_id: &str, project: &ProjectRef) -> bool {
    (host_id == "local" || host_id == project.host_id)
        && (cwd == project.cwd
            || std::path::Path::new(cwd).canonicalize().ok().as_deref()
                == Some(std::path::Path::new(&project.cwd)))
}

fn effective_ceiling_for_job(job: &RemoteJob) -> AlfredCeiling {
    let mut ceiling = job.ceiling.clone();
    ceiling.spend_limit_micros = min_opt(ceiling.spend_limit_micros, job.spend_limit_micros);
    if ceiling.budget_day.is_none() {
        ceiling.budget_day = job.budget_day;
    }
    ceiling
}

fn remote_standing_policy_hash(
    allow: &MachineAllow,
    project: &AllowedRemoteProject,
    ceiling: &AlfredCeiling,
) -> String {
    format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(
                &allow.assistant_host_id,
                &allow.assistant_id,
                &allow.link_id,
                project,
                ceiling,
            ))
            .expect("serializable remote standing policy")
        )
    )
}

/// Record a stop for an accepted entry. While its worker is still ending, only the wish to
/// stop is saved; `sync_remote_task_status_to_inbox` reports the end.
fn stop_inbox_entry_in(entry: &mut RemoteInboxJob, ending: bool, now_ms: u64) {
    entry.disposition = RemoteInboxDisposition::Stopped;
    entry.held_until_fresh_sync = false;
    entry.updated_at = now_ms;
    if ending {
        return;
    }
    entry.reported_state = RemoteJobState::Stopped;
    entry.machine_status = Some(TaskStatus::Cancelled);
    entry.job = None;
    entry.revision = entry.revision.saturating_add(1);
}

fn refuse_inbox_entry_in(entry: &mut RemoteInboxJob, reason: &str, now_ms: u64) {
    let bounded = shorten_utf8_bytes(reason, MAX_SYNC_REASON_LEN, true);
    let bounded = if bounded.is_empty() {
        "Remote job refused.".into()
    } else {
        bounded
    };
    entry.disposition = RemoteInboxDisposition::Refused;
    // Alfred may have saved the acceptance even when its answer never arrived here, and an
    // accepted job can't become refused there. Stopped is right for it either way.
    if entry.accepted_at.is_some() || entry.confirmed_revision > 0 {
        entry.reported_state = RemoteJobState::Stopped;
        entry.machine_status = Some(TaskStatus::Cancelled);
    } else {
        entry.reported_state = RemoteJobState::Refused;
        entry.machine_status = None;
    }
    entry.refusal_reason = Some(bounded);
    entry.held_until_fresh_sync = false;
    entry.job = None;
    entry.revision = entry.revision.saturating_add(1);
    entry.updated_at = now_ms;
}

#[cfg(test)]
#[path = "personal_remote/tests.rs"]
mod tests;
