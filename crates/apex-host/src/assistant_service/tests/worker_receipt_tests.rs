use super::*;

fn block_receipt(f: &Fixture) -> PathBuf {
    let ledger = crate::authority_file::fixture_path(&f.data.join("assistant-tasks-v1.json"));
    let pending = ledger.with_extension(format!("authority-{}.pending", std::process::id()));
    let path = pending.clone();
    DISPATCH_STEPS.lock().unwrap().insert(
        (f.data.clone(), "finish"),
        Box::new(move || std::fs::create_dir(path).unwrap()),
    );
    pending
}

fn wait_until(f: &Fixture, ready: impl Fn() -> bool) {
    f.runtime.block_on(async {
        tokio::time::timeout(TASK_WAIT, async {
            while !ready() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the worker did not drain");
    });
}

#[test]
fn retry_only_the_final_write_and_honor_stop_while_saving() {
    for stop in [false, true] {
        let f = fixture();
        let pending = block_receipt(&f);
        let host = f.host.clone();
        DISPATCH_STEPS.lock().unwrap().insert(
            (f.data.clone(), "finish-retry"),
            Box::new(move || {
                std::fs::remove_dir(pending).unwrap();
                if stop {
                    let task = host.assistant_tasks.list(None).unwrap().pop().unwrap();
                    host.room_stop_checked(task.execution_thread_id.unwrap(), None)
                        .unwrap();
                }
            }),
        );
        let mut request = input(&f, "receipt-retry");
        request.mode = TaskMode::ReadOnly;
        let response = f
            .runtime
            .block_on(f.host.assistant_message_with(request, handoff))
            .unwrap();
        let original: AssistantTask = serde_json::from_value(response["task"].clone()).unwrap();
        wait_until(&f, || {
            !saved_task(&f, &original).attempts.is_empty()
                && !f
                    .host
                    .assistant_runs
                    .lock()
                    .unwrap()
                    .contains_key(&original.id)
        });
        assert!(!DISPATCH_STEPS
            .lock()
            .unwrap()
            .contains_key(&(f.data.clone(), "finish-retry")));
        let saved = saved_task(&f, &original);
        let expected = if stop {
            TaskStatus::Cancelled
        } else {
            TaskStatus::ReadyForReview
        };
        assert_eq!(saved.status, expected);
        assert_eq!(saved.attempts.len(), 1);
        assert_eq!(saved.attempts[0].status, expected);
        assert!(saved.attempts[0].finished_at_ms.is_some());
        assert_eq!(
            saved.result.as_deref(),
            Some("The requested change is complete.")
        );
        let texts = room_texts(&f, saved.execution_thread_id.as_deref().unwrap());
        assert_eq!(
            texts
                .iter()
                .filter(|m| m.as_str() == "The requested change is complete.")
                .count(),
            1
        );
        assert!(!texts.iter().any(|m| m.contains("save the final status")));
    }
}

#[test]
fn persistent_write_refusal_warns_and_leaves_explicit_stop_without_rerunning() {
    let f = fixture();
    let (task, assistant) = hung_delegation(&f, "receipt-failure");
    let id = task.execution_thread_id.as_ref().unwrap();
    let run = f.host.assistant_runs.lock().unwrap()[&task.id].clone();
    let pending = block_receipt(&f);
    f.host.room_stop_checked(id.clone(), None).unwrap();
    wait_until(&f, || run.finished.load(Ordering::SeqCst));
    assert!(run
        .error
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .contains("Could not save protected assistant tasks"));
    let stale = saved_task(&f, &task);
    assert_eq!(stale.status, TaskStatus::Running);
    assert_eq!(stale.attempts.len(), 1);
    assert_eq!(stale.attempts[0].run_id, task.attempts[0].run_id);
    assert!(stale.attempts[0].finished_at_ms.is_none());
    assert!(!f.host.assistant_runs.lock().unwrap().contains_key(&task.id));
    for messages in [room_texts(&f, id), watchdog_messages(&f, &assistant)] {
        let warnings = messages
            .iter()
            .filter(|text| text.contains("save the final status"))
            .collect::<Vec<_>>();
        assert_eq!(warnings.len(), 1, "{messages:?}");
        assert!(warnings[0].contains("stop the job"));
        assert!(!warnings[0].contains("protected assistant tasks"));
    }
    std::fs::remove_dir(pending).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(saved_task(&f, &task), stale);
    let stopped = act_on(&f, &stale, "cancel");
    assert_eq!(stopped.status, TaskStatus::Cancelled);
    assert_eq!(stopped.attempts.len(), 1);
    assert_eq!(stopped.attempts[0].run_id, task.attempts[0].run_id);
    assert!(stopped.attempts[0].finished_at_ms.is_some());
}

#[test]
fn a_late_save_never_retires_or_reports_another_attempt() {
    let f = fixture();
    let (task, assistant) = hung_delegation(&f, "receipt-moved");
    let id = task.execution_thread_id.as_ref().unwrap();
    let first = f.host.assistant_runs.lock().unwrap()[&task.id].clone();
    let next = Arc::new(AssistantRun::new());
    let pending = block_receipt(&f);
    let host = f.host.clone();
    let replacement = next.clone();
    let key = task.id.clone();
    DISPATCH_STEPS.lock().unwrap().insert(
        (f.data.clone(), "finish-retry"),
        Box::new(move || {
            std::fs::remove_dir(pending).unwrap();
            let jobs = &host.assistant_tasks;
            let latest = jobs.get(&key).unwrap().unwrap();
            let over = jobs
                .transition(
                    &key,
                    latest.revision,
                    &latest.owner,
                    TaskStatus::Interrupted,
                    None,
                )
                .unwrap();
            jobs.begin_attempt(&key, over.revision, &over.owner)
                .unwrap();
            host.assistant_runs.lock().unwrap().insert(key, replacement);
        }),
    );
    f.host.room_stop_checked(id.clone(), None).unwrap();
    wait_until(&f, || first.finished.load(Ordering::SeqCst));
    let active = f
        .host
        .assistant_runs
        .lock()
        .unwrap()
        .remove(&task.id)
        .unwrap();
    assert!(Arc::ptr_eq(&active, &next));
    assert!(!active.finished.load(Ordering::SeqCst));
    let current = saved_task(&f, &task);
    assert_eq!(current.status, TaskStatus::Running);
    assert_eq!(current.attempts.len(), 2);
    assert_eq!(current.attempts[0].status, TaskStatus::Interrupted);
    assert!(current.attempts[1].finished_at_ms.is_none());
    for messages in [room_texts(&f, id), watchdog_messages(&f, &assistant)] {
        assert!(!messages.iter().any(|m| m.contains("save the final status")));
    }
}

#[test]
fn a_late_stop_or_pause_replaces_the_entire_budget_pause_receipt() {
    for cause in ["stop", "pause", "watchdog"] {
        let f = fixture();
        let (ready, thread) = reviewable_task(&f, "receipt-control");
        let (task, run_id) = f
            .host
            .assistant_tasks
            .begin_attempt(&ready.id, ready.revision, &ready.owner)
            .unwrap();
        let run = Arc::new(AssistantRun::new());
        run.budget_pause.store(true, Ordering::SeqCst);
        *f.host.handle(&thread).unwrap().task_run_id.lock().unwrap() = Some(run_id.clone());
        f.host
            .assistant_runs
            .lock()
            .unwrap()
            .insert(task.id.clone(), run.clone());
        let pending = block_receipt(&f);
        let control = run.clone();
        DISPATCH_STEPS.lock().unwrap().insert(
            (f.data.clone(), "finish-retry"),
            Box::new(move || {
                std::fs::remove_dir(pending).unwrap();
                control
                    .manual_pause
                    .store(cause == "pause", Ordering::SeqCst);
                control
                    .watchdog_stop
                    .store(cause == "watchdog", Ordering::SeqCst);
                control.cancel();
            }),
        );
        let before = task.result_data.as_ref().unwrap()["taskHistory"]
            .as_array()
            .unwrap()
            .len();
        let outcome = TaskOutcome {
            status: TaskStatus::NeedsYou,
            result: Some("Original worker report".into()),
            result_data: task.result_data.clone(),
            usage: None,
        };
        let saved = f.runtime.block_on(
            f.host
                .save_worker_receipt(&task.id, &run_id, &thread, &run, outcome),
        );
        let expected = if cause == "stop" {
            TaskStatus::Cancelled
        } else {
            TaskStatus::Interrupted
        };
        assert_eq!(saved, Some(expected));
        let settled = saved_task(&f, &task);
        assert_eq!(settled.attempts.len(), task.attempts.len());
        let result = settled.result.as_deref().unwrap();
        match cause {
            "stop" => assert_eq!(result, "Original worker report"),
            "pause" => assert!(result.starts_with("Stopped safely for pause.")),
            _ => assert_eq!(result, crate::assistant_watchdog::RESTARTED_RESULT),
        }
        assert_eq!(
            settled.attempts.last().unwrap().result.as_deref(),
            Some(result)
        );
        let data = settled.result_data.as_ref().unwrap();
        assert_eq!(data["budgetPaused"], false);
        let history = data["taskHistory"].as_array().unwrap();
        assert_eq!(history.len(), before + 1);
        assert_eq!(history.last().unwrap()["kind"], "result");
        assert_eq!(history.last().unwrap()["text"], result);
        f.host.assistant_runs.lock().unwrap().remove(&task.id);
    }
}
