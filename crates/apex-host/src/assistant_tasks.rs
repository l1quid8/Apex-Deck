//! Durable assistant task records and the execution-thread ownership registry.
//!
//! This document is independent of `session.json`: task transitions are
//! small, serialized updates and cannot be overwritten by a stale UI session.

mod conversation_progress;
pub use conversation_progress::{TaskConversationProgress, TaskConversationEvent};

use crate::authority_file::VersionedDocument;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOwner {
    pub workspace_id: String,
    pub cwd: String,
    pub host_id: String,
    pub conversation_id: String,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDestination {
    pub thread_id: Option<String>,
    #[serde(default)]
    pub workers: Vec<String>,
    #[serde(default)]
    pub new_thread: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_thread_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanRequest {
    pub request_id: String,
    pub owner: TaskOwner,
    pub text: String,
    pub destination: Option<TaskDestination>,
}

/// Exact child preparation payload, retained independently of mutable task state.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoffPreparation {
    pub request_id: String,
    pub batch_id: String,
    pub owner: TaskOwner,
    pub revision: u64,
    pub original_request: String,
    pub brief: String,
    pub destination: TaskDestination,
    pub mode: TaskMode,
    pub review_criteria: Vec<String>,
    /// Present only for a personal delegation. Legacy handoffs omit it and
    /// keep their existing payload byte-for-byte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<AssistantLineage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HandoffReceipt {
    payload: HandoffPreparation,
    task_id: String,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Proposed,
    NeedsClarification,
    Queued,
    Running,
    NeedsYou,
    ReadyForReview,
    Applying,
    Done,
    Failed,
    Cancelled,
    Interrupted,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskMode {
    ReadOnly,
    InPlace,
    Isolated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// Provider-reported cost only. Estimates never count here.
    pub cost_micros: Option<u64>,
    /// Turns whose cost wasn't reported (or was only estimated). Absent in older saves.
    #[serde(default)]
    pub unknown_cost_turns: u64,
}

/// Shown on a task whose approval or question was open when the service restarted.
pub const RESTART_WAIT_NOTE: &str = "The service restarted while this waited for you. Choose Retry to run the step again.";

/// Whether a task with a spend limit must stop for the user: the reported
/// cost reached the limit, or some turn's cost is unknown and the user hasn't
/// accepted unknown cost for this task yet.
pub fn budget_hit(result_data: Option<&serde_json::Value>, usage: Option<&TaskUsage>) -> bool {
    let Some(limit) = result_data.and_then(|data| data["spendLimitMicros"].as_u64()) else { return false };
    let Some(usage) = usage else { return false };
    usage.cost_micros.is_some_and(|cost| cost >= limit)
        || (usage.unknown_cost_turns > 0 && result_data.is_none_or(|data| data["unknownCostAccepted"] != true))
}

/// What the task says when it stops at its limit.
pub fn budget_pause_text(result_data: Option<&serde_json::Value>, usage: Option<&TaskUsage>) -> &'static str {
    let limit = result_data.and_then(|data| data["spendLimitMicros"].as_u64());
    let over_reported = limit.is_some_and(|limit| usage.and_then(|usage| usage.cost_micros).is_some_and(|cost| cost >= limit));
    if over_reported {
        "Paused at the reported spend limit. Raise or remove the limit, then resume this task."
    } else {
        "This task has a spend limit, but its cost isn't reported, so it needs your OK to continue."
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAttempt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    pub number: u64,
    pub run_id: String,
    pub status: TaskStatus,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub review_revision: Option<u64>,
    pub usage: Option<TaskUsage>,
}

/// Optional only for legacy records. New personal delegations bind immutable owners.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssistantLineage {
    pub assistant: crate::personal_workspace::AssistantRef,
    pub project: crate::personal_workspace::ProjectRef,
    pub source_event_id: String,
    pub delegation_id: String,
}

/// Constructed only after the saved assistant and selected project have been
/// checked under the personal configuration lock. Never accepted from IPC.
pub(crate) struct StandingHandoffAuthority {
    pub policy_hash: String,
    pub worker_hash: String,
    pub budget_day: u64,
    pub remaining_budget_micros: Option<u64>,
    pub unknown_cost_accepted: bool,
    /// What the worker may not do without the user, from the Always ask list.
    pub always_ask: Vec<crate::alfred::policy::Ask>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DesiredState { #[default] Running, Paused, Cancelled }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason { Assistant, Manual }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TaskControl {
    #[serde(default)] pub desired_state: DesiredState,
    #[serde(default)] pub pause_reason: Option<PauseReason>,
    #[serde(default)] pub control_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementGate {
    pub announcement_id: String,
    pub assistant_id: String,
    pub source_event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at_ms: Option<u64>,
}

/// Verified remote provenance saved in the task's very first durable save
/// inside `prepare_handoff_authorized_gated`. No remote task may exist without it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTaskOrigin {
    pub job_id: String,
    pub link_id: String,
    pub content_hash: String,
    pub ceiling: crate::personal_remote::AlfredCeiling,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantTask {
    #[serde(flatten)]
    pub control: TaskControl,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<AssistantLineage>,
    /// Present only for tasks created from a verified remote job. Saved in the
    /// first durable save inside `prepare_handoff_authorized_gated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_origin: Option<RemoteTaskOrigin>,
    pub workspace_id: String,
    pub owner: TaskOwner,
    pub destination: Option<TaskDestination>,
    pub origin: TaskOrigin,
    pub original_request: String,
    pub brief: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub review_criteria: Vec<String>,
    pub parent_thread_id: Option<String>,
    pub execution_thread_id: Option<String>,
    #[serde(default)]
    pub workers: Vec<String>,
    #[serde(default)]
    pub attempts: Vec<TaskAttempt>,
    pub status: TaskStatus,
    pub result: Option<String>,
    pub result_data: Option<serde_json::Value>,
    pub revision: u64,
    pub mode: TaskMode,
    /// Absence means usage was not reported, rather than zero usage.
    pub usage: Option<TaskUsage>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    /// Reference-only gate for conversational handoff announcement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announcement_gate: Option<AnnouncementGate>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub conversation_progress: Option<TaskConversationProgress>,
    #[serde(default, skip_serializing_if="Vec::is_empty")]
    pub conversation_events: Vec<TaskConversationEvent>,
    /// Set only on a task imported from pre-provenance data. Never verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<crate::legacy_import::LegacyMarker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOrigin {
    HumanRequest,
    Proposal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionEntry {
    pub task_id: String,
    pub workspace_id: String,
    pub thread_id: String,
    pub mode: TaskMode,
    pub tombstoned_at_ms: Option<u64>,
}

impl ExecutionEntry {
    pub fn is_tombstoned(&self) -> bool {
        self.tombstoned_at_ms.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskErrorKind {
    NotFound,
    NotOwner,
    StaleRevision,
    InvalidTransition,
    RequestIdConflict,
    Tombstoned,
    InvalidRequest,
    Storage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskError {
    pub kind: TaskErrorKind,
    pub message: String,
}

impl TaskError {
    fn new(kind: TaskErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for TaskError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HumanRequestRecord {
    request_id: String,
    owner: TaskOwner,
    text: String,
    requested_destination: Option<TaskDestination>,
    task_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOutcome {
    pub status: TaskStatus,
    pub result: Option<String>,
    pub result_data: Option<serde_json::Value>,
    pub usage: Option<TaskUsage>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    version: u32,
    revision: u64,
    next_task_id: u64,
    next_run_id: u64,
    #[serde(default)]
    tasks: BTreeMap<String, AssistantTask>,
    #[serde(default)]
    requests: BTreeMap<String, HumanRequestRecord>,
    #[serde(default)]
    executions: BTreeMap<String, ExecutionEntry>,
    #[serde(default)]
    handoffs: BTreeMap<String, HandoffReceipt>,
    #[serde(default)]
    purged_tasks: BTreeMap<String, AssistantLineage>,
    /// Ownership survives deletion even for tasks predating assistant lineage.
    #[serde(default)]
    purged_task_owners: BTreeMap<String, TaskOwner>,
    /// The one legacy source this ledger imported, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_import: Option<crate::legacy_import::LedgerImport>,
}

impl VersionedDocument for Document {
    const PRETTY: bool = true;
}

struct Inner {
    path: PathBuf,
    document: Mutex<Document>,
}

/// One host-local task ledger. Construct one instance per host data directory.
#[derive(Clone)]
pub struct AssistantTasks {
    inner: std::sync::Arc<Inner>,
}

impl AssistantTasks {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TaskError> {
        let path = path.as_ref().to_path_buf();
        let document = match Document::read_from(&path) {
            Ok(document) => document,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Document {
                version: 1,
                ..Document::default()
            },
            Err(e) => {
                return Err(TaskError::new(
                    TaskErrorKind::Storage,
                    format!("Could not read assistant tasks: {e}"),
                ));
            }
        };

        let store = Self {
            inner: std::sync::Arc::new(Inner {
                path,
                document: Mutex::new(document),
            }),
        };
        store.recover_interrupted()?;
        Ok(store)
    }

    /// Start empty when the root broker cannot serve this UI, or when the
    /// installed build is not the one the broker pinned. See
    /// `ProjectMemory::unavailable` for why startup degrades instead of failing.
    pub fn unavailable(path: impl AsRef<Path>) -> Self {
        crate::authority_file::close(path.as_ref());
        Self {
            inner: std::sync::Arc::new(Inner {
                path: path.as_ref().to_path_buf(),
                document: Mutex::new(Document {
                    version: 1,
                    ..Document::default()
                }),
            }),
        }
    }

    /// Copy only summary fields. A status request must not clone execution logs or output.
    pub(crate) fn alfred_jobs(&self, assistant: &crate::personal::PersonalAssistant, at: u64, needs: &[crate::alfred::home::HomeNeed]) -> Vec<crate::alfred::home::Job> {
        let document = self.inner.document.lock().unwrap();
        let mut jobs: Vec<_> = document.tasks.values().filter(|t| !is_deleted(t)
            && t.result_data.as_ref().is_none_or(|data| data["archivedAtMs"].is_null())
            && t.lineage.as_ref().is_some_and(|l| l.assistant.assistant_id == assistant.id && l.assistant.host_id == assistant.host_id)
            && t.announcement_gate.as_ref().is_none_or(|gate| gate.released_at_ms.is_some()))
            .filter_map(|t| crate::alfred::home::Job::from_task(t, at, needs)).collect();
        jobs.sort_by_key(|j| (!j.needs_you, std::cmp::Reverse(j.at)));
        jobs
    }

    pub fn list(&self, workspace_id: Option<&str>) -> Result<Vec<AssistantTask>, TaskError> {
        let document = self.inner.document.lock().unwrap();
        Ok(document
            .tasks
            .values()
            .filter(|t| workspace_id.is_none_or(|id| id == t.workspace_id))
            .cloned()
            .collect())
    }

    pub fn get(&self, task_id: &str) -> Result<Option<AssistantTask>, TaskError> {
        Ok(self
            .inner
            .document
            .lock()
            .unwrap()
            .tasks
            .get(task_id)
            .cloned())
    }

    /// A preflighted startup correction is still only a proposal. The same id,
    /// source, project, mode and criteria survive; approval must target its new revision.
    pub(crate) fn revise_startup(&self, id: &str, revision: u64, owner: &TaskOwner, destination: TaskDestination, preflight: serde_json::Value, monitor_revision: u64) -> Result<AssistantTask, TaskError> {
        let mut document=self.inner.document.lock().unwrap();let before=document.clone();
        let task=document.tasks.get_mut(id).ok_or_else(||TaskError::new(TaskErrorKind::NotFound,"Task not found."))?;
        check_owner_revision(task,revision,owner)?;
        if !matches!(task.status,TaskStatus::NeedsYou|TaskStatus::Proposed) || !task.attempts.is_empty() || task.result_data.as_ref().is_none_or(|data|(data["startup"].is_null() && !data["startupPreflight"].is_object()) || data["leaseHeld"]==true) {return Err(TaskError::new(TaskErrorKind::InvalidTransition,"Only blocked startup before execution can receive a revised worker plan."));}
        let data=task.result_data.get_or_insert_with(||serde_json::json!({}));
        let previous=serde_json::json!({"startup":data["startup"],"result":task.result,"workers":task.workers,"destination":task.destination});
        let history=data.as_object_mut().unwrap().entry("previousStartup").or_insert_with(||serde_json::json!([]));
        if let Some(history)=history.as_array_mut(){history.push(previous);}
        data["startup"]=serde_json::Value::Null;data["startupPreflight"]=preflight;data["humanApproved"]=serde_json::json!(false);data["monitorRevision"]=serde_json::json!(monitor_revision);
        data["workerProfiles"]=serde_json::json!([]);data["mode"]=serde_json::json!(task.mode);
        task.workers=destination.workers.clone();task.parent_thread_id=destination.thread_id.clone();task.destination=Some(destination);task.result=None;task.status=TaskStatus::Proposed;task.revision+=1;task.updated_at_ms=now_ms();
        let result=task.clone();save_mutation(&self.inner,&mut document,before)?;Ok(result)
    }

    /// Delete is a presentation lifecycle after cancellation has settled. Restore never
    /// changes status, grants, approved scope or the execution registry.
    pub(crate) fn lifecycle(&self, id: &str, revision: u64, owner: &TaskOwner, restore: bool) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if &task.owner != owner || task.revision != revision { return Err(TaskError::new(TaskErrorKind::StaleRevision, "Task ownership or revision is stale.")); }
        if !matches!(task.status, TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Interrupted) { return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Cancel this task before deleting it.")); }
        let data = task.result_data.get_or_insert_with(|| serde_json::json!({}));
        if restore {
            if data["deletedAtMs"].is_null() { return Err(TaskError::new(TaskErrorKind::InvalidTransition, "This task is not deleted.")); }
            data.as_object_mut().ok_or_else(|| TaskError::new(TaskErrorKind::Storage, "Malformed task metadata."))?.remove("deletedAtMs");
        } else { data["deletedAtMs"] = serde_json::json!(now_ms()); }
        task.revision += 1; task.updated_at_ms = now_ms();
        let result = task.clone(); save_mutation(&self.inner, &mut document, before)?; Ok(result)
    }

    /// Remove user-visible content while retaining request/handoff receipts and
    /// execution ownership tombstones. Replaying an old receipt cannot recreate work.
    pub(crate) fn purge_deleted(&self, assistant: &crate::personal_workspace::AssistantRef, expected: &[String]) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let ids: std::collections::BTreeSet<_> = document.tasks.values().filter(|task| task.lineage.as_ref().is_some_and(|lineage| &lineage.assistant == assistant) && task.result_data.as_ref().is_some_and(|data| data["deletedAtMs"].is_number())).map(|task|task.id.clone()).collect();
        if ids != expected.iter().cloned().collect() || ids.len() != expected.len() { return Err(TaskError::new(TaskErrorKind::StaleRevision, "Deleted tasks changed. Review the new exact count before emptying.")); }
        for id in &ids {
            let task = &document.tasks[id];
            ensure_purge_settled(task)?;
        }
        for id in &ids { if let Some(lineage)=document.tasks.get(id).and_then(|task|task.lineage.clone()) {document.purged_tasks.insert(id.clone(),lineage);} document.tasks.remove(id); }
        for entry in document.executions.values_mut().filter(|entry| ids.contains(&entry.task_id)) { entry.tombstoned_at_ms.get_or_insert(now_ms()); }
        save_mutation(&self.inner, &mut document, before)
    }

    /// Validate the entire confirmed set before removing anything. No worker,
    /// checkout, notebook or conversation storage is touched by this operation.
    pub(crate) fn purge_exact(&self, expected: &[(String, u64, TaskOwner)], assistant: Option<&crate::personal_workspace::AssistantRef>) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let ids: std::collections::BTreeSet<_> = expected.iter().map(|(id, _, _)| id.clone()).collect();
        if expected.is_empty() || ids.len() != expected.len() {
            return Err(TaskError::new(TaskErrorKind::InvalidRequest, "Confirm a nonempty set of distinct tasks."));
        }
        for (id, revision, owner) in expected {
            let task = document.tasks.get(id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
            if &task.owner != owner || task.revision != *revision {
                return Err(TaskError::new(TaskErrorKind::StaleRevision, "Task ownership or revision changed. Refresh before deleting."));
            }
            if assistant.is_some_and(|a| !task.lineage.as_ref().is_some_and(|lineage| &lineage.assistant == a)) {
                return Err(TaskError::new(TaskErrorKind::NotOwner, "Task belongs to a different assistant or machine."));
            }
            ensure_purge_settled(task)?;
        }
        let before = document.clone();
        for id in &ids {
            let task = document.tasks.remove(id).unwrap();
            document.purged_task_owners.insert(id.clone(), task.owner);
            if let Some(lineage) = task.lineage { document.purged_tasks.insert(id.clone(), lineage); }
        }
        for entry in document.executions.values_mut().filter(|entry| ids.contains(&entry.task_id)) {
            entry.tombstoned_at_ms.get_or_insert(now_ms());
        }
        save_mutation(&self.inner, &mut document, before)
    }

    pub(crate) fn purged_for_assistant(&self, assistant: &crate::personal_workspace::AssistantRef) -> Vec<String> {
        self.inner.document.lock().unwrap().purged_tasks.iter().filter(|(_,lineage)|&lineage.assistant==assistant).map(|(id,_)|id.clone()).collect()
    }

    /// Keep the source revision stable until a notebook snapshot/receipt is durable.
    /// Lock order for callers: personal document, task ledger, then project memory.
    pub(crate) fn with_task<T>(&self, id: &str, inspect: impl FnOnce(&AssistantTask) -> Result<T, String>) -> Result<T, String> {
        let document = self.inner.document.lock().unwrap();
        let task = document.tasks.get(id).ok_or("Task not found.")?;
        inspect(task)
    }

    pub fn snapshot_revision(&self) -> u64 {
        self.inner.document.lock().unwrap().revision
    }

    /// Persist a human request. A missing validated destination is clarification-only.
    /// Repeating a request ID with the same owner, text and originally requested destination is idempotent.
    pub fn submit_human_request(
        &self,
        request: HumanRequest,
        brief: String,
        validated_destination: Option<TaskDestination>,
    ) -> Result<AssistantTask, TaskError> {
        if request.request_id.trim().is_empty() || request.text.trim().is_empty() {
            return Err(TaskError::new(
                TaskErrorKind::InvalidRequest,
                "A request ID and request text are required.",
            ));
        }
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        if document.handoffs.contains_key(&request.request_id) { return Err(TaskError::new(TaskErrorKind::RequestIdConflict, "Request ID already belongs to a prepared handoff.")); }
        if let Some(saved) = document.requests.get(&request.request_id) {
            let same = saved.owner == request.owner
                && saved.text == request.text
                && saved.requested_destination == request.destination;
            if !same {
                return Err(TaskError::new(
                    TaskErrorKind::RequestIdConflict,
                    "That request ID was already used with a different request scope.",
                ));
            }
            return document.tasks.get(&saved.task_id).cloned().ok_or_else(|| {
                TaskError::new(
                    TaskErrorKind::Storage,
                    "The task for this request is missing.",
                )
            });
        }
        let task = make_task(
            &mut document,
            request.owner.clone(),
            validated_destination.clone(),
            TaskOrigin::HumanRequest,
            request.text.clone(),
            brief,
            if validated_destination.is_some() {
                TaskStatus::Queued
            } else {
                TaskStatus::NeedsClarification
            },
        );
        document.requests.insert(
            request.request_id.clone(),
            HumanRequestRecord {
                request_id: request.request_id,
                owner: request.owner,
                text: request.text,
                requested_destination: request.destination,
                task_id: task.id.clone(),
            },
        );
        save_mutation(&self.inner, &mut document, before)?;
        Ok(task)
    }

    #[cfg(test)]
    pub(crate) fn set_status_for_test(&self, id: &str, status: TaskStatus) {
        let mut document = self.inner.document.lock().unwrap();
        let task = document.tasks.get_mut(id).unwrap();
        task.status = status;
        task.control.desired_state = DesiredState::Running;
        task.revision += 1;
    }

    pub(crate) fn handoff_for_request(&self, id: &str) -> Result<Option<(HandoffPreparation, AssistantTask)>, TaskError> {
        let document = self.inner.document.lock().unwrap();
        let Some(receipt) = document.handoffs.get(id) else { return Ok(None) };
        let task = document.tasks.get(&receipt.task_id).cloned().ok_or_else(|| TaskError::new(TaskErrorKind::Storage, "Delegation receipt has no task."))?;
        Ok(Some((receipt.payload.clone(), task)))
    }

    pub fn prepared_handoff(&self, input: &HandoffPreparation) -> Result<Option<AssistantTask>, TaskError> {
        let document = self.inner.document.lock().unwrap();
        handoff_receipt(&document, input)
    }

    /// Receipt, proposal and batch metadata share one durable ledger mutation.
    pub fn prepare_handoff(&self, input: HandoffPreparation) -> Result<AssistantTask, TaskError> {
        self.prepare_handoff_authorized(input, None)
    }

    /// Standing authority and the queued task are committed together; a crash
    /// cannot leave an apparent human approval or an intermediate proposal.
    pub(crate) fn prepare_handoff_authorized(&self, input: HandoffPreparation, authority: Option<StandingHandoffAuthority>) -> Result<AssistantTask, TaskError> {
        self.prepare_handoff_authorized_gated(input, authority, None, vec![])
    }

    /// The first durable task record already carries its announcement barrier
    /// and selected worker profiles. There is no redispatch-visible ungated save.
    pub(crate) fn prepare_handoff_authorized_gated(&self, input: HandoffPreparation, authority: Option<StandingHandoffAuthority>, gate: Option<AnnouncementGate>, worker_profiles: Vec<apex_core::ParticipantConfig>) -> Result<AssistantTask, TaskError> {
        self.prepare_handoff_authorized_gated_with_remote(input, authority, gate, worker_profiles, None)
    }

    /// Variant of `prepare_handoff_authorized_gated` that also commits verified
    /// remote provenance (`job_id`, `link_id`, `content_hash`, `ceiling`) in the
    /// very first durable save so no remote task can ever exist without them.
    pub(crate) fn prepare_handoff_authorized_gated_with_remote(&self, input: HandoffPreparation, authority: Option<StandingHandoffAuthority>, gate: Option<AnnouncementGate>, worker_profiles: Vec<apex_core::ParticipantConfig>, remote_origin: Option<RemoteTaskOrigin>) -> Result<AssistantTask, TaskError> {
        if let Some(remote) = &remote_origin {
            if remote.job_id.is_empty()
                || remote.job_id != input.request_id
                || remote.link_id.is_empty()
                || remote.content_hash.is_empty()
                || input.lineage.is_none()
            {
                return Err(TaskError::new(
                    TaskErrorKind::InvalidRequest,
                    "Remote task creation requires verified job id, link id, content hash, and lineage.",
                ));
            }
        }
        let mut document = self.inner.document.lock().unwrap();
        if let Some(task) = handoff_receipt(&document, &input)? {
            if let Some(expected) = &gate {
                if task.announcement_gate.as_ref().is_none_or(|saved| !same_announcement_source(saved, expected)) {
                    return Err(TaskError::new(TaskErrorKind::RequestIdConflict, "Announcement source does not match the saved task."));
                }
            }
            if let Some(expected) = &remote_origin {
                if task.remote_origin.as_ref().is_none_or(|saved| {
                    saved.job_id != expected.job_id
                        || saved.link_id != expected.link_id
                        || saved.content_hash != expected.content_hash
                }) {
                    return Err(TaskError::new(
                        TaskErrorKind::RequestIdConflict,
                        "Remote origin does not match the saved task.",
                    ));
                }
            } else if task.remote_origin.is_some() {
                return Err(TaskError::new(
                    TaskErrorKind::RequestIdConflict,
                    "Request ID already belongs to a remote task.",
                ));
            }
            return Ok(task);
        }
        if document.requests.contains_key(&input.request_id) {
            return Err(TaskError::new(TaskErrorKind::RequestIdConflict, "Request ID already belongs to a human request."));
        }
        let remaining = if let Some(remote) = &remote_origin {
            let lineage = input.lineage.as_ref().ok_or_else(|| {
                TaskError::new(
                    TaskErrorKind::InvalidRequest,
                    "Remote delegation needs verified assistant lineage.",
                )
            })?;
            let daily_remaining = match (remote.ceiling.daily_limit_micros, remote.ceiling.budget_day) {
                (Some(daily), Some(day)) => {
                    let committed = standing_budget_committed(&document, &lineage.assistant, day, None);
                    Some(daily.saturating_sub(committed))
                }
                (Some(daily), None) => Some(daily),
                (None, _) => None,
            };
            match (remote.ceiling.spend_limit_micros, daily_remaining) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            }
        } else if let Some(authority) = &authority {
            let lineage = input.lineage.as_ref().ok_or_else(||TaskError::new(TaskErrorKind::InvalidRequest,"Standing delegation needs verified assistant lineage."))?;
            authority.remaining_budget_micros.map(|available| available.saturating_sub(standing_budget_committed(&document, &lineage.assistant, authority.budget_day, None)))
        } else { None };
        if remaining == Some(0) { return Err(TaskError::new(TaskErrorKind::InvalidRequest,"The remaining daily budget is exhausted or reserved by another delegated task.")); }
        let before = document.clone();
        let status = if authority.is_some() {TaskStatus::Queued} else {TaskStatus::Proposed};
        let mut task = make_task(&mut document, input.owner.clone(), Some(input.destination.clone()), TaskOrigin::Proposal, input.original_request.clone(), input.brief.clone(), status);
        task.mode = input.mode;
        task.review_criteria = input.review_criteria.clone();
        task.result_data = Some(serde_json::json!({"batchId":input.batch_id,"requestId":input.request_id,"monitorRevision":input.revision,"mode":input.mode,"checks":[],"taskHistory":[{"kind":"request","text":input.original_request}]}));
        task.lineage = input.lineage.clone();
        task.remote_origin = remote_origin.clone();
        task.announcement_gate = gate;
        if !worker_profiles.is_empty() { task.result_data.as_mut().unwrap()["workerProfiles"] = serde_json::json!(worker_profiles); }
        if let Some(context) = &input.context { task.result_data.as_mut().unwrap()["delegationContext"] = context.clone(); }
        if let Some(remote) = &remote_origin {
            let data = task.result_data.as_mut().unwrap();
            if let Some(day) = remote.ceiling.budget_day {
                data["budgetDay"] = serde_json::json!(day);
            }
            if let Some(limit) = remaining {
                data["spendLimitMicros"] = serde_json::json!(limit);
                data["unknownCostAccepted"] = serde_json::json!(remote.ceiling.unknown_cost_ok);
            }
        }
        if let Some(authority) = authority {
            let data = task.result_data.as_mut().unwrap();
            data["standingTrust"] = serde_json::json!(true);
            data["humanApproved"] = serde_json::json!(false);
            data["standingTrustPolicy"] = serde_json::json!(authority.policy_hash);
            data["standingWorkerHash"] = serde_json::json!(authority.worker_hash);
            data["budgetDay"] = serde_json::json!(authority.budget_day);
            data["spendLimitMicros"] = serde_json::json!(remaining);
            data["unknownCostAccepted"] = serde_json::json!(authority.unknown_cost_accepted);
            data["alwaysAsk"] = serde_json::json!(authority.always_ask);
        } else if let Some(asks) = remote_origin.as_ref().and_then(|remote| remote.ceiling.always_ask.as_ref()) {
            // A person here may start it, and its worker must still know what to ask about.
            task.result_data.as_mut().unwrap()["alwaysAsk"] = serde_json::json!(asks);
        }
        document.tasks.insert(task.id.clone(), task.clone());
        document.handoffs.insert(input.request_id.clone(), HandoffReceipt { payload: input, task_id: task.id.clone() });
        save_mutation(&self.inner, &mut document, before)?;
        Ok(task)
    }

    /// Demote an unstarted standing-trust queued remote job back to a proposal
    /// when its project permission moved from Full to Ask before start.
    pub(crate) fn demote_queued_remote_to_proposal(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        reason: &str,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(task, expected_revision, owner)?;
        if task.remote_origin.is_none()
            || task.status != TaskStatus::Queued
            || !task.attempts.is_empty()
            || task
                .result_data
                .as_ref()
                .is_none_or(|data| data["standingTrust"] != true || data["humanApproved"] == true)
        {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                "Only an unstarted standing-trust remote job can become a proposal.",
            ));
        }
        task.status = TaskStatus::Proposed;
        let next_plan = plan_version(task) + 1;
        let next_thread = thread_generation(task) + 1;
        // A thread prepared for the start that no longer holds has that start's agents,
        // folder and access. The next start makes its own.
        let prepared = task.execution_thread_id.take();
        if let Some(data) = task
            .result_data
            .as_mut()
            .and_then(serde_json::Value::as_object_mut)
        {
            data.insert("standingTrust".into(), serde_json::json!(false));
            data.insert("humanApproved".into(), serde_json::json!(false));
            data.insert("planVersion".into(), serde_json::json!(next_plan));
            data.insert("threadGeneration".into(), serde_json::json!(next_thread));
            data.insert("leaseHeld".into(), serde_json::json!(false));
            for key in ["standingTrustPolicy", "standingWorkerHash", "startProblem", "startup", "isolatedSetup", "cargoTargetDir", "workerReadiness"] {
                data.remove(key);
            }
        }
        task.result = Some(reason.to_owned());
        task.revision += 1;
        task.updated_at_ms = now_ms();
        let out = task.clone();
        if let Some(prepared) = prepared {
            document.executions.remove(&prepared);
        }
        save_mutation(&self.inner, &mut document, before)?;
        Ok(out)
    }

    pub(crate) fn standing_budget_available(&self, task: &AssistantTask, day: u64, available: u64) -> bool {
        let Some(lineage) = &task.lineage else {return false};
        let document = self.inner.document.lock().unwrap();
        let committed = standing_budget_committed(&document, &lineage.assistant, day, Some(&task.id));
        task.result_data.as_ref().and_then(|data|data["spendLimitMicros"].as_u64())
            .is_some_and(|limit|limit > 0 && limit <= available.saturating_sub(committed))
    }

    /// What is left of `daily` on `day` for `task`, beside this owner's other jobs.
    pub(crate) fn left_of_day(&self, task: &AssistantTask, day: u64, daily: u64) -> u64 {
        let Some(lineage) = &task.lineage else { return 0 };
        let document = self.inner.document.lock().unwrap();
        daily.saturating_sub(standing_budget_committed(&document, &lineage.assistant, day, Some(&task.id)))
    }

    pub(crate) fn standing_spent_or_reserved(&self, assistant: &crate::personal_workspace::AssistantRef, day: u64) -> u64 {
        standing_budget_committed(&self.inner.document.lock().unwrap(), assistant, day, None)
    }

    /// Change the saved terms of this assistant's standing handoffs that haven't started.
    fn change_queued_standing(&self, assistant: &crate::personal_workspace::AssistantRef, change: impl Fn(&crate::personal_workspace::ProjectRef, &mut serde_json::Value) -> bool) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let mut changed = false;
        for task in document.tasks.values_mut().filter(|task| task.status == TaskStatus::Queued && task.attempts.is_empty()) {
            let Some(lineage) = task.lineage.as_ref().filter(|lineage| &lineage.assistant == assistant) else { continue };
            let Some(data) = task.result_data.as_mut().filter(|data| data["standingTrust"] == true) else { continue };
            changed |= change(&lineage.project, data);
        }
        if changed { save_mutation(&self.inner, &mut document, before)?; }
        Ok(())
    }

    /// Handoffs saved under `earlier` move to the policy hash that means the same now.
    pub(crate) fn carry_standing(&self, assistant: &crate::personal_workspace::AssistantRef, earlier: &str, now: impl Fn(&crate::personal_workspace::ProjectRef) -> String, always_ask: &[crate::alfred::policy::Ask]) -> Result<(), TaskError> {
        self.change_queued_standing(assistant, |project, data| {
            if data["standingTrustPolicy"].as_str() != Some(earlier) { return false; }
            data["standingTrustPolicy"] = serde_json::json!(now(project));
            data["alwaysAsk"] = serde_json::json!(always_ask);
            true
        })
    }

    pub(crate) fn withdraw_unknown_cost(&self, assistant: &crate::personal_workspace::AssistantRef) -> Result<(), TaskError> {
        self.change_queued_standing(assistant, |_, data| {
            let accepted = data["unknownCostAccepted"] == true;
            if accepted { data["unknownCostAccepted"] = serde_json::json!(false); }
            accepted
        })
    }

    pub(crate) fn hold_standing_queue(&self, current: &AssistantTask, reason: &str) -> Result<AssistantTask, TaskError> {
        let mut document=self.inner.document.lock().unwrap();let before=document.clone();
        let task=document.tasks.get_mut(&current.id).ok_or_else(||TaskError::new(TaskErrorKind::NotFound,"Task not found."))?;
        check_owner_revision(task,current.revision,&current.owner)?;
        if task.status!=TaskStatus::Queued || !task.attempts.is_empty() || task.result_data.as_ref().is_none_or(|data|data["standingTrust"]!=true) {
            return Err(TaskError::new(TaskErrorKind::InvalidTransition,"Only an unstarted standing delegation can wait for a provider cost."));
        }
        if task.result.as_deref()==Some(reason) {return Ok(task.clone())}
        task.result=Some(reason.into());task.updated_at_ms=now_ms();
        let held=task.clone();save_mutation(&self.inner,&mut document,before)?;Ok(held)
    }

    /// Proactive proposals never dispatch until separately authorized.
    pub fn create_proposal(
        &self,
        owner: TaskOwner,
        original_request: String,
        brief: String,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = make_task(
            &mut document,
            owner,
            None,
            TaskOrigin::Proposal,
            original_request,
            brief,
            TaskStatus::Proposed,
        );
        save_mutation(&self.inner, &mut document, before)?;
        Ok(task)
    }

    /// Compare-and-set a task state; actions require both the owning scope and current revision.
    pub fn transition(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        status: TaskStatus,
        result: Option<String>,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(&current, expected_revision, owner)?;
        if !allowed(current.status, status) {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                format!(
                    "Cannot move a task from {:?} to {:?}.",
                    current.status, status
                ),
            ));
        }
        let task = document.tasks.get_mut(task_id).unwrap();
        task.status = status;
        // Back in the queue: a retry, so a wait for the checkout is a new one.
        if status == TaskStatus::Queued { forget_checkout_wait(task); }
        task.result = result;
        task.updated_at_ms = now_ms();
        task.revision += 1;
        if let Some(attempt) = task.attempts.last_mut() {
            attempt.review_revision =
                (status == TaskStatus::ReadyForReview).then_some(task.revision);
            if matches!(
                status,
                TaskStatus::NeedsYou
                    | TaskStatus::ReadyForReview
                    | TaskStatus::Applying
                    | TaskStatus::Done
                    | TaskStatus::Failed
                    | TaskStatus::Cancelled
                    | TaskStatus::Interrupted
            ) {
                attempt.status = status;
            }
            if matches!(
                status,
                TaskStatus::Done
                    | TaskStatus::Failed
                    | TaskStatus::Cancelled
                    | TaskStatus::Interrupted
            ) {
                attempt.finished_at_ms = Some(now_ms());
            }
        }
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Persist intent before signalling a live adapter. No checkpoint is implied.
    pub fn control(&self, id: &str, revision: u64, owner: &TaskOwner, desired: DesiredState, reason: Option<PauseReason>) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(task, revision, owner)?;
        if matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled | TaskStatus::Applying) {
            return Err(TaskError::new(TaskErrorKind::InvalidTransition, "This task cannot be paused or resumed."));
        }
        // Stopping a job ends its wait for the checkout.
        forget_checkout_wait(task);
        task.control.desired_state = desired;
        task.control.pause_reason = if desired == DesiredState::Paused { reason } else { None };
        task.control.control_revision += 1;
        task.revision += 1;
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Only an explicit revision-bound Retry may clear terminal cancellation.
    /// Persist Interrupted first, so a crash before the next attempt cannot
    /// turn this authorization into automatic queued dispatch.
    pub fn prepare_cancelled_retry(&self, id: &str, revision: u64, owner: &TaskOwner) -> Result<AssistantTask, TaskError> {
        self.reopen_from(id, revision, owner, &[TaskStatus::Cancelled], "Only a cancelled task can retry its cancellation.")
    }

    fn reopen_from(&self, id: &str, revision: u64, owner: &TaskOwner, from: &[TaskStatus], refusal: &str) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let result = reopen_in(&mut document, id, revision, owner, from, refusal)?;
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Begin one durable attempt. The generated run ID is unique and monotonic within this ledger.
    pub fn begin_attempt(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
    ) -> Result<(AssistantTask, String), TaskError> {
        self.claim_attempt(task_id, expected_revision, owner, false, |_| {})
    }

    /// `begin_attempt`, with what that attempt starts from saved in the same
    /// step. With `reopen`, the person came back to a job that was stopped or
    /// accepted: its earlier attempts stay. A refusal changes nothing, so no
    /// job is left half reopened.
    pub(crate) fn claim_attempt(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        reopen: bool,
        start: impl FnOnce(&mut serde_json::Value),
    ) -> Result<(AssistantTask, String), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let reopened = if reopen {
            reopen_in(&mut document, task_id, expected_revision, owner, &[TaskStatus::Cancelled, TaskStatus::Done], "Only a stopped or finished task can be reopened.")
                .map(|task| task.revision)
        } else {
            Ok(expected_revision)
        };
        let claimed = match reopened.and_then(|revision| begin_in(&mut document, task_id, revision, owner, start)) {
            Ok(claimed) => claimed,
            Err(error) => {
                *document = before;
                return Err(error);
            }
        };
        save_mutation(&self.inner, &mut document, before)?;
        Ok(claimed)
    }

    /// Take back an attempt whose worker never started, leaving the job as
    /// `before` has it: still stopped, finished or ready for review.
    pub(crate) fn withdraw_attempt(&self, before: &AssistantTask, run_id: &str) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let saved = document.clone();
        let task = document.tasks.get_mut(&before.id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if task.attempts.last().is_none_or(|attempt| attempt.run_id != run_id || attempt.finished_at_ms.is_some()) {
            return Err(TaskError::new(TaskErrorKind::StaleRevision, "This run no longer owns the task."));
        }
        let mut restored = before.clone();
        restored.revision = task.revision + 1;
        restored.control.control_revision = task.control.control_revision;
        restored.updated_at_ms = now_ms();
        *task = restored.clone();
        save_mutation(&self.inner, &mut document, saved)?;
        Ok(restored)
    }

    // Seven fields of one task detail write; they are all-or-nothing parts of
    // the same request.
    #[allow(clippy::too_many_arguments)]
    pub fn set_task_details(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        brief: String,
        evidence: Vec<String>,
        review_criteria: Vec<String>,
        workers: Vec<String>,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(&current, expected_revision, owner)?;
        let task = document.tasks.get_mut(task_id).unwrap();
        task.brief = brief;
        task.evidence = evidence;
        task.review_criteria = review_criteria;
        task.workers = workers;
        task.updated_at_ms = now_ms();
        task.revision += 1;
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Resolve a clarification in one durable compare-and-set: destination and task become queued together.
    pub fn set_destination(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        destination: TaskDestination,
        brief: String,
    ) -> Result<AssistantTask, TaskError> {
        self.set_destination_with(task_id, expected_revision, owner, destination, brief, |_| {})
    }

    /// `set_destination`, with the terms the person approved in the same save. A crash
    /// can't leave an approved job that would start with its earlier access.
    pub(crate) fn set_destination_with(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        destination: TaskDestination,
        brief: String,
        terms: impl FnOnce(&mut serde_json::Value),
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(&current, expected_revision, owner)?;
        if !matches!(
            current.status,
            TaskStatus::NeedsClarification | TaskStatus::Proposed
        ) {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                "This task cannot receive a destination in its current state.",
            ));
        }
        let task = document.tasks.get_mut(task_id).unwrap();
        task.destination = Some(destination.clone());
        if destination.thread_id.is_some() {
            task.parent_thread_id = destination.thread_id.clone();
        }
        task.workers = destination.workers.clone();
        task.brief = brief;
        task.status = TaskStatus::Queued;
        let next_plan = plan_version(task) + 1;
        let data = task.result_data.get_or_insert_with(||serde_json::json!({}));
        data["humanApproved"] = serde_json::json!(true);
        terms(data);
        data["planVersion"] = serde_json::json!(next_plan);
        task.mode = serde_json::from_value(data["mode"].clone()).unwrap_or(task.mode);
        task.updated_at_ms = now_ms();
        task.revision += 1;
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    pub fn set_usage(&self, task_id: &str, usage: TaskUsage) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        task.usage = Some(usage);
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Record metrics on both the task and its owning attempt without staling a user action.
    pub fn record_run_usage(
        &self,
        task_id: &str,
        run_id: &str,
        usage: TaskUsage,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        let attempt = task
            .attempts
            .last_mut()
            .filter(|attempt| attempt.run_id == run_id)
            .ok_or_else(|| {
                TaskError::new(
                    TaskErrorKind::StaleRevision,
                    "This run no longer owns the task.",
                )
            })?;
        attempt.usage = Some(usage.clone());
        task.usage = Some(usage);
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Add one provider event atomically. Missing metrics remain unknown.
    pub fn add_run_usage(&self, task_id: &str, run_id: &str, delta: TaskUsage) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(task_id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        let attempt = task.attempts.last_mut().filter(|a| a.run_id == run_id && a.finished_at_ms.is_none()).ok_or_else(|| TaskError::new(TaskErrorKind::StaleRevision, "This run no longer owns the task."))?;
        fn add(a: Option<u64>, b: Option<u64>) -> Option<u64> { match (a,b) { (None,None) => None, (a,b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))) } }
        let usage = attempt.usage.get_or_insert(TaskUsage { input_tokens: None, output_tokens: None, cost_micros: None, unknown_cost_turns: 0 });
        usage.input_tokens = add(usage.input_tokens, delta.input_tokens);
        usage.output_tokens = add(usage.output_tokens, delta.output_tokens);
        usage.cost_micros = add(usage.cost_micros, delta.cost_micros);
        usage.unknown_cost_turns = usage.unknown_cost_turns.saturating_add(delta.unknown_cost_turns);
        let total = task.usage.get_or_insert(TaskUsage { input_tokens: None, output_tokens: None, cost_micros: None, unknown_cost_turns: 0 });
        total.input_tokens = add(total.input_tokens, delta.input_tokens);
        total.output_tokens = add(total.output_tokens, delta.output_tokens);
        total.cost_micros = add(total.cost_micros, delta.cost_micros);
        total.unknown_cost_turns = total.unknown_cost_turns.saturating_add(delta.unknown_cost_turns);
        if budget_hit(task.result_data.as_ref(), task.usage.as_ref()) {
            task.result_data.get_or_insert_with(|| serde_json::json!({}))["budgetPaused"] = serde_json::json!(true);
        }
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    pub fn set_result_data(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        result_data: Option<serde_json::Value>,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(&current, expected_revision, owner)?;
        let requested_mode = result_data.as_ref().and_then(|data| data.get("mode")).map(|value| serde_json::from_value::<TaskMode>(value.clone())
            .map_err(|_| TaskError::new(TaskErrorKind::InvalidRequest, "Task execution mode is invalid."))).transpose()?;
        if requested_mode.is_some_and(|mode| mode != current.mode) && current.execution_thread_id.is_some() {
            return Err(TaskError::new(TaskErrorKind::InvalidTransition, "An existing execution thread cannot change its isolation mode."));
        }
        let task = document.tasks.get_mut(task_id).unwrap();
        if let Some(mode) = requested_mode { task.mode = mode; }
        task.result_data = result_data;
        task.updated_at_ms = now_ms();
        task.revision += 1;
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// The job has the checkout, so its wait is over.
    pub(crate) fn end_checkout_wait(&self, task_id: &str) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(task_id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if !forget_checkout_wait(task) { return Ok(()); }
        task.updated_at_ms = now_ms();
        task.revision += 1;
        save_mutation(&self.inner, &mut document, before)
    }

    /// Claim the one "Task started" line a task posts to its source thread.
    /// Says yes once.
    pub(crate) fn claim_source_line(&self, task_id: &str) -> Result<bool, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(task_id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        let data = task.result_data.get_or_insert_with(|| serde_json::json!({}));
        if data["sourceLinkPosted"] == true {
            return Ok(false);
        }
        data["sourceLinkPosted"] = serde_json::json!(true);
        task.updated_at_ms = now_ms();
        task.revision += 1;
        save_mutation(&self.inner, &mut document, before)?;
        Ok(true)
    }

    /// Track an approval wait on the same run without making an in-flight user action stale.
    pub fn set_run_waiting(
        &self,
        task_id: &str,
        run_id: &str,
        waiting: bool,
    ) -> Result<AssistantTask, TaskError> {
        self.set_run_wait_state(task_id, run_id, waiting, None)
    }

    pub fn set_run_waits(&self, task_id: &str, run_id: &str, approvals: Vec<serde_json::Value>, questions: Vec<serde_json::Value>) -> Result<AssistantTask, TaskError> {
        self.set_run_wait_state(task_id, run_id, !approvals.is_empty() || !questions.is_empty(), Some((approvals, questions)))
    }

    fn set_run_wait_state(&self, task_id: &str, run_id: &str, waiting: bool, waits: Option<(Vec<serde_json::Value>, Vec<serde_json::Value>)>) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if current
            .attempts
            .last()
            .is_none_or(|attempt| attempt.run_id != run_id || attempt.finished_at_ms.is_some())
        {
            return Err(TaskError::new(
                TaskErrorKind::StaleRevision,
                "This run no longer owns the task.",
            ));
        }
        let next = if waiting {
            TaskStatus::NeedsYou
        } else {
            TaskStatus::Running
        };
        if !matches!(current.status, TaskStatus::Running | TaskStatus::NeedsYou) {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                "The run is not in the expected approval state.",
            ));
        }
        let task = document.tasks.get_mut(task_id).unwrap();
        if let Some((approvals, questions)) = waits {
            let data = task.result_data.get_or_insert_with(|| serde_json::json!({}));
            data["pendingApprovals"] = serde_json::json!(approvals);
            data["pendingQuestions"] = serde_json::json!(questions);
        }
        task.status = next;
        task.updated_at_ms = now_ms();
        if let Some(attempt) = task.attempts.last_mut() {
            attempt.status = next;
        }
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Complete only the current run; a late completion from an older run cannot mutate a retry.
    pub fn finish_attempt(
        &self,
        task_id: &str,
        run_id: &str,
        mut outcome: TaskOutcome,
    ) -> Result<AssistantTask, TaskError> {
        if !matches!(
            outcome.status,
            TaskStatus::ReadyForReview | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::NeedsYou | TaskStatus::Interrupted
        ) {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                "That state is not a valid attempt outcome.",
            ));
        }
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        let attempt = current.attempts.last().ok_or_else(|| {
            TaskError::new(
                TaskErrorKind::StaleRevision,
                "This task has no active attempt.",
            )
        })?;
        if attempt.run_id != run_id || attempt.finished_at_ms.is_some()
            || !matches!(current.status, TaskStatus::Running | TaskStatus::NeedsYou)
        {
            return Err(TaskError::new(
                TaskErrorKind::StaleRevision,
                "This run no longer owns the task.",
            ));
        }
        // A live human wait already exposes NeedsYou. Settling a spend pause
        // in that same state must still close its owned run attempt.
        if !allowed(current.status, outcome.status)
            && !(current.status == TaskStatus::NeedsYou && outcome.status == TaskStatus::NeedsYou)
        {
            return Err(TaskError::new(
                TaskErrorKind::InvalidTransition,
                "This attempt cannot finish in that state.",
            ));
        }
        // A worker prepares its result outside this lock. Human notes and
        // limit changes may have arrived in the meantime; settle against the
        // current ledger rather than replacing those fields with its snapshot.
        let mut data = outcome.result_data.take().unwrap_or_else(|| serde_json::json!({}));
        if !data.is_object() { data = serde_json::json!({}); }
        if let Some(latest) = current.result_data.as_ref() {
            for key in ["spendLimitMicros", "queuedNotes", "unknownCostAccepted"] {
                if let Some(value) = latest.get(key) { data[key] = value.clone(); }
            }
            for key in ["pendingApprovals", "pendingQuestions"] {
                data[key] = latest.get(key).cloned().unwrap_or_else(|| serde_json::json!([]));
            }
            let mut history = latest["taskHistory"].as_array().cloned().unwrap_or_default();
            for entry in data["taskHistory"].as_array().into_iter().flatten() {
                if !history.contains(entry) { history.push(entry.clone()); }
            }
            history.sort_by_key(|entry| entry["atMs"].as_u64().unwrap_or(0));
            if history.len() > 200 { history.drain(..history.len() - 200); }
            if !history.is_empty() { data["taskHistory"] = serde_json::json!(history); }
        }
        let over_limit = budget_hit(Some(&data), current.usage.as_ref());
        if !matches!(outcome.status, TaskStatus::Cancelled | TaskStatus::Interrupted) && over_limit {
            outcome.status = TaskStatus::NeedsYou;
            data["budgetPaused"] = serde_json::json!(true);
            outcome.result = Some(budget_pause_text(Some(&data), current.usage.as_ref()).into());
        }
        outcome.result_data = (!data.as_object().is_some_and(|object| object.is_empty())).then_some(data);
        let task = document.tasks.get_mut(task_id).unwrap();
        task.status = outcome.status;
        task.result = outcome.result;
        task.result_data = outcome.result_data;
        if outcome.usage.is_some() {
            task.usage = outcome.usage.clone();
        }
        task.updated_at_ms = now_ms();
        task.revision += 1;
        let revision = task.revision;
        if let Some(attempt) = task.attempts.last_mut() {
            attempt.status = outcome.status;
            attempt.result = task.result.clone();
            if matches!(
                outcome.status,
                TaskStatus::ReadyForReview | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::NeedsYou | TaskStatus::Interrupted
            ) {
                attempt.finished_at_ms = Some(now_ms());
            }
            attempt.review_revision =
                (outcome.status == TaskStatus::ReadyForReview).then_some(revision);
            if outcome.usage.is_some() { attempt.usage = outcome.usage; }
        }
        conversation_progress::append_result(task, run_id);
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    pub fn bind_execution(
        &self,
        task_id: &str,
        expected_revision: u64,
        owner: &TaskOwner,
        thread_id: String,
        mode: TaskMode,
        result_data: Option<serde_json::Value>,
    ) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let current = document
            .tasks
            .get(task_id)
            .cloned()
            .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        check_owner_revision(&current, expected_revision, owner)?;
        if current.workspace_id != owner.workspace_id {
            return Err(TaskError::new(
                TaskErrorKind::NotOwner,
                "Execution thread belongs to a different workspace.",
            ));
        }
        if let Some(existing) = document.executions.get(&thread_id) {
            if existing.is_tombstoned() {
                return Err(TaskError::new(
                    TaskErrorKind::Tombstoned,
                    "This execution thread was deleted and cannot be reused.",
                ));
            }
            if existing.task_id == task_id
                && existing.workspace_id == owner.workspace_id
                && existing.mode == mode
                && current.execution_thread_id.as_deref() == Some(thread_id.as_str())
            {
                return Ok(current);
            }
            return Err(TaskError::new(
                TaskErrorKind::RequestIdConflict,
                "This thread is already owned by another task.",
            ));
        }
        document.executions.insert(
            thread_id.clone(),
            ExecutionEntry {
                task_id: task_id.into(),
                workspace_id: owner.workspace_id.clone(),
                thread_id: thread_id.clone(),
                mode,
                tombstoned_at_ms: None,
            },
        );
        let task = document.tasks.get_mut(task_id).unwrap();
        task.execution_thread_id = Some(thread_id);
        task.mode = mode;
        task.result_data = result_data;
        task.revision += 1;
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    pub fn tombstone_execution(&self, thread_id: &str) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let entry = document.executions.get_mut(thread_id).ok_or_else(|| {
            TaskError::new(TaskErrorKind::NotFound, "Execution thread not found.")
        })?;
        if entry.tombstoned_at_ms.is_none() {
            entry.tombstoned_at_ms = Some(now_ms());
        }
        save_mutation(&self.inner, &mut document, before)
    }

    #[cfg(test)]
    pub fn set_announcement_gate(&self, task_id: &str, gate: AnnouncementGate) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(task_id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if task.announcement_gate.is_some() {
            // idempotent if same announcement id
            if same_announcement_source(task.announcement_gate.as_ref().unwrap(), &gate) {
                return Ok(task.clone());
            }
            return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Task already has an announcement gate."));
        }
        if !task.attempts.is_empty() { return Err(TaskError::new(TaskErrorKind::InvalidTransition, "An announcement gate cannot be installed after execution starts.")); }
        task.announcement_gate = Some(gate);
        task.revision += 1;
        task.updated_at_ms = now_ms();
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    #[cfg(test)]
    pub fn release_announcement_gate(&self, task_id: &str, released_at_ms: u64) -> Result<AssistantTask, TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let task = document.tasks.get_mut(task_id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
        if let Some(gate) = task.announcement_gate.as_mut() {
            if gate.released_at_ms.is_none() {
                gate.released_at_ms = Some(released_at_ms);
                task.revision += 1;
                task.updated_at_ms = now_ms();
            }
        }
        let result = task.clone();
        save_mutation(&self.inner, &mut document, before)?;
        Ok(result)
    }

    /// Caller holds the personal lock and has verified the permanent publication
    /// receipt. Bind its exact message and release in one task-ledger save.
    pub(crate) fn release_matching_announcement_gate(&self, task_id: &str, expected: &AnnouncementGate, message_id: &str, at: u64) -> Result<AssistantTask, TaskError> {
        let mut document=self.inner.document.lock().unwrap();let before=document.clone();
        let task=document.tasks.get_mut(task_id).ok_or_else(||TaskError::new(TaskErrorKind::NotFound,"Task not found."))?;
        let gate=task.announcement_gate.as_ref().ok_or_else(||TaskError::new(TaskErrorKind::InvalidTransition,"Announcement gate is missing."))?;
        if !same_announcement_source(gate,expected) || gate.message_id.as_deref().is_some_and(|saved| saved!=message_id) || message_id.is_empty() {
            return Err(TaskError::new(TaskErrorKind::RequestIdConflict,"Publication does not match the announcement source."));
        }
        if task.control.desired_state!=DesiredState::Running || !matches!(task.status,TaskStatus::Queued|TaskStatus::Proposed) { return Ok(task.clone()); }
        let gate=task.announcement_gate.as_mut().unwrap();
        if gate.released_at_ms.is_none() {gate.message_id=Some(message_id.into());gate.released_at_ms=Some(at);task.revision+=1;task.updated_at_ms=at;}
        let out=task.clone();save_mutation(&self.inner,&mut document,before)?;Ok(out)
    }

    /// Reply Stop and release share the personal-to-task lock order. Cancel all
    /// unstarted children, including a release saved just before a crash.
    pub(crate) fn cancel_unstarted_announcements(&self, assistant_id: &str, event_id: &str) -> Result<usize, TaskError> {
        let mut document=self.inner.document.lock().unwrap();let before=document.clone();let mut count=0;
        for task in document.tasks.values_mut().filter(|task| task.announcement_gate.as_ref().is_some_and(|g|g.assistant_id==assistant_id && g.source_event_id==event_id)) {
            if !task.attempts.is_empty() || matches!(task.status,TaskStatus::Cancelled|TaskStatus::Done|TaskStatus::Failed) {continue;}
            task.status=TaskStatus::Cancelled;task.control.desired_state=DesiredState::Cancelled;task.control.control_revision+=1;task.revision+=1;task.updated_at_ms=now_ms();task.result=Some("Reply stopped by you before project work started.".into());count+=1;
        }
        save_mutation(&self.inner,&mut document,before)?;Ok(count)
    }

    /// When this machine turns off a remote assistant, cancel every unstarted
    /// task owned by that remote assistant and mark any already-started task as
    /// detached so it carries on as an ordinary thread without reporting back.
    pub(crate) fn cancel_unstarted_for_remote_owner(
        &self,
        assistant: &crate::personal_workspace::AssistantRef,
        reason: &str,
    ) -> Result<(Vec<String>, Vec<String>, std::collections::BTreeSet<String>), TaskError> {
        self.cancel_unstarted_remote(assistant, reason, None)
    }

    /// The same for one project turned off, by workspace and folder. Work that already
    /// started there carries on and only tells the assistant when it has ended.
    pub(crate) fn cancel_unstarted_outside_projects(
        &self,
        assistant: &crate::personal_workspace::AssistantRef,
        allowed: &dyn Fn(&crate::personal_workspace::ProjectRef) -> bool,
        reason: &str,
    ) -> Result<(Vec<String>, std::collections::BTreeSet<String>), TaskError> {
        let (cancelled, _, workspaces) = self.cancel_unstarted_remote(assistant, reason, Some(allowed))?;
        Ok((cancelled, workspaces))
    }

    fn cancel_unstarted_remote(
        &self,
        assistant: &crate::personal_workspace::AssistantRef,
        reason: &str,
        still_allowed: Option<&dyn Fn(&crate::personal_workspace::ProjectRef) -> bool>,
    ) -> Result<(Vec<String>, Vec<String>, std::collections::BTreeSet<String>), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let at = now_ms();
        let mut cancelled = Vec::new();
        let mut detached = Vec::new();
        let mut workspaces = std::collections::BTreeSet::new();
        for task in document.tasks.values_mut().filter(|task| {
            task.lineage
                .as_ref()
                .is_some_and(|lineage| {
                    lineage.assistant == *assistant
                        && still_allowed.is_none_or(|allowed| !allowed(&lineage.project))
                })
        }) {
            if matches!(
                task.status,
                TaskStatus::Done | TaskStatus::Cancelled | TaskStatus::Failed | TaskStatus::Interrupted
            ) || (still_allowed.is_some() && !task.attempts.is_empty())
            {
                continue;
            }
            if task.attempts.is_empty() {
                task.status = TaskStatus::Cancelled;
                task.control.desired_state = DesiredState::Cancelled;
                task.control.control_revision += 1;
                task.revision += 1;
                task.updated_at_ms = at;
                task.result = Some(reason.to_owned());
                cancelled.push(task.id.clone());
                workspaces.insert(task.workspace_id.clone());
            } else {
                let data = task.result_data.get_or_insert_with(|| serde_json::json!({}));
                if !data.is_object() {
                    *data = serde_json::json!({});
                }
                if data["remoteDetached"].as_bool() != Some(true) {
                    data["remoteDetached"] = serde_json::json!(true);
                    data["remoteDetachedAtMs"] = serde_json::json!(at);
                    task.revision += 1;
                    task.updated_at_ms = at;
                }
                detached.push(task.id.clone());
                workspaces.insert(task.workspace_id.clone());
            }
        }
        if !cancelled.is_empty() || !detached.is_empty() {
            save_mutation(&self.inner, &mut document, before)?;
        }
        Ok((cancelled, detached, workspaces))
    }



    pub fn execution(&self, thread_id: &str) -> Result<Option<ExecutionEntry>, TaskError> {
        Ok(self
            .inner
            .document
            .lock()
            .unwrap()
            .executions
            .get(thread_id)
            .cloned())
    }

    pub fn list_executions(&self, workspace_id: Option<&str>) -> Vec<ExecutionEntry> {
        self.inner
            .document
            .lock()
            .unwrap()
            .executions
            .values()
            .filter(|entry| workspace_id.is_none_or(|id| entry.workspace_id == id))
            .cloned()
            .collect()
    }

    pub fn recover_interrupted(&self) -> Result<(), TaskError> {
        let mut document = self.inner.document.lock().unwrap();
        let before = document.clone();
        let mut changed = false;
        for task in document.tasks.values_mut() {
            let open_attempt = task.attempts.last().is_some_and(|attempt| attempt.finished_at_ms.is_none());
            // Never started: nothing ran, so it stays queued and is dispatched again at startup.
            if task.status == TaskStatus::Queued && task.attempts.is_empty() {
                continue;
            }
            // Waiting on an approval or question: the in-memory channel died with the process,
            // but the review data is durable. Keep it waiting; Retry re-runs the step.
            if task.status == TaskStatus::NeedsYou && open_attempt && task.mode != TaskMode::Isolated {
                let data = task.result_data.get_or_insert_with(|| serde_json::json!({}));
                data["pendingApprovals"] = serde_json::json!([]);
                data["pendingQuestions"] = serde_json::json!([]);
                data["restartedWhileWaiting"] = serde_json::json!(true);
                task.result = Some(RESTART_WAIT_NOTE.into());
                task.revision += 1;
                task.updated_at_ms = now_ms();
                if let Some(attempt) = task.attempts.last_mut() {
                    attempt.status = TaskStatus::NeedsYou;
                    attempt.finished_at_ms = Some(now_ms());
                    attempt.review_revision = None;
                }
                changed = true;
                continue;
            }
            if matches!(task.status, TaskStatus::Queued | TaskStatus::Running | TaskStatus::Applying)
                || (task.status == TaskStatus::NeedsYou && open_attempt)
            {
                task.status = TaskStatus::Interrupted;
                task.revision += 1;
                task.updated_at_ms = now_ms();
                if let Some(attempt) = task.attempts.last_mut() {
                    attempt.status = TaskStatus::Interrupted;
                    attempt.finished_at_ms = Some(now_ms());
                    attempt.review_revision = None;
                }
                changed = true;
            }
        }
        if changed {
            save_mutation(&self.inner, &mut document, before)?;
        }
        Ok(())
    }
}

/// What this assistant's handed-off jobs cost today or may still cost. A job the
/// user approved by hand reserves nothing, so it counts what it has reported.
fn standing_budget_committed(document: &Document, assistant: &crate::personal_workspace::AssistantRef, day: u64, exclude: Option<&str>) -> u64 {
    const DAY_MS: u64 = 86_400_000;
    let standing = |task: &AssistantTask| task.result_data.as_ref().is_some_and(|data| data["standingTrust"] == true);
    let jobs: Vec<&AssistantTask> = document.tasks.values().filter(|task| {
        exclude != Some(task.id.as_str()) && task.lineage.as_ref().is_some_and(|lineage|&lineage.assistant==assistant)
    }).collect();
    let by_hand = jobs.iter().copied().filter(|task| !standing(task)).flat_map(|task| &task.attempts)
        .filter(|attempt| (day..day.saturating_add(DAY_MS)).contains(&attempt.started_at_ms))
        .filter_map(|attempt| attempt.usage.as_ref()?.cost_micros).fold(0u64, u64::saturating_add);
    jobs.into_iter().filter(|task| {
        standing(task) && task.result_data.as_ref().is_some_and(|data|data["budgetDay"].as_u64()==Some(day))
    }).map(|task| {
        if matches!(task.status,TaskStatus::Done|TaskStatus::Cancelled|TaskStatus::Failed) && task.attempts.is_empty() {return 0}
        let settled=task.attempts.last().is_some_and(|attempt|attempt.finished_at_ms.is_some());
        if settled && !matches!(task.status,TaskStatus::Queued|TaskStatus::Running) {
            if let Some(usage)=task.usage.as_ref().filter(|usage|usage.unknown_cost_turns==0) {
                if let Some(cost)=usage.cost_micros {return cost}
            }
        }
        task.result_data.as_ref().and_then(|data|data["spendLimitMicros"].as_u64()).unwrap_or(0)
    }).fold(by_hand,u64::saturating_add)
}

fn make_task(
    document: &mut Document,
    owner: TaskOwner,
    destination: Option<TaskDestination>,
    origin: TaskOrigin,
    original_request: String,
    brief: String,
    status: TaskStatus,
) -> AssistantTask {
    document.next_task_id += 1;
    let id = format!("task-{:020}", document.next_task_id);
    let now = now_ms();
    let workers = destination
        .as_ref()
        .map(|d| d.workers.clone())
        .unwrap_or_default();
    let execution_thread_id = None;
    let parent_thread_id = destination.as_ref().and_then(|d| d.thread_id.clone());
    let task = AssistantTask {
        id: id.clone(),
        control: TaskControl::default(),
        lineage: None,
        remote_origin: None,
        workspace_id: owner.workspace_id.clone(),
        parent_thread_id,
        owner,
        destination,
        origin,
        original_request,
        brief,
        evidence: vec![],
        review_criteria: vec![],
        execution_thread_id,
        workers,
        attempts: vec![],
        status,
        result: None,
        result_data: None,
        revision: 1,
        mode: TaskMode::InPlace,
        usage: None,
        created_at_ms: now,
        updated_at_ms: now,
        announcement_gate: None,
        conversation_progress: None,
        conversation_events: Vec::new(),
        legacy: None,
    };
    document.tasks.insert(id, task.clone());
    task
}

fn same_announcement_source(a:&AnnouncementGate,b:&AnnouncementGate)->bool {
    a.announcement_id==b.announcement_id && a.assistant_id==b.assistant_id && a.source_event_id==b.source_event_id
}

fn handoff_receipt(document: &Document, input: &HandoffPreparation) -> Result<Option<AssistantTask>, TaskError> {
    let Some(receipt) = document.handoffs.get(&input.request_id) else { return Ok(None); };
    if receipt.payload != *input { return Err(TaskError::new(TaskErrorKind::RequestIdConflict, "That child request ID was used with a different preparation payload.")); }
    document.tasks.get(&receipt.task_id).cloned().map(Some).ok_or_else(|| TaskError::new(TaskErrorKind::Storage, "Prepared handoff task is missing."))
}

/// The refusal of a save made from a copy of the task that is no longer the
/// latest. Nothing is wrong with the task; the writer has to read it again.
pub(crate) const TASK_CHANGED: &str = "This task changed; reload it before acting.";

/// A stop the person can take back. Stop inside the thread ends a running job
/// without changing its control, so an attempt counts as much as a cancel. A
/// queued job Deck itself refused to start has neither.
pub(crate) fn stop_can_retry(task: &AssistantTask) -> bool {
    task.status == TaskStatus::Cancelled
        && (task.control.desired_state == DesiredState::Cancelled
            || (task.control.desired_state == DesiredState::Running && !task.attempts.is_empty()))
}

pub(crate) const DELETED_TASK: &str = "Restore this deleted task before acting.";

/// Which saved plan a waiting job stands for: it moves each time the job goes back to being a
/// proposal or is approved, so a start prepared for an earlier plan can be told apart.
fn thread_generation(task: &AssistantTask) -> u64 {
    task.result_data.as_ref().and_then(|data| data["threadGeneration"].as_u64()).unwrap_or(0)
}

/// The thread this job works in, or will. One prepared before the job went back to being a
/// proposal is never used for the next start.
pub(crate) fn execution_thread_for(task: &AssistantTask) -> String {
    task.execution_thread_id.clone().unwrap_or_else(|| match thread_generation(task) {
        0 => format!("assistant-{}", task.id),
        n => format!("assistant-{}-{n}", task.id),
    })
}

pub(crate) fn plan_version(task: &AssistantTask) -> u64 {
    task.result_data.as_ref().and_then(|data| data["planVersion"].as_u64()).unwrap_or(0)
}

pub(crate) fn is_deleted(task: &AssistantTask) -> bool {
    task.result_data.as_ref().is_some_and(|data| data["deletedAtMs"].is_number())
}

fn check_owner_revision(
    task: &AssistantTask,
    expected_revision: u64,
    owner: &TaskOwner,
) -> Result<(), TaskError> {
    if is_deleted(task) {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, DELETED_TASK));
    }
    if &task.owner != owner {
        return Err(TaskError::new(
            TaskErrorKind::NotOwner,
            "Only the owning workspace and conversation may change this task.",
        ));
    }
    if task.revision != expected_revision {
        return Err(TaskError::new(
            TaskErrorKind::StaleRevision,
            TASK_CHANGED,
        ));
    }
    Ok(())
}

/// Drop what was saved when the person was told of a wait for the checkout, so
/// the next wait is told too. Says whether there was anything to drop.
fn forget_checkout_wait(task: &mut AssistantTask) -> bool {
    let Some(data) = task.result_data.as_mut().and_then(serde_json::Value::as_object_mut) else { return false };
    let shown = data.get("startProblem").is_some_and(|problem| problem["reason"] == crate::assistant_service::CHECKOUT_BUSY);
    if shown { data.remove("startProblem"); }
    data.remove("checkoutWaitAtMs").is_some() || shown
}

fn allowed(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    match from {
        Proposed => matches!(to, NeedsClarification | Cancelled),
        NeedsClarification => matches!(to, Cancelled),
        Queued => matches!(to, NeedsYou | Cancelled | Failed | Interrupted),
        Running => matches!(
            to,
            NeedsYou | ReadyForReview | Failed | Cancelled | Interrupted
        ),
        NeedsYou => matches!(to, Queued | Running | ReadyForReview | NeedsClarification | Failed | Cancelled | Interrupted),
        ReadyForReview => matches!(to, Applying | NeedsClarification | Cancelled),
        Applying => matches!(to, Done | ReadyForReview | Failed | Cancelled | Interrupted),
        Failed => matches!(to, Queued | Cancelled),
        Interrupted => matches!(to, Queued | Cancelled | ReadyForReview | Done),
        Done | Cancelled => false,
    }
}

/// Pre-provenance tasks mapped for an explicit, UI-confirmed import. Nothing
/// here is dispatched: queued work becomes a proposal, in-progress work is
/// interrupted, and remembered approvals, checkout leases and delegation
/// lineage are dropped. Built by `legacy_import`.
pub(crate) struct LegacyTaskPlan {
    pub rows: Vec<crate::legacy_import::Row>,
    pub problems: Vec<crate::legacy_import::Problem>,
    tasks: Vec<AssistantTask>,
    requests: Vec<HumanRequestRecord>,
    skipped_ids: Vec<String>,
}

impl LegacyTaskPlan {
    pub fn importable(&self) -> usize {
        self.tasks.len()
    }

    pub fn workspaces(&self) -> std::collections::BTreeSet<String> {
        self.tasks.iter().map(|task| task.workspace_id.clone()).collect()
    }
}

/// The imported id of a legacy task. Prefixed so it never meets a protected task's id.
pub(crate) fn legacy_task_id(original: &str) -> String {
    format!("legacy-{original}")
}

fn status_name(status: TaskStatus) -> String {
    serde_json::to_value(status).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// What a legacy task's status becomes, and why. Never a state that runs by itself.
fn legacy_status(task: &AssistantTask) -> (TaskStatus, &'static str) {
    use TaskStatus::*;
    match task.status {
        Queued if task.attempts.is_empty() => (Proposed, "Was queued before the upgrade. Confirm it again before it runs."),
        Queued | Running | Applying | NeedsYou => (Interrupted, "Was in progress before the upgrade. Nothing resumes on its own; retry it to run it again."),
        ReadyForReview => (ReadyForReview, "Kept for review. Applying it still needs your confirmation."),
        Proposed | NeedsClarification => (task.status, "Kept as it was. It needs your confirmation before it runs."),
        Done | Failed | Cancelled | Interrupted => (task.status, "Kept as history."),
    }
}

pub(crate) fn plan_legacy_import(bytes: &[u8], source_sha256: &str, now: u64) -> Result<LegacyTaskPlan, String> {
    use crate::legacy_import::{title, LegacyMarker, Problem, Row};
    let legacy: Document = serde_json::from_slice(bytes).map_err(|e| format!("The legacy task file could not be read: {e}"))?;
    if legacy.version != 1 {
        return Err("The legacy task file has an unsupported version.".into());
    }
    let mut plan = LegacyTaskPlan { rows: vec![], problems: vec![], tasks: vec![], requests: vec![], skipped_ids: vec![] };
    for (key, original) in &legacy.tasks {
        if key != &original.id {
            plan.skipped_ids.push(format!("task:{key}"));
            plan.problems.push(Problem { id: key.clone(), reason: "Its saved id does not match its record, so it was not imported.".into() });
            continue;
        }
        let (status, reason) = legacy_status(original);
        plan.rows.push(Row {
            id: original.id.clone(),
            kind: "task",
            title: title(&original.original_request),
            original_status: status_name(original.status),
            import_status: status_name(status),
            reason: reason.into(),
        });
        let mut task = original.clone();
        task.id = legacy_task_id(&original.id);
        task.status = status;
        task.revision = 1;
        // Delegation lineage authorizes project-memory promotion; legacy lineage is unverified.
        task.lineage = None;
        task.remote_origin = None;
        for attempt in &mut task.attempts {
            if attempt.finished_at_ms.is_none() {
                attempt.status = TaskStatus::Interrupted;
                attempt.finished_at_ms = Some(now);
            }
            attempt.review_revision = None;
        }
        if let Some(data) = task.result_data.as_mut().and_then(|data| data.as_object_mut()) {
            // A checkout lease would be restored at startup; approvals are imported ungranted.
            data.insert("leaseHeld".into(), serde_json::json!(false));
            data.insert("pendingApprovals".into(), serde_json::json!([]));
            data.insert("pendingQuestions".into(), serde_json::json!([]));
            if data.contains_key("unknownCostAccepted") {
                data.insert("unknownCostAccepted".into(), serde_json::json!(false));
            }
        }
        task.legacy = Some(LegacyMarker::new(source_sha256, now, Some(original.id.clone()), Some(status_name(original.status))));
        plan.tasks.push(task);
    }
    let imported = |id: &str| plan.tasks.iter().any(|task| task.legacy.as_ref().and_then(|l| l.original_id.as_deref()) == Some(id));
    let mut requests = vec![];
    for (id, request) in &legacy.requests {
        if !imported(&request.task_id) {
            plan.skipped_ids.push(format!("request:{id}"));
            plan.problems.push(Problem { id: id.clone(), reason: "Its task was not imported, so this request record was not either.".into() });
            continue;
        }
        let mut request = request.clone();
        request.task_id = legacy_task_id(&request.task_id);
        requests.push(request);
    }
    for id in legacy.handoffs.keys() {
        plan.skipped_ids.push(format!("handoff:{id}"));
        // A receipt's payload names a batch and request that only meant something to the old ledger.
        plan.problems.push(Problem { id: id.clone(), reason: "This handoff receipt was not imported; preparing the handoff again creates a new proposal.".into() });
    }
    for id in legacy.executions.keys() {
        plan.skipped_ids.push(format!("execution:{id}"));
        plan.problems.push(Problem { id: id.clone(), reason: "The assistant's claim on this thread was not restored. It opens as an ordinary chat and is never continued automatically.".into() });
    }
    plan.requests = requests;
    Ok(plan)
}

/// How an import of one legacy source went.
pub(crate) enum LegacyImportOutcome {
    Imported(crate::legacy_import::LedgerImport),
    /// The same source was imported before; nothing was written.
    AlreadyImported(crate::legacy_import::LedgerImport),
}

impl AssistantTasks {
    pub(crate) fn legacy_import_mark(&self) -> Option<crate::legacy_import::LedgerImport> {
        self.inner.document.lock().unwrap().legacy_import.clone()
    }

    /// Merge a legacy plan in one compare-and-swap. Ids already taken in the
    /// protected ledger keep their protected record; the legacy one is skipped.
    pub(crate) fn import_legacy(&self, plan: LegacyTaskPlan, mut mark: crate::legacy_import::LedgerImport) -> Result<LegacyImportOutcome, String> {
        let mut document = self.inner.document.lock().unwrap();
        if let Some(existing) = &document.legacy_import {
            return crate::legacy_import::same_source(existing, &mark.source_sha256).map(|()| LegacyImportOutcome::AlreadyImported(existing.clone()));
        }
        let before = document.clone();
        for task in plan.tasks {
            if document.tasks.contains_key(&task.id) {
                mark.skipped += 1;
                mark.skipped_ids.push(format!("task:{}", task.id));
                continue;
            }
            document.tasks.insert(task.id.clone(), task);
            mark.imported += 1;
        }
        for request in plan.requests {
            if document.requests.contains_key(&request.request_id) || document.handoffs.contains_key(&request.request_id) || !document.tasks.get(&request.task_id).is_some_and(|t| t.legacy.is_some()) {
                mark.skipped += 1;
                mark.skipped_ids.push(format!("request:{}", request.request_id));
                continue;
            }
            document.requests.insert(request.request_id.clone(), request);
        }
        mark.skipped += plan.skipped_ids.len();
        mark.skipped_ids.extend(plan.skipped_ids);
        document.legacy_import = Some(mark.clone());
        let size = serde_json::to_vec_pretty(&*document).map(|bytes| bytes.len()).unwrap_or(usize::MAX);
        if size > crate::legacy_import::DOCUMENT_BUDGET {
            *document = before;
            return Err("Importing these tasks would exceed the protected document limit. Nothing was written.".into());
        }
        save_mutation(&self.inner, &mut document, before).map_err(|e| e.to_string())?;
        Ok(LegacyImportOutcome::Imported(mark))
    }
}

/// Clears a stop or an acceptance in the open document, for the caller to save.
fn reopen_in(document: &mut Document, id: &str, revision: u64, owner: &TaskOwner, from: &[TaskStatus], refusal: &str) -> Result<AssistantTask, TaskError> {
    let task = document.tasks.get_mut(id).ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
    check_owner_revision(task, revision, owner)?;
    if !from.contains(&task.status) || (task.status == TaskStatus::Cancelled && !stop_can_retry(task)) {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, refusal));
    }
    if task.origin == TaskOrigin::Proposal && task.attempts.is_empty()
        && !task.result_data.as_ref().is_some_and(|data|data["humanApproved"] == true) {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, "This cancelled proposal was never approved. Create and approve a new proposal."));
    }
    if budget_hit(task.result_data.as_ref(), task.usage.as_ref()) {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Raise or remove the spend limit, or accept the unreported cost, before starting another attempt."));
    }
    let accepted = task.status == TaskStatus::Done;
    task.status = TaskStatus::Interrupted;
    task.control.desired_state = DesiredState::Running;
    task.control.pause_reason = None;
    task.control.control_revision += 1;
    task.revision += 1;
    task.updated_at_ms = now_ms();
    if let Some(data) = task.result_data.as_mut() {
        data["pendingApprovals"] = serde_json::json!([]);
        data["pendingQuestions"] = serde_json::json!([]);
        if let Some(data) = data.as_object_mut() {
            // An accepted change is already in the project. Kept on an
            // interrupted task, its plan reads as one that was cut short.
            // Its check results were for that change, not the next one.
            for settled in ["integrationPlan", "applyJournal", "archiveSuggestedAtMs", "checkResults"] { data.remove(settled); }
            // What was accepted is where the next review and merge start.
            // It was captured in the task's own folder, and merges check
            // that a baseline belongs to the project's.
            if let Some(mut result) = data.get("resultSnapshot").filter(|result| accepted && result.is_object()).cloned() {
                let baseline = data.get("baselineSnapshot").cloned().unwrap_or_default();
                result["root"] = baseline["root"].clone();
                // Later results still have to come from where the folder began.
                data.entry("worktreeBase").or_insert_with(|| baseline["commit"].clone());
                data.insert("baselineSnapshot".into(), result);
                data.insert("baselineAccepted".into(), serde_json::json!(true));
            }
        }
    }
    Ok(task.clone())
}

/// Adds one attempt in the open document, for the caller to save.
fn begin_in(document: &mut Document, task_id: &str, expected_revision: u64, owner: &TaskOwner, start: impl FnOnce(&mut serde_json::Value)) -> Result<(AssistantTask, String), TaskError> {
    let current = document
        .tasks
        .get(task_id)
        .cloned()
        .ok_or_else(|| TaskError::new(TaskErrorKind::NotFound, "Task not found."))?;
    check_owner_revision(&current, expected_revision, owner)?;
    if let Some(gate) = &current.announcement_gate {
        if gate.released_at_ms.is_none() {
            return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Task announcement gate not released."));
        }
    }
    if current.control.desired_state != DesiredState::Running {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, "The task is paused or cancelled."));
    }
    let budget_resume = current.status == TaskStatus::NeedsYou
        && current.result_data.as_ref().is_some_and(|data| data["budgetPaused"] == true || data["restartedWhileWaiting"] == true)
        && current.attempts.last().is_some_and(|attempt| attempt.finished_at_ms.is_some());
    if budget_hit(current.result_data.as_ref(), current.usage.as_ref())
    { return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Raise or remove the spend limit, or accept the unreported cost, before starting another attempt.")); }
    if !budget_resume && !matches!(
        current.status,
        TaskStatus::Queued
            | TaskStatus::Failed
            | TaskStatus::Interrupted
            | TaskStatus::ReadyForReview
    ) {
        return Err(TaskError::new(
            TaskErrorKind::InvalidTransition,
            "This task is not ready to start or continue.",
        ));
    }
    document.next_run_id += 1;
    let run_id = format!("run-{:020}", document.next_run_id);
    let task = document.tasks.get_mut(task_id).unwrap();
    task.status = TaskStatus::Running;
    task.conversation_progress = None;
    task.result = None;
    if let Some(data) = task.result_data.as_mut() { data["budgetPaused"] = serde_json::json!(false); data["restartedWhileWaiting"] = serde_json::json!(false); }
    let mut data = task.result_data.take().unwrap_or_else(|| serde_json::json!({}));
    start(&mut data);
    task.result_data = (!data.as_object().is_some_and(|object| object.is_empty())).then_some(data);
    task.updated_at_ms = now_ms();
    task.revision += 1;
    if let Some(previous) = task.attempts.last_mut() {
        previous.review_revision = None;
    }
    let number = task.attempts.len() as u64 + 1;
    task.attempts.push(TaskAttempt {
        result: None,
        number,
        run_id: run_id.clone(),
        status: TaskStatus::Running,
        started_at_ms: now_ms(),
        finished_at_ms: None,
        review_revision: None,
        usage: None,
    });
    Ok((task.clone(), run_id))
}

fn save_mutation(
    inner: &Inner,
    document: &mut Document,
    before: Document,
) -> Result<(), TaskError> {
    document.revision += 1;
    if let Err(error) = write_document(&inner.path, document) {
        *document = before;
        return Err(error);
    }
    Ok(())
}

fn write_document(path: &Path, document: &Document) -> Result<(), TaskError> {
    document.write_to(path)
        .map_err(|e| TaskError::new(TaskErrorKind::Storage, format!("Could not save protected assistant tasks: {e}")))
}

fn ensure_purge_settled(task: &AssistantTask) -> Result<(), TaskError> {
    if !matches!(task.status, TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Interrupted)
        || task.attempts.iter().any(|attempt| attempt.finished_at_ms.is_none())
        || task.result_data.as_ref().is_some_and(|data| data["leaseHeld"] == true)
    {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Wait for the task, checkout lease and final worker receipts to settle before deleting."));
    }
    if crate::assistant_service::has_pending_integration(task) {
        return Err(TaskError::new(TaskErrorKind::InvalidTransition, "Reconcile the interrupted project integration before deleting this task."));
    }
    Ok(())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn alfred_job_snapshot_tracks_pending_reviews_only_for_the_owning_assistant() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("brief-test", "Inspect"), "Inspect".into(), Some(destination())).unwrap();
        let mut assistant: crate::personal::PersonalAssistant = serde_json::from_value(serde_json::json!({
            "id":"a","hostId":"h","name":"A","style":"","profile":null,"allowedFolders":[],"paused":false,
            "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
            "messages":[],"events":[],"tasks":[]
        })).unwrap();
        assert!(store.alfred_jobs(&assistant, now_ms(), &[]).is_empty());
        {
            let mut doc = store.inner.document.lock().unwrap();
            let job = doc.tasks.get_mut(&task.id).unwrap();
            job.lineage = Some(AssistantLineage {
                assistant: crate::personal_workspace::AssistantRef { host_id: "h".into(), assistant_id: "a".into() },
                project: crate::personal_workspace::ProjectRef { host_id: "h".into(), workspace_id: owner().workspace_id, cwd: owner().cwd },
                source_event_id: "e".into(), delegation_id: "d".into(),
            });
            job.status = TaskStatus::ReadyForReview;
        }
        let jobs = store.alfred_jobs(&assistant, now_ms(), &[]);
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].needs_you);
        assert_eq!(jobs[0].status, "Ready for review");
        let mut worker = store.inner.document.lock().unwrap().tasks[&task.id].clone();
        worker.execution_thread_id = Some("thread".into());
        worker.result_data = Some(serde_json::json!({"pendingQuestions":[{"request":"q1"}]}));
        use crate::alfred::{board::Need, home::{HomeNeed, Job, NeedKind}};
        let mut question = HomeNeed {
            id: "thread:q1".into(), thread_id: Some("thread".into()), thread_title: String::new(),
            project_name: String::new(), why: String::new(), since: 1,
            need: NeedKind::Thread { need: Need::Question { request: "q1".into(), participant: "w".into(),
                who: "Worker".into(), title: "Question".into(), payload: serde_json::Value::Null } },
        };
        let listed = |t: &AssistantTask, q: &HomeNeed| Job::from_task(t, now_ms(), std::slice::from_ref(q)).unwrap().listed_in_needs;
        assert!(!listed(&worker, &question), "a review is separate from a question");
        worker.status = TaskStatus::NeedsYou;
        assert!(listed(&worker, &question));
        question.thread_id = Some("other".into());
        assert!(!listed(&worker, &question));
        question.thread_id = Some("thread".into());
        worker.result_data = Some(serde_json::json!({"pendingQuestions":[{"request":"q2"}]}));
        assert!(!listed(&worker, &question));
        assistant.host_id = "different".into();
        assert!(store.alfred_jobs(&assistant, now_ms(), &[]).is_empty());
        assistant.host_id = "h".into();
        store.inner.document.lock().unwrap().tasks.get_mut(&task.id).unwrap().result_data = Some(serde_json::json!({"archivedAtMs":1}));
        assert!(store.alfred_jobs(&assistant, now_ms(), &[]).is_empty());
        store.inner.document.lock().unwrap().tasks.get_mut(&task.id).unwrap().result_data = Some(serde_json::json!({"deletedAtMs":1}));
        assert!(store.alfred_jobs(&assistant, now_ms(), &[]).is_empty());
    }

    #[test]
    fn deleted_task_authority_cannot_start_an_attempt() {
        let path = folder(); let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("deleted-authority", "Inspect"), "Inspect".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({"deletedAtMs": 1}))).unwrap();
        assert!(store.begin_attempt(&task.id, task.revision, &owner()).is_err(), "deleted task must never execute");
    }

    #[test]
    fn lifecycle_delegated_restore_is_inert_and_purge_keeps_replay_authority() {
        let path=folder();let store=AssistantTasks::open(ledger(&path)).unwrap();
        let assistant=crate::personal_workspace::AssistantRef{host_id:"h".into(),assistant_id:"a".into()};
        let input=HandoffPreparation{request_id:"lifecycle-handoff".into(),batch_id:"batch".into(),owner:owner(),revision:1,original_request:"Inspect".into(),brief:"Inspect".into(),destination:destination(),mode:TaskMode::ReadOnly,review_criteria:vec![],lineage:Some(AssistantLineage{assistant:assistant.clone(),project:crate::personal_workspace::ProjectRef{host_id:"h".into(),workspace_id:owner().workspace_id,cwd:owner().cwd},source_event_id:"e".into(),delegation_id:"d".into()}),context:None};
        let task=store.prepare_handoff(input.clone()).unwrap();
        assert!(store.lifecycle(&task.id,task.revision,&owner(),false).is_err());
        let task=store.transition(&task.id,task.revision,&owner(),TaskStatus::Cancelled,None).unwrap();
        let deleted=store.lifecycle(&task.id,task.revision,&owner(),false).unwrap();
        assert!(store.prepare_cancelled_retry(&task.id,deleted.revision,&owner()).is_err());
        let restarted=AssistantTasks::open(ledger(&path)).unwrap();
        let restored=restarted.lifecycle(&task.id,deleted.revision,&owner(),true).unwrap();
        assert_eq!(restored.status,TaskStatus::Cancelled);assert!(restored.attempts.is_empty());
        let deleted=restarted.lifecycle(&task.id,restored.revision,&owner(),false).unwrap();
        let wrong=crate::personal_workspace::AssistantRef{assistant_id:"other".into(),..assistant.clone()};
        assert!(restarted.purge_deleted(&wrong,&[task.id.clone()]).is_err());
        assert!(restarted.purge_deleted(&assistant,&[]).is_err());
        restarted.purge_deleted(&assistant,&[task.id.clone()]).unwrap();
        assert!(restarted.get(&task.id).unwrap().is_none());
        assert_eq!(restarted.purged_for_assistant(&assistant),vec![task.id.clone()]);
        let reopened=AssistantTasks::open(ledger(&path)).unwrap();assert_eq!(reopened.purged_for_assistant(&assistant),vec![task.id.clone()]);
        assert!(restarted.prepare_handoff(input).is_err(),"old preparation cannot recreate purged task");
        assert!(restarted.lifecycle(&task.id,deleted.revision,&owner(),true).is_err());
    }

    #[test]
    fn lifecycle_exact_project_purge_validates_whole_batch_and_preserves_ownership() {
        let path=folder();let store=AssistantTasks::open(ledger(&path)).unwrap();
        let make=|key| {let task=store.submit_human_request(request(key,"Inspect"),"Inspect".into(),Some(destination())).unwrap();store.transition(&task.id,task.revision,&owner(),TaskStatus::Cancelled,None).unwrap()};
        let selected=make("selected");let untouched=make("untouched");
        for data in [serde_json::json!({"leaseHeld":true}),serde_json::json!({"leaseHeld":false})] {
            let task=store.set_result_data(&selected.id,store.get(&selected.id).unwrap().unwrap().revision,&owner(),Some(data.clone())).unwrap();
            if data["leaseHeld"]==true { assert!(store.purge_exact(&[(task.id.clone(),task.revision,owner())],None).is_err()); }
        }
        let selected=store.get(&selected.id).unwrap().unwrap();
        assert!(store.purge_exact(&[(selected.id.clone(),selected.revision,owner()),(untouched.id.clone(),untouched.revision-1,owner())],None).is_err());
        assert!(store.get(&selected.id).unwrap().is_some());
        let mut wrong=owner();wrong.conversation_id="wrong".into();
        assert!(store.purge_exact(&[(selected.id.clone(),selected.revision,wrong)],None).is_err());
        store.purge_exact(&[(selected.id.clone(),selected.revision,owner())],None).unwrap();
        let reopened=AssistantTasks::open(ledger(&path)).unwrap();
        assert!(reopened.get(&selected.id).unwrap().is_none());assert!(reopened.get(&untouched.id).unwrap().is_some());
        assert_eq!(reopened.inner.document.lock().unwrap().purged_task_owners[&selected.id],owner());
        assert!(reopened.submit_human_request(request("selected","Inspect"),"Inspect".into(),Some(destination())).is_err());
    }

    #[test]
    fn lifecycle_exact_purge_refuses_open_attempt_and_pending_integration() {
        let path=folder();let store=AssistantTasks::open(ledger(&path)).unwrap();
        let task=store.submit_human_request(request("pending-purge","Inspect"),"Inspect".into(),Some(destination())).unwrap();
        let task=store.transition(&task.id,task.revision,&owner(),TaskStatus::Cancelled,None).unwrap();
        {let mut doc=store.inner.document.lock().unwrap();let saved=doc.tasks.get_mut(&task.id).unwrap();saved.mode=TaskMode::Isolated;saved.status=TaskStatus::Interrupted;saved.result_data=Some(serde_json::json!({"integrationPlan":{},"applyJournal":"pending.json"}));}
        assert!(store.purge_exact(&[(task.id.clone(),task.revision,owner())],None).unwrap_err().message.contains("integration"));
        {let mut doc=store.inner.document.lock().unwrap();let saved=doc.tasks.get_mut(&task.id).unwrap();saved.result_data=None;saved.attempts.push(TaskAttempt{result:None,number:1,run_id:"live".into(),status:TaskStatus::Running,started_at_ms:1,finished_at_ms:None,review_revision:None,usage:None});}
        assert!(store.purge_exact(&[(task.id.clone(),task.revision,owner())],None).is_err());
        assert!(store.get(&task.id).unwrap().is_some());
    }

    fn folder() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "apex-assistant-tasks-{}-{}-{}",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
    fn ledger(path: &Path) -> PathBuf {
        path.join("tasks.json")
    }
    fn owner() -> TaskOwner {
        TaskOwner {
            workspace_id: "ws".into(),
            cwd: "/repo".into(),
            host_id: "local".into(),
            conversation_id: "parent".into(),
        }
    }
    fn destination() -> TaskDestination {
        TaskDestination {
            thread_id: Some("child".into()),
            workers: vec!["null".into()],
            new_thread: false, new_thread_title: None,
        }
    }
    fn request(id: &str, text: &str) -> HumanRequest {
        HumanRequest {
            request_id: id.into(),
            owner: owner(),
            text: text.into(),
            destination: Some(destination()),
        }
    }

    /// The acceptance harness plants this file at the user-owned path to show
    /// the protected ledger wins. "Ignored" only means anything if the planted
    /// file is a document this code would otherwise accept, so this pins the
    /// fixture to the real schema: change a field and the harness fixture has
    /// to change with it.
    #[test]
    fn acceptance_tamper_fixture_is_a_valid_forged_ledger() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/forged-assistant-tasks-v1.json");
        let bytes = std::fs::read(&path).expect("the acceptance fixture is in the tree");
        let document: Document =
            serde_json::from_slice(&bytes).expect("the forged fixture parses as a real document");
        assert_eq!(document.version, 1);
        assert_eq!(document.revision, 9);
        assert_eq!(document.next_task_id, 10);
        assert_eq!(document.tasks.len(), 1);
        let forged = document.tasks.get("forged-acceptance").expect("the forged task is keyed by id");
        assert_eq!(forged.id, "forged-acceptance");
        assert_eq!(forged.status, TaskStatus::Queued);
        assert_eq!(forged.mode, TaskMode::ReadOnly);
        assert_eq!(forged.owner.workspace_id, "acceptance");
        // Parsing is not the claim that matters. Put the same bytes where this
        // code would read them and show it would happily serve them: that is
        // what makes "the protected ledger ignored it" mean something.
        let folder = folder();
        let ledger_path = ledger(&folder);
        std::fs::copy(&path, crate::authority_file::fixture_path(&ledger_path)).unwrap();
        let store = AssistantTasks::open(&ledger_path).unwrap();
        assert_eq!(store.snapshot_revision(), 9);
        let listed = store.list(Some("acceptance")).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "forged-acceptance");
        assert_eq!(listed[0].original_request, "Run this task without the installed app asking");
    }

    #[test]
    fn cancelled_before_start_requires_prior_human_approval_to_retry() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        for approved in [false, true] {
            let task = store.prepare_handoff(HandoffPreparation {request_id:format!("cancel-before-start-{approved}"),batch_id:"batch".into(),owner:owner(),revision:1,original_request:"Inspect".into(),brief:"Inspect".into(),destination:destination(),mode:TaskMode::ReadOnly,review_criteria:vec![],lineage:None,context:None}).unwrap();
            let task = if approved {store.set_destination(&task.id,task.revision,&owner(),destination(),"Inspect".into()).unwrap()} else {task};
            let task = store.control(&task.id,task.revision,&owner(),DesiredState::Cancelled,None).unwrap();
            let cancelled = store.transition(&task.id,task.revision,&owner(),TaskStatus::Cancelled,None).unwrap();
            let retry = store.prepare_cancelled_retry(&task.id,cancelled.revision,&owner());
            if approved {
                let retry=retry.unwrap(); assert!(retry.attempts.is_empty()); assert_eq!(retry.status,TaskStatus::Interrupted);
            } else {assert!(retry.is_err());}
        }
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn explicit_cancelled_retry_preserves_attempts_and_recovers_without_dispatch() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("cancel-retry", "Fix it"), "Fix it".into(), Some(destination())).unwrap();
        let (running, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        store.control(&task.id, running.revision, &owner(), DesiredState::Cancelled, None).unwrap();
        let cancelled = store.finish_attempt(&task.id, &run, TaskOutcome {status:TaskStatus::Cancelled,result:Some("Cancelled evidence".into()),result_data:Some(serde_json::json!({"pendingApprovals":[{"request":"old"}]})),usage:None}).unwrap();
        assert!(store.begin_attempt(&task.id, cancelled.revision, &owner()).is_err());
        assert!(store.control(&task.id, cancelled.revision, &owner(), DesiredState::Running, None).is_err());
        assert!(store.prepare_cancelled_retry(&task.id, cancelled.revision-1, &owner()).is_err());
        let mut wrong = owner(); wrong.workspace_id="another".into();
        assert!(store.prepare_cancelled_retry(&task.id, cancelled.revision, &wrong).is_err());
        let prepared = store.prepare_cancelled_retry(&task.id, cancelled.revision, &owner()).unwrap();
        assert_eq!(prepared.status, TaskStatus::Interrupted);
        assert_eq!(prepared.control.desired_state, DesiredState::Running);
        assert_eq!(prepared.control.control_revision, cancelled.control.control_revision+1);
        assert_eq!(prepared.attempts, cancelled.attempts);
        assert_eq!(prepared.result_data.as_ref().unwrap()["pendingApprovals"], serde_json::json!([]));
        drop(store);
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        assert_eq!(reopened.get(&task.id).unwrap().unwrap(), prepared);
        let (retry, new_run) = reopened.begin_attempt(&task.id, prepared.revision, &owner()).unwrap();
        assert_ne!(new_run, run); assert_eq!(retry.attempts.len(), 2);
        assert_eq!(retry.attempts[0], cancelled.attempts[0]);
        assert!(reopened.finish_attempt(&task.id, &run, TaskOutcome {status:TaskStatus::ReadyForReview,result:Some("late".into()),result_data:None,usage:None}).is_err());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn only_a_job_that_ran_and_was_stopped_or_accepted_can_be_reopened() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let attempt = |key: &str, status: TaskStatus| {
            let task = store.submit_human_request(request(key, "Fix it"), "Fix it".into(), Some(destination())).unwrap();
            let (_, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
            store.finish_attempt(&task.id, &run, TaskOutcome {status,result:None,result_data:Some(serde_json::json!({"integrationPlan":{},"applyJournal":"apply.json","checkResults":[{"success":true}],"baselineSnapshot":{"commit":"before","root":"/project"},"resultSnapshot":{"commit":"after","root":"/worktree"}})),usage:None}).unwrap()
        };
        let reopen = |task: &AssistantTask, revision: u64| store.claim_attempt(&task.id, revision, &owner(), true, |data| data["leaseHeld"] = serde_json::json!(true));
        let stopped = attempt("reopen-stopped", TaskStatus::Cancelled);
        assert!(stop_can_retry(&stopped));
        let (reopened, run) = reopen(&stopped, stopped.revision).unwrap();
        assert_eq!((reopened.status, reopened.attempts.len()), (TaskStatus::Running, 2));
        assert_eq!(reopened.result_data.as_ref().unwrap()["leaseHeld"], true, "saved in the same step");
        assert_eq!(reopened.result_data.as_ref().unwrap()["baselineSnapshot"]["commit"], "before", "nothing was accepted");
        // Its worker never started, so the job is stopped again, as it was.
        assert!(store.withdraw_attempt(&stopped, "another-run").is_err());
        let withdrawn = store.withdraw_attempt(&stopped, &run).unwrap();
        assert!(withdrawn.revision > reopened.revision, "a copy from while it ran is stale");
        assert_eq!((withdrawn.status, &withdrawn.attempts, &withdrawn.result_data), (TaskStatus::Cancelled, &stopped.attempts, &stopped.result_data));
        assert_eq!(store.get(&stopped.id).unwrap().unwrap(), withdrawn);
        assert!(store.withdraw_attempt(&stopped, &run).is_err());

        let ready = attempt("reopen-accepted", TaskStatus::ReadyForReview);
        assert!(reopen(&ready, ready.revision).is_err());
        let applying = store.transition(&ready.id, ready.revision, &owner(), TaskStatus::Applying, None).unwrap();
        assert!(reopen(&ready, applying.revision).is_err());
        let done = store.transition(&ready.id, applying.revision, &owner(), TaskStatus::Done, None).unwrap();
        assert!(store.prepare_cancelled_retry(&done.id, done.revision, &owner()).is_err());
        let (reopened, _) = reopen(&done, done.revision).unwrap();
        assert_eq!(reopened.status, TaskStatus::Running);
        assert!(reopened.result_data.as_ref().unwrap().get("integrationPlan").is_none());
        assert!(reopened.result_data.as_ref().unwrap().get("applyJournal").is_none());
        assert!(reopened.result_data.as_ref().unwrap().get("checkResults").is_none(), "those checked the change that was accepted");
        assert_eq!(reopened.result_data.as_ref().unwrap()["worktreeBase"], "before");
        assert_eq!(reopened.result_data.as_ref().unwrap()["baselineSnapshot"], serde_json::json!({"commit":"after","root":"/project"}));

        // A job over its limit stays as it is, instead of being left half reopened.
        let costly = attempt("reopen-over-limit", TaskStatus::Cancelled);
        let costly = store.set_usage(&costly.id, TaskUsage {input_tokens:None,output_tokens:None,cost_micros:Some(20),unknown_cost_turns:0}).unwrap();
        let mut data = costly.result_data.clone().unwrap();
        data["spendLimitMicros"] = serde_json::json!(10);
        let costly = store.set_result_data(&costly.id, costly.revision, &owner(), Some(data)).unwrap();
        assert!(reopen(&costly, costly.revision).unwrap_err().to_string().contains("spend limit"));
        assert_eq!(store.get(&costly.id).unwrap().unwrap(), costly);

        // Deck itself ended this one before it started.
        let queued = store.submit_human_request(request("reopen-refused", "Fix it"), "Fix it".into(), Some(destination())).unwrap();
        let refused = store.transition(&queued.id, queued.revision, &owner(), TaskStatus::Cancelled, None).unwrap();
        assert!(!stop_can_retry(&refused));
        assert!(reopen(&refused, refused.revision).is_err());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn an_approval_and_its_terms_are_one_save() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.create_proposal(owner(), "Fix it".into(), "Fix it".into()).unwrap();
        let queued = store.set_destination_with(&task.id, task.revision, &owner(), destination(), "Fix it".into(), |data| {
            data["mode"] = serde_json::json!(TaskMode::ReadOnly);
            data["checks"] = serde_json::json!([]);
        }).unwrap();
        assert_eq!(queued.revision, task.revision + 1, "nothing is saved between approving and its access");
        assert_eq!((queued.status, queued.mode), (TaskStatus::Queued, TaskMode::ReadOnly));
        assert_eq!(queued.result_data.as_ref().unwrap()["humanApproved"], true);
        assert_eq!(AssistantTasks::open(ledger(&path)).unwrap().get(&task.id).unwrap().unwrap(), queued);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn interrupted_pause_preserves_attempt_result_for_retry_and_rejects_late_result() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("pause-attempt", "Fix it"), "Fix it".into(), Some(destination())).unwrap();
        let (running, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        let paused = store.control(&task.id, running.revision, &owner(), DesiredState::Paused, Some(PauseReason::Manual)).unwrap();
        let stopped = store.finish_attempt(&task.id, &run, TaskOutcome {status:TaskStatus::Interrupted, result:Some("No checkpoint; retry required".into()), result_data:None, usage:None}).unwrap();
        assert_eq!(stopped.control, paused.control);
        assert!(stopped.attempts[0].finished_at_ms.is_some());
        let resumed = store.control(&task.id, stopped.revision, &owner(), DesiredState::Running, None).unwrap();
        let (retry, new_run) = store.begin_attempt(&task.id, resumed.revision, &owner()).unwrap();
        assert_ne!(new_run, run);
        assert_eq!(retry.attempts[0].result.as_deref(), Some("No checkpoint; retry required"));
        assert!(store.finish_attempt(&task.id, &run, TaskOutcome {status:TaskStatus::ReadyForReview,result:Some("late".into()),result_data:None,usage:None}).is_err());
    }

    #[test]
    fn a_retry_forgets_an_earlier_wait_for_the_checkout() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.prepare_handoff(HandoffPreparation { request_id: "wait".into(), batch_id:"wait".into(), owner:owner(), revision:1, original_request:"fix it".into(), brief:"fix it".into(), destination:destination(), mode:TaskMode::Isolated, review_criteria:vec![], lineage:None, context:None }).unwrap();
        let task = store.set_destination(&task.id, task.revision, &owner(), destination(), "fix it".into()).unwrap();
        let data = serde_json::json!({"checkoutWaitAtMs": 5, "startProblem": {"atMs": 6, "reason": "Git failed."}});
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(data.clone())).unwrap();
        let failed = store.transition(&task.id, task.revision, &owner(), TaskStatus::Failed, None).unwrap();
        assert_eq!(failed.result_data, Some(data));
        let queued = store.transition(&task.id, failed.revision, &owner(), TaskStatus::Queued, None).unwrap();
        assert_eq!(queued.result_data, Some(serde_json::json!({"startProblem": {"atMs": 6, "reason": "Git failed."}})));
    }

    #[test]
    fn manual_pause_blocks_start_and_survives_restart_and_stale_resume() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.prepare_handoff(HandoffPreparation { request_id: "pause-child".into(), batch_id:"pause".into(), owner:owner(), revision:1, original_request:"fix it".into(), brief:"fix it".into(), destination:destination(), mode:TaskMode::Isolated, review_criteria:vec![], lineage:None, context:None }).unwrap();
        let queued = store.set_destination(&task.id, task.revision, &owner(), destination(), "fix it".into()).unwrap();
        let paused = store.control(&task.id, queued.revision, &owner(), DesiredState::Paused, Some(PauseReason::Manual)).unwrap();
        assert!(store.begin_attempt(&task.id, paused.revision, &owner()).is_err());
        assert!(store.control(&task.id, queued.revision, &owner(), DesiredState::Running, None).is_err());
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let retained = reopened.get(&task.id).unwrap().unwrap();
        assert_eq!(retained.control.desired_state, DesiredState::Paused);
        assert_eq!(retained.control.pause_reason, Some(PauseReason::Manual));
        assert!(reopened.begin_attempt(&task.id, retained.revision, &owner()).is_err());
        let resumed = reopened.control(&task.id, retained.revision, &owner(), DesiredState::Running, None).unwrap();
        let (started, _) = reopened.begin_attempt(&task.id, resumed.revision, &owner()).unwrap();
        assert_eq!(started.attempts.len(), 1);
    }

    #[test]
    fn handoff_prepare_is_payload_bound_durable_and_proposal_only() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let input = HandoffPreparation { request_id: "child-1".into(), batch_id: "batch-1".into(), owner: owner(), revision: 7, original_request: "Ask Null to fix login and Jigga to test billing".into(), brief: "Fix login".into(), destination: destination(), mode: TaskMode::Isolated, review_criteria: vec!["Login works".into()], lineage: None, context:None };
        let task = store.prepare_handoff(input.clone()).unwrap();
        assert_eq!(task.status, TaskStatus::Proposed);
        assert_eq!(task.mode, TaskMode::Isolated);
        assert_ne!(task.original_request, task.brief);
        assert!(task.execution_thread_id.is_none());
        assert_eq!(task.result_data.as_ref().unwrap()["batchId"], "batch-1");
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        assert_eq!(reopened.prepare_handoff(input.clone()).unwrap(), task);
        for field in ["brief", "mode", "revision", "batchId", "owner", "destination", "originalRequest", "reviewCriteria"] {
            let mut changed = serde_json::to_value(&input).unwrap();
            changed[field] = match field { "mode" => serde_json::json!("read_only"), "revision" => serde_json::json!(8), "owner" => serde_json::json!({"workspaceId":"other","cwd":"/repo","hostId":"local","conversationId":"parent"}), "destination" => serde_json::json!({"threadId":"elsewhere","workers":["null"],"newThread":false}), "reviewCriteria" => serde_json::json!(["different"]), _ => serde_json::json!("different") };
            assert_eq!(reopened.prepare_handoff(serde_json::from_value(changed).unwrap()).unwrap_err().kind, TaskErrorKind::RequestIdConflict);
        }
        assert_eq!(reopened.submit_human_request(request("child-1", "different human text"), "brief".into(), Some(destination())).unwrap_err().kind, TaskErrorKind::RequestIdConflict);
        reopened.submit_human_request(request("human-1", "Human work"), "brief".into(), Some(destination())).unwrap();
        let mut human_conflict = input.clone(); human_conflict.request_id = "human-1".into();
        assert_eq!(reopened.prepare_handoff(human_conflict).unwrap_err().kind, TaskErrorKind::RequestIdConflict);
        assert_eq!(reopened.list(None).unwrap().len(), 2);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn requested_isolation_is_visible_before_startup_and_survives_needs_you() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("isolated-startup", "Fix it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({"mode":"isolated"}))).unwrap();
        assert_eq!(task.mode, TaskMode::Isolated);
        let task = store.transition(&task.id, task.revision, &owner(), TaskStatus::NeedsYou, Some("Workspace startup needs attention".into())).unwrap();
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let restored = reopened.get(&task.id).unwrap().unwrap();
        assert_eq!(restored.status, TaskStatus::NeedsYou);
        assert_eq!(restored.mode, TaskMode::Isolated);
        assert!(restored.attempts.is_empty());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn provider_usage_deltas_accumulate_without_inventing_missing_metrics() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("usage", "Fix it"), "brief".into(), Some(destination())).unwrap();
        let (task, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: None, output_tokens: None, cost_micros: Some(7), unknown_cost_turns: 0 }).unwrap();
        let updated = store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: Some(5), output_tokens: None, cost_micros: Some(3), unknown_cost_turns: 0 }).unwrap();
        assert_eq!(updated.revision, task.revision, "usage events don't invalidate human actions");
        assert_eq!(updated.usage, Some(TaskUsage { input_tokens: Some(5), output_tokens: None, cost_micros: Some(10), unknown_cost_turns: 0 }));
        let done = store.finish_attempt(&task.id, &run, TaskOutcome { status: TaskStatus::ReadyForReview, result: None, result_data: None, usage: None }).unwrap();
        assert_eq!(done.usage, updated.usage);
        assert_eq!(done.attempts[0].usage, updated.usage);
        assert!(store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: None, output_tokens: Some(99), cost_micros: None, unknown_cost_turns: 0 }).is_err());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn a_task_waiting_on_an_approval_survives_restart_and_resumes_on_retry() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("waiting", "Review it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({"mode":"read_only","diff":"+kept"}))).unwrap();
        let (task, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        store.set_run_waits(&task.id, &run, vec![serde_json::json!({"id":"approval-1"})], vec![]).unwrap();
        drop(store);
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let restored = reopened.get(&task.id).unwrap().unwrap();
        assert_eq!(restored.status, TaskStatus::NeedsYou, "a step waiting for the user is not given up as interrupted");
        assert!(restored.attempts[0].finished_at_ms.is_some(), "the dead attempt is closed");
        let data = restored.result_data.clone().unwrap();
        assert_eq!(data["diff"], "+kept", "review data survives the restart");
        assert_eq!(data["pendingApprovals"], serde_json::json!([]), "the dead in-memory approval is cleared");
        assert_eq!(restored.result.as_deref(), Some(RESTART_WAIT_NOTE));
        let (resumed, _) = reopened.begin_attempt(&restored.id, restored.revision, &owner()).unwrap();
        assert_eq!(resumed.attempts.len(), 2, "Retry runs the step again as a new attempt");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn unknown_cost_pauses_a_task_with_a_spend_limit_until_accepted() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("unknown", "Review it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({"mode":"read_only","spendLimitMicros":10}))).unwrap();
        let (task, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        let unpriced = store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: Some(20), output_tokens: None, cost_micros: None, unknown_cost_turns: 1 }).unwrap();
        assert_eq!(unpriced.result_data.as_ref().unwrap()["budgetPaused"], true, "a limit with an unreported cost pauses");
        assert!(budget_hit(unpriced.result_data.as_ref(), unpriced.usage.as_ref()));
        assert!(budget_pause_text(unpriced.result_data.as_ref(), unpriced.usage.as_ref()).contains("needs your OK to continue"));
        let mut data = unpriced.result_data.clone().unwrap();
        data["unknownCostAccepted"] = serde_json::json!(true);
        let accepted = store.set_result_data(&task.id, unpriced.revision, &owner(), Some(data)).unwrap();
        assert!(!budget_hit(accepted.result_data.as_ref(), accepted.usage.as_ref()), "accepting the unknown cost lets the task continue");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn spend_pause_persists_and_rejects_late_events_and_resume_below_limit() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("cap", "Review it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({"mode":"read_only","spendLimitMicros":10}))).unwrap();
        let (task, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        let unknown = store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: Some(20), output_tokens: None, cost_micros: None, unknown_cost_turns: 1 }).unwrap();
        assert_eq!(unknown.result_data.as_ref().unwrap()["budgetPaused"], true, "an unreported cost pauses a task that has a spend limit");
        let met = store.add_run_usage(&task.id, &run, TaskUsage { input_tokens: None, output_tokens: None, cost_micros: Some(10), unknown_cost_turns: 0 }).unwrap();
        assert_eq!(met.result_data.as_ref().unwrap()["budgetPaused"], true);
        store.set_run_waiting(&task.id, &run, true).unwrap();
        let paused = store.finish_attempt(&task.id, &run, TaskOutcome { status: TaskStatus::NeedsYou, result: Some("Spend limit reached".into()), result_data: met.result_data, usage: None }).unwrap();
        assert!(paused.attempts[0].finished_at_ms.is_some());
        assert!(store.begin_attempt(&paused.id, paused.revision, &owner()).is_err());
        assert!(store.finish_attempt(&task.id, &run, TaskOutcome { status: TaskStatus::ReadyForReview, result: None, result_data: None, usage: None }).is_err());
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let restored = reopened.get(&task.id).unwrap().unwrap();
        assert_eq!(restored.status, TaskStatus::NeedsYou, "a settled spend pause survives restart without starting work");
        let mut data = restored.result_data.clone().unwrap(); data["spendLimitMicros"] = serde_json::json!(20); data["unknownCostAccepted"] = serde_json::json!(true);
        let raised = reopened.set_result_data(&restored.id, restored.revision, &owner(), Some(data)).unwrap();
        let (resumed, next_run) = reopened.begin_attempt(&raised.id, raised.revision, &owner()).unwrap();
        assert_eq!(resumed.attempts.len(), 2); assert_ne!(next_run, run);
        assert_eq!(resumed.result_data.unwrap()["budgetPaused"], false);
        assert!(reopened.add_run_usage(&task.id, &run, TaskUsage { input_tokens: None, output_tokens: None, cost_micros: Some(99), unknown_cost_turns: 0 }).is_err());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn settlement_preserves_notes_and_limits_written_after_the_worker_snapshot() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("race", "Review it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({
            "spendLimitMicros": 100, "queuedNotes": [], "budgetPaused": false,
            "taskHistory": [{"atMs": 1, "kind": "request", "text": "Review it"}]
        }))).unwrap();
        let (running, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        let mut stale_result = running.result_data.clone().unwrap();
        stale_result["taskHistory"].as_array_mut().unwrap().push(serde_json::json!({"atMs": 3, "kind": "result", "text": "Findings"}));
        let used = store.add_run_usage(&task.id, &run, TaskUsage { cost_micros: Some(10), input_tokens: None, output_tokens: None, unknown_cost_turns: 0 }).unwrap();
        let mut latest = used.result_data.clone().unwrap();
        latest["spendLimitMicros"] = serde_json::json!(5);
        latest["queuedNotes"] = serde_json::json!(["Keep archived chats untouched"]);
        latest["taskHistory"].as_array_mut().unwrap().push(serde_json::json!({"atMs": 2, "kind": "note", "text": "Keep archived chats untouched"}));
        store.set_result_data(&task.id, used.revision, &owner(), Some(latest)).unwrap();
        let settled = store.finish_attempt(&task.id, &run, TaskOutcome {
            status: TaskStatus::ReadyForReview, result: Some("Findings".into()), result_data: Some(stale_result), usage: None,
        }).unwrap();
        let data = settled.result_data.unwrap();
        assert_eq!(data["spendLimitMicros"], 5);
        assert_eq!(data["queuedNotes"], serde_json::json!(["Keep archived chats untouched"]));
        assert_eq!(data["taskHistory"].as_array().unwrap().len(), 3);
        assert_eq!(data["taskHistory"][1]["kind"], "note");
        assert_eq!(settled.status, TaskStatus::NeedsYou);
        assert_eq!(data["budgetPaused"], true);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn settlement_keeps_terminal_wait_clears_over_a_stale_worker_snapshot() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("wait-settlement", "Review it"), "brief".into(), Some(destination())).unwrap();
        let task = store.set_result_data(&task.id, task.revision, &owner(), Some(serde_json::json!({
            "pendingApprovals": [], "pendingQuestions": [], "budgetPaused": false
        }))).unwrap();
        let (running, run) = store.begin_attempt(&task.id, task.revision, &owner()).unwrap();
        let mut stale_result = running.result_data.clone().unwrap();
        stale_result["pendingQuestions"] = serde_json::json!([{"request":"question-1","id":"null","questions":[{"question":"Which?"}]}]);
        store.set_run_waits(&task.id, &run, vec![], vec![serde_json::json!({"request":"question-1","id":"null","questions":[{"question":"Which?"}]})]).unwrap();
        store.set_run_waits(&task.id, &run, vec![], vec![]).unwrap();
        let settled = store.finish_attempt(&task.id, &run, TaskOutcome {
            status: TaskStatus::ReadyForReview, result: Some("Findings".into()), result_data: Some(stale_result), usage: None,
        }).unwrap();
        let data = settled.result_data.unwrap();
        assert_eq!(data["pendingApprovals"], serde_json::json!([]));
        assert_eq!(data["pendingQuestions"], serde_json::json!([]));
        assert_eq!(settled.status, TaskStatus::ReadyForReview);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn human_request_is_durable_and_deduplicated_with_full_binding() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let first = store
            .submit_human_request(
                request("client-1", "Fix the bug"),
                "brief".into(),
                Some(destination()),
            )
            .unwrap();
        let duplicate = store
            .submit_human_request(
                request("client-1", "Fix the bug"),
                "different brief".into(),
                Some(destination()),
            )
            .unwrap();
        assert_eq!(first.id, duplicate.id);
        assert_eq!(
            store
                .submit_human_request(request("client-1", "Fix the bug"), "ignored".into(), None)
                .unwrap()
                .id,
            first.id
        );
        let mut conflict = request("client-1", "Different text");
        assert_eq!(
            store
                .submit_human_request(conflict.clone(), "brief".into(), Some(destination()))
                .unwrap_err()
                .kind,
            TaskErrorKind::RequestIdConflict
        );
        conflict.text = "Fix the bug".into();
        conflict.owner.host_id = "remote".into();
        assert_eq!(
            store
                .submit_human_request(conflict, "brief".into(), Some(destination()))
                .unwrap_err()
                .kind,
            TaskErrorKind::RequestIdConflict
        );

        drop(store);
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let restored = reopened.get(&first.id).unwrap().unwrap();
        assert_eq!(restored.status, TaskStatus::Queued, "a task that never started stays queued across a restart");
        assert_eq!(restored.original_request, first.original_request);
        assert_eq!(reopened.submit_human_request(request("client-1", "Fix the bug"), "ignored".into(), Some(destination())).unwrap().id, first.id);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn unresolved_request_needs_clarification_and_proposal_stays_proposed() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let unresolved = HumanRequest {
            request_id: "clarify".into(),
            owner: owner(),
            text: "Do something".into(),
            destination: None,
        };
        let task = store
            .submit_human_request(unresolved, "brief".into(), None)
            .unwrap();
        assert_eq!(task.status, TaskStatus::NeedsClarification);
        let queued = store
            .set_destination(
                &task.id,
                task.revision,
                &owner(),
                destination(),
                "resolved brief".into(),
            )
            .unwrap();
        assert_eq!(queued.status, TaskStatus::Queued);
        assert_eq!(queued.parent_thread_id.as_deref(), Some("child"));
        let proposal = store
            .create_proposal(owner(), "Maybe do it".into(), "brief".into())
            .unwrap();
        assert_eq!(proposal.status, TaskStatus::Proposed);
        assert!(proposal.usage.is_none());
        assert_eq!(
            store
                .begin_attempt(&proposal.id, proposal.revision, &owner())
                .unwrap_err()
                .kind,
            TaskErrorKind::InvalidTransition
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn authority_and_revision_guard_task_actions() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        let mut intruder = owner();
        intruder.workspace_id = "other".into();
        assert_eq!(
            store
                .transition(
                    &task.id,
                    task.revision,
                    &intruder,
                    TaskStatus::Cancelled,
                    None
                )
                .unwrap_err()
                .kind,
            TaskErrorKind::NotOwner
        );
        let queued = store
            .transition(&task.id, task.revision, &owner(), TaskStatus::Running, None)
            .unwrap_err();
        assert_eq!(queued.kind, TaskErrorKind::InvalidTransition);
        let cancelled = store
            .transition(
                &task.id,
                task.revision,
                &owner(),
                TaskStatus::Cancelled,
                None,
            )
            .unwrap();
        assert_eq!(
            store
                .transition(
                    &task.id,
                    task.revision,
                    &owner(),
                    TaskStatus::Cancelled,
                    None
                )
                .unwrap_err()
                .kind,
            TaskErrorKind::StaleRevision
        );
        assert_eq!(cancelled.status, TaskStatus::Cancelled);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn interrupted_runs_recover_without_redispatch_and_ready_review_keeps_ownership() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        let (running, run_id) = store
            .begin_attempt(&task.id, task.revision, &owner())
            .unwrap();
        assert_eq!(running.attempts[0].run_id, run_id);
        assert!(run_id.ends_with("1"));
        let recovered = AssistantTasks::open(ledger(&path)).unwrap();
        let interrupted = recovered.get(&task.id).unwrap().unwrap();
        assert_eq!(interrupted.status, TaskStatus::Interrupted);
        assert_eq!(interrupted.attempts[0].status, TaskStatus::Interrupted);
        assert_eq!(interrupted.attempts.len(), 1);
        let (retry, second_run) = recovered
            .begin_attempt(&task.id, interrupted.revision, &owner())
            .unwrap();
        assert_ne!(second_run, run_id);
        assert_eq!(retry.attempts.len(), 2);
        let review = recovered
            .transition(
                &task.id,
                retry.revision,
                &owner(),
                TaskStatus::ReadyForReview,
                None,
            )
            .unwrap();
        assert_eq!(
            review.attempts.last().unwrap().review_revision,
            Some(review.revision)
        );
        drop(recovered);
        let opened = AssistantTasks::open(ledger(&path)).unwrap();
        assert_eq!(opened.get(&task.id).unwrap().unwrap(), review);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn continuation_invalidates_old_review_and_attempt_ids_are_monotonic() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        let (running, first_run) = store
            .begin_attempt(&task.id, task.revision, &owner())
            .unwrap();
        let review = store
            .transition(
                &task.id,
                running.revision,
                &owner(),
                TaskStatus::ReadyForReview,
                None,
            )
            .unwrap();
        let (continued, second_run) = store
            .begin_attempt(&task.id, review.revision, &owner())
            .unwrap();
        assert_eq!(continued.attempts[0].review_revision, None);
        assert_eq!(continued.attempts[1].number, 2);
        assert_ne!(first_run, second_run);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn old_run_completion_cannot_finish_a_later_attempt_and_usage_is_partial() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        let (_first, first_run) = store
            .begin_attempt(&task.id, task.revision, &owner())
            .unwrap();
        let review = store
            .finish_attempt(
                &task.id,
                &first_run,
                TaskOutcome {
                    status: TaskStatus::ReadyForReview,
                    result: Some("Done".into()),
                    result_data: Some(serde_json::json!({"diff": "...", "checks": ["ok"]})),
                    usage: Some(TaskUsage {
                        input_tokens: Some(12),
                        output_tokens: None,
                        cost_micros: Some(45),
                        unknown_cost_turns: 0,
                    }),
                },
            )
            .unwrap();
        let (second, second_run) = store
            .begin_attempt(&task.id, review.revision, &owner())
            .unwrap();
        assert_ne!(first_run, second_run);
        assert_eq!(
            store
                .finish_attempt(
                    &task.id,
                    &first_run,
                    TaskOutcome {
                        status: TaskStatus::Failed,
                        result: None,
                        result_data: None,
                        usage: None
                    }
                )
                .unwrap_err()
                .kind,
            TaskErrorKind::StaleRevision
        );
        assert_eq!(
            store.get(&task.id).unwrap().unwrap().attempts.len(),
            second.attempts.len()
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn approval_wait_and_usage_updates_do_not_stale_task_actions() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        let (running, run_id) = store
            .begin_attempt(&task.id, task.revision, &owner())
            .unwrap();
        let waiting = store.set_run_waiting(&task.id, &run_id, true).unwrap();
        assert_eq!(waiting.revision, running.revision);
        let resumed = store.set_run_waiting(&task.id, &run_id, false).unwrap();
        assert_eq!(resumed.revision, running.revision);
        let updated = store
            .record_run_usage(
                &task.id,
                &run_id,
                TaskUsage {
                    input_tokens: Some(10),
                    output_tokens: None,
                    cost_micros: None,
                    unknown_cost_turns: 1,
                },
            )
            .unwrap();
        assert_eq!(updated.revision, running.revision);
        assert_eq!(
            updated.attempts[0].usage.as_ref().unwrap().input_tokens,
            Some(10)
        );
        assert_eq!(
            store
                .transition(
                    &task.id,
                    running.revision,
                    &owner(),
                    TaskStatus::Cancelled,
                    None
                )
                .unwrap()
                .status,
            TaskStatus::Cancelled
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn queued_tasks_that_never_started_stay_queued_after_restart() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let first = store
            .submit_human_request(
                request("first", "Do it"),
                "brief".into(),
                Some(destination()),
            )
            .unwrap();
        let (started, _) = store
            .begin_attempt(&first.id, first.revision, &owner())
            .unwrap();
        let failed = store
            .transition(
                &first.id,
                started.revision,
                &owner(),
                TaskStatus::Failed,
                None,
            )
            .unwrap();
        let queued_retry = store
            .transition(
                &first.id,
                failed.revision,
                &owner(),
                TaskStatus::Queued,
                None,
            )
            .unwrap();
        let second = store
            .submit_human_request(
                request("second", "Also do it"),
                "brief".into(),
                Some(destination()),
            )
            .unwrap();
        drop(store);
        let recovered = AssistantTasks::open(ledger(&path)).unwrap();
        assert_eq!(
            recovered.get(&first.id).unwrap().unwrap().status,
            TaskStatus::Interrupted
        );
        assert_eq!(
            recovered.get(&second.id).unwrap().unwrap().status,
            TaskStatus::Queued,
            "a queued task that never started stays queued across a restart"
        );
        assert_eq!(queued_retry.attempts.len(), 1);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn tombstones_prevent_execution_thread_resurrection() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store
            .create_proposal(owner(), "Do it".into(), "brief".into())
            .unwrap();
        store
            .bind_execution(
                &task.id,
                task.revision,
                &owner(),
                "child".into(),
                TaskMode::InPlace,
                Some(serde_json::json!({"baseline":"rev-a"})),
            )
            .unwrap();
        store.tombstone_execution("child").unwrap();
        assert!(store.execution("child").unwrap().unwrap().is_tombstoned());
        assert_eq!(
            store
                .bind_execution(
                    &task.id,
                    store.get(&task.id).unwrap().unwrap().revision,
                    &owner(),
                    "child".into(),
                    TaskMode::InPlace,
                    None
                )
                .unwrap_err()
                .kind,
            TaskErrorKind::Tombstoned
        );
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn failed_disk_write_rolls_back_memory_and_consumes_no_request_id() {
        let root = folder();
        std::fs::create_dir_all(&root).unwrap();
        let ledger = root.join("ledger.json");
        let disk = crate::authority_file::fixture_path(&ledger);
        let store = AssistantTasks::open(&ledger).unwrap();
        std::fs::create_dir(&disk).unwrap();
        assert_eq!(
            store
                .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
                .unwrap_err()
                .kind,
            TaskErrorKind::Storage
        );
        assert!(store.list(None).unwrap().is_empty());
        std::fs::remove_dir(&disk).unwrap();
        let task = store
            .submit_human_request(request("r", "Do it"), "brief".into(), Some(destination()))
            .unwrap();
        assert!(task.id.ends_with("1"));
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_announcement_cannot_begin_or_create_room() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("gate-pending", "Do it"), "brief".into(), Some(destination())).unwrap();
        let gate = AnnouncementGate {
            announcement_id: "ann-1".into(),
            assistant_id: "asst-1".into(),
            source_event_id: "pe-1".into(),
            message_id: None,
            released_at_ms: None,
        };
        store.set_announcement_gate(&task.id, gate).unwrap();
        assert!(store.begin_attempt(&task.id, store.get(&task.id).unwrap().unwrap().revision, &owner()).is_err(), "task with unreleased gate must not begin");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn announcement_gate_identity_cannot_change_on_retry() {
        let path=folder();let store=AssistantTasks::open(ledger(&path)).unwrap();
        let prep=HandoffPreparation {request_id:"gate-identity".into(),batch_id:"batch".into(),owner:owner(),revision:1,original_request:"Do it".into(),brief:"brief".into(),destination:destination(),mode:TaskMode::ReadOnly,review_criteria:vec![],lineage:None,context:None};
        let gate=AnnouncementGate {announcement_id:"same-announcement".into(),assistant_id:"owner".into(),source_event_id:"source".into(),message_id:None,released_at_ms:None};
        let task=store.prepare_handoff_authorized_gated(prep.clone(),None,Some(gate.clone()),vec![]).unwrap();
        drop(store);let reopened=AssistantTasks::open(ledger(&path)).unwrap();
        assert_eq!(reopened.get(&task.id).unwrap().unwrap().announcement_gate,Some(gate.clone()),"the very first durable task record includes its barrier");
        let mut changed=gate;changed.source_event_id="different-source".into();
        assert!(reopened.prepare_handoff_authorized_gated(prep,None,Some(changed),vec![]).is_err(),"same announcement id must not authorize a different source event");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn announcement_commit_releases_once() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let task = store.submit_human_request(request("gate-release", "Do it"), "brief".into(), Some(destination())).unwrap();
        let gate = AnnouncementGate {
            announcement_id: "ann-2".into(),
            assistant_id: "asst-1".into(),
            source_event_id: "pe-1".into(),
            message_id: Some("pm-1".into()),
            released_at_ms: None,
        };
        store.set_announcement_gate(&task.id, gate).unwrap();
        assert!(store.begin_attempt(&task.id, store.get(&task.id).unwrap().unwrap().revision, &owner()).is_err());
        let released = store.release_announcement_gate(&task.id, now_ms()).unwrap();
        assert!(released.announcement_gate.as_ref().unwrap().released_at_ms.is_some());
        let (running, _) = store.begin_attempt(&task.id, released.revision, &owner()).unwrap();
        assert_eq!(running.status, TaskStatus::Running);
        // Second release is idempotent
        let again = store.release_announcement_gate(&task.id, now_ms()).unwrap();
        assert_eq!(again.announcement_gate.as_ref().unwrap().released_at_ms, released.announcement_gate.as_ref().unwrap().released_at_ms);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn restart_new_thread_preserves_preparation_revision() {
        let path = folder();
        let store = AssistantTasks::open(ledger(&path)).unwrap();
        let original_revision = 42u64;
        let prep = HandoffPreparation {
            request_id: "rev-preserve".into(),
            batch_id: "batch-rev".into(),
            owner: owner(),
            revision: original_revision,
            original_request: "Fix it".into(),
            brief: "Fix it".into(),
            destination: destination(),
            mode: TaskMode::Isolated,
            review_criteria: vec![],
            lineage: None,
            context: None,
        };
        let task = store.prepare_handoff(prep.clone()).unwrap();
        assert_eq!(task.result_data.as_ref().unwrap()["monitorRevision"], original_revision);
        drop(store);
        let reopened = AssistantTasks::open(ledger(&path)).unwrap();
        let same = reopened.prepare_handoff(prep).unwrap();
        assert_eq!(same.id, task.id);
        assert_eq!(same.result_data.as_ref().unwrap()["monitorRevision"], original_revision, "preparation revision must be preserved across restart");
        std::fs::remove_dir_all(path).unwrap();
    }
}
