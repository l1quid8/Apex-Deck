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

use super::thread_actions::{removal_subject, ThreadAction, REMOVE_WORK};
use crate::personal_worker::rooms;
use serde::{Deserialize, Serialize};

const THREAD_OFFER: &str = "threadActionConfirmation";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadOffer {
    event_id: String,
    label: String,
    binding: ThreadAction,
}

impl ThreadOffer {
    fn description(action: &ThreadAction, done: bool) -> Result<String, String> {
        let place = format!("“{}” in {}", action.title, action.project_name);
        let agent = || {
            action
                .agent_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or(STALE)
        };
        Ok(match (action.tool.as_str(), done) {
            (rooms::ADD, false) => {
                let scope = match action.agent_access.ok_or(STALE)? {
                    apex_core::Access::Read => "read-only access",
                    apex_core::Access::Ask => "approval required for changes",
                    apex_core::Access::Edits => "permission to edit files",
                    apex_core::Access::Full => "permission to edit files and run commands",
                };
                format!("Add {} to {place} with {scope}?", agent()?)
            }
            (rooms::REMOVE, false) if action.removes_original => {
                let name = agent()?;
                format!("Remove {name} from {place}? Messages stay here. You can’t add {name} back to this thread.")
            }
            (rooms::REMOVE, false) => format!("Remove {} from {place}?", agent()?),
            (rooms::TRASH, false) => {
                format!("Move {place} to Trash? Your files will stay where they are.")
            }
            (rooms::RESTORE, false) => format!("Restore {place} from Trash?"),
            (REMOVE_WORK, false) => format!("Remove the request for {place} from Alfred? Your original message, thread and files will stay. You can restore it from that message."),
            (REMOVE_WORK, true) => format!("I removed the request for {place} from Alfred. You can restore it from your original message."),
            (rooms::ADD, true) => format!("I added {} to {place}.", agent()?),
            (rooms::REMOVE, true) => format!("I removed {} from {place}.", agent()?),
            (rooms::TRASH, true) => {
                format!("I moved {place} to Trash. Your files are still there.")
            }
            (rooms::RESTORE, true) => format!("I restored {place}."),
            _ => return Err(STALE.into()),
        })
    }

    fn present(a: &mut PersonalAssistant, event_id: &str, binding: ThreadAction) -> Result<String, String> {
        if a.archived_at.is_some()
            || a.paused
            || binding.assistant_id != a.id
            || binding.host_id != a.host_id
            || a.events.last().is_none_or(|e| {
                e.id != event_id
                    || e.state != EventState::Processing
                    || !matches!(e.source, EventSource::Human { .. })
            })
            || a.messages.last().is_none_or(|m| {
                m.role != "human"
                    || m.kind != "chat"
                    || m.event_id.as_deref() != Some(event_id)
                    || m.at <= a.conversation_from
                    || m.outside.is_some()
                    || m.legacy.is_some()
                    || m.card.is_some()
            })
            || competing(a)
            || !a.pending_handoffs.is_empty()
        {
            return Ok("I’ve left the thread alone. Let’s settle the earlier question first.".into());
        }
        let label = Self::description(&binding, false)?;
        let pending = Self { event_id: event_id.to_owned(), label: label.clone(), binding };
        a.extra.insert(THREAD_OFFER.to_owned(), serde_json::to_value(pending).map_err(|e| e.to_string())?);
        Ok(label)
    }
}

impl crate::Host {
    pub(super) fn offer_remove_from_alfred(
        &self,
        assistant: &PersonalAssistant,
        event: &crate::personal::PersonalEvent,
        text: &str,
    ) -> Result<bool, String> {
        if removal_subject(text).is_none() {
            return Ok(false);
        }
        self.change_assistant(&assistant.id, |a| {
            let Some(index) = a.events.iter().position(|e| e.id == event.id && e.state == EventState::Processing
                && matches!(&e.source, EventSource::Human {text: saved, ..} if saved == text))
            else { return Ok(true) };
            let reply = match self.resolve_alfred_removal(a, &event.id, None) {
                Ok(action) => ThreadOffer::present(a, &event.id, action)?,
                Err(reason) => reason,
            };
            a.events[index].state = EventState::Done;
            a.post("assistant", "chat", reply, None, Some(event.id.clone()), now());
            Ok(true)
        })
    }

    pub(super) fn offer_thread_action(
        &self,
        assistant_id: &str,
        event_id: &str,
        tool: &str,
        argv: &[String],
    ) -> Result<Option<String>, String> {
        if tool == REMOVE_WORK {
            let [thread] = argv else { return Ok(Some("Which finished request do you mean?".into())) };
            return self.change_assistant(assistant_id, |a| {
                match self.resolve_alfred_removal(a, event_id, Some(thread)) {
                    Ok(binding) => ThreadOffer::present(a, event_id, binding).map(Some),
                    Err(reason) => Ok(Some(reason)),
                }
            });
        }
        if !matches!(
            tool,
            rooms::ADD | rooms::REMOVE | rooms::TRASH | rooms::RESTORE
        ) {
            return Ok(None);
        }
        let binding = match self.propose_thread_action(assistant_id, event_id, tool, argv) {
            Ok(Some(action)) => action,
            Ok(None) => return Ok(None),
            Err(reason) => return Ok(Some(format!("I couldn’t make that change. {reason}"))),
        };
        self.change_assistant(assistant_id, |a| ThreadOffer::present(a, event_id, binding).map(Some))
    }
}

enum BoundCommand {
    Worker(HandoffControlInput),
    Thread(ThreadAction, u64),
}

fn thread_offer(a: &PersonalAssistant, event: &str) -> Option<ThreadOffer> {
    let value = a.extra.get(THREAD_OFFER)?;
    if value["eventId"].as_str() != Some(event) {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

fn has_offer(a: &PersonalAssistant, event: &str) -> bool {
    pending(a, event).is_some() || thread_offer(a, event).is_some()
}

const STALE: &str = "The worker or conversation changed. Check the latest message before replying.";
const UNCONFIRMED: &str = "I couldn’t confirm that change. I won’t send it again. Check the worker in the original project.";

pub(super) fn finish(a: &mut PersonalAssistant, id: &str, marker: &str, outcome: ControlOutcome) {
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
    finish_reply(a, id, marker, text, confirmed)
}

fn finish_reply(a: &mut PersonalAssistant, id: &str, marker: &str, text: &str, confirmed: bool) {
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
        if self.natural {
            return self.label.clone();
        }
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
        || has_offer(a, source)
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
        .any(|d| d.missing == HandoffSlot::Confirm || d.clarification.is_some())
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
        let prior = a.messages.iter().rev().nth(1);
        return previous != prior || previous.and_then(|m| presented_draft(a, m)).is_none();
    }
    if previous
        .and_then(|m| m.event_id.as_deref())
        .is_some_and(|id| has_offer(a, id))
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
        let payload = serde_json::to_vec(&input).map_err(|_| STALE)?;
        let marker = format!("handoff-chat:{:x}", Sha256::digest(payload));
        let (event_id, command, duplicate) = self.change_assistant(&input.assistant_id, |a| {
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
                return Ok((id, None, true));
            }
            let offer = pending(a,source);
            let edit = thread_offer(a,source);
            let last = a.messages.last().ok_or(STALE)?;
            let (confirm,label) = match (&offer,&edit) {
                (Some(worker),None) if worker.binding.assistant_id==a.id => {
                    let yes=match phrase(&input.text) {
                        Some(explicit) if worker.action == explicit => true,
                        None if worker.natural => crate::personal::controls::worker_reply(
                            &input.text, Some(worker.action==HandoffControlAction::Stop),
                        ).ok_or(STALE)?,
                        _=>return Err(STALE.into()),
                    };
                    (yes,worker.prompt())
                }
                (None,Some(edit)) if edit.binding.host_id==a.host_id && edit.binding.assistant_id==a.id
                    && edit.label == ThreadOffer::description(&edit.binding,false)? && !a.paused => {
                    (crate::personal::controls::worker_reply(&input.text,None).ok_or(STALE)?,edit.label.clone())
                }
                _=>return Err(STALE.into()),
            };
            if last.event_id.as_ref() != Some(source)
                || last.role != "assistant"
                || last.kind != "chat"
                || last.legacy.is_some()
                || last.card.is_some()
                || last.outside.is_some()
                || last.at <= a.conversation_from
                || last.text != label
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
            if edit.is_some(){ a.extra.remove(THREAD_OFFER); }
            if !confirm {
                if let Some(values) = a.extra.get_mut("handoffControlConfirmations").and_then(|v| v.as_array_mut()) {
                    values.retain(|v| v["eventId"].as_str() != Some(source));
                }
                let id = record_chat_turn(
                    a, &input.request_id, confirmed, &input.text,
                    "Okay, I left it as it was.".into(), now(),
                );
                return Ok((id, None, false));
            }
            if let Some(edit)=edit {
                let proposed=edit.binding;
                let current = if proposed.tool == REMOVE_WORK {
                    self.resolve_alfred_removal(a, source, Some(proposed.thread_id()))?
                } else {
                    self.resolve_thread_action(a, &proposed.tool, &proposed.argv)?.ok_or(STALE)?.0
                };
                if current != proposed {
                    return Err(STALE.into());
                }
                let id=record_chat_turn(a,&input.request_id,marker.clone(),&input.text,
                    "I’m checking the request. I haven’t confirmed the change yet.".into(), now());
                return Ok((id,Some(BoundCommand::Thread(proposed, a.revision.checked_add(1).ok_or(STALE)?)),false));
            }
            let offer=offer.ok_or(STALE)?;
            let action=offer.action;
            let bound = offer.binding;
            let question = !bound.question_id.is_empty();
            let ack = if action == HandoffControlAction::Stop {
                "I’m checking whether I can stop this worker. Until I confirm, it may still be running."
            } else {
                "I’m checking whether the worker can continue. Until I confirm, it may still be waiting."
            };
            let id = record_chat_turn(a, &input.request_id, marker.clone(), &input.text, ack.to_owned(), now());
            let command = HandoffControlInput {
                expected_host_id: None,
                expected_revision: None,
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
            Ok((id, Some(BoundCommand::Worker(command)), false))
        })?;
        if let Some(BoundCommand::Thread(action, expected_revision)) = command {
            let result = if action.tool == REMOVE_WORK {
                self.remove_alfred_work(&action, expected_revision).await
            } else {
                self.confirm_thread_action(&action).await
            };
            let text = match &result {
                Ok(()) => ThreadOffer::description(&action, true)?,
                Err(reason) => format!(
                    "I couldn’t confirm the change to “{}”. {reason}",
                    action.title
                ),
            };
            self.change_assistant(&input.assistant_id, |a| {
                finish_reply(a, &event_id, &marker, &text, result.is_ok());
                Ok(())
            })?;
        } else if let Some(BoundCommand::Worker(command)) = command {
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
