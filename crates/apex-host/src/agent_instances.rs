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
pub(crate) const MAX_COPIES_PER_MACHINE: usize = 20;

/// The settings key for this machine's copy preference (src/AgentCopiesControl.tsx).
pub(crate) const SETTING: &str = "agentCopies";

/// Whether new copies may start on this machine, and how many each agent may
/// have in one thread. Saved in settings.json as
/// `{"agentCopies": {"enabled": true, "maxPerAgent": 4}}`. Turning copies off
/// stops only new ones; copies already working finish or are dismissed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopyPolicy {
    pub(crate) enabled: bool,
    pub(crate) max_per_agent: usize,
}

impl Default for CopyPolicy {
    fn default() -> Self { Self { enabled: true, max_per_agent: apex_core::agent_copies::DEFAULT_COPIES_PER_AGENT } }
}

impl CopyPolicy {
    /// Read from saved settings; anything missing or out of range falls back.
    pub(crate) fn from_settings(settings: Option<&serde_json::Value>) -> Self {
        let saved = settings.and_then(|s| s.get(SETTING));
        let default = Self::default();
        let enabled = saved.and_then(|s| s.get("enabled")).and_then(|v| v.as_bool()).unwrap_or(default.enabled);
        let max_per_agent = saved.and_then(|s| s.get("maxPerAgent")).and_then(|v| v.as_u64())
            .filter(|n| (1..=apex_core::agent_copies::MAX_COPIES_PER_AGENT as u64).contains(n))
            .map(|n| n as usize).unwrap_or(default.max_per_agent);
        Self { enabled, max_per_agent }
    }

    pub(crate) fn to_value(self) -> serde_json::Value {
        serde_json::json!({ "enabled": self.enabled, "maxPerAgent": self.max_per_agent })
    }
}

/// This module's state on the host: the machine's copy policy, and copies
/// started for a message that isn't admitted yet. Until admission reserves
/// their turn they have no busy slot, so the sweep would otherwise take them
/// back in that gap.
#[derive(Default)]
pub(crate) struct AgentInstances {
    admitting: Arc<Mutex<HashSet<(String, ParticipantId)>>>,
    policy: Mutex<CopyPolicy>,
}

impl AgentInstances {
    pub(crate) fn new(settings: Option<&serde_json::Value>) -> Self {
        Self { policy: Mutex::new(CopyPolicy::from_settings(settings)), ..Default::default() }
    }

    pub(crate) fn policy(&self) -> CopyPolicy { *self.policy.lock().unwrap() }

    /// Follow a settings save, whichever client made it.
    pub(crate) fn follow_settings(&self, settings: &serde_json::Value) {
        *self.policy.lock().unwrap() = CopyPolicy::from_settings(Some(settings));
    }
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
    /// Turn new copies on or off and set the per-agent limit (1 to 20), without
    /// overwriting other clients' settings.
    pub fn settings_agent_copies_set(&self, enabled: bool, max_per_agent: usize) -> Result<serde_json::Value, String> {
        if !(1..=apex_core::agent_copies::MAX_COPIES_PER_AGENT).contains(&max_per_agent) {
            return Err(format!("Choose 1 to {} copies per agent.", apex_core::agent_copies::MAX_COPIES_PER_AGENT));
        }
        let policy = CopyPolicy { enabled, max_per_agent };
        let _write = self.settings_write.lock().unwrap();
        let mut settings = self.settings_load()?.unwrap_or_else(|| serde_json::json!({}));
        settings[SETTING] = policy.to_value();
        self.save_settings_locked(settings)?;
        Ok(policy.to_value())
    }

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
        let policy = self.agent_instances.policy();
        if !policy.enabled && !apex_core::agent_copies::requested_originals(&room, text).is_empty() {
            return Err("Agent copies are off on this machine. Turn them on in Settings.".into());
        }
        let mut added = Vec::new();
        for word in apex_core::mentioned_words(text) {
            let Some((original, number)) = apex_core::agent_copies::requested_copy(&room, &word) else { continue };
            let planned = apex_core::agent_copies::plan_copy_limited(&room, &original, Some(number), policy.max_per_agent)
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

    /// The person's ✕ on a copy's row: stop its turn if it is working, then
    /// take it out of the thread. Its messages stay under its name; its task
    /// branch, pull request and folders are left exactly as they are, so
    /// nothing it made is lost. Only copies can be dismissed this way; a
    /// permanent agent goes through `room_remove_participant`.
    pub async fn room_dismiss_agent_copy(&self, id: String, copy: ParticipantId) -> Result<(), String> {
        let handle = self.handle(&id)?;
        if !handle.checkpoint.lock().unwrap().snapshot.agent_copies.contains_key(&copy) {
            return Err("Only an agent copy can be dismissed. Remove the agent from the thread instead.".into());
        }
        if self.runner_uses_worker(&id, copy.as_str())? {
            return Err("This copy is working on a run; pause the run first.".into());
        }
        // Stop only this copy: unlike Stop on the thread, nothing else pauses.
        if self.command_wake.cancel(&id, Some(copy.as_str())) > 0 {
            self.background_commands_changed(&id);
        }
        self.computer.revoke(Some(&id), Some(copy.as_str()));
        handle.observation_revision.fetch_add(1, Ordering::SeqCst);
        handle.context.retire_sessions(Some(&copy));
        handle.runtime.stop(Some(&copy));
        handle.approvals.reject_for(&copy);
        // Remove it only after its turn has unwound, so a reply that is still
        // finishing can't save it back into the roster.
        let stopping = handle.runtime.wait_for_participant_slot(&copy);
        let name = || handle.checkpoint.lock().unwrap().snapshot.participants.iter().find(|p| p.id == copy).map(|p| p.display_name.clone()).unwrap_or_else(|| "This copy".into());
        if tokio::time::timeout(std::time::Duration::from_secs(15), stopping).await.is_err() {
            return Err(format!("{} is still stopping. Try again in a moment.", name()));
        }
        let _action = handle.lock_checkout().await?;
        let mut room = handle.room.lock().await;
        // The sweep may already have taken it once its turn ended.
        if !room.is_agent_copy(&copy) { return Ok(()); }
        if handle.runtime.participant_slot_busy(&copy) {
            return Err(format!("{} started another turn. Try again.", name()));
        }
        handle.observation_revision.fetch_add(1, Ordering::SeqCst);
        room.remove_participant(&copy);
        self.tool_inventory.clear_room_agent(&id, copy.as_str());
        self.commit_removal(&id, &handle, &room)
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
        assert_eq!(snapshot.former_participants[0].display_name, "jigga 2");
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
    fn the_machine_runs_at_most_twenty_copies() {
        let (host, runtime, data) = host("machine-cap");
        for room in ["a", "b"] {
            host.room_create(room.into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        }
        let add = |room: &str, text: &str| runtime.block_on(host.add_requested_copies(room, &host.handle(room).unwrap(), text));
        let copies = |name: &str, numbers: std::ops::RangeInclusive<usize>| numbers.map(|n| format!("@{name}-{n}")).collect::<Vec<_>>().join(" ");
        // A machine that never changed the setting still gives four per agent.
        let err = add("a", &copies("jigga", 2..=6)).unwrap_err();
        assert!(err.contains("already has 4 copies"), "{err}");
        assert_eq!(roster(&host, "a"), vec!["jigga", "null"]);
        host.settings_agent_copies_set(true, 20).unwrap();
        assert_eq!(add("a", &copies("jigga", 2..=21)).unwrap().ids.len(), 20);
        let err = add("b", "@null-2").unwrap_err();
        assert!(err.contains("already runs 20 agent copies"), "{err}");
        assert_eq!(roster(&host, "b"), vec!["jigga", "null"]);
        let err = add("a", "@jigga-22").unwrap_err();
        assert!(err.contains("already has 20 copies"), "{err}");
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_copies_setting_is_saved_followed_and_kept_by_whole_saves() {
        let (host, runtime, data) = host("setting");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        assert_eq!(host.agent_instances.policy(), CopyPolicy::default());
        assert!(host.settings_agent_copies_set(true, 0).is_err());
        assert!(host.settings_agent_copies_set(true, 21).is_err());
        assert_eq!(host.settings_agent_copies_set(true, 20).unwrap(), serde_json::json!({"enabled": true, "maxPerAgent": 20}));
        assert_eq!(host.settings_agent_copies_set(true, 1).unwrap(), serde_json::json!({"enabled": true, "maxPerAgent": 1}));
        runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap();
        let err = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-3")).unwrap_err();
        assert!(err.contains("already has 1 copy"), "{err}");
        // A whole-file save from a client that doesn't know the key keeps it.
        host.settings_save(serde_json::json!({"theme": "dark"})).unwrap();
        assert_eq!(host.settings_load().unwrap().unwrap()[SETTING]["maxPerAgent"], 1);
        host.settings_agent_copies_set(false, 4).unwrap();
        let err = runtime.block_on(host.add_requested_copies("r", &handle, "@null-2")).unwrap_err();
        assert!(err.contains("off on this machine"), "{err}");
        assert_eq!(roster(&host, "r"), vec!["jigga", "null", "jigga 2"], "off stops new copies, not running ones");
        // A plain message still goes through while copies are off.
        assert!(runtime.block_on(host.add_requested_copies("r", &handle, "@null hi")).unwrap().ids.is_empty());
        drop(handle);
        host.shutdown(); drop(host);
        let again = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        assert_eq!(again.agent_instances.policy(), CopyPolicy { enabled: false, max_per_agent: 4 }, "read back on start");
        again.shutdown(); drop(again); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn dismissing_a_copy_keeps_its_branch_and_refuses_permanent_agents() {
        let (host, runtime, data) = host("dismiss");
        let repo = crate::task_branches::fixture::Repo::new();
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let copy = runtime.block_on(host.add_requested_copies("r", &handle, "@jigga-2")).unwrap().ids[0].clone();
        host.task_branches.start(&host.paths.data, repo.root(), None, "r", copy.as_str(), "feat/copy-job", None).unwrap();
        let err = runtime.block_on(host.room_dismiss_agent_copy("r".into(), ParticipantId::new("jigga"))).unwrap_err();
        assert!(err.contains("Only an agent copy"), "{err}");
        runtime.block_on(host.room_dismiss_agent_copy("r".into(), copy.clone())).unwrap();
        assert_eq!(roster(&host, "r"), vec!["jigga", "null"]);
        assert!(handle.checkpoint.lock().unwrap().snapshot.agent_copies.is_empty());
        let branch = host.task_branches.get("r", copy.as_str()).unwrap().expect("the branch stays");
        assert_eq!(branch.branch, "feat/copy-job");
        assert!(branch.path.exists(), "its folder stays");
        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[test]
    fn a_working_copy_is_stopped_then_dismissed_and_does_not_come_back() {
        let (host, runtime, data) = host("dismiss-busy");
        host.room_create("r".into(), vec![scripted("jigga", &[]), scripted("null", &[])], RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        let mut config = scripted("jigga", &[]);
        config.backend = apex_core::Backend::Cli { program: "/bin/sh".into(), args: vec!["-c".into(), "sleep 30".into()] };
        let room = handle.room.clone();
        runtime.block_on(async {
            let mut room = room.lock().await;
            let copy = apex_core::agent_copies::plan_copy(&room, &ParticipantId::new("jigga"), None).unwrap();
            let copy = ParticipantConfig { backend: config.backend.clone(), ..copy };
            let participant = apex_adapters::participant_for_room(room.kind(), copy, &handle.context);
            assert!(room.add_agent_copy(participant, &ParticipantId::new("jigga")));
            host.commit_roster("r", &handle, &room).unwrap();
        });
        let copy = handle.checkpoint.lock().unwrap().snapshot.agent_copies.keys().next().unwrap().clone();
        let posting = { let host = host.clone(); runtime.spawn(async move { host.room_post("r".into(), "@jigga-2 wait".into()).await }) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !handle.runtime.participant_slot_busy(&copy) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(handle.runtime.participant_slot_busy(&copy), "the copy is working");
        runtime.block_on(host.room_dismiss_agent_copy("r".into(), copy.clone())).unwrap();
        let _ = runtime.block_on(posting);
        runtime.block_on(host.sweep_agent_copies("r"));
        let snapshot = handle.checkpoint.lock().unwrap().snapshot.clone();
        assert!(snapshot.participants.iter().all(|p| p.id != copy), "not saved back after its turn unwound");
        assert!(snapshot.agent_copies.is_empty());
        drop(handle);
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
        host.task_branches.start(&host.paths.data, repo.root(), None, "r", copy.as_str(), "feat/copy-job", None).unwrap();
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
        let held = |id: &str, text: &str| apex_core::HeldMessage { id: id.into(), text: text.into(), interactive_answers: None, keep_default: false, skills: vec![] };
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
        let held = |id: &str, text: &str| apex_core::HeldMessage { id: id.into(), text: text.into(), interactive_answers: None, keep_default: false, skills: vec![] };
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
