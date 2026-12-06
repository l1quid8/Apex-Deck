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

/// Copies existing at once on this machine, across every open thread.
pub(crate) const MAX_COPIES_PER_MACHINE: usize = 8;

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

    /// Start the copies a person's message names but that don't exist yet
    /// (`@thadious-2` while only Thadious is here). They join the roster
    /// before the message is admitted; `forget_agent_copies` undoes it if the
    /// message is refused. Only in work threads; elsewhere nothing happens.
    pub(crate) async fn add_requested_copies(&self, id: &str, handle: &RoomHandle, text: &str) -> Result<Vec<ParticipantId>, String> {
        let mut room = handle.room.lock().await;
        if !room.kind().is_work() {
            return Ok(Vec::new());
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
            return Ok(added);
        }
        if let Err(why) = self.commit_roster(id, handle, &room) {
            for copy in &added { room.remove_participant(copy); }
            return Err(why);
        }
        Ok(added)
    }

    /// Take back copies `add_requested_copies` made for a message that was
    /// then refused, so no roster entry outlives a failed admission.
    pub(crate) async fn forget_agent_copies(&self, id: &str, handle: &RoomHandle, copies: &[ParticipantId]) {
        if copies.is_empty() { return; }
        let mut room = handle.room.lock().await;
        for copy in copies { room.remove_participant(copy); }
        if let Err(why) = self.commit_removal(id, handle, &room) {
            eprintln!("[apex-deck] could not remove unused agent copies in {id}: {why}");
        }
    }

    /// Whether a copy still has open work: a turn running or queued, a
    /// project folder whose changes haven't folded back, or a task branch
    /// (so check failures and review requests still reach it).
    fn copy_has_open_work(&self, id: &str, handle: &RoomHandle, copy: &ParticipantId, folders: &[crate::bot_copies::BotCopy]) -> bool {
        handle.runtime.participant_slot_busy(copy)
            || folders.iter().any(|f| f.thread == id && f.bot == copy.as_str() && f.state != crate::bot_copies::CopyState::Folded)
            || !matches!(self.task_branches.get(id, copy.as_str()), Ok(None))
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
        let idle: Vec<ParticipantId> = room.agent_copies().keys()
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
        Ok(copies)
    }

    /// The agent a reviewer or builder stands for: a copy's original, or itself.
    pub(crate) fn agent_family(handle: &RoomHandle, id: &str) -> String {
        handle.checkpoint.lock().unwrap().snapshot.agent_copies.get(&ParticipantId::new(id)).map(|o| o.to_string()).unwrap_or_else(|| id.to_owned())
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
        assert_eq!(added.len(), 2);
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
        let added = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap();
        assert_eq!(Host::agent_family(&handle, added[0].as_str()), "jigga");
        assert_eq!(Host::agent_family(&handle, "jigga"), "jigga");
        assert_eq!(Host::agent_family(&handle, "null"), "null");
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
}
