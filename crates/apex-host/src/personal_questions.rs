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

fn worker_display_name(task: &AssistantTask, worker_id: &str) -> String {
    task.result_data
        .as_ref()
        .and_then(|d| d["workerProfiles"].as_array())
        .and_then(|ps| ps.iter().find(|p| p["id"].as_str() == Some(worker_id)))
        .and_then(|p| p["display_name"].as_str())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(worker_id)
        .to_owned()
}

fn format_remote_question_text(task: &AssistantTask, request: &str) -> (String, String) {
    let pending = task
        .result_data
        .as_ref()
        .and_then(|d| d["pendingQuestions"].as_array())
        .and_then(|arr| arr.iter().find(|q| q["request"].as_str() == Some(request)));
    let worker_id = pending
        .and_then(|q| q["id"].as_str())
        .or_else(|| task.workers.first().map(String::as_str))
        .unwrap_or("The worker");
    let worker = worker_display_name(task, worker_id);
    let mut lines: Vec<String> = Vec::new();
    if let Some(items) = pending.and_then(|q| q["questions"].as_array()) {
        for item in items {
            if let Some(prompt) = item["question"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(prompt.to_owned());
            }
            let choices: Vec<&str> = item["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|opt| opt["label"].as_str().map(str::trim).filter(|s| !s.is_empty()))
                .collect();
            if !choices.is_empty() {
                lines.push(format!("Choices: {}", choices.join(", ")));
            }
        }
    }
    let fallback = format!("{worker} has a question for you in the thread.");
    if lines.is_empty() {
        (fallback.clone(), fallback)
    } else {
        (format!("{worker} has a question:\n{}", lines.join("\n")), fallback)
    }
}

impl Host {
    pub(crate) fn record_worker_question(&self, task: &AssistantTask, room: &str, run: &str, request: &str) {
        let current = self
            .assistant_tasks
            .get(&task.id)
            .ok()
            .flatten()
            .unwrap_or_else(|| task.clone());
        let Some(lineage) = &current.lineage else { return };
        match self.resolve_task_owner_in(None, &current) {
            Ok(crate::personal_remote::DelegatedOwner::Local(local)) => {
                let owner = &lineage.assistant;
                let target = WorkerQuestionNotice {
                    task_id: current.id.clone(),
                    room_id: room.into(),
                    host_id: lineage.project.host_id.clone(),
                    request: request.into(),
                    run_id: run.into(),
                };
                if self.change_assistant(&local.id, |assistant| {
                    if assistant.host_id != owner.host_id || assistant.archived_at.is_some() { return Ok(false); }
                    Ok(save_notice(assistant, "A worker has a question for you.".into(), Some(current.id.clone()), true,
                        format!("worker-question:{}:{run}:{request}", current.id), Some(target), now()))
                }).is_ok_and(|queued| queued) {
                    self.personal_wake.notify_one();
                }
            }
            Ok(crate::personal_remote::DelegatedOwner::Remote(remote)) => {
                if current
                    .result_data
                    .as_ref()
                    .is_some_and(|d| d["deletedAtMs"].is_number() || d["remoteDetached"] == true)
                {
                    return;
                }
                if current.execution_thread_id.as_deref() != Some(room)
                    || current
                        .attempts
                        .last()
                        .is_none_or(|a| a.run_id != run || a.finished_at_ms.is_some())
                {
                    return;
                }
                // Once the job has ended for the assistant, a later try here is this machine's own.
                if remote.inbox_entry.reported_state.is_terminal()
                    && remote.inbox_entry.run_id.as_deref() != Some(run)
                {
                    return;
                }
                let _ = self.sync_remote_task_status_to_inbox(&current);
                let (raw, fallback) = format_remote_question_text(&current, request);
                let worktree_path = current
                    .result_data
                    .as_ref()
                    .and_then(|d| d["worktreePath"].as_str());
                let text = self.sanitize_remote_report_text(
                    &raw,
                    &lineage.project.cwd,
                    worktree_path,
                    &fallback,
                );
                let receipt_id = crate::personal_remote::remote_question_receipt_id(
                    &remote.inbox_entry.job_id,
                    &current.id,
                    run,
                    request,
                );
                if let Err(error) = self.personal_remote_queue_receipt(
                    &remote.inbox_entry.link_id,
                    crate::personal_remote::MachineSyncReport::Question {
                        report_id: receipt_id.clone(),
                        job_id: remote.inbox_entry.job_id.clone(),
                        receipt_id,
                        run_id: Some(run.to_owned()),
                        thread_id: Some(room.to_owned()),
                        request_id: Some(request.to_owned()),
                        accepted_at: remote.inbox_entry.accepted_at,
                        text,
                    },
                ) {
                    // The next inbox pass queues it.
                    eprintln!("Linked machine question: {error}");
                }
            }
            Err(_) => {}
        }
    }

    pub(crate) fn pending_worker_question(&self, host: &str, assistant: &str, target: &WorkerQuestionNotice) -> Option<serde_json::Value> {
        if target.host_id != host {
            let doc = self.store().personal().ok()??;
            let asst = doc
                .assistants
                .iter()
                .find(|a| a.host_id == host && a.id == assistant && a.archived_at.is_none())?;
            let job = asst.remote_jobs.iter().find(|j| {
                j.id == target.task_id
                    && j.host_id == target.host_id
                    && j.state == crate::personal_remote::RemoteJobState::Accepted
                    && j.machine_status == Some(crate::assistant_tasks::TaskStatus::NeedsYou)
                    && j.thread_id.as_deref() == Some(target.room_id.as_str())
                    && j.run_id.as_deref() == Some(target.run_id.as_str())
                    && j.open_question_requests.contains(&target.request)
            })?;
            let machine = crate::personal_remote::remote_machine_name(asst, &job.host_id);
            let place = crate::personal_remote::machine_phrase(&machine);
            return Some(serde_json::json!({
                "remote": true,
                "hostId": job.host_id,
                "machine": machine,
                "machinePhrase": place,
                "roomId": target.room_id,
                "request": target.request,
            }));
        }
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
