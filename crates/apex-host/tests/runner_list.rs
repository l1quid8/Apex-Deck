//! The quiet listing that feeds the sidebar markers, and the rule that a human
//! message never resumes a paused runner by itself.
use apex_host::runner::model::RunnerLimits;
use apex_host::runner::scheduler::{eval_dispatch, Dispatch, RunnerAttemptKey, RunnerWake};
use apex_host::runner::service::{
    RunnerActionInput, RunnerActionPayload, RunnerMutation, RunnerStartInput, RunnerStartPayload,
};
use apex_host::runner::{RunnerKind, RunnerPhase, RunnerReason};
use apex_host::{Command, Host, HostPaths};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static REQUESTS: AtomicU64 = AtomicU64::new(1);

struct Fixture {
    host: Arc<Host>,
    root: std::path::PathBuf,
    runtime: tokio::runtime::Runtime,
}

const WORKING_REPORT: &str = "Step done.\n\n```apex-runner\n{\"version\":1,\"disposition\":\"working\",\"done\":\"step\",\"next\":\"next\",\"blocker\":null,\"criteria\":[]}\n```";

impl Fixture {
    fn new(name: &str) -> Self {
        Self::new_with_replies(name, &[])
    }
    fn new_with_replies(name: &str, replies: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!("runner-list-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(
            HostPaths {
                data: root.join("data"),
                downloads: None,
            },
            runtime.handle().clone(),
        );
        use apex_core::Participant;
        let config = apex_core::testing::ScriptedParticipant::new("w1", replies)
            .config()
            .clone();
        host.room_create(
            "r".into(),
            vec![config],
            apex_core::RoomOptions::default(),
            None,
        )
        .unwrap();
        Self {
            host,
            root,
            runtime,
        }
    }
    fn call(&self, cmd: serde_json::Value) -> Result<serde_json::Value, String> {
        let command = Command::from_json(cmd).unwrap();
        self.runtime.block_on(self.host.call(command))
    }
    fn start_loop(&self) -> serde_json::Value {
        let input = RunnerStartInput {
            id: "r".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Loop,
                objective: None,
                prompt: Some("Check the build".into()),
                interval_seconds: Some(600),
                workers: vec!["w1".into()],
                checker: None,
                limits: RunnerLimits::default_loop_limits(),
                checks: vec![],
            },
        };
        let RunnerMutation::Applied(s) = self.host.runner().start(input, 1_000).unwrap() else {
            panic!("loop start conflicted")
        };
        serde_json::to_value(s).unwrap()
    }
    fn action(&self, snapshot: &serde_json::Value, action: &str) -> serde_json::Value {
        let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
        let input = RunnerActionInput {
            id: "r".into(),
            runner_id: snapshot["id"].as_str().unwrap().into(),
            expected_revision: snapshot["revision"].as_u64().unwrap(),
            request_id: format!("act-{request}"),
            action: RunnerActionPayload {
                action: action.into(),
                limits: None,
                interval_seconds: None,
            },
        };
        self.runtime
            .block_on(self.host.room_runner_action(input))
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_list_carries_unfinished_runners_and_a_host_clock() {
    let fixture = Fixture::new("live");
    let snapshot = fixture.start_loop();
    let listed = fixture
        .call(json!({"cmd":"room_runners_list","args":{}}))
        .unwrap();
    assert!(
        listed["hostNow"].as_u64().is_some(),
        "a client needs the host clock to place the schedule"
    );
    let runner = &listed["runners"]["r"];
    assert_eq!(runner["id"], snapshot["id"]);
    assert_eq!(runner["kind"], "loop");
    assert_eq!(runner["intervalSeconds"], 600);
    assert!(runner["hostNow"].as_u64().is_some());

    fixture.action(&snapshot, "end");
    let after = fixture
        .call(json!({"cmd":"room_runners_list","args":{}}))
        .unwrap();
    assert!(
        after["runners"].get("r").is_none(),
        "an ended runner leaves the list"
    );
}

/// Put a live attempt on the runner and leave it waiting on `request`, the way
/// an approval or question from inside a turn does.
fn wait_on(fixture: &Fixture, request: &str) -> RunnerAttemptKey {
    let snapshot = fixture.host.runner().state("r").unwrap().unwrap();
    let key = RunnerAttemptKey {
        runner_id: snapshot.id.clone(),
        generation: snapshot.generation,
        attempt_id: "a".into(),
    };
    let dispatch = Dispatch {
        key: key.clone(),
        room_id: "r".into(),
        workers: vec!["w1".into()],
        checker: None,
        kind: snapshot.kind.clone(),
        objective: snapshot.objective.clone(),
        prompt: snapshot.prompt.clone(),
    };
    fixture
        .host
        .runner()
        .reserve_dispatch(&dispatch, 1_100)
        .unwrap();
    fixture
        .host
        .runner()
        .waiting("r", &key, Some((request.into(), RunnerReason::Approval)))
        .unwrap();
    key
}

fn notes(fixture: &Fixture) -> Vec<String> {
    let state = fixture
        .call(json!({"cmd":"room_state","args":{"id":"r"}}))
        .unwrap();
    state["snapshot"]["transcript"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn ordinary_chat_holds_a_pending_approval_paused_through_the_real_message_path() {
    let fixture = Fixture::new("chat-pending");
    fixture.start_loop();
    wait_on(&fixture, "ask-1");
    assert_eq!(
        fixture.host.runner().state("r").unwrap().unwrap().phase,
        RunnerPhase::Waiting
    );

    // The person types something unrelated. Before this fix the host rejected
    // the live approval and dropped it while keeping its id in the snapshot.
    fixture
        .call(json!({"cmd":"room_post","args":{"id":"r","text":"unrelated note"}}))
        .unwrap();
    let after = fixture.host.runner().state("r").unwrap().unwrap();
    assert_eq!(
        after.phase,
        RunnerPhase::Paused,
        "chat must not run the work by itself"
    );
    assert_eq!(
        after.pending_request_id.as_deref(),
        Some("ask-1"),
        "the unanswered need survives chat"
    );
    assert_eq!(after.reason, RunnerReason::Approval);

    // Resume re-presents it instead of assuming an answer.
    let resumed = fixture.action(&serde_json::to_value(&after).unwrap(), "resume");
    assert_eq!(resumed["applied"]["phase"], "waiting");
}

#[test]
fn an_automatic_pause_posts_exactly_one_check_in_line() {
    let fixture = Fixture::new_with_replies("one-note", &[WORKING_REPORT]);
    let mut limits = RunnerLimits::default_loop_limits();
    limits.max_turns = Some(1);
    let start = json!({"cmd":"room_runner_start","args":{"id":"r","requestId":"s","runner":{
        "schemaVersion":1,"kind":"loop","prompt":"Check the build","intervalSeconds":600,
        "workers":["w1"],"limits":limits}}});
    fixture.call(start).unwrap();

    // The worker turn spends the only allowed turn, so the run pauses itself.
    let mut waited = 0;
    while waited < 10_000 {
        let phase = fixture.host.runner().state("r").unwrap().map(|s| s.phase);
        if matches!(phase, Some(RunnerPhase::Paused)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        waited += 100;
    }
    // Leave several more ticks to run: a parked run must not keep re-posting.
    std::thread::sleep(std::time::Duration::from_millis(900));

    let paused = fixture.host.runner().state("r").unwrap().unwrap();
    assert_eq!(paused.phase, RunnerPhase::Paused);
    assert_eq!(paused.reason, RunnerReason::Limit);
    let lines = notes(&fixture);
    let check_ins = lines.iter().filter(|t| t.contains("checked in")).count();
    assert_eq!(
        check_ins, 1,
        "one line per pause, not one per tick: {lines:?}"
    );
}

#[test]
fn a_human_message_never_resumes_a_check_in_pause() {
    let fixture = Fixture::new("no-resume");
    fixture.start_loop();
    // Park it the way a real turn check-in would.
    fixture
        .host
        .runner()
        .pause_reason("r", RunnerReason::Limit, 2_000)
        .unwrap();
    let stopped = fixture.host.runner().state("r").unwrap().unwrap();
    assert_eq!(stopped.phase, RunnerPhase::Paused);

    // A person chatting is not an approval. The runner stays paused.
    let after_chat = eval_dispatch(
        &stopped,
        &RunnerWake::HumanMessage {
            room_id: "r".into(),
        },
        5_000,
    )
    .unwrap();
    assert_eq!(after_chat.snapshot.phase, RunnerPhase::Paused);
    assert!(
        after_chat.dispatch.is_none(),
        "chat must not dispatch a paused loop"
    );

    // Resume is what moves it, and a soft check-in needs no limit edit.
    let resumed = fixture.action(&serde_json::to_value(&stopped).unwrap(), "resume");
    assert_eq!(resumed["applied"]["phase"], "scheduled");
}
