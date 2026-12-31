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
    assert!(brief::asks_to_catch_up("Hey Ada, status update please!", "Ada"));
    assert!(brief::asks_to_catch_up("Could you show me my briefing?", "Ada"));
    assert!(!brief::asks_to_catch_up("Status update on the login fix", "Ada"));
    assert!(!brief::asks_to_catch_up("Show my briefing and hand it off", "Ada"));
    assert!(!brief::asks_to_catch_up("catch me up on the release thread", "Ada"));
}

#[test]
fn everyday_ways_to_ask_for_the_brief_all_work() {
    for text in [
        "Status update", "Status update?", "status report please", "Give me a status update", "Can you give me a quick status update?",
        "What's running?", "What’s running right now?", "whats running", "Hey Ada, what is running?", "What are you running?",
        "Show my briefing", "Show me my briefing", "Could you show me the brief?", "Ada, my briefing please", "Briefing", "Daily brief",
        "Morning briefing", "Read me my briefing", "Can I get an update?", "Update me", "Let’s see the briefing", "Good morning Ada, brief me",
    ] {
        assert!(brief::asks_to_catch_up(text, "Ada"), "{text}");
    }
}

#[test]
fn naming_something_or_asking_for_a_change_is_not_the_brief() {
    for text in [
        "Status update on the release", "What's running on port 3000?", "Update", "Please update", "Can you update the app?", "Update me when it ships",
        "Show my threads", "Show me", "Turn off my briefing", "Stop my daily brief", "Move my briefing to 9", "Status", "Send a status update",
        "Ask Bo for a status update", "Write a briefing", "Show my briefing and archive the old threads", "What's running? Stop it", "“Status update”",
    ] {
        assert!(!brief::asks_to_catch_up(text, "Ada"), "{text}");
    }
}

#[test]
fn only_short_noun_phrases_could_be_answers() {
    for text in ["brief", "Brief, please", "Ok Ada, briefing", "an update", "A status report.", "the briefing"] {
        assert!(brief::asks_to_catch_up(text, "Ada") && brief::could_be_an_answer(text, "Ada"), "{text}");
    }
    for text in ["Status update", "Show my briefing", "Brief me", "What's running?", "Give me an update", "Catch me up", "Anything need me"] {
        assert!(!brief::could_be_an_answer(text, "Ada"), "{text}");
    }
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
    let next = brief::tick(&mut a, at, |a, _| Ok(home_from(&[], a, at))).unwrap();
    assert!(next <= at + 5 * 60_000, "it looks again soon");
    assert!(a.messages.is_empty() && a.policy.as_ref().unwrap().last_brief_day == 0);
    // Work that only runs is no reason to write in the middle of the day.
    let later = at + 3_600_000;
    brief::tick(&mut a, later, |a, _| Ok(home_from(&[thread("run", ThreadState::Working, later)], a, later)));
    assert!(a.messages.is_empty());
    // Nor is a card he put in the chat himself.
    a.schedules = holding("open", "x").schedules;
    brief::tick(&mut a, later, |a, _| { let home = home_from(&[], a, later); assert_eq!(home.needs.len(), 1); Ok(home) });
    assert!(a.messages.is_empty());
    brief::tick(&mut a, later, |a, _| Ok(home_from(&[approval("ask", later, false)], a, later)));
    assert_eq!(a.messages.last().unwrap().card, Some(Card::Brief));
    assert!(a.notices.is_empty(), "the ask sends its own notice");
    assert_eq!(a.policy.as_ref().unwrap().last_brief_day, NOW);
    assert!(brief::tick(&mut a, later + 60_000, |_, _| panic!("one brief a day")).unwrap() > later);
}

fn projects(a: &mut PersonalAssistant, states: &[&str]) {
    let grants: Vec<_> = states.iter().enumerate().map(|(i, _)| json!({
        "endpoint":"private-endpoint","grant":{"id":format!("grant-{i}"),"computerId":"private-computer",
            "computer":"Mac","project":"private-project","worker":"private-worker","isolated":true}
    })).collect();
    let jobs: Vec<_> = states.iter().enumerate().map(|(i, state)| json!({
        "id":format!("private-job-{i}"), "grantId":format!("grant-{i}"), "eventId":"e", "messageId":"m",
        "mode":"isolated","request":"private-request","context":[],"revision":1,"updatedAt":NOW,
        "snapshot":{"state":if *state == "pending" { "question" } else { state }, "summary":"private-report"},
        "pending":(*state == "pending").then(|| json!({"id":"control", "control":{"kind":"answer","text":"private-answer"}}))
    })).collect();
    a.remote_projects = serde_json::from_value(json!({"grants":grants, "jobs":jobs})).unwrap();
}

fn sleeping_goal() -> PersonalAssistant {
    let mut a = assistant();
    a.machines = serde_json::from_value(json!([{
        "hostId":"machine","name":"Mac","folder":"/private-folder","lastSeen":NOW,
        "service":{"endpoint":"private-endpoint","grantId":"g","availability":"asleep"}
    }])).unwrap();
    a.tasks = serde_json::from_value(json!([
        {"id":"step","fromEvent":"e","parent":"parent","goal":"private-step","completionCriteria":[],
         "targetHost":"machine","status":"waiting","wait":{"kind":"machine","hostId":"machine"},
         "maxAttempts":1,"createdAt":NOW,"updatedAt":NOW,"lastUpdate":"private-progress"},
        {"id":"parent","fromEvent":"e","kind":"goal","goal":"private-goal","completionCriteria":[],
         "targetHost":"h","status":"waiting","wait":{"kind":"children","taskIds":["step"]},
         "maxAttempts":1,"createdAt":NOW,"updatedAt":NOW}
    ])).unwrap();
    a
}

fn owner_host() -> (tempfile::TempDir, std::sync::Arc<crate::Host>) {
    let root = tempfile::tempdir().unwrap();
    let host = crate::Host::new(crate::HostPaths { data:root.path().into(), downloads:None }, tokio::runtime::Handle::current());
    std::fs::write(root.path().join("host-id"), "h").unwrap();
    (root, host)
}

#[tokio::test]
async fn remote_waits_reach_the_live_brief_catch_up_and_job_context_without_private_words() {
    let (_root, host) = owner_host();
    let mut a = sleeping_goal();
    a.machines[0].last_seen = Some(now());
    projects(&mut a, &["question", "review", "cancelled", "done", "failed"]);
    host.store().save_personal(&crate::personal::PersonalDocument { version:1, assistants:vec![a.clone()], ..Default::default() }).unwrap();
    let home = host.personal_home("a").unwrap();
    let wire = serde_json::to_value(&home).unwrap();
    assert_eq!(wire["activity"]["needsYou"], 2);
    assert!(home.jobs.is_empty() && home.needs.is_empty() && home.running.is_empty());
    let check = |text: &str| {
        assert!(text.contains("1 project question") && text.contains("1 project review"), "{text}");
        assert!(text.contains("1 task waiting for a Mac to wake"), "{text}");
        assert!(!text.contains("private-") && !text.contains("Nothing is running") && !text.contains("in progress"), "{text}");
    };
    check(wire["activity"]["text"].as_str().unwrap());
    for spoken in [true, false] {
        let (text, outside) = brief::words(&home, "Ada", spoken);
        assert!(text.starts_with("Two things need you"));
        assert!(!outside);
        check(&text);
        let (context, outside) = host.job_context(&a, now(), spoken);
        assert!(!outside);
        check(&context);
    }
    let prompt = "What needs my attention?";
    let id = host.personal_send("a", "phone:catch-up", prompt).unwrap().event_id;
    let event = host.change_assistant("a", |a| {
        let event = a.events.iter_mut().find(|e| e.id == id).unwrap();
        event.state = EventState::Processing;
        Ok(event.clone())
    }).unwrap();
    assert!(host.home_human(&host.personal_get("a").unwrap(), &event, prompt).unwrap());
    let saved = host.personal_get("a").unwrap();
    check(&saved.messages.last().unwrap().text);
    assert_eq!(saved.events.iter().find(|e| e.id == id).unwrap().state, EventState::Done);
    a.host_id = "another".into();
    assert_eq!(host.job_context(&a, now(), true), (String::new(), false));
    assert!(serde_json::to_value(host.current_home(&a, now()).unwrap()).unwrap().get("activity").is_none());
}

#[tokio::test]
async fn activity_uses_only_current_machine_status_for_an_intact_goal() {
    let (_root, host) = owner_host();
    let mut a = sleeping_goal();
    let activity = |a: &PersonalAssistant, at| host.home_with_jobs(&[], a, at).activity;
    let current = activity(&a, NOW).unwrap();
    assert_eq!(current.needs_you, 0);
    assert_eq!(current.text, "1 task waiting for a Mac to wake.");
    for at in [NOW - 1, NOW + 60_000] {
        assert_eq!(activity(&a, at).unwrap().text, "1 task waiting for a Mac.");
    }
    a.machines[0].name = "PC".into();
    a.machines[0].service = serde_json::from_value(json!({"endpoint":"p","grantId":"g","availability":"locked"})).unwrap();
    assert_eq!(activity(&a, NOW).unwrap().text, "1 task waiting for a PC to unlock.");
    a.machines[0].name = "private-computer".into();
    a.machines[0].service = serde_json::from_value(json!({"endpoint":"p","grantId":"g","availability":"stopped"})).unwrap();
    assert_eq!(activity(&a, NOW).unwrap().text, "1 task waiting for computer access to resume.");
    a.machines[0].host_id = "other".into();
    assert!(activity(&a, NOW).is_none());
    let mut a = sleeping_goal();
    a.tasks[0].deleted_at = Some(NOW);
    assert!(activity(&a, NOW).is_none());
    a.tasks[0].deleted_at = None;
    a.tasks[1].status = TaskStatus::Cancelled;
    assert!(activity(&a, NOW).is_none());
    a.tasks[1].status = TaskStatus::Waiting;
    a.tasks[1].target_host = "other".into();
    assert!(activity(&a, NOW).is_none());
}

#[tokio::test]
async fn a_grouped_approval_counts_once_without_parent_progress() {
    let (_root, host) = owner_host();
    let mut a = sleeping_goal();
    let op = crate::personal::OperationSpec {
        tool:"machine.read".into(), host:"machine".into(), cwd:"".into(), argv:vec!["invoice.txt".into()], plan:None,
    };
    a.tasks[0].status = TaskStatus::NeedsYou;
    a.tasks[0].wait = None;
    a.tasks[0].decision = Some(serde_json::from_value(json!({
        "id":"d", "kind":"approve", "paramsHash":op.hash(), "prompt":"Allow?", "status":"open", "openedAt":NOW
    })).unwrap());
    a.tasks[0].operation = Some(op);
    let home = host.home_with_jobs(&[], &a, NOW);
    assert_eq!(home.needs.len(), 1);
    assert!(home.activity.is_none());
    assert!(brief::words(&home, "Ada", false).0.starts_with("One thing needs you"));
    a.tasks[0].status = TaskStatus::Done;
    assert!(host.home_with_jobs(&[], &a, NOW).activity.unwrap().text.contains("final reply"));
    a.events.push(serde_json::from_value(json!({
        "id":"report", "requestId":"internal:goal:parent", "receivedAt":NOW, "state":"held",
        "source":{"kind":"internal", "what":"goal:parent"}
    })).unwrap());
    let mut summary = a.tasks[0].clone();
    summary.id = "summary".into();
    summary.from_event = "report".into();
    summary.status = TaskStatus::NeedsYou;
    let op = summary.operation.as_mut().unwrap();
    op.tool = "model.summary".into();
    op.host = "h".into();
    summary.decision.as_mut().unwrap().params_hash = op.hash();
    a.tasks.push(summary);
    let home = host.home_with_jobs(&[], &a, NOW);
    assert_eq!(home.needs.len(), 1);
    assert!(home.activity.is_none());
    assert!(brief::words(&home, "Ada", true).0.starts_with("One thing needs you"));
}

#[tokio::test]
async fn active_project_counts_are_bounded_and_only_count_owned_actionable_work() {
    let (_root, host) = owner_host();
    let mut a = assistant();
    projects(&mut a, &["running", "running", "queued", "done"]);
    let activity = host.home_with_jobs(&[], &a, NOW).activity.unwrap();
    assert_eq!(activity.needs_you, 0);
    assert_eq!(activity.text, "1 project task queued. 2 project tasks in progress.");
    projects(&mut a, &["pending", "review", "review", "question", "proposed", "running", "queued", "done"]);
    let activity = host.home_with_jobs(&[], &a, NOW).activity.unwrap();
    assert_eq!(activity.needs_you, 5);
    assert!(activity.text.len() <= 180 && activity.text.ends_with("4 more."), "{}", activity.text);
    assert!(!activity.text.contains("private-"));
    projects(&mut a, &["pending", "review", "question"]);
    let mut book = serde_json::to_value(&a.remote_projects).unwrap();
    book["revoked"] = json!(["grant-1"]);
    book["grants"][2]["grant"]["computerId"] = json!("h");
    a.remote_projects = serde_json::from_value(book).unwrap();
    let activity = host.home_with_jobs(&[], &a, NOW).activity.unwrap();
    assert_eq!(activity.needs_you, 1);
    assert_eq!(activity.text, "1 project action to confirm on the computer.");
    a.privacy.local_only = true;
    assert!(host.home_with_jobs(&[], &a, NOW).activity.is_none());
    a.privacy.local_only = false;
    a.archived_at = Some(NOW);
    assert!(host.home_with_jobs(&[], &a, NOW).activity.is_none());
}

#[tokio::test]
async fn quiet_brief_waits_for_a_remote_question_and_posts_once() {
    let (_root, host) = owner_host();
    let mut a = assistant();
    a.policy = Some(Policy::default());
    let at = NOW + 9 * 3_600_000;
    host.tick_brief(&mut a, at);
    projects(&mut a, &["running"]);
    host.tick_brief(&mut a, at + 300_000);
    assert!(a.messages.is_empty());
    projects(&mut a, &["question"]);
    host.tick_brief(&mut a, at + 600_000);
    host.tick_brief(&mut a, at + 900_000);
    assert_eq!(a.messages.len(), 1);
    assert_eq!(a.messages[0].card, Some(Card::Brief));
    assert!(a.messages[0].text.starts_with("One thing needs you: 1 project question"));
    assert!(a.notices.is_empty());
}

#[tokio::test]
async fn a_daily_brief_omits_only_the_current_project_update_already_in_chat() {
    let (_root, host) = owner_host();
    let mut a = assistant();
    a.policy = Some(Policy::default());
    let at = NOW + 9 * 3_600_000;
    host.tick_brief(&mut a, at);
    projects(&mut a, &["question", "proposed"]);
    a.post_outside(crate::personal::OutsideSource::Report, "Which label?".into(), Some("e".into()), at);
    let mut book = serde_json::to_value(&a.remote_projects).unwrap();
    book["grants"][0]["posted"] = json!({"jobId":"private-job-0","revision":1,"messageId":a.messages[0].id});
    a.remote_projects = serde_json::from_value(book).unwrap();
    let full = host.home_with_jobs(&[], &a, at);
    assert_eq!(full.activity.unwrap().needs_you, 2);
    host.tick_brief(&mut a, at + 300_000);
    assert_eq!(a.messages.len(), 2);
    assert_eq!(a.messages[1].card, Some(Card::Brief));
    assert_eq!(a.messages[1].text, "One thing needs you: 1 project proposal to approve on the computer.");
}
