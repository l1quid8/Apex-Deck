use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ParticipantId;

/// A private draft, written to the transcript only when its target can run it.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldMessage {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive_answers: Option<bool>,
    #[serde(default)]
    pub keep_default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParticipantHold {
    pub pause_id: String,
    #[serde(default)]
    pub draining: bool,
    pub queue: Vec<HeldMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The original request fingerprint reserves the ID after editing, removing,
/// or delivering a draft, without retaining a second copy of its text.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeldRequest {
    participant: ParticipantId,
    text_sha256: String,
    interactive_answers: Option<bool>,
    #[serde(default)]
    keep_default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skills: Vec<String>,
}

impl HeldRequest {
    fn new(participant: &ParticipantId, message: &HeldMessage) -> Self {
        Self {
            participant: participant.clone(),
            text_sha256: format!("{:x}", Sha256::digest(message.text.as_bytes())),
            interactive_answers: message.interactive_answers,
            keep_default: message.keep_default,
            skills: crate::deck_skills::normalize_skills(&message.skills).valid,
        }
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParticipantHolds {
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    participants: HashMap<ParticipantId, ParticipantHold>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    requests: HashMap<String, HeldRequest>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    receipts: HashMap<String, Vec<String>>,
}

impl ParticipantHolds {
    pub fn is_empty(&self) -> bool {
        self.participants.is_empty() && self.requests.is_empty() && self.receipts.is_empty()
    }

    pub fn get(&self, participant: &ParticipantId) -> Option<&ParticipantHold> {
        self.participants.get(participant)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ParticipantId, &ParticipantHold)> {
        self.participants.iter()
    }

    pub fn pause(&mut self, participant: ParticipantId, pause_id: String) -> &ParticipantHold {
        let hold = self
            .participants
            .entry(participant)
            .or_insert_with(|| ParticipantHold {
                pause_id: pause_id.clone(),
                draining: false,
                queue: Vec::new(),
                error: None,
            });
        if hold.draining {
            hold.draining = false;
            hold.pause_id = pause_id;
            hold.error = None;
        }
        hold
    }

    /// Return whether this request started a new drain. An old pause token
    /// and duplicate resume requests leave the current hold intact.
    pub fn resume(&mut self, participant: &ParticipantId, pause_id: &str) -> bool {
        let Some(hold) = self
            .matching_mut(participant, pause_id)
            .filter(|hold| !hold.draining)
        else {
            return false;
        };
        hold.draining = true;
        hold.error = None;
        true
    }

    pub fn finish(&mut self, participant: &ParticipantId, pause_id: &str) -> bool {
        if !self
            .get(participant)
            .is_some_and(|hold| hold.pause_id == pause_id && hold.draining && hold.queue.is_empty())
        {
            return false;
        }
        self.participants.remove(participant);
        true
    }

    pub fn stop_drain(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        fresh_pause_id: String,
        error: String,
    ) -> bool {
        let Some(hold) = self
            .matching_mut(participant, pause_id)
            .filter(|hold| hold.draining)
        else {
            return false;
        };
        hold.draining = false;
        hold.pause_id = fresh_pause_id;
        hold.error = Some(error);
        true
    }

    /// A restart leaves the queue paused and invalidates any in-flight resume.
    pub fn interrupt_drains(
        &mut self,
        mut fresh_pause_id: impl FnMut() -> Result<String, String>,
    ) -> Result<bool, String> {
        let interrupted = self
            .participants
            .iter()
            .filter(|(_, hold)| hold.draining)
            .map(|(participant, hold)| {
                let next_id = if hold.queue.is_empty() {
                    None
                } else {
                    Some(fresh_pause_id()?)
                };
                Ok((participant.clone(), next_id))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let changed = !interrupted.is_empty();
        for (participant, next_id) in interrupted {
            let Some(id) = next_id else {
                self.participants.remove(&participant);
                continue;
            };
            let hold = self.participants.get_mut(&participant).unwrap();
            hold.draining = false;
            hold.pause_id = id;
            hold.error = Some("The host restarted before the queue finished. Resume to send the remaining messages.".into());
        }
        Ok(changed)
    }

    /// Retry lookup applies even after a draft or hold is removed.
    pub fn replay(
        &self,
        participant: &ParticipantId,
        message: &HeldMessage,
    ) -> Result<bool, String> {
        let Some(previous) = self.requests.get(&message.id) else {
            return Ok(false);
        };
        if previous == &HeldRequest::new(participant, message) {
            Ok(true)
        } else {
            Err("held message ID reused with different content".into())
        }
    }

    pub fn enqueue(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        message: HeldMessage,
    ) -> Result<bool, String> {
        if message.id.is_empty() || message.id.len() > 128 || message.text.trim().is_empty() {
            return Err("invalid held message".into());
        }
        if self.replay(participant, &message)? {
            return Ok(false);
        }
        let request = HeldRequest::new(participant, &message);
        let id = message.id.clone();
        self.matching_mut(participant, pause_id)
            .ok_or("participant pause changed")?
            .queue
            .push(message);
        self.requests.insert(id, request);
        Ok(true)
    }

    pub fn edit(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        id: &str,
        text: String,
    ) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let Some(message) = self
            .matching_mut(participant, pause_id)
            .and_then(|hold| hold.queue.iter_mut().find(|message| message.id == id))
        else {
            return false;
        };
        message.text = text;
        true
    }

    pub fn remove(&mut self, participant: &ParticipantId, pause_id: &str, id: &str) -> bool {
        let Some(hold) = self.matching_mut(participant, pause_id) else {
            return false;
        };
        let before = hold.queue.len();
        hold.queue.retain(|message| message.id != id);
        hold.queue.len() != before
    }

    /// Accepted draft IDs in FIFO order, even after the drain has finished.
    pub fn receipt_ids(&self, participant: &ParticipantId, pause_id: &str) -> Vec<&str> {
        self.receipts
            .get(pause_id)
            .into_iter()
            .flatten()
            .filter(|id| {
                self.requests
                    .get(*id)
                    .is_some_and(|request| &request.participant == participant)
            })
            .map(String::as_str)
            .collect()
    }

    pub(crate) fn reserves_message(&self, id: &str) -> bool {
        self.requests.contains_key(id)
    }

    pub(crate) fn accept_head(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        id: &str,
    ) -> Option<HeldMessage> {
        let hold = self.matching_mut(participant, pause_id)?;
        if !hold.draining || hold.queue.first()?.id != id {
            return None;
        }
        let message = hold.queue.remove(0);
        self.receipts
            .entry(pause_id.into())
            .or_default()
            .push(message.id.clone());
        Some(message)
    }

    pub(crate) fn remove_participant(&mut self, participant: &ParticipantId) {
        self.participants.remove(participant);
    }

    fn matching_mut(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
    ) -> Option<&mut ParticipantHold> {
        self.participants
            .get_mut(participant)
            .filter(|hold| hold.pause_id == pause_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ScriptedParticipant;
    use crate::{ClientMessageState, Room, RoomOptions, RoomSnapshot};
    use std::sync::Arc;

    fn draft(id: &str, text: &str) -> HeldMessage {
        HeldMessage {
            id: id.into(),
            text: text.into(),
            interactive_answers: None,
            keep_default: true,
            skills: vec![],
        }
    }

    #[test]
    fn participant_queues_are_separate_and_original_requests_remain_idempotent() {
        let mut holds = ParticipantHolds::default();
        let luna = ParticipantId::new("luna");
        let sam = ParticipantId::new("sam");
        let original = draft("draft-1", "Original draft");
        holds.pause(luna.clone(), "luna-1".into());
        holds.pause(sam.clone(), "sam-1".into());
        assert!(holds.enqueue(&luna, "luna-1", original.clone()).unwrap());
        assert!(holds
            .enqueue(&sam, "sam-1", draft("draft-2", "Sam's draft"))
            .unwrap());
        assert!(holds.edit(&luna, "luna-1", "draft-1", "Edited draft".into()));
        assert!(!holds.enqueue(&luna, "luna-1", original.clone()).unwrap());
        assert!(holds.replay(&sam, &original).is_err());
        assert!(holds
            .replay(&luna, &draft("draft-1", "Edited draft"))
            .is_err());
        assert_eq!(holds.get(&luna).unwrap().queue[0].text, "Edited draft");
        assert!(holds.remove(&luna, "luna-1", "draft-1"));
        assert!(holds.resume(&luna, "luna-1"));
        assert!(holds.finish(&luna, "luna-1"));
        holds.pause(luna.clone(), "luna-2".into());
        assert!(!holds.enqueue(&luna, "luna-2", original).unwrap());
        assert!(!holds.resume(&luna, "luna-1"));
        assert!(!holds.get(&luna).unwrap().draining);
        assert_eq!(holds.get(&sam).unwrap().queue[0].text, "Sam's draft");
        assert!(!holds.get(&sam).unwrap().draining);
    }

    #[test]
    fn restart_repauses_unaccepted_drafts_and_keeps_scoped_receipts() {
        let mut holds = ParticipantHolds::default();
        let luna = ParticipantId::new("luna");
        let sam = ParticipantId::new("sam");
        let maya = ParticipantId::new("maya");
        holds.pause(luna.clone(), "luna-1".into());
        holds.pause(sam.clone(), "sam-1".into());
        holds.pause(maya.clone(), "maya-1".into());
        holds
            .enqueue(&luna, "luna-1", draft("draft-1", "First"))
            .unwrap();
        holds
            .enqueue(&luna, "luna-1", draft("draft-2", "Second"))
            .unwrap();
        holds
            .enqueue(&sam, "sam-1", draft("draft-3", "Sam's only draft"))
            .unwrap();
        assert!(holds.resume(&luna, "luna-1"));
        assert!(holds.resume(&sam, "sam-1"));
        assert!(holds.accept_head(&luna, "luna-1", "draft-2").is_none());
        assert!(holds.accept_head(&luna, "luna-1", "draft-1").is_some());
        assert!(holds.accept_head(&sam, "sam-1", "draft-3").is_some());
        let mut saved: ParticipantHolds =
            serde_json::from_value(serde_json::to_value(&holds).unwrap()).unwrap();
        assert!(saved.interrupt_drains(|| Err("no ID".into())).is_err());
        assert_eq!(saved, holds);
        assert!(saved.interrupt_drains(|| Ok("luna-2".into())).unwrap());
        assert_eq!(saved.get(&luna).unwrap().queue[0].id, "draft-2");
        assert_eq!(saved.get(&maya).unwrap().pause_id, "maya-1");
        assert!(!saved.resume(&luna, "luna-1"));
        assert!(saved.resume(&luna, "luna-2"));
        assert!(saved.get(&sam).is_none());
        assert_eq!(saved.receipt_ids(&luna, "luna-1"), vec!["draft-1"]);
        assert_eq!(saved.receipt_ids(&sam, "sam-1"), vec!["draft-3"]);
        assert!(saved.receipt_ids(&sam, "luna-1").is_empty());
    }

    #[test]
    fn accepting_a_draft_atomically_moves_its_current_text_to_the_transcript() {
        let luna = ParticipantId::new("luna");
        let mut room = Room::new(
            vec![
                Arc::new(ScriptedParticipant::new("sam", &[])),
                Arc::new(ScriptedParticipant::new("luna", &[])),
            ],
            RoomOptions::default(),
        );
        let save = |_: &RoomSnapshot| Ok(());
        let fail = |_: &RoomSnapshot| Err("disk full".into());
        let original = draft("draft-1", "First version");
        room.update_participant_holds(
            |holds| {
                holds.pause(luna.clone(), "luna-1".into());
                Ok(())
            },
            &save,
        )
        .unwrap();
        assert!(room
            .enqueue_held_message(&luna, "luna-1", original.clone(), &fail)
            .is_err());
        assert!(!room.participant_holds().replay(&luna, &original).unwrap());
        room.enqueue_held_message(&luna, "luna-1", original.clone(), &save)
            .unwrap();
        assert!(room
            .accept_client_message(
                &original.id,
                &original.text,
                vec![luna.clone()],
                false,
                true,
                &save
            )
            .is_err());
        assert!(room.claim_client_message(&original.id, &save).is_err());
        room.update_participant_holds(
            |holds| {
                assert!(holds.edit(&luna, "luna-1", &original.id, "Final version".into()));
                assert!(holds.resume(&luna, "luna-1"));
                Ok(())
            },
            &save,
        )
        .unwrap();

        let before = serde_json::to_value(room.snapshot()).unwrap();
        assert!(room
            .accept_held_message(&luna, "luna-1", &original.id, &fail)
            .is_err());
        assert_eq!(serde_json::to_value(room.snapshot()).unwrap(), before);
        let message = room
            .accept_held_message(&luna, "luna-1", &original.id, &|snapshot| {
                assert_eq!(snapshot.transcript[0].text, "Final version");
                assert_eq!(
                    snapshot.client_messages[&original.id].state,
                    ClientMessageState::Running
                );
                assert_eq!(snapshot.client_messages[&original.id].human_seq, Some(0));
                assert_eq!(
                    snapshot.client_messages[&original.id]
                        .request
                        .as_ref()
                        .unwrap()
                        .targets,
                    vec![luna.clone()]
                );
                assert!(snapshot
                    .participant_holds
                    .get(&luna)
                    .unwrap()
                    .queue
                    .is_empty());
                assert_eq!(
                    snapshot.participant_holds.receipt_ids(&luna, "luna-1"),
                    vec!["draft-1"]
                );
                assert_eq!(
                    snapshot.untagged_responders,
                    vec![ParticipantId::new("sam")]
                );
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(message.client_message_id.as_deref(), Some("draft-1"));
        assert!(room
            .accept_held_message(&luna, "luna-1", &original.id, &save)
            .unwrap()
            .is_none());
        assert!(room.snapshot().fork(1).participant_holds.is_empty());

        room.enqueue_held_message(&luna, "luna-1", draft("draft-2", "Later draft"), &save)
            .unwrap();
        room.finish_client_message(&original.id);
        room.clear();
        let cleared = room.snapshot();
        assert!(cleared.transcript.is_empty());
        assert_eq!(
            cleared.client_messages[&original.id].state,
            ClientMessageState::Done
        );
        assert!(cleared.client_messages[&original.id].human_seq.is_none());
        assert_eq!(
            cleared.participant_holds.receipt_ids(&luna, "luna-1"),
            vec!["draft-1"]
        );
        assert_eq!(
            cleared.participant_holds.get(&luna).unwrap().queue[0].id,
            "draft-2"
        );
        assert!(room.remove_participant(&luna));
        assert!(room.participant_holds().get(&luna).is_none());
        assert!(room
            .participant_holds()
            .replay(&luna, &draft("draft-2", "Later draft"))
            .unwrap());
    }
}
