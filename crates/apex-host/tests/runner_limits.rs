//! Conversational check-ins: soft turn/time pauses resume themselves, spend and
//! call caps stay hard, and schedule edits are in place.
use apex_host::runner::model::{RunnerLimits, RunnerSnapshot};
use apex_host::runner::scheduler::{Dispatch, RunnerAttemptKey};
use apex_host::runner::service::{
    limit_reached, RunnerActionInput, RunnerActionPayload, RunnerMutation, RunnerService, RunnerStartInput,
    RunnerStartPayload,
};
use apex_host::runner::{RunnerKind, RunnerPhase, RunnerReason};
use apex_host::{Host, HostPaths};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static REQUESTS: AtomicU64 = AtomicU64::new(1);

struct Fixture {
    host: Arc<Host>,
    root: std::path::PathBuf,
    _runtime: tokio::runtime::Runtime,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(
            HostPaths { data: root.join("data"), downloads: None },
            runtime.handle().clone(),
        );
        Self { host, root, _runtime: runtime }
    }
    fn service(&self) -> std::sync::MutexGuard<'_, RunnerService> { self.host.runner() }
    fn data(&self) -> std::path::PathBuf { self.root.join("data") }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn loop_limits() -> RunnerLimits {
    RunnerLimits { max_turns: None, ..RunnerLimits::default_loop_limits() }
}

fn start(service: &RunnerService, kind: RunnerKind, limits: RunnerLimits, now: u64) -> RunnerSnapshot {
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
    let runner = if kind == RunnerKind::Goal {
        RunnerStartPayload {
            schema_version: 1, kind, objective: Some("Fix it".into()), prompt: None, interval_seconds: None,
            workers: vec!["w".into()], checker: None, limits, checks: vec![],
        }
    } else {
        RunnerStartPayload {
            schema_version: 1, kind, objective: None, prompt: Some("Check the build".into()),
            interval_seconds: Some(600), workers: vec!["w".into()], checker: None, limits, checks: vec![],
        }
    };
    let input = RunnerStartInput { id: "r".into(), request_id: format!("start-{request}"), expected_room_revision: None, runner };
    match service.start(input, now).unwrap() {
        RunnerMutation::Applied(s) => s,
        other => panic!("start did not apply: {other:?}"),
    }
}

fn act(service: &RunnerService, snapshot: &RunnerSnapshot, action: &str, interval: Option<u64>, now: u64) -> Result<RunnerSnapshot, String> {
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
    let input = RunnerActionInput {
        id: "r".into(), runner_id: snapshot.id.clone(), expected_revision: snapshot.revision,
        request_id: format!("act-{request}"), action: RunnerActionPayload { action: action.into(), limits: None, interval_seconds: interval },
    };
    match service.action(input, now)? {
        RunnerMutation::Applied(s) => Ok(s),
        RunnerMutation::Conflict(cur) => Err(format!("conflict {cur:?}")),
    }
}

/// Reserve the in-flight attempt so usage grows the way a real dispatch does.
fn reserve(service: &RunnerService, snapshot: &RunnerSnapshot, now: u64) -> (RunnerAttemptKey, RunnerSnapshot) {
    let key = RunnerAttemptKey { runner_id: snapshot.id.clone(), generation: snapshot.generation, attempt_id: "a".into() };
    let dispatch = Dispatch {
        key: key.clone(), room_id: "r".into(), workers: vec!["w".into()], checker: None,
        kind: snapshot.kind.clone(), objective: snapshot.objective.clone(), prompt: snapshot.prompt.clone(),
    };
    (key, service.reserve_dispatch(&dispatch, now).unwrap())
}

#[test]
fn a_loop_gets_a_week_by_default_and_may_run_thirty_days() {
    let fixture = Fixture::new("loop-window");
    let service = fixture.service();
    let snap = start(&service, RunnerKind::Loop, RunnerLimits::default_limits(), 1_000);
    assert_eq!(snap.limits.lifetime_ms, 7 * 24 * 3600 * 1000, "a loop is an appointment, not a two hour goal");
    assert_eq!(snap.deadline_at, 1_000 + 7 * 24 * 3600 * 1000);
    assert_eq!(snap.limits.max_turns, None, "a loop has no turn cap by default");

    let mut month = RunnerLimits::default_loop_limits();
    month.lifetime_ms = 30 * 24 * 3600 * 1000;
    assert!(month.validate().is_ok(), "thirty days must be allowed");
    month.lifetime_ms = 31 * 24 * 3600 * 1000;
    assert!(month.validate().is_err(), "beyond thirty days must be refused");

    // A goal keeps its short window and its turn cap.
    service.remove("r").unwrap();
    let goal = start(&service, RunnerKind::Goal, RunnerLimits::default_limits(), 1_000);
    assert_eq!(goal.limits.lifetime_ms, 2 * 3600 * 1000);
    assert_eq!(goal.limits.max_turns, Some(30));
}

#[test]
fn a_turn_check_in_resumes_by_itself_and_a_spend_cap_does_not() {
    let fixture = Fixture::new("soft-hard");
    let service = fixture.service();

    // Soft: the turn cap is a check-in. Resume extends it and does not re-pause.
    let mut soft = loop_limits();
    soft.max_turns = Some(1);
    let snap = start(&service, RunnerKind::Loop, soft, 1_000);
    reserve(&service, &snap, 1_100);
    service.pause_reason("r", RunnerReason::CheckIn, 2_000).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    assert_eq!(paused.usage.turns, 1);
    let resumed = act(&service, &paused, "resume", None, 3_000).expect("a check-in must resume without a limit change");
    assert!(resumed.limits.max_turns.unwrap() > 1, "the window must grow so the next dispatch is not paused again");
    assert!(!limit_reached(&resumed, 3_000), "a resumed check-in must not immediately re-pause");
    assert_ne!(resumed.phase, RunnerPhase::Paused);

    // Hard: the spend cap refuses resume until the cap is raised.
    service.remove("r").unwrap();
    let mut hard = loop_limits();
    hard.max_cost_micros = Some(10_000);
    let snap = start(&service, RunnerKind::Loop, hard, 10_000);
    let (key, _) = reserve(&service, &snap, 10_100);
    service.record_usage("r", &key, "w", Some(10_000)).unwrap();
    let spent = service.state("r").unwrap().unwrap();
    assert!(spent.spend_cap_reached());
    service.pause_reason("r", RunnerReason::Limit, 11_000).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let err = act(&service, &paused, "resume", None, 12_000).unwrap_err();
    assert!(err.contains("limit"), "cost cap must stay hard: {err}");

    // Hard: so does the call cap.
    service.remove("r").unwrap();
    let mut calls = loop_limits();
    calls.max_invocations = Some(1);
    let snap = start(&service, RunnerKind::Loop, calls, 20_000);
    let (_, used) = reserve(&service, &snap, 20_100);
    assert!(used.invocation_cap_reached());
    assert!(!used.spend_cap_reached());
}

#[test]
fn a_soft_time_check_in_extends_the_deadline_on_resume() {
    let fixture = Fixture::new("soft-time");
    let service = fixture.service();
    let mut limits = loop_limits();
    limits.lifetime_ms = 60_000;
    let snap = start(&service, RunnerKind::Loop, limits, 1_000);
    let deadline = snap.deadline_at;
    service.pause_reason("r", RunnerReason::CheckIn, deadline + 1).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let resumed = act(&service, &paused, "resume", None, deadline + 500).unwrap();
    assert!(resumed.deadline_at > deadline, "resume must move the deadline forward");
    assert!(!limit_reached(&resumed, deadline + 500));
}

#[test]
fn update_interval_keeps_usage_and_history_in_place() {
    let fixture = Fixture::new("interval");
    let service = fixture.service();
    let snap = start(&service, RunnerKind::Loop, loop_limits(), 1_000);
    let (key, _) = reserve(&service, &snap, 1_100);
    service.finish_attempt("r", &key, "not a report", None, None, 1_200).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let resumed = act(&service, &paused, "resume", None, 2_000).unwrap();
    assert_eq!(resumed.phase, RunnerPhase::Scheduled);
    let before = resumed.clone();
    let edited = act(&service, &resumed, "update_interval", Some(90), 2_000).unwrap();
    assert_eq!(edited.interval_seconds, Some(90));
    assert_eq!(edited.usage.turns, before.usage.turns, "a schedule edit must not reset usage");
    assert_eq!(edited.reply_seqs, before.reply_seqs);
    assert_eq!(edited.generation, before.generation);
    assert_eq!(edited.next_run_at, Some(2_000 + 90_000), "a waiting slot follows the new cadence");
    assert_eq!(edited.started_at, before.started_at);
}

#[test]
fn update_interval_is_loop_only_bounded_and_conflict_safe() {
    let fixture = Fixture::new("interval-guard");
    let service = fixture.service();
    let snap = start(&service, RunnerKind::Loop, loop_limits(), 1_000);
    assert!(act(&service, &snap, "update_interval", Some(5), 1_000).unwrap_err().contains("interval"));
    assert!(act(&service, &snap, "update_interval", Some(60 * 60 * 25), 1_000).unwrap_err().contains("interval"));
    assert!(act(&service, &snap, "update_interval", None, 1_000).unwrap_err().contains("intervalSeconds"));

    let mut stale = snap.clone();
    stale.revision = 999;
    assert!(act(&service, &stale, "update_interval", Some(60), 1_000).unwrap_err().contains("conflict"));

    service.remove("r").unwrap();
    let goal = start(&service, RunnerKind::Goal, RunnerLimits::default_limits(), 5_000);
    assert!(act(&service, &goal, "update_interval", Some(60), 5_000).unwrap_err().contains("loop"));
}

#[test]
fn a_seven_day_loop_survives_a_restart() {
    let fixture = Fixture::new("restart");
    {
        let service = fixture.service();
        start(&service, RunnerKind::Loop, loop_limits(), 1_000);
    }
    let reopened = RunnerService::new(fixture.data());
    let loaded = reopened.state("r").unwrap().unwrap();
    assert_eq!(loaded.limits.lifetime_ms, 7 * 24 * 3600 * 1000);
    assert_eq!(loaded.interval_seconds, Some(600));
    assert!(!limit_reached(&loaded, 1_000 + 6 * 24 * 3600 * 1000), "six days in a week-long loop is not a limit");
    assert!(limit_reached(&loaded, 1_000 + 7 * 24 * 3600 * 1000 + 1));
}
