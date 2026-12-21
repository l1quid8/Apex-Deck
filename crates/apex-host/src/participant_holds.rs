//! Work-thread holds are durable room state. A resume worker is disposable:
//! the room owns every queued draft and every accepted delivery receipt.
use super::{Host, RoomHandle};
use apex_core::concurrent::HeldWorkPost;
use apex_core::{GeneratedUiCapability, HeldMessage, ParticipantId, RoomEvent, RoomSnapshot};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

pub(crate) fn new_pause_id() -> Result<String, String> {
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Could not create a pause ID".to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Host {
    fn hold_handle(self: &Arc<Self>, id: &str) -> Result<RoomHandle, String> {
        if self
            .assistant_tasks
            .execution(id)
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Err("Participant holds are unavailable in assistant execution rooms".into());
        }
        self.require_not_trashed(id)?;
        self.refuse_moved_chat(id)?;
        if !self.rooms.lock().unwrap().contains_key(id) {
            self.room_open(id.to_owned(), vec![], Default::default(), None, true)?;
        }
        let handle = self.handle(id)?;
        if !handle.checkpoint.lock().unwrap().snapshot.kind.is_work() {
            return Err("Participant holds require a Work thread".into());
        }
        Ok(handle)
    }

    fn commit_hold_snapshot(
        &self,
        id: &str,
        handle: &RoomHandle,
        snapshot: &RoomSnapshot,
    ) -> Result<(), String> {
        self.commit_room_snapshot(
            id,
            handle,
            snapshot,
            super::Store::save_room_preserving_reply_details,
        )
    }

    fn emit_hold_state(&self, id: &str, handle: &RoomHandle) {
        self.room_event_for(id, handle, RoomEvent::StateChanged);
    }

    pub(crate) async fn room_hold_pause(
        self: &Arc<Self>,
        id: String,
        participant: ParticipantId,
    ) -> Result<Value, String> {
        // Compact and Curate hold the transcript mutex throughout their
        // provider call. Another writer may already have the runner gate while
        // waiting for that mutex. Signal their cancellation before either wait.
        let current = self.hold_handle(&id)?;
        if !current
            .checkpoint
            .lock()
            .unwrap()
            .snapshot
            .participants
            .iter()
            .any(|p| p.id == participant)
        {
            return Err("This participant is no longer in the thread".into());
        }
        if !current.runtime.busy() {
            current
                .stop
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let gate = self.runner_gate(&id);
        let _runner = gate.lock().await;
        let handle = self.hold_handle(&id)?;
        let _checkout = handle.lock_checkout().await?;
        let mut room = handle.room.lock().await;
        if !room.configs().iter().any(|config| config.id == participant) {
            return Err("This participant is no longer in the thread".into());
        }
        let pause_id = room.update_participant_holds(
            |holds| {
                Ok(holds
                    .pause(participant.clone(), new_pause_id()?)
                    .pause_id
                    .clone())
            },
            &|snapshot| self.commit_hold_snapshot(&id, &handle, snapshot),
        )?;
        // Keep Stop and the write under the same admission gate. A Resume
        // that observes the new generation cannot start before Stop is issued.
        self.room_stop(id.clone(), Some(participant));
        self.emit_hold_state(&id, &handle);
        Ok(json!({"pauseId": pause_id}))
    }

    pub(crate) async fn room_hold_post(
        self: &Arc<Self>,
        id: String,
        participant: ParticipantId,
        message: HeldMessage,
        capability: GeneratedUiCapability,
    ) -> Result<Value, String> {
        if message.id.is_empty() || message.id.len() > 128 || message.text.trim().is_empty() {
            return Err("Invalid Work message".into());
        }
        let gate = self.runner_gate(&id);
        let runner = gate.lock().await;
        let handle = self.hold_handle(&id)?;
        let checkout = handle.lock_checkout().await?;
        let accepted = {
            let mut room = handle.room.lock().await;
            if room.participant_holds().replay(&participant, &message)? {
                let state = handle
                    .checkpoint
                    .lock()
                    .unwrap()
                    .snapshot
                    .client_messages
                    .get(&message.id)
                    .map(|record| json!(record.state))
                    .unwrap_or_else(|| {
                        let queued =
                            room.participant_holds()
                                .get(&participant)
                                .is_some_and(|hold| {
                                    hold.queue.iter().any(|draft| draft.id == message.id)
                                });
                        json!(if queued { "held" } else { "removed" })
                    });
                return Ok(json!({"messageId": message.id, "state": state}));
            }
            let accepted = handle
                .checkpoint
                .lock()
                .unwrap()
                .snapshot
                .client_messages
                .contains_key(&message.id);
            if !accepted {
                if !room.configs().iter().any(|config| config.id == participant) {
                    return Err("This participant is no longer in the thread".into());
                }
                // A message that only asks for a new copy of this agent goes
                // to the copy, not into the paused original's queue. One that
                // also names the paused original can't run it past its hold.
                let asks_copy = apex_core::agent_copies::requested_originals(&room, &message.text)
                    .contains(&participant);
                let names_original = match apex_core::parse_mentions(&message.text, &room.configs())
                {
                    apex_core::MentionTarget::None => false,
                    apex_core::MentionTarget::Everyone => true,
                    apex_core::MentionTarget::Some(ids) => ids.contains(&participant),
                };
                let starts_copy = asks_copy
                    && !names_original
                    && apex_core::agent_copies::preview_targets(&room, &message.text)
                        == [participant.clone()];
                let held = room.participant_holds().get(&participant).is_some();
                if held && asks_copy && !starts_copy {
                    return Err("A selected agent is paused. Send to each agent separately.".into());
                }
                if let Some(hold) = room
                    .participant_holds()
                    .get(&participant)
                    .filter(|_| !starts_copy)
                {
                    let pause_id = hold.pause_id.clone();
                    room.enqueue_held_message(
                        &participant,
                        &pause_id,
                        message.clone(),
                        &|snapshot| self.commit_hold_snapshot(&id, &handle, snapshot),
                    )?;
                    self.emit_hold_state(&id, &handle);
                    return Ok(
                        json!({"messageId": message.id, "state": "held", "pauseId": pause_id}),
                    );
                }
            }
            accepted
        };
        if !accepted {
            self.yield_runner_to_work_post(&id, &handle)?;
        }
        // The host decides who answers: a message naming a new copy
        // (`@thadious-2`) starts it and goes to it. The receipt says who got
        // the message so the client marks them busy, not the lane it used.
        let (recipients, copies) = if accepted {
            // A retry repeats what was accepted: this agent, or the copy of it
            // the first send started. Anything else is a reused id, which
            // admission refuses.
            let prior = handle
                .checkpoint
                .lock()
                .unwrap()
                .snapshot
                .client_messages
                .get(&message.id)
                .and_then(|record| {
                    record
                        .request
                        .as_ref()
                        .map(|request| request.targets.clone())
                });
            let family = |t: &ParticipantId| {
                t == &participant
                    || apex_core::agent_copies::original_in_copy_id(t.as_str())
                        == Some(participant.as_str())
            };
            (
                prior
                    .filter(|ids| !ids.is_empty() && ids.iter().all(family))
                    .unwrap_or_else(|| vec![participant.clone()]),
                Default::default(),
            )
        } else {
            let (targets, copies) = self
                .recipients_with_copies(
                    &id,
                    &handle,
                    &message.text,
                    Some(vec![participant.clone()]),
                    false,
                )
                .await?;
            (targets.unwrap_or_else(|| vec![participant.clone()]), copies)
        };
        let (batch, record) = match self
            .prepare_receipted_work_post(&id, &handle, recipients, &message)
            .await
        {
            Ok(accepted) => accepted,
            Err(why) => {
                self.forget_agent_copies(&id, &handle, copies).await;
                return Err(why);
            }
        };
        drop(copies);
        drop(checkout);
        drop(runner);
        if let Some(batch) = batch {
            self.run_batch_in_background(
                id,
                handle,
                batch.with_answer_guidance(message.interactive_answers, capability),
            );
        }
        let recipients = record
            .request
            .as_ref()
            .map(|request| request.targets.clone())
            .unwrap_or_else(|| vec![participant]);
        Ok(
            json!({"messageId": message.id, "state": record.state, "replySeqs": record.reply_seqs, "recipients": recipients}),
        )
    }

    fn yield_runner_to_work_post(&self, id: &str, handle: &RoomHandle) -> Result<(), String> {
        let yielded = self.runner_service.lock().unwrap().yield_to_human(id)?;
        if yielded.interrupted {
            handle.runtime.stop(None);
        }
        if let Some(request) = &yielded.awaiting {
            handle.approvals.withdraw(request);
        }
        self.runner_changed(id);
        Ok(())
    }

    pub(crate) async fn room_hold_resume(
        self: &Arc<Self>,
        id: String,
        participant: ParticipantId,
        pause_id: String,
    ) -> Result<Value, String> {
        let permit = self.maintenance.enter()?;
        let gate = self.runner_gate(&id);
        let _runner = gate.lock().await;
        let handle = self.hold_handle(&id)?;
        let _checkout = handle.lock_checkout().await?;
        let mut room = handle.room.lock().await;
        let started = room.update_participant_holds(
            |holds| {
                if !holds.resume(&participant, &pause_id) {
                    return Ok(false);
                }
                holds.finish(&participant, &pause_id);
                Ok(holds
                    .get(&participant)
                    .is_some_and(|hold| hold.pause_id == pause_id))
            },
            &|snapshot| self.commit_hold_snapshot(&id, &handle, snapshot),
        )?;
        let response = {
            let checkpoint = handle.checkpoint.lock().unwrap();
            let holds = &checkpoint.snapshot.participant_holds;
            let hold = holds
                .get(&participant)
                .filter(|hold| hold.pause_id == pause_id);
            let deliveries: Vec<_> = holds.receipt_ids(&participant, &pause_id).into_iter()
                .filter_map(|id| checkpoint.snapshot.client_messages.get(id)
                    .map(|record| json!({"messageId": id, "state": record.state, "replySeqs": record.reply_seqs})))
                .collect();
            json!({"pauseId": pause_id, "hold": hold, "deliveries": deliveries})
        };
        drop(room);
        self.emit_hold_state(&id, &handle);
        if started {
            let host = Arc::clone(self);
            self.runtime.spawn(async move {
                let _permit = permit;
                host.drain_held_work(id, participant, pause_id).await;
            });
        }
        Ok(response)
    }

    pub(crate) async fn room_hold_edit(
        self: &Arc<Self>,
        id: String,
        participant: ParticipantId,
        pause_id: String,
        message_id: String,
        text: Option<String>,
    ) -> Result<Value, String> {
        if text.as_ref().is_some_and(|text| text.trim().is_empty()) {
            return Err("A held message cannot be empty".into());
        }
        let gate = self.runner_gate(&id);
        let _runner = gate.lock().await;
        let handle = self.hold_handle(&id)?;
        let _checkout = handle.lock_checkout().await?;
        let mut room = handle.room.lock().await;
        room.update_participant_holds(
            |holds| {
                let updated = match text {
                    Some(text) => holds.edit(&participant, &pause_id, &message_id, text),
                    None => holds.remove(&participant, &pause_id, &message_id),
                };
                updated
                    .then_some(())
                    .ok_or_else(|| "This held message has already changed or been delivered".into())
            },
            &|snapshot| self.commit_hold_snapshot(&id, &handle, snapshot),
        )?;
        self.emit_hold_state(&id, &handle);
        Ok(json!({"messageId": message_id}))
    }

    async fn drain_held_work(
        self: Arc<Self>,
        id: String,
        participant: ParticipantId,
        pause_id: String,
    ) {
        loop {
            match self.next_held_work(&id, &participant, &pause_id).await {
                Ok(Some((handle, HeldWorkPost::Ready(batch)))) => {
                    self.emit_hold_state(&id, &handle);
                    if let Err(error) = self.run_batch(&id, &handle, batch).await {
                        self.fail_held_drain(&id, &participant, &pause_id, error)
                            .await;
                        break;
                    }
                    self.emit_hold_state(&id, &handle);
                }
                Ok(Some((handle, HeldWorkPost::Busy))) => {
                    handle.runtime.wait_for_participant_slot(&participant).await;
                }
                Ok(Some((_, HeldWorkPost::Stale))) => continue,
                Ok(None) => break,
                Err(error) => {
                    self.fail_held_drain(&id, &participant, &pause_id, error)
                        .await;
                    break;
                }
            }
        }
    }

    async fn next_held_work(
        self: &Arc<Self>,
        id: &str,
        participant: &ParticipantId,
        pause_id: &str,
    ) -> Result<Option<(RoomHandle, HeldWorkPost)>, String> {
        let gate = self.runner_gate(id);
        let _runner = gate.lock().await;
        let handle = self.hold_handle(id)?;
        let checkout = handle.lock_checkout().await?;
        let draft = {
            let mut room = handle.room.lock().await;
            let Some(hold) = room
                .participant_holds()
                .get(participant)
                .filter(|hold| hold.pause_id == pause_id && hold.draining)
            else {
                return Ok(None);
            };
            let Some(draft) = hold.queue.first().cloned() else {
                room.update_participant_holds(
                    |holds| Ok(holds.finish(participant, pause_id)),
                    &|snapshot| self.commit_hold_snapshot(id, &handle, snapshot),
                )?;
                self.emit_hold_state(id, &handle);
                return Ok(None);
            };
            draft
        };
        if handle.runtime.participant_slot_busy(participant) {
            drop(checkout);
            return Ok(Some((handle, HeldWorkPost::Busy)));
        }
        self.yield_runner_to_work_post(id, &handle)?;
        let work = self
            .prepare_held_work_post(id, &handle, participant, pause_id, &draft)
            .await?;
        drop(checkout);
        Ok(Some((handle, work)))
    }

    async fn fail_held_drain(
        &self,
        id: &str,
        participant: &ParticipantId,
        pause_id: &str,
        error: String,
    ) {
        // A full disk can refuse both admission and the write that puts the
        // queue back on pause. Retry only the pause write; never run the draft.
        let mut delay = Duration::from_millis(250);
        let mut reported = false;
        loop {
            let result = {
                let gate = self.runner_gate(id);
                let _runner = gate.lock().await;
                let Ok(handle) = self.handle(id) else { return };
                let Ok(_checkout) = handle.lock_checkout().await else {
                    return;
                };
                let mut room = handle.room.lock().await;
                match room.update_participant_holds(
                    |holds| {
                        Ok(holds.stop_drain(participant, pause_id, new_pause_id()?, error.clone()))
                    },
                    &|snapshot| self.commit_hold_snapshot(id, &handle, snapshot),
                ) {
                    Ok(true) => {
                        self.emit_hold_state(id, &handle);
                        return;
                    }
                    Ok(false) => return,
                    Err(save_error) => save_error,
                }
            };
            if !reported {
                self.room_event(
                    id,
                    RoomEvent::Failed {
                        id: ParticipantId::new("storage"),
                        error: result,
                    },
                );
                reported = true;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(10));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::testing::ScriptedParticipant;
    use apex_core::{Participant, RoomOptions, Speaker};

    fn message(id: &str, text: &str) -> HeldMessage {
        HeldMessage {
            id: id.into(),
            text: text.into(),
            interactive_answers: None,
            keep_default: false,
            skills: vec![],
        }
    }

    #[test]
    fn two_devices_keep_the_recipient_and_retry_resume_once() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = std::env::temp_dir().join(format!("apex-hold-test-{}", new_pause_id().unwrap()));
        let host = Host::new(
            crate::HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        let sam = Arc::new(ScriptedParticipant::new(
            "sam",
            &["PINE", "SECOND", "unexpected extra post"],
        ));
        let maya = Arc::new(ScriptedParticipant::new("maya", &["RIVER"]));
        let sam_id = sam.config().id.clone();
        let maya_id = maya.config().id.clone();
        let room_id = String::from("installer-qa");
        host.room_create(
            room_id.clone(),
            vec![sam.config().clone(), maya.config().clone()],
            RoomOptions::default(),
            None,
        )
        .unwrap();

        runtime.block_on(async {
            let handle = host.handle(&room_id).unwrap();
            {
                let mut room = handle.room.lock().await;
                assert!(room.replace_participant(sam.clone()));
                assert!(room.replace_participant(maya.clone()));
            }
            let unsupported = GeneratedUiCapability::Unsupported;
            let gate = host.runner_gate(&room_id);
            let other_writer = gate.lock().await;
            let compact = handle.room.lock().await;
            handle
                .stop
                .store(false, std::sync::atomic::Ordering::SeqCst);
            let stop_host = host.clone();
            let (thread, target) = (room_id.clone(), sam_id.clone());
            let stop = tokio::spawn(async move { stop_host.room_hold_pause(thread, target).await });
            tokio::time::timeout(Duration::from_secs(5), async {
                while !handle.stop.load(std::sync::atomic::Ordering::SeqCst) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("Stop must cancel Compact even with another writer waiting");
            drop(compact);
            drop(other_writer);
            let pause = stop.await.unwrap().unwrap();
            let pause_id = pause["pauseId"].as_str().unwrap().to_string();
            // The phone can send before it has received the Mac's pause event.
            let group_send = crate::Command::from_json(json!({
                "cmd": "room_post_to", "args": {
                    "id": room_id, "text": "Compare notes", "targets": [sam_id, maya_id],
                    "respectParticipantHolds": true
                }
            }))
            .unwrap();
            assert!(host.call(group_send).await.unwrap_err().contains("paused"));
            let first = message("mac-message", "Reply PINE");
            let second = message("mac-message-two", "Reply SECOND");
            for draft in [first.clone(), first.clone(), second] {
                let held = host
                    .room_hold_post(room_id.clone(), sam_id.clone(), draft, unsupported)
                    .await
                    .unwrap();
                assert_eq!(held["state"], "held");
            }
            // Inject the save failure before Maya starts. Her final checkpoint
            // can still write after her reply becomes visible in the transcript.
            host.store.fail_next_room_save();
            assert!(host
                .room_hold_resume(room_id.clone(), sam_id.clone(), pause_id.clone())
                .await
                .is_err());
            {
                let saved = handle.checkpoint.lock().unwrap();
                let hold = saved.snapshot.participant_holds.get(&sam_id).unwrap();
                assert!(!hold.draining);
                assert_eq!(hold.queue.len(), 2);
            }
            assert!(sam.requests().is_empty());

            host.room_post_to(
                room_id.clone(),
                "@maya Reply RIVER".into(),
                vec![maya_id.clone()],
            )
            .await
            .unwrap();
            wait_for_reply(&handle, &maya_id, "RIVER").await;
            {
                let saved = handle.checkpoint.lock().unwrap();
                assert_eq!(
                    saved
                        .snapshot
                        .participant_holds
                        .get(&sam_id)
                        .unwrap()
                        .queue
                        .len(),
                    2
                );
                assert!(!saved.snapshot.client_messages.contains_key(&first.id));
                assert!(!saved
                    .snapshot
                    .transcript
                    .iter()
                    .any(|entry| entry.speaker == Speaker::Bot(sam_id.clone())));
            }

            assert!(sam.requests().is_empty());
            assert_eq!(maya.requests().len(), 1);
            let (left, right) = tokio::join!(
                host.room_hold_resume(room_id.clone(), sam_id.clone(), pause_id.clone()),
                host.room_hold_resume(room_id.clone(), sam_id.clone(), pause_id.clone())
            );
            left.unwrap();
            right.unwrap();
            wait_for_reply(&handle, &sam_id, "SECOND").await;
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if handle
                        .checkpoint
                        .lock()
                        .unwrap()
                        .snapshot
                        .participant_holds
                        .get(&sam_id)
                        .is_none()
                    {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            let newer_pause = host
                .room_hold_pause(room_id.clone(), sam_id.clone())
                .await
                .unwrap();
            let held = host
                .room_hold_post(
                    room_id.clone(),
                    sam_id.clone(),
                    message("held-new", "Reply after new pause"),
                    unsupported,
                )
                .await
                .unwrap();
            assert_eq!(held["state"], "held");
            let retry = host
                .room_hold_resume(room_id.clone(), sam_id.clone(), pause_id)
                .await
                .unwrap();
            assert!(retry["hold"].is_null());
            assert_eq!(retry["deliveries"].as_array().unwrap().len(), 2);
            assert_eq!(retry["deliveries"][0]["messageId"], "mac-message");
            assert_eq!(retry["deliveries"][1]["messageId"], "mac-message-two");
            assert_eq!(retry["deliveries"][0]["state"], "done");
            let saved = handle.checkpoint.lock().unwrap();
            let hold = saved.snapshot.participant_holds.get(&sam_id).unwrap();
            assert_eq!(hold.pause_id, newer_pause["pauseId"].as_str().unwrap());
            assert_eq!(hold.queue[0].id, "held-new");
            let replies = saved
                .snapshot
                .transcript
                .iter()
                .filter(|entry| entry.speaker == Speaker::Bot(sam_id.clone()))
                .map(|entry| entry.text.as_str())
                .collect::<Vec<_>>();
            assert_eq!(replies, ["PINE", "SECOND"]);
            assert_eq!(sam.requests().len(), 2);
            assert_eq!(maya.requests().len(), 1);
            drop(saved);
            // A failed admission can also fail its first pause write. When
            // storage recovers the draft must become actionable automatically.
            let interrupted_pause = newer_pause["pauseId"].as_str().unwrap();
            {
                let mut room = handle.room.lock().await;
                room.update_participant_holds(
                    |holds| Ok(holds.resume(&sam_id, interrupted_pause)),
                    &|snapshot| host.commit_hold_snapshot(&room_id, &handle, snapshot),
                )
                .unwrap();
            }
            host.store.fail_next_room_save();
            tokio::time::timeout(
                Duration::from_secs(5),
                host.fail_held_drain(
                    &room_id,
                    &sam_id,
                    interrupted_pause,
                    "Could not save the message".into(),
                ),
            )
            .await
            .unwrap();
            let saved = handle.checkpoint.lock().unwrap();
            let recovered = saved.snapshot.participant_holds.get(&sam_id).unwrap();
            assert!(!recovered.draining);
            assert_ne!(recovered.pause_id, interrupted_pause);
            assert_eq!(recovered.queue[0].id, "held-new");
            assert_eq!(sam.requests().len(), 2);
        });
        runtime.block_on(host.wind_down(Duration::from_secs(2)));
        drop(host);
        std::fs::remove_dir_all(data).unwrap();
    }

    async fn wait_for_reply(handle: &RoomHandle, participant: &ParticipantId, text: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if handle
                    .checkpoint
                    .lock()
                    .unwrap()
                    .snapshot
                    .transcript
                    .iter()
                    .any(|entry| {
                        entry.speaker == Speaker::Bot(participant.clone()) && entry.text == text
                    })
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}
