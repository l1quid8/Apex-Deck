//! The quiet listing that feeds the sidebar markers, and the rule that a human
//! message never resumes a paused runner by itself.
use apex_host::runner::model::RunnerLimits;
use apex_host::runner::scheduler::{eval_dispatch, RunnerWake};
use apex_host::runner::service::{RunnerActionInput, RunnerActionPayload, RunnerMutation, RunnerStartInput, RunnerStartPayload};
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

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("runner-list-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(
            HostPaths { data: root.join("data"), downloads: None },
            runtime.handle().clone(),
        );
        use apex_core::Participant;
        let config = apex_core::testing::ScriptedParticipant::new("w1", &[]).config().clone();
        host.room_create("r".into(), vec![config], apex_core::RoomOptions::default(), None).unwrap();
        Self { host, root, runtime }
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
                schema_version: 1, kind: RunnerKind::Loop, objective: None, prompt: Some("Check the build".into()),
                interval_seconds: Some(600), workers: vec!["w1".into()], checker: None,
                limits: RunnerLimits::default_loop_limits(), checks: vec![],
            },
        };
        let RunnerMutation::Applied(s) = self.host.runner().start(input, 1_000).unwrap() else { panic!("loop start conflicted") };
        serde_json::to_value(s).unwrap()
    }
    fn action(&self, snapshot: &serde_json::Value, action: &str) -> serde_json::Value {
        let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
        let input = RunnerActionInput {
            id: "r".into(),
            runner_id: snapshot["id"].as_str().unwrap().into(),
            expected_revision: snapshot["revision"].as_u64().unwrap(),
            request_id: format!("act-{request}"),
            action: RunnerActionPayload { action: action.into(), limits: None, interval_seconds: None },
        };
        self.runtime.block_on(self.host.room_runner_action(input)).unwrap()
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
    let listed = fixture.call(json!({"cmd":"room_runners_list","args":{}})).unwrap();
    assert!(listed["hostNow"].as_u64().is_some(), "a client needs the host clock to place the schedule");
    let runner = &listed["runners"]["r"];
    assert_eq!(runner["id"], snapshot["id"]);
    assert_eq!(runner["kind"], "loop");
    assert_eq!(runner["intervalSeconds"], 600);
    assert!(runner["hostNow"].as_u64().is_some());

    fixture.action(&snapshot, "end");
    let after = fixture.call(json!({"cmd":"room_runners_list","args":{}})).unwrap();
    assert!(after["runners"].get("r").is_none(), "an ended runner leaves the list");
}

#[test]
fn a_human_message_never_resumes_a_check_in_pause() {
    let fixture = Fixture::new("no-resume");
    fixture.start_loop();
    // Park it the way a real turn check-in would.
    fixture.host.runner().pause_reason("r", RunnerReason::CheckIn, 2_000).unwrap();
    let stopped = fixture.host.runner().state("r").unwrap().unwrap();
    assert_eq!(stopped.phase, RunnerPhase::Paused);

    // A person chatting is not an approval. The runner stays paused.
    let after_chat = eval_dispatch(&stopped, &RunnerWake::HumanMessage { room_id: "r".into() }, 5_000).unwrap();
    assert_eq!(after_chat.snapshot.phase, RunnerPhase::Paused);
    assert!(after_chat.dispatch.is_none(), "chat must not dispatch a paused loop");

    // Resume is what moves it, and a soft check-in needs no limit edit.
    let resumed = fixture.action(&serde_json::to_value(&stopped).unwrap(), "resume");
    assert_eq!(resumed["applied"]["phase"], "scheduled");
}
