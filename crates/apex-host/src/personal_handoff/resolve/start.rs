use super::{EventSource, PendingHandoff, PersonalAssistant, Settled};
use crate::assistant_tasks::TaskStatus;
use crate::personal::{now, EventState};

fn rejected_request<'a>(
    before: &PersonalAssistant,
    current: &'a PersonalAssistant,
    draft: &PendingHandoff,
) -> Option<&'a str> {
    let source = &draft.source_event_id;
    let last = current.messages.last()?;
    if current.archived_at.is_some()
        || current.id != draft.assistant_id
        || current.host_id != draft.host_id
        || current.conversation_from != before.conversation_from
        || !current.pending_handoffs.is_empty()
        || current.counters.event != before.counters.event
        || current.counters.message != before.counters.message.checked_add(1)?
        || last.event_id.as_ref() != Some(source)
        || last.kind != "delegation_failed"
        || last.role != "assistant"
        || last.task_id.is_some()
        || !draft.retained(current)
        || !current.messages.iter().any(|m| {
            m.event_id.as_ref() == Some(source)
                && m.role == "human"
                && m.at > current.conversation_from
                && m.legacy.is_none()
                && m.outside.is_none()
                && m.text == draft.original_request
        })
    {
        return None;
    }
    let saved = current
        .events
        .iter()
        .find(|e| &e.id == source && e.state == EventState::Done)?
        .saved_reply
        .as_ref()?;
    let [attempt] = saved.delegations.as_slice() else {
        return None;
    };
    (saved.cost.purpose == "handoff"
        && attempt.human_confirmed
        && attempt.brief == draft.brief
        && Some(&attempt.project) == draft.project.as_ref()
        && Some(&attempt.destination) == draft.destination.as_ref()
        && attempt.mode == draft.mode
        && !current
            .announcement_receipts
            .contains_key(&attempt.announcement_id))
    .then_some(&attempt.request_id)
}

pub(in crate::personal_handoff) enum ConsumeChatHandoff {
    Skipped,
    Held,
    Staged,
}

impl crate::Host {
    pub(in crate::personal_handoff) fn consume_and_stage_chat_handoff(
        self: &std::sync::Arc<Self>,
        before: &PersonalAssistant,
        original: &PendingHandoff,
        event_id: &str,
        confirming: bool,
        prep: &crate::personal_worker::ResolvedHandoffPrep,
    ) -> Result<ConsumeChatHandoff, String> {
        let waiting = confirming
            && self
                .assistant_tasks
                .list(None)
                .map_err(|e| e.to_string())?
                .iter()
                .filter(|t| {
                    t.lineage.as_ref().is_some_and(|l| {
                        l.assistant.assistant_id == before.id
                            && l.assistant.host_id == before.host_id
                    })
                })
                .filter(|t| {
                    !matches!(
                        t.status,
                        TaskStatus::Done
                            | TaskStatus::Cancelled
                            | TaskStatus::Failed
                            | TaskStatus::Interrupted
                    )
                })
                .any(|t| {
                    self.personal_handoff_question_impl(&before.id, &t.id)
                        .ok()
                        .flatten()
                        .is_some()
                });
        self.change_assistant(&before.id, |a| {
            if a.archived_at.is_some()
                || a.host_id != before.host_id
                || a.pending_handoffs.as_slice() != std::slice::from_ref(original)
                || a.counters.event != before.counters.event
                || a.counters.message != before.counters.message
                || a.events.last() != before.events.last()
                || a.events.last().is_none_or(|e| e.id != event_id || e.state != EventState::Processing || !matches!(e.source, EventSource::Human { .. }))
                || a.messages.last().is_none_or(|m| m.role != "human" || m.event_id.as_deref() != Some(event_id))
            {
                return Ok(ConsumeChatHandoff::Skipped);
            }
            let at = now();
            if confirming && (waiting || self.assistant_tasks.has_pending_decision(a)) {
                let held = &mut a.pending_handoffs[0];
                let plan = held.plan.as_deref().ok_or("The plan changed.")?;
                let words = format!("I haven’t started this yet. Please check the other work that needs you first. Then ask me “what needs approval?” or tell me which agent to use.\n\n{plan}?");
                held.confirm_required = true;
                held.revision = held.revision.checked_add(1).ok_or("The request changed.")?;
                held.updated_at_ms = at;
                held.selection_event_ids.push(format!("reply:{event_id}"));
                if let Some(confirm) = a.events.iter_mut().find(|e| e.id == event_id && e.state == EventState::Processing) {
                    confirm.state = EventState::Done;
                }
                a.post("assistant", "chat", words, None, Some(event_id.to_owned()), at);
                return Ok(ConsumeChatHandoff::Held);
            }
            if let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = prep {
                self.stage_resolved_personal_handoff_locked(
                    a,
                    &original.source_event_id,
                    prepared,
                    *retryable,
                )?;
            }
            a.pending_handoffs.clear();
            let markers = a
                .extra
                .entry("handoffConfirmEvents")
                .or_insert_with(|| serde_json::json!({}));
            markers
                .as_object_mut()
                .ok_or("Invalid handoff confirmation markers.")?
                .insert(
                    event_id.to_owned(),
                    serde_json::json!(original.source_event_id),
                );
            Ok(ConsumeChatHandoff::Staged)
        })
    }

    pub(super) fn offer_rejected_handoff(
        &self,
        before: &PersonalAssistant,
        mut draft: PendingHandoff,
        reply: Option<&str>,
    ) -> Result<bool, String> {
        let current = self.personal_get(&before.id)?;
        let Some(request) = rejected_request(before, &current, &draft) else {
            return Ok(false);
        };
        let at = now();
        let prompt = reply.unwrap_or(&draft.source_event_id).to_owned();
        let mark = format!("reply:{prompt}");
        if draft.selection_event_ids.last() != Some(&mark) {
            draft.selection_event_ids.push(mark);
        }
        draft.confirm_required = true;
        draft.revision = draft
            .revision
            .checked_add(1)
            .ok_or("The request changed.")?;
        draft.updated_at_ms = at;
        let Settled::Wait(mut next, question) =
            self.settle_handoff(&current, &self.handoff_choices(&current)?, draft)
        else {
            return Ok(false);
        };
        let access_block = next
            .project
            .as_ref()
            .and_then(|project| crate::alfred::projects::may_work_in(&current, project).err());
        if access_block.is_some() {
            next.plan = None;
            next.confirm_required = true;
        }
        self.change_assistant(&before.id, |a| {
            if a.revision != current.revision
                || self
                    .assistant_tasks
                    .handoff_for_request(request)
                    .map_err(|e| e.to_string())?
                    .is_some()
            {
                return Ok(false);
            }
            let words = if let Some(why) = &access_block {
                format!("I kept your request, but I can’t start it yet: {why} Update my access in Settings first, or tell me to drop it.")
            } else if next.ready_for_consent() {
                format!("I kept your request. You can change the plan or try again.\n\n{question}")
            } else {
                question
            };
            a.pending_handoffs.push(next);
            a.post("assistant", "chat", words, None, Some(prompt), at);
            Ok(true)
        })
    }
}
