use super::*;
use crate::{personal_worker::apply_control, Host};

#[path = "personal_chat_reply.rs"]
mod chat_reply;
pub use chat_reply::{ChatDecision, ChatPrompt, ChatReplyTarget, CheckedChatReply};
pub(super) use chat_reply::chat_actions;
pub(crate) use chat_reply::has_work;
pub(crate) use chat_reply::{competing_non_handoff, unbound_clarification, worker_reply};
pub(crate) use chat_reply::draft::{self, checked_draft_confirmation};

pub(crate) fn post_clarification(a: &mut PersonalAssistant, words: &str, event_id: &str, at: u64) {
    let before = a.pending_handoffs.len();
    a.pending_handoffs.retain(|draft| draft.missing != crate::personal_handoff::HandoffSlot::Confirm);
    let text = if a.pending_handoffs.len() < before {
        format!("{words} I set aside the earlier handoff. It didn’t start.")
    } else {
        words.to_owned()
    };
    a.post("assistant", "chat", text, None, Some(event_id.to_owned()), at);
}

pub(crate) fn check_chat_turn(
    a: &PersonalAssistant,
    request: &str,
    marker: &str,
    text: &str,
    expected_after_event: u64,
    expected_after_message: u64,
) -> Result<Option<String>, String> {
    let request = request_id(request)?;
    message_text(text)?;
    if a.archived_at.is_some() || crate::personal_worker::reply_details::is_voice_request(&request) {
        return Err("Reply by typing in the current conversation.".into());
    }
    if let Some(event) = a.events.iter().find(|e| e.request_id == request) {
        return match &event.source {
            EventSource::Internal { what } if what == marker && event.state == EventState::Done => Ok(Some(event.id.clone())),
            _ => Err("That reply ID has already been used. Check the latest messages.".into()),
        };
    }
    a.check_reserved_request(&request)?;
    if a.counters.event != expected_after_event || a.counters.message != expected_after_message {
        return Err("The conversation changed. Read the latest messages before replying.".into());
    }
    Ok(None)
}

pub(crate) fn record_chat_turn(
    a: &mut PersonalAssistant,
    request: &str,
    marker: String,
    text: &str,
    reply: String,
    at: u64,
) -> String {
    a.pending_handoffs.retain(|draft| draft.missing != crate::personal_handoff::HandoffSlot::Confirm);
    record_exchange(a, request, marker, text, reply, at)
}

/// The brief as a checked turn. `reply` follows it, so it stays the latest message
/// and "stop" still means the work it names.
pub(crate) fn record_brief_turn(
    a: &mut PersonalAssistant,
    request: &str,
    marker: String,
    text: &str,
    brief: crate::alfred::home::Asked,
    reply: Option<String>,
    at: u64,
) -> String {
    a.pending_handoffs.retain(|draft| draft.missing != crate::personal_handoff::HandoffSlot::Confirm);
    let id = record_chat_receipt(a, request, marker, at);
    a.post("human", "chat", text.trim().to_owned(), None, Some(id.clone()), at);
    brief.post(a, &id, at);
    if let Some(reply) = reply {
        a.post("assistant", "chat", reply, None, Some(id.clone()), at);
    }
    a.prune_events();
    id
}

fn record_exchange(a: &mut PersonalAssistant, request: &str, marker: String, text: &str, reply: String, at: u64) -> String {
    let id = record_chat_receipt(a, request, marker, at);
    a.post("human", "chat", text.trim().to_owned(), None, Some(id.clone()), at);
    a.post("assistant", "chat", reply, None, Some(id.clone()), at);
    a.prune_events();
    id
}

fn record_chat_receipt(a: &mut PersonalAssistant, request: &str, marker: String, at: u64) -> String {
    a.counters.event += 1;
    let id = format!("pe-{}", a.counters.event);
    a.events.push(PersonalEvent {
        id: id.clone(),
        request_id: request.trim().to_owned(),
        source: EventSource::Internal { what: marker },
        state: EventState::Done,
        received_at: at,
        attempts: 1,
        error: None,
        spend_approved: false,
        computer_started: false,
        admin_started: false,
        saved_reply: None,
    });
    id
}

#[derive(schemars::JsonSchema, Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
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

impl DecisionSubject {
    fn validate(&self, a: &PersonalAssistant, opened_at: u64, decision_id: &str, params_hash: &str) -> Result<(), String> {
        const STALE: &str = "This request was already answered or changed. Review the current task.";
        let decision = match self {
            DecisionSubject::Task { task_id } => {
                let task = a
                    .tasks
                    .iter()
                    .find(|task| {
                        &task.id == task_id && task.deleted_at.is_none() && task.status == TaskStatus::NeedsYou
                    })
                    .ok_or(STALE)?;
                let op = task.operation.as_ref().ok_or(STALE)?;
                if op.host != task.target_host || op.hash() != params_hash {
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
                    || schedule.params_hash != params_hash
                    || op.hash() != params_hash
                {
                    return Err(STALE.into());
                }
                schedule.decision.as_ref()
            }
        }
        .ok_or(STALE)?;
        if decision.status != DecisionStatus::Open
            || decision.id != decision_id
            || decision.params_hash != params_hash
            || decision.opened_at != opened_at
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
            input.subject.validate(a, input.expected_opened_at, &input.decision_id, &input.params_hash)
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
        self.notify_stopped(assistant_id, stop);
        let assistant = PersonalAssistantView::from(&self.personal_get(assistant_id)?);
        Ok(Accepted { event_id, duplicate, assistant })
    }

    fn notify_stopped(&self, assistant_id: &str, stop: Vec<String>) {
        if !stop.is_empty() {
            let stops = self.personal_stops.lock().unwrap();
            for id in stop {
                if let Some(signal) = stops.get(&format!("{assistant_id}:{id}")) {
                    signal.notify_one();
                }
            }
        }
    }
}
