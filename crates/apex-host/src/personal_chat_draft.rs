use super::*;
use crate::personal_handoff::{current_handoff_draft, HandoffSlot, PendingHandoff};

const PREFIX: &str = "internal:chat-draft:";
const CHANGED_DRAFT: &str = "The handoff changed. Check the latest message before answering.";

fn target(draft: &PendingHandoff) -> ChatReplyTarget {
    ChatReplyTarget::Draft {
        draft_id: draft.id.clone(),
        expected_revision: draft.revision,
    }
}

pub(super) fn present(a: &PersonalAssistant) -> Option<ChatActions> {
    let draft = current_handoff_draft(a)?;
    let last = a.messages.last()?;
    if last.outside.is_some()
        || last.id != format!("pm-{}", a.counters.message)
        || !a
            .events
            .iter()
            .any(|e| Some(&e.id) == last.event_id.as_ref() && e.state == EventState::Done)
    {
        return None;
    }
    let target = target(draft);
    Some(ChatActions {
        reply: (draft.missing == HandoffSlot::Confirm).then(|| target.clone()),
        cancel: Some(target),
        prompt: Some(ChatPrompt {
            message_id: last.id.clone(),
            text: last.text.clone(),
            replaces: vec![],
        }),
        review_needed: false,
    })
}

fn choice(text: &str) -> Option<bool> {
    if crate::assistant_handoff_reply::cancels_pending_handoff(text) {
        return Some(false);
    }
    match intent(text) {
        Some(Intent::Yes) => Some(true),
        Some(Intent::No | Intent::Cancel) => Some(false),
        _ if crate::personal_handoff::intent::confirms(text) => Some(true),
        _ => None,
    }
}

pub(super) fn review(
    host: &Host,
    a: &mut PersonalAssistant,
    input: &CheckedChatReply,
    prefix: &str,
    at: u64,
) -> Option<String> {
    if a.pending_handoffs.len() != 1 || in_flight(a) {
        return None;
    }
    let mut expected = a.counters.message;
    let prompt = a.messages.iter().rev().find(|m| {
        let background = m.id == format!("pm-{expected}")
            && m.role == "system"
            && matches!(m.kind.as_str(), "update" | "progress" | "notice" | "result")
            && m.legacy.is_none()
            && m.card.is_none()
            && m.outside.is_none();
        if background {
            expected = expected.saturating_sub(1);
        }
        !background
    })?;
    if prompt.id != format!("pm-{expected}") || prompt.outside.is_some() {
        return None;
    }
    let draft = crate::personal_handoff::verified_handoff_prompt(a, prompt)?;
    if draft.missing != HandoffSlot::Confirm
        || !a.events.iter().any(|e| {
            e.id == draft.source_event_id
                && e.state == EventState::Done
                && matches!(e.source, EventSource::Human { .. })
        })
        || !a.messages.iter().any(|m| {
            m.role == "human"
                && m.legacy.is_none()
                && m.at > a.conversation_from
                && m.event_id.as_ref() == Some(&draft.source_event_id)
        })
        || host.assistant_tasks.alfred_jobs(a, at, &[]).iter().any(|j| j.needs_you)
    {
        return None;
    }
    let earlier = a
        .events
        .iter()
        .find(|e| Some(&e.id) == prompt.event_id.as_ref() && e.state == EventState::Done)?;
    let repeated = matches!(&earlier.source, EventSource::Internal { what } if what.starts_with("chat-reply:") && what.ends_with(":draft-reviewed"));
    let revision = draft.revision.checked_add(1)?;
    let plan = draft.plan.as_deref().filter(|p| !p.trim().is_empty())?;
    let words = format!("{plan}. Say “go” to start or “no” to cancel.");
    if words.len() > MAX_TEXT_BYTES {
        return None;
    }
    let id = record_exchange(
        a,
        &input.request_id,
        format!("{prefix}draft-reviewed"),
        &input.text,
        words,
        at,
    );
    let draft = &mut a.pending_handoffs[0];
    draft.updated_at_ms = at;
    draft.revision = revision;
    if repeated {
        draft.selection_event_ids.pop();
    }
    draft.selection_event_ids.push(format!("reply:{id}"));
    Some(id)
}

pub(crate) fn unbound(a: &PersonalAssistant, source: &EventSource) -> Option<&'static str> {
    let EventSource::Human { text, .. } = source else {
        return None;
    };
    let confirm = choice(text)?;
    a.pending_handoffs
        .iter()
        .any(|d| {
            d.missing == HandoffSlot::Confirm
                || (!confirm && crate::assistant_handoff_reply::cancels_pending_handoff(text))
        })
        .then_some("That reply wasn’t tied to a handoff, so I didn’t apply it.")
}

fn receipt<'a>(a: &'a PersonalAssistant, event: &PersonalEvent) -> Option<&'a str> {
    let id = format!("{PREFIX}{}", event.id);
    let saved = a
        .events
        .iter()
        .find(|e| e.request_id == id && e.state == EventState::Done)?;
    let EventSource::Internal { what } = &saved.source else {
        return None;
    };
    what.strip_prefix("draft:")
}

pub(crate) fn keep_active_proofs(a: &PersonalAssistant, retained: &mut std::collections::BTreeSet<String>) {
    for pair in a.events.windows(2) {
        let [proof, human] = pair else { continue };
        if proof.request_id.strip_prefix(PREFIX) == Some(human.id.as_str())
            && !matches!(human.state, EventState::Done | EventState::Failed)
        {
            retained.insert(proof.id.clone());
        }
    }
}

pub(crate) fn same_reply(a: &PersonalAssistant, event: &PersonalEvent, input: Option<&CheckedChatReply>) -> bool {
    receipt(a, event) == input.map(fingerprint).as_deref()
}

pub(crate) fn accept(host: &Host, a: &mut PersonalAssistant, input: &CheckedChatReply, at: u64) -> Result<(), String> {
    if input.request_id.trim() != input.request_id
        || input.text.trim() != input.text
        || worker::reply_details::is_voice_request(&input.request_id)
        || input.expected_after_event != a.counters.event
        || input.expected_after_message != a.counters.message
        || in_flight(a)
    {
        return Err(CHANGED_DRAFT.into());
    }
    let active = present(a).ok_or(CHANGED_DRAFT)?;
    let confirm = choice(&input.text).ok_or(CHANGED_DRAFT)?;
    let allowed = if confirm { active.reply } else { active.cancel };
    if allowed.as_ref() != Some(&input.target)
        || (confirm && host.assistant_tasks.alfred_jobs(a, at, &[]).iter().any(|j| j.needs_you))
    {
        return Err(CHANGED_DRAFT.into());
    }
    let request = format!("{PREFIX}pe-{}", a.counters.event + 2);
    record_chat_receipt(a, &request, format!("draft:{}", fingerprint(input)), at);
    Ok(())
}

pub(crate) fn bound(a: &PersonalAssistant, event: &PersonalEvent) -> bool {
    receipt(a, event).is_some()
}

pub(crate) fn checked_draft_confirmation(a: &PersonalAssistant, event: &PersonalEvent) -> Option<bool> {
    let proof = receipt(a, event)?;
    let EventSource::Human {
        text,
        view_context: None,
    } = &event.source
    else {
        return None;
    };
    let [draft] = a.pending_handoffs.as_slice() else {
        return None;
    };
    let confirm = choice(text)?;
    let previous = a.messages.iter().rev().nth(1)?;
    if a.archived_at.is_some()
        || draft.assistant_id != a.id
        || draft.host_id != a.host_id
        || (confirm && draft.missing != HandoffSlot::Confirm)
        || previous.outside.is_some()
        || previous.legacy.is_some()
        || previous.card.is_some()
        || previous.role != "assistant"
        || previous.kind != "chat"
        || previous.at <= a.conversation_from
        || previous.id != format!("pm-{}", a.counters.message.checked_sub(1)?)
        || a.messages.last()?.event_id.as_ref() != Some(&event.id)
        || event.id != format!("pe-{}", a.counters.event)
    {
        return None;
    }
    let original = CheckedChatReply {
        expected_host_id: a.host_id.clone(),
        assistant_id: a.id.clone(),
        request_id: event.request_id.clone(),
        text: text.clone(),
        expected_after_event: a.counters.event.checked_sub(2)?,
        expected_after_message: a.counters.message.checked_sub(1)?,
        target: target(draft),
    };
    (proof == fingerprint(&original)).then_some(confirm)
}
