//! Host subsystem for Deck skills.
//!
//! Currently serves the bundled catalog embedded in `apex-core`; PR 2 extends
//! this module with user-authored skills stored under `<data_dir>/skills`.

use apex_core::deck_skills::{list_skills, SkillSummary};

#[derive(Debug, Default)]
pub struct SkillsSubsystem;

impl SkillsSubsystem {
    pub fn new() -> Self {
        Self
    }

    pub fn list(&self) -> Vec<SkillSummary> {
        list_skills()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use apex_core::testing::ScriptedParticipant;
    use apex_core::{Participant, ParticipantId, Room, RoomOptions};
    use serde_json::json;

    use crate::{Command, Host, HostPaths};

    #[test]
    fn host_commands_list_and_inject_skills_for_one_turn_only() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let data = std::env::temp_dir().join(format!("apex-skills-host-{}-{nonce}", std::process::id()));
        let host = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        let bot = Arc::new(ScriptedParticipant::new("bot", &["first reply", "second reply"]));
        host.room_create("r".into(), vec![bot.config().clone()], RoomOptions::default(), None).unwrap();

        runtime.block_on(async {
            *host.handle("r").unwrap().room.lock().await = Room::new(vec![bot.clone()], RoomOptions::default());

            let listed = host.call(Command::from_json(json!({"cmd": "skills_list", "args": {}})).unwrap()).await.unwrap();
            let arr = listed.as_array().unwrap();
            assert_eq!(arr.len(), 15);
            assert!(arr.iter().any(|item| item["id"] == "ui-101"));

            let post = Command::from_json(json!({
                "cmd": "room_post",
                "args": { "id": "r", "text": "improve the header", "skills": ["ui-101", "stale-skill"] }
            })).unwrap();
            host.call(post).await.unwrap();

            let follow_up = Command::from_json(json!({
                "cmd": "room_post_to",
                "args": { "id": "r", "text": "thanks", "targets": ["bot"] }
            })).unwrap();
            host.call(follow_up).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while host.handle("r").unwrap().runtime.busy() {
                    tokio::task::yield_now().await;
                }
            }).await.unwrap();

            let requests = bot.requests();
            assert_eq!(requests.len(), 2);
            assert!(requests[0].notes.contains("Deck Skill: UI 101 (ui-101)"));
            assert!(!requests[0].notes.contains("stale-skill"));
            assert!(!requests[1].notes.contains("Deck Skill:"));

            let saved = host.store().room("r").unwrap().unwrap();
            assert_eq!(saved.snapshot.transcript[0].skills, vec!["ui-101"]);
            assert_eq!(saved.snapshot.transcript[0].dropped_skills, vec!["stale-skill"]);
            assert!(saved.snapshot.transcript[2].skills.is_empty());
            assert!(ParticipantId::new("bot") == bot.config().id);
        });

        drop(host);
        drop(runtime);
        let _ = std::fs::remove_dir_all(data);
    }
}
