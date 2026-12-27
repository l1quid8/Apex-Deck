use super::{
    ControlOutcome, HandoffControlAction, HandoffControlInput, HandoffSlot,
    PendingControlConfirmation, PendingHandoff, PersonalAssistant, PlainReply,
};
use crate::personal::controls::{
    check_chat_turn, competing_non_handoff, record_chat_turn, ChatReplyTarget, CheckedChatReply,
};
use crate::personal::{
    now, Accepted, DecisionStatus, EventSource, EventState, PersonalAssistantView, PersonalMessage,
    ScheduleStatus, TaskStatus,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const STALE: &str = "The worker or conversation changed. Check the latest message before replying.";
const UNCONFIRMED: &str = "I couldn’t confirm that change. I won’t send it again. Check the worker in the original project.";

pub(super) fn finish(a: &mut PersonalAssistant, id: &str, marker: &str, outcome: ControlOutcome) {
    let Some(event) = a.events.iter_mut().find(|e| e.id == id) else {
        return;
    };
    let EventSource::Internal { what } = &mut event.source else {
        return;
    };
    if what.as_str() != marker {
        return;
    }
    let Some(reply) = a.messages.iter_mut().find(|m| {
        m.event_id.as_deref() == Some(id)
            && m.role == "assistant"
            && m.kind == "chat"
            && m.legacy.is_none()
            && m.outside.is_none()
    }) else {
        return;
    };
    let (text, confirmed) = match outcome {
        ControlOutcome::Continued => ("The worker received your answer.", true),
        ControlOutcome::Stopped => ("The worker has stopped.", true),
        ControlOutcome::AlreadySettled => ("That turn had already ended.", true),
        ControlOutcome::Stopping => (
            "A stop was requested. The worker may still be running. Check the original project.",
            false,
        ),
        _ => (UNCONFIRMED, false),
    };
    reply.text = text.to_owned();
    if confirmed {
        what.push_str(":confirmed");
    }
}

fn phrase(text: &str) -> Option<HandoffControlAction> {
    match text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "stop this worker" => Some(HandoffControlAction::Stop),
        "continue this worker" => Some(HandoffControlAction::Continue),
        _ => None,
    }
}

impl PendingControlConfirmation {
    pub(super) fn prompt(&self) -> String {
        let action = if self.action == HandoffControlAction::Stop {
            "stop"
        } else {
            "continue"
        };
        format!("{} To confirm, say “{action} this worker”.", self.label)
    }
}

fn competing(a: &PersonalAssistant) -> bool {
    competing_non_handoff(a)
        || a.tasks.iter().any(|t| {
            t.status == TaskStatus::NeedsYou
                && t.deleted_at.is_none()
                && t.decision
                    .as_ref()
                    .is_some_and(|d| d.status == DecisionStatus::Open)
        })
        || a.schedules.iter().any(|s| {
            !s.paused
                && s.status == ScheduleStatus::Proposed
                && s.decision
                    .as_ref()
                    .is_some_and(|d| d.status == DecisionStatus::Open)
        })
}

fn pending(a: &PersonalAssistant, event: &str) -> Option<PendingControlConfirmation> {
    let confirmations = a.extra.get("handoffControlConfirmations")?.as_array()?;
    let mut matches = confirmations
        .iter()
        .filter(|v| v["eventId"].as_str() == Some(event));
    let pending = serde_json::from_value(matches.next()?.clone()).ok()?;
    matches.next().is_none().then_some(pending)
}

fn presented_draft<'a>(
    a: &'a PersonalAssistant,
    m: &PersonalMessage,
) -> Option<&'a PendingHandoff> {
    let [draft] = a.pending_handoffs.as_slice() else {
        return None;
    };
    let source = draft
        .selection_event_ids
        .last()
        .and_then(|id| id.strip_prefix("reply:"))
        .unwrap_or(&draft.source_event_id);
    if draft.assistant_id != a.id
        || draft.host_id != a.host_id
        || m.role != "assistant"
        || m.kind != "chat"
        || m.legacy.is_some()
        || m.card.is_some()
        || m.at <= a.conversation_from
        || m.event_id.as_deref() != Some(source)
        || pending(a, source).is_some()
        || (m.outside.is_some()
            && draft
                .plan
                .as_deref()
                .is_none_or(|p| p.is_empty() || !m.text.contains(p)))
    {
        return None;
    }
    Some(draft)
}

pub(crate) fn current_handoff_draft(a: &PersonalAssistant) -> Option<&PendingHandoff> {
    verified_handoff_prompt(a, a.messages.last()?)
}

pub(crate) fn verified_handoff_prompt<'a>(
    a: &'a PersonalAssistant,
    message: &PersonalMessage,
) -> Option<&'a PendingHandoff> {
    if a.archived_at.is_some() || competing(a) {
        return None;
    }
    presented_draft(a, message)
}

pub(super) fn answers_alfred(
    a: &PersonalAssistant,
    event: &str,
    text: &str,
    kind: PlainReply,
) -> bool {
    if kind == PlainReply::Continue
        && !matches!(
            text.trim()
                .trim_end_matches(['.', '!'])
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "continue" | "keep going" | "carry on"
        )
    {
        return true;
    }
    a.messages
        .iter()
        .rev()
        .find(|m| m.kind == "chat" && m.event_id.as_deref() != Some(event))
        .is_some_and(|m| {
            m.role == "assistant" && m.task_id.is_none() && m.text.trim_end().ends_with('?')
        })
}

pub(super) fn blocked(
    a: &PersonalAssistant,
    event: &str,
    text: &str,
    kind: PlainReply,
    worker_active: bool,
) -> bool {
    if phrase(text).is_some() {
        return true;
    }
    let confirm = a
        .pending_handoffs
        .iter()
        .any(|d| d.missing == HandoffSlot::Confirm)
        && super::intent::confirms(text);
    if !confirm && (kind == PlainReply::Other || (!worker_active && a.pending_handoffs.is_empty()))
    {
        return false;
    }
    if competing(a)
        || a.pending_handoffs.len() > 1
        || (kind == PlainReply::Stop && a.remote_projects.has_active())
    {
        return true;
    }
    let mut rows = a.messages.iter().rev().filter(|m| m.kind == "chat");
    if rows.next().and_then(|m| m.event_id.as_deref()) != Some(event) {
        return true;
    }
    let previous = rows.next();
    if confirm {
        return previous.and_then(|m| presented_draft(a, m)).is_none();
    }
    if previous
        .and_then(|m| m.event_id.as_deref())
        .and_then(|id| pending(a, id))
        .is_some()
    {
        return true;
    }
    previous.is_some_and(|m| m.outside.is_some() || m.legacy.is_some())
}

impl crate::Host {
    pub(crate) async fn personal_handoff_chat_checked(
        self: &Arc<Self>,
        input: CheckedChatReply,
    ) -> Result<Accepted, String> {
        let ChatReplyTarget::Handoff { event_id: source } = &input.target else {
            return Err(STALE.into());
        };
        let action = phrase(&input.text).ok_or(STALE)?;
        let payload = serde_json::to_vec(&input).map_err(|_| STALE)?;
        let marker = format!("handoff-chat:{:x}", Sha256::digest(payload));
        let (event_id, command) = self.change_assistant(&input.assistant_id, |a| {
            if self.local_host_id()? != input.expected_host_id
                || a.host_id != input.expected_host_id
            {
                return Err(STALE.into());
            }
            let confirmed = format!("{marker}:confirmed");
            let complete = a.events.iter().any(|e| e.request_id == input.request_id.trim()
                && matches!(&e.source, EventSource::Internal { what } if what == &confirmed));
            if let Some(id) = check_chat_turn(
                a,
                &input.request_id,
                if complete { &confirmed } else { &marker },
                &input.text,
                input.expected_after_event,
                input.expected_after_message,
            )? {
                if !complete { return Err(UNCONFIRMED.into()); }
                return Ok((id, None));
            }
            let offer = pending(a, source).ok_or(STALE)?;
            let last = a.messages.last().ok_or(STALE)?;
            if offer.action != action
                || offer.binding.assistant_id != a.id
                || last.event_id.as_ref() != Some(source)
                || last.role != "assistant"
                || last.kind != "chat"
                || last.legacy.is_some()
                || last.card.is_some()
                || last.outside.is_some()
                || last.at <= a.conversation_from
                || last.text != offer.prompt()
                || a.events.last().is_none_or(|e| {
                    &e.id != source
                        || e.state != EventState::Done
                        || !matches!(e.source, EventSource::Human { .. })
                })
                || !a.pending_handoffs.is_empty()
                || competing(a)
            {
                return Err(STALE.into());
            }
            let bound = offer.binding;
            let question = !bound.question_id.is_empty();
            let ack = if action == HandoffControlAction::Stop {
                "I’m checking whether I can stop this worker. Until I confirm, it may still be running."
            } else {
                "I’m checking whether the worker can continue. Until I confirm, it may still be waiting."
            };
            let id = record_chat_turn(a, &input.request_id, marker.clone(), &input.text, ack.to_owned(), now());
            let command = HandoffControlInput {
                assistant_id: a.id.clone(),
                request_id: format!("bound:{id}"),
                task_id: bound.task_id.clone(),
                expected_task_revision: offer.expected_task_revision,
                action,
                question_id: question.then(|| bound.question_id.clone()),
                expected_question_revision: question.then_some(bound.question_revision),
                confirmation: Some(bound),
                destination: None,
            };
            Ok((id, Some(command)))
        })?;
        let duplicate = command.is_none();
        if let Some(command) = command {
            let result = self
                .apply_handoff_control(command, Some((&event_id, &marker)))
                .await;
            if result.is_err() {
                self.change_assistant(&input.assistant_id, |a| {
                    finish(a, &event_id, &marker, ControlOutcome::Failed);
                    Ok(())
                })?;
            }
        }
        let assistant = PersonalAssistantView::from(&self.personal_get(&input.assistant_id)?);
        Ok(Accepted {
            event_id,
            duplicate,
            assistant,
        })
    }
}
