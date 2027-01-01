//! The personal assistant: one ongoing conversation that lives on a durable
//! host (the VPS), not on whichever app happens to be open.
//!
//! Everything an assistant owns is one record in `personal-assistants.json`:
//! its conversation, the events clients sent it, its tasks, their pending
//! decisions and their operation receipts. Each step is one locked read,
//! change and atomic save, so a reply, the task change it causes and the
//! event being marked done land together or not at all.
//!
//! Client commands only validate and append an event; the worker in
//! `personal_worker.rs` does the rest. Permission never comes from text: a
//! decision is applied only from a `personal_decide` event whose parameter
//! hash matches the task's current operation.

#[path = "personal_controls.rs"]
pub mod controls;

#[path = "personal_permissions.rs"]
pub mod permissions;

use std::collections::HashMap;
use std::marker::PhantomData;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};

use apex_core::ParticipantConfig;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_MESSAGES: usize = 500;
pub const MAX_TEXT_BYTES: usize = 20 * 1024;
/// Settled events kept for request-id deduplication.
pub const MAX_SETTLED_EVENTS: usize = 500;
pub const MAX_COSTS: usize = 1_000;
pub const MAX_SETTLED_TASKS: usize = 300;
pub const MAX_RECEIPTS: usize = 50;
pub const MAX_NOTICES: usize = 300;
pub const MAX_FACTS: usize = 400;
const MAX_REQUEST_ID_BYTES: usize = 128;
const MAX_ARGV: usize = 32;
const MAX_ARG_BYTES: usize = 1024;
const MESSAGE_REACTIONS: &[&str] = &["👍", "❤️", "😂", "🎉", "👀", "🙏"];

/// One change to a folder's `personal-assistants.json` at a time. Never held
/// across a model call or a command run, and scoped per canonical store folder
/// so separate Host instances do not serialize unrelated saves.
struct FolderLock {
    locked: Mutex<bool>,
    ready: Condvar,
}

static PERSONAL_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<FolderLock>>>> = OnceLock::new();

fn personal_locks() -> &'static Mutex<HashMap<PathBuf, Weak<FolderLock>>> {
    PERSONAL_LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn canonical_personal_lock_key(folder: &Path) -> PathBuf {
    let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let mut current = absolute.as_path();
    let mut tail = Vec::new();
    loop {
        if let Ok(resolved) = std::fs::canonicalize(current) {
            let mut key = resolved;
            for part in tail.into_iter().rev() {
                match part {
                    Component::CurDir => {}
                    Component::ParentDir => { key.pop(); }
                    Component::Normal(seg) => key.push(seg),
                    Component::RootDir | Component::Prefix(_) => {}
                }
            }
            return key;
        }
        let mut comps = current.components();
        let Some(last) = comps.next_back() else {
            return absolute;
        };
        let parent = comps.as_path();
        if parent == current {
            return absolute;
        }
        tail.push(last);
        current = parent;
    }
}

pub(crate) struct PersonalAuthorityGuard {
    key: PathBuf,
    lock: Option<Arc<FolderLock>>,
    // Match `MutexGuard`'s `!Send` bound so blocking folder locks cannot be held across `.await`.
    _not_send: PhantomData<MutexGuard<'static, ()>>,
}

impl Drop for PersonalAuthorityGuard {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take() {
            {
                let mut locked = lock.locked.lock().unwrap_or_else(|p| p.into_inner());
                *locked = false;
                lock.ready.notify_one();
            }
            let mut map = personal_locks().lock().unwrap_or_else(|p| p.into_inner());
            drop(lock);
            if map.get(&self.key).is_some_and(|w| w.strong_count() == 0) {
                map.remove(&self.key);
            }
        }
    }
}

pub(crate) fn authority_guard(folder: &Path) -> PersonalAuthorityGuard {
    let key = canonical_personal_lock_key(folder);
    let lock = {
        let mut map = personal_locks().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            existing
        } else {
            let created = Arc::new(FolderLock {
                locked: Mutex::new(false),
                ready: Condvar::new(),
            });
            map.insert(key.clone(), Arc::downgrade(&created));
            created
        }
    };
    let mut locked = lock.locked.lock().unwrap_or_else(|p| p.into_inner());
    while *locked {
        locked = lock.ready.wait(locked).unwrap_or_else(|p| p.into_inner());
    }
    *locked = true;
    drop(locked);
    PersonalAuthorityGuard { key, lock: Some(lock), _not_send: PhantomData }
}

#[cfg(test)]
pub(crate) fn with_personal_lock_for_test<T>(folder: &Path, run: impl FnOnce() -> T) -> T {
    let _held = authority_guard(folder);
    run()
}


pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalDocument {
    pub version: u32,
    pub assistants: Vec<PersonalAssistant>,
    #[serde(default, flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl PersonalDocument {
    const WORK_VIEWS: [&'static str; 4] = [
        "delegatedWork", "deletedDelegatedTasks", "purgedDelegatedTaskIds", "taskLifecycleSnapshotRevision",
    ];

    pub(crate) fn has_work_views(&self) -> bool {
        self.assistants.iter().any(|a| Self::WORK_VIEWS.iter().any(|key| a.extra.contains_key(*key)))
    }

    pub(crate) fn clear_work_views(&mut self) {
        for assistant in &mut self.assistants {
            for key in Self::WORK_VIEWS { assistant.extra.remove(key); }
        }
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Counters {
    pub message: u64,
    pub event: u64,
    pub task: u64,
    pub decision: u64,
    #[serde(default)]
    pub fact: u64,
    #[serde(default)]
    pub schedule: u64,
    #[serde(default)]
    pub notice: u64,
    #[serde(default)]
    pub rule: u64,
    #[serde(default)]
    pub admin_receipt: u64,
}

/// What kind of action something is. The assistant's rule for the class
/// decides whether it runs, asks or is handed to the user.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ToolClass {
    #[default]
    Read,
    Write,
    Send,
    Spend,
}

/// Dot's four rule choices, from least to most careful.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ActionMode {
    /// Do it without asking.
    Auto,
    /// Do it only when the user's own message asked for it.
    OnRequest,
    /// Ask first, every time.
    Ask,
    /// Prepare it and hand it to the user; nothing runs.
    HandOff,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActionModes {
    pub read: ActionMode,
    pub write: ActionMode,
    pub send: ActionMode,
    pub spend: ActionMode,
}

fn is_zero(value: &u64) -> bool { *value == 0 }

impl Default for ActionModes {
    fn default() -> Self {
        ActionModes { read: ActionMode::Auto, write: ActionMode::Ask, send: ActionMode::Ask, spend: ActionMode::Ask }
    }
}

impl ActionModes {
    pub fn get(&self, class: ToolClass) -> ActionMode {
        match class { ToolClass::Read => self.read, ToolClass::Write => self.write, ToolClass::Send => self.send, ToolClass::Spend => self.spend }
    }
}

/// A standing rule ("show me drafts before sending"). Rules can only make
/// the assistant more careful, never less.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StandingRule {
    pub id: String,
    pub text: String,
    pub class: ToolClass,
    pub mode: ActionMode,
    pub created_at: u64,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Budget {
    /// Most it may spend per day, in millionths of a dollar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_limit_micros: Option<u64>,
    /// With a limit set, a reply whose cost isn't reported still goes ahead.
    #[serde(default)]
    pub unknown_cost_ok: bool,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Privacy {
    /// No cloud model and no network tools.
    #[serde(default)]
    pub local_only: bool,
    /// Model hosts it may call. Empty means any.
    #[serde(default)]
    pub allowed_endpoints: Vec<String>,
    /// Include message excerpts and quick-reply question choices in phone push
    /// notifications. Defaults to `false` (opaque generic alerts) and is ignored
    /// while `local_only` is on.
    #[serde(default)]
    pub push_previews: bool,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuietHours {
    /// "22:00" local time.
    pub start: String,
    pub end: String,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::personal_workspace::AvatarKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<crate::personal_workspace::AssistantAvatarAsset>,
    #[serde(default, flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FactKind {
    Preference,
    Fact,
    Decision,
    Commitment,
}

/// Something worth remembering across conversations, with where it came from.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub id: String,
    pub text: String,
    pub kind: FactKind,
    /// The user said it outright. Otherwise the assistant inferred it.
    pub explicit: bool,
    /// 0–100.
    pub confidence: u8,
    pub source: FactSource,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
    /// Set only on a memory imported from pre-provenance data. Never verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<crate::legacy_import::LegacyMarker>,
}

impl Fact {
    pub fn current(&self, now: u64) -> bool {
        crate::memory_lifecycle::current(self.deleted_at, self.superseded_by.as_deref(), self.expires_at, now)
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FactSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleStatus {
    /// Waiting for the user to confirm it.
    Proposed,
    Active,
    Cancelled,
}

/// A set-time job the user confirmed. Each firing makes one task.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_message_id: Option<String>,
    pub goal: String,
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_ms: Option<u64>,
    /// "08:30" in the assistant's time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<u64>,
    pub status: ScheduleStatus,
    /// Turned off by the user. `status` stays `proposed` so nothing, an older service included, runs it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    pub created_at: u64,
    /// What the user confirmed: the operation every firing runs.
    pub params_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_task_id: Option<String>,
    #[serde(default)]
    pub runs: u32,
    /// The user's confirmation, bound to `params_hash`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<PendingDecision>,
}

/// Something the assistant brings to the user's attention.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<crate::personal_questions::WorkerQuestionNotice>,
    pub urgent: bool,
    pub at: u64,
    /// Held until then by quiet hours or the digest.
    pub deliver_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<u64>,
    /// Same fingerprint as one already delivered means nothing new to say.
    pub fingerprint: String,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CostSource {
    Reported,
    Estimated,
    Unknown,
}

/// One outbound call and what it cost, as far as anyone knows.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CostEntry {
    pub at: u64,
    /// `reply`, `helper`, `summary` or `check`.
    pub purpose: String,
    /// `text`, `image`, `audio`, `video` or `tool`.
    pub kind: String,
    pub source: CostSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub micros: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Context sent to the provider.
    pub bytes_out: u64,
    pub endpoint: String,
}

fn utc() -> String { "UTC".into() }
fn default_context_budget() -> u64 { 24_000 }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAssistant {
    #[serde(default)]
    pub admin_trust: crate::personal_admin::AdminTrustTier,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admin_receipts: Vec<crate::personal_admin::AdminReceipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responsibilities: Vec<crate::personal_responsibilities::Responsibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responsibility_draft: Option<crate::personal_responsibilities::ResponsibilityDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<u64>,
    pub id: String,
    pub name: String,
    /// Free text for the prompt only. It describes tone, never permissions.
    pub style: String,
    /// The machine this assistant lives on, from `<data>/host-id`.
    pub host_id: String,
    pub profile: Option<ParticipantConfig>,
    #[serde(default)]
    pub projects: Vec<crate::personal_workspace::AssistantProjectBinding>,
    /// Explicit runtime saves opt into the versioned access ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_config_version: Option<u32>,
    #[serde(default, flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    /// Folders on this host its operations may run in.
    pub allowed_folders: Vec<String>,
    pub paused: bool,
    pub revision: u64,
    pub created_at: u64,
    pub counters: Counters,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub delegated_result_receipts: std::collections::BTreeSet<String>,
    pub messages: Vec<PersonalMessage>,
    pub events: Vec<PersonalEvent>,
    pub tasks: Vec<PersonalTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// IANA name for display; the offset is what the host computes with.
    #[serde(default = "utc")]
    pub timezone: String,
    #[serde(default)]
    pub utc_offset_minutes: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    #[serde(default)]
    pub modes: ActionModes,
    #[serde(default)]
    pub permissions: permissions::PermissionPolicy,
    /// Where the current conversation began. Older messages stay saved and
    /// leave the model's context; memory, tasks and shared chats are untouched.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub conversation_from: u64,
    #[serde(default)]
    pub rules: Vec<StandingRule>,
    #[serde(default)]
    pub budget: Budget,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default = "default_context_budget")]
    pub context_budget_chars: u64,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    #[serde(default)]
    pub notices: Vec<Notice>,
    #[serde(default)]
    pub costs: Vec<CostEntry>,
    /// Other machines this assistant may run things on, and where.
    #[serde(default)]
    pub machines: Vec<MachineLink>,
    #[serde(default, skip_serializing_if = "crate::remote_projects::Book::is_empty")]
    pub remote_projects: crate::remote_projects::Book,
    /// Phones that get its notices as pushes.
    #[serde(default)]
    pub push_devices: Vec<PushDevice>,
    #[serde(default)]
    pub announcement_receipts: std::collections::BTreeMap<String, AnnouncementReceipt>,
    /// Conversational handoff drafts (Task 2): one missing slot at a time, revision bound.
    #[serde(default)]
    pub pending_handoffs: Vec<crate::personal_handoff::PendingHandoff>,
    /// The one access level's exceptions and interruptions. `None` until migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::alfred::policy::Policy>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PushDevice {
    pub token: String,
    pub added_at: u64,
    /// APNs bundle topic (`dev.apexdeck.phone` or `dev.apexdeck.phone.nightly`).
    /// Absent for devices saved before per-device topics; falls back to `apns.json`'s topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Signed push gateway receipt (`v1.<payload>.<sig>`) obtained from the push gateway
    /// and bound to this host's Ed25519 push key. Redacted from client-facing views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<String>,
    /// Unix epoch seconds when `receipt` expires, exposed so the phone can refresh early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_expires_at: Option<u64>,
}

impl PushDevice {
    /// Client-facing view: exposes expiry for refresh checks without returning the raw signed receipt.
    pub fn for_client(&self) -> Self {
        Self {
            token: self.token.clone(),
            added_at: self.added_at,
            topic: self.topic.clone(),
            receipt: None,
            receipt_expires_at: self.receipt.as_ref().and(self.receipt_expires_at),
        }
    }
}

/// A machine besides the host that may run this assistant's operations,
/// only while it's connected. Nothing fails over to another machine.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MachineLink {
    pub host_id: String,
    pub name: String,
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<crate::personal_worker::machine::service::Service>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
}

/// Where a reply's outside words came from.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OutsideSource {
    /// A reply that used the computer tools.
    Screen,
    /// A summary of a chat read or of helper reports.
    Report,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalMessage {
    pub id: String,
    /// `human` is only ever written by `personal_send`. Model and tool output
    /// is `assistant` or `system`.
    pub role: String,
    /// `chat`, `approval`, `result` or `update`.
    pub kind: String,
    pub text: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// Reactions from the authenticated human account, shared by its devices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<String>,
    /// Set when the words retell outside content, so they stay quoted evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<OutsideSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<crate::legacy_import::LegacyMarker>,
    /// Drawn by Deck as a card. Only host code sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<crate::alfred::home::Card>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalViewContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<crate::personal_design::DesignContext>,
    pub host_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused_thread_id: Option<String>,
    #[serde(default)]
    pub open_thread_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followed_thread_ids: Vec<String>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum EventSource {
    /// Text the user typed in a client. The only source that can start a task.
    Human { text: String, #[serde(default, rename = "viewContext", skip_serializing_if = "Option::is_none")] view_context: Option<PersonalViewContext> },
    /// The user's answer to one decision, bound to the operation it approves.
    Decision { decision_id: String, params_hash: String, approve: bool },
    Cancel { task_id: String },
    /// Pause or resume the assistant. Applied as soon as it's saved: while
    /// paused it still answers, but no task starts.
    Pause { paused: bool },
    /// Remove one schedule. Its running task, if any, is left alone.
    CancelSchedule { schedule_id: String },
    /// A timer or a helper finishing: work the host gave itself. Never
    /// starts a task or answers a decision.
    Internal { what: String },
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EventState {
    Received,
    Processing,
    /// Waiting for the user to OK its cost before the model is called.
    Held,
    Done,
    Failed,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementReceipt {
    pub task_id: String,
    pub message_id: String,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FrozenDelegation {
    pub delegation_id: String,
    pub request_id: String,
    pub brief: String,
    pub destination: crate::assistant_tasks::TaskDestination,
    pub mode: crate::assistant_tasks::TaskMode,
    #[serde(default)]
    pub review_criteria: Vec<String>,
    pub project: crate::personal_workspace::ProjectRef,
    pub announcement_id: String,
    pub owner: crate::assistant_tasks::TaskOwner,
    pub revision: u64,
    /// Recovery may tighten this saved admission ceiling, never raise it.
    #[serde(default)]
    pub standing_allowed: bool,
    /// The human started this exact plan (a tap on Start, or answering the
    /// one question Deck asked), so admission needn't re-read work intent.
    #[serde(default)]
    pub human_confirmed: bool,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreparedPersonalReply {
    pub reply: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<String>,
    pub cost: CostEntry,
    #[serde(default)]
    pub remember: Vec<serde_json::Value>,
    #[serde(default)]
    pub forget: Vec<String>,
    #[serde(default)]
    pub helpers: Vec<String>,
    #[serde(default)]
    pub delegations: Vec<FrozenDelegation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_task: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_schedule: Option<serde_json::Value>,
    #[serde(default)]
    pub screen: bool,
    #[serde(default)]
    pub outside: bool,
    #[serde(default)]
    pub delegated_request_ids: Vec<String>,
    /// A job was asked for and nothing could start; tags the chat note.
    #[serde(default)]
    pub handoff_failed: bool,
    /// This reply read thread or notebook text, so it is saved as outside.
    #[serde(default)]
    pub read_outside: bool,
    /// Others' text was in the conversation when this followed a tool step, so
    /// its command or schedule needs the person's OK, even with Full access.
    #[serde(default)]
    pub needs_ok: bool,
    /// The reply to post after the line that asks for that OK, if it is asked for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub waiting_reply: String,
    /// What Deck left out of this reply, for when a host line replaces it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dropped_notice: String,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalEvent {
    pub id: String,
    /// The client's id for this request. A repeat returns the first event.
    pub request_id: String,
    pub source: EventSource,
    pub received_at: u64,
    pub state: EventState,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The user OK'd this reply's cost (over the budget, or unknown).
    #[serde(default)]
    pub spend_approved: bool,
    /// This reply was given computer tools, so running it again could repeat
    /// real actions. It settles once, whatever happens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computer_started: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin_started: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_reply: Option<PreparedPersonalReply>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    /// Waiting for the user: an approval or a question (`wait` says which).
    NeedsYou,
    /// Approved and ready for the worker.
    Queued,
    Running,
    /// Approved, but waiting for a time, another task or a machine (`wait` says which).
    Waiting,
    /// Can't go on without a change only the user can make.
    Blocked,
    Done,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn settled(self) -> bool {
        matches!(self, TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled)
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationSpec {
    pub tool: String,
    pub host: String,
    pub cwd: String,
    pub argv: Vec<String>,
    /// When and how often it runs. Part of what an approval covers, so a
    /// changed schedule asks again. Absent for a plain run-once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<RunPlan>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_runs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<StopCondition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_at: Option<u64>,
    /// Another task that must finish first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// When a repeating check is finished. Checked in code against each run.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StopCondition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_lacks: Option<String>,
}

impl StopCondition {
    pub fn empty(&self) -> bool {
        self.exit_code.is_none() && self.output_contains.is_none() && self.output_lacks.is_none()
    }

    /// Every given part has to hold.
    pub fn met(&self, exit_code: i32, output: &str) -> bool {
        !self.empty()
            && self.exit_code.is_none_or(|code| code == exit_code)
            && self.output_contains.as_deref().is_none_or(|text| output.contains(text))
            && self.output_lacks.as_deref().is_none_or(|text| !output.contains(text))
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "kind")]
pub enum TaskWait {
    Timer { at: u64 },
    Dependency { task_id: String },
    Children { task_ids: Vec<String> },
    Machine { host_id: String },
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TaskKind {
    #[default]
    Command,
    /// A research job: one model call with only its assignment, read-only,
    /// whose answer comes back as evidence, never as instructions.
    Helper,
    ParallelRead,
    Goal,
}

impl OperationSpec {
    /// sha256 of the spec's canonical JSON (fields in declaration order).
    pub fn hash(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        let digest = Sha256::digest(&bytes);
        format!("sha256:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DecisionKind {
    /// Run this exact operation?
    Approve,
    /// A non-repeatable operation may or may not have happened. Run it again?
    Uncertain,
    /// The user does this step themselves; approving means "I did it".
    HandOff,
    /// Go ahead although the cost is unknown or over the budget?
    Spend,
    /// Confirm a schedule.
    Schedule,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DecisionStatus {
    Open,
    Approved,
    Denied,
    Superseded,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingDecision {
    pub id: String,
    pub kind: DecisionKind,
    pub params_hash: String,
    pub prompt: String,
    pub status: DecisionStatus,
    pub opened_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by_event: Option<String>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OpPhase {
    /// Saved just before the operation ran. Left alone, it means "may have happened".
    Attempted,
    Verified,
    Failed,
    /// Found `Attempted` after a restart.
    Uncertain,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationReceipt {
    pub op_id: String,
    pub params_hash: String,
    pub phase: OpPhase,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub output_excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_hash: Option<String>,
    /// This run repeats one whose outcome a restart left unknown.
    #[serde(default)]
    pub rerun_after_restart: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The running command's process group, saved once it starts, so a
    /// restart can stop what the old service left running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessMark>,
}

/// Which process group a command ran in, and when its leader started. The
/// start time tells our group apart from a later one that reused the id.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMark {
    pub pgid: u32,
    /// Microseconds since 1970 on macOS; clock ticks since boot on Linux.
    pub started: u64,
    /// Linux boot id, since tick counts restart at boot. Empty on macOS.
    #[serde(default)]
    pub boot: String,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersonalTask {
    /// Set only by the Host for an approved, addressed response to a watch decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub responsibility_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
    pub id: String,
    pub goal: String,
    pub completion_criteria: Vec<String>,
    pub target_host: String,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<PendingDecision>,
    #[serde(default)]
    pub receipts: Vec<OperationReceipt>,
    /// The user event that started it.
    pub from_event: String,
    pub max_attempts: u32,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_update: Option<String>,
    #[serde(default)]
    pub class: ToolClass,
    #[serde(default)]
    pub kind: TaskKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<TaskWait>,
    /// Finished runs of a repeating task.
    #[serde(default)]
    pub runs_done: u32,
    /// The task that started this one (a helper's main task).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_id: Option<String>,
    /// A helper's assignment, the only context it gets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<String>,
}

impl PersonalAssistant {
    fn check_reserved_request(&self, request: &str) -> Result<(), String> {
        let permission_key=format!("{:x}",Sha256::digest(request.as_bytes()));
        if self.extra.get("alwaysApprovalReceipts").and_then(|v|v.get(&permission_key)).is_some() {return Err("That request belongs to a saved permission confirmation.".into())}
        if self.extra.get("purgedTaskAuthority").and_then(serde_json::Value::as_object).is_some_and(|records|records.values().any(|record|record["requestId"].as_str()==Some(request))) {
            return Err("This request belongs to a permanently deleted task and cannot run again.".into());
        }
        Ok(())
    }

    pub(crate) fn next_admin_receipt_id(&mut self) -> Result<String, String> {
        self.counters.admin_receipt = self.counters.admin_receipt.checked_add(1).ok_or("Admin receipt counter overflow")?;
        Ok(format!("ar-{}", self.counters.admin_receipt))
    }

    pub(crate) fn next_message_id(&mut self) -> String {
        self.counters.message += 1;
        format!("pm-{}", self.counters.message)
    }

    pub(crate) fn next_task_id(&mut self) -> String {
        self.counters.task += 1;
        format!("pt-{}", self.counters.task)
    }

    pub(crate) fn next_decision_id(&mut self) -> String {
        self.counters.decision += 1;
        format!("pd-{}", self.counters.decision)
    }

    pub(crate) fn next_fact_id(&mut self) -> String {
        self.counters.fact += 1;
        format!("f-{}", self.counters.fact)
    }

    pub(crate) fn next_schedule_id(&mut self) -> String {
        self.counters.schedule += 1;
        format!("ps-{}", self.counters.schedule)
    }

    pub(crate) fn next_notice_id(&mut self) -> String {
        self.counters.notice += 1;
        format!("pn-{}", self.counters.notice)
    }

    pub(crate) fn next_rule_id(&mut self) -> String {
        self.counters.rule += 1;
        format!("pr-{}", self.counters.rule)
    }

    /// The strictest of the class's mode and every standing rule for it.
    pub fn mode_for(&self, class: ToolClass) -> ActionMode {
        self.rules.iter().filter(|rule| rule.class == class).map(|rule| rule.mode).fold(self.modes.get(class), ActionMode::max)
    }

    /// Local wall-clock minutes since midnight for a UTC time in ms.
    pub fn local_minutes(&self, at: u64) -> u32 {
        crate::alfred::interruptions::local_minutes(&self.time_zone(), at)
    }

    /// The UTC ms when today's local day started.
    pub fn local_day_start(&self, at: u64) -> u64 {
        crate::alfred::interruptions::day_start(&self.time_zone(), at)
    }

    pub(crate) fn time_zone(&self) -> jiff::tz::TimeZone {
        crate::alfred::interruptions::time_zone(&self.timezone, self.utc_offset_minutes)
    }

    pub(crate) fn add_cost(&mut self, entry: CostEntry) {
        self.costs.push(entry);
        if self.costs.len() > MAX_COSTS {
            let extra = self.costs.len() - MAX_COSTS;
            self.costs.drain(..extra);
        }
    }

    /// Reported plus estimated spend since local midnight, in micros.
    pub fn spent_today(&self, now: u64) -> u64 {
        let start = self.local_day_start(now);
        self.costs.iter().filter(|c| c.at >= start).filter_map(|c| c.micros)
            .fold(crate::owner_transfer::carried_worker_cost(self, start), u64::saturating_add)
    }

    pub(crate) fn post(&mut self, role: &str, kind: &str, text: String, task_id: Option<String>, event_id: Option<String>, at: u64) {
        let id = self.next_message_id();
        self.messages.push(PersonalMessage { id, role: role.into(), kind: kind.into(), text, at, task_id, event_id, reactions: Vec::new(), step_count: None, next_steps: Vec::new(), outside: None, legacy: None, card: None });
        if self.messages.len() > MAX_MESSAGES {
            let extra = self.messages.len() - MAX_MESSAGES;
            self.messages.drain(..extra);
        }
    }

    /// An assistant message that retells outside content.
    pub(crate) fn post_outside(&mut self, source: OutsideSource, text: String, event_id: Option<String>, at: u64) {
        self.post("assistant", "chat", text, None, event_id, at);
        if let Some(message) = self.messages.last_mut() { message.outside = Some(source); }
    }

    pub(crate) fn task_mut(&mut self, id: &str) -> Option<&mut PersonalTask> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }

    pub(crate) fn has_unfinished_receipt(&self, task: &PersonalTask) -> bool {
        let unfinished = |t: &PersonalTask| t.receipts.iter().any(|r| r.finished_at.is_none());
        unfinished(task) || (task.kind == TaskKind::Goal && self.tasks.iter().any(|child| {
            child.parent.as_ref() == Some(&task.id) && unfinished(child)
        }))
    }

    /// Old finished tasks go, oldest first, and long receipt lists are cut,
    /// so a daily schedule can't grow the record forever.
    pub(crate) fn prune_tasks(&mut self) {
        let settled = self.tasks.iter().filter(|t| t.status.settled() && t.deleted_at.is_none()).count();
        let mut extra = settled.saturating_sub(MAX_SETTLED_TASKS);
        if extra > 0 {
            let active: std::collections::HashSet<_> = self.tasks.iter()
                .filter(|task| task.kind == TaskKind::Goal && (!task.status.settled() || self.has_unfinished_receipt(task)))
                .map(|task| task.id.clone()).collect();
            self.tasks.retain(|t| {
                if extra == 0 || !t.status.settled() || t.deleted_at.is_some()
                    || active.contains(&t.id)
                    || t.parent.as_ref().is_some_and(|id| active.contains(id))
                    || t.receipts.last().is_some_and(|receipt| receipt.phase == OpPhase::Attempted) {
                    return true;
                }
                extra -= 1;
                false
            });
        }
        for task in &mut self.tasks {
            if task.receipts.len() > MAX_RECEIPTS {
                let cut = task.receipts.len() - MAX_RECEIPTS;
                task.receipts.drain(..cut);
            }
        }
    }

    /// Settled events beyond the limit are dropped oldest first. Pending ones never are.
    fn prune_events(&mut self) {
        let mut referenced: std::collections::BTreeSet<_> = self.tasks.iter().map(|task|task.from_event.clone()).collect();
        referenced.extend(self.responsibilities.iter().filter(|r| r.live()).map(|r| r.source_event_id.clone()));
        if let Some(draft) = &self.responsibility_draft { referenced.insert(draft.source_event_id.clone()); }
        referenced.extend(crate::one_alfred::handoff::pending_event(self));
        // The task ledger can still contain an unreleased gate after source
        // publication. Keep its source/control proof until explicit purge.
        referenced.extend(self.events.iter().filter(|event|event.saved_reply.as_ref().is_some_and(|saved|!saved.delegations.is_empty())).map(|event|event.id.clone()));
        let stops:Vec<_>=self.events.iter().filter_map(|event|match &event.source {EventSource::Internal {what}=>what.strip_prefix("reply-stop:").filter(|source|referenced.contains(*source)).map(|_|event.id.clone()),_=>None}).collect();
        referenced.extend(stops);
        let mut slots = MAX_SETTLED_EVENTS;
        let mut keep = Vec::with_capacity(self.events.len());
        let mut next_human = None;
        for event in self.events.iter().rev() {
            let retained = if let Some((human, _)) = controls::draft::proof(event) {
                next_human == Some(human)
            } else if !matches!(event.state, EventState::Done | EventState::Failed) || referenced.contains(&event.id) {
                true
            } else if slots > 0 {
                slots -= 1;
                true
            } else {
                false
            };
            next_human = (retained && matches!(event.source, EventSource::Human { .. })).then_some(event.id.as_str());
            keep.push(retained);
        }
        self.events.retain(|_| keep.pop().expect("one retention decision per event"));
    }

    /// After a restart: a claimed event goes back to be processed again, and
    /// an operation that was attempted but never finished is now uncertain.
    pub(crate) fn recover(&mut self) -> bool {
        let mut changed = false;
        let mut interrupted = Vec::new();
        let quiet = crate::one_alfred::handoff::quiet(self);
        for event in &mut self.events {
            // The handoff owns interrupted replies, including finished drafts.
            // Keep local controls and scheduled operations recoverable.
            if quiet && matches!(event.source, EventSource::Human { .. } | EventSource::Internal { .. }) { continue; }
            if event.state == EventState::Processing {
                // A finished private reply is recovery truth even when its
                // computer turn performed side effects. Publish it, never rerun.
                let uncertain=(event.admin_started || event.computer_started) && event.saved_reply.is_none();
                event.state = if uncertain { EventState::Failed } else { EventState::Received };
                if uncertain {
                    let note=if event.admin_started {"Deck restarted during this action. Check its receipt before retrying."} else {crate::personal_worker::COMPUTER_INTERRUPTED};
                    event.error = Some(note.into());
                    interrupted.push((event.id.clone(),note));
                }
                changed = true;
            }
        }
        for (id,note) in interrupted {
            self.post("system", "update", note.into(), None, Some(id), now());
        }
        for task in &mut self.tasks {
            if task.status == TaskStatus::Cancelled || task.kind == TaskKind::Goal {
                for receipt in task.receipts.iter_mut().filter(|r| r.phase == OpPhase::Attempted) {
                    receipt.phase = OpPhase::Uncertain;
                    receipt.finished_at = Some(now());
                    task.updated_at = now();
                    let note = if task.status == TaskStatus::Cancelled {
                        "The host restarted during cancellation. Check the result before trying again."
                    } else { "The host restarted while preparing the answer." };
                    receipt.note.get_or_insert_with(|| note.into());
                    task.last_update = Some(note.into());
                    changed = true;
                }
            }
            if task.status == TaskStatus::Running {
                if self.machines.iter().any(|m| m.service.as_ref().is_some_and(|s| s.owns(task))) { continue; }
                for receipt in &mut task.receipts {
                    if receipt.phase == OpPhase::Attempted {
                        receipt.phase = OpPhase::Uncertain;
                        receipt.finished_at = Some(now());
                        receipt.note.get_or_insert_with(|| "The service restarted before this finished.".into());
                    }
                }
                // The worker decides what an uncertain operation means.
                task.status = TaskStatus::Queued;
                changed = true;
            }
        }
        changed
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalEventView {
    pub id: String,
    pub request_id: String,
    pub source: EventSource,
    pub received_at: u64,
    pub state: EventState,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub spend_approved: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub computer_started: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub admin_started: bool,
}

impl From<&PersonalEvent> for PersonalEventView {
    fn from(e: &PersonalEvent) -> Self {
        // Desktop and phone poll this projection. The immutable source stays
        // with its host event and worker, never duplicating files in UI polls.
        let source = match &e.source {
            EventSource::Human { text, view_context: Some(view) } if view.design.is_some() => {
                EventSource::Human { text: text.clone(), view_context: Some(PersonalViewContext {
                    host_id: view.host_id.clone(), focused_thread_id: view.focused_thread_id.clone(),
                    open_thread_ids: view.open_thread_ids.clone(), followed_thread_ids: view.followed_thread_ids.clone(),
                    design: None,
                }) }
            }
            other => other.clone(),
        };
        Self {
            id: e.id.clone(),
            request_id: e.request_id.clone(),
            source,
            received_at: e.received_at,
            state: e.state,
            attempts: e.attempts,
            error: e.error.clone(),
            spend_approved: e.spend_approved,
            computer_started: e.computer_started,
            admin_started: e.admin_started,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAssistantView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_reply_target: Option<controls::ChatReplyTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_cancel_target: Option<controls::ChatReplyTarget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_prompt: Option<controls::ChatPrompt>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chat_review_needed: bool,
    #[serde(default)]
    pub admin_trust: crate::personal_admin::AdminTrustTier,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admin_receipts: Vec<crate::personal_admin::AdminReceipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responsibilities: Vec<crate::personal_responsibilities::ResponsibilityView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<u64>,
    pub id: String,
    pub name: String,
    pub style: String,
    pub host_id: String,
    pub profile: Option<ParticipantConfig>,
    #[serde(default)]
    pub projects: Vec<crate::personal_workspace::AssistantProjectBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_config_version: Option<u32>,
    #[serde(default, flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
    pub allowed_folders: Vec<String>,
    pub paused: bool,
    pub revision: u64,
    pub created_at: u64,
    pub counters: Counters,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub delegated_result_receipts: std::collections::BTreeSet<String>,
    pub messages: Vec<PersonalMessage>,
    pub events: Vec<PersonalEventView>,
    pub tasks: Vec<PersonalTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    #[serde(default = "utc")]
    pub timezone: String,
    #[serde(default)]
    pub utc_offset_minutes: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
    #[serde(default)]
    pub modes: ActionModes,
    #[serde(default)]
    pub permissions: permissions::PermissionPolicy,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub conversation_from: u64,
    #[serde(default)]
    pub rules: Vec<StandingRule>,
    #[serde(default)]
    pub budget: Budget,
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default = "default_context_budget")]
    pub context_budget_chars: u64,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default)]
    pub schedules: Vec<Schedule>,
    #[serde(default)]
    pub notices: Vec<Notice>,
    #[serde(default)]
    pub costs: Vec<CostEntry>,
    #[serde(default)]
    pub machines: Vec<MachineLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_projects: Option<crate::remote_projects::View>,
    #[serde(default)]
    pub push_devices: Vec<PushDevice>,
    #[serde(default)]
    pub announcement_receipts: std::collections::BTreeMap<String, AnnouncementReceipt>,
    #[serde(default)]
    pub pending_handoffs: Vec<crate::personal_handoff::PendingHandoff>,
    /// The one access level's exceptions and interruptions. `None` until migrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::alfred::policy::Policy>,
}

impl From<&PersonalAssistant> for PersonalAssistantView {
    fn from(a: &PersonalAssistant) -> Self {
        let chat = controls::chat_actions(a, now());
        Self {
            chat_reply_target: chat.reply,
            chat_cancel_target: chat.cancel,
            chat_prompt: chat.prompt,
            chat_review_needed: chat.review_needed,
            admin_trust: a.admin_trust,
            admin_receipts: a.admin_receipts.iter().map(|r|r.for_client()).collect(),
            responsibilities: a.responsibilities.iter().map(Into::into).collect(),
            archived_at: a.archived_at,
            id: a.id.clone(),
            name: a.name.clone(),
            style: a.style.clone(),
            host_id: a.host_id.clone(),
            profile: a.profile.clone(),
            projects: a.projects.clone(),
            workspace_config_version: a.workspace_config_version,
            extra: crate::one_alfred::handoff::client_extra(a),
            allowed_folders: a.allowed_folders.clone(),
            paused: a.paused,
            revision: a.revision,
            created_at: a.created_at,
            counters: a.counters.clone(),
            delegated_result_receipts: a.delegated_result_receipts.clone(),
            messages: a.messages.clone(),
            events: a.events.iter().map(PersonalEventView::from).collect(),
            tasks: a.tasks.clone(),
            look: a.look.clone(),
            timezone: a.timezone.clone(),
            utc_offset_minutes: a.utc_offset_minutes,
            quiet_hours: a.quiet_hours.clone(),
            modes: a.modes.clone(),
            permissions: a.permissions.clone(),
            conversation_from: a.conversation_from,
            rules: a.rules.clone(),
            budget: a.budget.clone(),
            privacy: a.privacy.clone(),
            context_budget_chars: a.context_budget_chars,
            facts: a.facts.clone(),
            schedules: a.schedules.clone(),
            notices: a.notices.clone(),
            costs: a.costs.clone(),
            machines: a.machines.clone(),
            remote_projects: a.remote_projects.view(a),
            push_devices: a.push_devices.iter().map(PushDevice::for_client).collect(),
            announcement_receipts: a.announcement_receipts.clone(),
            pending_handoffs: a.pending_handoffs.clone(),
            policy: a.policy.clone(),
        }
    }
}

fn request_id(id: &str) -> Result<String, String> {
    let id = id.trim();
    if id.starts_with("internal:") {
        return Err("Request ids starting with \"internal:\" are the host's own.".into());
    }
    if id.is_empty() || id.len() > MAX_REQUEST_ID_BYTES || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b':') {
        return Err("The request needs a short id made of letters, digits, '-', '_' or ':'.".into());
    }
    Ok(id.to_owned())
}

fn message_text(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Say what the assistant should do.".into());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err("That message is too long for the assistant.".into());
    }
    Ok(text.to_owned())
}

/// A command the assistant proposes: no shell, bounded, plain arguments.
pub(crate) fn valid_argv(argv: &[String]) -> Result<(), String> {
    if argv.is_empty() || argv.len() > MAX_ARGV {
        return Err("The command needs between 1 and 32 arguments.".into());
    }
    if argv.iter().any(|arg| arg.len() > MAX_ARG_BYTES || arg.contains('\0')) {
        return Err("A command argument is too long or contains a NUL byte.".into());
    }
    Ok(())
}

/// What `personal_send`, `personal_decide` and `personal_cancel` answer with.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub event_id: String,
    pub duplicate: bool,
    pub assistant: PersonalAssistantView,
}

#[derive(schemars::JsonSchema, Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInput {
    pub name: String,
    #[serde(default)]
    pub style: String,
    pub folder: String,
    pub profile: ParticipantConfig,
    #[serde(default)] pub workspace_version: Option<u32>,
    #[serde(default)] pub look: Option<Look>,
    #[serde(default)] pub projects: Option<Vec<crate::personal_workspace::AssistantProjectBinding>>,
    #[serde(default)] pub avatar_draft_id: Option<String>,
    #[serde(default)] pub avatar_generation_id: Option<String>,
    #[serde(default)] pub avatar_asset_id: Option<String>,
}

pub(crate) fn expand_assistant_folder(
    input: &str,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<std::path::PathBuf, String> {
    let path = input.trim();
    let Some(rest) = path.strip_prefix("~/") else {
        return Ok(path.into());
    };
    let home = ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(|name| env(name).filter(|value| !value.to_string_lossy().trim().is_empty()))
        .ok_or("This machine has no home folder set.")?;
    Ok(std::path::PathBuf::from(home).join(rest))
}

pub(crate) struct DeliveryWindow {
    pub expected_host_id: String,
    pub after_event: u64,
}

impl crate::Host {
    /// Toggle a reaction from the authenticated human account. Every paired
    /// device uses the same actor identity and reads this saved record back.
    pub(crate) fn personal_react(&self, id: &str, message_id: &str, emoji: &str, enabled: bool) -> Result<PersonalAssistant, String> {
        if !MESSAGE_REACTIONS.contains(&emoji) { return Err("That reaction isn't supported.".into()); }
        self.change_assistant(id, |assistant| {
            let message = assistant.messages.iter_mut().find(|message| message.id == message_id)
                .ok_or_else(|| "That ApexAgent message is no longer available.".to_string())?;
            if !matches!(message.role.as_str(), "human" | "assistant") { return Err("That message can't be reacted to.".into()); }
            let present = message.reactions.iter().any(|current| current == emoji);
            if enabled && !present { message.reactions.push(emoji.to_owned()); }
            if !enabled && present { message.reactions.retain(|current| current != emoji); }
            Ok(())
        })?;
        self.personal_get(id)
    }

    pub(crate) fn change_personal<T>(&self, change: impl FnOnce(&mut Vec<PersonalAssistant>) -> Result<T, String>) -> Result<T, String> {
        self.edit_personal(None, |assistants, _, _| change(assistants))
    }

    fn edit_personal<T>(&self, creator: Option<&crate::owner_transfer::DevicePeer>, change: impl FnOnce(&mut Vec<PersonalAssistant>, &[PersonalAssistant], &std::collections::BTreeSet<String>) -> Result<T, String>) -> Result<T, String> {
        let _held = authority_guard(self.store().folder());
        let mut document = self.store().personal()?.unwrap_or_default();
        let before = document.assistants.clone();
        let locked = crate::owner_transfer::reserved(&document)?;
        let frozen = crate::owner_transfer::withhold(&mut document, &locked);
        let out = change(&mut document.assistants, &before, &locked)?;
        crate::owner_transfer::put_back(&mut document, frozen, &locked)?;
        if document.assistants != before {
            for assistant in &mut document.assistants {
                let previous = before.iter().find(|a| a.id == assistant.id);
                if previous != Some(assistant) && assistant.archived_at.is_none() {
                    crate::one_alfred::handoff::check_privacy(assistant)?;
                    crate::personal_worker::long_work::reconcile(assistant, now());
                }
            }
            document.version = document.version.max(1);
            let mut save = || self.store().save_personal(&document);
            if let Some(peer) = creator {
                self.commit_creation(peer, &mut save)?;
            } else {
                save()?;
            }
            for (assistant, previous) in document.assistants.iter().map(|a| (a, before.iter().find(|b| b.id == a.id))) {
                if previous != Some(assistant) {
                    self.emit_personal_changed(&assistant.id, assistant.revision);
                }
            }
            self.personal_wake.notify_one();
        }
        Ok(out)
    }

    /// Merge pre-provenance assistants in one compare-and-swap of the protected
    /// document. An assistant id already in it keeps its protected record.
    pub(crate) fn import_legacy_personal(&self, plan: crate::legacy_personal::LegacyPersonalPlan, mut mark: crate::legacy_import::LedgerImport) -> Result<crate::assistant_tasks::LegacyImportOutcome, String> {
        use crate::assistant_tasks::LegacyImportOutcome;
        let _held = authority_guard(self.store().folder());
        let mut document = self.store().personal()?.unwrap_or_default();
        if let Some(existing) = document.extra.get("legacyImport") {
            let existing: crate::legacy_import::LedgerImport = serde_json::from_value(existing.clone()).map_err(|e| e.to_string())?;
            return crate::legacy_import::same_source(&existing, &mark.source_sha256).map(|()| LegacyImportOutcome::AlreadyImported(existing));
        }
        let mut added = vec![];
        mark.skipped += plan.skipped_ids.len();
        mark.skipped_ids.extend(plan.skipped_ids);
        let locked = crate::owner_transfer::reserved(&document)?;
        for assistant in plan.assistants {
            if locked.contains(&assistant.id) || document.assistants.iter().any(|a| a.id == assistant.id) {
                mark.skipped += 1;
                mark.skipped_ids.push(format!("assistant:{}", assistant.id));
                continue;
            }
            added.push((assistant.id.clone(), assistant.revision));
            document.assistants.push(assistant);
            mark.imported += 1;
        }
        document.version = document.version.max(1);
        document.extra.insert("legacyImport".into(), serde_json::to_value(&mark).map_err(|e| e.to_string())?);
        let size = serde_json::to_vec(&document).map(|bytes| bytes.len()).unwrap_or(usize::MAX);
        if size > crate::legacy_import::DOCUMENT_BUDGET {
            return Err("Importing these assistants would exceed the protected document limit. Nothing was written.".into());
        }
        self.store().save_personal(&document)?;
        for (id, revision) in added { self.emit_personal_changed(&id, revision); }
        self.personal_wake.notify_one();
        Ok(LegacyImportOutcome::Imported(mark))
    }

    pub(crate) fn change_assistant<T>(&self, id: &str, change: impl FnOnce(&mut PersonalAssistant) -> Result<T, String>) -> Result<T, String> {
        self.change_personal(|assistants| {
            let assistant = assistants.iter_mut().find(|a| a.id == id).ok_or("That assistant doesn't exist on this machine.")?;
            let before = assistant.clone();
            let out = change(assistant)?;
            if *assistant != before {
                assistant.revision += 1;
            }
            Ok(out)
        })
    }

    /// This machine's id, as the daemon reports it in its welcome.
    pub(crate) fn local_host_id(&self) -> Result<String, String> {
        let path = self.data_dir().join("host-id");
        std::fs::read_to_string(&path).ok().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty())
            .ok_or_else(|| "This machine has no host id yet; start it as a service.".into())
    }

    pub fn personal_list(&self) -> Result<Vec<PersonalAssistant>, String> {
        let mut doc = self.store().personal()?.unwrap_or_default();
        crate::owner_transfer::annotate(&mut doc)?;
        let mut assistants = doc.assistants;
        let mut active = self.checkout_owners();
        let runs = self.assistant_runs.lock().unwrap();
        active.extend(runs.iter().filter(|(_, run)| !run.finished.load(std::sync::atomic::Ordering::SeqCst))
            .map(|(id, _)| id.clone()));
        drop(runs);
        self.assistant_tasks.attach_personal_work(&mut assistants, self.local_host_id().ok().as_deref(), &active)?;
        Ok(assistants)
    }

    pub fn personal_get(&self, id: &str) -> Result<PersonalAssistant, String> {
        self.personal_list()?.into_iter().find(|a| a.id == id).ok_or_else(|| "That assistant doesn't exist on this machine.".into())
    }

    /// Make an assistant that lives on this machine. Its folder is created if
    /// missing and must be absolute.
    pub fn personal_create(&self, input: CreateInput) -> Result<PersonalAssistant, String> {
        self.personal_create_for(input, None)
    }

    pub(crate) fn personal_create_for(&self, input: CreateInput, creator: Option<crate::owner_transfer::DevicePeer>) -> Result<PersonalAssistant, String> {
        apex_adapters::assistant_profile_ok(&input.profile)?;
        let name = input.name.trim();
        if name.is_empty() || name.len() > 64 {
            return Err("Give the assistant a name of up to 64 characters.".into());
        }
        if input.style.len() > 2_000 {
            return Err("That style is too long.".into());
        }
        let folder = expand_assistant_folder(&input.folder, |name| std::env::var_os(name))?;
        let folder = folder.as_path();
        if !folder.is_absolute() {
            return Err("The assistant's folder must be a full path on this machine.".into());
        }
        std::fs::create_dir_all(folder).map_err(|e| format!("Could not make the assistant's folder: {e}"))?;
        let folder = folder.canonicalize().map_err(|e| format!("Could not open the assistant's folder: {e}"))?;
        let host_id = self.local_host_id()?;
        let at = now();
        if input.workspace_version.is_some_and(|v|v!=4) { return Err("Unsupported assistant creation version.".into()) }
        let triple = (&input.avatar_draft_id, &input.avatar_generation_id, &input.avatar_asset_id);
        let selection = match triple {
            (Some(_),Some(generation_id),Some(asset_id))=>Some(crate::assistant_avatar::Selection::Image{generation_id:generation_id.clone(),asset_id:asset_id.clone()}),
            (None,None,None)|(Some(_),None,None)=>None,
            _=>return Err("Apply a complete avatar candidate before creating the assistant.".into())
        };
        let owner=crate::assistant_avatar::Owner::Creation{host_id:host_id.clone(),draft_id:input.avatar_draft_id.clone().unwrap_or_else(||"pixel-create".into())};
        self.with_avatar_selection(owner, selection, |image| self.edit_personal(creator.as_ref(), |assistants, all, locked| {
            if let Some(draft) = input.avatar_draft_id.as_ref() {
                if all.iter().any(|a|a.extra.get("avatarCreationDraftId").and_then(serde_json::Value::as_str)==Some(draft.as_str())) {return Err("This avatar creation draft was already attached. Refresh the assistant list.".into())}
            }
            let n = all.len() + 1;
            let id = (n..).map(|n| format!("asst-{n}")).find(|id| !locked.contains(id) && !all.iter().any(|a| &a.id == id)).unwrap();
            let assistant = PersonalAssistant {
                admin_trust: Default::default(),
                admin_receipts: Vec::new(),
                responsibilities: Vec::new(),
                responsibility_draft: None,
                archived_at: None,
                id, name: name.to_owned(), style: input.style.trim().to_owned(), host_id,
                projects: vec![], workspace_config_version: None, extra: Default::default(),
                profile: Some(input.profile), allowed_folders: vec![folder.to_string_lossy().into_owned()],
                delegated_result_receipts: Default::default(),
                paused: false, revision: 1, created_at: at, counters: Counters::default(),
                messages: vec![], events: vec![], tasks: vec![],
                look: None, timezone: utc(), utc_offset_minutes: 0, quiet_hours: None,
                modes: ActionModes::default(), permissions: permissions::PermissionPolicy::default(), conversation_from: 0, rules: vec![], budget: Budget::default(), privacy: Privacy::default(),
                context_budget_chars: default_context_budget(), facts: vec![], schedules: vec![], notices: vec![], costs: vec![],
                remote_projects: Default::default(),
                machines: vec![], push_devices: vec![], announcement_receipts: Default::default(),
                pending_handoffs: vec![],
                policy: None,
            };
            let mut assistant = assistant;
            if let Some(client) = &creator {
                crate::owner_transfer::remember_creator(&mut assistant, &client.id)?;
            }
            crate::alfred::policy::migrate(&mut assistant, at);
            if let Some(mut look) = input.look { if image.is_some() && (look.image.is_none() || look.image == image) {look.image=None;look.kind=None;} assistant.look = Some(crate::personal_workspace::merge_look(&assistant,look)?); }
            if let Some(image) = image {let look=assistant.look.get_or_insert_with(Look::default);look.kind=Some(crate::personal_workspace::AvatarKind::Image);look.image=Some(image);}
            if let Some(draft)=input.avatar_draft_id {assistant.costs.extend(self.avatar_creation_costs_locked(&draft)?);assistant.extra.insert("avatarCreationDraftId".into(),serde_json::Value::String(draft));}
            assistant.workspace_config_version=input.workspace_version;
            self.keep_alfred_projects(&mut assistant);
            let intro = format!(
                "Hi, I'm {name}. I can follow an assigned thread and come back here when something needs you. \
                 I can keep watching after you close Apex while my home machine is awake and its Apex service is running. \
                 You can choose what I may do in Rules.",
                name = assistant.name);
            assistant.post("assistant", "chat", intro, None, None, at);
            assistants.push(assistant.clone());
            Ok(assistant)
        }))
    }

    fn personal_accept(&self, id: &str, request: &str, source: EventSource, window: Option<DeliveryWindow>, draft: Option<&controls::CheckedChatReply>) -> Result<Accepted, String> {
        let request = request_id(request)?;
        let attachment_check = match &source {
            EventSource::Human { view_context: Some(view), .. } => view.design.as_ref().map(|design| {
                design.validate(&view.host_id, &self.attachment_dir(id)?)
            }).transpose(),
            _ => Ok(None),
        };
        self.change_assistant(id, |assistant| {
            if assistant.archived_at.is_some(){return Err("This assistant is archived. Restore it before sending messages or changing execution controls.".into());}
            if let Some(window) = &window {
                if window.expected_host_id != assistant.host_id || self.local_host_id()? != assistant.host_id {
                    return Err("This queued message belongs to another machine. Reconnect to its original owner.".into());
                }
            }
            if let Some(existing) = assistant.events.iter().find(|e| e.request_id == request) {
                if existing.source != source || !controls::draft::same_reply(assistant, existing, draft) {
                    return Err("That request id was already used for something else.".into());
                }
                return Ok((existing.id.clone(), true));
            }
            if let Some(window) = &window {
                let distance = assistant.counters.event.checked_sub(window.after_event);
                if distance.is_none_or(|n| n >= MAX_SETTLED_EVENTS as u64) {
                    return Err("The assistant can no longer confirm this request. Review the conversation before sending it again.".into());
                }
            }
            attachment_check?;
            let permission_key=format!("{:x}",Sha256::digest(request.as_bytes()));
            if assistant.extra.get("alwaysApprovalReceipts").and_then(|v|v.get(&permission_key)).is_some() {return Err("That request belongs to a saved permission confirmation.".into())}
            if assistant.extra.get("purgedTaskAuthority").and_then(serde_json::Value::as_object).is_some_and(|records|records.values().any(|record|record["requestId"].as_str()==Some(&request))) {
                return Err("This request belongs to a permanently deleted task and cannot run again.".into());
            }
            assistant.check_reserved_request(&request)?;
            let at = now();
            let clarification = if let Some(reply) = draft {
                controls::draft::accept(self, assistant, reply, at)?;
                None
            } else {
                controls::unbound_clarification(assistant, &source).or_else(|| {
                    if window.is_some() || crate::personal_worker::reply_details::is_voice_request(&request) {
                        controls::draft::unbound(assistant, &source)
                    } else {
                        None
                    }
                })
            };
            assistant.counters.event += 1;
            let event_id = format!("pe-{}", assistant.counters.event);
            if let EventSource::Human { text, .. } = &source {
                assistant.post("human", "chat", text.clone(), None, Some(event_id.clone()), at);
            }
            // Pausing is applied in this same save, so no task can start between
            // the request and the pause. Nothing about it needs the worker.
            let state = match (&source, clarification) {
                (EventSource::Human { .. }, Some(words)) => {
                    controls::post_clarification(assistant, words, &event_id, at);
                    EventState::Done
                }
                (EventSource::Pause { paused }, _) => {
                    let paused = *paused;
                    let note = match (assistant.paused, paused) {
                        (false, true) => "Paused. I'll keep answering, but nothing new will start until you resume.",
                        (true, false) => "Resumed. Approved tasks can start now.",
                        (true, true) => "Already paused.",
                        (false, false) => "Already running.",
                    };
                    assistant.paused = paused;
                    assistant.post("system", "update", note.into(), None, Some(event_id.clone()), at);
                    EventState::Done
                }
                _ => EventState::Received,
            };
            assistant.events.push(PersonalEvent {
                id: event_id.clone(), request_id: request, source, received_at: at,
                state, attempts: 0, error: None, spend_approved: false, computer_started: false, admin_started:false, saved_reply: None,
            });
            assistant.prune_events();
            Ok((event_id, false))
        }).and_then(|(event_id, duplicate)| {
            let a = self.personal_get(id)?;
            Ok(Accepted { event_id, duplicate, assistant: PersonalAssistantView::from(&a) })
        })
    }

    /// Save the user's message and its event, then answer at once. The
    /// worker replies later.
    pub(crate) fn personal_send(&self, id: &str, request_id: &str, text: &str) -> Result<Accepted, String> {
        self.personal_send_with_context(id, request_id, text, None)
    }

    pub(crate) fn personal_send_with_context(&self, id: &str, request_id: &str, text: &str, view_context: Option<PersonalViewContext>) -> Result<Accepted, String> {
        self.personal_send_guarded(id, request_id, text, view_context, None)
    }

    pub(crate) fn personal_send_guarded(&self, id: &str, request_id: &str, text: &str, mut view_context: Option<PersonalViewContext>, window: Option<DeliveryWindow>) -> Result<Accepted, String> {
        let text = message_text(text)?;
        if let Some(view) = &mut view_context {
            let assistant = self.personal_get(id)?;
            // Older clients sent ambient editor state even for unrelated chats.
            if view.design.as_ref().is_some_and(|design| !design.explicitly_attached) {
                view.design = None;
            }
            if view.host_id != assistant.host_id { return Err("The view context belongs to another machine.".into()); }
            if view.open_thread_ids.len() > 64 || view.followed_thread_ids.len() > 64 || view.open_thread_ids.iter().chain(view.followed_thread_ids.iter()).chain(view.focused_thread_id.iter()).any(|id| id.is_empty() || id.len() > 256) {
                return Err("The view context contains too many or invalid thread identities.".into());
            }
        }
        self.personal_accept(id, request_id, EventSource::Human { text, view_context }, window, None)
    }

    pub(crate) fn personal_decide(&self, id: &str, request_id: &str, decision_id: &str, params_hash: &str, approve: bool) -> Result<Accepted, String> {
        let source = EventSource::Decision { decision_id: decision_id.into(), params_hash: params_hash.into(), approve };
        self.personal_accept(id, request_id, source, None, None)
    }

    pub fn personal_cancel(&self, id: &str, request_id: &str, task_id: &str) -> Result<Accepted, String> {
        self.personal_accept(id, request_id, EventSource::Cancel { task_id: task_id.into() }, None, None)
    }

    /// Saved before the revoke, so a reply starting now reads the pause.
    pub fn personal_pause(&self, id: &str, request_id: &str, paused: bool) -> Result<Accepted, String> {
        self.personal_accept(id, request_id, EventSource::Pause { paused }, None, None)
            .inspect(|_| if paused { self.computer.revoke(Some(&crate::personal_worker::computer_thread(id)), None); })
    }

    /// Cancel one schedule. Tasks it already started are left alone.
    pub fn personal_schedule_cancel(&self, id: &str, request_id: &str, schedule_id: &str) -> Result<Accepted, String> {
        self.personal_accept(id, request_id, EventSource::CancelSchedule { schedule_id: schedule_id.into() }, None, None)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn assistant_folder_uses_userprofile_when_home_is_missing_or_blank() {
        let profile = if cfg!(windows) { r"C:\Users\Deck User" } else { "/Users/Deck User" };
        let home = std::path::Path::new(profile).join("custom home");
        let expand = |home: Option<&str>, profile: Option<&str>| {
            expand_assistant_folder("~/apex-assistant", |key| match key {
                "HOME" => home.map(Into::into),
                "USERPROFILE" => profile.map(Into::into),
                _ => None,
            })
        };
        for missing in [None, Some(""), Some("  ")] {
            let path = expand(missing, Some(profile)).unwrap();
            assert!(path.is_absolute());
            assert_eq!(path, std::path::Path::new(profile).join("apex-assistant"));
        }
        assert_eq!(expand(home.to_str(), Some(profile)).unwrap(), home.join("apex-assistant"));
        assert!(expand(None, None).is_err());
        assert!(expand(Some(""), Some(" ")).is_err());
    }

    #[test]
    fn assistant_folder_leaves_explicit_paths_to_the_existing_absolute_path_check() {
        let path = if cfg!(windows) { r"D:\Projects\My files" } else { "/Projects/My files" };
        let resolve = |path: &str| expand_assistant_folder(path, |_| panic!("unexpected env lookup")).unwrap();
        assert_eq!(resolve(path), std::path::Path::new(path));
        assert!(!resolve("relative/folder").is_absolute());
        assert!(!resolve(" ").is_absolute());
    }

    #[test]
    fn human_event_retains_send_time_view_context() {
        let value = serde_json::json!({"kind":"human", "text":"Fix this", "viewContext":{"hostId":"machine-a","focusedThreadId":"thread-a","openThreadIds":["thread-a","thread-b"],"followedThreadIds":["thread-b"]}});
        let event: EventSource = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(event).unwrap(), value);
        let old: EventSource = serde_json::from_value(serde_json::json!({"kind":"human","text":"Hi"})).unwrap();
        assert_eq!(serde_json::to_value(old).unwrap(), serde_json::json!({"kind":"human","text":"Hi"}));
    }

    #[tokio::test]
    async fn personal_list_keeps_deleted_task_review_diffs_off_the_phone() {
        use crate::assistant_tasks::{AssistantLineage, HandoffPreparation, TaskDestination, TaskMode, TaskOwner, TaskStatus};
        use serde_json::json;

        let root = std::env::temp_dir().join(format!("assistant-deleted-diffs-{}-{}", std::process::id(), now()));
        let host = crate::Host::new(crate::HostPaths { data: root.join("data"), downloads: None }, tokio::runtime::Handle::current());
        let assistant: PersonalAssistant = serde_json::from_value(json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        host.store().save_personal(&PersonalDocument { version: 1, assistants: vec![assistant], extra: Default::default() }).unwrap();
        let owner = TaskOwner { workspace_id: "w".into(), cwd: "/repo".into(), host_id: "h".into(), conversation_id: "parent".into() };
        let lineage = AssistantLineage {
            assistant: crate::personal_workspace::AssistantRef { host_id: "h".into(), assistant_id: "a".into() },
            project: crate::personal_workspace::ProjectRef { host_id: "h".into(), workspace_id: "w".into(), cwd: "/repo".into() },
            source_event_id: "source".into(), delegation_id: "delegation".into(),
        };
        let task = host.assistant_tasks.prepare_handoff(HandoffPreparation {
            request_id: "large-deleted-diff".into(), batch_id: "batch".into(), owner: owner.clone(), revision: 1,
            original_request: "Inspect changes".into(), brief: "Inspect changes".into(),
            destination: TaskDestination { thread_id: Some("parent".into()), workers: vec!["worker".into()], new_thread: false, new_thread_title: None },
            mode: TaskMode::ReadOnly, review_criteria: vec![], lineage: Some(lineage.clone()), context: None,
        }).unwrap();
        let task = host.assistant_tasks.transition(&task.id, task.revision, &owner, TaskStatus::Cancelled, None).unwrap();
        let diff = "+x\n".repeat(1 << 20);
        let task = host.assistant_tasks.set_result_data(&task.id, task.revision, &owner, Some(json!({"diff":diff,"reviewDiff":diff,"checks":["ok"]}))).unwrap();
        let deleted = host.assistant_tasks.lifecycle(&task.id, task.revision, &owner, false).unwrap();

        let listed = serde_json::to_value(host.personal_list().unwrap()).unwrap();
        let row = &listed[0]["deletedDelegatedTasks"][0];
        assert!(row["resultData"]["diff"].is_null() && row["resultData"]["reviewDiff"].is_null(), "assistant polling must not send review patches");
        assert_eq!(row["id"], json!(deleted.id));
        assert_eq!(row["revision"], json!(deleted.revision));
        assert_eq!(row["lineage"], json!(lineage));
        assert_eq!(row["resultData"]["deletedAtMs"], deleted.result_data.as_ref().unwrap()["deletedAtMs"]);
        assert_eq!(row["resultData"]["checks"], json!(["ok"]));
        assert!(serde_json::to_vec(&listed).unwrap().len() < 64 * 1024, "the phone can read the deleted-task list");
        assert_eq!(host.personal_get("a").unwrap().extra["deletedDelegatedTasks"], listed[0]["deletedDelegatedTasks"]);
        let stored = host.assistant_tasks.get(&deleted.id).unwrap().unwrap();
        assert_eq!(stored, deleted, "listing preserves the durable task and its lifecycle authority");
        assert_eq!(stored.result_data.as_ref().unwrap()["reviewDiff"], json!(diff));
        let restored = host.assistant_tasks.lifecycle(&stored.id, stored.revision, &owner, true).unwrap();
        assert_eq!(restored.status, TaskStatus::Cancelled);
        assert_eq!(restored.result_data.as_ref().unwrap()["reviewDiff"], json!(diff), "restoration retains review evidence");
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn assistant_creation_accepts_shared_text_providers_without_relaxing_monitor_profiles() {
        let root=std::env::temp_dir().join(format!("assistant-providers-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let host=crate::Host::new(crate::HostPaths{data:root.join("data"),downloads:None},tokio::runtime::Handle::current());
        std::fs::write(root.join("data/host-id"),"owner").unwrap();
        for tool in ["claude_code","codex","gemini","grok","muse"] {
            let profile:ParticipantConfig=serde_json::from_value(serde_json::json!({"id":"p","display_name":"Provider","backend":{"kind":"agent","tool":tool},"access":"ask"})).unwrap();
            assert_eq!(crate::monitor_check::monitor_profile_ok(&profile).is_ok(),tool=="claude_code");
            let input=serde_json::from_value(serde_json::json!({"name":format!("Assistant {tool}"),"style":"Precise","folder":root.join(tool),"profile":profile})).unwrap();
            let created=host.personal_create(input).unwrap_or_else(|e|panic!("{tool}: {e}"));
            assert_eq!(created.profile.unwrap(),profile);
        }
        drop(host); let _=std::fs::remove_dir_all(root);
    }

    pub(crate) fn delivery_machine(label: &str) -> (std::sync::Arc<crate::Host>, std::path::PathBuf, String) {
        let root = std::env::temp_dir().join(format!("assistant-{label}-{}-{}", std::process::id(), now()));
        let host = crate::Host::new(crate::HostPaths { data: root.clone(), downloads: None }, tokio::runtime::Handle::current());
        std::fs::write(root.join("host-id"), "original").unwrap();
        let input = serde_json::from_value(serde_json::json!({
            "name":"Alfred", "folder":root.join("files"), "style":"",
            "profile":{"id":"p","display_name":"Provider","backend":{"kind":"agent","tool":"codex"},"access":"ask"}
        })).unwrap();
        let id = host.personal_create(input).unwrap().id;
        (host, root, id)
    }

    #[tokio::test]
    async fn retained_design_receipt_survives_attachment_cleanup_but_new_work_needs_the_file() {
        let (host, root, id) = delivery_machine("frozen-design");
        let file = host.attachment_dir(&id).unwrap().join("part.txt");
        let source = b"example";
        std::fs::write(&file, source).unwrap();
        let view: PersonalViewContext = serde_json::from_value(serde_json::json!({
            "hostId":"original","design":{
                "host":"original","cwd":root.join("files"),"designPath":"example.json","pageId":"p",
                "explicitlyAttached":true,"dirty":false,"files":{"example.json":""},
                "attachments":{"example.json":{"name":"part.txt","sha256":format!("{:x}",Sha256::digest(source))}}
            }
        })).unwrap();
        let send = |key: &str, context: PersonalViewContext| host.personal_send_guarded(
            &id, key, "check this", Some(context), Some(DeliveryWindow { expected_host_id:"original".into(), after_event:0 }),
        );
        let first = send("request",view.clone()).unwrap();
        std::fs::remove_file(file).unwrap();
        let retry = send("request",view.clone()).unwrap();
        assert!(retry.duplicate);
        assert_eq!(retry.event_id,first.event_id);
        assert!(send("other",view.clone()).is_err());
        let mut edited = view;
        edited.focused_thread_id = Some("changed".into());
        assert!(send("request",edited).is_err());
        assert_eq!(host.personal_get(&id).unwrap().events.len(),1);
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn checked_draft_proof_lives_exactly_as_long_as_its_human_reply() {
        let (host, root, id) = delivery_machine("draft-window");
        let source = host.personal_send(&id, "mac:source", "Review the quote.").unwrap().event_id;
        host.change_assistant(&id, |a| {
            a.events.last_mut().unwrap().state = EventState::Done;
            a.pending_handoffs.push(serde_json::from_value(serde_json::json!({
                "id":"handoff", "revision":1, "sourceEventId":source, "originalRequest":"Review the quote.",
                "brief":"Review the quote.", "missing":"confirm", "plan":"Review the quote",
                "assistantId":a.id, "hostId":a.host_id
            })).unwrap());
            a.post("assistant", "chat", "Review the quote. Say go to start.".into(), None, Some(source), now());
            Ok(())
        }).unwrap();
        let a = host.personal_get(&id).unwrap();
        let input = controls::CheckedChatReply {
            expected_host_id: a.host_id.clone(),
            assistant_id: id.clone(),
            request_id: "phone:go".into(),
            text: "go".into(),
            expected_after_event: a.counters.event,
            expected_after_message: a.counters.message,
            target: PersonalAssistantView::from(&a).chat_reply_target.unwrap(),
        };
        let human = host.personal_chat_reply_checked(input.clone()).unwrap().event_id;
        let retry = || {
            let receipt = host.personal_chat_reply_checked(input.clone()).unwrap();
            assert!(receipt.duplicate);
            assert_eq!(receipt.event_id, human);
        };
        let append = |a: &mut PersonalAssistant| {
            a.counters.event += 1;
            let mut event = a.events.last().unwrap().clone();
            event.id = format!("pe-{}", a.counters.event);
            event.request_id = format!("ordinary-{}", a.counters.event);
            event.state = EventState::Done;
            a.events.push(event);
        };
        host.change_assistant(&id, |a| {
            for _ in 1..MAX_SETTLED_EVENTS { append(a); }
            a.prune_events();
            Ok(())
        }).unwrap();
        retry();
        assert_eq!(host.personal_get(&id).unwrap().events.len(), MAX_SETTLED_EVENTS + 2);
        host.change_assistant(&id, |a| {
            a.events.iter_mut().find(|e| e.id == human).unwrap().state = EventState::Done;
            a.pending_handoffs.clear();
            a.prune_events();
            Ok(())
        }).unwrap();
        retry();
        assert_eq!(host.personal_get(&id).unwrap().events.len(), MAX_SETTLED_EVENTS + 1);
        assert!(host.personal_send(&id, &input.request_id, &input.text).is_err());
        host.change_assistant(&id, |a| {
            a.tasks.push(serde_json::from_value(serde_json::json!({
                "id":"pt-1", "goal":"Review", "completionCriteria":[], "targetHost":"original",
                "status":"cancelled", "fromEvent":human, "maxAttempts":3, "createdAt":0, "updatedAt":0, "deletedAt":1
            })).unwrap());
            append(a);
            a.prune_events();
            Ok(())
        }).unwrap();
        retry();
        assert_eq!(host.personal_get(&id).unwrap().events.len(), MAX_SETTLED_EVENTS + 2);
        host.change_assistant(&id, |a| {
            a.tasks.clear();
            a.prune_events();
            Ok(())
        }).unwrap();
        let kept = host.personal_get(&id).unwrap();
        assert_eq!(kept.events.len(), MAX_SETTLED_EVENTS);
        assert!(kept.events.iter().all(|e| e.request_id.starts_with("ordinary-")));
        assert!(host.personal_chat_reply_checked(input).unwrap_err().contains("Review"));
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn queued_send_requires_an_unbroken_event_window_or_a_retained_receipt() {
        let (host, root, id) = delivery_machine("window");
        let send = |request: &str, after_event| host.personal_send_guarded(
            &id, request, "hello", None, Some(DeliveryWindow { expected_host_id:"original".into(), after_event }),
        );
        let receipt = send("first", 0).unwrap();
        host.change_assistant(&id, |a| {
            a.events[0].state = EventState::Done;
            for n in 2..=MAX_SETTLED_EVENTS {
                let mut event = a.events[0].clone();
                event.id = format!("pe-{n}");
                event.request_id = format!("later-{n}");
                a.events.push(event);
            }
            a.counters.event = MAX_SETTLED_EVENTS as u64;
            a.prune_events();
            Ok(())
        }).unwrap();
        assert_eq!(send("first", 0).unwrap().event_id, receipt.event_id);
        assert!(send("unconfirmed", 0).unwrap_err().contains("Review"));
        let last = send("within", 1).unwrap();
        assert!(!last.duplicate);
        host.change_assistant(&id, |a| {
            a.events.last_mut().unwrap().state = EventState::Done;
            a.prune_events();
            assert!(!a.events.iter().any(|e| e.id == receipt.event_id));
            Ok(())
        }).unwrap();
        assert!(send("first", 0).unwrap_err().contains("Review"));
        assert!(send("within", 1).unwrap().duplicate);
        std::fs::write(root.join("host-id"), "replacement").unwrap();
        assert!(send("within", 1).unwrap_err().contains("another machine"));
        assert_eq!(host.personal_get(&id).unwrap().counters.event, MAX_SETTLED_EVENTS as u64 + 1);
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_restart_never_replays_a_reply_that_had_computer_tools() {
        let event=|id:&str,computer_started|PersonalEvent{id:id.into(),request_id:id.into(),source:EventSource::Human{text:"Close the tab".into(),view_context:None},received_at:0,state:EventState::Processing,attempts:1,error:None,spend_approved:false,computer_started,admin_started:false,saved_reply:None};
        let mut assistant: PersonalAssistant=serde_json::from_value(serde_json::json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        assistant.events=vec![event("plain",false),event("acted",true)];
        assert!(assistant.recover());
        assert_eq!(assistant.events[0].state,EventState::Received,"a tool-free reply still reruns");
        assert_eq!(assistant.events[1].state,EventState::Failed);
        assert_eq!(assistant.messages.last().unwrap().text,crate::personal_worker::COMPUTER_INTERRUPTED);
    }

    #[test]
    fn lifecycle_source_receipts_survive_event_pruning_until_explicit_purge() {
        let mut assistant: PersonalAssistant=serde_json::from_value(serde_json::json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[{"id":"pt-1","goal":"Task","completionCriteria":[],"targetHost":"h","status":"cancelled","fromEvent":"source","maxAttempts":3,"createdAt":0,"updatedAt":0,"deletedAt":1}]})).unwrap();
        for i in 0..MAX_SETTLED_EVENTS+2 {assistant.events.push(PersonalEvent{id:if i==0 {"source".into()} else {format!("event-{i}")},request_id:format!("request-{i}"),source:EventSource::Human{text:"Original".into(),view_context:None},received_at:0,state:EventState::Done,attempts:0,error:None,spend_approved:false,computer_started:false, admin_started:false,saved_reply:None});}
        assistant.prune_events();
        assert!(assistant.events.iter().any(|event|event.id=="source"),"source request authority cannot be discarded while a deleted task awaits Empty");
    }

    #[test]
    fn operation_hash_changes_with_any_material_parameter() {
        let spec = OperationSpec { tool: "host.command".into(), host: "h".into(), cwd: "/a".into(), argv: vec!["df".into(), "-h".into(), "/".into()], plan: None };
        let base = spec.hash();
        assert!(base.starts_with("sha256:"));
        assert_eq!(base, spec.clone().hash());
        for changed in [
            OperationSpec { tool: "x".into(), ..spec.clone() },
            OperationSpec { host: "other".into(), ..spec.clone() },
            OperationSpec { cwd: "/b".into(), ..spec.clone() },
            OperationSpec { argv: vec!["df".into(), "-h".into(), "/home".into()], ..spec.clone() },
        ] {
            assert_ne!(changed.hash(), base);
        }
    }

    #[test]
    fn request_ids_are_short_and_plain() {
        assert!(request_id("phone:1700-abc_2").is_ok());
        assert!(request_id("").is_err());
        assert!(request_id("has space").is_err());
        assert!(request_id(&"x".repeat(129)).is_err());
    }

    #[test]
    fn personal_api_omits_prepared_reply() {
        let cost = CostEntry { at: 0, purpose: "reply".into(), kind: "text".into(), source: CostSource::Reported, micros: Some(100), input_tokens: None, output_tokens: None, bytes_out: 10, endpoint: "test".into() };
        let prepared = PreparedPersonalReply {
            reply: "Hello".into(), cost, step_count: None, next_steps: vec![], remember: vec![], forget: vec![], helpers: vec![], delegations: vec![], proposed_task: None, proposed_schedule: None, screen: false, outside: false, delegated_request_ids: vec![], handoff_failed: false, read_outside: false, needs_ok: false, waiting_reply: String::new(), dropped_notice: String::new(),
        };
        let event = PersonalEvent { id: "pe-1".into(), request_id: "req-1".into(), source: EventSource::Human { text: "Hi".into(), view_context: None }, received_at: 0, state: EventState::Done, attempts: 1, error: None, spend_approved: false, computer_started: false, admin_started:false, saved_reply: Some(prepared) };
        let assistant: PersonalAssistant = serde_json::from_value(serde_json::json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        let mut assistant = assistant;
        assistant.events = vec![event];
        // Internal round-trip preserves saved_reply
        let bytes = serde_json::to_vec(&assistant).unwrap();
        let restored: PersonalAssistant = serde_json::from_slice(&bytes).unwrap();
        assert!(restored.events[0].saved_reply.is_some(), "internal personal-store round trip preserves prepared payload");
        // Outbound view omits it
        let view = PersonalAssistantView::from(&assistant);
        let view_json = serde_json::to_value(&view).unwrap();
        assert!(view_json["events"][0].get("savedReply").is_none() && view_json["events"][0].get("saved_reply").is_none(), "personal list/get/mutation responses must omit prepared payload");
        let changed_json=serde_json::to_value(crate::personal_settings::Changed {assistant:assistant.clone()}).unwrap();
        assert!(changed_json["assistant"]["events"][0].get("savedReply").is_none(),"mutation responses must use the private outbound view too");
        // Also ensure serialized view string does not contain reply text as private envelope marker? The text itself is okay as public sentence but saved_reply container must not appear.
        let view_str = serde_json::to_string(&view_json).unwrap();
        assert!(!view_str.contains("savedReply"), "outbound view must not contain savedReply field");
    }

    #[test]
    fn announcement_receipt_preserves_through_pruning() {
        let mut assistant: PersonalAssistant = serde_json::from_value(serde_json::json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        assistant.announcement_receipts.insert("ann-1".into(), AnnouncementReceipt { task_id: "task-1".into(), message_id: "pm-1".into() });
        // Pruning tasks should not drop receipts
        assistant.prune_tasks();
        assert!(assistant.announcement_receipts.contains_key("ann-1"), "permanent announcement receipts survive pruning");
    }

    #[test]
    fn personal_lock_serializes_same_folder_and_isolates_different_folders() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let base = std::env::temp_dir().join(format!("apex-personal-lock-test-{}-{stamp}", std::process::id()));
        let dir_a = base.join("host-a");
        let dir_b = base.join("host-b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_a.join("host-id"), "host-a\n").unwrap();
        std::fs::write(dir_b.join("host-id"), "host-b\n").unwrap();
        #[cfg(unix)]
        let alias_a = {
            let link = base.join("host-a-link");
            std::os::unix::fs::symlink(&dir_a, &link).unwrap();
            link
        };
        #[cfg(not(unix))]
        let alias_a = dir_a.join(".");

        let rt = tokio::runtime::Runtime::new().unwrap();
        let host_a1 = crate::Host::try_new(crate::HostPaths { data: dir_a.clone(), downloads: None }, rt.handle().clone()).unwrap();
        let host_a2 = crate::Host::try_new(crate::HostPaths { data: alias_a.clone(), downloads: None }, rt.handle().clone()).unwrap();
        let host_b = crate::Host::try_new(crate::HostPaths { data: dir_b.clone(), downloads: None }, rt.handle().clone()).unwrap();

        // Pre-creation canonical key matches across direct path and symlink/equivalent alias,
        // including for an uncreated leaf directory before and after creation.
        let key_before_a1 = canonical_personal_lock_key(host_a1.store().folder());
        let key_before_a2 = canonical_personal_lock_key(host_a2.store().folder());
        assert_eq!(key_before_a1, key_before_a2);
        assert_ne!(key_before_a1, canonical_personal_lock_key(host_b.store().folder()));
        let uncreated_direct = dir_a.join("uncreated-store");
        let uncreated_alias = alias_a.join("uncreated-store");
        let key_uncreated = canonical_personal_lock_key(&uncreated_direct);
        assert_eq!(key_uncreated, canonical_personal_lock_key(&uncreated_alias));
        std::fs::create_dir_all(&uncreated_direct).unwrap();
        assert_eq!(canonical_personal_lock_key(&uncreated_direct), key_uncreated);
        assert_eq!(canonical_personal_lock_key(&uncreated_alias), key_uncreated);

        let profile: ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "pa",
            "display_name": "Assistant",
            "backend": {"kind": "open_ai_compatible", "base_url": "http://127.0.0.1:9/v1", "model": "text"}
        })).unwrap();

        let a1 = host_a1.personal_create(CreateInput {
            name: "Alpha".into(), style: String::new(), folder: dir_a.to_string_lossy().into_owned(),
            profile: profile.clone(), workspace_version: None, look: None, projects: None,
            avatar_draft_id: None, avatar_generation_id: None, avatar_asset_id: None,
        }).unwrap();
        // Post-creation canonical key remains identical to pre-creation key.
        assert_eq!(canonical_personal_lock_key(host_a1.store().folder()), key_before_a1);
        assert_eq!(canonical_personal_lock_key(host_a2.store().folder()), key_before_a1);
        let b1 = host_b.personal_create(CreateInput {
            name: "Beta".into(), style: String::new(), folder: dir_b.to_string_lossy().into_owned(),
            profile, workspace_version: None, look: None, projects: None,
            avatar_draft_id: None, avatar_generation_id: None, avatar_asset_id: None,
        }).unwrap();

        // Holding folder A's lock blocks another Host on folder A (via alias),
        // while folder B proceeds without waiting.
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (same_done_tx, same_done_rx) = std::sync::mpsc::channel();
        let holder_folder = host_a1.store().folder().to_path_buf();
        let holder = std::thread::spawn(move || {
            let _guard = authority_guard(&holder_folder);
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let host_a2_clone = host_a2.clone();
        let a1_id = a1.id.clone();
        let same_waiter = std::thread::spawn(move || {
            let res = host_a2_clone.change_assistant(&a1_id, |a| {
                a.style = "serialized".into();
                Ok(())
            });
            let _ = same_done_tx.send(res);
        });

        // Different folder saves immediately while folder A is locked.
        let (diff_done_tx, diff_done_rx) = std::sync::mpsc::channel();
        let host_b_clone = host_b.clone();
        let b1_id = b1.id.clone();
        let diff_worker = std::thread::spawn(move || {
            let res = host_b_clone.change_assistant(&b1_id, |a| {
                a.style = "independent".into();
                Ok(())
            });
            let _ = diff_done_tx.send(res);
        });
        assert!(diff_done_rx.recv_timeout(Duration::from_secs(2)).expect("different folder must not block on folder A").is_ok());
        assert!(same_done_rx.recv_timeout(Duration::from_millis(80)).is_err(), "same folder via alias must wait while folder A lock is held");

        let _ = release_tx.send(());
        holder.join().unwrap();
        assert!(same_done_rx.recv_timeout(Duration::from_secs(5)).unwrap().is_ok());
        same_waiter.join().unwrap();
        diff_worker.join().unwrap();
        assert_eq!(host_a1.personal_get(&a1.id).unwrap().style, "serialized");
        assert_eq!(host_b.personal_get(&b1.id).unwrap().style, "independent");

        // Concurrent saves across two Host objects on the same folder never overlap or lose updates.
        let in_critical = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let mut joins = Vec::new();
        for i in 0..8 {
            let h = if i % 2 == 0 { host_a1.clone() } else { host_a2.clone() };
            let id = a1.id.clone();
            let active = in_critical.clone();
            let peak = max_concurrent.clone();
            joins.push(std::thread::spawn(move || {
                h.change_assistant(&id, |a| {
                    let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(cur, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(5));
                    a.counters.fact += 1;
                    active.fetch_sub(1, Ordering::SeqCst);
                    Ok(())
                }).unwrap();
            }));
        }
        for j in joins { j.join().unwrap(); }
        assert_eq!(max_concurrent.load(Ordering::SeqCst), 1);
        assert_eq!(host_a1.personal_get(&a1.id).unwrap().counters.fact, 8);

        // A panic while holding a folder lock releases it cleanly for subsequent callers.
        let panic_folder = host_a1.store().folder().to_path_buf();
        let panicked = std::thread::spawn(move || {
            let _guard = authority_guard(&panic_folder);
            panic!("simulated panic under personal lock");
        }).join();
        assert!(panicked.is_err());
        let (post_tx, post_rx) = std::sync::mpsc::channel();
        let after_folder = host_a1.store().folder().to_path_buf();
        let after = std::thread::spawn(move || {
            let _guard = authority_guard(&after_folder);
            let _ = post_tx.send(());
        });
        post_rx.recv_timeout(Duration::from_secs(2)).expect("lock must recover after holder panic");
        after.join().unwrap();

        let _ = std::fs::remove_dir_all(&base);
    }
}
