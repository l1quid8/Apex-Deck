use super::*;
use crate::alfred::policy::Policy;
use serde_json::json;

const NOW: u64 = 10 * DAY_MS;

fn assistant() -> PersonalAssistant {
    serde_json::from_value(json!({
        "id": "a", "name": "Ada", "style": "", "hostId": "h", "profile": null, "allowedFolders": ["/fake/proj"],
        "paused": false, "revision": 1, "createdAt": 0, "counters": {"message":0,"event":0,"task":0,"decision":0},
        "messages": [], "events": [], "tasks": []
    }))
    .unwrap()
}

fn thread(id: &str, state: ThreadState, since: u64) -> ThreadStatus {
    ThreadStatus {
        thread_id: id.into(),
        title: format!("Thread {id}"),
        project: None,
        project_name: "Demo".into(),
        state,
        since,
        working: vec!["Bo".into()],
        progress: Some((1, 2)),
        now: None,
        latest: None,
        latest_by: Some("Cy".into()),
        needs: vec![],
    }
}

fn approval(id: &str, since: u64, risky: bool) -> ThreadStatus {
    let mut t = thread(id, ThreadState::NeedsYou, since);
    t.needs.push(Need::Approval {
        request: "r".into(),
        participant: "p".into(),
        who: "Bo".into(),
        title: format!("Run {id}"),
        detail: String::new(),
        risky,
    });
    t
}

/// An assistant with one unconfirmed schedule, so one held action.
fn holding(status: &str, decision_hash: &str) -> PersonalAssistant {
    let mut a = assistant();
    a.schedules = vec![serde_json::from_value(json!({
        "id": "s1", "goal": "Tidy  the\nfake notes", "argv": ["true"], "status": "proposed", "createdAt": 1,
        "paramsHash": "x",
        "decision": {"id": "d1", "kind": "schedule", "paramsHash": decision_hash, "prompt": "Confirm?", "status": status, "openedAt": 5}
    }))
    .unwrap()];
    a
}

#[test]
fn needs_put_risky_first_then_oldest() {
    let board = [approval("new", NOW - 1, false), approval("old", NOW - 9, false), approval("risk", NOW, true)];
    let home = home_from(&board, &assistant(), NOW);
    let ids: Vec<_> = home.needs.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["risk:r", "old:r", "new:r"]);
    assert_eq!(home.needs[0].why, "This thread asks before Bo does something risky.");
}

#[test]
fn held_action_is_listed_only_while_answerable() {
    let home = home_from(&[], &holding("open", "x"), NOW);
    assert_eq!(home.needs.len(), 1);
    assert_eq!(home.needs[0].project_name, "proj");
    assert!(matches!(&home.needs[0].need, NeedKind::Alfred { decision_id, title, .. }
        if decision_id == "d1" && title == "Tidy the fake notes"));
    assert!(home_from(&[], &holding("approved", "x"), NOW).needs.is_empty());
    assert!(home_from(&[], &holding("open", "stale"), NOW).needs.is_empty());
}

#[test]
fn always_ask_is_given_as_the_reason() {
    let mut a = holding("open", "x");
    a.policy = Some(Policy { always_ask: vec![Ask::Commands], ..Policy::default() });
    let home = home_from(&[], &a, NOW);
    assert_eq!(home.needs[0].why, "“Running commands” is on your Always ask list.");
}

#[test]
fn work_is_split_and_old_finishes_drop_off() {
    let board = [
        thread("run", ThreadState::Working, NOW),
        thread("done", ThreadState::Finished, NOW - DAY_MS),
        thread("bad", ThreadState::Failed, NOW - 1),
        thread("old", ThreadState::Finished, NOW - DAY_MS - 1),
        thread("idle", ThreadState::Idle, NOW),
    ];
    let home = home_from(&board, &assistant(), NOW);
    let finished: Vec<_> = home.finished.iter().map(|w| (w.thread_id.as_str(), w.failed)).collect();
    assert_eq!(finished, [("bad", true), ("done", false)]);
    assert_eq!(home.finished[0].who, ["Cy"]);
    assert_eq!(home.running.len(), 1);
    assert_eq!(home.running[0].who, ["Bo"]);
    assert!(home.actions.is_empty());
}

#[test]
fn brief_words_count_needs_and_work() {
    let quiet = home_from(&[], &assistant(), NOW);
    assert_eq!(brief::words(&quiet, "Ada", false), ("Nothing needs you right now. Nothing is running.".into(), false));

    let board = [approval("one", NOW, false), thread("run", ThreadState::Working, NOW)];
    let home = home_from(&board, &assistant(), NOW);
    let (text, outside) = brief::words(&home, "Ada", false);
    assert_eq!(text, "One thing needs you: Bo needs your OK: “Run one” (Thread one). 1 running.");
    assert!(outside);
}

#[test]
fn only_a_plain_catch_up_skips_the_model() {
    assert!(brief::asks_to_catch_up("Hey Ada, catch me up please", "Ada"));
    assert!(!brief::asks_to_catch_up("catch me up on the release thread", "Ada"));
}

#[test]
fn building_the_home_changes_nothing() {
    let a = holding("open", "x");
    let board = [approval("one", NOW, true)];
    let (before, board_before) = (serde_json::to_value(&a).unwrap(), board.to_vec());
    let first = home_from(&board, &a, NOW);
    assert_eq!(home_from(&board, &a, NOW), first);
    assert_eq!(serde_json::to_value(&a).unwrap(), before);
    assert_eq!(board.to_vec(), board_before);
}

#[test]
fn private_wait_has_a_thread_link_without_an_answerable_request() {
    let mut home = home_from(&[thread("private", ThreadState::NeedsYou, NOW)], &assistant(), NOW);
    assert_eq!(home.needs.len(), 1);
    let need = serde_json::to_value(&home.needs[0]).unwrap();
    assert_eq!(need["from"], "waiting");
    assert_eq!(need["threadId"], "private");
    assert!(need.get("need").is_none());
    home.jobs.push(Job {
        id: "worker".into(), workspace: "demo".into(), thread: Some("private".into()), title: "Work".into(),
        status: "Needs your answer".into(), needs_you: true, listed_in_needs: true, at: NOW,
    });
    for spoken in [true, false] {
        let text = brief::words(&home, "Ada", spoken).0;
        assert!(text.starts_with("One thing needs you"), "{text}");
        assert!(text.contains("Open this thread"));
        assert!(text.contains("Thread private"));
    }
    home.jobs[0].listed_in_needs = false;
    assert!(brief::words(&home, "Ada", false).0.starts_with("Two things need you"));
}

#[test]
fn handoff_is_a_human_step_even_when_also_on_the_ask_list() {
    let mut a = holding("open", "x");
    a.schedules[0].decision.as_mut().unwrap().kind = DecisionKind::HandOff;
    a.policy = Some(Policy { always_ask: vec![Ask::Commands], ..Policy::default() });
    let home = home_from(&[], &a, NOW);
    assert_eq!(serde_json::to_value(&home.needs[0]).unwrap()["decisionKind"], "handOff");
    assert_eq!(home.needs[0].why, "Only you can do this step.");
    assert!(brief::words(&home, "Ada", true).0.contains("Only you can do this step"));
}

#[test]
fn schedule_labels_follow_local_dates_across_daylight_saving() {
    let mut a = assistant();
    a.timezone = "America/New_York".into();
    a.utc_offset_minutes = -300;
    let ms = |s: &str| s.parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
    let now = ms("2026-03-08T06:00:00Z");
    assert!(when(&a, ms("2026-03-09T12:00:00Z"), now).starts_with("tomorrow at "));
    assert!(when(&a, ms("2026-03-11T04:30:00Z"), now).starts_with("Mar 11 at "));
}

#[test]
fn a_quiet_morning_leaves_the_brief_for_the_first_thing_that_needs_the_user() {
    let mut a = holding("approved", "x");
    a.policy = Some(Policy::default());
    let at = NOW + 9 * 3_600_000;
    let next = brief::tick(&mut a, at, |a| Ok(home_from(&[], a, at))).unwrap();
    assert!(next <= at + 5 * 60_000, "it looks again soon");
    assert!(a.messages.is_empty() && a.policy.as_ref().unwrap().last_brief_day == 0);
    // Work that only runs is no reason to write in the middle of the day.
    let later = at + 3_600_000;
    brief::tick(&mut a, later, |a| Ok(home_from(&[thread("run", ThreadState::Working, later)], a, later)));
    assert!(a.messages.is_empty());
    // Nor is a card he put in the chat himself.
    a.schedules = holding("open", "x").schedules;
    brief::tick(&mut a, later, |a| { let home = home_from(&[], a, later); assert_eq!(home.needs.len(), 1); Ok(home) });
    assert!(a.messages.is_empty());
    brief::tick(&mut a, later, |a| Ok(home_from(&[approval("ask", later, false)], a, later)));
    assert_eq!(a.messages.last().unwrap().card, Some(Card::Brief));
    assert!(a.notices.is_empty(), "the ask sends its own notice");
    assert_eq!(a.policy.as_ref().unwrap().last_brief_day, NOW);
    assert!(brief::tick(&mut a, later + 60_000, |_| panic!("one brief a day")).unwrap() > later);
}
