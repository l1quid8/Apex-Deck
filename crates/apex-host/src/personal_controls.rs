use super::*;
use crate::{personal_worker::apply_control, Host};

#[derive(schemars::JsonSchema, Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum DecisionSubject {
    Task { task_id: String },
    Schedule { schedule_id: String, every_ms: Option<u64>, daily_at: Option<String>, timezone: String },
}

#[derive(schemars::JsonSchema, Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckedDecision {
    pub expected_host_id: String,
    pub assistant_id: String,
    pub request_id: String,
    pub subject: DecisionSubject,
    pub expected_opened_at: u64,
    pub decision_id: String,
    pub params_hash: String,
    pub approve: bool,
}

#[derive(schemars::JsonSchema, Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckedCancellation {
    pub expected_host_id: String,
    pub assistant_id: String,
    pub request_id: String,
    pub task_id: String,
    pub expected_from_event: String,
    pub expected_updated_at: u64,
}

impl CheckedDecision {
    fn validate(&self, a: &PersonalAssistant) -> Result<(), String> {
        const STALE: &str = "This request was already answered or changed. Review the current task.";
        let decision = match &self.subject {
            DecisionSubject::Task { task_id } => {
                let task = a
                    .tasks
                    .iter()
                    .find(|task| {
                        &task.id == task_id && task.deleted_at.is_none() && task.status == TaskStatus::NeedsYou
                    })
                    .ok_or(STALE)?;
                let op = task.operation.as_ref().ok_or(STALE)?;
                if op.host != task.target_host || op.hash() != self.params_hash {
                    return Err(STALE.into());
                }
                task.decision.as_ref()
            }
            DecisionSubject::Schedule { schedule_id, every_ms, daily_at, timezone } => {
                let schedule = a
                    .schedules
                    .iter()
                    .find(|s| &s.id == schedule_id && s.status == ScheduleStatus::Proposed && !s.paused)
                    .ok_or(STALE)?;
                let op = OperationSpec {
                    tool: crate::personal_worker::COMMAND_TOOL.into(),
                    host: a.host_id.clone(),
                    cwd: a.allowed_folders.first().ok_or(STALE)?.clone(),
                    argv: schedule.argv.clone(),
                    plan: None,
                };
                if &schedule.every_ms != every_ms
                    || &schedule.daily_at != daily_at
                    || &a.timezone != timezone
                    || schedule.params_hash != self.params_hash
                    || op.hash() != self.params_hash
                {
                    return Err(STALE.into());
                }
                schedule.decision.as_ref()
            }
        }
        .ok_or(STALE)?;
        if decision.status != DecisionStatus::Open
            || decision.id != self.decision_id
            || decision.params_hash != self.params_hash
            || decision.opened_at != self.expected_opened_at
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}

impl Host {
    pub(crate) fn personal_decide_checked(&self, input: CheckedDecision) -> Result<Accepted, String> {
        let source = EventSource::Decision {
            decision_id: input.decision_id.clone(),
            params_hash: input.params_hash.clone(),
            approve: input.approve,
        };
        self.checked_control(&input.assistant_id, &input.expected_host_id, &input.request_id, source, |a| {
            input.validate(a)
        })
    }

    pub(crate) fn personal_cancel_checked(&self, input: CheckedCancellation) -> Result<Accepted, String> {
        let source = EventSource::Cancel { task_id: input.task_id.clone() };
        self.checked_control(&input.assistant_id, &input.expected_host_id, &input.request_id, source, |a| {
            if !a.tasks.iter().any(|t| {
                t.id == input.task_id
                    && t.deleted_at.is_none()
                    && !t.status.settled()
                    && t.from_event == input.expected_from_event
                    && t.updated_at == input.expected_updated_at
            }) {
                return Err("The task changed or finished. Check the latest result before cancelling.".into());
            }
            Ok(())
        })
    }

    fn checked_control(
        &self,
        assistant_id: &str,
        expected_host: &str,
        request: &str,
        source: EventSource,
        validate: impl FnOnce(&PersonalAssistant) -> Result<(), String>,
    ) -> Result<Accepted, String> {
        let request = request_id(request)?;
        let (event_id, duplicate, stop) = self.change_assistant(assistant_id, |a| {
            if a.archived_at.is_some() || a.host_id != expected_host || self.local_host_id()? != expected_host {
                return Err(
                    "This task belongs to a different or archived assistant. Reconnect to its original machine.".into(),
                );
            }
            if let Some(existing) = a.events.iter().find(|e| e.request_id == request) {
                if existing.source != source || existing.state != EventState::Done {
                    return Err("This request was used already. Check the current task.".into());
                }
                return Ok((existing.id.clone(), true, vec![]));
            }
            a.check_reserved_request(&request)?;
            validate(a)?;
            if a.events.iter().any(|e| {
                matches!(e.state, EventState::Received | EventState::Processing)
                    && match (&e.source, &source) {
                        (
                            EventSource::Decision { decision_id: a, .. },
                            EventSource::Decision { decision_id: b, .. },
                        ) => a == b,
                        (EventSource::Cancel { task_id: a }, EventSource::Cancel { task_id: b }) => a == b,
                        _ => false,
                    }
            }) {
                return Err("A response is already being applied. Check the current task.".into());
            }
            a.counters.event += 1;
            let event = PersonalEvent {
                id: format!("pe-{}", a.counters.event),
                request_id: request,
                source,
                state: EventState::Processing,
                received_at: now(),
                attempts: 1,
                error: None,
                spend_approved: false,
                computer_started: false,
                admin_started: false,
                saved_reply: None,
            };
            a.events.push(event.clone());
            let stop = apply_control(a, &event);
            let saved = a.events.iter().find(|e| e.id == event.id).ok_or("The task response was not saved.")?;
            if saved.state != EventState::Done {
                return Err(saved.error.clone().unwrap_or_else(|| "The task response failed.".into()));
            }
            a.prune_events();
            Ok((event.id, false, stop))
        })?;
        if !stop.is_empty() {
            let stops = self.personal_stops.lock().unwrap();
            for id in stop {
                if let Some(signal) = stops.get(&format!("{assistant_id}:{id}")) {
                    signal.notify_one();
                }
            }
        }
        let assistant = PersonalAssistantView::from(&self.personal_get(assistant_id)?);
        Ok(Accepted { event_id, duplicate, assistant })
    }
}
