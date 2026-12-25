//! Host-owned references from Alfred's notices to live delegated questions.

use crate::assistant_tasks::AssistantTask;
use crate::personal::now;
use crate::{personal_worker::notify::save_notice, Host};
use serde::{Deserialize, Serialize};

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkerQuestionNotice {
    pub task_id: String,
    pub room_id: String,
    pub host_id: String,
    pub request: String,
    pub run_id: String,
}

impl Host {
    pub(crate) fn record_worker_question(&self, task: &AssistantTask, room: &str, run: &str, request: &str) {
        let Some(lineage) = &task.lineage else { return };
        match self.resolve_task_owner_in(None, task) {
            Ok(crate::personal_remote::DelegatedOwner::Local(local)) => {
                let owner = &lineage.assistant;
                let target = WorkerQuestionNotice {
                    task_id: task.id.clone(),
                    room_id: room.into(),
                    host_id: lineage.project.host_id.clone(),
                    request: request.into(),
                    run_id: run.into(),
                };
                if self.change_assistant(&local.id, |assistant| {
                    if assistant.host_id != owner.host_id || assistant.archived_at.is_some() { return Ok(false); }
                    Ok(save_notice(assistant, "A worker has a question for you.".into(), Some(task.id.clone()), true,
                        format!("worker-question:{}:{run}:{request}", task.id), Some(target), now()))
                }).is_ok_and(|queued| queued) {
                    self.personal_wake.notify_one();
                }
            }
            Ok(crate::personal_remote::DelegatedOwner::Remote(_)) => {
                let _ = self.sync_remote_task_status_to_inbox(task);
            }
            Err(_) => {}
        }
    }

    pub(crate) fn pending_worker_question(&self, host: &str, assistant: &str, target: &WorkerQuestionNotice) -> Option<serde_json::Value> {
        let task = self.assistant_tasks.get(&target.task_id).ok()??;
        let lineage = task.lineage.as_ref()?;
        let attempt = task.attempts.last()?;
        if task.execution_thread_id.as_deref() != Some(&target.room_id) || lineage.project.host_id != target.host_id
            || lineage.assistant.host_id != host || lineage.assistant.assistant_id != assistant
            || attempt.run_id != target.run_id || attempt.finished_at_ms.is_some() {
            return None;
        }
        task.result_data?["pendingQuestions"].as_array()?.iter()
            .find(|question| question["request"].as_str() == Some(&target.request)).cloned()
    }
}
