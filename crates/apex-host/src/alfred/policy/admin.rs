//! Deck admin tools (`app.*`) on the list: what they touch, and the card that
//! holds one until the user says yes.

use std::sync::Arc;

use serde_json::Value;

use super::{reason, Ask, EVERY};
use crate::personal::{now, DecisionKind, DecisionStatus, OpPhase, OperationSpec, PendingDecision, PersonalTask, TaskKind, TaskStatus, ToolClass};
use crate::personal_admin::{ask_admin, may_request_admin, tool_risk, AdminToolCall, AdminToolRisk};

pub(super) fn touched(tool: &str) -> Vec<Ask> {
    use Ask::*;
    match tool {
        "app.agent.list" | "app.thread.list" | "app.thread.read" | "app.project.list" | "app.project.memory_list"
        | "app.assistant.list" | "app.assistant.schedule_list" | "app.settings.get"
        | "app.ui.focus_thread" | "app.ui.open_project" | "app.ui.open_settings" => vec![],
        "app.agent.create" | "app.agent.update" | "app.project.add" | "app.project.rename" | "app.project.remove"
        | "app.project.memory_save" | "app.settings.update" | "app.settings.code_mode"
        | "app.settings.reply_suggestions" => vec![Deck],
        "app.assistant.pause" | "app.assistant.schedule_cancel" => vec![Deck, Work],
        "app.agent.delete" | "app.project.memory_forget" => vec![Delete, Deck],
        "app.thread.create" | "app.thread.send" | "app.thread.stop" | "app.thread.add_agent" | "app.thread.remove_agent" => vec![Work],
        "app.thread.configure" => vec![Deck, Tidy],
        "app.thread.pin" | "app.thread.rename" | "app.thread.archive" | "app.thread.restore" | "app.thread.trash" => vec![Tidy],
        "app.thread.delete" => vec![Delete],
        _ => EVERY.to_vec(),
    }
}

/// "agent delete (id coder)", for the card and the history.
fn words(tool: &str, args: &str) -> String {
    let action = tool.trim_start_matches("app.").replace(['.', '_'], " ");
    let args: Value = serde_json::from_str(args).unwrap_or_default();
    let details: Vec<String> = args.as_object().into_iter().flatten()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| format!("{key} {}", value.as_str().map_or_else(|| value.to_string(), str::to_owned).chars().take(120).collect::<String>()))
        .collect();
    if details.is_empty() { action } else { format!("{action} ({})", details.join(", ")) }
}

impl AdminToolCall {
    /// Check this both when presenting a card and at the point of execution.
    pub(crate) fn approval_reason(&self, assistant: &crate::personal::PersonalAssistant) -> Option<String> {
        if let Some(ask) = super::admin_asks_first(assistant, &self.tool) {
            return Some(reason(ask));
        }
        (ask_admin(assistant) && tool_risk(&self.tool) != Some(AdminToolRisk::Read))
            .then(|| "Access is set to Ask first.".into())
    }
}

impl crate::Host {
    /// Turn a held admin call into an approval card. Returns what to say, or
    /// `None` when the current access and exceptions permit it.
    pub(crate) fn hold_admin_call(&self, owner: &str, event_id: &str, call: &AdminToolCall) -> Result<Option<String>, String> {
        let args = serde_json::to_string(&call.args).map_err(|e| e.to_string())?;
        self.change_assistant(owner, |a| {
            let risk = tool_risk(&call.tool).ok_or("Unknown admin tool")?;
            if !may_request_admin(a, risk) || a.paused || a.archived_at.is_some() {
                return Err("This action is no longer available.".into());
            }
            let Some(why) = call.approval_reason(a) else { return Ok(None) };
            let at = now();
            let operation = OperationSpec { tool: call.tool.clone(), host: a.host_id.clone(), cwd: String::new(), argv: vec![args.clone()], plan: None };
            let what = words(&call.tool, &args);
            let prompt = format!("Allow this: {what}? {why}");
            let task_id = a.next_task_id();
            let decision = PendingDecision {
                id: a.next_decision_id(), kind: DecisionKind::Approve, params_hash: operation.hash(), prompt: prompt.clone(),
                status: DecisionStatus::Open, opened_at: at, decided_at: None, decided_by_event: None,
            };
            a.tasks.push(PersonalTask {
                responsibility_id: None, deleted_at: None, id: task_id.clone(), goal: what, completion_criteria: vec![], target_host: a.host_id.clone(),
                status: TaskStatus::NeedsYou, class: ToolClass::Write, operation: Some(operation), decision: Some(decision), receipts: vec![],
                from_event: event_id.to_owned(), max_attempts: 1, created_at: at, updated_at: at, last_update: Some("Waiting for your approval.".into()),
                kind: TaskKind::Command, wait: None, runs_done: 0, parent: None, schedule_id: None, assignment: None,
            });
            a.post("system", "approval", format!("Approval needed: {prompt}"), Some(task_id), Some(event_id.to_owned()), at);
            Ok(Some(format!("That needs your OK first. {why}")))
        })
    }

    /// Run an admin call the user approved, once, and say how it went.
    pub(crate) async fn run_held_admin(self: &Arc<Self>, owner: &str, task_id: &str, op_id: &str, operation: &OperationSpec) -> Result<(), String> {
        let assistant = self.personal_get(owner)?;
        let args = operation.argv.first().map(String::as_str).unwrap_or_default();
        let event = assistant.tasks.iter().find(|task| task.id == task_id).map(|task| task.from_event.clone());
        let outcome = match serde_json::from_str(args) {
            Ok(args) => self.execute_admin_call(owner, event, AdminToolCall { tool: operation.tool.clone(), args }, Some((task_id, op_id))).await
                .and_then(|result| if result.ok { Ok(result.receipt.summary) } else { Err(result.receipt.summary) }),
            Err(error) => Err(error.to_string()),
        };
        self.change_assistant(owner, |a| {
            let at = now();
            let Some(task) = a.task_mut(task_id).filter(|task| task.status == TaskStatus::Running) else { return Ok(()) };
            let Some(receipt) = task.receipts.iter_mut().find(|r| r.op_id == op_id && r.phase == OpPhase::Attempted) else { return Ok(()) };
            receipt.finished_at = Some(at);
            receipt.phase = if outcome.is_ok() { OpPhase::Verified } else { OpPhase::Failed };
            receipt.note = outcome.as_ref().err().cloned();
            task.status = if outcome.is_ok() { TaskStatus::Done } else { TaskStatus::Failed };
            task.last_update = Some(if outcome.is_ok() { "Done.".into() } else { "Failed.".into() });
            task.updated_at = at;
            let line = match &outcome { Ok(summary) => format!("Done: {summary}."), Err(error) => format!("That didn't work: {error}") };
            a.post("system", "update", line, Some(task_id.to_owned()), None, at);
            Ok(())
        })
    }
}
