use super::*;
use crate::personal::{now, EventState, PersonalDocument};
use crate::personal_worker::WorkerTools;

fn prepare(f: &mut Fixture) {
    f.assistant.events.clear();
    f.host
        .store()
        .save_personal(&PersonalDocument {
            version: 1,
            assistants: vec![f.assistant.clone()],
            extra: Default::default(),
        })
        .unwrap();
    f.host
        .chat_update_meta("qa".into(), Some("Installer QA".into()), None, None)
        .unwrap();
}

fn standalone(name: &str) -> Fixture {
    let mut f = Fixture::new(name);
    let mut room = f.host.store().room("qa").unwrap().unwrap();
    room.snapshot.kind = apex_core::RoomKind::Chat;
    room.cwd = None;
    f.host.store().save_room("qa", &room).unwrap();
    f.assistant.allowed_folders.clear();
    prepare(&mut f);
    f
}

fn reply(f: &Fixture, key: &str, text: &str) -> bool {
    f.host.personal_send("a", key, text).unwrap();
    let event = f
        .host
        .change_assistant("a", |a| {
            let e = a.events.iter_mut().find(|e| e.request_id == key).unwrap();
            e.state = EventState::Processing;
            Ok(e.clone())
        })
        .unwrap();
    let a = f.host.personal_get("a").unwrap();
    f.host
        .responsibility_human(&WorkerTools::real(&f.dir), &a, &event, text)
        .unwrap()
}

#[tokio::test]
async fn standalone_watch_reports_risk_without_offering_or_permitting_a_send() {
    let f = standalone("watch-standalone");
    assert!(reply(&f, "start", "Watch Installer QA through tomorrow."));
    let a = f.host.personal_get("a").unwrap();
    let watch = &a.responsibilities[0];
    assert_eq!(watch.thread_id, "qa");
    assert_eq!(watch.project.host_id, "home");
    assert!(watch.project.workspace_id.is_empty() && watch.project.cwd.is_empty());
    assert!(reply(&f, "pause", "Pause the watch on Installer QA"));
    assert_eq!(f.host.personal_get("a").unwrap().responsibilities[0].state, ResponsibilityState::Paused);
    assert!(reply(&f, "resume", "Resume the watch on Installer QA"));
    f.report(vec![worker(0, "maya", "The Mac signing receipt is missing.", now())]);
    f.host.personal_tick(now() + 4_000).unwrap();
    let a = f.host.personal_get("a").unwrap();
    let report = a.messages.last().unwrap();
    assert!(report.text.contains("signing receipt"));
    assert!(!report.text.contains("Say “Ask"));
    assert!(a.responsibilities[0].decision.is_none());
    assert!(a.tasks.is_empty() && a.allowed_folders.is_empty());
    assert!(f.host.personal_room_target(&a, "qa").is_err());
}

#[tokio::test]
async fn standalone_watch_stops_reading_when_the_thread_changes_identity() {
    // Folderless Work threads can acquire a project. Chat rooms cannot change kind in place.
    let mut f = Fixture::new("watch-rebound");
    let mut room = f.host.store().room("qa").unwrap().unwrap();
    room.cwd = None;
    f.host.store().save_room("qa", &room).unwrap();
    f.assistant.allowed_folders.clear();
    prepare(&mut f);
    assert!(reply(&f, "start", "Watch Installer QA, only ping me if it's blocked"));
    let a = f.host.personal_get("a").unwrap();
    assert!(a.responsibilities[0].plain.is_some());
    let mut room = f.host.store().room("qa").unwrap().unwrap();
    room.cwd = Some(a.projects[0].project.cwd.clone());
    f.host.store().save_room("qa", &room).unwrap();
    // Both scopes allow reading, but a watch cannot follow a thread into another scope.
    assert!(f.host.personal_room_read_snapshot(&a, "qa").is_ok());
    assert!(!f.host.responsibility_target_allowed(&a, &a.responsibilities[0]));
    f.report(vec![worker(0, "maya", "New project signing is blocked.", now())]);
    f.host.personal_tick(now() + 4_000).unwrap();
    let a = f.host.personal_get("a").unwrap();
    assert_eq!(a.responsibilities[0].state, ResponsibilityState::Paused);
    assert!(!a.messages.iter().any(|m| m.text.contains("New project signing")));
}

#[tokio::test]
async fn standalone_watch_rechecks_the_read_policy_before_reporting() {
    use crate::personal::permissions::{Capability, GrantMode, Scope};
    let f = standalone("watch-no-read");
    assert!(reply(&f, "start", "Watch Installer QA through tomorrow."));
    f.host.change_assistant("a", |a| {
        a.permissions.set(Capability::ConversationRead, Scope::AllProjects, GrantMode::Ask, false)?;
        Ok(())
    }).unwrap();
    f.report(vec![worker(0, "maya", "The Mac signing receipt is missing.", now())]);
    f.host.personal_tick(now() + 4_000).unwrap();
    let a = f.host.personal_get("a").unwrap();
    assert_eq!(a.responsibilities[0].state, ResponsibilityState::Paused);
    assert!(!a.messages.iter().any(|m| m.text.contains("signing receipt")));
}

#[tokio::test]
async fn watch_scope_and_horizon_can_be_clarified_in_separate_turns() {
    let mut f = Fixture::new("clarify-conversation");
    prepare(&mut f);
    assert!(!reply(&f, "video", "Watch this video"));
    assert!(!reply(&f, "cpu", "Monitor my CPU"));
    assert!(reply(
        &f,
        "first",
        "Watch Installer QA through Friday at 10"
    ));
    assert!(f
        .host
        .personal_get("a")
        .unwrap()
        .responsibilities
        .is_empty());
    assert!(reply(&f, "second", "through Friday"));
    let a = f.host.personal_get("a").unwrap();
    assert_eq!(a.responsibilities.len(), 1);
    assert_eq!(
        a.responsibilities[0].objective,
        "Watch Installer QA through Friday at 10"
    );
    assert!(a.responsibility_draft.is_none());
}

#[tokio::test]
async fn another_room_answer_does_not_send_or_cancel_the_wrong_watch() {
    let mut f = Fixture::new("watch-specific");
    prepare(&mut f);
    let saved = f.host.store().room("qa").unwrap().unwrap();
    f.host.store().save_room("other", &saved).unwrap();
    f.host
        .chat_update_meta("other".into(), Some("Nightly QA".into()), None, None)
        .unwrap();
    assert!(reply(&f, "a1", "Watch Installer QA through Friday."));
    assert!(reply(&f, "a2", "Watch Nightly QA through Friday."));
    assert!(reply(&f, "ambiguous", "Stop watching"));
    assert!(f
        .host
        .personal_get("a")
        .unwrap()
        .responsibilities
        .iter()
        .all(Responsibility::live));
    assert!(!reply(&f, "unrelated", "Research my appointments"));
    assert!(reply(&f, "ambiguous2", "Stop watching"));
    assert!(reply(&f, "which", "Nightly QA"));
    let a = f.host.personal_get("a").unwrap();
    assert!(a
        .responsibilities
        .iter()
        .find(|r| r.thread_id == "qa")
        .unwrap()
        .live());
    assert!(!a
        .responsibilities
        .iter()
        .find(|r| r.thread_id == "other")
        .unwrap()
        .live());
}

#[tokio::test]
async fn exact_decision_rejects_stale_questions_and_cannot_dispatch_twice() {
    let mut f = Fixture::new("watch-decision");
    prepare(&mut f);
    assert!(reply(&f, "a1", "Watch Installer QA through Friday."));
    f.report(vec![worker(
        0,
        "maya",
        "The Mac signing receipt is missing.",
        now(),
    )]);
    f.host.personal_tick(now() + 4_000).unwrap();
    let a = f.host.personal_get("a").unwrap();
    let d = a.responsibilities[0].decision.as_ref().unwrap();
    let current = format!("watch-decision:{}", d.message_id);
    assert!(a.messages.iter().any(|m| m.id == d.message_id && m.text.contains("Say “Ask Maya”")));
    assert!(!reply(&f, "question", "Ask Maya?"));
    assert!(reply(&f, "watch-decision:obsolete", "Ask Maya"));
    assert!(!reply(&f, "quote", "> Ask Maya"));
    assert!(f.host.personal_get("a").unwrap().tasks.is_empty());
    assert!(reply(&f, &current, "Ask Maya"));
    let a = f.host.personal_get("a").unwrap();
    assert_eq!(a.tasks.len(), 1);
    let op = a.tasks[0].operation.as_ref().unwrap();
    assert_eq!(op.argv[0], "qa");
    assert_eq!(op.argv[1], "maya");
    assert!(reply(&f, "repeat", "Yes. Only ask Maya."));
    assert_eq!(f.host.personal_get("a").unwrap().tasks.len(), 1);
}

#[tokio::test]
async fn an_agent_that_says_it_is_still_working_has_not_finished() {
    let mut f = Fixture::new("still-working");
    f.start(100_000);
    f.assistant.responsibilities[0].plain = Some(serde_json::from_value(serde_json::json!({"condition":"finished","failedAfter":0})).unwrap());
    f.report(vec![worker(1, "sam", "Still working on it, the installer is next.", 10)]);
    f.tick(4_000);
    assert_eq!(f.assistant.responsibilities[0].state, ResponsibilityState::Watching);
    assert!(f.assistant.messages.last().unwrap().text.contains("it isn't finished"));
    f.report(vec![worker(2, "sam", "The installer is fixed and tested.", 5_000)]);
    f.tick(8_000);
    assert_eq!(f.assistant.responsibilities[0].state, ResponsibilityState::Finished);
    assert!(f.assistant.messages.last().unwrap().text.contains("is finished."));
}
