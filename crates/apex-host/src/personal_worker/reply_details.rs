use super::{ModelReply, ReasonOut, WorkerTools};
use crate::alfred::speech::{safe_draft, ReplyText};
use crate::personal::{PersonalAssistant, MAX_TEXT_BYTES};
use apex_core::next_steps::{clean, has_ship_words, MAX_STEPS};
use apex_core::work_steps::ReplySteps;
use apex_core::{AdminTurn, Backend, ParticipantConfig, ParticipantId, Progress};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

pub(super) const NEXT_STEPS_PROMPT: &str = "\nFor an ordinary chat reply, optionally include a `nextSteps` array of up to three short follow-up prompts phrased as the user would say them. Omit the field when nothing obvious follows.";

#[derive(Default)]
pub(super) struct CompletedReply<'a> {
    pub(super) steps: Option<&'a ReplySteps>,
    pub(super) next_steps: Vec<String>,
    /// This turn read thread or notebook text itself (not just older context).
    pub(super) read_outside: bool,
    /// The reply came after a tool step, so a list or a change came first.
    pub(super) followed_step: bool,
    /// Agents' own words were in the prompt because the message asked how things stand.
    pub(super) read_for_status: bool,
    /// Deck wrote the reply text, not Alfred.
    pub(super) host_written: bool,
    /// Alfred tried a Deck change this turn (not just a read).
    pub(super) tried_change: bool,
    /// What Alfred proposed after a lookup or a change and Deck left out.
    pub(super) dropped: Vec<&'static str>,
    /// Why anything left out of this reply had to be, if this turn gave a reason.
    pub(super) why: Option<super::DropReason>,
}

/// How often the draft of a reply is sent to screens.
const DRAFT_EVERY: Duration = Duration::from_millis(80);

pub(super) const SPOKEN_PROMPT: &str = "\nThis reply is heard aloud or read as a text message. Keep \"reply\" to 1 to 3 short sentences, as you would say them, with no lists, headings or markdown.";

/// Whether this message's reply may show while it is written. A message that
/// asks for work, or answers an open offer of it, can have the whole reply
/// replaced by Deck's own line, so nothing of those is shown early.
pub(super) fn may_stream(assistant: &PersonalAssistant, text: &str) -> bool {
    !crate::personal_handoff::intent::requests_work(text)
        && crate::personal_handoff::classify_plain_reply(text) != crate::personal_handoff::PlainReply::Continue
        && assistant.pending_handoffs.is_empty()
}

fn lowest<'a>(levels: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    const ORDER: &[&str] = &["none", "disabled", "off", "minimal", "low", "medium", "adaptive", "enabled", "high", "xhigh", "max", "ultra"];
    levels.into_iter()
        .filter_map(|level| ORDER.iter().position(|known| *known == level).map(|rank| (rank, level)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, level)| level)
}

/// The least thinking the chosen model offers, for this turn only. `None`
/// keeps the saved setting, also when the model lists no levels.
pub(super) async fn lowest_effort(profile: &ParticipantConfig) -> Option<String> {
    match &profile.backend {
        Backend::OpenAiCompatible { base_url, model, api_key_env } => {
            let found = tokio::time::timeout(Duration::from_millis(150), apex_adapters::api_model(base_url, api_key_env.as_deref(), model));
            let levels = found.await.ok()??.efforts?;
            lowest(levels.iter().map(String::as_str)).map(str::to_owned)
        }
        // The command-line adapters take only these, and drop the override for
        // a model without thinking levels.
        Backend::Agent { tool, model } => {
            if profile.effort.as_deref().is_some_and(|saved| lowest([saved, "low"]) == Some(saved)) { return None; }
            let listed = apex_adapters::installed_models(*tool).into_iter().find(|m| Some(&m.id) == model.as_ref()).and_then(|m| m.efforts);
            match listed {
                Some(levels) => lowest(levels.iter().map(String::as_str).filter(|l| matches!(*l, "low" | "medium" | "high"))).map(str::to_owned),
                None => Some("low".into()),
            }
        }
        _ => None,
    }
}

struct DraftState {
    host: Weak<crate::Host>,
    assistant_id: String,
    event_id: String,
    stream: bool,
    /// The message may be a request, so a start is true only once Deck saves a job.
    hold_claims: bool,
    text: ReplyText,
    sent: String,
    sent_at: Option<Instant>,
    called_at: Instant,
    first_text: Option<Duration>,
}

impl DraftState {
    fn emit(&mut self, text: String) {
        if text == self.sent { return; }
        let Some(host) = self.host.upgrade() else { return };
        self.sent = text.clone();
        self.sent_at = Some(Instant::now());
        host.emit(crate::events::HostEvent::PersonalStream {
            assistant_id: self.assistant_id.clone(),
            event_id: self.event_id.clone(),
            kind: "text".into(),
            text: Some(text),
            receipt: None,
        });
    }

    fn show(&mut self, finished: bool) {
        let mut text = safe_draft(self.text.text(), finished);
        if self.hold_claims { text = super::start_claims::before_claim(text); }
        if text.len() > MAX_TEXT_BYTES {
            let mut end = MAX_TEXT_BYTES;
            while !text.is_char_boundary(end) { end -= 1; }
            text = &text[..end];
        }
        let text = text.to_owned();
        self.emit(text);
    }

    fn piece(&mut self, piece: &str) {
        self.first_text.get_or_insert_with(|| self.called_at.elapsed());
        if !self.stream { return; }
        self.text.push(piece);
        if self.text.is_tool() {
            self.emit(String::new());
        } else if self.sent_at.is_none_or(|at| at.elapsed() >= DRAFT_EVERY) {
            self.show(false);
        }
    }

    /// Take back a draft and start over.
    fn clear(&mut self) {
        self.emit(String::new());
        self.text = ReplyText::default();
        self.sent_at = None;
    }

    /// One model call returned. A draft followed by a tool step, or by an
    /// action Deck may refuse and answer itself, is taken back.
    fn end(&mut self, out: &Result<ReasonOut, String>) {
        if !self.stream { return; }
        let acts = match out {
            Ok(out) => {
                let reply = super::parse_reply(&out.text);
                out.computer_used || reply.task.is_some() || reply.schedule.is_some() || !reply.helpers.is_empty()
                    || !reply.delegations.is_empty() || reply.handoff_draft.is_some() || reply.handoff_update.is_some() || reply.bad_delegations > 0
            }
            Err(_) => true,
        };
        if acts || self.text.is_tool() { self.clear() } else { self.show(true) }
    }
}

/// The reply being written for one message.
#[derive(Clone)]
pub(super) struct Draft(Arc<Mutex<DraftState>>);

impl Draft {
    pub(super) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    /// The same tools, with every model call starting a new draft.
    pub(super) fn wrap(&self, tools: &WorkerTools) -> WorkerTools {
        let (draft, reason) = (self.clone(), tools.reason.clone());
        WorkerTools {
            reason: Arc::new(move |config, request, roots| {
                {
                    let mut state = draft.0.lock().unwrap();
                    state.clear();
                    if state.first_text.is_none() { state.called_at = Instant::now(); }
                }
                let call = reason(config, request, roots);
                let draft = draft.clone();
                Box::pin(async move {
                    let out = call.await;
                    draft.0.lock().unwrap().end(&out);
                    out
                })
            }),
            execute: tools.execute.clone(),
            tool: tools.tool.clone(),
        }
    }

    /// Logs how long the reply took once dropped. No message contents.
    pub(super) fn timing(&self, received_at: u64, started: Instant) -> Timing {
        let queued = Duration::from_millis(crate::personal::now().saturating_sub(received_at)).saturating_sub(started.elapsed());
        Timing { draft: self.clone(), queued, context: started.elapsed(), started }
    }
}

pub(super) struct Timing {
    draft: Draft,
    queued: Duration,
    context: Duration,
    started: Instant,
}

impl Drop for Timing {
    fn drop(&mut self) {
        let state = self.draft.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let first = state.first_text.map_or_else(|| "none".to_owned(), |first| format!("{} ms", first.as_millis()));
        eprintln!(
            "Personal assistant reply {}: queued {} ms, context {} ms, first text {first}, total {} ms.",
            state.event_id, self.queued.as_millis(), self.context.as_millis(), (self.queued + self.started.elapsed()).as_millis()
        );
    }
}

pub(super) fn listen(
    host: &Arc<crate::Host>,
    assistant_id: &str,
    event_id: &str,
    stream: bool,
    hold_claims: bool,
) -> (AdminTurn, Arc<Mutex<ReplySteps>>, Draft) {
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
    let draft = Draft(Arc::new(Mutex::new(DraftState {
        host: host.clone(), assistant_id: assistant_id.clone(), event_id: event_id.clone(), stream, hold_claims,
        text: ReplyText::default(), sent: String::new(), sent_at: None, called_at: Instant::now(), first_text: None,
    })));
    let writing = draft.clone();
    let listener = AdminTurn::new(move |progress| {
        let step = match progress {
            Progress::Work(step) => step,
            Progress::Text(piece) => return writing.0.lock().unwrap().piece(piece),
            _ => return,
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
    (listener, steps, draft)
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

pub(crate) fn is_voice_request(request_id: &str) -> bool {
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
        && reply.handoff_update.is_none()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lowest_listed_level_is_chosen() {
        assert_eq!(lowest(["high", "low", "max"]), Some("low"));
        assert_eq!(lowest(["adaptive", "enabled", "disabled"]), Some("disabled"));
        assert_eq!(lowest(["medium", "something-new"]), Some("medium"));
        assert_eq!(lowest([]), None);
    }
}
