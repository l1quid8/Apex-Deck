use super::ModelReply;
use apex_core::next_steps::{clean, has_ship_words, MAX_STEPS};
use apex_core::work_steps::ReplySteps;
use apex_core::{AdminTurn, ParticipantId, Progress};
use std::sync::{Arc, Mutex};

pub(super) const NEXT_STEPS_PROMPT: &str = "\nFor an ordinary chat reply, optionally include a `nextSteps` array of up to three short follow-up prompts phrased as the user would say them. Omit the field when nothing obvious follows.";

#[derive(Default)]
pub(super) struct CompletedReply<'a> {
    pub(super) steps: Option<&'a ReplySteps>,
    pub(super) next_steps: Vec<String>,
    /// This turn read thread or notebook text itself (not just older context).
    pub(super) read_outside: bool,
    /// The reply came after a tool step, so a list or a change came first.
    pub(super) followed_step: bool,
    /// Deck wrote the reply text, not Alfred.
    pub(super) host_written: bool,
    /// Alfred tried a Deck change this turn (not just a read).
    pub(super) tried_change: bool,
    /// What Alfred proposed after a lookup or a change and Deck left out.
    pub(super) dropped: Vec<&'static str>,
    /// Why anything left out of this reply had to be, if this turn gave a reason.
    pub(super) why: Option<super::DropReason>,
}

pub(super) fn listen(
    host: &Arc<crate::Host>,
    assistant_id: &str,
    event_id: &str,
) -> (AdminTurn, Arc<Mutex<ReplySteps>>) {
    let steps = Arc::new(Mutex::new(ReplySteps {
        by: ParticipantId::new(assistant_id),
        seq: 0,
        steps: Vec::new(),
        todo: Vec::new(),
        dropped: 0,
        timeline: Vec::new(),
        outcome: None,
        timeline_cut: false,
    }));
    let collected = steps.clone();
    let host = Arc::downgrade(host);
    let assistant_id = assistant_id.to_owned();
    let event_id = event_id.to_owned();
    let listener = AdminTurn::new(move |progress| {
        let Progress::Work(step) = progress else {
            return;
        };
        collected.lock().unwrap().push(step.clone());
        if let Some(host) = host.upgrade().filter(|_| !step.label.is_empty()) {
            host.emit(crate::events::HostEvent::PersonalStream {
                assistant_id: assistant_id.clone(),
                event_id: event_id.clone(),
                kind: "work".into(),
                text: Some(step.label.chars().take(4096).collect()),
                receipt: None,
            });
        }
    });
    (listener, steps)
}

fn lenient_next_steps(items: Vec<serde_json::Value>) -> Vec<String> {
    let mut steps = Vec::new();
    for item in items {
        let serde_json::Value::String(text) = item else {
            continue;
        };
        let text = clean(&text, 80);
        if text.is_empty() || has_ship_words(&text) || steps.contains(&text) {
            continue;
        }
        steps.push(text);
        if steps.len() == MAX_STEPS {
            break;
        }
    }
    steps
}

pub(super) fn is_voice_request(request_id: &str) -> bool {
    if request_id.starts_with("voice:") {
        return true;
    }
    // Older call clients forwarded a bare crypto.randomUUID(); typed chat
    // uses a device prefix. Bare legacy IDs carry no explicit chat intent.
    let bytes = request_id.as_bytes();
    bytes.len() == 36
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn take_next_steps(reply: &mut ModelReply, eligible_turn: bool) -> Vec<String> {
    let mut metadata = std::mem::take(&mut reply.reply_metadata);
    if eligible_turn
        && !metadata.contains_key("appCall")
        && !reply.reply.trim().is_empty()
        && reply.delegations.is_empty()
        && reply.bad_delegations == 0
        && reply.handoff_draft.is_none()
        && reply.task.is_none()
        && reply.schedule.is_none()
        && reply.helpers.is_empty()
    {
        match metadata.remove("nextSteps") {
            Some(serde_json::Value::Array(items)) => lenient_next_steps(items),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    }
}
