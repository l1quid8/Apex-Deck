use super::*;
use crate::Command;

fn direct(f: &Fixture, command: Command) -> Result<Value, String> {
    f.runtime
        .block_on(f.host.call_assuming_verified_ui_for_test(command))
}

fn teammate(access: Access) -> ParticipantConfig {
    profile(
        "maya",
        Backend::Scripted {
            lines: vec!["Maya checked the plan.".into()],
        },
        access,
    )
}

fn add_to(thread: &str, access: Access) -> Command {
    Command::RoomAddParticipant {
        id: thread.into(),
        participant: teammate(access),
    }
}

fn remove_from(thread: &str, worker: &str) -> Command {
    Command::RoomRemoveParticipant {
        id: thread.into(),
        participant: ParticipantId::new(worker),
    }
}

fn trash(thread: &str, trashed: bool) -> Command {
    Command::RoomSetTrashed {
        id: thread.into(),
        trashed,
    }
}

#[test]
fn protected_human_add_is_usable_in_the_same_thread_without_changing_the_original_assignment() {
    let f = fixture();
    let (task, thread) = reviewable_task(&f, "manual-worker");
    let maya = ParticipantId::new("maya");
    assert!(f
        .runtime
        .block_on(
            f.host
                .room_add_participant(thread.clone(), teammate(Access::Read))
        )
        .is_err());
    assert!(direct(&f, add_to(&thread, Access::Full)).is_err());
    direct(&f, add_to(&thread, Access::Read)).unwrap();
    assert!(direct(&f, remove_from(&thread, "null")).is_err());
    assert!(f
        .runtime
        .block_on(f.host.continue_thread_expected(
            &thread,
            Some("Try again".into()),
            vec![maya.clone()],
            Some(task.revision)
        ))
        .is_err());
    assert_eq!(saved_task(&f, &task), task);

    direct(
        &f,
        Command::RoomPostTo {
            id: thread.clone(),
            text: "Check the plan".into(),
            targets: vec![maya.clone()],
            respect_participant_holds: false,
            decision_key: None,
            interactive_answers: None,
            client_turn_id: None,
            max_bot_hops: None,
            client_message_id: None,
            keep_default: false,
            skills: vec![],
            reopen_after_attempts: None,
        },
    )
    .unwrap();
    let next = end_of_attempt(&f, &task.id, 2);
    settled(&f, &next);
    assert_eq!(next.workers, task.workers);
    assert_eq!(next.destination, task.destination);
    assert_eq!(next.execution_thread_id, task.execution_thread_id);
    assert_eq!(next.result.as_deref(), Some("Maya checked the plan."));
    assert!(f
        .runtime
        .block_on(f.host.room_remove_participant(thread.clone(), maya.clone()))
        .is_err());
    direct(&f, remove_from(&thread, "maya")).unwrap();
    assert!(f
        .runtime
        .block_on(
            f.host
                .room_post_to(thread.clone(), "Stale target".into(), vec![maya])
        )
        .is_err());
    assert_eq!(saved_task(&f, &task).attempts.len(), 2);
    assert_eq!(
        f.host
            .store()
            .room(&thread)
            .unwrap()
            .unwrap()
            .snapshot
            .participants
            .len(),
        1
    );
}

#[test]
fn isolated_agent_stays_in_its_copy_and_a_linked_grant_cannot_expand() {
    let f = fixture();
    let (task, thread) = reviewable_task_in(&f, "isolated-teammate", TaskMode::Isolated);
    assert!(direct(&f, trash(&thread, true)).is_err());
    let cwd = f.host.store().room(&thread).unwrap().unwrap().cwd;
    let api = profile(
        "other",
        Backend::OpenAiCompatible {
            base_url: "http://127.0.0.1:1".into(),
            model: "fixture".into(),
            api_key_env: None,
        },
        Access::Read,
    );
    assert!(direct(
        &f,
        Command::RoomAddParticipant {
            id: thread.clone(),
            participant: api
        }
    )
    .is_err());
    direct(&f, add_to(&thread, Access::Edits)).unwrap();
    assert_ne!(cwd.as_deref(), Some(f.owner.cwd.as_str()));
    f.runtime
        .block_on(f.host.room_post_to(
            thread.clone(),
            "Check our copy".into(),
            vec![ParticipantId::new("maya")],
        ))
        .unwrap();
    let next = end_of_attempt(&f, &task.id, 2);
    settled(&f, &next);
    assert_eq!(next.status, TaskStatus::ReadyForReview);
    assert_eq!(f.host.store().room(&thread).unwrap().unwrap().cwd, cwd);
    direct(&f, remove_from(&thread, "maya")).unwrap();
    let mut data = next.result_data.clone().unwrap();
    data["delegationContext"] = json!([{"source":"projectRequest"}]);
    f.host
        .assistant_tasks
        .set_result_data(&next.id, next.revision, &next.owner, Some(data))
        .unwrap();
    assert!(direct(&f, add_to(&thread, Access::Read))
        .unwrap_err()
        .contains("linked project"));
    assert_eq!(saved_task(&f, &task).workers, task.workers);
}

#[test]
fn stopping_a_single_delegated_worker_does_not_cancel_other_replies() {
    let f = fixture();
    let (task, _) = hung_team(&f, "stop-a-worker", &["hung", "second"]);
    let thread = task.execution_thread_id.as_deref().unwrap();
    let attempt = task.attempts.last().unwrap();
    assert!(direct(&f, trash(thread, true)).is_err());
    direct(&f, add_to(thread, Access::Read)).unwrap();
    assert!(f
        .host
        .stop_worker_in_attempt(thread, &task.id, "older", "hung")
        .is_err());
    assert!(f
        .host
        .stop_worker_in_attempt(thread, &task.id, &attempt.run_id, "maya")
        .is_err());
    let handle = f.host.handle(thread).unwrap();
    f.host.room_event(
        thread,
        RoomEvent::WorkStep {
            id: ParticipantId::new("hung"),
            step: apex_core::work_steps::WorkStep {
                key: "build".into(),
                parent: None,
                kind: apex_core::work_steps::StepKind::Command,
                label: "build".into(),
                folder: None,
                detail: String::new(),
                output: None,
                status: apex_core::work_steps::StepStatus::Running,
                exit_code: None,
                duration_ms: None,
                output_cut: false,
            },
        },
    );
    assert!(handle.worker_activity().1);
    f.host
        .stop_worker_in_attempt(thread, &task.id, &attempt.run_id, "hung")
        .unwrap();
    let deadline = std::time::Instant::now() + TASK_WAIT;
    while handle
        .runtime
        .participant_slot_busy(&ParticipantId::new("hung"))
    {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !handle.worker_activity().1,
        "stopped command cannot extend its sibling's watchdog"
    );
    assert!(handle
        .runtime
        .participant_slot_busy(&ParticipantId::new("second")));
    assert!(!f.host.assistant_runs.lock().unwrap()[&task.id]
        .stop
        .load(Ordering::SeqCst));
    assert!(f
        .host
        .stop_worker_in_attempt(thread, &task.id, &attempt.run_id, "hung")
        .is_err());
    direct(
        &f,
        Command::RoomStop {
            id: thread.into(),
            participant: None,
            steer_attempt: None,
        },
    )
    .unwrap();
    assert_eq!(
        end_of_attempt(&f, &task.id, 1).status,
        TaskStatus::Cancelled
    );
}

#[test]
fn stop_then_recoverable_trash_keeps_the_attempt_history_and_requires_restore_before_reopen() {
    let f = fixture();
    let (task, _) = hung_delegation(&f, "stop-to-trash");
    let thread = task.execution_thread_id.as_deref().unwrap();
    direct(
        &f,
        Command::RoomStop {
            id: thread.into(),
            participant: Some(ParticipantId::new("hung")),
            steer_attempt: None,
        },
    )
    .unwrap();
    let stopped = end_of_attempt(&f, &task.id, 1);
    settled(&f, &stopped);
    assert_eq!(stopped.status, TaskStatus::Cancelled);
    let before = saved_transcript(&f, thread);
    direct(&f, trash(thread, true)).unwrap();
    let post = |worker: &str| {
        f.runtime.block_on(f.host.room_post_to_with_skills(
            thread.into(),
            "Check again".into(),
            vec![],
            vec![ParticipantId::new(worker)],
            None,
            apex_core::GeneratedUiCapability::Unsupported,
            false,
            false,
            Some(1),
        ))
    };
    assert!(post("hung").unwrap_err().contains("Trash"));
    assert_eq!(saved_task(&f, &task), stopped);
    assert_eq!(saved_transcript(&f, thread), before);
    assert!(!f
        .host
        .assistant_tasks
        .execution(thread)
        .unwrap()
        .unwrap()
        .is_tombstoned());
    direct(&f, trash(thread, false)).unwrap();
    direct(&f, add_to(thread, Access::Read)).unwrap();
    post("maya").unwrap();
    let second = end_of_attempt(&f, &task.id, 2);
    settled(&f, &second);
    assert_eq!(second.result.as_deref(), Some("Maya checked the plan."));
    f.runtime
        .block_on(f.host.room_post_to(
            thread.into(),
            "Check independently".into(),
            vec![ParticipantId::new("hung")],
        ))
        .unwrap();
    wait_for_attempt(&f, &task.id, 3);
    f.host.room_stop(thread.into(), None);
    let third = end_of_attempt(&f, &task.id, 3);
    assert_eq!(third.status, TaskStatus::Cancelled);
    assert_ne!(third.result, second.result);
}

#[tokio::test]
async fn approved_roster_change_rechecks_the_live_profile_and_project_after_waiting_for_checkout() {
    use crate::personal_handoff::thread_actions::tests::fixture as worker_fixture;
    use crate::personal_worker::rooms::{ADD, REMOVE};

    let (host, root, assistant_id, task) = worker_fixture("final-authority", TaskMode::ReadOnly);
    let thread = task.execution_thread_id.as_deref().unwrap();
    let action = |tool| {
        host.resolve_thread_action(
            &host.personal_get(&assistant_id).unwrap(),
            tool,
            &[thread.into(), "partner".into()],
        )
        .unwrap()
        .unwrap()
        .0
    };
    let handle = host.handle(thread).unwrap();
    let roster = || {
        host.store()
            .room(thread)
            .unwrap()
            .unwrap()
            .snapshot
            .participants
    };
    let before = roster();
    let first = action(ADD);
    let blocked = handle.lock_checkout_exclusive().await;
    let mut pending = Box::pin(host.confirm_thread_action(&first));
    assert!(futures::poll!(&mut pending).is_pending());
    let mut session = host.store().session().unwrap().unwrap();
    let profile = session["profiles"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["id"] == "partner")
        .unwrap();
    profile["persona"] = json!("A different saved profile");
    host.session_save(session).unwrap();
    drop(blocked);
    assert!(pending.await.is_err());
    assert_eq!(roster(), before);
    let fresh = action(ADD);
    assert_ne!(first.fingerprint, fresh.fingerprint);
    host.confirm_thread_action(&fresh).await.unwrap();
    let added = roster();
    let partner = added.iter().find(|p| p.id.as_str() == "partner").unwrap();
    assert_eq!(partner.persona, "A different saved profile");
    assert_eq!(partner.access, Access::Read);

    let request = format!("@{}-2", apex_core::mention_for(partner));
    let copies = host
        .add_requested_copies(thread, &handle, &request)
        .await
        .unwrap();
    assert_eq!(copies.ids.len(), 1);
    let with_copy = roster();
    let remove = action(REMOVE);
    assert!(host
        .confirm_thread_action(&remove)
        .await
        .unwrap_err()
        .contains("copies"));
    assert_eq!(roster(), with_copy);
    host.forget_agent_copies(thread, &handle, copies).await;
    assert_eq!(roster(), added);
    let remove = action(REMOVE);
    let blocked = handle.lock_checkout_exclusive().await;
    let mut waiting = Box::pin(host.confirm_thread_action(&remove));
    assert!(futures::poll!(&mut waiting).is_pending());
    host.change_assistant(&assistant_id, |a| {
        a.allowed_folders.clear();
        Ok(())
    })
    .unwrap();
    drop(blocked);
    assert!(waiting.await.is_err());
    assert_eq!(roster(), added);
    drop(handle);
    crate::personal_handoff::thread_actions::tests::teardown(host, root).await;
}

fn completed_read_only_review(host: &Host, task: &AssistantTask) -> AssistantTask {
    let jobs = &host.assistant_tasks;
    let (running, run) = jobs
        .claim_attempt(&task.id, task.revision, &task.owner, true, Vec::new(), |_| {})
        .unwrap();
    jobs
        .finish_attempt(
            &task.id,
            &run,
            TaskOutcome {
                status: TaskStatus::ReadyForReview,
                result: Some("Original findings".into()),
                result_data: running.result_data,
                usage: None,
            },
        )
        .unwrap()
}

#[tokio::test]
async fn empty_deleted_includes_only_the_exact_idle_hidden_read_only_review_batch() {
    use crate::assistant_tasks::HandoffPreparation;
    use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};
    use crate::personal_task_lifecycle::LifecycleInput;

    let (host, root, id, task) = fixture_with_attempt("empty-reviewed", TaskMode::ReadOnly);
    let jobs = &host.assistant_tasks;
    let file = root.join("files").join("sample.txt");
    std::fs::write(&file, b"keep this file").unwrap();
    let ready = completed_read_only_review(&host, &task);
    let assistant = &ready.lineage.as_ref().unwrap().assistant;
    assert!(jobs.purge_deleted(assistant, std::slice::from_ref(&task.id)).is_err());
    let hidden = jobs.lifecycle(&task.id, ready.revision, &task.owner, false).unwrap();
    let sibling = |key: &str| {
        let mut lineage = ready.lineage.clone().unwrap();
        lineage.delegation_id = key.into();
        HandoffPreparation {
            request_id: key.into(),
            batch_id: key.into(),
            owner: task.owner.clone(),
            revision: 1,
            original_request: "Review".into(),
            brief: "Related work".into(),
            destination: task.destination.clone().unwrap(),
            mode: task.mode,
            review_criteria: vec![],
            lineage: Some(lineage),
            context: None,
        }
    };
    let second = sibling("second");
    let other = jobs.prepare_handoff(second.clone()).unwrap();
    let other = jobs.transition(&other.id, other.revision, &other.owner, TaskStatus::Cancelled, None).unwrap();
    let other = jobs.lifecycle(&other.id, other.revision, &other.owner, false).unwrap();
    let visible = jobs.prepare_handoff(sibling("visible")).unwrap();
    let empty = || LifecycleInput {
        assistant_id: id.clone(),
        expected_host_id: None,
        expected_revision: host.personal_get(&id).unwrap().revision,
        action: "empty".into(),
        task: None,
        tasks: vec![],
        expected_deleted: vec![format!("delegated:{}", hidden.id), format!("delegated:{}", other.id)],
    };
    let mut stale = empty();
    stale.expected_revision += 1;
    assert!(host.personal_task_lifecycle(stale).await.is_err());
    let mut partial = empty();
    partial.expected_deleted.pop();
    assert!(host.personal_task_lifecycle(partial).await.is_err());
    let mut extra = empty();
    extra.expected_deleted.push(format!("delegated:{}", visible.id));
    assert!(host.personal_task_lifecycle(extra).await.is_err());
    host.assistant_runs.lock().unwrap().insert(hidden.id.clone(), Arc::new(AssistantRun::new()));
    assert!(host.personal_task_lifecycle(empty()).await.is_err());
    host.assistant_runs.lock().unwrap().remove(&hidden.id);
    let gate = host.checkout_gate(&root);
    gate.restore_hold(hidden.id.clone()).unwrap();
    assert!(host.personal_task_lifecycle(empty()).await.is_err());
    gate.release(&hidden.id);
    assert_eq!(jobs.get(&hidden.id).unwrap().unwrap(), hidden);
    assert_eq!(jobs.get(&other.id).unwrap().unwrap(), other);
    host.personal_task_lifecycle(empty()).await.unwrap();
    assert!(jobs.get(&hidden.id).unwrap().is_none());
    assert!(jobs.get(&other.id).unwrap().is_none());
    assert_eq!(jobs.get(&visible.id).unwrap().unwrap(), visible);
    assert!(jobs.execution("thread").unwrap().unwrap().is_tombstoned());
    assert!(jobs.prepare_handoff(second).is_err());
    assert!(host.store().room("thread").unwrap().is_some());
    assert_eq!(std::fs::read(file).unwrap(), b"keep this file");
    teardown(host, root).await;
}

#[tokio::test]
async fn read_only_review_survives_trash_alfred_removal_and_last_worker_replacement() {
    use crate::assistant_tasks::{can_remove, is_deleted};
    use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};
    use crate::personal_task_lifecycle::{LifecycleInput, TaskRef};

    let (host, root, id, task) = fixture_with_attempt("read-only-review", TaskMode::ReadOnly);
    let thread = task.execution_thread_id.as_deref().unwrap();
    let jobs = &host.assistant_tasks;
    let ready = completed_read_only_review(&host, &task);
    let ledger = || jobs.get(&task.id).unwrap().unwrap();
    let verified = |cmd| host.call_assuming_verified_ui_for_test(cmd);
    let post = |targets| host.room_post_to(thread.into(), "Check again".into(), targets);
    let roster = || host.store().room(thread).unwrap().unwrap().snapshot.participants;
    let change = |action: &str, paired: bool| LifecycleInput {
        assistant_id: id.clone(),
        expected_host_id: paired.then(|| "original".into()),
        expected_revision: host.personal_get(&id).unwrap().revision,
        action: action.into(),
        task: Some(TaskRef {
            source: "delegated".into(),
            task_id: task.id.clone(),
            revision: Some(ledger().revision),
        }),
        expected_deleted: vec![],
        tasks: vec![],
    };

    assert!(can_remove(&ready, false));
    assert!(ready.can_remove_original_worker());
    assert!(reopen_offer(&ready).is_none());
    verified(trash(thread, true)).await.unwrap();
    assert!(post(vec![ParticipantId::new("lead")]).await.is_err());
    verified(trash(thread, false)).await.unwrap();
    assert_eq!(ledger(), ready);
    for paired in [false, true] {
        host.personal_task_lifecycle(change("delete", paired)).await.unwrap();
        let removed = ledger();
        assert!(is_deleted(&removed));
        assert_eq!(removed.status, TaskStatus::ReadyForReview);
        assert_eq!(removed.attempts, ready.attempts);
        assert!(!removed.can_remove_original_worker());
        assert!(!can_remove(&removed, false));
        assert!(post(vec![ParticipantId::new("lead")]).await.is_err());
        assert!(jobs.purge_exact(&[(task.id.clone(), removed.revision, task.owner.clone())], None).is_err());
        host.personal_task_lifecycle(change("restore", paired)).await.unwrap();
        let restored = ledger();
        assert!(!is_deleted(&restored));
        assert!(restored.can_remove_original_worker());
        assert_eq!(restored.status, ready.status);
        assert_eq!(restored.result, ready.result);
        assert_eq!(restored.control, ready.control);
        assert_eq!(restored.attempts, ready.attempts);
    }
    let restored = ledger();
    verified(remove_from(thread, "lead")).await.unwrap();
    assert!(roster().is_empty());
    verified(add_to(thread, Access::Read)).await.unwrap();
    assert!(post(vec![]).await.is_err());
    assert!(post(vec![ParticipantId::new("lead")]).await.is_err());
    assert_eq!(ledger(), restored);
    post(vec![ParticipantId::new("maya")]).await.unwrap();
    host.wait_for_run_to_settle(&task.id).await.unwrap();
    let next = ledger();
    assert_eq!(next.attempts.len(), restored.attempts.len() + 1);
    assert_eq!(next.result.as_deref(), Some("Maya checked the plan."));
    assert_eq!(next.workers, task.workers);
    assert_eq!(next.destination, task.destination);
    let followup = next.attempts.last().unwrap();
    let run_events = next.conversation_events.iter()
        .filter(|e| e.run_id == followup.run_id)
        .collect::<Vec<_>>();
    assert!(run_events.iter().any(|e| e.kind == "result"));
    assert!(run_events.iter().all(|e| e.worker_id == "maya"), "{run_events:?}");
    assert_eq!(next.conversation_progress.as_ref().unwrap().participant_id, "maya");
    assert_eq!(host.task_conversation_view(&next)["workerNames"]["maya"], "maya");
    let notice = crate::personal_worker::delegation_reports::factual(&next, followup);
    assert!(notice.starts_with("maya") && notice.contains("Maya checked the plan."), "{notice}");
    let mut stopped = followup.clone();
    stopped.status = TaskStatus::Cancelled;
    stopped.result = None;
    let notice = crate::personal_worker::delegation_reports::factual(&next, &stopped);
    assert!(notice.starts_with("maya stopped"), "{notice}");
    assert_eq!(roster(), vec![teammate(Access::Read)]);
    teardown(host, root).await;
}

#[tokio::test]
async fn live_replacement_worker_stop_attributes_to_replacement_not_kicked_original() {
    use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};

    let (host, root, id, task) = fixture_with_attempt("replacement-live-stop", TaskMode::ReadOnly);
    let thread = task.execution_thread_id.as_deref().unwrap();
    let jobs = &host.assistant_tasks;
    let ready = completed_read_only_review(&host, &task);
    // Reconcile the earlier Lead attempts first, just as live execution does.
    host.reconcile_delegation_results().unwrap();
    let before_messages = host.personal_get(&id).unwrap().messages.len();
    let verified = |cmd| host.call_assuming_verified_ui_for_test(cmd);

    // Kick original worker ("lead" / "Lead") once attempt 1 is settled.
    verified(remove_from(thread, "lead")).await.unwrap();
    assert!(host
        .store()
        .room(thread)
        .unwrap()
        .unwrap()
        .snapshot
        .participants
        .is_empty());
    // Former participant keeps its human name in agent_names instead of falling back to an opaque ID.
    assert_eq!(host.agent_names(thread, &["lead".into()]), vec!["Lead".to_owned()]);

    // Add a live hung replacement worker ("maya" / "Negron") read-only.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let _server = std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming() {
            held.push(stream);
        }
    });
    let mut replacement = profile(
        "maya",
        Backend::OpenAiCompatible {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "fixture".into(),
            api_key_env: None,
        },
        Access::Read,
    );
    replacement.display_name = "Negron".into();
    verified(Command::RoomAddParticipant {
        id: thread.into(),
        participant: replacement.clone(),
    })
    .await
    .unwrap();

    // Start a follow-up targeting ONLY the replacement worker.
    host.room_post_to(
        thread.into(),
        "Double-check the pixel count".into(),
        vec![ParticipantId::new("maya")],
    )
    .await
    .unwrap();

    // Wait until the live replacement turn is active.
    let deadline = std::time::Instant::now() + TASK_WAIT;
    loop {
        let state = host.room_state(thread.into()).unwrap();
        let active = state["active"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|v| v.as_str() == Some("maya")));
        if active {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "replacement worker never entered active turn"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    // Stop the active replacement turn and wait for settlement.
    verified(Command::RoomStop {
        id: thread.into(),
        participant: None,
        steer_attempt: None,
    })
    .await
    .unwrap();
    host.wait_for_run_to_settle(&ready.id).await.unwrap();

    let latest = jobs.get(&ready.id).unwrap().unwrap();
    assert_eq!(latest.status, TaskStatus::Cancelled);
    assert_eq!(latest.workers, vec!["lead"], "original authorization stays intact");
    assert_eq!(latest.attempts.len(), ready.attempts.len() + 1);
    let stopped_attempt = latest.attempts.last().unwrap();
    assert_eq!(stopped_attempt.status, TaskStatus::Cancelled);
    assert_eq!(stopped_attempt.recipients.len(), 1);
    assert_eq!(stopped_attempt.recipients[0].id, "maya");
    assert_eq!(stopped_attempt.recipients[0].name, "Negron");
    // Prior attempt still attributes to the original worker.
    assert_eq!(latest.attempts[0].recipients(&latest)[0].id, "lead");
    assert_eq!(latest.attempts[0].recipients(&latest)[0].name, "Lead");

    // Reconcile into Alfred's conversation and verify the NEW stop report names Negron, never Lead.
    host.reconcile_delegation_results().unwrap();
    let assistant = host.personal_get(&id).unwrap();
    let new_reports: Vec<&str> = assistant.messages[before_messages..]
        .iter()
        .filter(|m| m.kind == "result" && m.task_id.as_deref() == Some(ready.id.as_str()))
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(new_reports.len(), 1, "expected exactly one new report for replacement stop: {new_reports:?}");
    let stop_report = new_reports[0];
    assert!(
        stop_report.starts_with("Negron stopped."),
        "replacement stop report must name Negron: {stop_report}"
    );
    assert!(
        !stop_report.contains("Lead"),
        "replacement stop report must never name absent original Lead: {stop_report}"
    );
    teardown(host, root).await;
}

#[tokio::test]
async fn settled_original_leaves_without_changing_grants_or_rejoining_on_retry() {
    use crate::personal_handoff::thread_actions::tests::fixture_with_attempt;
    let (host, root, _, task) = fixture_with_attempt("retire-worker", TaskMode::ReadOnly);
    let thread = task.execution_thread_id.as_deref().unwrap();
    let roster = || {
        host.store()
            .room(thread)
            .unwrap()
            .unwrap()
            .snapshot
            .participants
    };
    let ledger = || host.assistant_tasks.get(&task.id).unwrap().unwrap();
    let original = roster().pop().unwrap();
    let verified = |cmd| host.call_assuming_verified_ui_for_test(cmd);
    let post = |targets: Vec<ParticipantId>| {
        host.room_post_to_with_skills(
            thread.to_owned(),
            "Read the plan".into(),
            vec![],
            targets,
            None,
            apex_core::GeneratedUiCapability::Unsupported,
            false,
            false,
            Some(1),
        )
    };
    assert!(task.can_remove_original_worker());
    let mut done = task.clone();
    done.status = TaskStatus::Done;
    assert!(done.can_remove_original_worker());
    for key in [
        "pendingQuestions",
        "pendingApprovals",
        "leaseHeld",
        "deletedAtMs",
        "workerProfiles",
    ] {
        let mut blocked = task.clone();
        blocked.result_data.as_mut().unwrap()[key] = match key {
            "leaseHeld" => json!(true),
            "deletedAtMs" => json!(9),
            "workerProfiles" => json!([]),
            _ => json!([{"request":"pending"}]),
        };
        assert!(!blocked.can_remove_original_worker(), "{key}");
    }
    let mut blocked = task.clone();
    blocked.attempts.clear();
    assert!(!blocked.can_remove_original_worker());
    let mut blocked = task.clone();
    blocked.destination.as_mut().unwrap().new_thread = false;
    assert!(!blocked.can_remove_original_worker());
    let mut linked = task.clone();
    linked.result_data.as_mut().unwrap()["delegationContext"] =
        json!([{"source":"projectRequest"}]);
    assert!(!linked.can_remove_original_worker());
    assert!(host
        .room_remove_participant(thread.into(), original.id.clone())
        .await
        .is_err());
    verified(remove_from(thread, "lead")).await.unwrap();
    assert_eq!(ledger(), task);
    assert!(roster().is_empty());
    assert_eq!(
        host.store()
            .room(thread)
            .unwrap()
            .unwrap()
            .snapshot
            .former_participants[0]
            .id,
        original.id
    );
    assert!(verified(Command::RoomAddParticipant {
        id: thread.into(),
        participant: original.clone()
    })
    .await
    .is_err());
    assert!(verified(remove_from(thread, "lead")).await.is_err());
    verified(add_to(thread, Access::Read)).await.unwrap();
    let retry = AssistantActionInput {
        task_id: task.id.clone(),
        revision: task.revision,
        owner: task.owner.clone(),
        action: "retry".into(),
        mode: None,
        text: None,
        destination: None,
        new_worker_profiles: vec![],
        checks: None,
        spend_limit_micros: None,
    };
    assert!(host.assistant_task_action(retry).await.is_err());
    assert!(post(vec![]).await.is_err());
    assert!(post(vec![original.id.clone()]).await.is_err());
    assert!(post(vec![ParticipantId::new("maya"), original.id])
        .await
        .is_err());
    assert_eq!(ledger(), task);
    assert_eq!(roster(), vec![teammate(Access::Read)]);
    post(vec![ParticipantId::new("maya")]).await.unwrap();
    host.wait_for_run_to_settle(&task.id).await.unwrap();
    let next = ledger();
    assert_eq!(next.result.as_deref(), Some("Maya checked the plan."));
    assert_eq!(next.workers, task.workers);
    assert_eq!(next.destination, task.destination);
    assert_eq!(next.attempts.len(), 2);
    assert_eq!(next.attempts[0], task.attempts[0]);
    assert_eq!(roster(), vec![teammate(Access::Read)]);
    crate::personal_handoff::thread_actions::tests::teardown(host, root).await;
}

fn bound_worker(f: &Fixture, thread: &str, new_thread: bool) -> AssistantTask {
    let jobs = &f.host.assistant_tasks;
    let proposed = jobs
        .create_proposal(f.owner.clone(), "Review".into(), "Review".into())
        .unwrap();
    let destination = TaskDestination {
        thread_id: (!new_thread).then(|| "parent".into()),
        workers: vec!["null".into()],
        new_thread,
        new_thread_title: None,
    };
    let queued = jobs
        .set_destination(
            &proposed.id,
            proposed.revision,
            &f.owner,
            destination,
            proposed.brief,
        )
        .unwrap();
    jobs.bind_execution(
        &queued.id,
        queued.revision,
        &f.owner,
        thread.into(),
        TaskMode::ReadOnly,
        Some(json!({"executionPath": f.owner.cwd})),
    )
    .unwrap()
}

#[test]
fn saved_worker_access_is_enforced_before_adapters_and_persisted() {
    let f = fixture();
    let store = f.host.store();
    let thread = "saved-guard";
    let task = bound_worker(&f, thread, true);
    let mut saved = store.room("parent").unwrap().unwrap();
    saved.snapshot.participants[0].access = Access::Full;
    store.save_room(thread, &saved).unwrap();
    let plan = f
        .host
        .execution_room_plan(&task, thread, &f.owner.cwd, None, &task.workers, vec![])
        .unwrap();
    assert!(matches!(&plan, ExecutionRoom::Saved));
    f.host
        .open_execution_room(&task, thread, &f.owner.cwd, plan)
        .unwrap();
    let handle = f.host.handle(thread).unwrap();
    let current = || f.runtime.block_on(handle.room.lock()).configs();
    let stored = || store.room(thread).unwrap().unwrap().snapshot.participants;
    let mut expected = saved.snapshot.participants.clone();
    expected[0].access = Access::Read;
    assert_eq!(current(), expected);
    assert_eq!(stored(), expected);
    let custom = profile(
        "null",
        Backend::Cli {
            program: "not-executed".into(),
            args: vec![],
        },
        Access::Read,
    );
    let reason = f
        .runtime
        .block_on(
            f.host
                .room_update_participant(thread.into(), custom.clone()),
        )
        .unwrap_err();
    assert!(reason.contains("cannot enforce read-only"), "{reason}");
    assert_eq!(current(), expected);
    assert_eq!(stored(), expected);
    let invalid = "saved-custom";
    bound_worker(&f, invalid, false);
    saved.snapshot.participants = vec![custom];
    store.save_room(invalid, &saved).unwrap();
    let reason = f.host.open_saved_room(invalid).unwrap_err();
    assert!(reason.contains("cannot enforce read-only"), "{reason}");
    assert!(f.host.handle(invalid).is_err());
}

#[tokio::test]
async fn standing_worker_resume_preserves_reductions_and_never_grants_new_teammates() {
    use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};
    let (host, root, _, mut task) =
        fixture_with_attempt("standing-resume-guard", TaskMode::Isolated);
    let lead = profile("lead", Backend::Scripted { lines: vec![] }, Access::Edits);
    task.result_data.as_mut().unwrap()["standingTrust"] = json!(true);
    task.result_data.as_mut().unwrap()["alwaysAsk"] = json!([crate::alfred::policy::Ask::Files]);
    let mut profiles = vec![lead.clone(), teammate(Access::Read)];
    assert!(task.check_worker_access(&lead).is_err());
    task.restore_worker_access(&mut profiles).unwrap();
    assert_eq!(profiles[0].access, Access::Ask);
    assert_eq!(profiles[1].access, Access::Read);
    task.check_worker_access(&profiles[0]).unwrap();
    task.result_data.as_mut().unwrap()["alwaysAsk"] = json!([]);
    let mut initial = vec![lead];
    enforce_task_access(&task, &mut initial);
    assert_eq!(initial[0].access, Access::Full);
    task.restore_worker_access(&mut profiles).unwrap();
    assert_eq!(profiles[0].access, Access::Ask);
    assert_eq!(profiles[1].access, Access::Read);
    profiles[0].access = Access::Read;
    task.restore_worker_access(&mut profiles).unwrap();
    assert_eq!(profiles[0].access, Access::Read);
    teardown(host, root).await;
}

#[test]
fn binding_recovery_never_recreates_a_previously_saved_worker_thread() {
    let f = fixture();
    let parent = f.host.handle("parent").unwrap();
    let store = f.host.store();
    let mut saved = store.room("parent").unwrap().unwrap();
    saved.snapshot.participants[0].access = Access::Read;
    for (thread, new_thread) in [("bound-fork", false), ("bound-new", true)] {
        let bound = bound_worker(&f, thread, new_thread);
        let plan = || {
            f.host.execution_room_plan(
                &bound,
                thread,
                &f.owner.cwd,
                (!new_thread).then_some(&parent),
                &bound.workers,
                saved.snapshot.participants.clone(),
            )
        };
        if new_thread {
            assert!(matches!(plan(), Ok(ExecutionRoom::New(_))))
        } else {
            assert!(matches!(plan(), Ok(ExecutionRoom::Fork(_))))
        }
        store.save_room(thread, &saved).unwrap();
        assert!(matches!(plan(), Ok(ExecutionRoom::Saved)));
        let file = store.room_reader().unwrap().file(thread);
        std::fs::remove_file(&file).unwrap();
        assert!(matches!(plan(),Err(reason) if reason.contains("missing")));
        assert!(!file.exists());
    }
}
