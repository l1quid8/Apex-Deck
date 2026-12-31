use super::*;
use crate::personal_worker::{self as worker, long_work, machine::service};

#[path = "personal_chat_choices.rs"]
mod choices;
#[path = "personal_chat_draft.rs"]
pub(crate) mod draft;
use choices::{approvals, work, Choice};

const CHANGED: &str = "That request changed. Ask me what needs approval before answering.";
const PROJECT_QUESTION: &str = "project-question";
const CHANGED_WORK: &str = "The work changed. Ask me what's running before stopping it.";

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckedChatReply {
    pub expected_host_id: String,
    pub assistant_id: String,
    pub request_id: String,
    pub text: String,
    pub expected_after_event: u64,
    pub expected_after_message: u64,
    pub target: ChatReplyTarget,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ChatReplyTarget {
    Decisions {
        decisions: Vec<ChatDecision>,
    },
    Cancel {
        task_id: String,
        expected_from_event: String,
        expected_updated_at: u64,
    },
    Handoff {
        event_id: String,
    },
    Draft {
        draft_id: String,
        expected_revision: u64,
    },
    Review,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatDecision {
    pub subject: DecisionSubject,
    pub decision_id: String,
    pub params_hash: String,
    pub expected_opened_at: u64,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatPrompt {
    pub message_id: String,
    pub text: String,
    pub replaces: Vec<String>,
}

#[derive(Default)]
pub(crate) struct ChatActions {
    pub reply: Option<ChatReplyTarget>,
    pub cancel: Option<ChatReplyTarget>,
    pub prompt: Option<ChatPrompt>,
    pub review_needed: bool,
}

#[derive(PartialEq, Eq, Debug)]
enum Intent {
    Yes,
    Once,
    Both,
    Completed,
    Skip,
    Retry,
    No,
    Cancel,
    Review { work: bool, index: Option<usize> },
}

fn intent(text: &str) -> Option<Intent> {
    use Intent::*;
    let plain = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let line = plain.strip_suffix(['.', '!']).unwrap_or(&plain);
    match line {
        "yes" | "yes please" | "yes, please" | "yes go ahead" | "yes, go ahead" | "sure" | "go ahead" | "approve" => {
            Some(Yes)
        }
        "allow once" => Some(Once),
        "i did it" => Some(Completed),
        "skip" => Some(Skip),
        "run again" => Some(Retry),
        "yes to both" | "both" | "allow both" => Some(Both),
        "no" | "no thanks" | "no, thanks" | "no thank you" | "no, thank you" | "not now" | "deny" | "decline" => {
            Some(No)
        }
        "cancel"
        | "cancel that"
        | "cancel it"
        | "stop"
        | "stop it"
        | "stop that"
        | "stop working on that"
        | "please stop" => Some(Cancel),
        _ => match plain.strip_suffix('?').unwrap_or(line) {
            "what needs approval" | "what needs my approval" => Some(Review {
                work: false,
                index: None,
            }),
            "what is running" | "what's running" | "what’s running" => Some(Review {
                work: true,
                index: None,
            }),
            _ => {
                let (kind, number) = line.strip_prefix("review ")?.split_once(' ')?;
                if !matches!(kind, "request" | "work")
                    || number.starts_with('0')
                    || !number.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                Some(Review {
                    work: kind == "work",
                    index: Some(number.parse::<usize>().ok()?.checked_sub(1)?),
                })
            }
        },
    }
}

pub(crate) fn worker_reply(text: &str, stop: Option<bool>) -> Option<bool> {
    match intent(text) {
        Some(Intent::No | Intent::Skip) => Some(false),
        Some(Intent::Yes) => Some(true),
        _ => match text.trim().trim_end_matches(['.', '!']).trim().to_ascii_lowercase().as_str() {
            "y" | "yep" | "yeah" | "yup" | "ok" | "okay" | "do it" | "please do" | "sounds good" | "go for it" | "👍" => Some(true),
            "stop" | "stop it" | "stop that" | "stop working on that" | "please stop" if stop==Some(true) => Some(true),
            "cancel" | "cancel that" | "cancel it" => Some(false),
            "continue" | "keep going" if stop==Some(false) => Some(true),
            _ => None,
        },
    }
}

pub(crate) fn unbound_clarification(a: &PersonalAssistant, source: &EventSource) -> Option<&'static str> {
    let EventSource::Human { text, .. } = source else {
        return None;
    };
    let last = latest(a)?;
    if !(last.role == "system" && matches!(last.kind.as_str(), "approval" | "progress")) && presented(a).is_none() {
        return None;
    }
    match intent(text)? {
        Intent::Review { .. } => None,
        Intent::Cancel => Some("I didn’t stop anything. Ask me “what’s running?” to choose what to stop."),
        _ => Some("I didn’t apply that reply. Ask me “what needs approval?” to see the current request."),
    }
}

fn fingerprint(data: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(data).expect("chat reply contains only JSON data");
    format!("{:x}", Sha256::digest(bytes))
}

fn latest(a: &PersonalAssistant) -> Option<&PersonalMessage> {
    a.messages.last().filter(|m| {
        m.at > a.conversation_from
            && m.legacy.is_none()
            && m.outside.is_none()
            && m.id == format!("pm-{}", a.counters.message)
    })
}

fn presented(a: &PersonalAssistant) -> Option<&str> {
    let last = latest(a)?;
    if last.role != "assistant" || last.kind != "chat" || last.card.is_some() {
        return None;
    }
    let event = a.events.last()?;
    if event.state != EventState::Done
        || event.id != format!("pe-{}", a.counters.event)
        || last.event_id.as_ref() != Some(&event.id)
    {
        return None;
    }
    let EventSource::Internal { what } = &event.source else {
        return None;
    };
    Some(what.strip_prefix("chat-reply:")?.split_once(':')?.1)
}

pub(crate) fn competing_non_handoff(a: &PersonalAssistant) -> bool {
    use crate::remote_projects::State;
    a.responsibility_draft.is_some()
        || a.responsibilities.iter().any(|w| {
            w.live()
                && w.decision
                    .as_ref()
                    .is_some_and(|d| d.status == crate::personal_responsibilities::DecisionStatus::Pending)
        })
        || a.remote_projects.active_statuses(&a.host_id).any(|(state, pending)| {
            pending
                || matches!(
                    state,
                    State::Question | State::Review | State::Proposed | State::Paused | State::Uncertain
                )
        }) || crate::alfred::proposals::waiting(a).is_some()
}

fn in_flight(a: &PersonalAssistant) -> bool {
    a.events.iter().any(|e| {
        matches!(e.state, EventState::Processing | EventState::Received)
            && !matches!(e.source, EventSource::Internal { .. })
    })
}

pub(crate) fn chat_actions(a: &PersonalAssistant, at: u64) -> ChatActions {
    let mut out = ChatActions::default();
    if a.archived_at.is_some() || in_flight(a) {
        return out;
    }
    if let Some(action) = draft::present(a) {
        return action;
    }
    let Some(last) = latest(a) else { return out };
    let receipt = presented(a);
    let claimed = receipt.is_some_and(|s| s.starts_with("reviewed:"));
    let candidates = approvals(a, at);
    let roots = work(a);
    if claimed {
        for choice in candidates.iter().chain(&roots) {
            if receipt == Some(choice.reviewed().as_str()) && last.text == choice.text {
                out.prompt = Some(ChatPrompt {
                    message_id: last.id.clone(),
                    text: last.text.clone(),
                    replaces: vec![],
                });
                match &choice.target {
                    ChatReplyTarget::Decisions { .. } => out.reply = Some(choice.target.clone()),
                    ChatReplyTarget::Cancel { .. } => out.cancel = Some(choice.target.clone()),
                    ChatReplyTarget::Handoff { .. } | ChatReplyTarget::Draft { .. } | ChatReplyTarget::Review => {}
                }
            }
        }
    } else if a.pending_handoffs.is_empty() && !competing_non_handoff(a) {
        if let [one] = candidates.as_slice() {
            if let Some(prompt) = one.at_end(a).filter(|_| one.covers_open(a)) {
                out.prompt = Some(prompt);
                out.reply = Some(one.target.clone());
            }
        }
        if let [one] = roots.as_slice() {
            if one.tracks(last) || receipt == Some(one.ongoing().as_str()) {
                out.cancel = Some(one.target.clone());
            }
        }
    }
    out.review_needed = out.reply.is_none()
        && (!candidates.is_empty() || !roots.is_empty())
        && ((last.role == "system" && matches!(last.kind.as_str(), "approval" | "progress"))
            || receipt.is_some_and(|s| s.starts_with("menu:") || s.starts_with("reviewed:")));
    out
}

/// He has work of his own in this conversation that could still be stopped.
pub(crate) fn has_work(a: &PersonalAssistant) -> bool {
    !work(a).is_empty()
}

fn project_note(a: &PersonalAssistant) -> Option<&'static str> {
    use crate::remote_projects::State;
    if a.privacy.local_only {
        return None;
    }
    let mut active = a.remote_projects.active_statuses(&a.host_id).peekable();
    active.peek()?;
    for (state, pending) in active {
        if pending {
            return Some("A linked project has a response waiting for confirmation on its computer.");
        }
        match state {
            State::Question => {
                return Some("A linked project needs your answer. Say “Tell”, the project name, then your answer.")
            }
            State::Review => return Some("A linked project has changes ready for you to review on its computer."),
            State::Paused | State::Proposed | State::Uncertain => {
                return Some("A linked project needs your attention on its computer.")
            }
            _ => {}
        }
    }
    Some("A linked project is still in progress.")
}

fn review(a: &PersonalAssistant, action: &Intent, at: u64) -> Result<(String, String), String> {
    let (cancel, index) = match action {
        Intent::Review { work, index } => (*work, *index),
        _ => (action == &Intent::Cancel, None),
    };
    let options = if cancel { work(a) } else { approvals(a, at) };
    let changed = if cancel { CHANGED_WORK } else { CHANGED };
    let menu = format!(
        "menu:{}",
        fingerprint(&options.iter().map(Choice::reviewed).collect::<Vec<_>>())
    );
    let choice = match (index, options.as_slice()) {
        (Some(i), _) if presented(a) == Some(menu.as_str()) => options.get(i).ok_or(changed)?,
        (Some(_), _) => return Err(changed.into()),
        (_, []) => {
            if matches!(action, Intent::Review { index: None, .. }) {
                if let Some(report) = crate::remote_projects::question_review(a) {
                    return Ok((PROJECT_QUESTION.into(), report));
                }
            }
            let words = if cancel {
                "I don’t have any work I can stop in this conversation."
            } else {
                "I don’t have any open approvals in this conversation."
            };
            return Ok(("empty".into(), project_note(a).unwrap_or(words).into()));
        }
        (_, [only]) => only,
        _ => {
            let mut text = if cancel {
                "Which of these do you mean?".to_owned()
            } else {
                "Which request would you like to review?".to_owned()
            };
            for (i, option) in options.iter().enumerate() {
                text.push_str(&format!("\n{}. {}", i + 1, option.label));
            }
            let kind = if cancel { "work" } else { "request" };
            text.push_str(&format!("\nSay “review {kind} 1” for the first one."));
            if let Some(note) = project_note(a) {
                text.push_str(&format!("\n{note}"));
            }
            if text.len() > MAX_TEXT_BYTES {
                return Err("There are too many open requests to show together.".into());
            }
            return Ok((menu, text));
        }
    };
    Ok((choice.reviewed(), choice.text.clone()))
}

fn apply(a: &mut PersonalAssistant, source: EventSource, at: u64) -> Result<(Vec<String>, String), String> {
    a.counters.event += 1;
    let id = format!("pe-{}", a.counters.event);
    let event = PersonalEvent {
        request_id: format!("internal:chat-control:{id}"),
        id,
        source,
        state: EventState::Processing,
        received_at: at,
        attempts: 1,
        error: None,
        spend_approved: false,
        computer_started: false,
        admin_started: false,
        saved_reply: None,
    };
    a.events.push(event.clone());
    let (stop, line) = worker::settle_control(a, &event, at);
    let saved = a.events.iter().find(|e| e.id == event.id).ok_or(CHANGED)?;
    if saved.state != EventState::Done {
        return Err(saved.error.clone().unwrap_or_else(|| CHANGED.into()));
    }
    Ok((stop, line.ok_or(CHANGED)?.1))
}

fn finish_declined_pair(a: &mut PersonalAssistant, decisions: &[ChatDecision], at: u64) {
    let Some(goal) = a.tasks.iter().find(|goal| {
        goal.kind == TaskKind::Goal
            && goal.status == TaskStatus::Waiting
            && goal.receipts.is_empty()
            && long_work::children(a, goal).is_some_and(|steps| {
                steps.len() == 2
                    && steps.iter().zip(decisions).all(|(step, reply)| {
                        step.status == TaskStatus::Cancelled
                            && step.receipts.is_empty()
                            && step.runs_done == 0
                            && step
                                .decision
                                .as_ref()
                                .is_some_and(|d| d.status == DecisionStatus::Denied && d.id == reply.decision_id)
                    })
            })
    }) else {
        return;
    };
    let id = goal.id.clone();
    if let Some(goal) = a.task_mut(&id) {
        goal.status = TaskStatus::Cancelled;
        goal.wait = None;
        goal.updated_at = at;
        goal.last_update = Some("You declined both reads.".into());
    }
}

impl Host {
    pub(crate) fn personal_chat_reply_checked(&self, input: CheckedChatReply) -> Result<Accepted, String> {
        if matches!(input.target, ChatReplyTarget::Draft { .. }) {
            let source = EventSource::Human {
                text: message_text(&input.text)?,
                view_context: None,
            };
            let window = DeliveryWindow {
                expected_host_id: input.expected_host_id.clone(),
                after_event: input.expected_after_event,
            };
            return self.personal_accept(
                &input.assistant_id,
                &input.request_id,
                source,
                Some(window),
                Some(&input),
            );
        }
        let action = intent(&input.text).ok_or("Please answer the current question directly.")?;
        let prefix = format!("chat-reply:{}:", fingerprint(&input));
        let whats_running = input.target == ChatReplyTarget::Review && action == Intent::Review { work: true, index: None };
        let mut brief = if whats_running { self.asked_brief(&input.assistant_id) } else { None };
        let (event_id, duplicate, stop) = self.change_assistant(&input.assistant_id, |a| {
            if a.host_id != input.expected_host_id || self.local_host_id()? != input.expected_host_id {
                return Err("Reconnect to the original conversation before replying.".into());
            }
            let marker = a
                .events
                .iter()
                .find(|e| e.request_id == input.request_id.trim())
                .and_then(|e| match &e.source {
                    EventSource::Internal { what } if what.starts_with(&prefix) => Some(what.as_str()),
                    _ => None,
                })
                .unwrap_or(&prefix);
            if let Some(id) = check_chat_turn(
                a,
                &input.request_id,
                marker,
                &input.text,
                input.expected_after_event,
                input.expected_after_message,
            )? {
                return Ok((id, true, vec![]));
            }
            let at = now();
            if input.target == ChatReplyTarget::Review
                && matches!(
                    action,
                    Intent::Review {
                        work: false,
                        index: None
                    }
                )
            {
                if let Some(id) = draft::review(self, a, &input, &prefix, at) {
                    return Ok((id, false, vec![]));
                }
            }
            let mut stop = vec![];
            let (state, words) = if input.target == ChatReplyTarget::Review {
                review(a, &action, at)?
            } else {
                let allowed = chat_actions(a, at);
                if !presented(a).is_some_and(|s| s.starts_with("reviewed:"))
                    && self.assistant_tasks.has_pending_decision(a)
                {
                    return Err("Another question is waiting. Ask me to review this request first.".into());
                }
                match &input.target {
                    ChatReplyTarget::Decisions { decisions } if allowed.reply.as_ref() == Some(&input.target) => {
                        let kind = decisions.first().and_then(|d| d.kind(a)).ok_or(CHANGED)?;
                        let approve = match (&action, kind) {
                            (Intent::No, _) => false,
                            (Intent::Completed, DecisionKind::HandOff) => true,
                            (Intent::Skip, DecisionKind::HandOff) => false,
                            (Intent::Retry, DecisionKind::Uncertain) => true,
                            (_, DecisionKind::HandOff | DecisionKind::Uncertain) => {
                                return Err("Please use the exact reply I asked for.".into());
                            }
                            (Intent::Yes, _) => true,
                            (Intent::Once, _) if decisions.iter().all(|d| d.once(a)) => true,
                            (Intent::Both, _) if decisions.len() == 2 => true,
                            _ => return Err("That reply doesn’t answer the current request.".into()),
                        };
                        let mut words = String::new();
                        for d in decisions {
                            let source = EventSource::Decision {
                                decision_id: d.decision_id.clone(),
                                params_hash: d.params_hash.clone(),
                                approve,
                            };
                            words = apply(a, source, at)?.1;
                        }
                        if decisions.len() == 2 {
                            if !approve {
                                finish_declined_pair(a, decisions, at);
                            }
                            words = match (approve, a.paused) {
                                (false, _) => "I won’t read either file.".into(),
                                (true, true) => "I’ll read both files once you resume me.".into(),
                                _ => "I’ll read each file once.".into(),
                            };
                        } else if !approve {
                            words = match kind {
                                DecisionKind::Uncertain => "I won’t try again.",
                                DecisionKind::HandOff => "I’ll skip that step.",
                                _ => "I won’t do that.",
                            }
                            .into();
                        } else if kind == DecisionKind::HandOff {
                            words = "Thanks, I’ve marked your part as done.".into();
                        } else if kind == DecisionKind::Schedule {
                            words = "I’ve scheduled it.".into();
                        } else if words == "Approved." {
                            words = "I’ll do that now.".into();
                        }
                        if let Some(prompt) = allowed.prompt {
                            if let Some(row) = a.messages.iter_mut().rev().find(|m| {
                                m.id == prompt.message_id
                                    && m.role == "system"
                                    && matches!(m.kind.as_str(), "approval" | "progress")
                            }) {
                                row.kind = "asked".into();
                                row.text = prompt.text;
                            }
                        }
                        let current = work(a);
                        let state = match current.as_slice() {
                            [one] if approve && decisions.iter().all(|d| one.contains(a, d)) => one.ongoing(),
                            _ => "answered".to_owned(),
                        };
                        (state, words)
                    }
                    ChatReplyTarget::Cancel { task_id, .. }
                        if action == Intent::Cancel && allowed.cancel.as_ref() == Some(&input.target) =>
                    {
                        let (stops, words) = apply(
                            a,
                            EventSource::Cancel {
                                task_id: task_id.clone(),
                            },
                            at,
                        )?;
                        stop = stops;
                        ("stopped".into(), words)
                    }
                    ChatReplyTarget::Cancel { .. } => return Err(CHANGED_WORK.into()),
                    _ => return Err(CHANGED.into()),
                }
            };
            // The brief already says nothing is running, unless there is something to add.
            let alone = state == "empty" && project_note(a).is_none();
            let marker = format!("{prefix}{state}");
            let id = match brief.take().filter(|b| alone || !b.empty) {
                Some(brief) => record_brief_turn(a, &input.request_id, marker, &input.text, brief, (!alone).then_some(words), at),
                None => record_chat_turn(a, &input.request_id, marker, &input.text, words, at),
            };
            if state == PROJECT_QUESTION {
                a.messages.last_mut().ok_or(CHANGED)?.outside = Some(OutsideSource::Report);
            }
            Ok((id, false, stop))
        })?;
        self.notify_stopped(&input.assistant_id, stop);
        let assistant = PersonalAssistantView::from(&self.personal_get(&input.assistant_id)?);
        Ok(Accepted {
            event_id,
            duplicate,
            assistant,
        })
    }
}
