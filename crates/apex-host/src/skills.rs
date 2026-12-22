//! Host subsystem for Deck skills: the person's own skills on disk, and which
//! of them (with the bundled ones) rooms and agents can use.
//!
//! Each skill is a folder, `<data>/skills/<id>/SKILL.md`, with its reference
//! files under `references/`. Folders are read once at start and rewritten
//! whole on save. Everything read back is checked as if a stranger wrote it:
//! a folder that doesn't pass is left alone and reported, never loaded.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use apex_core::deck_skills::{
    is_resource_name, is_user_skill_id, parse_skill_file, render_skill_file, user_skill_id, AgentSkills, Skill, SkillCatalog,
    SkillResource, SKILL_BODY_MAX, SKILL_RESOURCES_MAX, SKILL_RESOURCE_MAX,
};
use serde::{Deserialize, Serialize};

use crate::events::HostEvent;
use crate::Host;

/// The settings key for whether agents may load skills themselves.
pub(crate) const SETTING: &str = "agentsLoadSkills";
/// Most skills a person can keep.
const USER_SKILLS_MAX: usize = 200;
/// Room for the name and description block around the instructions.
const FILE_MAX: usize = SKILL_BODY_MAX + 8 * 1024;

/// On unless the person turned it off.
fn agents_may_load(settings: Option<&serde_json::Value>) -> bool {
    settings.and_then(|s| s[SETTING].as_bool()).unwrap_or(true)
}

/// A skill as the editor holds it: the instructions without the title line.
#[derive(schemars::JsonSchema, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInput {
    pub title: String,
    pub description: String,
    pub instructions: String,
    #[serde(default)]
    pub resources: Vec<SkillResource>,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl SkillInput {
    /// The stored form under `id`, checked.
    pub(crate) fn into_skill(self, id: String) -> Result<Skill, String> {
        let title = one_line(&self.title);
        let text = self.instructions.replace("\r\n", "\n");
        let mut text = text.trim();
        // Text pasted from another skill often brings its own title line.
        if let Some(rest) = text.strip_prefix("# ") {
            text = rest.split_once('\n').map_or("", |(_, rest)| rest).trim_start();
        }
        let resources = self.resources.into_iter().map(|r| SkillResource { text: r.text.replace("\r\n", "\n"), ..r }).collect();
        let skill = Skill { id, description: one_line(&self.description), body: format!("# {title}\n\n{text}"), title, resources };
        skill.validate()?;
        Ok(skill)
    }
}

/// A folder that isn't a usable skill, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedSkill {
    pub folder: String,
    pub why: String,
}

#[derive(Debug)]
pub struct SkillsSubsystem {
    dir: PathBuf,
    agents: AgentSkills,
    skipped: Mutex<Vec<SkippedSkill>>,
    /// One change to the folder at a time.
    write: Mutex<()>,
}

impl SkillsSubsystem {
    pub fn open(data: &Path, settings: Option<&serde_json::Value>) -> Self {
        let dir = data.join("skills");
        finish_interrupted(&dir);
        let (skills, skipped) = read_all(&dir);
        let catalog = SkillCatalog::default();
        catalog.set_user(skills);
        Self { dir, agents: AgentSkills::new(catalog, agents_may_load(settings)), skipped: Mutex::new(skipped), write: Mutex::default() }
    }

    pub fn catalog(&self) -> SkillCatalog {
        self.agents.catalog.clone()
    }

    pub fn for_agents(&self) -> AgentSkills {
        self.agents.clone()
    }

    pub(crate) fn follow_settings(&self, settings: &serde_json::Value) {
        self.agents.set_allowed(agents_may_load(Some(settings)));
    }

    /// Every skill's summary, with whether it is the person's own.
    pub fn list(&self) -> serde_json::Value {
        let skills: Vec<_> = self.agents.catalog.list().into_iter().map(|s| {
            serde_json::json!({ "mine": is_user_skill_id(&s.id), "id": s.id, "title": s.title, "description": s.description })
        }).collect();
        serde_json::json!({ "skills": skills, "skipped": *self.skipped.lock().unwrap(), "agentsLoad": self.agents.allowed() })
    }

    pub fn read(&self, id: &str) -> Result<Skill, String> {
        self.agents.catalog.find(id).ok_or_else(|| "That skill no longer exists.".into())
    }

    /// Save a new skill, or with `id` replace one of the person's own.
    pub fn save(&self, id: Option<String>, input: SkillInput) -> Result<Skill, String> {
        let _write = self.write.lock().unwrap();
        let mut all = self.agents.catalog.user_skills();
        let id = match id {
            Some(id) if all.iter().any(|s| s.id == id) => id,
            Some(id) if is_user_skill_id(&id) => return Err("That skill was deleted. Save it as a new one instead.".into()),
            Some(_) => return Err("Built-in skills can't be changed. Duplicate it and edit the copy.".into()),
            None if all.len() >= USER_SKILLS_MAX => return Err(format!("You can keep up to {USER_SKILLS_MAX} skills. Delete one first.")),
            // A folder that was skipped still owns its name.
            None => user_skill_id(&input.title, |id| self.dir.join(id).symlink_metadata().is_ok()),
        };
        let skill = input.into_skill(id)?;
        self.store(&skill).map_err(|e| format!("Couldn't save the skill: {e}"))?;
        all.retain(|s| s.id != skill.id);
        all.push(skill.clone());
        self.agents.catalog.set_user(all);
        Ok(skill)
    }

    /// Write the whole folder beside the old one, then swap them.
    fn store(&self, skill: &Skill) -> std::io::Result<()> {
        let (next, old, live) = (self.dir.join(format!(".new-{}", skill.id)), self.dir.join(format!(".old-{}", skill.id)), self.dir.join(&skill.id));
        std::fs::create_dir_all(&self.dir)?;
        remove(&next)?;
        remove(&old)?;
        std::fs::create_dir(&next)?;
        let written = (|| {
            write_synced(&next.join("SKILL.md"), &render_skill_file(skill))?;
            if !skill.resources.is_empty() {
                let references = next.join("references");
                std::fs::create_dir(&references)?;
                for resource in &skill.resources {
                    write_synced(&references.join(&resource.name), &resource.text)?;
                }
            }
            if live.symlink_metadata().is_ok() {
                std::fs::rename(&live, &old)?;
            }
            std::fs::rename(&next, &live).inspect_err(|_| {
                let _ = std::fs::rename(&old, &live);
            })
        })();
        let _ = remove(if written.is_ok() { &old } else { &next });
        written
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let _write = self.write.lock().unwrap();
        let mut all = self.agents.catalog.user_skills();
        if !all.iter().any(|s| s.id == id) {
            return Err(if is_user_skill_id(id) { "That skill was already deleted." } else { "Built-in skills can't be deleted." }.into());
        }
        let (live, old, gone) = (self.dir.join(id), self.dir.join(format!(".old-{id}")), self.dir.join(format!(".del-{id}")));
        // A copy left by an earlier save would come back at the next start.
        // The rename makes the rest all or nothing.
        remove(&old).and_then(|_| remove(&gone)).and_then(|_| match std::fs::rename(&live, &gone) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            moved => moved,
        }).map_err(|e| format!("Couldn't delete the skill: {e}"))?;
        let _ = remove(&gone);
        all.retain(|s| s.id != id);
        self.agents.catalog.set_user(all);
        Ok(())
    }

    /// Copy a skill's folder into `downloads` under an unused name.
    pub fn export(&self, id: &str, downloads: &Path) -> Result<PathBuf, String> {
        let skill = self.read(id)?;
        let fail = |e: std::io::Error| format!("Couldn't export the skill: {e}");
        for number in 1..1000 {
            let target = downloads.join(if number == 1 { skill.id.clone() } else { format!("{} ({number})", skill.id) });
            match std::fs::create_dir(&target) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                made => made.map_err(fail)?,
            }
            std::fs::write(target.join("SKILL.md"), render_skill_file(&skill)).map_err(fail)?;
            if !skill.resources.is_empty() {
                let references = target.join("references");
                std::fs::create_dir(&references).map_err(fail)?;
                for resource in &skill.resources {
                    std::fs::write(references.join(&resource.name), &resource.text).map_err(fail)?;
                }
            }
            return Ok(target);
        }
        Err("There are too many exports of this skill in Downloads already.".into())
    }
}

fn write_synced(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Remove a folder, or only the link when it is one. Missing is fine.
fn remove(path: &Path) -> std::io::Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        // `remove_dir_all` doesn't follow links, at the top or inside.
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path)),
    }
}

/// Settle a save that stopped between its two renames: the previous version
/// comes back if nothing replaced it.
fn finish_interrupted(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_prefix(".old-").filter(|id| is_user_skill_id(id)) {
            let live = dir.join(id);
            let _ = if live.symlink_metadata().is_ok() { remove(&entry.path()) } else { std::fs::rename(entry.path(), live) };
        } else if name.strip_prefix(".new-").or_else(|| name.strip_prefix(".del-")).is_some_and(is_user_skill_id) {
            let _ = remove(&entry.path());
        }
    }
}

fn read_all(dir: &Path) -> (Vec<Skill>, Vec<SkippedSkill>) {
    let (mut skills, mut skipped) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else { return (skills, skipped) };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let folder = entry.file_name().to_string_lossy().into_owned();
        // Finder and Explorer leave files like .DS_Store behind.
        if folder.starts_with('.') {
            continue;
        }
        let read = if skills.len() >= USER_SKILLS_MAX { Err(format!("Only the first {USER_SKILLS_MAX} skills are loaded.")) } else { read_one(&entry.path(), &folder) };
        match read {
            Ok(skill) => skills.push(skill),
            Err(why) => {
                eprintln!("[apex-deck] skipped skill folder {folder:?}: {why}");
                skipped.push(SkippedSkill { folder, why });
            }
        }
    }
    (skills, skipped)
}

fn read_one(path: &Path, id: &str) -> Result<Skill, String> {
    let is_dir = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_dir());
    if !is_user_skill_id(id) || !is_dir(path) {
        return Err("This isn't a skill Deck saved. Import it in Settings.".into());
    }
    let mut skill = parse_skill_file(id, &read_text(&path.join("SKILL.md"), FILE_MAX)?)?;
    let references = path.join("references");
    if references.symlink_metadata().is_ok() {
        if !is_dir(&references) {
            return Err("Its references folder is a link or a file.".into());
        }
        let entries = std::fs::read_dir(&references).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if !is_resource_name(&name) || skill.resources.len() >= SKILL_RESOURCES_MAX {
                return Err("Its references folder has too many files, or one with an unusable name.".into());
            }
            let text = read_text(&entry.path(), SKILL_RESOURCE_MAX)?;
            skill.resources.push(SkillResource { name, text });
        }
        skill.resources.sort_by(|a, b| a.name.cmp(&b.name));
    }
    skill.validate()?;
    Ok(skill)
}

/// A small regular text file. Links are refused, so a skill can't show a
/// model some other file.
fn read_text(path: &Path, max: usize) -> Result<String, String> {
    use std::io::Read;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let meta = path.symlink_metadata().map_err(|_| format!("{name} is missing."))?;
    if !meta.is_file() {
        return Err(format!("{name} is a link or a folder."));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(max as u64 + 1).read_to_end(&mut bytes)).map_err(|e| format!("{name}: {e}"))?;
    if bytes.len() > max {
        return Err(format!("{name} is too large."));
    }
    String::from_utf8(bytes).map_err(|_| format!("{name} isn't text."))
}

impl Host {
    pub fn skill_save(&self, id: Option<String>, skill: SkillInput) -> Result<Skill, String> {
        let saved = self.skills.save(id, skill)?;
        self.emit(HostEvent::SkillsChanged {});
        Ok(saved)
    }

    pub fn skill_delete(&self, id: &str) -> Result<(), String> {
        self.skills.delete(id)?;
        self.emit(HostEvent::SkillsChanged {});
        Ok(())
    }

    /// Copy a skill to the Downloads folder. Returns where it went.
    pub fn skill_export(&self, id: &str) -> Result<String, String> {
        let downloads = self.downloads_dir().ok_or("Could not find the Downloads folder")?;
        Ok(self.skills.export(id, &downloads)?.to_string_lossy().into_owned())
    }

    /// Patch this one machine preference without overwriting other clients' settings.
    pub fn settings_skills_set(&self, agents_load: bool) -> Result<serde_json::Value, String> {
        self.admin_edit_settings(|settings| {
            settings[SETTING] = serde_json::json!(agents_load);
            Ok(())
        })?;
        self.emit(HostEvent::SkillsChanged {});
        Ok(serde_json::json!({ "agentsLoad": agents_load }))
    }

    /// `"$APEX_DECK_BIN" skill`: one skill lookup by an agent working in
    /// `room`, for agents whose own tools can't carry it.
    pub fn agent_skill(&self, room: &str, bot: &str, tool: &str, args: &serde_json::Value) -> Result<String, String> {
        self.check_full_agent(room, bot, "Only an agent that is working in this thread can look up skills.", "Looking up skills this way needs Full access, outside Plan mode.")?;
        self.skills.for_agents().call(tool, args)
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

            let listed = host.call(Command::from_json(json!({ "cmd": "skills_list" })).unwrap()).await.unwrap();
            assert_eq!(listed["skills"].as_array().unwrap().len(), 15);
            assert_eq!(listed["agentsLoad"], true);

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

    fn input(title: &str) -> super::SkillInput {
        super::SkillInput { title: title.into(), description: "Calm screens".into(), instructions: "Use one accent.".into(), resources: vec![] }
    }

    #[test]
    fn a_saved_skill_survives_a_restart_and_can_be_changed_exported_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let skills = super::SkillsSubsystem::open(dir.path(), None);
        let mut draft = input("iOS like Apple");
        draft.resources.push(apex_core::deck_skills::SkillResource { name: "tokens.md".into(), text: "a\r\nb".into() });
        let saved = skills.save(None, draft).unwrap();
        assert_eq!(saved.id, "my-ios-like-apple");
        assert_eq!(saved.body, "# iOS like Apple\n\nUse one accent.");
        assert_eq!(skills.save(None, input("iOS like Apple")).unwrap().id, "my-ios-like-apple-2");

        let skills = super::SkillsSubsystem::open(dir.path(), None);
        assert_eq!(skills.read("my-ios-like-apple").unwrap(), saved);
        assert_eq!(saved.resources[0].text, "a\nb");

        // Changing the title keeps the ID, so saved messages still point to it.
        let renamed = skills.save(Some(saved.id.clone()), super::SkillInput { instructions: "# Pasted title\n\nNew text".into(), ..input("Calm") }).unwrap();
        assert_eq!((renamed.id.as_str(), renamed.body.as_str()), ("my-ios-like-apple", "# Calm\n\nNew text"));
        assert!(!dir.path().join("skills/my-ios-like-apple/references").exists());

        let downloads = dir.path().join("downloads");
        std::fs::create_dir(&downloads).unwrap();
        assert!(skills.export("ui-101", &downloads).unwrap().join("SKILL.md").is_file());
        assert!(skills.export("ui-101", &downloads).unwrap().ends_with("ui-101 (2)"));

        assert!(skills.save(Some("ui-101".into()), input("x")).unwrap_err().contains("Duplicate"));
        assert!(skills.delete("ui-101").is_err());
        assert!(skills.delete("../downloads").is_err());
        std::fs::create_dir(dir.path().join("skills/.old-my-ios-like-apple")).unwrap();
        skills.delete("my-ios-like-apple").unwrap();
        assert_eq!(std::fs::read_dir(dir.path().join("skills")).unwrap().count(), 1, "nothing is left to come back");
        assert!(skills.save(Some("my-ios-like-apple".into()), input("x")).unwrap_err().contains("deleted"));
        assert_eq!(super::SkillsSubsystem::open(dir.path(), None).catalog().user_skills().len(), 1);
    }

    #[test]
    fn folders_deck_did_not_write_are_reported_and_an_interrupted_save_is_undone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("skills");
        let skills = super::SkillsSubsystem::open(dir.path(), None);
        skills.save(None, input("Good")).unwrap();
        skills.save(None, input("Half")).unwrap();
        std::fs::rename(root.join("my-half"), root.join(".old-my-half")).unwrap();
        std::fs::create_dir(root.join(".new-my-half")).unwrap();
        std::fs::create_dir(root.join(".del-my-deleted")).unwrap();
        for (folder, text) in [("ui-101", "---\nname: ui-101\ndescription: x\n---\n# X\n\nshadow"), ("my-extra", "---\nname: my-extra\ndescription: x\nallowed-tools: Bash\n---\n# X\n\ny")] {
            std::fs::create_dir(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("SKILL.md"), text).unwrap();
        }
        std::fs::create_dir(root.join("my-empty")).unwrap();
        #[cfg(unix)]
        {
            std::fs::create_dir(root.join("my-link")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", root.join("my-link/SKILL.md")).unwrap();
        }
        let skills = super::SkillsSubsystem::open(dir.path(), None);
        let ids: Vec<_> = skills.catalog().user_skills().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["my-good", "my-half"]);
        assert!(!root.join(".new-my-half").exists() && !root.join(".del-my-deleted").exists());
        assert_eq!(skills.list()["skipped"].as_array().unwrap().len(), if cfg!(unix) { 4 } else { 3 });
        assert!(root.join("my-extra").exists(), "a folder Deck can't read is left alone");
        // Its name stays taken, so a save can't overwrite it.
        assert_eq!(skills.save(None, input("Extra")).unwrap().id, "my-extra-2");
    }

    #[test]
    fn a_persons_skill_reaches_the_turn_and_agents_until_it_is_turned_off() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let host = Host::new(HostPaths { data: dir.path().to_path_buf(), downloads: None }, runtime.handle().clone());
        let bot = Arc::new(ScriptedParticipant::new("bot", &["first", "second"]));
        host.room_create("r".into(), vec![bot.config().clone()], RoomOptions::default(), None).unwrap();
        runtime.block_on(async {
            let call = |value| { let host = Arc::clone(&host); Box::pin(async move { host.call(Command::from_json(value).unwrap()).await }) };
            *host.handle("r").unwrap().room.lock().await = Room::new(vec![bot.clone()], RoomOptions::default()).with_skills(host.skills.catalog());
            // Saved after the room was opened: rooms share the live catalog.
            let saved = call(json!({ "cmd": "skill_save", "args": { "skill": { "title": "Quiet", "description": "Calm", "instructions": "Whisper it." } } })).await.unwrap();
            assert_eq!(saved["id"], "my-quiet");
            call(json!({ "cmd": "room_post", "args": { "id": "r", "text": "go", "skills": ["my-quiet"] } })).await.unwrap();
            call(json!({ "cmd": "room_post_to", "args": { "id": "r", "text": "again", "targets": ["bot"] } })).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while host.handle("r").unwrap().runtime.busy() { tokio::task::yield_now().await; }
            }).await.unwrap();
            assert!(bot.requests()[0].notes.contains("Whisper it."));
            assert!(!bot.requests()[1].notes.contains("Whisper it."));

            let ask = json!({ "cmd": "agent_skill", "args": { "room": "r", "bot": "bot", "tool": "load_skill", "args": { "id": "my-quiet" } } });
            assert!(call(ask).await.unwrap_err().contains("working"), "an idle agent can't ask");
            assert!(host.skills.for_agents().call("load_skill", &json!({ "id": "my-quiet" })).unwrap().contains("Whisper it."));
            call(json!({ "cmd": "settings_skills_set", "args": { "agentsLoad": false } })).await.unwrap();
            assert!(host.skills.for_agents().call("search_skills", &json!({})).is_err());
            // An older client's whole-settings save doesn't turn it back on.
            call(json!({ "cmd": "settings_save", "args": { "settings": {} } })).await.unwrap();
            assert!(!host.skills.for_agents().allowed());
        });
        drop(host);
        drop(runtime);
    }
}
