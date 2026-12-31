use super::{
    Choices, EventState, HandoffSlot, PendingHandoff, PersonalAssistant, Settled, TaskMode,
};

pub(super) fn restrict_worker_mode(a: &PersonalAssistant, draft: &PendingHandoff) -> bool {
    draft.missing == HandoffSlot::Workers
        && draft.mode != TaskMode::ReadOnly
        && a.messages.last().is_some_and(|m| {
            let words = crate::personal_handoff::language::routing_words(&m.text);
            crate::assistant_delegation::human_handoff_mode(&words, draft.mode)
                == TaskMode::ReadOnly
        })
}

impl crate::Host {
    pub(super) fn worker_question<'a>(
        &self,
        a: &'a PersonalAssistant,
        draft: &PendingHandoff,
        choices: &Choices,
    ) -> Option<&'a str> {
        let Settled::Wait(ready, question) = self.settle_handoff(a, choices, draft.clone()) else {
            return None;
        };
        if ready.missing != HandoffSlot::Workers || question.chars().count() > 700 {
            return None;
        }
        a.messages.iter().rev().find_map(|m| {
            if m.role != "assistant"
                || m.kind != "chat"
                || m.text != question
                || m.at <= a.conversation_from
                || m.legacy.is_some()
                || m.outside.is_some()
                || m.card.is_some()
            {
                return None;
            }
            let event = m.event_id.as_deref()?;
            let belongs = event == draft.source_event_id
                || draft
                    .selection_event_ids
                    .iter()
                    .any(|id| id.strip_prefix("reply:") == Some(event));
            (belongs
                && a.events
                    .iter()
                    .any(|e| e.id == event && e.state == EventState::Done)
                && Self::handoff_human_text(a, event).is_ok())
            .then_some(m.text.as_str())
        })
    }

    pub(super) fn offered_question<'a>(
        &self,
        a: &'a PersonalAssistant,
        draft: &PendingHandoff,
        choices: &Choices,
        last: &'a str,
        reference: &mut serde_json::Value,
    ) -> &'a str {
        if draft.missing != HandoffSlot::Workers {
            return last;
        }
        let Some(question) = self.worker_question(a, draft, choices) else {
            reference["lastQuestion"] = serde_json::Value::Null;
            return "";
        };
        if last != question {
            reference["lastAnswer"] = reference["lastQuestion"].take();
            reference["lastQuestion"] = question.into();
        }
        question
    }
}
