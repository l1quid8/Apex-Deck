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

use std::collections::BTreeSet;
use std::sync::Mutex;

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::assistant_tasks::{TaskDestination, TaskMode, TaskStatus};
use crate::personal::{now, MachineLink, PersonalAssistant};
use crate::personal_settings::{AllowedRemoteProject, MachineAllow, RemoteProjectTools};
use crate::personal_workspace::{AssistantRef, ProjectRef};
use crate::Host;

/// A remote job not accepted within 24 hours expires on both ends.
pub const REMOTE_JOB_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// Maximum pending (unactivated) per-link keys kept on a machine at once.
const MAX_PENDING_LINK_KEYS: usize = 64;

/// Maximum remote projects a machine can enable for one assistant.
const MAX_REMOTE_PROJECTS: usize = 100;

/// Host-local state for machine link permissions, keys and (later) sync/unlink serialization.
#[derive(Default)]
pub(crate) struct PersonalRemoteState {
    /// Serializes machine permission, key, disallow, unlink and sync changes on this host.
    pub(crate) machine_lock: Mutex<()>,
}

/// Public identity returned by `personal_link_key`. Never includes the secret key.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkKeyInfo {
    pub link_id: String,
    pub public_id: String,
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
/// The private half (`secret_hex`) never leaves the daemon.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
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
            && assistant.archived_at.is_none();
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
        }
    }

    /// Automatic start on the remote machine requires BOTH Alfred's frozen
    /// ceiling AND Full on the remote machine's project, with Alfred not paused.
    pub fn may_auto_start(&self, machine_tools: RemoteProjectTools, alfred_paused: bool) -> bool {
        self.auto_start && machine_tools == RemoteProjectTools::Full && !alfred_paused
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
    /// Frozen Alfred-side limits; the remote machine may only tighten them.
    #[serde(default)]
    pub ceiling: AlfredCeiling,
    /// Local day start on Alfred's host when budget was reserved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_day: Option<u64>,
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
            ceiling: input.ceiling,
            budget_day: input.budget_day,
            reported_cost_micros: None,
            unknown_cost_turns: 0,
            machine_status: None,
            announcement_id: input.announcement_id,
            accepted_at: None,
            refusal_reason: None,
            delivered_result_ids: BTreeSet::new(),
            delivered_question_ids: BTreeSet::new(),
            content_hash: String::new(),
        };
        job.content_hash = job.compute_content_hash();
        job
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

    /// Whether a transition from `self.state` to `next` is valid.
    pub fn can_transition_to(&self, next: RemoteJobState) -> bool {
        use RemoteJobState::*;
        match (self.state, next) {
            (Waiting, Sent | Cancelled | Expired) => true,
            (Sent, Accepted | Refused | Stopped | Expired) => true,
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
            _ => Ok(true),
        }
    }

    /// Apply a latest-state snapshot update from the remote machine.
    /// Older revisions (`update.revision <= self.machine_revision`) are ignored
    /// so latest state never regresses. Result and question receipts are tracked
    /// separately and are NEVER blocked by `machine_revision`.
    pub fn apply_status_update(&mut self, update: RemoteStatusUpdate) -> Result<bool, String> {
        if update.revision <= self.machine_revision {
            return Ok(false);
        }
        // After expiry, a job may never be accepted for the first time,
        // though a receipt proving acceptance BEFORE `expires_at` is allowed.
        if self.state == RemoteJobState::Expired {
            let accepted_in_time = update.accepted_at.is_some_and(|t| t < self.expires_at);
            if !accepted_in_time {
                return Err("Cannot accept a remote job after its expiry time.".into());
            }
            // Existing pre-expiry receipt: preserve state updates only for terminal settlement/stop.
            if matches!(
                update.state,
                RemoteJobState::Accepted | RemoteJobState::Settled | RemoteJobState::Stopped
            ) {
                self.state = update.state;
            } else {
                return Ok(false);
            }
        } else {
            if matches!(
                update.state,
                RemoteJobState::Accepted | RemoteJobState::Settled | RemoteJobState::Stopped
            ) && self.accepted_at.is_none()
                && update.accepted_at.is_some_and(|t| t >= self.expires_at)
            {
                return Err("Remote acceptance timestamp is past job expiry.".into());
            }
            if !self.can_transition_to(update.state) {
                return Err(format!(
                    "Invalid remote job transition from {:?} to {:?}.",
                    self.state, update.state
                ));
            }
            self.state = update.state;
        }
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
        .filter(|job| exclude_job_id != Some(job.id.as_str()) && job.budget_day == Some(day))
        .map(|job| {
            if matches!(
                job.state,
                RemoteJobState::Cancelled | RemoteJobState::Expired | RemoteJobState::Refused
            ) {
                return 0;
            }
            if job.state == RemoteJobState::Stopped
                && job.accepted_at.is_none()
                && job.reported_cost_micros.is_none()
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
            job.spend_limit_micros.unwrap_or(0)
        })
        .fold(0u64, u64::saturating_add)
}

/// Expire every unaccepted remote job (`Waiting` AND `Sent`) past `expires_at`.
/// Posts Alfred's follow-up question once per job and returns the earliest
/// upcoming `expires_at` among remaining unaccepted jobs.
pub(crate) fn expire_remote_jobs(assistant: &mut PersonalAssistant, at: u64) -> Option<u64> {
    let mut expired_notes: Vec<(String, String, String, String)> = Vec::new();
    let mut next_due: Option<u64> = None;
    for job in &mut assistant.remote_jobs {
        if !job.state.is_unaccepted() {
            continue;
        }
        if at >= job.expires_at {
            job.state = RemoteJobState::Expired;
            let project_name = assistant
                .machines
                .iter()
                .find(|m| m.host_id == job.host_id)
                .and_then(|m| {
                    m.projects
                        .iter()
                        .find(|p| p.workspace_id == job.project.workspace_id && p.cwd == job.project.cwd)
                })
                .map(|p| p.name.clone())
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| job.project.workspace_id.clone());
            let machine = assistant
                .machines
                .iter()
                .find(|m| m.host_id == job.host_id)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| job.host_id.clone());
            expired_notes.push((job.id.clone(), job.source_event_id.clone(), project_name, machine));
        } else {
            next_due = Some(next_due.map_or(job.expires_at, |cur| cur.min(job.expires_at)));
        }
    }
    for (job_id, source_event_id, project_name, machine) in expired_notes {
        let text = format!(
            "The job for {project_name} on {machine} wasn't accepted within 24 hours, so I didn't start it. Do you still want me to run it?"
        );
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
    /// Ensure a `carrier_id` does not match any paired device (live or revoked)
    /// in `devices.json` on this host.
    pub(crate) fn check_carrier_not_device(&self, carrier_id: &str) -> Result<(), String> {
        let bytes = match crate::read_device_registry(self.data_dir()) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Also check plain `<data>/devices.json` (used on Linux and in daemon tests).
                match std::fs::read(self.data_dir().join("devices.json")) {
                    Ok(bytes) => Some(bytes),
                    Err(e2) if e2.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e2) => return Err(format!("Could not read paired device list: {e2}")),
                }
            }
            Err(e) => return Err(format!("Could not read paired device list: {e}")),
        };
        let Some(bytes) = bytes else { return Ok(()) };
        let registry: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("Could not parse paired device list: {e}"))?;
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
        Ok(LinkKeyInfo { link_id, public_id })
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
    pub fn personal_remote_projects_set(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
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
        let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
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
        let mut validated: Vec<AllowedRemoteProject> = Vec::with_capacity(projects.len());
        for entry in projects {
            let candidate = ProjectRef {
                host_id: local.clone(),
                workspace_id: entry.workspace_id,
                cwd: entry.cwd,
            };
            let checked = self.validate_project_identity(candidate)?;
            if validated
                .iter()
                .any(|p| p.workspace_id == checked.workspace_id || p.cwd == checked.cwd)
            {
                return Err("The same project was listed twice.".into());
            }
            let name = entry
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty() && n.chars().count() <= 128 && !n.chars().any(char::is_control))
                .map(str::to_owned)
                .unwrap_or_else(|| self.delegation_project(&checked));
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
        updated.projects = validated;
        let out = updated.clone();
        self.store().save_personal_machine(&allows)?;
        Ok(out)
    }

    /// Protected local-only command: turn a remote assistant off on THIS machine.
    /// Works completely offline: removes this machine's own permission and ONLY
    /// this assistant's link key first, cancels unstarted jobs for this remote
    /// assistant, and lets already-running jobs carry on as ordinary threads
    /// that stop reporting to Alfred.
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
        let owner = AssistantRef {
            host_id: assistant_host_id.to_owned(),
            assistant_id: assistant_id.to_owned(),
        };
        let removed = {
            let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut allows = self.store().personal_machine()?.unwrap_or_default();
            let before = allows.allows.len();
            allows
                .allows
                .retain(|a| !(a.assistant_id == assistant_id && a.assistant_host_id == assistant_host_id));
            let removed = allows.allows.len() != before;
            if removed {
                self.store().save_personal_machine(&allows)?;
            }
            self.remove_link_keys_locked(assistant_id, assistant_host_id)?;
            removed
        };
        let (cancelled_tasks, detached_tasks, affected_workspaces) = self
            .assistant_tasks
            .cancel_unstarted_for_remote_owner(
                &owner,
                "Cancelled because this machine turned off the remote assistant.",
            )
            .map_err(|e| e.to_string())?;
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

#[cfg(test)]
#[path = "personal_remote/tests.rs"]
mod tests;
