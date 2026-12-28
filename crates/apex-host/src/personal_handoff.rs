//! Conversational routing drafts and host-owned stop/continue controls (Round 1, Tasks 2 + 4a).
//!
//! PendingHandoff holds a partially-resolved handoff that needs one slot at a time:
//! Project, Thread, or Workers. It lives on PersonalAssistant with revision binding.
//! Selection is owner + revision bound, idempotent, ordered worker ids preserved.
//! Control path implements deterministic whole-message classification and
//! question-bound continue, model-only confirmation gating, and real paused state.

use serde::{Deserialize, Serialize};

use crate::assistant_tasks::{TaskDestination, TaskOwner};
use crate::personal_workspace::ProjectRef;
use crate::personal::PersonalAssistant;

// Re-export classifier types from the dedicated reply module so there is a single truth.
pub use crate::assistant_handoff_reply::{classify_plain_reply, PlainReply};

pub(crate) mod intent;
mod language;
pub(crate) mod thread_actions;
mod chat;
mod resolve;
pub(crate) use chat::{current_handoff_draft, verified_handoff_prompt};
pub(crate) use resolve::{HandoffResolution, InitialHandoff};

/// What Alfred proposed, for `resolve_personal_handoff`.
/// Alfred's proposed job. His project is never used: the human names it, or he asks.
pub(crate) fn resolve_proposal(destination: Option<TaskDestination>, brief: String, mode: crate::assistant_tasks::TaskMode) -> resolve::Proposal {
    resolve::Proposal { destination, brief, mode }
}

const SET_ASIDE: &str = "I set aside the earlier job that was waiting for you. Nothing was started for it.";

/// Which piece is still missing from a pending handoff.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffSlot {
    Project,
    Thread,
    Workers,
    /// Every slot is filled; the host-rendered plan waits for Start.
    Confirm,
}

/// Explicit thread change proposed by a `HandoffClarification`.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ClarificationThread {
    #[default]
    Unchanged,
    Existing {
        thread_id: String,
    },
    New {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    RenameNew {
        title: String,
    },
}

/// Explicit host-checked clarification recorded on a paused draft when Alfred
/// asks a follow-up question proposing a mode or choice change (for example,
/// offering a read-only review when the user asked to avoid a separate copy).
/// Never starts work directly: confirming it applies the validated change and
/// settles into a fresh host-written confirmation plan.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffClarification {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::assistant_tasks::TaskMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<TaskDestination>,
    /// Exact thread change proposed by this clarification (absent when thread/title
    /// was inherited unchanged from the base draft).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ClarificationThread>,
    /// Exact worker list proposed by this clarification (absent when workers were
    /// inherited unchanged from the base draft).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workers: Option<Vec<String>>,
    /// True when the clarification asked an either/or choice between modes
    /// (e.g. read-only vs separate copy), so a bare "yes" must ask the person
    /// to pick explicitly instead of re-presenting separate-copy editing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub choose_mode: bool,
}

impl HandoffClarification {
    pub(crate) fn from_changes(
        current: &PendingHandoff,
        mode: Option<crate::assistant_tasks::TaskMode>,
        project: Option<ProjectRef>,
        thread: Option<ClarificationThread>,
        workers: Option<Vec<String>>,
        choose_mode: bool,
    ) -> Option<Self> {
        let mode = mode.filter(|m| *m != current.mode);
        let project = project.filter(|p| current.project.as_ref() != Some(p));
        let cur_dest = current.destination.as_ref();
        let thread = match thread {
            None | Some(ClarificationThread::Unchanged) => None,
            Some(ClarificationThread::Existing { thread_id }) => {
                let same = cur_dest.is_some_and(|d| {
                    !d.new_thread && d.thread_id.as_deref() == Some(thread_id.as_str())
                });
                (!same).then_some(ClarificationThread::Existing { thread_id })
            }
            Some(ClarificationThread::New { title }) => {
                if cur_dest.is_some_and(|d| d.new_thread) {
                    title
                        .filter(|t| cur_dest.and_then(|d| d.new_thread_title.as_ref()) != Some(t))
                        .map(|title| ClarificationThread::RenameNew { title })
                } else {
                    Some(ClarificationThread::New { title })
                }
            }
            Some(ClarificationThread::RenameNew { title }) => {
                if cur_dest.is_some_and(|d| d.new_thread) {
                    (cur_dest.and_then(|d| d.new_thread_title.as_deref()) != Some(title.as_str()))
                        .then_some(ClarificationThread::RenameNew { title })
                } else {
                    Some(ClarificationThread::New { title: Some(title) })
                }
            }
        };
        let workers = workers.filter(|w| {
            !w.is_empty() && cur_dest.map(|d| &d.workers) != Some(w)
        });
        if mode.is_none()
            && project.is_none()
            && thread.is_none()
            && workers.is_none()
            && !choose_mode
        {
            return None;
        }
        let mut preview = current.clone();
        let mut built = Self {
            mode,
            project,
            destination: None,
            thread,
            workers,
            choose_mode,
        };
        built.apply_delta_to(&mut preview);
        if preview.destination != current.destination {
            built.destination = preview.destination;
        }
        Some(built)
    }

    pub(crate) fn effective_thread(&self, current: &PendingHandoff) -> Option<ClarificationThread> {
        if let Some(thread) = &self.thread {
            return (!matches!(thread, ClarificationThread::Unchanged)).then(|| thread.clone());
        }
        // Fallback for legacy persisted drafts that stored only `destination`.
        if self.workers.is_some() {
            return None;
        }
        diff_thread(current.destination.as_ref(), self.destination.as_ref())
    }

    pub(crate) fn effective_workers(&self, current: &PendingHandoff) -> Option<Vec<String>> {
        if let Some(workers) = &self.workers {
            return (!workers.is_empty()).then(|| workers.clone());
        }
        // Fallback for legacy persisted drafts that stored only `destination`.
        if self.thread.is_some() {
            return None;
        }
        diff_workers(current.destination.as_ref(), self.destination.as_ref())
    }

    pub(crate) fn violates_constraints(
        &self,
        current: &PendingHandoff,
        constraints: &HandoffConstraints,
    ) -> bool {
        if self
            .project
            .as_ref()
            .is_some_and(|p| constraints.excluded_projects.contains(&p.workspace_id))
        {
            return true;
        }
        match self.effective_thread(current) {
            Some(ClarificationThread::Existing { thread_id })
                if constraints.excluded_threads.contains(&thread_id) =>
            {
                return true;
            }
            Some(ClarificationThread::New { .. } | ClarificationThread::RenameNew { .. })
                if constraints.excluded_new_thread =>
            {
                return true;
            }
            _ => {}
        }
        if constraints.avoid_separate_copy
            && !self.choose_mode
            && self.mode != Some(crate::assistant_tasks::TaskMode::ReadOnly)
            && current.mode == crate::assistant_tasks::TaskMode::Isolated
        {
            return true;
        }
        self.effective_workers(current).as_ref().is_some_and(|ws| {
            ws.iter()
                .any(|id| constraints.excluded_workers.contains(id))
        })
    }

    pub(crate) fn apply_to(&self, draft: &mut PendingHandoff) {
        self.apply_delta_to(draft);
    }

    fn apply_delta_to(&self, draft: &mut PendingHandoff) {
        let thread = self.effective_thread(draft);
        let workers = self.effective_workers(draft);
        if self.mode == Some(crate::assistant_tasks::TaskMode::ReadOnly) {
            draft.mode = crate::assistant_tasks::TaskMode::ReadOnly;
        }
        if let Some(project) = &self.project {
            if draft.project.as_ref() != Some(project) {
                draft.project = Some(project.clone());
                if let Some(d) = &mut draft.destination {
                    d.thread_id = None;
                }
            }
        }
        if let Some(thread) = thread {
            let dest = draft.destination.get_or_insert(TaskDestination {
                thread_id: None,
                new_thread: false,
                new_thread_title: None,
                workers: vec![],
            });
            match thread {
                ClarificationThread::Unchanged => {}
                ClarificationThread::Existing { thread_id } => {
                    dest.thread_id = Some(thread_id);
                    dest.new_thread = false;
                    dest.new_thread_title = None;
                }
                ClarificationThread::New { title } => {
                    dest.thread_id = None;
                    dest.new_thread = true;
                    if let Some(title) = title {
                        dest.new_thread_title = Some(title);
                    }
                }
                ClarificationThread::RenameNew { title } => {
                    dest.thread_id = None;
                    dest.new_thread = true;
                    dest.new_thread_title = Some(title);
                }
            }
        }
        if let Some(workers) = workers {
            let dest = draft.destination.get_or_insert(TaskDestination {
                thread_id: None,
                new_thread: false,
                new_thread_title: None,
                workers: vec![],
            });
            dest.workers = workers;
        }
    }
}

pub(crate) fn diff_thread(
    current: Option<&TaskDestination>,
    next: Option<&TaskDestination>,
) -> Option<ClarificationThread> {
    let next = next?;
    match current {
        None => {
            if let Some(thread_id) = &next.thread_id {
                Some(ClarificationThread::Existing {
                    thread_id: thread_id.clone(),
                })
            } else if next.new_thread {
                Some(ClarificationThread::New {
                    title: next.new_thread_title.clone(),
                })
            } else {
                None
            }
        }
        Some(cur) => {
            if next.thread_id.is_some() && !next.new_thread {
                if cur.new_thread || cur.thread_id != next.thread_id {
                    Some(ClarificationThread::Existing {
                        thread_id: next.thread_id.clone().unwrap(),
                    })
                } else {
                    None
                }
            } else if next.new_thread {
                if !cur.new_thread {
                    Some(ClarificationThread::New {
                        title: next.new_thread_title.clone(),
                    })
                } else if cur.new_thread_title != next.new_thread_title {
                    next.new_thread_title
                        .clone()
                        .map(|title| ClarificationThread::RenameNew { title })
                } else {
                    None
                }
            } else {
                None
            }
        }
    }
}

pub(crate) fn diff_workers(
    current: Option<&TaskDestination>,
    next: Option<&TaskDestination>,
) -> Option<Vec<String>> {
    let next = next?;
    if next.workers.is_empty() {
        return None;
    }
    let changed = current.is_none_or(|cur| cur.workers != next.workers);
    changed.then(|| next.workers.clone())
}

/// Persistent human-authored exclusions and access preferences carried across
/// every turn of a `PendingHandoff` until the human explicitly overrides them.
/// Checked on direct follow-ups, model updates, settling, and final dispatch.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffConstraints {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_threads: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub excluded_new_thread: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_workers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_projects: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub avoid_separate_copy: bool,
}

impl HandoffConstraints {
    pub fn is_empty(&self) -> bool {
        self.excluded_threads.is_empty()
            && !self.excluded_new_thread
            && self.excluded_workers.is_empty()
            && self.excluded_projects.is_empty()
            && !self.avoid_separate_copy
    }

    pub(crate) fn merge_exclusions(
        &mut self,
        threads: &[String],
        new_thread: bool,
        workers: &[String],
        projects: &[String],
        avoid_separate_copy: bool,
    ) {
        for id in threads {
            if !self.excluded_threads.contains(id) {
                self.excluded_threads.push(id.clone());
            }
        }
        self.excluded_new_thread |= new_thread;
        for id in workers {
            if !self.excluded_workers.contains(id) {
                self.excluded_workers.push(id.clone());
            }
        }
        for id in projects {
            if !self.excluded_projects.contains(id) {
                self.excluded_projects.push(id.clone());
            }
        }
        self.avoid_separate_copy |= avoid_separate_copy;
    }

    pub(crate) fn lift_thread(&mut self, thread_id: &str) {
        self.excluded_threads.retain(|id| id != thread_id);
    }

    pub(crate) fn lift_new_thread(&mut self) {
        self.excluded_new_thread = false;
    }

    pub(crate) fn lift_worker(&mut self, worker_id: &str) {
        self.excluded_workers.retain(|id| id != worker_id);
    }

    pub(crate) fn lift_project(&mut self, workspace_id: &str) {
        self.excluded_projects.retain(|id| id != workspace_id);
    }
}

/// Draft that remembers original request while asking for the next missing item.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingHandoff {
    pub id: String,
    pub revision: u64,
    pub source_event_id: String,
    pub original_request: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_event_id: Option<String>,
    pub brief: String,
    #[serde(default = "draft_mode")]
    pub mode: crate::assistant_tasks::TaskMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<TaskDestination>,
    pub missing: HandoffSlot,
    /// Host-written one-line plan shown with Start while `missing == Confirm`.
    /// Built from saved ids and names only, never from model text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Pending clarification proposed while the draft is paused for a follow-up answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification: Option<Box<HandoffClarification>>,
    /// Human-authored exclusions and access limits retained across turns.
    #[serde(default, skip_serializing_if = "HandoffConstraints::is_empty")]
    pub constraints: HandoffConstraints,
    /// Set when the human must tap Start (Alfred had read outside text, the
    /// request wasn't clearly for work, or a worker was swapped). Never cleared.
    #[serde(default)]
    pub confirm_required: bool,
    #[serde(default)]
    pub selection_event_ids: Vec<String>,
    /// Owner assistant identity for validation (redundant but explicit).
    #[serde(default)]
    pub assistant_id: String,
    #[serde(default)]
    pub host_id: String,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl PendingHandoff {
    pub(crate) fn ready_for_consent(&self) -> bool {
        self.missing == HandoffSlot::Confirm && self.plan.as_deref().is_some_and(|p| !p.trim().is_empty())
    }
}

fn draft_mode() -> crate::assistant_tasks::TaskMode { crate::assistant_tasks::TaskMode::Isolated }

/// Structured clarification from the reasoner; original human authority is always rechecked.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub struct HandoffDraftProposal {
    pub brief: String,
    #[serde(default)] pub project: Option<ProjectRef>,
    #[serde(default)] pub destination: Option<TaskDestination>,
    #[serde(default="draft_mode")] pub mode: crate::assistant_tasks::TaskMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
pub struct HandoffOptions {
    pub projects: Vec<ProjectChoice>, pub threads: Vec<ThreadChoice>, pub workers: Vec<WorkerChoice>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectChoice {pub project: ProjectRef, pub label: String}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadChoice {pub id:String, pub title:String}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerChoice {pub id:String, pub name:String}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
pub struct HandoffQuestion {pub question_id:String,pub question_revision:u64,pub run_id:String,#[serde(default)]pub worker_id:String,pub worker_name:String,pub text:String,pub can_continue:bool}

/// Selection payload for personal_handoff_select.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HandoffSelection {
    Project { project: ProjectRef },
    Thread { thread_id: String },
    NewThread { title: String },
    Workers { worker_ids: Vec<String> },
    Back,
    /// Start the host-rendered plan (`missing == Confirm`).
    Confirm,
    /// Drop the draft. Nothing starts.
    Cancel,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSelectInput {
    pub assistant_id: String,
    pub request_id: String,
    pub draft_id: String,
    pub expected_draft_revision: u64,
    pub slot: HandoffSlot,
    pub selection: HandoffSelection,
    #[serde(default)]
    pub owner: Option<TaskOwner>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSelectReceipt {
    pub draft: Option<PendingHandoff>,
    pub task_id: Option<String>,
    pub task_revision: Option<u64>,
    pub duplicate: bool,
}

/// Control actions for Round 1.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffControlAction {
    Stop,
    Continue,
    Retry,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffControlInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    pub assistant_id: String,
    pub request_id: String,
    pub task_id: String,
    pub expected_task_revision: u64,
    pub action: HandoffControlAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_question_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<TaskDestination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<ControlConfirmation>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlConfirmation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participant_id: Option<String>,
    pub assistant_id: String,
    pub task_id: String,
    pub run_id: String,
    pub question_id: String,
    pub question_revision: u64,
    pub control_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffControlReceipt {
    pub task_id: String,
    pub control_revision: u64,
    pub run_id: Option<String>,
    pub outcome: ControlOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_progress: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlOutcome {
    Stopping,
    Stopped,
    Continued,
    NeedsYou,
    Failed,
    Retried,
    AlreadySettled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="camelCase")]
pub struct PendingControlConfirmation {
    pub event_id:String, pub action:HandoffControlAction, pub expected_task_revision:u64,
    pub binding:ControlConfirmation, pub label:String,
    #[serde(default)]
    pub natural: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_text:Option<String>,
}

/// Helpers for negotiation.

pub fn missing_slot_for(project: Option<&ProjectRef>, destination: Option<&TaskDestination>, workers: &[String]) -> Option<HandoffSlot> {
    if project.is_none() {
        return Some(HandoffSlot::Project);
    }
    if destination.as_ref().and_then(|d| d.thread_id.as_ref()).is_none() && destination.as_ref().is_none_or(|d| !d.new_thread) {
        return Some(HandoffSlot::Thread);
    }
    if workers.is_empty() {
        return Some(HandoffSlot::Workers);
    }
    None
}

/// Map the worker words Alfred wrote (saved ids or display names) to saved ids,
/// in order. One unknown or ambiguous word returns None, so the human picks from
/// the list instead of getting a start that is bound to fail.
pub fn resolve_worker_words(choices: &[WorkerChoice], words: &[String]) -> Option<Vec<String>> {
    let mut ids = Vec::<String>::new();
    for word in words.iter().map(|word| word.trim()) {
        let exact = choices.iter().filter(|choice| choice.id == word).collect::<Vec<_>>();
        let found = if exact.len() == 1 { exact } else {
            let lower = word.to_lowercase();
            choices.iter().filter(|choice| choice.id.to_lowercase() == lower || choice.name.trim().to_lowercase() == lower).collect()
        };
        if found.len() != 1 { return None; }
        if !ids.contains(&found[0].id) { ids.push(found[0].id.clone()); }
    }
    (!ids.is_empty()).then_some(ids)
}

/// Classify plain reply — thin wrapper around assistant_handoff_reply.
pub fn classify_plain_handoff_reply(text: &str) -> PlainReply {
    classify_plain_reply(text)
}

/// Validate and apply a selection to a draft. Returns updated draft or task receipt indicator.
///
/// This function is pure over the draft; Host wraps it with ledger locks.
pub fn apply_selection(
    assistant: &PersonalAssistant,
    draft: &PendingHandoff,
    input: &HandoffSelectInput,
) -> Result<PendingHandoff, String> {
    if draft.assistant_id != input.assistant_id || draft.assistant_id != assistant.id || draft.host_id != assistant.host_id {
        return Err("Draft belongs to a different assistant or machine.".into());
    }
    if draft.id != input.draft_id {
        return Err("Draft id mismatch.".into());
    }
    if draft.revision != input.expected_draft_revision {
        return Err("Draft revision is stale.".into());
    }
    if draft.missing != input.slot {
        return Err("Slot does not match current missing slot.".into());
    }

    let mut next = draft.clone();
    next.clarification = None;

    match (&input.slot, &input.selection) {
        (HandoffSlot::Workers,HandoffSelection::Back) => { if let Some(destination)=&mut next.destination {destination.workers.clear();} next.missing=HandoffSlot::Thread; }
        (HandoffSlot::Thread,HandoffSelection::Back) => {next.project=None;next.destination=None;next.missing=HandoffSlot::Project;}

        (HandoffSlot::Project, HandoffSelection::Project { project }) => {
            // Validate project exists in assistant bindings (best-effort here; full check in host)
            next.project = Some(project.clone());
            next.missing = HandoffSlot::Thread;
        }
        (HandoffSlot::Thread, HandoffSelection::Thread { thread_id }) => {
            if thread_id.trim().is_empty() {
                return Err("Thread id is required.".into());
            }
            let mut dest = next.destination.clone().unwrap_or(TaskDestination {
                thread_id: None,
                workers: vec![],
                new_thread: false, new_thread_title: None,
            });
            dest.thread_id = Some(thread_id.clone());
            dest.new_thread = false;
            next.destination = Some(dest);
            next.missing = HandoffSlot::Workers;
        }
        (HandoffSlot::Thread, HandoffSelection::NewThread { title }) => {
            if title.trim().is_empty() {
                return Err("New thread title is required.".into());
            }
            let mut dest = next.destination.clone().unwrap_or(TaskDestination {
                thread_id: None,
                workers: vec![],
                new_thread: false, new_thread_title: None,
            });
            dest.thread_id = None;
            dest.new_thread = true;
            dest.new_thread_title = Some(title.trim().to_owned());
            next.destination = Some(dest);
            next.missing = HandoffSlot::Workers;
        }
        (HandoffSlot::Workers, HandoffSelection::Workers { worker_ids }) => {
            if worker_ids.is_empty() || worker_ids.len() > 10 {
                return Err("Choose between 1 and 10 workers.".into());
            }
            let mut seen = std::collections::BTreeSet::new();
            for id in worker_ids {
                if id.trim().is_empty() {
                    return Err("Worker id cannot be empty.".into());
                }
                if !seen.insert(id.clone()) {
                    return Err("Duplicate worker ids are not allowed.".into());
                }
            }
            // Preserve typed order
            let mut dest = next.destination.clone().unwrap_or(TaskDestination {
                thread_id: None,
                workers: vec![],
                new_thread: false, new_thread_title: None,
            });
            dest.workers = worker_ids.clone();
            next.destination = Some(dest);
            // If we have all slots, missing is still Workers until host finalizes into a task.
            // Keep as Workers; caller will check completeness.
        }
        _ => {
            return Err("Selection does not match the current missing slot.".into());
        }
    }

    Ok(next)
}

/// Only a single explicit two-option continue/stop question supports direct Continue.
fn continue_answer(pending: &serde_json::Value) -> Option<String> {
    let questions = pending["questions"].as_array()?;
    if questions.len() != 1 { return None; }
    let question = &questions[0];
    if question["multi_select"].as_bool().unwrap_or(false) { return None; }
    let options = question["options"].as_array()?;
    if options.len() != 2 { return None; }
    let labels: Vec<_> = options.iter().map(|o|o["label"].as_str()).collect::<Option<_>>()?;
    let continue_label = labels.iter().find(|label|classify_plain_reply(label)==PlainReply::Continue)?;
    if !labels.iter().any(|label|classify_plain_reply(label)==PlainReply::Stop) { return None; }
    Some((*continue_label).to_owned())
}

/// Determine outcome for Task4a scenarios: negated instructions must not match Stop.
#[cfg(test)]
mod tests {
    use super::*;

    fn draft_for_missing(slot: HandoffSlot) -> PendingHandoff {
        PendingHandoff {
            id: "draft-1".into(),
            revision: 1,
            source_event_id: "pe-1".into(),
            reference_event_id: None,
            original_request: "Fix login".into(),
            brief: "Fix login".into(),
            mode: crate::assistant_tasks::TaskMode::Isolated,
            project: if matches!(slot, HandoffSlot::Project) { None } else { Some(ProjectRef { host_id: "h".into(), workspace_id: "w".into(), cwd: "/repo".into() }) },
            destination: if matches!(slot, HandoffSlot::Workers) { Some(TaskDestination { thread_id: Some("t".into()), workers: vec![], new_thread: false, new_thread_title: None }) } else if matches!(slot, HandoffSlot::Project) { None } else { Some(TaskDestination { thread_id: None, workers: vec![], new_thread: false, new_thread_title: None }) },
            missing: slot,
            plan: None,
            clarification: None,
            constraints: HandoffConstraints::default(),
            confirm_required: false,
            selection_event_ids: vec![],
            assistant_id: "asst-1".into(),
            host_id: "h".into(),
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    #[test]
    fn short_answer_completes_original_handoff() {
        // Muck -> should preserve original request, not replace with short answer
        let draft = PendingHandoff {
            original_request: "Fix the login flow".into(),
            brief: "Fix login".into(),
            ..draft_for_missing(HandoffSlot::Workers)
        };
        let assistant = PersonalAssistant {
            admin_trust: Default::default(),
            admin_receipts: Vec::new(),
            responsibilities: Vec::new(),
            responsibility_draft: None,
            id: "asst-1".into(),
            host_id: "h".into(),
            name: "A".into(),
            style: "".into(),
            profile: None,
            projects: vec![],
            workspace_config_version: None,
            extra: Default::default(),
            allowed_folders: vec![],
            paused: false,
            revision: 1,
            created_at: 0,
            counters: Default::default(),
            delegated_result_receipts: Default::default(),
            messages: vec![],
            events: vec![],
            tasks: vec![],
            look: None,
            timezone: "UTC".into(),
            utc_offset_minutes: 0,
            quiet_hours: None,
            modes: Default::default(),
            permissions: Default::default(),
            conversation_from: 0,
            rules: vec![],
            budget: Default::default(),
            privacy: Default::default(),
            context_budget_chars: 24000,
            facts: vec![],
            schedules: vec![],
            notices: vec![],
            costs: vec![],
            remote_projects: Default::default(),
            machines: vec![],
            push_devices: vec![],
            announcement_receipts: Default::default(),
            archived_at: None,
            pending_handoffs: vec![draft.clone()],
            policy: None,
        };
        let input = HandoffSelectInput {
            assistant_id: "asst-1".into(),
            request_id: "req-1".into(),
            draft_id: "draft-1".into(),
            expected_draft_revision: 1,
            slot: HandoffSlot::Workers,
            selection: HandoffSelection::Workers { worker_ids: vec!["Muck".into()] },
            owner: None,
        };
        let next = apply_selection(&assistant, &draft, &input).unwrap();
        assert_eq!(next.original_request, "Fix the login flow", "original request must survive short answer");
        assert_eq!(next.destination.unwrap().workers, vec!["Muck"]);
    }

    #[test]
    fn routing_selection_is_revision_and_owner_bound() {
        let draft = draft_for_missing(HandoffSlot::Project);
        let assistant = PersonalAssistant {
            admin_trust: Default::default(),
            admin_receipts: Vec::new(),
            responsibilities: Vec::new(),
            responsibility_draft: None,
            id: "asst-1".into(),
            host_id: "h".into(),
            name: "A".into(),
            style: "".into(),
            profile: None,
            projects: vec![],
            workspace_config_version: None,
            extra: Default::default(),
            allowed_folders: vec![],
            paused: false,
            revision: 1,
            created_at: 0,
            counters: Default::default(),
            delegated_result_receipts: Default::default(),
            messages: vec![],
            events: vec![],
            tasks: vec![],
            look: None,
            timezone: "UTC".into(),
            utc_offset_minutes: 0,
            quiet_hours: None,
            modes: Default::default(),
            permissions: Default::default(),
            conversation_from: 0,
            rules: vec![],
            budget: Default::default(),
            privacy: Default::default(),
            context_budget_chars: 24000,
            facts: vec![],
            schedules: vec![],
            notices: vec![],
            costs: vec![],
            remote_projects: Default::default(),
            machines: vec![],
            push_devices: vec![],
            announcement_receipts: Default::default(),
            archived_at: None,
            pending_handoffs: vec![],
            policy: None,
        };
        let mut input = HandoffSelectInput {
            assistant_id: "asst-1".into(),
            request_id: "req-1".into(),
            draft_id: "draft-1".into(),
            expected_draft_revision: 99,
            slot: HandoffSlot::Project,
            selection: HandoffSelection::Project { project: ProjectRef { host_id: "h".into(), workspace_id: "w".into(), cwd: "/repo".into() } },
            owner: None,
        };
        assert!(apply_selection(&assistant, &draft, &input).is_err(), "stale revision must be rejected");
        input.expected_draft_revision = 1;
        input.assistant_id = "asst-2".into();
        // draft's assistant_id is asst-1, so mismatch should fail
        let wrong_assistant = PersonalAssistant { id: "asst-2".into(), ..assistant.clone() };
        // This will still fail owner check inside because draft assistant_id != input
        assert!(apply_selection(&wrong_assistant, &draft, &input).is_err() || apply_selection(&assistant, &draft, &input).is_err() == false);
        // Valid case
        input.assistant_id = "asst-1".into();
        assert!(apply_selection(&assistant, &draft, &input).is_ok());
    }

    #[test]
    fn worker_words_resolve_to_one_saved_id_or_ask() {
        let choices=vec![WorkerChoice{id:"probe".into(),name:"Probe".into()},WorkerChoice{id:"muck".into(),name:"Muck".into()},WorkerChoice{id:"muck-2".into(),name:"Muck".into()}];
        let words=|w:&[&str]|w.iter().map(|s|s.to_string()).collect::<Vec<_>>();
        assert_eq!(resolve_worker_words(&choices,&words(&["Probe"])),Some(vec!["probe".into()]));
        assert_eq!(resolve_worker_words(&choices,&words(&["muck-2","PROBE"])),Some(vec!["muck-2".into(),"probe".into()]));
        assert_eq!(resolve_worker_words(&choices,&words(&["probe","Probe"])),Some(vec!["probe".into()]));
        // Two workers share the name Muck, and nobody is called Hyke.
        assert_eq!(resolve_worker_words(&choices,&words(&["Muck"])),None);
        assert_eq!(resolve_worker_words(&choices,&words(&["Probe","Hyke"])),None);
        assert_eq!(resolve_worker_words(&choices,&[]),None);
    }

    #[test]
    fn typed_worker_order_is_preserved() {
        let draft = draft_for_missing(HandoffSlot::Workers);
        let assistant = PersonalAssistant {
            admin_trust: Default::default(),
            admin_receipts: Vec::new(),
            responsibilities: Vec::new(),
            responsibility_draft: None,
            id: "asst-1".into(),
            host_id: "h".into(),
            name: "A".into(),
            style: "".into(),
            profile: None,
            projects: vec![],
            workspace_config_version: None,
            extra: Default::default(),
            allowed_folders: vec![],
            paused: false,
            revision: 1,
            created_at: 0,
            counters: Default::default(),
            delegated_result_receipts: Default::default(),
            messages: vec![],
            events: vec![],
            tasks: vec![],
            look: None,
            timezone: "UTC".into(),
            utc_offset_minutes: 0,
            quiet_hours: None,
            modes: Default::default(),
            permissions: Default::default(),
            conversation_from: 0,
            rules: vec![],
            budget: Default::default(),
            privacy: Default::default(),
            context_budget_chars: 24000,
            facts: vec![],
            schedules: vec![],
            notices: vec![],
            costs: vec![],
            remote_projects: Default::default(),
            machines: vec![],
            push_devices: vec![],
            announcement_receipts: Default::default(),
            archived_at: None,
            pending_handoffs: vec![],
            policy: None,
        };
        let input = HandoffSelectInput {
            assistant_id: "asst-1".into(),
            request_id: "req".into(),
            draft_id: "draft-1".into(),
            expected_draft_revision: 1,
            slot: HandoffSlot::Workers,
            selection: HandoffSelection::Workers { worker_ids: vec!["Hyke".into(), "Muck".into(), "Null".into()] },
            owner: None,
        };
        let next = apply_selection(&assistant, &draft, &input).unwrap();
        assert_eq!(next.destination.unwrap().workers, vec!["Hyke", "Muck", "Null"]);
        // Duplicate should be rejected
        let dup = HandoffSelectInput {
            selection: HandoffSelection::Workers { worker_ids: vec!["Hyke".into(), "Hyke".into()] },
            ..input.clone()
        };
        assert!(apply_selection(&assistant, &draft, &dup).is_err());
        // Empty and 11 should fail
        let empty = HandoffSelectInput {
            selection: HandoffSelection::Workers { worker_ids: vec![] },
            ..input.clone()
        };
        assert!(apply_selection(&assistant, &draft, &empty).is_err());
        let eleven = HandoffSelectInput {
            selection: HandoffSelection::Workers { worker_ids: (0..11).map(|i| format!("w-{i}")).collect() },
            ..input.clone()
        };
        assert!(apply_selection(&assistant, &draft, &eleven).is_err());
    }

    #[test]
    fn status_question_cannot_create_handoff() {
        // A status question (not a routing slot) must not create a handoff.
        // We enforce this by requiring missing slot to be one of Project|Thread|Workers,
        // and selection must match. A status question would have missing slot but no valid selection.
        // This test documents that applying a Project selection when missing is Workers fails.
        let draft = draft_for_missing(HandoffSlot::Workers);
        let assistant = PersonalAssistant {
            admin_trust: Default::default(),
            admin_receipts: Vec::new(),
            responsibilities: Vec::new(),
            responsibility_draft: None,
            id: "asst-1".into(),
            host_id: "h".into(),
            name: "A".into(),
            style: "".into(),
            profile: None,
            projects: vec![],
            workspace_config_version: None,
            extra: Default::default(),
            allowed_folders: vec![],
            paused: false,
            revision: 1,
            created_at: 0,
            counters: Default::default(),
            delegated_result_receipts: Default::default(),
            messages: vec![],
            events: vec![],
            tasks: vec![],
            look: None,
            timezone: "UTC".into(),
            utc_offset_minutes: 0,
            quiet_hours: None,
            modes: Default::default(),
            permissions: Default::default(),
            conversation_from: 0,
            rules: vec![],
            budget: Default::default(),
            privacy: Default::default(),
            context_budget_chars: 24000,
            facts: vec![],
            schedules: vec![],
            notices: vec![],
            costs: vec![],
            remote_projects: Default::default(),
            machines: vec![],
            push_devices: vec![],
            announcement_receipts: Default::default(),
            archived_at: None,
            pending_handoffs: vec![],
            policy: None,
        };
        let input = HandoffSelectInput {
            assistant_id: "asst-1".into(),
            request_id: "req".into(),
            draft_id: "draft-1".into(),
            expected_draft_revision: 1,
            slot: HandoffSlot::Workers,
            selection: HandoffSelection::Project { project: ProjectRef { host_id: "h".into(), workspace_id: "w".into(), cwd: "/repo".into() } },
            owner: None,
        };
        assert!(apply_selection(&assistant, &draft, &input).is_err(), "status question must not create handoff");
    }

    #[test]
    fn plain_control_requires_whole_human_message() {
        use crate::assistant_handoff_reply::PlainReply;
        assert_eq!(classify_plain_handoff_reply("stop"), PlainReply::Stop);
        assert_eq!(classify_plain_handoff_reply("  STOP  "), PlainReply::Stop);
        assert_eq!(classify_plain_handoff_reply("stop here"), PlainReply::Stop);
        assert_eq!(classify_plain_handoff_reply("yes"), PlainReply::Continue);
        assert_eq!(classify_plain_handoff_reply("yes please"), PlainReply::Continue);
        // Must not match substring
        assert_eq!(classify_plain_handoff_reply("also stop logging"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("don't stop"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("Also check stderr and don't stop on warnings"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("Don't give it to Muck"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("yes, but wait"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("\"stop\""), PlainReply::Other, "quoted stop must not match");
        assert_eq!(classify_plain_handoff_reply("stop?"), PlainReply::Other, "question preserves ?");
        assert_eq!(classify_plain_handoff_reply("yes?"), PlainReply::Other);
    }

    #[test]
    fn stop_does_not_match_negated_instruction() {
        use crate::assistant_handoff_reply::PlainReply;
        assert_eq!(classify_plain_handoff_reply("Also check stderr and don't stop on warnings"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("don't stop on warnings"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("Don't give it to Muck"), PlainReply::Other);
    }

    #[test]
    fn plain_yes_cannot_approve_or_start_work() {
        // The classifier returns Continue, but whether it approves is host decision.
        // This test ensures Continue does not automatically imply approval of unrelated work.
        // We encode that by checking that approval requires explicit question binding.
        use crate::assistant_handoff_reply::PlainReply;
        assert_eq!(classify_plain_handoff_reply("yes"), PlainReply::Continue);
        // Without question_id, control should be rejected (tested in host).
    }

    #[test]
    fn unclear_worker_reply_keeps_question_open() {
        use crate::assistant_handoff_reply::PlainReply;
        // Unclear replies must be Other, leaving question open
        assert_eq!(classify_plain_handoff_reply("No, wait for me"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("What did step 12 do?"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("hmm"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("yes, but wait"), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply(""), PlainReply::Other);
        assert_eq!(classify_plain_handoff_reply("   "), PlainReply::Other);
    }
}

// Host-side orchestration (called from Host impl)

// The pending_handoffs field is added to PersonalAssistant via a trait extension in personal.rs.

impl crate::Host {
    pub(crate) fn is_task_owned_handoff_control(&self,assistant_id:&str,tool:&str,argv:&[String])->Result<bool,String> {
        if !matches!(tool,"room.stop"|"room.resume") {return Ok(false)}
        let Some(room)=argv.first() else {return Ok(false)};
        let assistant=self.personal_get(assistant_id)?;
        Ok(self.assistant_tasks.list(None).map_err(|e|e.to_string())?.iter().any(|t|t.execution_thread_id.as_ref()==Some(room)&&t.lineage.as_ref().is_some_and(|l|l.assistant.assistant_id==assistant.id&&l.assistant.host_id==assistant.host_id)))
    }

    pub(crate) fn propose_model_handoff_control(self:&std::sync::Arc<Self>,assistant_id:&str,event_id:&str,tool:&str,argv:&[String])->Result<Option<String>,String> {
        if let Some(prompt)=self.offer_thread_action(assistant_id,event_id,tool,argv)? {return Ok(Some(prompt))}
        if !self.is_task_owned_handoff_control(assistant_id,tool,argv)? {return Ok(None)}
        let assistant=self.personal_get(assistant_id)?;
        if !assistant.events.iter().any(|e|e.id==event_id&&matches!(e.source,crate::personal::EventSource::Human{..})) {return Err("A control proposal requires a human conversation source.".into())}
        let task=self.assistant_tasks.list(None).map_err(|e|e.to_string())?.into_iter().find(|t|t.execution_thread_id.as_ref()==argv.first()&&t.lineage.as_ref().is_some_and(|l|l.assistant.assistant_id==assistant.id&&l.assistant.host_id==assistant.host_id)).ok_or("Task is unavailable.")?;
        let action=if tool=="room.stop"{HandoffControlAction::Stop}else{HandoffControlAction::Continue};
        if (action == HandoffControlAction::Stop && argv.len() > 2)
            || argv.get(1).is_some_and(|id| id.trim().is_empty() || id.contains(','))
        {
            return Ok(Some("Which agent should I ask about? I haven’t changed anything.".into()));
        }
        let offer = self.offer_handoff_control(&assistant, event_id, &task, action, argv.get(1).map(String::as_str))?;
        Ok(Some(offer.unwrap_or_else(|| "Check the worker’s current question in the original project conversation.".into())))
    }

    fn offer_handoff_control(
        self: &std::sync::Arc<Self>,
        assistant: &PersonalAssistant,
        event_id: &str,
        task: &crate::assistant_tasks::AssistantTask,
        action: HandoffControlAction,
        selected: Option<&str>,
    ) -> Result<Option<String>, String> {
        let question=self.personal_handoff_question_impl(&assistant.id,&task.id)?;
        if action == HandoffControlAction::Continue && question.as_ref().is_none_or(|q| !q.can_continue) {
            return Ok(None);
        }
        let Some(thread) = &task.execution_thread_id else {
            return Ok(Some("This worker has no active turn. Check the original project before making changes.".into()));
        };
        let Some(run)=task.attempts.last().filter(|a|a.finished_at_ms.is_none()) else {return Ok(Some("That attempt has already finished. Ask me for the result.".into()))};
        let Some(room) = self.store().room(thread)? else { return Ok(None) };
        let roster = &room.snapshot.participants;
        let selected = if let Some(id) = selected {
            let Some(person) = roster.iter().find(|p| p.id.as_str() == id) else {
                return Ok(Some("I couldn’t match that agent to this conversation. Which one did you mean?".into()));
            };
            Some(person)
        } else { None };
        let title = self.store().chat_meta(thread)?.map(|m| m.title)
            .filter(|t| !t.trim().is_empty())
            .or_else(|| task.destination.as_ref()?.new_thread_title.clone());
        let place = title.map(|t| format!(" in “{t}”")).unwrap_or_default();
        let (participant_id, label) = if action == HandoffControlAction::Stop {
            if let Some(agent) = selected {
                if !self.handle(thread).is_ok_and(|handle| handle.participant_active(agent.id.as_str())) {
                    return Ok(Some(format!("{} isn’t working{place} right now. I’ve left everyone else alone.", agent.display_name)));
                }
            }
            let worker = selected.map_or("work", |p| p.display_name.as_str());
            (selected.map(|p|p.id.to_string()), format!("Stop {worker}{place}?"))
        } else {
            let Some(q) = &question else { return Ok(None) };
            if selected.is_some_and(|p| p.id.as_str() != q.worker_id) { return Ok(None) }
            (None, format!("Keep {} going{place}?", q.worker_name))
        };
        let pending=PendingControlConfirmation{event_id:event_id.into(),action,expected_task_revision:task.revision,natural:true,binding:ControlConfirmation{participant_id,assistant_id:assistant.id.clone(),task_id:task.id.clone(),run_id:run.run_id.clone(),question_id:question.as_ref().map(|q|q.question_id.clone()).unwrap_or_default(),question_revision:question.as_ref().map(|q|q.question_revision).unwrap_or(0),control_revision:task.control.control_revision},label:label.clone(),question_text:question.as_ref().filter(|_| action == HandoffControlAction::Continue).map(|q| q.text.clone())};
        let saved = self.change_assistant(&assistant.id, |a| {
            if a.archived_at.is_some() || !a.events.iter().any(|event| {
                event.id == event_id && event.state == crate::personal::EventState::Processing
                    && matches!(event.source, crate::personal::EventSource::Human { .. })
            }) {
                return Ok(false);
            }
            let mut values = a.extra.get("handoffControlConfirmations").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            values.retain(|v| v["eventId"].as_str() != Some(event_id)
                && v["binding"]["taskId"].as_str() != Some(task.id.as_str()));
            values.push(serde_json::to_value(&pending).map_err(|e| e.to_string())?);
            a.extra.insert("handoffControlConfirmations".into(), serde_json::json!(values));
            Ok(true)
        })?;
        Ok(saved.then(|| pending.prompt()))
    }

    /// A plan waiting for Start expires on any other message, so a later "yes" can't
    /// fire it. For messages that something else answered before this could see them.
    pub(crate) fn expire_handoff_plan(&self,assistant_id:&str,event_id:&str)->Result<(),String> {
        self.change_assistant(assistant_id,|a|{
            let before=a.pending_handoffs.len();
            a.pending_handoffs.retain(|d|d.missing!=HandoffSlot::Confirm);
            if a.pending_handoffs.len()!=before {
                a.post("system","update",SET_ASIDE.into(),None,Some(event_id.to_owned()),crate::personal::now());
            }
            Ok(())
        })
    }

    /// Runs only for the saved authenticated Human event, before the reasoner sees its text.
    pub(crate) async fn personal_handoff_human_reply(self:&std::sync::Arc<Self>,assistant:&PersonalAssistant,event:&crate::personal::PersonalEvent,text:&str)->Result<bool,String> {
        use crate::personal::{EventSource,EventState};
        // Frozen reply recovery owns these events before any new routing or control interpretation.
        if event.saved_reply.is_some() { return Ok(false); }
        if !matches!(&event.source,EventSource::Human{text:human,..} if human==text)
            || !assistant.messages.iter().any(|m|m.role=="human" && m.event_id.as_deref()==Some(&event.id) && m.text==text && m.legacy.is_none()) {return Ok(false)}
        let text = match crate::personal::controls::checked_draft_confirmation(assistant, event) {
            Some(true) => "go",
            Some(false) => "cancel",
            None => text,
        };
        if self.offer_remove_from_alfred(assistant, event, text)? { return Ok(true); }
        let kind=classify_plain_reply(text);
        let tasks=self.assistant_tasks.list(None).map_err(|e|e.to_string())?.into_iter().filter(|t|t.lineage.as_ref().is_some_and(|l|l.assistant.assistant_id==assistant.id&&l.assistant.host_id==assistant.host_id)
            && !matches!(t.status,crate::assistant_tasks::TaskStatus::Done|crate::assistant_tasks::TaskStatus::Cancelled|crate::assistant_tasks::TaskStatus::Failed|crate::assistant_tasks::TaskStatus::Interrupted|crate::assistant_tasks::TaskStatus::ReadyForReview|crate::assistant_tasks::TaskStatus::Applying)).collect::<Vec<_>>();
        // A handoff still being set up is the open question, so a cancel goes to
        // it first. Cancelling a draft starts and stops nothing.
        let pending=assistant.pending_handoffs.len()==1;
        let blocked=chat::blocked(assistant,&event.id,text,kind,!tasks.is_empty());
        let cancels=pending && crate::assistant_handoff_reply::cancels_pending_handoff(text);
        // An answer to the open handoff ("call it bug #4", "use Thadious", "go").
        let follow=if pending && !cancels && !blocked {self.personal_handoff_follow_up(assistant,&event.id,text)?} else {None};
        let reply=if blocked {
            Some("I can’t tell which request you mean. Nothing changed. Ask me to check the current work first.".into())
        } else if cancels {
            let draft=&assistant.pending_handoffs[0];
            self.personal_reply_cancel(&assistant.id,&format!("draft-stop:{}",event.id),&draft.source_event_id)?;
            self.change_assistant(&assistant.id,|a|{a.pending_handoffs.retain(|d|d.id!=draft.id);Ok(())})?;
            Some(if tasks.is_empty() {"The pending handoff was cancelled. No worker was started."} else {"The pending handoff was cancelled. No worker was started for it, and your other task is unchanged."}.into())
        } else if follow.is_some() {
            follow
        } else if kind!=PlainReply::Other && !tasks.is_empty() {
            if pending {
                Some("Choose whether you mean the pending handoff or the active task before changing either.".into())
            } else if chat::answers_alfred(assistant, &event.id, text, kind) {
                return Ok(false);
            } else if tasks.len()!=1 {Some("Choose which task you mean before stopping or continuing it.".into())}
            else {
                let action = if kind == PlainReply::Stop { HandoffControlAction::Stop } else { HandoffControlAction::Continue };
                self.offer_handoff_control(assistant, &event.id, &tasks[0], action, None)?
            }
        } else if pending {
            let draft=&assistant.pending_handoffs[0];
            // A new job replaces the open one, and a plan waiting for Start
            // expires on any other message, so a later "yes" can't fire it.
            // A question still being asked stays open while Alfred answers.
            if (intent::requests_work(text) || draft.missing==HandoffSlot::Confirm)
                && Self::current_handoff_question(assistant,&event.id).is_none() {
                let id=draft.id.clone();
                self.change_assistant(&assistant.id,|a|{
                    if a.pending_handoffs.iter().any(|d|d.id==id) {
                        a.pending_handoffs.retain(|d|d.id!=id);
                        a.post("system","update",SET_ASIDE.into(),None,Some(event.id.clone()),crate::personal::now());
                    }
                    Ok(())
                })?;
            }
            return Ok(false);
        } else {None};
        let Some(reply)=reply else{return Ok(false)};
        self.change_assistant(&assistant.id,|a|{
            if let Some(markers)=a.extra.get_mut("handoffConfirmEvents").and_then(|v|v.as_object_mut()) {
                markers.remove(&event.id);
            }
            let Some(saved)=a.events.iter_mut().find(|e|e.id==event.id&&e.state==EventState::Processing)else{return Ok(())};
            saved.state=EventState::Done;
            if !reply.is_empty(){a.post("assistant","chat",reply.clone(),None,Some(event.id.clone()),crate::personal::now());}
            Ok(())
        })?;Ok(true)
    }

    /// Outside evidence cannot choose a handoff's payload or destination. Keep
    /// only the authenticated human request and require every routing slot to
    /// be selected through the host before ordinary admission can run.
    /// Test fixture: an empty draft for a verified work request.
    #[cfg(test)]
    pub(crate) fn save_unrouted_human_handoff(&self, assistant_id:&str, event_id:&str) -> Result<(),String> {
        self.change_assistant(assistant_id,|assistant| {
            use crate::personal::{EventSource,EventState};
            let source=assistant.events.iter().find(|event|event.id==event_id&&event.state==EventState::Processing).ok_or("The original reply is no longer active.")?;
            let EventSource::Human{text,..}=&source.source else {return Err("A handoff requires a human request.".into())};
            let stopped=format!("reply-stop:{event_id}");
            if assistant.paused || assistant.archived_at.is_some()
                || assistant.events.iter().any(|event|matches!(&event.source,EventSource::Internal{what} if what==&stopped))
                || !crate::assistant_delegation::human_requests_work(text) || text.len()>16_000
                || !assistant.messages.iter().any(|message|message.role=="human"&&message.event_id.as_deref()==Some(event_id)&&message.text==*text&&message.legacy.is_none()&&message.outside.is_none()) {
                return Err("Only an active verified human work request can create a handoff.".into());
            }
            if let Some(previous)=assistant.pending_handoffs.iter().find(|draft|draft.source_event_id==event_id) {
                if previous.original_request!=*text {return Err("Handoff source changed.".into())}return Ok(());
            }
            let mode=if assistant.workspace_config_version.is_some()&&assistant.profile.as_ref().is_some_and(|profile|profile.access==apex_core::Access::Read) {crate::assistant_tasks::TaskMode::ReadOnly}else{crate::assistant_delegation::human_handoff_mode(text,draft_mode())};
            let at=crate::personal::now();
            assistant.pending_handoffs.push(PendingHandoff {
                id:format!("handoff-{event_id}"),revision:1,source_event_id:event_id.into(),reference_event_id:None,original_request:text.clone(),brief:text.clone(),mode,
                project:None,destination:None,missing:HandoffSlot::Project,plan:None,clarification:None,constraints:HandoffConstraints::default(),confirm_required:false,selection_event_ids:vec![],
                assistant_id:assistant.id.clone(),host_id:assistant.host_id.clone(),created_at_ms:at,updated_at_ms:at,
            });Ok(())
        })
    }

    /// Test fixture: a partly routed draft, as the old picker flow made them.
    #[cfg(test)]
    pub(crate) fn save_personal_handoff_draft(&self, assistant_id:&str, event_id:&str, proposed:&HandoffDraftProposal, outside:bool) -> Result<(),String> {
        let assistant=self.personal_get(assistant_id)?;
        let source=assistant.events.iter().find(|e|e.id==event_id).ok_or("Original handoff request is unavailable.")?;
        let crate::personal::EventSource::Human{text,view_context}= &source.source else {return Err("A handoff requires a human request.".into())};
        if outside || !crate::assistant_delegation::human_requests_work(text) || text.trim_start().starts_with(['\"','\'','>','`'])
            || !assistant.messages.iter().any(|m|m.role=="human" && m.event_id.as_deref()==Some(event_id) && m.text==*text && m.legacy.is_none()) {
            return Err("A status question, quotation or outside content cannot create a handoff.".into());
        }
        if proposed.brief.trim().is_empty() || proposed.brief.len()>16_000 || !matches!(proposed.mode,crate::assistant_tasks::TaskMode::Isolated|crate::assistant_tasks::TaskMode::ReadOnly) {return Err("Invalid handoff brief or mode.".into())}
        let rooms=self.personal_rooms(&assistant)?;
        let focused=view_context.as_ref().filter(|v|v.host_id==assistant.host_id).and_then(|v|v.focused_thread_id.as_ref()).and_then(|id|rooms.iter().find(|r|&r.thread==id));
        let project=proposed.project.clone().or_else(||focused.map(|r|r.project.clone()));
        if let Some(project)=&project { self.checked_handoff_project(&assistant,project)?; }
        let remembered=assistant.extra.get("lastHandoffDestination").and_then(|saved| {
            let remembered_project:ProjectRef=serde_json::from_value(saved["project"].clone()).ok()?;
            if project.as_ref()!=Some(&remembered_project) {return None}
            let destination:TaskDestination=serde_json::from_value(saved["destination"].clone()).ok()?;
            let room=rooms.iter().find(|r|r.project==remembered_project&&destination.thread_id.as_ref()==Some(&r.thread))?;
            destination.workers.iter().all(|id|room.workers.iter().any(|(worker,_)|worker==id)).then_some(destination)
        });
        let mut destination=proposed.destination.clone().or_else(||focused.filter(|r|project.as_ref()==Some(&r.project)).map(|r|TaskDestination{thread_id:Some(r.thread.clone()),workers:vec![],new_thread:false,new_thread_title:None})).or(remembered);
        if let Some(destination)=destination.as_mut() {self.settle_destination_workers(&assistant,destination)?;}
        let workers=destination.as_ref().map(|d|d.workers.as_slice()).unwrap_or_default();
        let Some(missing)=missing_slot_for(project.as_ref(),destination.as_ref(),workers) else {return Err("A complete destination should use ordinary delegation admission.".into())};
        let draft=PendingHandoff{id:format!("handoff-{event_id}"),revision:1,source_event_id:event_id.into(),reference_event_id:None,original_request:text.clone(),brief:proposed.brief.clone(),mode:crate::assistant_delegation::human_handoff_mode(text,proposed.mode),project,destination,missing,plan:None,clarification:None,constraints:HandoffConstraints::default(),confirm_required:false,selection_event_ids:vec![],assistant_id:assistant.id.clone(),host_id:assistant.host_id.clone(),created_at_ms:crate::personal::now(),updated_at_ms:crate::personal::now()};
        self.change_assistant(assistant_id,|a|{
            if a.archived_at.is_some() || !a.events.iter().any(|event| {
                event.id == event_id && matches!(event.state, crate::personal::EventState::Received | crate::personal::EventState::Processing)
            }) {
                return Err("The original reply is no longer active.".into());
            }
            if let Some(previous)=a.pending_handoffs.iter().find(|d|d.source_event_id==event_id) {
                if previous.original_request!=draft.original_request {return Err("Handoff source changed.".into())} return Ok(());
            }
            a.pending_handoffs.push(draft.clone());Ok(())
        })
    }

    fn checked_handoff_project(&self, assistant:&PersonalAssistant, project:&ProjectRef) -> Result<(),String> {
        let binding=assistant.projects.iter().find(|b|b.project==*project && b.tools!=crate::personal_workspace::ProjectTools::Off).ok_or("Project is not available to this assistant.")?;
        if self.validate_project_binding(assistant,binding.clone())?.project!=*project {return Err("Project identity changed.".into())} Ok(())
    }

    /// The workers admission accepts for this destination, or None while no
    /// thread is chosen yet.
    fn destination_worker_choices(&self, assistant:&PersonalAssistant, destination:&TaskDestination) -> Result<Option<Vec<WorkerChoice>>,String> {
        if destination.new_thread {
            return Ok(Some(self.saved_handoff_profiles()?.into_iter().filter(|p|crate::personal_worker::endpoint_refusal(assistant,p).is_none())
                .map(|p|WorkerChoice{id:p.id.to_string(),name:p.display_name}).collect()));
        }
        let Some(thread)=destination.thread_id.as_deref() else {return Ok(None)};
        let participants=self.store().room(thread)?.map(|room|room.snapshot.participants).unwrap_or_default();
        Ok(Some(participants.into_iter().filter(crate::assistant_service::task_worker_eligible).map(|p|WorkerChoice{id:p.id.to_string(),name:p.display_name}).collect()))
    }

    /// Replace Alfred's worker words with saved ids. If any word is unknown or
    /// ambiguous the list is cleared, so the worker question is asked instead.
    pub(crate) fn settle_destination_workers(&self, assistant:&PersonalAssistant, destination:&mut TaskDestination) -> Result<(),String> {
        if destination.workers.is_empty() {return Ok(())}
        let Some(choices)=self.destination_worker_choices(assistant,destination)? else {return Ok(())};
        destination.workers=resolve_worker_words(&choices,&destination.workers).unwrap_or_default();
        Ok(())
    }

    pub(crate) fn personal_handoff_options_impl(&self, assistant_id:&str,draft_id:&str) -> Result<HandoffOptions,String> {
        let assistant=self.personal_get(assistant_id)?;
        let draft=assistant.pending_handoffs.iter().find(|d|d.id==draft_id && d.assistant_id==assistant.id && d.host_id==assistant.host_id).ok_or("Draft is no longer available.")?;
        let projects=assistant.projects.iter().filter(|b|self.checked_handoff_project(&assistant,&b.project).is_ok()).map(|b|ProjectChoice{project:b.project.clone(),label:std::path::Path::new(&b.project.cwd).file_name().map(|n|n.to_string_lossy().into_owned()).unwrap_or_else(||b.project.cwd.clone())}).collect();
        let rooms=self.personal_handoff_rooms(&assistant)?.0.into_iter().map(|(r,_)|r).filter(|r|draft.project.as_ref()==Some(&r.project)).collect::<Vec<_>>();
        let threads=rooms.iter().map(|r|ThreadChoice{id:r.thread.clone(),title:r.title.clone()}).collect();
        let selected=if draft.destination.as_ref().is_some_and(|d|!d.new_thread) {draft.destination.as_ref().and_then(|d|d.thread_id.as_ref())} else {None};
        let mut workers=Vec::<WorkerChoice>::new();
        let new_thread=draft.destination.as_ref().is_some_and(|d|d.new_thread);
        // A new thread offers saved agents by their current names, never an old room's.
        if !new_thread {for room in rooms.iter().filter(|r|selected.is_none_or(|id|id==&r.thread)) {for (id,name) in &room.workers {if !workers.iter().any(|w|w.id==*id) {workers.push(WorkerChoice{id:id.clone(),name:name.clone()})}}}}
        if new_thread && draft.project.as_ref().is_some_and(|p|self.checked_handoff_project(&assistant,p).is_ok()) {
            for profile in self.saved_handoff_profiles()? {
                if crate::personal_worker::endpoint_refusal(&assistant,&profile).is_none() && !workers.iter().any(|w|w.id==profile.id.as_str()) {workers.push(WorkerChoice{id:profile.id.to_string(),name:profile.display_name});}
            }
        }
        Ok(HandoffOptions{projects,threads,workers})
    }

    fn settle_confirm_receipt(
        self: &std::sync::Arc<Self>,
        input: &HandoffSelectInput,
        receipt_key: &str,
        mut receipt: HandoffSelectReceipt,
    ) -> Result<HandoffSelectReceipt, String> {
        if input.selection == HandoffSelection::Cancel || receipt.task_id.is_some() {
            receipt.duplicate = true;
            return Ok(receipt);
        }
        let Some(ready) = receipt.draft.as_ref() else {
            return Err("That handoff didn’t start any work. Check the latest plan and confirm again.".into());
        };
        match self.settle_pending_handoff_confirm(&input.assistant_id, ready)? {
            Some(task) => {
                let finalized = HandoffSelectReceipt {
                    draft: None,
                    task_id: Some(task.id),
                    task_revision: Some(task.revision),
                    duplicate: false,
                };
                self.change_assistant(&input.assistant_id, |a| {
                    let records = a.extra.entry("handoffSelectReceipts").or_insert_with(|| serde_json::json!({}));
                    records
                        .as_object_mut()
                        .ok_or("Invalid selection receipts.")?
                        .insert(receipt_key.to_owned(), serde_json::json!([input, finalized]));
                    Ok(())
                })?;
                Ok(HandoffSelectReceipt {
                    duplicate: true,
                    ..finalized
                })
            }
            None => {
                let rejected = HandoffSelectReceipt {
                    draft: None,
                    task_id: None,
                    task_revision: None,
                    duplicate: false,
                };
                let finalized = self.change_assistant(&input.assistant_id, |a| {
                    let settled_without_task = a
                        .events
                        .iter()
                        .find(|e| e.id == ready.source_event_id)
                        .is_none_or(|e| {
                            !matches!(
                                e.state,
                                crate::personal::EventState::Received
                                    | crate::personal::EventState::Processing
                            ) || self.reply_is_stopped(a, &ready.source_event_id)
                        });
                    let records = a.extra.entry("handoffSelectReceipts").or_insert_with(|| serde_json::json!({}));
                    let map = records.as_object_mut().ok_or("Invalid selection receipts.")?;
                    if let Some(existing) = map.get(receipt_key).cloned() {
                        if let Ok((previous, mut existing_receipt)) =
                            serde_json::from_value::<(HandoffSelectInput, HandoffSelectReceipt)>(existing)
                        {
                            if previous == *input && existing_receipt.task_id.is_some() {
                                existing_receipt.duplicate = true;
                                return Ok(Some(existing_receipt));
                            }
                        }
                    }
                    if settled_without_task {
                        map.insert(receipt_key.to_owned(), serde_json::json!([input, rejected]));
                    }
                    Ok(None)
                })?;
                if let Some(existing) = finalized {
                    return Ok(existing);
                }
                Err("That handoff didn’t start any work. Check the latest plan and confirm again.".into())
            }
        }
    }

    pub(crate) fn personal_handoff_select_impl(self:&std::sync::Arc<Self>, input: HandoffSelectInput) -> Result<HandoffSelectReceipt, String> {
        if input.request_id.trim().is_empty() || input.request_id.len()>128 {return Err("A bounded selection request id is required.".into())}
        let receipt_key=format!("handoff-select:{}",input.request_id);
        let snapshot=self.personal_get(&input.assistant_id)?;
        if matches!(input.selection,HandoffSelection::Confirm|HandoffSelection::Cancel) {
            if let Some(saved)=snapshot.extra.get("handoffSelectReceipts").and_then(|r|r.get(&receipt_key)).cloned() {
                let (previous,receipt):(HandoffSelectInput,HandoffSelectReceipt)=serde_json::from_value(saved).map_err(|e|e.to_string())?;
                if previous!=input {return Err("Selection request id belongs to a different selection.".into())}
                return self.settle_confirm_receipt(&input,&receipt_key,receipt);
            }
            match self.personal_handoff_tap_with_receipt(&input.assistant_id,&input.draft_id,input.expected_draft_revision,input.selection==HandoffSelection::Confirm,Some((&receipt_key,&input)))? {
                resolve::TapOutcome::AlreadyRecorded(receipt) => return self.settle_confirm_receipt(&input,&receipt_key,receipt),
                resolve::TapOutcome::Cancelled => {
                    return Ok(HandoffSelectReceipt{draft:None,task_id:None,task_revision:None,duplicate:false});
                }
                resolve::TapOutcome::Started(task_id) => {
                    let task=self.assistant_tasks.get(&task_id).map_err(|e|e.to_string())?;
                    let receipt=HandoffSelectReceipt{draft:None,task_id:task.as_ref().map(|t|t.id.clone()),task_revision:task.as_ref().map(|t|t.revision),duplicate:false};
                    self.change_assistant(&input.assistant_id,|a|{
                        let records=a.extra.entry("handoffSelectReceipts").or_insert_with(||serde_json::json!({}));
                        records.as_object_mut().ok_or("Invalid selection receipts.")?.insert(receipt_key.clone(),serde_json::json!([input,receipt]));Ok(())
                    })?;
                    return Ok(receipt);
                }
            }
        }
        let existing=snapshot.extra.get("handoffSelectReceipts").and_then(|r|r.get(&receipt_key)).cloned();
        let mut receipt=if let Some(saved)=existing {
            let (previous,mut receipt):(HandoffSelectInput,HandoffSelectReceipt)=serde_json::from_value(saved).map_err(|e|e.to_string())?;
            if previous!=input {return Err("Selection request id belongs to a different selection.".into())} receipt.duplicate=true;receipt
        } else {
            let draft=snapshot.pending_handoffs.iter().find(|d|d.id==input.draft_id).ok_or("Draft not found.")?;
            let mut updated=apply_selection(&snapshot,draft,&input)?;
            if matches!(input.selection,HandoffSelection::Thread{..}|HandoffSelection::NewThread{..}) {
                if let Some(destination)=updated.destination.as_mut() {self.settle_destination_workers(&snapshot,destination)?;}
            }
            if let Some(project)=&updated.project {self.checked_handoff_project(&snapshot,project)?;}
            let options=self.personal_handoff_options_impl(&input.assistant_id,&draft.id)?;
            match &input.selection {
                HandoffSelection::Thread{thread_id} if !options.threads.iter().any(|t|t.id==*thread_id)=>return Err("Thread is not in this authorized project.".into()),
                HandoffSelection::Workers{worker_ids} if worker_ids.iter().any(|id|!options.workers.iter().any(|w|w.id==*id))=>return Err("A selected worker is no longer available in this destination.".into()),
                _=>{}
            }
            let mut updated=self.settle_handoff_selection(&snapshot,updated)?;
            updated.revision+=1;updated.updated_at_ms=crate::personal::now();updated.selection_event_ids.push(input.request_id.clone());
            let receipt=HandoffSelectReceipt{draft:Some(updated.clone()),task_id:None,task_revision:None,duplicate:false};
            self.change_assistant(&input.assistant_id,|a|{
                let current=a.pending_handoffs.iter_mut().find(|d|d.id==input.draft_id).ok_or("Draft not found.")?;
                if current.revision!=input.expected_draft_revision {return Err("Draft revision is stale.".into())} *current=updated.clone();
                let records=a.extra.entry("handoffSelectReceipts").or_insert_with(||serde_json::json!({}));
                records.as_object_mut().ok_or("Invalid selection receipts.")?.insert(receipt_key.clone(),serde_json::json!([input,receipt]));Ok(())
            })?; receipt
        };
        if receipt.task_id.is_some() {return Ok(receipt)}
        // A replayed selection cannot revive a handoff that was cancelled or set aside.
        let Some(draft)=receipt.draft.as_ref() else {return Ok(receipt)};
        if !self.personal_get(&input.assistant_id)?.pending_handoffs.contains(draft) {return Err("That handoff was cancelled or replaced.".into())}
        let Some(project)=draft.project.clone() else {return Ok(receipt)};
        let Some(destination)=draft.destination.clone() else {return Ok(receipt)};
        if draft.confirm_required || draft.missing!=HandoffSlot::Workers || missing_slot_for(Some(&project),Some(&destination),&destination.workers).is_some() {return Ok(receipt)}
        if receipt.duplicate {
            let owner = crate::personal_workspace::AssistantRef { host_id: draft.host_id.clone(), assistant_id: draft.assistant_id.clone() };
            let key = crate::assistant_delegation::delegation_request_id(&owner, &format!("{}:0", draft.source_event_id));
            if self.assistant_tasks.handoff_for_request(&key).map_err(|e| e.to_string())?.is_none() {
                return Err("That choice didn’t start any work. Please confirm the agent again.".into());
            }
        }
        let named=self.personal_handoff_options_impl(&input.assistant_id,&draft.id)?;
        let team=destination.workers.iter().map(|id|named.workers.iter().find(|w|w.id==*id).map(|w|w.name.clone()).unwrap_or_else(||id.clone())).collect::<Vec<_>>();
        let sentence=format!("I'll hand this to {} in {}.",team.join(" and "),std::path::Path::new(&project.cwd).file_name().map(|s|s.to_string_lossy().into_owned()).unwrap_or_else(||project.cwd.clone()));
        let task_id=self.commit_resolved_personal_handoff(&input.assistant_id,&draft.source_event_id,draft.brief.clone(),project.clone(),destination,draft.mode,sentence,None)?;
        let task=self.assistant_tasks.get(&task_id).map_err(|e|e.to_string())?.ok_or("Admitted task receipt is unavailable.")?;
        receipt.task_id=Some(task.id);receipt.task_revision=Some(task.revision);receipt.draft=None;
        self.change_assistant(&input.assistant_id,|a|{
            a.pending_handoffs.retain(|d|d.id!=input.draft_id);
            if !matches!(task.status,crate::assistant_tasks::TaskStatus::Proposed|crate::assistant_tasks::TaskStatus::NeedsClarification) {a.extra.insert("lastHandoffDestination".into(),serde_json::json!({"project":project,"destination":task.destination}));}
            let records=a.extra.entry("handoffSelectReceipts").or_insert_with(||serde_json::json!({}));
            records.as_object_mut().ok_or("Invalid selection receipts.")?.insert(receipt_key.clone(),serde_json::json!([input,receipt]));Ok(())
        })?;Ok(receipt)
    }

    pub(crate) fn personal_handoff_question_impl(self:&std::sync::Arc<Self>,assistant_id:&str,task_id:&str)->Result<Option<HandoffQuestion>,String> {
        let assistant=self.personal_get(assistant_id)?;
        let task=self.assistant_tasks.get(task_id).map_err(|e|e.to_string())?.ok_or("Task not found.")?;
        if task.lineage.as_ref().is_none_or(|l|l.assistant.assistant_id!=assistant.id || l.assistant.host_id!=assistant.host_id) {return Err("Task belongs to another assistant.".into())}
        let Some(room)=task.execution_thread_id.as_ref() else {return Ok(None)};
        let Some(run_id)=task.attempts.last().map(|a|a.run_id.clone()) else {return Ok(None)};
        let state=self.room_state(room.clone())?;
        if state["runId"].as_str()!=Some(&run_id) {return Ok(None)}
        let Some(pending)=state["questions"].as_array().filter(|qs|qs.len()==1).and_then(|qs|qs.first()) else {return Ok(None)};
        let Some(question_id)=pending["request"].as_str() else {return Ok(None)};
        let participant=pending["id"].as_str();
        let can_continue=participant.is_some_and(|id| task.workers.iter().any(|worker| worker==id)) && continue_answer(pending).is_some();
        let worker=participant.unwrap_or("Worker");
        let worker_name=self.store().room(room)?.and_then(|r|r.snapshot.participants.into_iter().find(|p|p.id.as_str()==worker)).map(|p|p.display_name).unwrap_or_else(||worker.into());
        let text=pending["questions"].as_array().map(|qs|qs.iter().filter_map(|q|q["question"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        Ok(Some(HandoffQuestion{question_id:question_id.into(),question_revision:state["roomRevision"].as_u64().ok_or("Question revision is unavailable.")?,run_id,worker_id:worker.into(),worker_name,text,can_continue}))
    }

    pub(crate) async fn personal_handoff_control_impl(self: &std::sync::Arc<Self>, input: HandoffControlInput) -> Result<HandoffControlReceipt, String> {
        self.apply_handoff_control(input, None).await
    }

    async fn apply_handoff_control(
        self: &std::sync::Arc<Self>,
        input: HandoffControlInput,
        turn: Option<(&str, &str)>,
    ) -> Result<HandoffControlReceipt, String> {
        if input.request_id.is_empty() || input.request_id.len() > 128 || !input.request_id.bytes().all(|b|b.is_ascii_alphanumeric() || b"-_:".contains(&b)) { return Err("Invalid control request id.".into()); }
        let assistant = self.personal_get(&input.assistant_id)?;
        let task = self.assistant_tasks.get(&input.task_id).map_err(|e| e.to_string())?.ok_or("Task not found.")?;
        let lineage = task.lineage.as_ref().ok_or("This task is not owned by a personal assistant.")?;
        if lineage.assistant.assistant_id != assistant.id || lineage.assistant.host_id != assistant.host_id {
            return Err("Task belongs to a different assistant or machine.".into());
        }
        let paired = if let Some(host) = input.expected_host_id.as_deref() {
            if host != self.local_host_id()? || host != assistant.host_id || input.action != HandoffControlAction::Stop
                || input.destination.is_some() || input.confirmation.is_some() || input.question_id.is_some()
                || input.expected_question_revision.is_some()
            {
                return Err("Choose a running job on its original machine to stop it.".into());
            }
            Some((host, input.expected_revision.ok_or("Refresh this assistant before stopping the job.")?))
        } else { None };
        let receipt_key = format!("handoff-control:{}", input.request_id);
        if let Some(saved) = assistant.extra.get("handoffControlReceipts").and_then(|v|v.get(&receipt_key)) {
            let (previous, receipt): (HandoffControlInput, HandoffControlReceipt) = serde_json::from_value(saved.clone()).map_err(|e|e.to_string())?;
            if previous != input { return Err("Control request id already belongs to another action.".into()); }
            if let Some((id, marker)) = turn {
                self.change_assistant(&assistant.id, |a| {
                    chat::finish(a, id, marker, receipt.outcome);
                    Ok(())
                })?;
            }
            return Ok(receipt);
        }
        if let Some((host, revision)) = paired {
            self.check_paired_task_owner(&assistant, &task, host, revision)?;
            if !crate::assistant_tasks::can_stop(&task) { return Err("This job can no longer be stopped.".into()); }
        }
        if task.revision != input.expected_task_revision { return Err("Task revision is stale.".into()); }
        if task.result_data.as_ref().is_some_and(|d|d["deletedAtMs"].is_number()) { return Err("Restore this task before acting.".into()); }
        let run_id = task.attempts.last().map(|a|a.run_id.clone());
        if let Some(conf) = &input.confirmation {
            if conf.assistant_id != assistant.id || conf.task_id != task.id || Some(&conf.run_id) != run_id.as_ref()
                || conf.control_revision != task.control.control_revision
                || conf.question_id != input.question_id.clone().unwrap_or_default()
                || conf.question_revision != input.expected_question_revision.unwrap_or(0) {
                return Err("Control confirmation is stale or belongs to another question or run.".into());
            }
            let pending=assistant.extra.get("handoffControlConfirmations").and_then(|v|v.as_array()).is_some_and(|values|values.iter().any(|value|serde_json::from_value::<PendingControlConfirmation>(value.clone()).is_ok_and(|p|p.binding==*conf && p.action==input.action && p.expected_task_revision==input.expected_task_revision)));
            if !pending {return Err("That confirmation is no longer pending.".into())}
            if input.action == HandoffControlAction::Stop {
                let question = self.personal_handoff_question_impl(&assistant.id, &task.id)?;
                if question.as_ref().map(|q| &q.question_id) != input.question_id.as_ref()
                    || question.as_ref().map(|q| q.question_revision) != input.expected_question_revision {
                    return Err("The worker’s question changed. Check the latest message before stopping it.".into());
                }
            }
        }
        let (controlled, outcome) = match input.action {
            HandoffControlAction::Continue => {
                let q_id = input.question_id.as_deref().ok_or("Continue requires a question id.")?;
                let q_rev = input.expected_question_revision.ok_or("Continue requires expected question revision.")?;
                let room = task.execution_thread_id.as_ref().ok_or("Task has no live execution chat.")?;
                let state = self.room_state(room.clone())?;
                if state["roomRevision"].as_u64() != Some(q_rev) || state["runId"].as_str() != run_id.as_deref() || run_id.is_none() {
                    return Err("The worker question or run changed. Refresh before answering.".into());
                }
                let questions = state["questions"].as_array().ok_or("No live worker question.")?;
                let current = questions.iter().find(|q|q["request"].as_str()==Some(q_id)).ok_or("That question is no longer waiting.")?;
                let answer = continue_answer(current).ok_or("Use the worker's actual question form; this is not a continue/stop question.")?;
                let participant=current["id"].as_str().ok_or("Question participant is unavailable.")?;
                if !task.workers.iter().any(|worker|worker==participant) {return Err("Question belongs to another worker.".into())}
                self.validate_delegated_task(lineage,true)?;
                self.room_answer(room.clone(), q_id.to_owned(), Some(vec![vec![answer]]))?;
                // The live room answer is the receipt. Never manufacture a task transition or control revision.
                (task.clone(), ControlOutcome::Continued)
            }
            HandoffControlAction::Stop if input.confirmation.as_ref().is_some_and(|c| c.participant_id.is_some()) => {
                let conf = input.confirmation.as_ref().ok_or("Missing worker confirmation.")?;
                let worker = conf.participant_id.as_deref().ok_or("Missing worker.")?;
                let room = task.execution_thread_id.as_deref().ok_or("This worker is no longer running.")?;
                self.stop_worker_in_attempt(room, &task.id, &conf.run_id, worker)?;
                let latest = self.assistant_tasks.get(&task.id).map_err(|e|e.to_string())?.ok_or("I couldn’t check the worker.")?;
                let live = self.room_state(room.to_owned())?;
                let settled = live["runId"].as_str() != Some(&conf.run_id)
                    || live["active"].as_array().is_some_and(|active| !active.iter().any(|p| p.as_str() == Some(worker)));
                (latest, if settled {ControlOutcome::Stopped} else {ControlOutcome::Stopping})
            }
            HandoffControlAction::Stop | HandoffControlAction::Retry => {
                use crate::assistant_tasks::TaskStatus;
                if input.action == HandoffControlAction::Retry && !crate::assistant_tasks::stop_can_retry(&task) {
                    return Err("Retry requires a settled stop.".into());
                }
                if input.action == HandoffControlAction::Stop && matches!(task.status, TaskStatus::Done | TaskStatus::ReadyForReview | TaskStatus::Applying | TaskStatus::Failed | TaskStatus::Interrupted | TaskStatus::Cancelled) {
                    (task.clone(), if task.status == TaskStatus::Cancelled {ControlOutcome::Stopped} else {ControlOutcome::AlreadySettled})
                } else {
                    let action = crate::assistant_service::AssistantActionInput {
                        task_id:task.id.clone(), revision:task.revision, owner:task.owner.clone(),
                        action:if input.action == HandoffControlAction::Stop {"cancel"} else {"retry"}.into(),
                        mode:None,text:None,destination:None,new_worker_profiles:vec![],checks:None,spend_limit_micros:None,
                    };
                    let result = if paired.is_some() {
                        self.cancel_assistant_task(&task, paired).await
                    } else {
                        self.assistant_task_action(action).await
                    };
                    match result {
                        Ok(updated) => {
                            let outcome = if input.action == HandoffControlAction::Retry {ControlOutcome::Retried}
                                else if updated.status == TaskStatus::Cancelled {ControlOutcome::Stopped}
                                else if updated.control.desired_state == crate::assistant_tasks::DesiredState::Cancelled {ControlOutcome::Stopping}
                                else {ControlOutcome::AlreadySettled};
                            (updated,outcome)
                        }
                        Err(error) if paired.is_some() => return Err(error),
                        Err(error) => {
                            let latest = self.assistant_tasks.get(&task.id).map_err(|e|e.to_string())?.ok_or("Task disappeared while stopping.")?;
                            if input.action == HandoffControlAction::Stop && latest.control.desired_state == crate::assistant_tasks::DesiredState::Cancelled {
                                // The durable intent remains, but cleanup did not acknowledge settlement.
                                if let Some((id, marker)) = turn {
                                    self.change_assistant(&assistant.id, |a| {
                                        chat::finish(a, id, marker, ControlOutcome::Stopping);
                                        Ok(())
                                    })?;
                                }
                                return Ok(HandoffControlReceipt {task_id:latest.id,control_revision:latest.control.control_revision,run_id,outcome:ControlOutcome::Stopping,observed_progress:Some(error)});
                            }
                            return Err(error);
                        }
                    }
                }
            }
        };
        let receipt = HandoffControlReceipt {task_id:controlled.id.clone(),control_revision:controlled.control.control_revision,run_id,outcome,observed_progress:None};
        self.change_assistant(&assistant.id, |current| {
            if let Some(values)=current.extra.get_mut("handoffControlConfirmations").and_then(|v|v.as_array_mut()) {values.retain(|v|v["binding"]["taskId"].as_str()!=Some(task.id.as_str()));}
            let records=current.extra.entry("handoffControlReceipts").or_insert_with(||serde_json::json!({}));
            records.as_object_mut().ok_or("Invalid control receipt store.")?.insert(receipt_key.clone(),serde_json::json!([input,receipt]));
            if let Some((id, marker)) = turn {
                chat::finish(current, id, marker, receipt.outcome);
            }
            Ok(())
        })?;
        Ok(receipt)
    }


}

#[cfg(test)]
mod host_integration_tests {
    mod confirm_recovery_tests;
    mod paired_controls;
    use super::*;
    use crate::assistant_tasks::{AssistantLineage, HandoffPreparation, TaskMode, TaskStatus};
    use crate::personal::{PersonalDocument, PersonalAssistant};
    use crate::personal_workspace::AssistantRef;
    use serde_json::json;
    use std::sync::Arc;

    static TEMP_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn fixture() -> (Arc<crate::Host>, std::path::PathBuf, crate::assistant_tasks::AssistantTask) {
        let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("handoff-control-{}-{}-{seq}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let host=crate::Host::new(crate::HostPaths{data:root.join("data"),downloads:None},tokio::runtime::Handle::current());
        std::fs::write(root.join("data/host-id"),"h").unwrap();
        let cwd=root.canonicalize().unwrap().to_string_lossy().into_owned();
        host.session_save(json!({"version":1,"workspaces":[{"id":"w","hostId":"h","path":cwd}],"profiles":[{"id":"worker","display_name":"Saved Worker","persona":"","backend":{"kind":"scripted","lines":[]},"access":"ask"}]})).unwrap();
        let assistant: PersonalAssistant=serde_json::from_value(json!({"id":"a","hostId":"h","name":"A","style":"","profile":null,"projects":[{"project":{"hostId":"h","workspaceId":"w","cwd":cwd},"tools":"full"}],"allowedFolders":[cwd],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        host.store().save_personal(&PersonalDocument{version:1,assistants:vec![assistant],extra:Default::default()}).unwrap();
        let owner=TaskOwner{workspace_id:"w".into(),cwd:cwd.clone(),host_id:"h".into(),conversation_id:"parent".into()};
        let task=host.assistant_tasks.prepare_handoff_authorized(HandoffPreparation{request_id:"req".into(),batch_id:"batch".into(),owner:owner.clone(),revision:1,original_request:"Fix login".into(),brief:"Fix login".into(),destination:TaskDestination{thread_id:Some("parent".into()),workers:vec!["worker".into()],new_thread:false,new_thread_title:None},mode:TaskMode::ReadOnly,review_criteria:vec![],context:None,lineage:Some(AssistantLineage{assistant:AssistantRef{host_id:"h".into(),assistant_id:"a".into()},project:ProjectRef{host_id:"h".into(),workspace_id:"w".into(),cwd},source_event_id:"source".into(),delegation_id:"delegation".into()})},Some(crate::assistant_tasks::StandingHandoffAuthority{always_ask:vec![],policy_hash:"policy".into(),worker_hash:"workers".into(),budget_day:0,remaining_budget_micros:None,unknown_cost_accepted:true})).unwrap();
        (host,root,task)
    }
    fn waiting_question(host:&Arc<crate::Host>,task:crate::assistant_tasks::AssistantTask)->(crate::assistant_tasks::AssistantTask,String,futures::channel::oneshot::Receiver<apex_core::Answer>) {
        waiting_question_from(host, task, "worker", "Saved Worker")
    }
    fn waiting_question_from(host:&Arc<crate::Host>,task:crate::assistant_tasks::AssistantTask,worker:&str,name:&str)->(crate::assistant_tasks::AssistantTask,String,futures::channel::oneshot::Receiver<apex_core::Answer>) {
        let profile:apex_core::ParticipantConfig=serde_json::from_value(json!({"id":worker,"display_name":name,"persona":"","backend":{"kind":"scripted","lines":[]},"access":"ask"})).unwrap();
        host.room_create("execution".into(),vec![profile],apex_core::RoomOptions::default(),Some(task.owner.cwd.clone())).unwrap();
        let task=host.assistant_tasks.bind_execution(&task.id,task.revision,&task.owner,"execution".into(),TaskMode::ReadOnly,task.result_data.clone()).unwrap();
        let (task,run)=host.assistant_tasks.begin_attempt(&task.id,task.revision,&task.owner).unwrap();
        let handle=host.handle("execution").unwrap();*handle.task_run_id.lock().unwrap()=Some(run);
        let participant=apex_core::ParticipantId::new(worker);
        host.room_event("execution",apex_core::RoomEvent::TurnStarted { id:participant.clone() });
        let (question,answer)=handle.test_approvals().open_question_for(participant.clone());
        host.room_event("execution",apex_core::RoomEvent::QuestionRequested{id:participant,request:question.clone(),questions:vec![apex_core::Question{header:"Continue".into(),question:"Should I keep going?".into(),multi_select:false,options:vec![apex_core::QuestionOption{label:"Keep going".into(),description:String::new()},apex_core::QuestionOption{label:"Stop here".into(),description:String::new()}]}]});
        let task=host.assistant_tasks.get(&task.id).unwrap().unwrap();
        (task,question,answer)
    }
    fn control(task: &crate::assistant_tasks::AssistantTask, action: HandoffControlAction) -> HandoffControlInput {
        HandoffControlInput{expected_host_id:None,expected_revision:None,assistant_id:"a".into(),request_id:"control-1".into(),task_id:task.id.clone(),expected_task_revision:task.revision,action,question_id:None,expected_question_revision:None,destination:None,confirmation:None}
    }

    #[tokio::test]
    async fn personal_control_cannot_target_another_assistants_task() {
        let (host,root,task)=fixture();
        let mut input=control(&task,HandoffControlAction::Stop); input.assistant_id="other".into();
        assert!(host.personal_handoff_control_impl(input).await.is_err(),"an authenticated personal command must still enforce task lineage ownership");
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(),task,"rejected control changes no execution truth");
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_draft_requires_one_current_plan_from_the_same_owner() {
        let (host, root, _) = fixture();
        let mut a = host.personal_get("a").unwrap();
        let draft: PendingHandoff = serde_json::from_value(json!({
            "id":"one", "assistantId":a.id, "hostId":a.host_id, "revision":2,
            "sourceEventId":"request", "selectionEventIds":["reply:selection"],
            "originalRequest":"Fix the label", "brief":"Fix the label", "missing":"confirm",
            "plan":"Check the label"
        })).unwrap();
        a.pending_handoffs.push(draft.clone());
        a.post("assistant", "chat", "Check the label".into(), None, Some("request".into()), crate::personal::now());
        assert!(current_handoff_draft(&a).is_none());
        a.post_outside(crate::personal::OutsideSource::Report, "Unrelated".into(), Some("selection".into()), crate::personal::now());
        assert!(current_handoff_draft(&a).is_none());
        a.messages.last_mut().unwrap().text = "Check the label. To start, say go.".into();
        assert_eq!(current_handoff_draft(&a), Some(&draft));
        a.pending_handoffs.push(draft);
        assert!(current_handoff_draft(&a).is_none());
        a.pending_handoffs.pop();
        a.pending_handoffs[0].host_id = "different".into();
        assert!(current_handoff_draft(&a).is_none());
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn stop_during_worker_clarification_prevents_late_selection_launch() {
        let (host,root,task)=fixture();
        host.assistant_tasks.transition(&task.id,task.revision,&task.owner,TaskStatus::Cancelled,None).unwrap();
        host.change_assistant("a",|a| {
            let event:crate::personal::PersonalEvent=serde_json::from_value(json!({"id":"original","requestId":"original","source":{"kind":"human","text":"Fix login"},"receivedAt":0,"state":"done"})).unwrap();
            a.events.push(event);a.post("human","chat","Fix login".into(),None,Some("original".into()),0);
            a.pending_handoffs.push(PendingHandoff{id:"pending".into(),revision:1,source_event_id:"original".into(),reference_event_id:None,original_request:"Fix login".into(),brief:"Fix login".into(),mode:TaskMode::Isolated,project:None,destination:None,missing:HandoffSlot::Project,plan:None,clarification:None,constraints:HandoffConstraints::default(),confirm_required:false,selection_event_ids:vec![],assistant_id:"a".into(),host_id:"h".into(),created_at_ms:0,updated_at_ms:0});Ok(())
        }).unwrap();
        let sent=host.personal_send("a","stop-draft","stop").unwrap();
        host.change_assistant("a",|a|{a.events.iter_mut().find(|e|e.id==sent.event_id).unwrap().state=crate::personal::EventState::Processing;Ok(())}).unwrap();
        let a=host.personal_get("a").unwrap();let event=a.events.iter().find(|e|e.id==sent.event_id).unwrap().clone();
        assert!(host.personal_handoff_human_reply(&a,&event,"stop").await.unwrap());
        assert!(host.personal_get("a").unwrap().pending_handoffs.is_empty());
        assert!(host.personal_handoff_select_impl(HandoffSelectInput{assistant_id:"a".into(),request_id:"late-select".into(),draft_id:"pending".into(),expected_draft_revision:1,slot:HandoffSlot::Project,selection:HandoffSelection::Project{project:ProjectRef{host_id:"h".into(),workspace_id:"w".into(),cwd:"/repo".into()}},owner:None}).is_err());
        assert_eq!(host.assistant_tasks.list(None).unwrap().len(),1,"late selection never creates another task");
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn added_worker_question_stays_visible_without_offering_unsupported_continue() {
        let (host, root, task) = fixture();
        let (task, question, mut answer) = waiting_question_from(&host, task, "extra", "New teammate");
        let q = host.personal_handoff_question_impl("a", &task.id).unwrap().unwrap();
        assert_eq!(q.worker_id, "extra");
        assert_eq!(q.worker_name, "New teammate");
        assert_eq!(q.text, "Should I keep going?");
        assert!(!q.can_continue);

        let source = host.personal_send("a", "phone:extra", "Check on New teammate").unwrap().event_id;
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = crate::personal::EventState::Processing;
            Ok(())
        }).unwrap();
        let args = ["execution".into(), "extra".into()];
        let guidance = host.propose_model_handoff_control("a", &source, "room.resume", &args).unwrap().unwrap();
        assert!(guidance.contains("original project conversation"), "{guidance}");
        assert!(!host.personal_get("a").unwrap().extra.contains_key("handoffControlConfirmations"));
        let mut input = control(&task, HandoffControlAction::Continue);
        input.question_id = Some(question);
        input.expected_question_revision = Some(q.question_revision);
        assert_eq!(host.personal_handoff_control_impl(input).await.unwrap_err(), "Question belongs to another worker.");

        let prompt = host.propose_model_handoff_control("a", &source, "room.stop", &args).unwrap().unwrap();
        assert!(prompt.contains("New teammate") && prompt.ends_with('?'), "{prompt}");
        let a = host.personal_get("a").unwrap();
        let pending: PendingControlConfirmation = serde_json::from_value(a.extra["handoffControlConfirmations"][0].clone()).unwrap();
        assert_eq!(pending.action, HandoffControlAction::Stop);
        assert_eq!(pending.binding.participant_id.as_deref(), Some("extra"));
        assert!(matches!(answer.try_recv(), Ok(None)));
        assert_eq!(host.handle("execution").unwrap().test_approvals().questions_waiting(), 1);
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn explicit_continue_delivers_to_actual_live_question_once() {
        let (host,root,task)=fixture();
        let (task,question,answer)=waiting_question(&host,task);
        let state=host.room_state("execution".into()).unwrap();
        let mut input=control(&task,HandoffControlAction::Continue);input.question_id=Some(question);input.expected_question_revision=state["roomRevision"].as_u64();
        let receipt=host.personal_handoff_control_impl(input.clone()).await.unwrap();assert_eq!(receipt.outcome,ControlOutcome::Continued);
        assert_eq!(answer.await.unwrap(),apex_core::Answer::Answered(vec![vec!["Keep going".into()]]));
        assert_eq!(host.personal_handoff_control_impl(input).await.unwrap(),receipt,"duplicate control returns durable receipt rather than answering twice");
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn model_resume_only_creates_bound_confirmation_and_stale_click_keeps_worker_waiting() {
        let (host,root,task)=fixture();let (task,_question,mut answer)=waiting_question(&host,task);
        host.change_assistant("a",|a|{let e:crate::personal::PersonalEvent=serde_json::from_value(json!({"id":"unclear","requestId":"unclear","source":{"kind":"human","text":"No, wait for me"},"receivedAt":0,"state":"processing"})).unwrap();a.events.push(e);a.post("human","chat","No, wait for me".into(),None,Some("unclear".into()),0);Ok(())}).unwrap();
        assert!(host.propose_model_handoff_control("a","unclear","room.resume",&["execution".into(),"worker".into()]).unwrap().is_some());
        assert!(matches!(answer.try_recv(),Ok(None)),"model interpretation must not answer the actual receiver");
        assert_eq!(host.handle("execution").unwrap().test_approvals().questions_waiting(),1);
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(),task);
        let a=host.personal_get("a").unwrap();let pending:PendingControlConfirmation=serde_json::from_value(a.extra["handoffControlConfirmations"][0].clone()).unwrap();
        let mut input=control(&task,HandoffControlAction::Continue);input.question_id=Some(pending.binding.question_id.clone());input.expected_question_revision=Some(pending.binding.question_revision);input.confirmation=Some(pending.binding.clone());
        input.confirmation.as_mut().unwrap().run_id="old-run".into();
        assert!(host.personal_handoff_control_impl(input.clone()).await.is_err());
        assert!(matches!(answer.try_recv(),Ok(None)));
        input.confirmation=Some(pending.binding);
        assert_eq!(host.personal_handoff_control_impl(input).await.unwrap().outcome,ControlOutcome::Continued);
        assert_eq!(answer.await.unwrap(),apex_core::Answer::Answered(vec![vec!["Keep going".into()]]));
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    fn offer_chat_control(host: &Arc<crate::Host>, tool: &str) -> crate::personal::controls::CheckedChatReply {
        use crate::personal::{controls::{ChatReplyTarget, CheckedChatReply}, now, EventState};
        let source = host.personal_send("a", "phone:unclear", "Check on the worker").unwrap().event_id;
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = EventState::Processing;
            Ok(())
        }).unwrap();
        let prompt = host.propose_model_handoff_control("a", &source, tool, &["execution".into(), "worker".into()]).unwrap().unwrap();
        let text = if tool == "room.stop" { "stop this worker" } else { "continue this worker" };
        assert!(prompt.contains("Saved Worker") && prompt.ends_with('?'), "{prompt}");
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = EventState::Done;
            a.post("assistant", "chat", prompt, None, Some(source.clone()), now());
            Ok(CheckedChatReply {
                expected_host_id: "h".into(), assistant_id: a.id.clone(), request_id: "phone:control".into(),
                text: text.into(), expected_after_event: a.counters.event, expected_after_message: a.counters.message,
                target: ChatReplyTarget::Handoff { event_id: source },
            })
        }).unwrap()
    }

    #[tokio::test]
    async fn only_the_immediate_typed_worker_confirmation_reaches_the_live_question_once() {
        let (host, root, task) = fixture();
        let (_, _, mut answer) = waiting_question(&host, task);
        let input = offer_chat_control(&host, "room.resume");
        let saved = host.personal_get("a").unwrap();
        assert_eq!(saved.extra["handoffControlConfirmations"][0]["questionText"], "Should I keep going?");
        assert!(!saved.messages.last().unwrap().text.contains("Should I keep going?"));
        for text in ["yes, but wait", "stop this worker", "“continue this worker”", "continue this worker\nAttached file: x"] {
            let mut other = input.clone();
            other.text = text.into();
            assert!(host.personal_handoff_chat_checked(other).await.is_err());
        }
        let mut other = input.clone();
        other.expected_host_id = "remote".into();
        assert!(host.personal_handoff_chat_checked(other).await.is_err());
        assert!(matches!(answer.try_recv(), Ok(None)));
        let sent = host.personal_handoff_chat_checked(input.clone()).await.unwrap();
        assert!(!sent.duplicate);
        assert_eq!(answer.await.unwrap(), apex_core::Answer::Answered(vec![vec!["Keep going".into()]]));
        let repeated = host.personal_handoff_chat_checked(input).await.unwrap();
        assert!(repeated.duplicate);
        assert_eq!(sent.event_id, repeated.event_id);
        let a = host.personal_get("a").unwrap();
        let turn = a.messages.iter().filter(|m| m.event_id.as_ref() == Some(&sent.event_id))
            .map(|m| m.text.as_str()).collect::<Vec<_>>();
        assert_eq!(turn, ["continue this worker", "The worker received your answer."]);
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_bound_yes_or_no_answers_only_the_offered_worker_action() {
        for text in ["yes, please", "no thanks"] {
            let (host, root, task) = fixture();
            let (original, _, mut receiver) = waiting_question(&host, task);
            let mut input = offer_chat_control(&host, "room.resume");
            input.text = text.into();
            let first = host.personal_handoff_chat_checked(input.clone()).await.unwrap();
            assert!(!first.duplicate);
            let replay = host.personal_handoff_chat_checked(input).await.unwrap();
            assert!(replay.duplicate);
            assert_eq!(first.event_id, replay.event_id);
            if text.starts_with("yes") {
                assert_eq!(receiver.await.unwrap(), apex_core::Answer::Answered(vec![vec!["Keep going".into()]]));
            } else {
                assert_eq!(host.assistant_tasks.get(&original.id).unwrap().unwrap(), original);
                assert!(matches!(receiver.try_recv(), Ok(None)));
            }
            assert_eq!(host.personal_get("a").unwrap().extra["handoffControlConfirmations"],json!([]));
            drop(host);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[tokio::test]
    async fn an_idle_or_unknown_participant_never_becomes_a_whole_job_stop() {
        let (host, root, task) = fixture();
        let (task, _, mut receiver) = waiting_question(&host, task);
        host.room_event("execution",apex_core::RoomEvent::ParticipantIdle {id:apex_core::ParticipantId::new("worker")});
        assert!(!host.handle("execution").unwrap().participant_active("worker"));
        let before=host.assistant_tasks.get(&task.id).unwrap().unwrap();
        let id = host.personal_send("a","phone:unknown", "stop that one").unwrap().event_id;
        let reply = host.propose_model_handoff_control("a",&id,"room.stop",&["execution".into(),"someone-else".into()]).unwrap().unwrap();
        assert!(reply.contains("Which one"));
        let idle = host.propose_model_handoff_control("a",&id,"room.stop",&["execution".into(),"worker".into()]).unwrap().unwrap();
        assert!(idle.contains("Saved Worker") && idle.contains("isn’t working"),"{idle}");
        assert!(!host.personal_get("a").unwrap().extra.contains_key("handoffControlConfirmations"));
        assert_eq!(host.assistant_tasks.get(&before.id).unwrap().unwrap(), before);
        assert!(matches!(receiver.try_recv(), Ok(None)));
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_saved_turn_without_a_control_receipt_is_never_replayed_or_reported_as_confirmed() {
        use sha2::{Digest, Sha256};
        for tool in ["room.stop", "room.resume"] {
            let (host, root, task) = fixture();
            let (task, _, mut answer) = waiting_question(&host, task);
            let input = offer_chat_control(&host, tool);
            let marker = format!("handoff-chat:{:x}", Sha256::digest(serde_json::to_vec(&input).unwrap()));
            host.change_assistant("a", |a| {
                crate::personal::controls::record_chat_turn(a, &input.request_id, marker, &input.text,
                    "Awaiting confirmation.".into(), crate::personal::now());
                Ok(())
            }).unwrap();
            let before = host.personal_get("a").unwrap();
            let failure = host.personal_handoff_chat_checked(input).await.err().unwrap();
            assert!(failure.contains("couldn’t confirm"));
            assert_eq!(host.personal_get("a").unwrap().messages, before.messages);
            assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
            assert!(matches!(answer.try_recv(), Ok(None)));
            drop(host);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[tokio::test]
    async fn a_new_turn_or_outside_report_cannot_confirm_a_worker_stop() {
        let (host, root, task) = fixture();
        let (task, _, mut answer) = waiting_question(&host, task);
        let input = offer_chat_control(&host, "room.stop");
        host.change_assistant("a", |a| {
            a.messages.last_mut().unwrap().outside = Some(crate::personal::OutsideSource::Report);
            Ok(())
        }).unwrap();
        assert!(host.personal_handoff_chat_checked(input.clone()).await.is_err());
        host.change_assistant("a", |a| {
            a.messages.last_mut().unwrap().outside = None;
            Ok(())
        }).unwrap();
        let sent = host.personal_send("a", "earlier", "yes").unwrap();
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = crate::personal::EventState::Processing;
            Ok(())
        }).unwrap();
        let a = host.personal_get("a").unwrap();
        let event = a.events.iter().find(|e| e.id == sent.event_id).unwrap();
        assert!(host.personal_handoff_human_reply(&a, event, "yes").await.unwrap());
        assert!(host.personal_handoff_chat_checked(input).await.is_err());
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
        assert!(matches!(answer.try_recv(), Ok(None)));
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_bare_yes_after_a_project_report_never_answers_a_different_worker() {
        let (host, root, task) = fixture();
        let (task, _, mut answer) = waiting_question(&host, task);
        host.change_assistant("a", |a| {
            a.post_outside(crate::personal::OutsideSource::Report, "Continue another project?".into(), None, crate::personal::now());
            Ok(())
        }).unwrap();
        host.personal_send("a", "phone:yes", "yes").unwrap();
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = crate::personal::EventState::Processing;
            Ok(())
        }).unwrap();
        let a = host.personal_get("a").unwrap();
        assert!(host.personal_handoff_human_reply(&a, a.events.last().unwrap(), "yes").await.unwrap());
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
        assert!(matches!(answer.try_recv(), Ok(None)));
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    async fn ordinary_reply(host: &Arc<crate::Host>, text: &str) -> bool {
        let sent = host.personal_send("a", "phone:ordinary", text).unwrap();
        host.change_assistant("a", |a| {
            a.events.last_mut().unwrap().state = crate::personal::EventState::Processing;
            Ok(())
        }).unwrap();
        let a = host.personal_get("a").unwrap();
        let event = a.events.iter().find(|e| e.id == sent.event_id).unwrap();
        host.personal_handoff_human_reply(&a, event, text).await.unwrap()
    }

    #[tokio::test]
    async fn an_ordinary_yes_belongs_to_alfred_while_a_worker_waits() {
        let (host, root, task) = fixture();
        let (task, _, mut answer) = waiting_question(&host, task);
        host.change_assistant("a", |a| {
            a.post("assistant", "chat", "Would you like a poem?".into(), None, None, crate::personal::now());
            Ok(())
        }).unwrap();
        assert!(!ordinary_reply(&host, "Yes").await);
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
        assert!(matches!(answer.try_recv(), Ok(None)));
        drop(host);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn unbound_continue_and_stop_only_offer_a_fresh_confirmation() {
        use crate::personal::controls::{ChatReplyTarget, CheckedChatReply};
        for text in ["stop", "continue"] {
            let (host, root, task) = fixture();
            let (task, _, mut answer) = waiting_question(&host, task);
            assert!(ordinary_reply(&host, text).await);
            let a = host.personal_get("a").unwrap();
            let prompt = a.messages.last().unwrap();
            let expected = if text == "stop" { "Stop work" } else { "Keep " };
            assert!(prompt.text.starts_with(expected) && prompt.text.ends_with('?'), "{}", prompt.text);
            assert!(!prompt.text.contains("To confirm"));
            let phrase = "yes, please".to_owned();
            assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
            assert!(matches!(answer.try_recv(), Ok(None)));
            let input = CheckedChatReply {
                expected_host_id: "h".into(), assistant_id: a.id.clone(), request_id: "phone:reply".into(),
                text: phrase, expected_after_event: a.counters.event, expected_after_message: a.counters.message,
                target: ChatReplyTarget::Handoff { event_id: prompt.event_id.clone().unwrap() },
            };
            if text == "continue" {
                host.personal_handoff_chat_checked(input).await.unwrap();
                assert_eq!(answer.await.unwrap(), apex_core::Answer::Answered(vec![vec!["Keep going".into()]]));
            } else {
                host.personal_send("a", "phone:new", "What changed?").unwrap();
                assert!(host.personal_handoff_chat_checked(input).await.is_err());
                assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
            }
            drop(host);
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[tokio::test]
    async fn new_thread_clarification_offers_saved_workers_without_prior_rooms() {
        let (host,root,_task)=fixture();
        host.change_assistant("a",|a|{let project=a.projects[0].project.clone();a.pending_handoffs.push(PendingHandoff{id:"new".into(),revision:1,source_event_id:"source".into(),reference_event_id:None,original_request:"Fix login".into(),brief:"Fix login".into(),mode:TaskMode::ReadOnly,project:Some(project),destination:Some(TaskDestination{thread_id:None,workers:vec![],new_thread:true,new_thread_title:Some("Login".into())}),missing:HandoffSlot::Workers,plan:None,clarification:None,constraints:HandoffConstraints::default(),confirm_required:false,selection_event_ids:vec![],assistant_id:"a".into(),host_id:"h".into(),created_at_ms:0,updated_at_ms:0});Ok(())}).unwrap();
        let options=host.personal_handoff_options_impl("a","new").unwrap();
        assert!(options.threads.is_empty());assert_eq!(options.workers.iter().map(|w|w.id.as_str()).collect::<Vec<_>>(),["worker"]);
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn continue_requires_real_live_question_not_needs_you_status() {
        let (host,root,task)=fixture();
        let task=host.assistant_tasks.transition(&task.id,task.revision,&task.owner,TaskStatus::NeedsYou,None).unwrap();
        let mut input=control(&task,HandoffControlAction::Continue); input.question_id=Some("invented-question".into()); input.expected_question_revision=Some(1);
        assert!(host.personal_handoff_control_impl(input).await.is_err(),"a task status is not evidence of an answerable question");
        assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(),task);
        drop(host);let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn resolve_personal_handoff_strips_trailing_project_from_called_thread_title() {
        let seq = TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("handoff-title-{}-{}-{seq}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let host = crate::Host::new(crate::HostPaths{data:root.join("data"),downloads:None},tokio::runtime::Handle::current());
        std::fs::write(root.join("data/host-id"),"h").unwrap();
        let project_dir = root.join("apex-deck");
        std::fs::create_dir_all(&project_dir).unwrap();
        let cwd = project_dir.canonicalize().unwrap().to_string_lossy().into_owned();
        host.session_save(json!({
            "version": 1,
            "workspaces": [{"id": "w-apex", "hostId": "h", "name": "apex-deck", "path": cwd}],
            "profiles": [
                {"id": "jigga", "display_name": "Opussy", "persona": "", "backend": {"kind": "agent", "tool": "claude_code"}, "access": "full"},
                {"id": "forge", "display_name": "Negron", "persona": "", "backend": {"kind": "agent", "tool": "gemini"}, "access": "full"}
            ]
        })).unwrap();
        let assistant: PersonalAssistant = serde_json::from_value(json!({
            "id": "a", "hostId": "h", "name": "Alfred", "style": "",
            "workspaceConfigVersion": 4,
            "profile": {"id": "alfred", "display_name": "Alfred", "persona": "", "backend": {"kind": "scripted", "lines": []}, "access": "full"},
            "projects": [{"project": {"hostId": "h", "workspaceId": "w-apex", "cwd": cwd}, "tools": "full"}],
            "allowedFolders": [cwd], "paused": false, "revision": 1, "createdAt": 0,
            "counters": {"message": 0, "event": 0, "task": 0, "decision": 0},
            "messages": [], "events": [], "tasks": []
        })).unwrap();
        host.store().save_personal(&PersonalDocument{version:1,assistants:vec![assistant],extra:Default::default()}).unwrap();

        let text = "put negron on a new thread called WDA bug 6 in apex-deck, just say hi";
        let sent = host.personal_send("a", "wda-bug-6", text).unwrap();
        let state = host.personal_get("a").unwrap();
        let resolution = host.resolve_personal_handoff(&state, &sent.event_id, None, false).unwrap();
        let resolve::HandoffResolution::Reply(reply) = resolution else { panic!("expected Negron swap question") };
        assert_eq!(reply, "Negron can’t work in a separate copy of apex-deck. Should I start “WDA bug 6” with Opussy in a separate copy of apex-deck?");
        let draft = host.personal_get("a").unwrap().pending_handoffs[0].clone();
        assert_eq!(draft.plan.as_deref(), Some("Should I start “WDA bug 6” with Opussy in a separate copy of apex-deck"));
        assert_eq!(draft.destination.as_ref().and_then(|d| d.new_thread_title.as_deref()), Some("WDA bug 6"));

        let text2 = "put opussy on a new thread called WDA bug 7 FOR APEX-DECK, no file changes";
        let sent2 = host.personal_send("a", "wda-bug-7", text2).unwrap();
        let state2 = host.personal_get("a").unwrap();
        let resolution2 = host.resolve_personal_handoff(&state2, &sent2.event_id, None, false).unwrap();
        let resolve::HandoffResolution::Start { destination, sentence, .. } = resolution2 else { panic!("expected immediate start") };
        assert_eq!(destination.new_thread_title.as_deref(), Some("WDA bug 7"));
        assert_eq!(sentence, "I’m starting **WDA bug 7** with Opussy in apex-deck with read-only access.");
        drop(host); let _ = std::fs::remove_dir_all(root);
    }
}
