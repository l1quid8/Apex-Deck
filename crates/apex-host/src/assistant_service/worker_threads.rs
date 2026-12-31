use super::*;
use crate::{
    assistant_tasks::settled_read_only_review,
    personal_handoff::thread_actions::ThreadAction,
    personal_worker::rooms::{ADD, REMOVE, RESTORE, TRASH},
};

const THREAD_CHANGED: &str = "That thread or its permissions changed. Ask me again to review it.";

const WRONG_RUN: &str = "That agent is no longer working on this reply.";
const LINKED: &str = "This linked project uses the agent approved on the original computer. Choose another agent in a regular thread.";
const ORIGINAL: &str = "An original agent can leave a new thread once its job is finished or cancelled and no requests remain.";
const LEFT: &str = "A selected agent has left this thread. Choose an agent who’s still here.";

pub(crate) struct ThreadRecipients {
    pub(crate) selected: Vec<crate::assistant_tasks::AttemptRecipient>,
    pub(crate) teammates: Vec<ParticipantConfig>,
}

impl AssistantTask {
    pub(crate) fn can_remove_original_worker(&self) -> bool {
        self.allows_retired_workers()
            && (reopen_offer(self).is_some()
                || (settled_read_only_review(self) && archived_refusal(self).is_none()))
            && crate::assistant_tasks::can_remove(self, false)
            && require_no_open_wait(self, false).is_ok()
    }

    pub(crate) fn allows_retired_workers(&self) -> bool {
        self.legacy.is_none()
            && !self.linked_project_request()
            && self
                .destination
                .as_ref()
                .is_some_and(|d| d.new_thread && d.thread_id.is_none())
            && self.execution_thread_id.is_some()
            && self
                .announcement_gate
                .as_ref()
                .is_none_or(|gate| gate.released_at_ms.is_some())
            && self.attempts.iter().any(|a| a.finished_at_ms.is_some())
            && (self.lineage.is_none()
                || self
                    .result_data
                    .as_ref()
                    .and_then(|data| data["workerProfiles"].as_array())
                    .is_some_and(|profiles| {
                        self.workers.iter().all(|id| {
                            profiles
                                .iter()
                                .filter(|p| p["id"].as_str() == Some(id.as_str()))
                                .count()
                                == 1
                        })
                    }))
    }

    pub(crate) fn linked_project_request(&self) -> bool {
        self.result_data
            .as_ref()
            .and_then(|data| data["delegationContext"].as_array())
            .is_some_and(|items| items.iter().any(|item| item["source"] == "projectRequest"))
    }
}

impl Host {
    pub(crate) fn execution_task(&self, thread: &str) -> Result<Option<AssistantTask>, String> {
        let Some(entry) = self
            .assistant_tasks
            .execution(thread)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let task = self
            .assistant_tasks
            .get(&entry.task_id)
            .map_err(|e| e.to_string())?
            .ok_or(TASK_CHANGED)?;
        if !entry.matches_task(&task, thread) {
            return Err(TASK_CHANGED.into());
        }
        Ok(Some(task))
    }

    fn approved_thread_target(
        &self,
        action: &ThreadAction,
    ) -> Result<Option<ParticipantConfig>, String> {
        let doc = self.store().personal()?.ok_or(THREAD_CHANGED)?;
        if crate::owner_transfer::reserved(&doc)?.contains(&action.assistant_id) {
            return Err(THREAD_CHANGED.into());
        }
        let assistant = doc
            .assistants
            .iter()
            .find(|a| a.id == action.assistant_id)
            .ok_or(THREAD_CHANGED)?;
        let (current, profile) = self
            .resolve_thread_action(assistant, &action.tool, &action.argv)?
            .ok_or(THREAD_CHANGED)?;
        if current != *action {
            return Err(THREAD_CHANGED.into());
        }
        Ok(profile)
    }

    pub(crate) async fn confirm_thread_action(
        self: &Arc<Self>,
        action: &ThreadAction,
    ) -> Result<(), String> {
        let profile = self.approved_thread_target(action)?;
        let id = action.thread_id().to_owned();
        match action.tool.as_str() {
            ADD | REMOVE => {
                let agent = action.agent_id().ok_or(THREAD_CHANGED)?;
                if self.handle(&id).is_err() {
                    self.open_saved_room(&id)?;
                }
                let check = || {
                    let guard = crate::personal::authority_guard(self.store().folder());
                    if self.approved_thread_target(action)? != profile {
                        return Err(THREAD_CHANGED.to_owned());
                    }
                    if action.tool == REMOVE {
                        let handle = self.handle(action.thread_id())?;
                        let saved = handle.checkpoint.lock().unwrap();
                        if saved.snapshot.agent_copies.iter().any(|(copy, original)| {
                            copy.as_str() == agent || original.as_str() == agent
                        }) {
                            return Err(
                                "Open the thread to manage this agent and its copies.".into()
                            );
                        }
                    }
                    Ok(Some(guard))
                };
                if action.tool == ADD {
                    let member = profile
                        .clone()
                        .filter(|p| p.id.as_str() == agent)
                        .ok_or(THREAD_CHANGED)?;
                    self.room_add_participant_from(id, member, true, &check)
                        .await
                } else {
                    self.room_remove_participant_from(id, ParticipantId::new(agent), true, &check)
                        .await
                }
            }
            TRASH | RESTORE => {
                let _authority = crate::personal::authority_guard(self.store().folder());
                self.room_set_trashed_checked(
                    id,
                    action.tool == TRASH,
                    Some(action.metadata_revision),
                    None,
                    Some(&|| self.approved_thread_target(action).map(drop)),
                )
                .map(drop)
            }
            _ => Err(THREAD_CHANGED.into()),
        }
    }

    pub(crate) fn execution_change(
        &self,
        thread: &str,
    ) -> Result<Option<tokio::sync::MutexGuard<'_, ()>>, String> {
        if self
            .assistant_tasks
            .execution(thread)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Ok(None);
        }
        self.assistant_apply
            .try_lock()
            .map(Some)
            .map_err(|_| "A job is starting or saving. Try again in a moment.".into())
    }

    pub(crate) fn check_execution_trash(&self, thread: &str) -> Result<(), String> {
        let Some(task) = self.execution_task(thread)? else {
            return Ok(());
        };
        let terminal = matches!(
            task.status,
            TaskStatus::Done | TaskStatus::Cancelled | TaskStatus::Failed | TaskStatus::Interrupted
        ) && task.attempts.iter().all(|attempt| attempt.finished_at_ms.is_some())
            && !has_pending_integration(&task);
        if !terminal && !settled_read_only_review(&task) {
            return Err("Finish or cancel this job before moving its thread to Trash.".into());
        }
        self.require_settled_execution(thread, &task)
    }

    pub(crate) fn require_idle_review(&self, task: &AssistantTask) -> Result<(), String> {
        if task.status != TaskStatus::ReadyForReview || task.mode != TaskMode::ReadOnly {
            return Ok(());
        }
        if let Some(thread) = task.execution_thread_id.as_deref() {
            self.require_settled_execution(thread, task)?;
            if self.handle(thread).is_ok_and(|h| h.runtime.busy() || h.has_pending_human_waits()) {
                return Err("Stop work and resolve outstanding requests before removing this job.".into());
            }
        }
        Ok(())
    }

    fn require_settled_execution(&self, thread: &str, task: &AssistantTask) -> Result<(), String> {
        if self.is_archiving(thread)
            || self
                .assistant_starting
                .lock()
                .unwrap()
                .iter()
                .any(|(id, _)| id == thread)
        {
            return Err("Wait for the current job to finish starting or archiving.".into());
        }
        self.require_task_operation_stopped(&task.id)?;
        if self.checkout_owners().contains(&task.id)
            || task
                .result_data
                .as_ref()
                .is_some_and(|data| data["leaseHeld"] == true)
        {
            return Err("This job still has the project reserved. Cancel or archive the job on your computer first.".into());
        }
        Ok(())
    }

    fn verify_worker_room(&self, task: &AssistantTask) -> Result<(), String> {
        let thread = task.execution_thread_id.as_deref().ok_or(TASK_CHANGED)?;
        let cwd = self.handle(thread)?.checkpoint.lock().unwrap().cwd.clone();
        if self
            .assistant_tasks
            .for_execution_room(thread, cwd.as_deref(), |actual| actual.id == task.id)
            != Some(true)
            || crate::assistant_tasks::is_deleted(task)
        {
            return Err("The worker thread is no longer available for this job.".into());
        }
        Ok(())
    }

    fn check_teammate(
        &self,
        task: &AssistantTask,
        profile: &ParticipantConfig,
    ) -> Result<(), String> {
        if task.linked_project_request() {
            return Err(LINKED.into());
        }
        self.verify_worker_room(task)?;
        verify_task_workers(std::slice::from_ref(profile))?;
        match task.mode {
            TaskMode::ReadOnly => {
                if profile.access != apex_core::Access::Read {
                    return Err("Choose read-only access for this agent.".into());
                }
                verify_read_only_workers(task.mode, std::slice::from_ref(profile))?;
            }
            TaskMode::Isolated if !crate::assistant_isolation::isolated_capable(profile) => {
                return Err("Choose a Claude Code agent for this isolated worktree.".into());
            }
            _ => {}
        }
        if let Some(lineage) = &task.lineage {
            self.validate_delegated_worker_profiles(lineage, std::slice::from_ref(profile))?;
        }
        Ok(())
    }

    pub(crate) fn check_execution_roster(
        &self,
        thread: &str,
        direct: bool,
        participant: &ParticipantId,
        addition: Option<&ParticipantConfig>,
    ) -> Result<(), String> {
        let Some(task) = self.execution_task(thread)? else {
            return Ok(());
        };
        if !direct {
            return Err("Open this worker thread to change its agents yourself.".into());
        }
        self.refuse_archived_task_thread(thread)?;
        if task.workers.iter().any(|id| id == participant.as_str()) {
            if addition.is_some() {
                return Err(
                    "An original agent can’t be added back to this job. Choose a different agent."
                        .into(),
                );
            }
            let handle = self.handle(thread)?;
            if !task.can_remove_original_worker()
                || handle.runtime.busy()
                || handle.has_pending_human_waits()
            {
                return Err(ORIGINAL.into());
            }
            self.verify_worker_room(&task)?;
            self.require_current_assignment(&task)?;
            self.require_settled_execution(thread, &task)?;
            let saved = handle.checkpoint.lock().unwrap();
            if !saved
                .snapshot
                .participants
                .iter()
                .any(|p| p.id == *participant)
            {
                return Err(LEFT.into());
            }
            if saved
                .snapshot
                .agent_copies
                .values()
                .any(|id| id == participant)
            {
                return Err("Remove this agent’s copies first.".into());
            }
            return Ok(());
        }
        if task.status == TaskStatus::Applying || has_pending_integration(&task) {
            return Err("Wait for the project changes to finish before changing agents.".into());
        }
        if let Some(profile) = addition {
            self.require_current_assignment(&task)?;
            self.check_teammate(&task, profile)?;
        }
        Ok(())
    }

    pub(super) fn thread_recipients(
        &self,
        task: &AssistantTask,
        thread: &str,
        targets: &[ParticipantId],
        direct: bool,
    ) -> Result<ThreadRecipients, String> {
        let mut selected = Vec::with_capacity(targets.len());
        let mut teammates = Vec::new();
        {
            let handle = self.handle(thread)?;
            let saved = handle.checkpoint.lock().unwrap();
            for target in targets {
                let original = task.workers.iter().any(|id| id == target.as_str());
                if !original && !direct {
                    return Err(UNSELECTED.into());
                }
                let profile = saved
                    .snapshot
                    .participants
                    .iter()
                    .find(|p| p.id == *target)
                    .ok_or(if original { LEFT } else { UNSELECTED })?;
                task.check_worker_access(profile)?;
                selected.push(profile.into());
                if !original {
                    teammates.push(profile.clone());
                }
            }
        }
        for profile in &teammates {
            self.check_teammate(task, profile)?;
        }
        Ok(ThreadRecipients { selected, teammates })
    }

    pub(crate) fn stop_worker_in_attempt(
        &self,
        thread: &str,
        task_id: &str,
        run_id: &str,
        worker: &str,
    ) -> Result<(), String> {
        self.stop_execution_agent(thread, &ParticipantId::new(worker), Some((task_id, run_id)))?
            .then_some(())
            .ok_or_else(|| WRONG_RUN.into())
    }

    pub(crate) fn stop_execution_agent(
        &self,
        thread: &str,
        worker: &ParticipantId,
        expected: Option<(&str, &str)>,
    ) -> Result<bool, String> {
        let Some(task) = self.execution_task(thread)? else {
            return Ok(false);
        };
        let handle = self.handle(thread)?;
        if expected.is_some() && !handle.participant_active(worker.as_str()) {
            return Err(WRONG_RUN.into());
        }
        let bound = handle.task_run_id.lock().unwrap();
        let run = self.assistant_runs.lock().unwrap().get(&task.id).cloned();
        if let Some((task_id, run_id)) = expected {
            if task_id != task.id
                || bound.as_deref() != Some(run_id)
                || task
                    .attempts
                    .last()
                    .is_none_or(|a| a.run_id != run_id || a.finished_at_ms.is_some())
            {
                return Err(WRONG_RUN.into());
            }
        }
        if let Some(run) = &run {
            if run.recipients.contains(worker) && handle.runtime.participant_slot_busy(worker) {
                if run.recipients.len() == 1 {
                    run.cancel();
                }
                self.stop_turns(thread, Some(worker));
                return Ok(true);
            }
        }
        if expected.is_none() {
            let starting = self.assistant_starting.lock().unwrap();
            let mut stopped = false;
            for (_, pending) in starting.iter().filter(|(id, _)| id == thread) {
                if pending.recipients.as_slice() == std::slice::from_ref(worker) {
                    pending.cancel();
                    stopped = true;
                }
            }
            if stopped {
                return Ok(true);
            }
        }
        Err(WRONG_RUN.into())
    }
}

impl AssistantRun {
    pub(crate) fn cancel(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.stop_tx.send_replace(true);
    }
}

const UNSELECTED: &str = "A continuation can only target workers selected for this task.";
