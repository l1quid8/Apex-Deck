//! Conversational check-ins: soft turn/time pauses resume themselves, spend and
//! call caps stay hard, and schedule edits are in place.
use apex_host::runner::model::{RunnerLimitKind, RunnerLimits, RunnerSnapshot};
use apex_host::runner::scheduler::{Dispatch, RunnerAttemptKey};
use apex_host::runner::service::{
    limit_reached, RunnerActionInput, RunnerActionPayload, RunnerMutation, RunnerService,
    RunnerStartInput, RunnerStartPayload,
};
use apex_host::runner::{RunnerKind, RunnerPhase, RunnerReason};
use apex_host::{Host, HostPaths};
use serde_json::json;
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
        Self {
            host,
            root,
            _runtime: runtime,
        }
    }
    fn service(&self) -> std::sync::MutexGuard<'_, RunnerService> {
        self.host.runner()
    }
    fn data(&self) -> std::path::PathBuf {
        self.root.join("data")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn loop_limits() -> RunnerLimits {
    RunnerLimits {
        max_turns: None,
        ..RunnerLimits::default_loop_limits()
    }
}

fn start(
    service: &RunnerService,
    kind: RunnerKind,
    limits: RunnerLimits,
    now: u64,
) -> RunnerSnapshot {
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
    let runner = if kind == RunnerKind::Goal {
        RunnerStartPayload {
            schema_version: 1,
            kind,
            objective: Some("Fix it".into()),
            prompt: None,
            interval_seconds: None,
            workers: vec!["w".into()],
            checker: None,
            limits,
            checks: vec![],
        }
    } else {
        RunnerStartPayload {
            schema_version: 1,
            kind,
            objective: None,
            prompt: Some("Check the build".into()),
            interval_seconds: Some(600),
            workers: vec!["w".into()],
            checker: None,
            limits,
            checks: vec![],
        }
    };
    let input = RunnerStartInput {
        id: "r".into(),
        request_id: format!("start-{request}"),
        expected_room_revision: None,
        runner,
    };
    match service.start(input, now).unwrap() {
        RunnerMutation::Applied(s) => s,
        other => panic!("start did not apply: {other:?}"),
    }
}

fn act(
    service: &RunnerService,
    snapshot: &RunnerSnapshot,
    action: &str,
    interval: Option<u64>,
    now: u64,
) -> Result<RunnerSnapshot, String> {
    let request = REQUESTS.fetch_add(1, Ordering::SeqCst);
    let input = RunnerActionInput {
        id: "r".into(),
        runner_id: snapshot.id.clone(),
        expected_revision: snapshot.revision,
        request_id: format!("act-{request}"),
        action: RunnerActionPayload {
            action: action.into(),
            limits: None,
            interval_seconds: interval,
        },
    };
    match service.action(input, now)? {
        RunnerMutation::Applied(s) => Ok(s),
        RunnerMutation::Conflict(cur) => Err(format!("conflict {cur:?}")),
    }
}

/// Reserve the in-flight attempt so usage grows the way a real dispatch does.
fn reserve(
    service: &RunnerService,
    snapshot: &RunnerSnapshot,
    now: u64,
) -> (RunnerAttemptKey, RunnerSnapshot) {
    let key = RunnerAttemptKey {
        runner_id: snapshot.id.clone(),
        generation: snapshot.generation,
        attempt_id: "a".into(),
    };
    let dispatch = Dispatch {
        key: key.clone(),
        room_id: "r".into(),
        workers: vec!["w".into()],
        checker: None,
        kind: snapshot.kind.clone(),
        objective: snapshot.objective.clone(),
        prompt: snapshot.prompt.clone(),
    };
    (key, service.reserve_dispatch(&dispatch, now).unwrap())
}

#[test]
fn a_loop_gets_a_week_by_default_and_may_run_thirty_days() {
    let fixture = Fixture::new("loop-window");
    let service = fixture.service();
    // The caller picks the defaults for its kind: a loop start sends these.
    let snap = start(
        &service,
        RunnerKind::Loop,
        RunnerLimits::default_loop_limits(),
        1_000,
    );
    assert_eq!(
        snap.limits.lifetime_ms,
        7 * 24 * 3600 * 1000,
        "a loop is an appointment, not a two hour goal"
    );
    assert_eq!(snap.deadline_at, 1_000 + 7 * 24 * 3600 * 1000);
    assert_eq!(
        snap.limits.max_turns, None,
        "a loop has no turn cap by default"
    );

    let mut month = RunnerLimits::default_loop_limits();
    month.lifetime_ms = 30 * 24 * 3600 * 1000;
    assert!(month.validate().is_ok(), "thirty days must be allowed");
    month.lifetime_ms = 31 * 24 * 3600 * 1000;
    assert!(
        month.validate().is_err(),
        "beyond thirty days must be refused"
    );

    // A goal keeps its short window and its turn cap.
    service.remove("r").unwrap();
    let goal = start(
        &service,
        RunnerKind::Goal,
        RunnerLimits::default_limits(),
        1_000,
    );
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
    service
        .pause_reason("r", RunnerReason::Limit, 2_000)
        .unwrap();
    let paused = service.state("r").unwrap().unwrap();
    assert_eq!(paused.usage.turns, 1);
    let resumed = act(&service, &paused, "resume", None, 3_000)
        .expect("a check-in must resume without a limit change");
    assert_eq!(
        resumed.limits.max_turns,
        Some(1),
        "the configured cap itself is unchanged"
    );
    assert_eq!(
        resumed.window_turns, 0,
        "resume opens a fresh window so the next dispatch is not paused again"
    );
    assert!(
        !limit_reached(&resumed, 3_000),
        "a resumed check-in must not immediately re-pause"
    );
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
    service
        .pause_reason("r", RunnerReason::Limit, 11_000)
        .unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let err = act(&service, &paused, "resume", None, 12_000).unwrap_err();
    assert!(err.contains("spend cap"), "cost cap must stay hard: {err}");

    // Hard: so does the call cap.
    service.remove("r").unwrap();
    let mut calls = loop_limits();
    calls.max_invocations = Some(1);
    let snap = start(&service, RunnerKind::Loop, calls, 20_000);
    let (_, used) = reserve(&service, &snap, 20_100);
    assert!(used.invocation_cap_reached());
    assert!(!used.spend_cap_reached());
    service.pause_limit("r", 21_000).unwrap();
    let calls_paused = service.state("r").unwrap().unwrap();
    assert_eq!(calls_paused.reason, RunnerReason::Limit);
    assert_eq!(calls_paused.limit_kind, Some(RunnerLimitKind::Invocations));
    assert!(act(&service, &calls_paused, "resume", None, 22_000)
        .unwrap_err()
        .contains("call cap"));
}

/// A report the host accepts as ordinary progress, so a turn can finish without
/// completing or blocking the goal.
fn working_report() -> &'static str {
    "Step done.\n\n```apex-runner\n{\"version\":1,\"disposition\":\"working\",\"done\":\"step\",\"next\":\"next\",\"blocker\":null,\"criteria\":[]}\n```"
}

#[test]
fn a_soft_check_in_resumes_into_a_real_second_dispatch() {
    let fixture = Fixture::new("second-dispatch");
    let service = fixture.service();
    let mut limits = RunnerLimits::default_limits();
    limits.max_turns = Some(1);
    let snap = start(&service, RunnerKind::Goal, limits, 1_000);

    let (key, first) = reserve(&service, &snap, 1_100);
    assert_eq!(first.window_turns, 1);
    service
        .finish_attempt("r", &key, working_report(), None, None, 1_200)
        .unwrap();

    // The tick pauses on the spent turn, naming it as a check-in rather than a wall.
    service.pause_limit("r", 1_300).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    assert_eq!(paused.reason, RunnerReason::Limit);
    assert_eq!(paused.limit_kind, Some(RunnerLimitKind::CheckIn));
    assert!(
        paused.check_in_due(1_300),
        "the spent window is the reason for the pause"
    );

    let resumed = act(&service, &paused, "resume", None, 1_400).unwrap();
    assert_eq!(resumed.limit_kind, None, "resume clears the marker");
    assert!(!limit_reached(&resumed, 1_400));
    assert_eq!(
        resumed.usage.turns, 1,
        "totals stay cumulative across a check-in"
    );

    // The actual second dispatch, not just a phase flip.
    let (second_key, second) = reserve(&service, &resumed, 1_500);
    assert_eq!(
        second.generation, resumed.generation,
        "a check-in is not a new generation"
    );
    assert_eq!(second.usage.turns, 2);
    assert_eq!(second.window_turns, 1, "the new window counts on its own");
    service
        .finish_attempt("r", &second_key, working_report(), None, None, 1_600)
        .unwrap();
}

#[test]
fn repeated_check_ins_each_open_a_fresh_window() {
    let fixture = Fixture::new("repeat-check-in");
    let service = fixture.service();
    let mut limits = RunnerLimits::default_limits();
    limits.max_turns = Some(1);
    let snap = start(&service, RunnerKind::Goal, limits, 1_000);
    let (key, _) = reserve(&service, &snap, 1_100);
    service
        .finish_attempt("r", &key, working_report(), None, None, 1_200)
        .unwrap();

    let mut now = 1_300;
    let mut snap = service.state("r").unwrap().unwrap();
    for round in 1..=3 {
        service.pause_limit("r", now).unwrap();
        let paused = service.state("r").unwrap().unwrap();
        assert_eq!(
            paused.limit_kind,
            Some(RunnerLimitKind::CheckIn),
            "round {round}"
        );
        now += 100;
        snap = act(&service, &paused, "resume", None, now).unwrap();
        assert!(
            !limit_reached(&snap, now),
            "round {round} must not re-pause on resume"
        );
        assert_eq!(snap.usage.turns, round, "cumulative turns keep climbing");
        assert_eq!(snap.window_turns, 0, "round {round} starts a fresh window");
        now += 100;
        let (key, reserved) = reserve(&service, &snap, now);
        assert_eq!(
            reserved.usage.turns,
            round + 1,
            "round {round} really dispatches"
        );
        now += 100;
        service
            .finish_attempt("r", &key, working_report(), None, None, now)
            .unwrap();
        snap = service.state("r").unwrap().unwrap();
        now += 100;
    }
}

#[test]
fn ordinary_chat_leaves_a_pending_approval_waiting() {
    let fixture = Fixture::new("chat-pending");
    let service = fixture.service();
    let snap = start(
        &service,
        RunnerKind::Goal,
        RunnerLimits::default_limits(),
        1_000,
    );
    let (key, reserved) = reserve(&service, &snap, 1_100);
    service
        .waiting("r", &key, Some(("req-1".into(), RunnerReason::Approval)))
        .unwrap();
    let waiting = service.state("r").unwrap().unwrap();
    assert_eq!(waiting.phase, RunnerPhase::Waiting);
    assert_eq!(reserved.in_flight.is_some(), true);

    // A human types something unrelated. Chat does not approve or answer.
    let yielded = service.yield_to_human("r").unwrap();
    assert!(yielded.interrupted, "the live attempt is released");
    assert_eq!(
        yielded.awaiting.as_deref(),
        Some("req-1"),
        "the stale card is taken down, not answered"
    );
    let after = service.state("r").unwrap().unwrap();
    assert_eq!(
        after.pending_request_id,
        Some("req-1".into()),
        "the pending need survives chat"
    );
    assert_eq!(
        after.phase,
        RunnerPhase::Paused,
        "chat must not switch a waiting run to running"
    );
    assert_eq!(after.reason, RunnerReason::Approval);
    assert!(
        after.in_flight.is_none(),
        "the interrupted attempt is released"
    );
    assert_eq!(after.limit_kind, None);

    // Resume re-presents the need rather than assuming an answer.
    let resumed = act(&service, &after, "resume", None, 1_200).unwrap();
    assert_eq!(
        resumed.phase,
        RunnerPhase::Waiting,
        "resume waits on the unresolved request"
    );
    assert_eq!(resumed.pending_request_id, Some("req-1".into()));

    // Without a pending need the same call still releases the interrupted turn,
    // so the human's own reply owns the room.
    service.remove("r").unwrap();
    let snap = start(
        &service,
        RunnerKind::Goal,
        RunnerLimits::default_limits(),
        2_000,
    );
    reserve(&service, &snap, 2_100);
    let plain = service.yield_to_human("r").unwrap();
    assert!(plain.interrupted, "an in-flight turn yields to chat");
    assert_eq!(
        plain.awaiting, None,
        "nothing was pending, so nothing is taken down"
    );
    let yielded = service.state("r").unwrap().unwrap();
    assert_eq!(yielded.phase, RunnerPhase::Running);
    assert!(yielded.in_flight.is_none());
    assert_eq!(yielded.pending_request_id, None);
}

#[test]
fn only_a_loop_may_run_a_month() {
    let month = RunnerLimits {
        lifetime_ms: 30 * 24 * 3600 * 1000,
        ..RunnerLimits::default_limits()
    };
    assert!(month.validate_for_kind(&RunnerKind::Loop).is_ok());
    assert!(
        month.validate_for_kind(&RunnerKind::Goal).is_err(),
        "a goal reports back inside a day"
    );
    let day = RunnerLimits {
        lifetime_ms: 24 * 3600 * 1000,
        ..RunnerLimits::default_limits()
    };
    assert!(day.validate_for_kind(&RunnerKind::Goal).is_ok());
    assert!(day.validate_for_kind(&RunnerKind::Loop).is_ok());
}

#[test]
fn an_explicit_loop_call_cap_is_kept() {
    let fixture = Fixture::new("keep-cap");
    let service = fixture.service();
    let mut limits = loop_limits();
    limits.max_invocations = Some(120);
    let snap = start(&service, RunnerKind::Loop, limits, 1_000);
    assert_eq!(
        snap.limits.max_invocations,
        Some(120),
        "a supplied cap is not swapped for the default"
    );
}

#[test]
fn limit_kind_serializes_as_snake_case() {
    assert_eq!(
        serde_json::to_value(RunnerLimitKind::CheckIn).unwrap(),
        json!("check_in")
    );
    assert_eq!(
        serde_json::to_value(RunnerLimitKind::Cost).unwrap(),
        json!("cost")
    );
    assert_eq!(
        serde_json::to_value(RunnerLimitKind::Invocations).unwrap(),
        json!("invocations")
    );
    assert!(RunnerLimitKind::Cost.is_hard());
    assert!(RunnerLimitKind::Invocations.is_hard());
    assert!(!RunnerLimitKind::CheckIn.is_hard());
}

#[test]
fn a_soft_time_check_in_extends_the_deadline_on_resume() {
    let fixture = Fixture::new("soft-time");
    let service = fixture.service();
    let mut limits = loop_limits();
    limits.lifetime_ms = 60_000;
    let snap = start(&service, RunnerKind::Loop, limits, 1_000);
    let deadline = snap.deadline_at;
    service
        .pause_reason("r", RunnerReason::Limit, deadline + 1)
        .unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let resumed = act(&service, &paused, "resume", None, deadline + 500).unwrap();
    assert!(
        resumed.deadline_at > deadline,
        "resume must move the deadline forward"
    );
    assert!(!limit_reached(&resumed, deadline + 500));
}

#[test]
fn update_interval_keeps_usage_and_history_in_place() {
    let fixture = Fixture::new("interval");
    let service = fixture.service();
    let snap = start(&service, RunnerKind::Loop, loop_limits(), 1_000);
    let (key, _) = reserve(&service, &snap, 1_100);
    service
        .finish_attempt("r", &key, "not a report", None, None, 1_200)
        .unwrap();
    let paused = service.state("r").unwrap().unwrap();
    let resumed = act(&service, &paused, "resume", None, 2_000).unwrap();
    assert_eq!(resumed.phase, RunnerPhase::Scheduled);
    let before = resumed.clone();
    let edited = act(&service, &resumed, "update_interval", Some(90), 2_000).unwrap();
    assert_eq!(edited.interval_seconds, Some(90));
    assert_eq!(
        edited.usage.turns, before.usage.turns,
        "a schedule edit must not reset usage"
    );
    assert_eq!(edited.reply_seqs, before.reply_seqs);
    assert_eq!(edited.generation, before.generation);
    assert_eq!(
        edited.next_run_at,
        Some(2_000 + 90_000),
        "a waiting slot follows the new cadence"
    );
    assert_eq!(edited.started_at, before.started_at);
}

#[test]
fn update_interval_is_loop_only_bounded_and_conflict_safe() {
    let fixture = Fixture::new("interval-guard");
    let service = fixture.service();
    let snap = start(&service, RunnerKind::Loop, loop_limits(), 1_000);
    assert!(act(&service, &snap, "update_interval", Some(5), 1_000)
        .unwrap_err()
        .contains("interval"));
    assert!(act(
        &service,
        &snap,
        "update_interval",
        Some(60 * 60 * 25),
        1_000
    )
    .unwrap_err()
    .contains("interval"));
    assert!(act(&service, &snap, "update_interval", None, 1_000)
        .unwrap_err()
        .contains("intervalSeconds"));

    let mut stale = snap.clone();
    stale.revision = 999;
    assert!(act(&service, &stale, "update_interval", Some(60), 1_000)
        .unwrap_err()
        .contains("conflict"));

    service.remove("r").unwrap();
    let goal = start(
        &service,
        RunnerKind::Goal,
        RunnerLimits::default_limits(),
        5_000,
    );
    assert!(act(&service, &goal, "update_interval", Some(60), 5_000)
        .unwrap_err()
        .contains("loop"));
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
    assert!(
        !limit_reached(&loaded, 1_000 + 6 * 24 * 3600 * 1000),
        "six days in a week-long loop is not a limit"
    );
    assert!(limit_reached(&loaded, 1_000 + 7 * 24 * 3600 * 1000 + 1));
}

#[test]
fn raising_a_hard_cap_clears_limit_reason_and_resets_window_before_check() {
    let fixture = Fixture::new("raise-hard-cap");
    let service = fixture.service();
    let limits = RunnerLimits {
        max_turns: Some(1),
        max_cost_micros: Some(10_000),
        ..RunnerLimits::default_limits()
    };
    let snap = start(&service, RunnerKind::Goal, limits, 1_000);
    let (key, _) = reserve(&service, &snap, 1_100);
    // Hit both the turn check-in window and the hard cost cap.
    service
        .finish_attempt("r", &key, working_report(), None, Some(20_000), 1_200)
        .unwrap();
    service.pause_limit("r", 1_300).unwrap();
    let paused = service.state("r").unwrap().unwrap();
    assert_eq!(paused.phase, RunnerPhase::Paused);
    assert_eq!(paused.reason, RunnerReason::Limit);
    assert_eq!(paused.limit_kind, Some(RunnerLimitKind::Cost));
    assert_eq!(paused.window_turns, 1);

    let raised = RunnerLimits {
        max_turns: Some(1),
        max_cost_micros: Some(100_000),
        ..RunnerLimits::default_limits()
    };
    let edited = match service
        .action(
            RunnerActionInput {
                id: "r".into(),
                runner_id: paused.id.clone(),
                expected_revision: paused.revision,
                request_id: "raise-cap".into(),
                action: RunnerActionPayload {
                    action: "update_limits".into(),
                    interval_seconds: None,
                    limits: Some(raised),
                },
            },
            2_000,
        )
        .unwrap()
    {
        RunnerMutation::Applied(s) => s,
        other => panic!("update_limits did not apply: {other:?}"),
    };
    assert_eq!(edited.limit_kind, None);
    assert_eq!(
        edited.reason,
        RunnerReason::Human,
        "clearing limit_kind must also clear stale reason=limit so Resume is enabled"
    );
    assert_eq!(
        edited.window_turns, 0,
        "renewed window must be reset before evaluating limits"
    );
    let resumed = act(&service, &edited, "resume", None, 2_100).unwrap();
    assert_eq!(resumed.phase, RunnerPhase::Running);
    assert_eq!(resumed.reason, RunnerReason::None);
}
