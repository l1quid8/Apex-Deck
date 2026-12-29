use apex_core::RoomEvent;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const LIVE_STREAM_CAP: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct LiveRoomState {
    worker: WorkerActivity,
    pub(super) view: RoomView,
}

#[derive(Default)]
struct WorkerActivity {
    last_activity_ms: u64,
    running_tools: HashSet<(apex_core::ParticipantId, String)>,
}

#[derive(Default)]
pub(super) struct RoomView {
    pub(super) active: BTreeSet<String>,
    pub(super) approvals: Vec<Value>,
    pub(super) questions: Vec<Value>,
    pub(super) next_steps: Option<Value>,
    pub(super) streams: BTreeMap<String, String>,
    pub(super) activity: BTreeMap<String, String>,
}

impl LiveRoomState {
    pub(super) fn worker_activity(&self) -> (u64, bool) {
        (
            self.worker.last_activity_ms,
            !self.worker.running_tools.is_empty(),
        )
    }

    /// Record the event and report whether the approved card ended planning.
    pub(super) fn observe(&mut self, event: &RoomEvent) -> bool {
        let plan_approved = match event {
            RoomEvent::ApprovalResolved {
                request,
                approved: true,
                ..
            } => self.view.approvals.iter().any(|a| {
                a["request"].as_str() == Some(request.as_str()) && a["action"]["kind"] == "plan"
            }),
            _ => false,
        };
        self.worker.observe(event);
        self.view.observe(event);
        plan_approved
    }
}

impl WorkerActivity {
    fn observe(&mut self, event: &RoomEvent) {
        if matches!(
            event,
            RoomEvent::TurnStarted { .. }
                | RoomEvent::Delta { .. }
                | RoomEvent::Activity { .. }
                | RoomEvent::WorkStep { .. }
                | RoomEvent::Todo { .. }
                | RoomEvent::MessageAdded { .. }
                | RoomEvent::Usage { .. }
                | RoomEvent::ApprovalResolved { .. }
                | RoomEvent::QuestionResolved { .. }
        ) {
            self.last_activity_ms = crate::personal::now();
        }
        match event {
            RoomEvent::WorkStep { id, step } => {
                use apex_core::work_steps::{StepKind, StepStatus};
                let key = (id.clone(), step.key.clone());
                if step.status == StepStatus::Running && step.kind != StepKind::Thinking {
                    self.running_tools.insert(key);
                } else {
                    self.running_tools.remove(&key);
                }
            }
            RoomEvent::TurnStarted { id }
            | RoomEvent::ParticipantIdle { id }
            | RoomEvent::Passed { id }
            | RoomEvent::Failed { id, .. } => {
                self.running_tools.retain(|(owner, _)| owner != id);
            }
            RoomEvent::Idle | RoomEvent::Stopped => self.running_tools.clear(),
            _ => {}
        }
    }
}

impl RoomView {
    fn observe(&mut self, event: &RoomEvent) {
        match event {
            RoomEvent::TurnStarted { id } => {
                self.streams.remove(id.as_str());
                self.activity.remove(id.as_str());
            }
            RoomEvent::Delta { id, text } => {
                let stream = self.streams.entry(id.as_str().to_string()).or_default();
                if stream.len() + text.len() < LIVE_STREAM_CAP {
                    stream.push_str(text);
                }
            }
            RoomEvent::Activity { id, text } => {
                self.activity.insert(id.as_str().to_string(), text.clone());
            }
            RoomEvent::MessageAdded { message } => {
                if let apex_core::Speaker::Bot(id) = &message.speaker {
                    self.streams.remove(id.as_str());
                    self.activity.remove(id.as_str());
                }
            }
            RoomEvent::ParticipantIdle { id } | RoomEvent::Failed { id, .. } => {
                self.streams.remove(id.as_str());
                self.activity.remove(id.as_str());
            }
            RoomEvent::Idle | RoomEvent::Stopped => {
                self.streams.clear();
                self.activity.clear();
            }
            _ => {}
        }
        match event {
            RoomEvent::TurnStarted { id } => {
                self.active.insert(id.as_str().to_string());
                self.next_steps = None;
            }
            RoomEvent::QuestionRequested {
                id,
                request,
                questions,
            } => {
                self.questions
                    .retain(|q| q["request"].as_str() != Some(request.as_str()));
                self.questions
                    .push(serde_json::json!({"id":id,"request":request,"questions":questions}));
                self.next_steps = None;
            }
            RoomEvent::QuestionResolved { request, .. } => {
                self.questions
                    .retain(|q| q["request"].as_str() != Some(request.as_str()));
            }
            RoomEvent::NextSteps { id, steps, pending } => {
                self.next_steps = (*pending || !steps.is_empty())
                    .then(|| serde_json::json!({"id":id,"steps":steps,"pending":pending}));
            }
            RoomEvent::MessageAdded { message } if message.speaker == apex_core::Speaker::Human || matches!(&message.speaker, apex_core::Speaker::Bot(id) if id.as_str() == "deck") => {
                self.next_steps = None;
            }
            RoomEvent::ApprovalRequested {
                id,
                request,
                action,
            } => {
                self.approvals
                    .retain(|a| a["request"].as_str() != Some(request.as_str()));
                self.approvals
                    .push(serde_json::json!({"id":id,"request":request,"action":action}));
            }
            RoomEvent::ApprovalResolved { request, .. } => {
                self.approvals
                    .retain(|a| a["request"].as_str() != Some(request.as_str()));
            }
            RoomEvent::ParticipantIdle { id } | RoomEvent::Failed { id, .. } => {
                self.active.remove(id.as_str());
                self.approvals
                    .retain(|a| a["id"].as_str() != Some(id.as_str()));
                self.questions
                    .retain(|q| q["id"].as_str() != Some(id.as_str()));
            }
            // Next steps are worked out after Idle, so only Stop clears them.
            RoomEvent::Idle => {
                self.active.clear();
                self.approvals.clear();
                self.questions.clear();
            }
            RoomEvent::Stopped => {
                self.active.clear();
                self.approvals.clear();
                self.questions.clear();
                self.next_steps = None;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{Message, ParticipantId};

    #[test]
    fn watchdog_grace_tracks_only_the_live_workers_running_tools() {
        use apex_core::work_steps::{StepKind, StepStatus, WorkStep};
        let mut live = LiveRoomState::default();
        let open = |id: &str, kind| RoomEvent::WorkStep {
            id: ParticipantId::new(id),
            step: WorkStep {
                key: "step".into(), parent: None, kind, label: "work".into(), folder: None,
                detail: String::new(), output: None, status: StepStatus::Running,
                exit_code: None, duration_ms: None, output_cut: false,
            },
        };
        live.observe(&open("a", StepKind::Thinking));
        assert!(!live.worker_activity().1);
        for end in [
            RoomEvent::ParticipantIdle { id: ParticipantId::new("a") },
            RoomEvent::Failed { id: ParticipantId::new("a"), error: "stopped".into() },
            RoomEvent::Passed { id: ParticipantId::new("a") },
            RoomEvent::TurnStarted { id: ParticipantId::new("a") },
        ] {
            live.observe(&open("a", StepKind::Helper));
            assert!(live.worker_activity().1);
            live.observe(&open("a:other", StepKind::Command));
            live.observe(&end);
            assert!(live.worker_activity().1);
            live.observe(&RoomEvent::ParticipantIdle { id: ParticipantId::new("a:other") });
            assert!(!live.worker_activity().1);
        }
    }

    fn added(speaker: serde_json::Value) -> RoomEvent {
        let message: Message = serde_json::from_value(serde_json::json!({ "seq": 3, "speaker": speaker, "text": "Merged PR #42. Your Mac is updated. Awaiting your test." })).unwrap();
        RoomEvent::MessageAdded { message }
    }

    #[test]
    fn a_deck_note_clears_a_shown_suggestion() {
        let mut live = LiveRoomState::default();
        let shown = RoomEvent::NextSteps { id: ParticipantId::new("a"), steps: vec![apex_core::NextStep { label: "Try it".into(), prompt: "I'll try it on my phone.".into() }], pending: false };
        live.observe(&shown);
        live.observe(&added(serde_json::json!({ "kind": "bot", "id": "a" })));
        assert!(live.view.next_steps.is_some(), "another agent's message leaves it");
        live.observe(&added(serde_json::json!({ "kind": "bot", "id": "deck" })));
        assert!(live.view.next_steps.is_none(), "a Deck note clears it");
    }
}
