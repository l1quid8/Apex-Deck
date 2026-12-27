use super::*;
use crate::assistant_tasks::{is_deleted, AssistantTask};
use crate::personal_task_lifecycle::{LifecycleInput, TaskRef};

fn request(task: &AssistantTask, revision: u64, action: &str) -> LifecycleInput {
    LifecycleInput {
        expected_host_id: Some("h".into()),
        assistant_id: "a".into(),
        expected_revision: revision,
        action: action.into(),
        task: Some(TaskRef {
            source: "delegated".into(),
            task_id: task.id.clone(),
            revision: Some(task.revision),
        }),
        tasks: vec![],
        expected_deleted: vec![],
    }
}

fn change_revision(host: &crate::Host) {
    host.change_assistant("a", |record| {
        record.style.push('x');
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn paired_stop_binds_both_revisions_and_replays_only_the_original_receipt() {
    let (host, root, task) = fixture();
    let mut input = control(&task, HandoffControlAction::Stop);
    assert!(serde_json::to_value(&input)
        .unwrap()
        .get("expectedHostId")
        .is_none());
    input.expected_host_id = Some("h".into());
    input.expected_revision = Some(host.personal_get("a").unwrap().revision);
    for wrong in [
        HandoffControlInput {
            expected_host_id: Some("other".into()),
            ..input.clone()
        },
        HandoffControlInput {
            expected_revision: None,
            ..input.clone()
        },
        HandoffControlInput {
            expected_task_revision: task.revision + 1,
            ..input.clone()
        },
        HandoffControlInput {
            action: HandoffControlAction::Continue,
            ..input.clone()
        },
        HandoffControlInput {
            action: HandoffControlAction::Retry,
            ..input.clone()
        },
        HandoffControlInput {
            question_id: Some("question".into()),
            ..input.clone()
        },
    ] {
        assert!(host.personal_handoff_control_impl(wrong).await.is_err());
    }
    let guard = host.assistant_apply.lock().await;
    let mut waiting = Box::pin(host.personal_handoff_control_impl(input.clone()));
    assert!(futures::poll!(&mut waiting).is_pending());
    change_revision(&host);
    drop(guard);
    assert!(waiting.await.is_err());
    assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
    input.expected_revision = Some(host.personal_get("a").unwrap().revision);
    let receipt = host
        .personal_handoff_control_impl(input.clone())
        .await
        .unwrap();
    assert_eq!(receipt.outcome, ControlOutcome::Stopped);
    let stopped = host.assistant_tasks.get(&task.id).unwrap().unwrap();
    assert_eq!(stopped.status, TaskStatus::Cancelled);
    change_revision(&host);
    assert_eq!(
        host.personal_handoff_control_impl(input.clone())
            .await
            .unwrap(),
        receipt
    );
    let mut changed = input.clone();
    changed.expected_revision = Some(host.personal_get("a").unwrap().revision);
    assert!(host.personal_handoff_control_impl(changed).await.is_err());
    std::fs::write(root.join("data/host-id"), "other").unwrap();
    assert!(host.personal_handoff_control_impl(input).await.is_err());
    assert_eq!(
        host.assistant_tasks.get(&task.id).unwrap().unwrap(),
        stopped
    );
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn paired_delete_is_single_settled_reversible_and_checks_inside_both_locks() {
    let (host, root, task) = fixture();
    let revision = host.personal_get("a").unwrap().revision;
    assert!(host
        .personal_task_lifecycle(request(&task, revision, "delete"))
        .await
        .is_err());
    assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
    let stopped = host
        .assistant_tasks
        .transition(
            &task.id,
            task.revision,
            &task.owner,
            TaskStatus::Cancelled,
            None,
        )
        .unwrap();
    let input = request(&stopped, revision, "delete");
    let target = input.task.clone().unwrap();
    for wrong in [
        LifecycleInput {
            expected_host_id: Some("other".into()),
            ..input.clone()
        },
        LifecycleInput {
            task: Some(TaskRef {
                source: "personal".into(),
                ..target.clone()
            }),
            ..input.clone()
        },
        LifecycleInput {
            task: Some(TaskRef {
                revision: None,
                ..target.clone()
            }),
            ..input.clone()
        },
        LifecycleInput {
            expected_deleted: vec![task.id.clone()],
            ..input.clone()
        },
        LifecycleInput {
            tasks: vec![target.clone()],
            ..input.clone()
        },
        LifecycleInput {
            task: None,
            tasks: vec![target.clone()],
            action: "purge".into(),
            ..input.clone()
        },
        LifecycleInput {
            task: None,
            action: "empty".into(),
            expected_deleted: vec![task.id.clone()],
            ..input.clone()
        },
        request(&task, revision, "delete"),
    ] {
        assert!(host.personal_task_lifecycle(wrong).await.is_err());
    }
    let local = LifecycleInput {
        expected_host_id: None,
        ..input.clone()
    };
    let active = Arc::new(crate::assistant_service::AssistantRun::new());
    host.assistant_runs
        .lock()
        .unwrap()
        .insert(task.id.clone(), active);
    for target in [input.clone(), local.clone()] {
        let reason = host.personal_task_lifecycle(target).await.unwrap_err();
        assert!(reason.contains("active task operation"), "{reason}");
    }
    host.assistant_runs.lock().unwrap().remove(&task.id);
    let gate = host.checkout_gate(std::path::Path::new(&task.owner.cwd));
    let lease = gate.acquire(task.id.clone(), Arc::default()).await.unwrap();
    for target in [input.clone(), local] {
        let reason = host.personal_task_lifecycle(target).await.unwrap_err();
        assert!(reason.contains("release its project"), "{reason}");
    }
    assert_eq!(
        host.assistant_tasks.get(&task.id).unwrap().unwrap(),
        stopped
    );
    drop(lease);
    let guard = host.assistant_apply.lock().await;
    let mut waiting = Box::pin(host.personal_task_lifecycle(input));
    assert!(futures::poll!(&mut waiting).is_pending());
    change_revision(&host);
    drop(guard);
    assert!(waiting.await.is_err());
    assert_eq!(
        host.assistant_tasks.get(&task.id).unwrap().unwrap(),
        stopped
    );
    let revision = host.personal_get("a").unwrap().revision;
    host.personal_task_lifecycle(request(&stopped, revision, "delete"))
        .await
        .unwrap();
    let deleted = host.assistant_tasks.get(&task.id).unwrap().unwrap();
    assert!(is_deleted(&deleted));
    assert!(host
        .personal_task_lifecycle(request(&deleted, revision, "restore"))
        .await
        .is_err());
    let revision = host.personal_get("a").unwrap().revision;
    assert!(host
        .personal_task_lifecycle(request(&deleted, revision, "delete"))
        .await
        .is_err());
    host.personal_task_lifecycle(request(&deleted, revision, "restore"))
        .await
        .unwrap();
    let restored = host.assistant_tasks.get(&task.id).unwrap().unwrap();
    assert!(!is_deleted(&restored));
    assert_eq!(restored.status, TaskStatus::Cancelled);
    assert_eq!(restored.attempts, stopped.attempts);
    assert_eq!(restored.control, stopped.control);
    assert!(!host.assistant_runs.lock().unwrap().contains_key(&task.id));
    let mut local = request(
        &restored,
        host.personal_get("a").unwrap().revision,
        "delete",
    );
    local.expected_host_id = None;
    host.personal_task_lifecycle(local).await.unwrap();
    assert!(is_deleted(
        &host.assistant_tasks.get(&task.id).unwrap().unwrap()
    ));
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}
