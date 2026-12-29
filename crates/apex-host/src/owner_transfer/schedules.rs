use super::{digest, Plan, Result, INVALID};
use crate::personal::{
    self, DecisionStatus, EventSource, EventState, PersonalAssistant, PersonalEvent, ScheduleStatus,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredScheduleReview")]
pub struct Review {
    pub source_id: String,
    pub daily_at: Option<String>,
    pub every_ms: Option<u64>,
    pub runs: u32,
    pub timezone: String,
    pub version: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "AlfredScheduleBinding")]
pub struct Binding {
    pub attempt: String,
    pub source_id: String,
    pub source_version: String,
    pub destination_id: String,
    pub replacement_version: String,
}

pub(super) fn eligible(a: &PersonalAssistant) -> Vec<Review> {
    let Some(folder) = a.allowed_folders.first() else {
        return vec![];
    };
    a.schedules
        .iter()
        .filter_map(|schedule| {
            let decision = schedule.decision.as_ref()?;
            let operation = personal::OperationSpec {
                tool: crate::personal_worker::COMMAND_TOOL.into(),
                host: a.host_id.clone(),
                cwd: folder.clone(),
                argv: schedule.argv.clone(),
                plan: None,
            };
            if schedule.status != ScheduleStatus::Active
                || schedule.paused
                || decision.kind != personal::DecisionKind::Schedule
                || decision.status != DecisionStatus::Approved
                || decision.params_hash != schedule.params_hash
                || schedule.params_hash != operation.hash()
                || (schedule.daily_at.is_none() == schedule.every_ms.is_none())
            {
                return None;
            }
            Some(Review {
                source_id: schedule.id.clone(),
                daily_at: schedule.daily_at.clone(),
                every_ms: schedule.every_ms,
                runs: schedule.runs,
                timezone: a.timezone.clone(),
                version: digest(schedule).ok()?,
            })
        })
        .collect()
}

pub(super) fn propose(
    a: &mut PersonalAssistant,
    plan: &Plan,
    selection: Review,
    folder: String,
    argv: Vec<String>,
) -> Result<()> {
    let mut history = super::receipts(a)?;
    if !plan.jobs.contains(&selection)
        || a.archived_at.is_some()
        || a.allowed_folders.first() != Some(&folder)
        || history
            .bindings
            .iter()
            .any(|b| b.attempt == plan.attempt && b.source_id == selection.source_id)
    {
        return Err(
            "Review this schedule and grant its destination folder locally before continuing."
                .into(),
        );
    }
    if selection.daily_at.is_some() && a.timezone != selection.timezone {
        return Err(
            "This daily schedule uses a different timezone. Create a new one in chat.".into(),
        );
    }
    personal::valid_argv(&argv)?;
    if argv[0].trim().is_empty() || argv.iter().any(|arg| arg.contains(['\r', '\n'])) {
        return Err("Enter an executable and its arguments, one per line.".into());
    }
    let at = personal::now();
    a.counters.event = super::next(a.counters.event)?;
    let event_id = format!("pe-{}", a.counters.event);
    let request_id = format!("internal:transfer:{}:{}", plan.attempt, selection.source_id);
    if a.events.iter().any(|e| e.request_id == request_id) {
        return Err(INVALID.into());
    }
    a.events.push(PersonalEvent {
        id: event_id.clone(),
        request_id,
        source: EventSource::Internal {
            what: "schedule review".into(),
        },
        received_at: at,
        state: EventState::Done,
        attempts: 0,
        error: None,
        spend_approved: false,
        computer_started: false,
        admin_started: false,
        saved_reply: None,
    });
    crate::personal_worker::propose_replacement_schedule(
        a,
        &event_id,
        argv,
        selection.daily_at.clone(),
        selection.every_ms,
        at,
    )?;
    let schedule = a.schedules.last().ok_or(INVALID)?;
    if schedule.daily_at != selection.daily_at
        || schedule.every_ms != selection.every_ms
        || schedule.next_at.is_some()
        || schedule.runs != 0
        || schedule.status != ScheduleStatus::Proposed
        || !schedule
            .decision
            .as_ref()
            .is_some_and(|d| d.status == DecisionStatus::Open)
    {
        return Err(INVALID.into());
    }
    history.bindings.push(Binding {
        attempt: plan.attempt.clone(),
        source_id: selection.source_id,
        source_version: selection.version,
        destination_id: schedule.id.clone(),
        replacement_version: digest(schedule)?,
    });
    super::save_receipts(a, &history)
}
