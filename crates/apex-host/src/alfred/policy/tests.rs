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
fn paired_folder_reads_do_not_blame_sending_or_publishing_for_their_approval() {
    let mut a = assistant();
    for tool in ["machine.read", "machine.search"] {
        let op = operation(tool);
        a.policy = Some(Policy { always_ask: vec![Ask::Send, Ask::Delete], ..Default::default() });
        assert_eq!(asks_first(&a, &op), None);
        a.policy.as_mut().unwrap().always_ask.push(Ask::Reading);
        assert_eq!(asks_first(&a, &op), Some(Ask::Reading));
        assert!(needs_person(&a, &op, "full-access").is_some());
        assert!(needs_person(&a, &op, "pe-1").is_none());
    }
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

#[test]
fn app_management_on_read_only_becomes_always_ask_entries() {
    let mut a = assistant();
    migrate(&mut a, 1);
    assert!(!holds(&a, Ask::Deck), "the untouched setting adds nothing");
    let mut a = assistant();
    a.admin_trust = crate::personal_admin::AdminTrustTier::ReadOnly;
    migrate(&mut a, 1);
    assert!(admin_asks_first(&a, "app.settings.update").is_some());
    assert!(admin_asks_first(&a, "app.thread.rename").is_some());
    assert!(admin_asks_first(&a, "app.settings.get").is_none());
}

#[test]
fn removing_a_preference_ends_the_older_rule_behind_it() {
    let mut a = assistant();
    a.rules = serde_json::from_value(json!([
        {"id":"pr-1","text":" Ask before changes ","class":"write","mode":"ask","createdAt":1},
        {"id":"pr-2","text":"Hand me the invoices","class":"send","mode":"handOff","createdAt":2}
    ])).unwrap();
    migrate(&mut a, 3);
    assert_eq!(a.policy.as_ref().unwrap().preferences.len(), 2);
    apply(&mut a, PolicyPatch { preferences: Some(vec!["Hand me the invoices".into(), "Be brief".into()]), ..Default::default() }, 4).unwrap();
    assert_eq!(a.rules.iter().map(|rule| rule.id.as_str()).collect::<Vec<_>>(), ["pr-2"]);
}

#[test]
fn a_rule_changed_in_an_older_app_shows_among_the_preferences() {
    let mut a = assistant();
    migrate(&mut a, 1);
    rule_added(&mut a, "Ask before changes", 2);
    assert_eq!(a.policy.as_ref().unwrap().preferences[0].text, "Ask before changes");
    rule_removed(&mut a, "Ask before changes");
    assert!(a.policy.as_ref().unwrap().preferences.is_empty());
}

#[test]
fn removing_things_from_deck_is_held_by_the_default_list() {
    let mut a = assistant();
    migrate(&mut a, 1);
    // The older "Copilot" setting refused these, whatever the access level.
    for tool in ["app.agent.delete", "app.project.remove", "app.project.memory_forget", "app.thread.delete"] {
        assert_eq!(admin_asks_first(&a, tool), Some(Ask::Delete), "{tool}");
    }
}

#[test]
fn another_agents_deletion_or_spending_is_never_waved_through() {
    let mut a = assistant();
    migrate(&mut a, 1);
    let mut task: PersonalTask = serde_json::from_value(json!({
        "id":"pt-1","goal":"Approve","completionCriteria":[],"targetHost":"h","status":"running","fromEvent":"pe-1","maxAttempts":1,"createdAt":0,"updatedAt":0,
        "decision":{"id":"pd-1","kind":"approve","paramsHash":"x","prompt":"Approve","status":"approved","openedAt":0,"decidedByEvent":"permission:{}"}
    })).unwrap();
    let ask = |kind: &str, title: &str| json!({"kind":kind,"title":title,"detail":"","risky":false});
    assert!(approval_gate(&a, &task, &ask("edit", "Edit a.txt")).is_ok());
    for title in ["Delete a.txt", "Delete 1 and edit 2 files", "Edit files"] {
        assert!(approval_gate(&a, &task, &ask("edit", title)).unwrap_err().contains("Deleting for good"), "{title}");
    }
    // A yes to Alfred's own card covers the deletion it names, never a price it doesn't show.
    task.decision.as_mut().unwrap().decided_by_event = Some("pe-2".into());
    assert!(approval_gate(&a, &task, &ask("edit", "Delete a.txt")).is_ok());
    assert!(approval_gate(&a, &task, &ask("spend", "Make a picture")).is_err());
}

#[test]
fn agents_with_full_access_are_told_the_list() {
    let mut a = assistant();
    migrate(&mut a, 1);
    assert_eq!(note_for_agents(&a), "\n\nAsk the user in this thread before any of these: Sending or publishing, Deleting for good.");
    apply(&mut a, PolicyPatch { always_ask: Some(vec![Ask::Tidy]), ..Default::default() }, 2).unwrap();
    assert_eq!(note_for_agents(&a), "", "renaming a thread is only Alfred's to do");
}
