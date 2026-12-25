use super::*;
use serde_json::json;

fn assistant() -> PersonalAssistant {
    serde_json::from_value(json!({
        "id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,
        "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
        "messages":[],"events":[],"tasks":[]
    }))
    .unwrap()
}

fn operation(tool: &str) -> OperationSpec {
    OperationSpec { tool: tool.into(), host: "h".into(), cwd: String::new(), argv: vec![], plan: None }
}

#[test]
fn unmigrated_assistant_holds_send_and_delete_but_reads_threads() {
    let a = assistant();
    assert_eq!(asks_first(&a, &operation("gmail.send")), Some(Ask::Send));
    assert_eq!(asks_first(&a, &operation("browser.open")), Some(Ask::Send));
    assert_eq!(asks_first(&a, &operation("room.delete")), Some(Ask::Delete));
    assert_eq!(asks_first(&a, &operation("room.read")), None);
}

#[test]
fn only_a_human_once_marker_passes_an_always_ask() {
    let a = assistant();
    let delete = operation("room.delete");
    assert!(needs_person(&a, &delete, "").is_some());
    assert!(needs_person(&a, &delete, "full-access").is_some());
    assert!(needs_person(&a, &delete, "pe-1").is_none());
}

#[test]
fn unknown_tool_is_held_by_any_exception() {
    let mut a = assistant();
    apply(&mut a, PolicyPatch { always_ask: Some(vec![Ask::Files]), ..Default::default() }, 1).unwrap();
    assert_eq!(asks_first(&a, &operation("mystery.tool")), Some(Ask::Files));
}

#[test]
fn migration_keeps_strict_modes_and_runs_once() {
    let mut a = assistant();
    a.modes.write = ActionMode::HandOff;
    migrate(&mut a, 1);
    let migrated = a.policy.clone().unwrap();
    for ask in [Ask::Send, Ask::Delete, Ask::Commands, Ask::Files, Ask::Work] {
        assert!(migrated.always_ask.contains(&ask), "{ask:?}");
    }
    a.modes.write = ActionMode::Ask;
    migrate(&mut a, 2);
    assert_eq!(a.policy, Some(migrated));
}

#[test]
fn rejected_patch_changes_nothing_and_saved_empty_list_stays_empty() {
    let mut a = assistant();
    let bad = PolicyPatch { brief: Some(Brief { on: true, at: "24:00".into() }), ..Default::default() };
    assert!(apply(&mut a, bad, 1).is_err());
    assert!(a.policy.is_none());
    apply(&mut a, PolicyPatch { always_ask: Some(vec![]), ..Default::default() }, 2).unwrap();
    migrate(&mut a, 3);
    assert_eq!(asks_first(&a, &operation("room.delete")), None);
}
