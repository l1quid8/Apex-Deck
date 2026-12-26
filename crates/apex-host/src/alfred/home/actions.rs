//! What the assistant did or approved in the last week, from its receipts, its
//! permission audit, its finished tasks and the jobs it handed out.

use std::collections::HashMap;

use super::{short, HomeAction, DAY_MS};
use crate::assistant_tasks::TaskStatus as JobStatus;
use crate::personal::{PersonalAssistant, PersonalTask, TaskKind, TaskStatus};
use crate::personal_admin::{tool_risk, AdminReceipt, AdminToolRisk, UiTarget, UndoPatch};

const MAX_ACTIONS: usize = 100;
const WEEK_MS: u64 = 7 * DAY_MS;

impl crate::Host {
    pub(super) fn home_actions(&self, assistant: &PersonalAssistant, now: u64) -> Vec<HomeAction> {
        let recent = |at: u64| at.saturating_add(WEEK_MS) >= now;
        let mut titles = HashMap::new();
        let mut title = |thread: &str| -> Option<String> {
            titles.entry(thread.to_owned()).or_insert_with(|| self.thread_title(thread).map(|t| short(&t, 60))).clone()
        };
        let mut out = Vec::new();

        let mut receipts: Vec<&AdminReceipt> = assistant.admin_receipts.iter().filter(|r| {
            r.ok && recent(r.at) && !r.tool.starts_with("app.ui.") && tool_risk(&r.tool).is_some_and(|risk| risk != AdminToolRisk::Read)
        }).collect();
        receipts.sort_by(|a, b| b.at.cmp(&a.at));
        receipts.truncate(MAX_ACTIONS);
        for receipt in receipts {
            let undone = receipt.undone_at.is_some();
            let refusal = if undone { None } else { self.admin_undo_refusal(assistant, receipt) };
            let thread = match &receipt.ui_target {
                Some(UiTarget::Thread { thread_id }) => Some(title(thread_id)),
                _ => None,
            };
            let place = match (&thread, &receipt.ui_target) {
                (Some(Some(title)), _) => title.clone(),
                (_, Some(UiTarget::Project { path })) => folder(path),
                _ => "Deck".into(),
            };
            out.push(HomeAction {
                id: receipt.id.clone(),
                text: receipt_text(receipt, thread.flatten(), refusal.is_none()),
                place,
                at: receipt.at,
                undo: (!undone && refusal.is_none()).then(|| receipt.id.clone()),
                undone,
                fixed: refusal,
            });
        }

        let done = |id: String, text: String, place: String, at: u64, fixed: &str| HomeAction {
            id, text, place, at, undo: None, undone: false, fixed: Some(fixed.into()),
        };
        for (index, audit) in assistant.permissions.audit.iter().enumerate() {
            if audit.result != "approved" || !recent(audit.at) {
                continue;
            }
            let (text, place) = match title(&audit.thread) {
                Some(title) => (format!("Approved a request in “{title}”"), title),
                None => ("Approved an agent's request".into(), "Deck".into()),
            };
            out.push(done(format!("approved-{}-{index}", audit.at), text, place, audit.at, "Already ran"));
        }
        for task in assistant.tasks.iter().filter(|t| {
            t.status == TaskStatus::Done && t.kind == TaskKind::Command && t.deleted_at.is_none() && recent(t.updated_at)
                && !assistant.admin_receipts.iter().any(|r| r.task_id.as_deref() == Some(t.id.as_str()))
        }) {
            let Some(operation) = &task.operation else { continue };
            let argv = &operation.argv;
            let thread = argv.first().filter(|_| operation.tool.starts_with("room."));
            let thread_title = thread.and_then(|id| title(if operation.tool == "room.create" { argv.get(1)? } else { id }));
            let workers = thread.zip(argv.get(1)).filter(|_| matches!(operation.tool.as_str(), "room.send" | "room.assign")).map(|(thread, ids)| {
                let ids: Vec<String> = ids.split(',').map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()).collect();
                self.agent_names(thread, &ids).join(", ")
            });
            let Some((text, fixed)) = task_text(task, thread_title.as_deref(), workers.as_deref()) else { continue };
            let place = thread_title.unwrap_or_else(|| if operation.cwd.is_empty() { "Deck".into() } else { folder(&operation.cwd) });
            out.push(done(task.id.clone(), text, place, task.updated_at, fixed));
        }
        for job in self.assistant_tasks.list(None).unwrap_or_default() {
            let ours = job.lineage.as_ref().is_some_and(|l| l.assistant.assistant_id == assistant.id && l.assistant.host_id == assistant.host_id);
            let sent = match job.status {
                JobStatus::Proposed | JobStatus::NeedsClarification => false,
                JobStatus::Cancelled => !job.attempts.is_empty(),
                _ => true,
            };
            if !ours || !sent || !recent(job.created_at_ms) || job.result_data.as_ref().is_some_and(|d| d["deletedAtMs"].is_number()) {
                continue;
            }
            let thread = job.execution_thread_id.clone().or_else(|| job.parent_thread_id.clone());
            let thread_title = thread.as_deref().and_then(&mut title);
            let who = thread.as_deref().filter(|_| !job.workers.is_empty()).map(|t| self.agent_names(t, &job.workers).join(", "));
            let text = format!("Gave {} a job: “{}”", who.as_deref().unwrap_or("an agent"), short(&job.brief, 80));
            out.push(done(job.id.clone(), text, thread_title.unwrap_or_else(|| "Deck".into()), job.created_at_ms, "Already sent"));
        }
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out.truncate(MAX_ACTIONS);
        out
    }
}

fn folder(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// `unchanged` means the thread is still as this action left it, so its
/// current title is the one the action gave it.
fn receipt_text(receipt: &AdminReceipt, title: Option<String>, unchanged: bool) -> String {
    let named = title.map_or_else(|| "a thread".to_owned(), |t| format!("“{t}”"));
    match (receipt.tool.as_str(), &receipt.undo) {
        ("app.thread.create", _) => format!("Started {named}"),
        ("app.thread.rename", _) if unchanged => format!("Renamed a thread to {named}"),
        ("app.thread.rename", _) => "Renamed a thread".into(),
        ("app.thread.archive", Some(UndoPatch::RestoreThreadMeta { archived: true, .. })) => format!("Unarchived {named}"),
        ("app.thread.archive", _) => format!("Archived {named}"),
        ("app.thread.trash", _) => format!("Moved {named} to Trash"),
        ("app.thread.restore", _) => format!("Restored {named}"),
        ("app.thread.delete", _) => "Deleted a thread for good".into(),
        ("app.thread.configure", _) => format!("Changed the options of {named}"),
        ("app.thread.pin", Some(UndoPatch::RestoreThreadPin { applied: false, .. })) => format!("Unpinned {named}"),
        ("app.thread.pin", _) => format!("Pinned {named}"),
        ("app.thread.send", _) => format!("Sent a message in {named}"),
        ("app.thread.stop", _) => format!("Stopped work in {named}"),
        ("app.thread.add_agent", _) => format!("Added an agent to {named}"),
        ("app.thread.remove_agent", _) => format!("Removed an agent from {named}"),
        ("app.agent.create", _) => "Created an agent".into(),
        ("app.agent.update", _) => "Changed an agent".into(),
        ("app.agent.delete", _) => "Deleted an agent".into(),
        ("app.project.add", _) => "Added a project".into(),
        ("app.project.rename", _) => "Renamed a project".into(),
        ("app.project.remove", _) => "Removed a project".into(),
        ("app.project.memory_save", _) => "Saved a project note".into(),
        ("app.project.memory_forget", _) => "Removed a project note".into(),
        ("app.assistant.pause", _) => "Paused or resumed an assistant".into(),
        ("app.assistant.schedule_cancel", _) => "Cancelled a schedule".into(),
        (tool, _) if tool.starts_with("app.settings.") => "Changed Deck's settings".into(),
        _ => short(&receipt.summary, 100),
    }
}

/// `None` for reading and for the assistant's own replies, which aren't actions.
fn task_text(task: &PersonalTask, title: Option<&str>, workers: Option<&str>) -> Option<(String, &'static str)> {
    let operation = task.operation.as_ref()?;
    let named = title.map_or_else(|| "a thread".to_owned(), |t| format!("“{t}”"));
    let who = workers.unwrap_or("an agent");
    let said = |index: usize| operation.argv.get(index).map(|text| short(text, 80)).unwrap_or_default();
    let text = match operation.tool.as_str() {
        "room.send" => return Some((format!("Sent {who} a message in {named}: “{}”", said(2)), "Already sent")),
        "room.assign" => return Some((format!("Gave {who} a job in {named}: “{}”", said(2)), "Already sent")),
        "room.resume" => format!("Resumed work in {named}"),
        "room.stop" => format!("Stopped work in {named}"),
        "room.create" => format!("Started a thread “{}”", said(2)),
        "room.rename" => format!("Renamed a thread to “{}”", said(1)),
        "room.archive" => format!("Archived {named}"),
        "room.trash" => format!("Moved {named} to Trash"),
        "room.restore" => format!("Restored {named}"),
        "room.delete" => "Deleted a thread for good".into(),
        "room.deleteMany" => "Deleted threads for good".into(),
        "room.addParticipant" => format!("Added an agent to {named}"),
        "room.removeParticipant" => format!("Removed an agent from {named}"),
        "room.editFile" => format!("Edited a file in {named}"),
        "host.command" => format!("Ran “{}”", short(&operation.argv.join(" "), 80)),
        "browser.open" => "Opened a page in the browser".into(),
        // Approvals come from the audit; the rest only read or only reply.
        "room.read" | "room.status" | "room.search" | "room.readFile" | "room.approve" | "github.get"
        | "gmail.search" | "gmail.read" | "drive.search" | "drive.read" => return None,
        tool if tool.starts_with("model.") || tool.starts_with("room.delegate") || tool == "computer.reply" => return None,
        _ => format!("Finished “{}”", short(&task.goal, 80)),
    };
    Some((text, "Already ran"))
}
