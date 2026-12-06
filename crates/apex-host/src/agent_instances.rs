//! Agent instances: temporary copies of an agent ("Thadious 2") that take a
//! job while the original is busy. The person-facing word is "copy"; in code
//! they are instances, because `bot_copies` already means an agent's project
//! folder.
//!
//! The room owns the record of which original each copy came from
//! (`Room::agent_copies`, saved with the thread). This module builds a copy's
//! provider, enforces the machine-wide limit, starts copies the person names,
//! and removes copies that have no open work left.
use super::*;
use std::collections::HashSet;

/// Copies existing at once on this machine, across every open thread.
pub(crate) const MAX_COPIES_PER_MACHINE: usize = 8;

/// This module's state on the host: copies started for a message that isn't
/// admitted yet. Until admission reserves their turn they have no busy slot,
/// so the sweep would otherwise take them back in that gap.
#[derive(Default)]
pub(crate) struct AgentInstances {
    admitting: Arc<Mutex<HashSet<(String, ParticipantId)>>>,
}

/// Copies a message started, kept from the sweep until this is dropped
/// (after admission) or handed to `forget_agent_copies` (refused).
#[derive(Default)]
pub(crate) struct NewCopies {
    room: String,
    pub(crate) ids: Vec<ParticipantId>,
    admitting: Option<Arc<Mutex<HashSet<(String, ParticipantId)>>>>,
}

impl std::fmt::Debug for NewCopies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { self.ids.fmt(f) }
}

impl Drop for NewCopies {
    fn drop(&mut self) {
        let Some(admitting) = &self.admitting else { return };
        let mut admitting = admitting.lock().unwrap();
        for id in &self.ids { admitting.remove(&(self.room.clone(), id.clone())); }
    }
}

impl Host {
    /// Copies in every open thread except `except`, whose count the caller
    /// reads under its own room lock.
    fn copies_elsewhere(&self, except: &str) -> usize {
        let handles: Vec<RoomHandle> = self.rooms.lock().unwrap().iter().filter(|(id, _)| id.as_str() != except).map(|(_, h)| h.clone()).collect();
        handles.iter().map(|h| h.checkpoint.lock().unwrap().snapshot.agent_copies.len()).sum()
    }

    /// Build the provider for a planned copy of an agent in `room_id`, or say
    /// why the machine can't run another one. `here` is the room's current
    /// copy count.
    pub(crate) fn build_agent_copy(&self, room_id: &str, kind: apex_core::RoomKind, context: &BuildContext, here: usize, config: ParticipantConfig) -> Result<Arc<dyn apex_core::Participant>, String> {
        if here + self.copies_elsewhere(room_id) >= MAX_COPIES_PER_MACHINE {
            return Err(format!("This machine already runs {MAX_COPIES_PER_MACHINE} agent copies. Wait for one to finish."));
        }
        Ok(apex_adapters::participant_for_room(kind, config, context))
    }

    /// The recipients for a person's message, after starting the copies it
    /// names. Copies start only when the recipients come from the text itself
    /// (`targets` is `None` or what the text resolves to), never on a voice
    /// turn, and never when a caller chose other recipients explicitly. When
    /// copies start, text-derived recipients are resolved again so the
    /// original whose lane the client queued it in (see `preview_targets`)
    /// doesn't also get the message.
    pub(crate) async fn recipients_with_copies(&self, id: &str, handle: &RoomHandle, text: &str, targets: Option<Vec<ParticipantId>>, voice: bool) -> Result<(Option<Vec<ParticipantId>>, NewCopies), String> {
        if voice { return Ok((targets, NewCopies::default())); }
        if let Some(explicit) = &targets {
            let from_text = apex_core::agent_copies::preview_targets(&*handle.room.lock().await, text);
            let same = |a: &[ParticipantId], b: &[ParticipantId]| a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x));
            if !same(explicit, &from_text) { return Ok((targets, NewCopies::default())); }
        }
        let copies = self.add_requested_copies(id, handle, text).await?;
        if copies.ids.is_empty() || targets.is_none() { return Ok((targets, copies)); }
        Ok((Some(handle.runtime.targets(text).await), copies))
    }

    /// Start the copies a person's message names but that don't exist yet
    /// (`@thadious-2` while only Thadious is here). They join the roster
    /// before the message is admitted; `forget_agent_copies` undoes it if the
    /// message is refused. Only in work threads; elsewhere nothing happens.
    pub(crate) async fn add_requested_copies(&self, id: &str, handle: &RoomHandle, text: &str) -> Result<NewCopies, String> {
        let mut room = handle.room.lock().await;
        if !room.kind().is_work() {
            return Ok(NewCopies::default());
        }
        let mut added = Vec::new();
        for word in apex_core::mentioned_words(text) {
            let Some((original, number)) = apex_core::agent_copies::requested_copy(&room, &word) else { continue };
            let planned = apex_core::agent_copies::plan_copy(&room, &original, Some(number))
                .and_then(|config| self.build_agent_copy(id, room.kind(), &handle.context, room.agent_copies().len(), config));
            let participant = match planned {
                Ok(participant) => participant,
                Err(why) => {
                    for copy in &added { room.remove_participant(copy); }
                    return Err(why);
                }
            };
            let copy = participant.config().id.clone();
            if room.add_agent_copy(participant, &original) { added.push(copy); }
        }
        if added.is_empty() {
            return Ok(NewCopies::default());
        }
        if let Err(why) = self.commit_roster(id, handle, &room) {
            for copy in &added { room.remove_participant(copy); }
            return Err(why);
        }
        // Registered under the room lock, which the sweep also takes.
        let admitting = Arc::clone(&self.agent_instances.admitting);
        admitting.lock().unwrap().extend(added.iter().map(|c| (id.to_owned(), c.clone())));
        Ok(NewCopies { room: id.to_owned(), ids: added, admitting: Some(admitting) })
    }

    /// Take back copies `add_requested_copies` made for a message that was
    /// then refused, so no roster entry outlives a failed admission.
    pub(crate) async fn forget_agent_copies(&self, id: &str, handle: &RoomHandle, copies: NewCopies) {
        if copies.ids.is_empty() { return; }
        let mut room = handle.room.lock().await;
        for copy in &copies.ids { room.remove_participant(copy); }
        if let Err(why) = self.commit_removal(id, handle, &room) {
            eprintln!("[apex-deck] could not remove unused agent copies in {id}: {why}");
        }
    }

    /// Whether a copy still has open work: a turn running or queued, a
    /// project folder whose changes haven't folded back, a task branch (so
    /// check failures and review requests still reach it), or a background
    /// command whose result has not reached it yet.
    fn copy_has_open_work(&self, id: &str, handle: &RoomHandle, copy: &ParticipantId, folders: &[crate::bot_copies::BotCopy]) -> bool {
        handle.runtime.participant_slot_busy(copy)
            || folders.iter().any(|f| f.thread == id && f.bot == copy.as_str() && f.state != crate::bot_copies::CopyState::Folded)
            || !matches!(self.task_branches.get(id, copy.as_str()), Ok(None))
            || self.command_wake.has_for(id, copy.as_str())
    }

    /// Remove every copy in `id` with no open work left. Its messages stay in
    /// the transcript under its name; its folders and branches are untouched.
    pub(crate) async fn sweep_agent_copies(&self, id: &str) {
        let Ok(handle) = self.handle(id) else { return };
        if handle.deleted.load(Ordering::SeqCst) { return; }
        let copies: Vec<ParticipantId> = handle.checkpoint.lock().unwrap().snapshot.agent_copies.keys().cloned().collect();
        if copies.is_empty() { return; }
        let data = self.paths.data.clone();
        let folders = tokio::task::spawn_blocking(move || crate::bot_copies::load_copies(&data)).await.unwrap_or_default();
        let Ok(_action) = handle.lock_checkout().await else { return };
        let mut room = handle.room.lock().await;
        let admitting = self.agent_instances.admitting.lock().unwrap().clone();
        let idle: Vec<ParticipantId> = room.agent_copies().keys()
            .filter(|copy| !admitting.contains(&(id.to_owned(), (*copy).clone())))
            .filter(|copy| !self.copy_has_open_work(id, &handle, copy, &folders))
            .filter(|copy| room.participant_holds().get(copy).is_none_or(|hold| hold.queue.is_empty()))
            .cloned().collect();
        if idle.is_empty() { return; }
        for copy in &idle {
            self.computer.revoke(Some(id), Some(copy.as_str()));
            room.remove_participant(copy);
            self.tool_inventory.clear_room_agent(id, copy.as_str());
        }
        if let Err(why) = self.commit_removal(id, &handle, &room) {
            eprintln!("[apex-deck] could not remove finished agent copies in {id}: {why}");
        }
    }

    /// Removing an agent takes its idle copies with it, and is refused while
    /// one of them is working. Returns the copies to remove alongside it.
    pub(crate) fn copies_leaving_with(&self, handle: &RoomHandle, room: &Room, original: &ParticipantId) -> Result<Vec<ParticipantId>, String> {
        let copies: Vec<ParticipantId> = room.agent_copies().iter().filter(|(_, o)| *o == original).map(|(c, _)| c.clone()).collect();
        let configs = room.configs();
        if let Some(busy) = copies.iter().find(|c| handle.runtime.participant_slot_busy(c)) {
            let name = configs.iter().find(|p| &p.id == busy).map(|p| p.display_name.clone()).unwrap_or_else(|| busy.to_string());
            return Err(format!("Stop {name} first."));
        }
        if let Some(held) = copies.iter().find(|c| room.participant_holds().get(c).is_some_and(|hold| !hold.queue.is_empty())) {
            let name = configs.iter().find(|p| &p.id == held).map(|p| p.display_name.clone()).unwrap_or_else(|| held.to_string());
            return Err(format!("{name} has held messages. Send or discard them first."));
        }
        Ok(copies)
    }

    /// The agent a reviewer or builder stands for: a copy's original, or
    /// itself. A copy that already left is still known by its id's form.
    pub(crate) fn agent_family(handle: &RoomHandle, id: &str) -> String {
        if let Some(original) = handle.checkpoint.lock().unwrap().snapshot.agent_copies.get(&ParticipantId::new(id)) {
            return original.to_string();
        }
        apex_core::agent_copies::original_in_copy_id(id).unwrap_or(id).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::Participant;

    fn host(name: &str) -> (Arc<Host>, tokio::runtime::Runtime, PathBuf) {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let data = std::env::temp_dir().join(format!("apex-host-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        (host, runtime, data)
    }

    fn scripted(name: &str, lines: &[&str]) -> ParticipantConfig {
        apex_core::testing::ScriptedParticipant::new(name, lines).config().clone()
    }

    fn roster(host: &Host, room: &str) -> Vec<String> {
        host.handle(room).unwrap().checkpoint.lock().unwrap().snapshot.participants.iter().map(|p| p.display_name.clone()).collect()
    }

    #[test]
    fn a_named_copy_replies_then_leaves_when_its_work_is_done() {
        let (host, runtime, data) = host("named");
        host.room_create("r".into(), vec![scripted("jigga", &["original here"]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        runtime.block_on(host.room_post("r".into(), "@jigga-2 take the second job".into())).unwrap();
        let snapshot = host.handle("r").unwrap().checkpoint.lock().unwrap().snapshot.clone();
        let reply = snapshot.transcript.iter().find(|m| matches!(&m.speaker, apex_core::Speaker::Bot(id) if id.as_str().starts_with("jigga-copy2-"))).expect("the copy replied");
        assert_eq!(reply.text, "original here", "the copy runs the original's settings");
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"], "a copy with no open work is removed");
        assert!(snapshot.agent_copies.is_empty());
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_refused_number_leaves_no_roster_entry() {
        let (host, runtime, data) = host("refused");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let err = runtime.block_on(host.room_post("r".into(), "@jigga-4 go".into())).unwrap_err();
        assert!(err.contains("@jigga-2"), "{err}");
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"]);
        assert!(host.handle("r").unwrap().checkpoint.lock().unwrap().snapshot.transcript.is_empty());
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn idle_copies_go_on_restart_and_with_their_original() {
        let (host, runtime, data) = host("restart");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let added = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2 @jigga-3")).unwrap();
        assert_eq!(added.ids.len(), 2);
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2", "jigga 3"]);
        // Removing the original takes its idle copies.
        runtime.block_on(host.room_remove_participant("r".into(), ParticipantId::new("jigga"))).unwrap();
        assert_eq!(roster(&host, "r"), vec!["null"]);
        assert!(handle.checkpoint.lock().unwrap().snapshot.agent_copies.is_empty());
        drop(handle);

        host.room_create("s".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("s").unwrap();
        runtime.block_on(host.add_requested_copies("s", &handle, "@jigga-2")).unwrap();
        drop(handle);
        host.shutdown(); drop(host);
        let again = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        again.open_saved_room("s").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while roster(&again, "s").len() > 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(roster(&again, "s"), vec!["jigga", "null"], "a copy with no open work goes when the thread opens");
        again.shutdown(); drop(again); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_machine_runs_at_most_eight_copies() {
        let (host, runtime, data) = host("machine-cap");
        for room in ["a", "b", "c"] {
            host.room_create(room.into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        }
        let add = |room: &str, text: &str| runtime.block_on(host.add_requested_copies(room, &host.handle(room).unwrap(), text));
        add("a", "@jigga-2 @jigga-3 @jigga-4 @jigga-5").unwrap();
        add("b", "@null-2 @null-3 @null-4 @null-5").unwrap();
        let err = add("c", "@jigga-2").unwrap_err();
        assert!(err.contains("already runs 8 agent copies"), "{err}");
        assert_eq!(roster(&host, "c"), vec!["jigga", "null"]);
        // Per agent, per thread: four.
        let err = add("a", "@jigga-6").unwrap_err();
        assert!(err.contains("already has 4 copies"), "{err}");
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_copy_stands_for_its_original_in_review() {
        let (host, runtime, data) = host("family");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let added = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2 @jigga-3")).unwrap().ids.clone();
        let (two, three) = (added[0].as_str(), added[1].as_str());
        let family = |id: &str| Host::agent_family(&handle, id);
        // copy→original, original→copy, sibling→sibling: one family each way.
        assert_eq!(family(two), family("jigga"));
        assert_eq!(family("jigga"), family(three));
        assert_eq!(family(two), family(three));
        assert_ne!(family("null"), family(two));
        // Still one family after the copies leave the roster.
        runtime.block_on(host.sweep_agent_copies("r"));
        assert!(handle.checkpoint.lock().unwrap().snapshot.agent_copies.is_empty());
        assert_eq!(family(two), "jigga");
        assert_eq!(family(three), "jigga");
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_sweep_leaves_a_copy_whose_message_is_not_admitted_yet() {
        let (host, runtime, data) = host("admitting");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let pending = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap();
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"], "kept until admission");
        drop(pending);
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"]);
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_copy_stays_while_its_task_branch_is_open() {
        let (host, runtime, data) = host("branch");
        let repo = crate::task_branches::fixture::Repo::new();
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let copy = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap().ids[0].clone();
        host.task_branches.start(&host.paths.data, repo.root(), None, "r", copy.as_str(), "feat/copy-job").unwrap();
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"], "an open branch keeps it");
        host.task_branches.close(&host.paths.data, "r", copy.as_str(), crate::task_branches::Close::Abandoned).unwrap();
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"], "gone once the branch closes");
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_stays_until_its_background_command_result_is_delivered() {
        let (host, runtime, data) = host("command");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let copy = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap().ids[0].clone();
        let request = crate::command_wake::Request {
            room: "r".into(), bot: copy.as_str().into(),
            argv: vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()],
            cwd: std::env::temp_dir().canonicalize().unwrap(), env: vec![],
        };
        let id = runtime.block_on(async { host.command_wake.start(request, |_| {}) }).unwrap().id;
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"], "a running command keeps it");
        // Stopped: the result arrives but wakes nobody; a note delivers it.
        host.command_wake.cancel("r", Some(copy.as_str()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while host.command_wake.pending().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        runtime.block_on(host.sweep_agent_copies("r"));
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"], "an undelivered result keeps it");
        runtime.block_on(host.deliver_command_result(&id));
        assert!(host.command_wake.get(&id).is_none());
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"], "gone once the result is delivered");
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_copy_named_in_a_client_send_gets_the_message_alone() {
        let (host, runtime, data) = host("client-targets");
        host.room_create("r".into(), vec![scripted("jigga", &["from jigga"]), scripted("null", &["from null"])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        // The desktop and phone resolve targets first, before the copy exists.
        let text = "@jigga-2 take this";
        let targets = runtime.block_on(host.room_targets("r".into(), text.into())).unwrap();
        let (resolved, copies) = runtime.block_on(host.recipients_with_copies("r", &handle, text, Some(targets), false)).unwrap();
        assert_eq!(resolved, Some(copies.ids.clone()), "only the new copy, not the untagged fallback");
        drop(copies);
        // An explicit choice of other recipients starts no copy.
        let (resolved, copies) = runtime.block_on(host.recipients_with_copies("r", &handle, "@jigga-3 look", Some(vec![ParticipantId::new("null")]), false)).unwrap();
        assert!(copies.ids.is_empty());
        assert_eq!(resolved, Some(vec![ParticipantId::new("null")]));
        // Voice turns never start copies.
        let (_, copies) = runtime.block_on(host.recipients_with_copies("r", &handle, "@jigga-3 look", None, true)).unwrap();
        assert!(copies.ids.is_empty());
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"]);
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_single_agent_send_naming_a_new_copy_goes_to_the_copy() {
        let (host, runtime, data) = host("hold-post");
        // Null answers untagged messages, so a fallback would reach Null.
        host.room_create("r".into(), vec![scripted("null", &["from null"]), scripted("jigga", &["from jigga"])], RoomOptions::default(), None).unwrap();
        let text = "@jigga-2 take this";
        let lane = runtime.block_on(host.room_targets("r".into(), text.into())).unwrap();
        assert_eq!(lane, vec![ParticipantId::new("jigga")], "a new copy's mention names its original's lane, not the fallback");
        let held = |id: &str, text: &str| apex_core::HeldMessage { id: id.into(), text: text.into(), interactive_answers: None, keep_default: false };
        let receipt = runtime.block_on(host.room_hold_post("r".into(), ParticipantId::new("jigga"), held("m1", text), apex_core::GeneratedUiCapability::Unsupported)).unwrap();
        // The scripted copy answers at once and the sweep may already have
        // removed it, so the receipt, not the live roster, names the copy.
        let copy = receipt["recipients"][0].as_str().unwrap_or_default().to_owned();
        assert!(copy.starts_with("jigga-copy2-") && receipt["recipients"].as_array().unwrap().len() == 1, "the receipt names who really got it: {receipt}");
        // A retry of the same message gets the same receipt and starts nothing.
        let again = runtime.block_on(host.room_hold_post("r".into(), ParticipantId::new("jigga"), held("m1", text), apex_core::GeneratedUiCapability::Unsupported)).unwrap();
        assert_eq!(again["recipients"], receipt["recipients"]);
        // A lane the text doesn't name is the sender's explicit choice: no copy.
        let other = runtime.block_on(host.room_hold_post("r".into(), ParticipantId::new("null"), held("m2", "@jigga-3 look"), apex_core::GeneratedUiCapability::Unsupported)).unwrap();
        assert_eq!(other["recipients"], serde_json::json!(["null"]));
        assert!(host.handle("r").unwrap().checkpoint.lock().unwrap().snapshot.agent_copies.keys().all(|id| id.as_str() == copy), "no second copy");
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
    #[test]
    fn a_paused_original_stays_paused_when_its_copy_is_asked_for() {
        let (host, runtime, data) = host("hold-paused");
        host.room_create("r".into(), vec![scripted("null", &["from null"]), scripted("jigga", &["from jigga"])], RoomOptions::default(), None).unwrap();
        let jigga = ParticipantId::new("jigga");
        runtime.block_on(host.room_hold_pause("r".into(), jigga.clone())).unwrap();
        let held = |id: &str, text: &str| apex_core::HeldMessage { id: id.into(), text: text.into(), interactive_answers: None, keep_default: false };
        let post = |id: &str, text: &str| runtime.block_on(host.room_hold_post("r".into(), jigga.clone(), held(id, text), apex_core::GeneratedUiCapability::Unsupported));
        // Naming the paused original and a new copy can't run the original.
        let both = post("m1", "@jigga @jigga-2 look").unwrap_err();
        assert!(both.contains("paused"), "{both}");
        assert!(host.handle("r").unwrap().checkpoint.lock().unwrap().snapshot.agent_copies.is_empty(), "no copy for a refused message");
        // Only the copy: it starts and answers while the original stays paused.
        let receipt = post("m2", "@jigga-2 look").unwrap();
        let copy = receipt["recipients"][0].as_str().unwrap_or_default();
        assert!(copy.starts_with("jigga-copy2-") && receipt["recipients"].as_array().unwrap().len() == 1, "{receipt}");
        // A retry of an accepted message under an unrelated agent is a reused id.
        let reused = runtime.block_on(host.room_hold_post("r".into(), ParticipantId::new("null"), held("m2", "@jigga-2 look"), apex_core::GeneratedUiCapability::Unsupported)).unwrap_err();
        assert!(reused.contains("reused"), "{reused}");
        // The original's own message still waits in its hold.
        assert_eq!(post("m3", "@jigga later").unwrap()["state"], "held");
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
}
