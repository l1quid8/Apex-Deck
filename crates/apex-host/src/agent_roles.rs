//! Agent roles: the optional `roles` the person gave a saved agent. They only
//! suggest who suits a job. Nothing here changes access or blocks anyone.
//!
//! The saved agent is the one record, read afresh each time, so a change
//! applies to the next turn of every thread. Keep the names and order in step
//! with src/agentRoles.ts.
use crate::Host;
use apex_core::{AgentRoles, ParticipantId, RoleLookup, Room};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

const ROLES: [(&str, &str); 4] = [
    ("orchestrator", "Orchestrator"),
    ("designer", "Designer"),
    ("worker", "Worker"),
    ("auditor", "Auditor"),
];

/// Each saved agent's roles by id, in the order above. Agents without one are
/// left out, and anything unknown or malformed is ignored.
fn saved_roles(profiles: &[Value]) -> HashMap<&str, Vec<&'static str>> {
    profiles
        .iter()
        .filter_map(|profile| {
            let id = profile["id"].as_str()?;
            let saved = profile["roles"].as_array()?;
            let held: Vec<_> = ROLES
                .iter()
                .filter(|(key, _)| saved.iter().any(|role| role.as_str() == Some(key)))
                .map(|(_, name)| *name)
                .collect();
            (!held.is_empty()).then_some((id, held))
        })
        .collect()
}

impl Host {
    /// Roles for each of a thread's `members`. A numbered copy has its
    /// original's, and `names` gives the saved agent's id where the thread's
    /// differs. Empty when the saved agents can't be read.
    pub(crate) fn agent_roles<'a>(
        &self,
        room: &str,
        members: impl IntoIterator<Item = &'a ParticipantId>,
        copies: &HashMap<ParticipantId, ParticipantId>,
        names: &HashMap<String, String>,
    ) -> AgentRoles {
        let profiles = self
            .session()
            .ok()
            .flatten()
            .and_then(|session| session.profiles)
            .unwrap_or_default();
        let saved = saved_roles(&profiles);
        if saved.is_empty() {
            return AgentRoles::new();
        }
        let stored = self.store.chat_meta(room).ok().flatten().unwrap_or_default().profiles;
        members
            .into_iter()
            .filter_map(|member| {
                let source = copies.get(member).unwrap_or(member).as_str();
                let profile = names.get(source).or_else(|| stored.get(source)).map_or(source, String::as_str);
                Some((member.clone(), saved.get(profile)?.clone()))
            })
            .collect()
    }

    /// What a thread's room asks as it builds each turn.
    pub(crate) fn role_lookup(self: &Arc<Self>, id: &str) -> RoleLookup {
        let (host, id) = (Arc::downgrade(self), id.to_owned());
        Arc::new(move |room: &Room| {
            let Some(host) = host.upgrade() else { return AgentRoles::new() };
            let members = room.configs();
            host.agent_roles(&id, members.iter().map(|c| &c.id), room.agent_copies(), room.import_profiles())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_roles_drop_unknown_and_malformed_values() {
        let profiles = [
            json!({"id":"a","roles":["auditor","Worker","boss",7,"worker","auditor"]}),
            json!({"id":"b","roles":"auditor"}),
            json!({"id":"c","roles":["master"]}),
            json!({"id":"d"}),
            json!("not an agent"),
        ];
        assert_eq!(saved_roles(&profiles), HashMap::from([("a", vec!["Worker", "Auditor"])]));
    }


    #[test]
    fn a_running_thread_reads_its_saved_agents_roles_as_they_are_now() {
        use apex_core::Participant;
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let data = std::env::temp_dir().join(format!("apex-agent-roles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(crate::HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        let bot = |name: &str| apex_core::testing::ScriptedParticipant::new(name, &["ok"]).config().clone();
        let save = |profiles: &[(&str, Value)]| {
            let revision = host.session_load().unwrap().and_then(|s| s["profileRevision"].as_u64()).unwrap_or(0);
            let profiles: Vec<Value> = profiles.iter().map(|(name, roles)| {
                let mut saved = serde_json::to_value(bot(name)).unwrap();
                saved["roles"] = roles.clone();
                saved
            }).collect();
            host.session_save(json!({"version":1,"profileRevision":revision,"profiles":profiles})).unwrap();
        };
        save(&[("helius", json!(["worker", "boss"])), ("opussy", json!(["auditor", "orchestrator"]))]);
        host.room_create("r".into(), vec![bot("helius"), bot("opussy")], apex_core::RoomOptions::default(), None).unwrap();
        let handle = host.handle("r").unwrap();
        runtime.block_on(host.add_requested_copies("r", &handle, "@helius-2")).unwrap();
        let system = || runtime.block_on(handle.room.lock()).next_steps_request(&ParticipantId::new("opussy")).unwrap().1.system;
        let before = system();
        assert!(before.contains("Roles the person gave agents here: helius (@helius): Worker; opussy (@opussy, you): Orchestrator, Auditor; helius 2 (@helius-2): Worker. "), "{before}");

        save(&[("helius", json!(["designer"])), ("opussy", json!([]))]);
        assert!(system().contains("here: helius (@helius): Designer; helius 2 (@helius-2): Designer. "), "{}", system());

        // Deleted from Agents but still in the thread: no roles.
        save(&[("opussy", json!(["auditor"]))]);
        assert!(system().contains("here: opussy (@opussy, you): Auditor. "), "{}", system());

        // A thread's agent under another id is matched by the thread's saved profile name.
        let (alias, names) = (ParticipantId::new("local-name"), HashMap::from([("local-name".to_owned(), "opussy".to_owned())]));
        assert_eq!(host.agent_roles("r", [&alias], &HashMap::new(), &names), AgentRoles::from([(alias.clone(), vec!["Auditor"])]));

        std::fs::write(data.join("saved-chats-v1").join("session.json"), "{broken").unwrap();
        assert!(!system().contains("Roles the person gave"), "saved agents that cannot be read leave the turn without roles");

        drop(handle);
        host.shutdown(); drop(host); drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
}
