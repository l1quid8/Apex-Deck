use crate::personal::{EventState, MachineLink, PersonalAssistant, PersonalTask, TaskKind, TaskStatus, TaskWait};
use crate::personal_worker::{
    long_work,
    machine::service::{current_availability, Availability},
};
use crate::remote_projects::State;
use std::collections::BTreeMap;

#[derive(schemars::JsonSchema, Clone, Debug, serde::Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeActivity")]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub needs_you: usize,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    Attention,
    Waiting,
    Progress,
}
use Priority::*;
type Status = (Priority, &'static str, &'static str);
const MAX_GROUPS: usize = 3;
const MAX_GROUP_TEXT: usize = 150;

fn project((state, pending): (State, bool)) -> Option<Status> {
    Some(match state {
        State::Failed | State::Cancelled | State::Done => return None,
        State::Waiting if pending => (Waiting, "project cancellation", "pending"),
        _ if pending => (Attention, "project action", "to confirm on the computer"),
        State::Question => (Attention, "project question", "to answer"),
        State::Review => (Attention, "project review", "ready"),
        State::Proposed => (Attention, "project proposal", "to approve on the computer"),
        State::Uncertain => (Attention, "project task", "to check on the computer"),
        State::Paused => (Attention, "project task", "paused"),
        State::Waiting => (Waiting, "project task", "waiting for a computer"),
        State::Queued => (Waiting, "project task", "queued"),
        State::Running => (Progress, "project task", "in progress"),
    })
}

fn waiting_for(machine: &MachineLink, at: u64) -> &'static str {
    match (machine.name.as_str(), current_availability(machine, at)) {
        ("Mac", Some(Availability::Asleep)) => "waiting for a Mac to wake",
        ("PC", Some(Availability::Asleep)) => "waiting for a PC to wake",
        (_, Some(Availability::Asleep)) => "waiting for a computer to wake",
        ("Mac", Some(Availability::Locked)) => "waiting for a Mac to unlock",
        ("PC", Some(Availability::Locked)) => "waiting for a PC to unlock",
        (_, Some(Availability::Locked)) => "waiting for a computer to unlock",
        (_, Some(Availability::Stopped)) => "waiting for computer access to resume",
        ("Mac", _) => "waiting for a Mac",
        ("PC", _) => "waiting for a PC",
        _ => "waiting for a computer",
    }
}

fn goal(a: &PersonalAssistant, task: &PersonalTask, at: u64) -> Option<Status> {
    if task.kind != TaskKind::Goal
        || task.target_host != a.host_id
        || task.parent.is_some()
        || task.deleted_at.is_some()
        || task.status.settled()
        || task.status == TaskStatus::NeedsYou
    {
        return None;
    }
    let steps = long_work::children(a, task)?;
    if steps.iter().any(|s| s.status == TaskStatus::NeedsYou)
        || a.events
            .iter()
            .any(|e| e.state == EventState::Held && long_work::owner(&e.source) == Some(task.id.as_str()))
    {
        return None;
    }
    if steps.iter().any(|s| s.status == TaskStatus::Blocked) {
        return Some((Attention, "task", "blocked"));
    }
    for step in &steps {
        if let (TaskStatus::Waiting, Some(TaskWait::Machine { host_id })) = (step.status, &step.wait) {
            let link = a
                .machines
                .iter()
                .find(|m| &m.host_id == host_id && m.host_id == step.target_host)?;
            return Some((Waiting, "task", waiting_for(link, at)));
        }
    }
    if steps.iter().any(|s| s.status == TaskStatus::Waiting) {
        Some((Waiting, "task", "waiting for the next step"))
    } else if steps.iter().all(|s| s.status.settled()) {
        Some((Progress, "task", "awaiting a final reply"))
    } else {
        Some((Progress, "task", "in progress"))
    }
}

pub(super) fn summary(host: &crate::Host, a: &PersonalAssistant, at: u64, brief_since: Option<u64>) -> Option<Activity> {
    if a.archived_at.is_some()
        || (a.remote_projects.is_empty() && !a.tasks.iter().any(|t| t.kind == TaskKind::Goal))
        || !host.local_host_id().is_ok_and(|id| id == a.host_id)
    {
        return None;
    }
    let projects = a
        .remote_projects
        .summary_statuses(&a.host_id, brief_since.map(|since| (a, since)))
        .filter(|_| !a.privacy.local_only)
        .filter_map(project);
    let mut groups = BTreeMap::new();
    let mut needs_you = 0;
    for status in projects.chain(a.tasks.iter().filter_map(|task| goal(a, task, at))) {
        *groups.entry(status).or_insert(0usize) += 1;
        needs_you += usize::from(status.0 == Attention);
    }
    let mut text = String::new();
    let mut remaining: usize = groups.values().sum();
    for ((_, noun, detail), n) in groups.into_iter().take(MAX_GROUPS) {
        let line = format!("{n} {noun}{} {detail}.", if n == 1 { "" } else { "s" });
        if text.len() + usize::from(!text.is_empty()) + line.len() > MAX_GROUP_TEXT {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&line);
        remaining -= n;
    }
    if remaining > 0 {
        text.push_str(&format!(" {remaining} more."));
    }
    (!text.is_empty()).then_some(Activity { needs_you, text })
}
