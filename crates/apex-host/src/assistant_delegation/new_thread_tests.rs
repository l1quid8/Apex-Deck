use super::*;

fn new_thread(f: &Fixture) -> DelegationInput {
    let workers = vec![
        profile("first", Backend::Scripted { lines: vec!["First finished.".into()] }, Access::Ask),
        profile("lead", Backend::Scripted { lines: vec!["Lead finished.".into()] }, Access::Ask),
        profile("other", Backend::Scripted { lines: vec!["Not selected.".into()] }, Access::Ask),
    ];
    let mut session = f.host.session().unwrap().unwrap().to_value();
    session["profiles"] = json!(workers);
    f.host.session_save(session).unwrap();
    let mut input = f.input.clone();
    input.destination = serde_json::from_value(json!({"threadId":null,"newThread":true,"newThreadTitle":"Login check","workers":["lead","first"]})).unwrap();
    input.mode = TaskMode::ReadOnly;
    input
}

fn assert_worker_opening(f: &Fixture, task: &AssistantTask, since: u64, policy: &str) {
    let id = task.execution_thread_id.as_ref().unwrap();
    let state = f.host.room_state(id.clone()).unwrap();
    let saved = f.host.store().room(id).unwrap().unwrap();
    let mut expected = saved.snapshot.transcript[0].clone();
    assert_eq!(expected.speaker, apex_core::Speaker::Human);
    assert!(expected.text.contains(policy));
    assert!(expected.text.contains(&task.brief));
    assert_eq!(task.original_request, "Please fix login in this project");
    expected.text = task.original_request.clone();
    assert_eq!(state["snapshot"]["transcript"][0], json!(expected));
    let events = f.host.events().since(since).unwrap();
    let opening = events.iter().find_map(|envelope| match &envelope.event {
        crate::events::HostEvent::Room {
            room,
            event: apex_core::RoomEvent::MessageAdded { message },
            ..
        } if room == id && message.seq == 0 => Some(message),
        _ => None,
    });
    assert_eq!(opening, Some(&expected));
}

#[test]
fn personal_new_thread_uses_selected_profiles_once() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let input = new_thread(&f);
    let since = f.host.events().last_seq();
    let receipt = f.host.prepare_personal_delegation(input.clone()).unwrap();
    let queued = task(&f, &receipt);
    assert_eq!(queued.workers, vec!["lead", "first"]);
    assert_eq!(queued.result_data.as_ref().unwrap()["workerProfiles"][0]["id"], "lead");
    f.host.redispatch_recovered_queued().unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_worker_opening(&f, &finished, since, "saved Full access");
    let execution = f.host.store().room(finished.execution_thread_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!(execution.snapshot.participants.iter().map(|p| p.id.to_string()).collect::<Vec<_>>(), vec!["lead", "first"]);
    assert!(execution.snapshot.participants.iter().all(|p| p.access == Access::Read));
    assert_eq!(f.host.prepare_personal_delegation(input.clone()).unwrap()["taskId"], receipt["taskId"]);
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap().attempts.len(), 1);
    assert_eq!(f.host.assistant_tasks.list_executions(None).len(), 1);
    let mut changed = serde_json::to_value(&input.destination).unwrap();
    changed["newThreadTitle"] = json!("Different title");
    let mut replay = input;
    replay.destination = serde_json::from_value(changed).unwrap();
    assert!(f.host.prepare_personal_delegation(replay).is_err());
}

#[test]
fn new_thread_recovery_reuses_bound_execution() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let input = new_thread(&f);
    let receipt = f.host.prepare_personal_delegation(input.clone()).unwrap();
    let queued = task(&f, &receipt);
    let child = format!("assistant-{}", queued.id);
    // Simulate the crash after durable binding but before room creation.
    f.host.assistant_tasks.bind_execution(&queued.id, queued.revision, &queued.owner, child.clone(), queued.mode, queued.result_data.clone()).unwrap();
    let recovered = Host::try_new(HostPaths { data:f.base.join("data"), downloads:None }, f._runtime.handle().clone()).unwrap();
    recovered.redispatch_recovered_queued().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let task = recovered.assistant_tasks.get(&queued.id).unwrap().unwrap();
        if !matches!(task.status, TaskStatus::Queued | TaskStatus::Running) {
            assert_eq!(task.status, TaskStatus::ReadyForReview, "{:?}", task.result);
            assert_eq!(task.execution_thread_id.as_deref(), Some(child.as_str()));
            assert_eq!(task.attempts.len(), 1);
            break;
        }
        assert!(Instant::now() < deadline, "recovered task did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
    recovered.redispatch_recovered_queued().unwrap();
    assert_eq!(recovered.assistant_tasks.list_executions(None).len(), 1);
    assert_eq!(recovered.assistant_tasks.list(None).unwrap().len(), 1);
}

#[test]
fn existing_thread_recovery_reuses_bound_execution() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let mut input = f.input.clone();
    input.mode = TaskMode::ReadOnly;
    let receipt = f.host.prepare_personal_delegation(input).unwrap();
    let queued = task(&f, &receipt);
    let child = format!("assistant-{}", queued.id);
    // Simulate a concurrent redispatch or crash after durable binding but before room creation.
    f.host.assistant_tasks.bind_execution(&queued.id, queued.revision, &queued.owner, child.clone(), queued.mode, queued.result_data.clone()).unwrap();
    let bound = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    f.host.validate_standing_delegation(&bound).expect("bound existing-thread task before room creation must validate against source thread");
    let recovered = Host::try_new(HostPaths { data:f.base.join("data"), downloads:None }, f._runtime.handle().clone()).unwrap();
    recovered.redispatch_recovered_queued().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let task = recovered.assistant_tasks.get(&queued.id).unwrap().unwrap();
        if !matches!(task.status, TaskStatus::Queued | TaskStatus::Running) {
            assert_eq!(task.status, TaskStatus::ReadyForReview, "{:?}", task.result);
            assert_eq!(task.execution_thread_id.as_deref(), Some(child.as_str()));
            assert_eq!(task.attempts.len(), 1);
            break;
        }
        assert!(Instant::now() < deadline, "recovered existing-thread task did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
    recovered.redispatch_recovered_queued().unwrap();
    assert_eq!(recovered.assistant_tasks.list_executions(None).len(), 1);
    assert_eq!(recovered.assistant_tasks.list(None).unwrap().len(), 1);
}

#[test]
fn personal_new_thread_does_not_enable_paid_checks() {
    for access in [Access::Ask, Access::Full] {
        let f = fixture(access, ProjectTools::Full, Some(4));
        let input = new_thread(&f);
        without_coordinator(&f);
        let receipt = f.host.prepare_personal_delegation(input).unwrap();
        let prepared = task(&f, &receipt);
        assert_checks_stay_off(&f);
        f.host.redispatch_recovered_queued().unwrap();
        if access == Access::Ask {
            assert_eq!(prepared.status, TaskStatus::Proposed);
            assert!(prepared.attempts.is_empty());
        } else {
            assert_eq!(wait_for(&f, &prepared.id).status, TaskStatus::ReadyForReview);
        }
        assert_checks_stay_off(&f);
    }
}

#[test]
fn personal_new_thread_revalidates_profile_before_start() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let input = new_thread(&f);
    let receipt = f.host.prepare_personal_delegation(input).unwrap();
    let queued = task(&f, &receipt);
    let mut session = f.host.session().unwrap().unwrap().to_value();
    session["profiles"][1]["persona"] = json!("Changed while queued");
    f.host.session_save(session).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    let cancelled = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert!(cancelled.attempts.is_empty());
    assert!(cancelled.execution_thread_id.is_none());
}

#[test]
fn personal_new_thread_full_runs_in_one_isolated_execution() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let mut input = new_thread(&f);
    input.mode = TaskMode::Isolated;
    let since = f.host.events().last_seq();
    let receipt = f.host.prepare_personal_delegation(input.clone()).unwrap();
    let queued = task(&f, &receipt);
    f.host.redispatch_recovered_queued().unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_worker_opening(&f, &finished, since, "saved Full access");
    let execution = f.host.store().room(finished.execution_thread_id.as_deref().unwrap()).unwrap().unwrap();
    assert_ne!(execution.cwd.as_deref(), Some(input.project.cwd.as_str()));
    assert_eq!(execution.snapshot.participants.iter().map(|p|p.id.to_string()).collect::<Vec<_>>(), vec!["lead", "first"]);
    assert!(execution.snapshot.participants.iter().all(|p|p.access == Access::Edits), "the Always ask list keeps them below Full access");
    assert_eq!(finished.attempts.len(), 1);
    f.host.prepare_personal_delegation(input).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(f.host.assistant_tasks.list_executions(None).len(), 1);
}

#[test]
fn ask_new_thread_approval_resolves_saved_profiles_without_client_authority() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let input = new_thread(&f);
    let since = f.host.events().last_seq();
    let receipt = f.host.prepare_personal_delegation(input).unwrap();
    let proposed = task(&f, &receipt);
    assert_eq!(proposed.status, TaskStatus::Proposed);
    let approved = f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: proposed.id.clone(), revision: proposed.revision, owner: proposed.owner.clone(),
        action:"approve".into(), mode:Some(TaskMode::ReadOnly), text:None,
        destination:proposed.destination.clone(), new_worker_profiles:vec![], checks:None, spend_limit_micros:None,
    })).unwrap();
    let finished = wait_for(&f, &approved.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_worker_opening(&f, &finished, since, "explicitly approved this task proposal");
    assert_eq!(finished.workers, vec!["lead", "first"]);
    assert_eq!(finished.attempts.len(), 1);
}

#[test]
fn unreleased_announcement_gate_prevents_execution_setup() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued = task(&f, &receipt);
    f.host.assistant_tasks.set_announcement_gate(&queued.id, crate::assistant_tasks::AnnouncementGate {
        announcement_id: "held-announcement".into(), assistant_id: f.input.assistant_id.clone(),
        source_event_id: f.input.source_event_id.clone(), message_id: None, released_at_ms: None,
    }).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let held = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    assert_eq!(held.status, TaskStatus::Queued);
    assert!(held.execution_thread_id.is_none(), "announcement holds room/worktree setup too");
    assert!(held.attempts.is_empty());
    assert!(held.result_data.as_ref().unwrap().get("baselineSnapshot").is_none());
}

#[test]
fn restart_new_thread_preserves_preparation_revision_and_atomic_gate() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let mut input = new_thread(&f);
    let monitor = f.host.monitor_get("workspace").unwrap().unwrap();
    let owner = TaskOwner { workspace_id:monitor.workspace_id.clone(), cwd:monitor.cwd.clone(), host_id:monitor.host_id.clone(), conversation_id:monitor.conversation_id.clone() };
    let reference = AssistantRef { host_id:input.project.host_id.clone(), assistant_id:input.assistant_id.clone() };
    let request_id = delegation_request_id(&reference, &input.delegation_id);
    f.host.change_assistant(&input.assistant_id, |assistant| {
        assistant.events.iter_mut().find(|event| event.id == input.source_event_id).unwrap().saved_reply = Some(serde_json::from_value(json!({
            "reply":"I have the selected team ready.",
            "cost":{"at":1,"purpose":"reply","kind":"text","source":"reported","micros":0,"bytesOut":0,"endpoint":"fixture"},
            "delegations":[{"delegationId":input.delegation_id,"requestId":request_id,"brief":input.brief,
                "destination":input.destination,"mode":input.mode,"reviewCriteria":input.review_criteria,
                "project":input.project,"announcementId":"frozen-announcement","owner":owner,"revision":monitor.revision,"standingAllowed":true}]
        })).unwrap());
        Ok(())
    }).unwrap();
    // Monitor bookkeeping after the private save must not rewrite the frozen
    // preparation, even when no child existed at the crash boundary.
    f.host.change_monitor("workspace", |current,_| { current.revision += 1; Ok(()) }).unwrap();
    input.expected_revision = f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt = f.host.prepare_personal_delegation_with_preparation(input.clone(), Some(0), owner.clone(), monitor.revision, false, None).unwrap();
    let admitted = task(&f, &receipt);
    assert_eq!(admitted.status, TaskStatus::Queued);
    assert_eq!(admitted.owner, owner);
    assert_eq!(admitted.result_data.as_ref().unwrap()["monitorRevision"], monitor.revision);
    assert_eq!(admitted.announcement_gate.as_ref().unwrap().announcement_id, "frozen-announcement");
    assert!(admitted.announcement_gate.as_ref().unwrap().released_at_ms.is_none());
    // Read through a fresh host to verify the initial gate and profiles are
    // durable together, independently of this host's in-memory task snapshot.
    let recovered = Host::try_new(HostPaths {data:f.base.join("data"),downloads:None}, f._runtime.handle().clone()).unwrap();
    let saved = recovered.assistant_tasks.get(&admitted.id).unwrap().unwrap();
    assert_eq!(saved.announcement_gate, admitted.announcement_gate);
    assert_eq!(saved.result_data.as_ref().unwrap()["workerProfiles"][0]["id"], "lead");
    recovered.redispatch_recovered_queued().unwrap();
    let held = recovered.assistant_tasks.get(&admitted.id).unwrap().unwrap();
    assert!(held.execution_thread_id.is_none());
    assert!(held.attempts.is_empty());
    assert!(f.host.prepare_personal_delegation_with_preparation(input.clone(), Some(0), owner, monitor.revision + 1, false, None).is_err(), "a retry cannot replace the captured revision");
    drop(recovered);
    // A crash after release followed by durable reply Stop must also remain
    // inert on startup, before the personal worker's reconciliation pass.
    f.host.change_assistant(&input.assistant_id, |assistant| {
        assistant.announcement_receipts.insert("frozen-announcement".into(), crate::personal::AnnouncementReceipt {task_id:admitted.id.clone(), message_id:"announcement-message".into()});
        assistant.events.push(serde_json::from_value(json!({"id":"durable-stop","requestId":"stop-source","source":{"kind":"internal","what":format!("reply-stop:{}",input.source_event_id)},"receivedAt":1,"state":"done"})).unwrap());
        Ok(())
    }).unwrap();
    f.host.assistant_tasks.release_matching_announcement_gate(&admitted.id, admitted.announcement_gate.as_ref().unwrap(), "announcement-message", crate::personal::now()).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(f.host.assistant_tasks.get(&admitted.id).unwrap().unwrap().execution_thread_id.is_none(), "live redispatch must recheck a durable reply Stop too");
    let restarted = Host::try_new(HostPaths {data:f.base.join("data"),downloads:None}, f._runtime.handle().clone()).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let stopped = restarted.assistant_tasks.get(&admitted.id).unwrap().unwrap();
    assert!(stopped.execution_thread_id.is_none(), "durable reply Stop must fence released-gate startup setup");
    assert!(stopped.attempts.is_empty());
}

#[test]
fn frozen_ask_before_first_child_does_not_upgrade_to_full() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let mut input = new_thread(&f);
    let monitor = f.host.monitor_get("workspace").unwrap().unwrap();
    let owner = TaskOwner {workspace_id:monitor.workspace_id.clone(),cwd:monitor.cwd.clone(),host_id:monitor.host_id.clone(),conversation_id:monitor.conversation_id.clone()};
    let reference = AssistantRef {host_id:input.project.host_id.clone(),assistant_id:input.assistant_id.clone()};
    f.host.change_assistant(&input.assistant_id, |assistant| {
        assistant.events.iter_mut().find(|event|event.id==input.source_event_id).unwrap().saved_reply=Some(serde_json::from_value(json!({
            "reply":"The team is ready for your approval.","cost":{"at":1,"purpose":"reply","kind":"text","source":"reported","micros":0,"bytesOut":0,"endpoint":"fixture"},
            "delegations":[{"delegationId":input.delegation_id,"requestId":delegation_request_id(&reference,&input.delegation_id),"brief":input.brief,
                "destination":input.destination,"mode":input.mode,"reviewCriteria":input.review_criteria,"project":input.project,
                "announcementId":"ask-announcement","owner":owner,"revision":monitor.revision,"standingAllowed":false}]
        })).unwrap());
        assistant.profile.as_mut().unwrap().access=Access::Full;
        Ok(())
    }).unwrap();
    input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation_with_preparation(input,Some(0),owner,monitor.revision, false, None).unwrap();
    assert_eq!(task(&f,&receipt).status,TaskStatus::Proposed,"saved Ask preparation must still require approval after an access upgrade");
}

/// Saves the task again, as releasing its announcement does, so the copy the
/// dispatch was given is one revision behind.
fn start_from_a_stale_copy(mode: TaskMode) {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let mut input = new_thread(&f);
    input.mode = mode;
    let receipt = f.host.prepare_personal_delegation(input).unwrap();
    let stale = task(&f, &receipt);
    f.host.assistant_tasks.set_result_data(&stale.id, stale.revision, &stale.owner, stale.result_data.clone()).unwrap();
    f.host.dispatch_queued(&stale).unwrap();
    let finished = wait_for(&f, &stale.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.attempts.len(), 1);
}

#[test]
fn queued_job_starts_from_its_latest_revision() {
    start_from_a_stale_copy(TaskMode::ReadOnly);
}

#[test]
fn queued_isolated_job_starts_from_its_latest_revision() {
    start_from_a_stale_copy(TaskMode::Isolated);
}

fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn dispatch_settled(f: &Fixture, id: &str) -> AssistantTask {
    eventually("the dispatch to give up", || !f.host.assistant_runs.lock().unwrap().contains_key(id));
    f.host.assistant_tasks.get(id).unwrap().unwrap()
}

fn owner_action(f: &Fixture, id: &str, action: &str, text: Option<&str>) {
    let task = f.host.assistant_tasks.get(id).unwrap().unwrap();
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: task.id.clone(), revision: task.revision, owner: task.owner.clone(),
        action: action.into(), mode: None, text: text.map(str::to_owned),
        destination: None, new_worker_profiles: vec![], checks: None, spend_limit_micros: None,
    })).unwrap();
}

fn project_checkout_gate(f: &Fixture) -> apex_core::CheckoutWriteGate {
    f.host.checkout_gate(std::path::Path::new(&f.input.project.cwd))
}

/// Queues the fixture's job behind another writer of the project's checkout.
fn dispatch_behind_another_writer(f: &Fixture, mode: TaskMode) -> (AssistantTask, apex_core::WriteLease) {
    let gate = project_checkout_gate(f);
    let blocker = f._runtime.block_on(gate.acquire("test-blocker", Default::default())).unwrap();
    let mut input = f.input.clone();
    // Delegation never prepares an in-place job, so save that choice afterwards.
    input.mode = TaskMode::Isolated;
    let receipt = f.host.prepare_personal_delegation(input).unwrap();
    let mut queued = task(f, &receipt);
    if mode == TaskMode::InPlace {
        let mut data = queued.result_data.clone().unwrap();
        data["mode"] = json!(mode);
        queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
    }
    f.host.dispatch_queued(&queued).unwrap();
    eventually("the job to wait for the checkout", || gate.queued() == 1);
    (queued, blocker)
}

#[test]
fn job_paused_while_waiting_for_the_checkout_does_not_start() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, blocker) = dispatch_behind_another_writer(&f, TaskMode::Isolated);
    owner_action(&f, &queued.id, "pause", None);
    drop(blocker);
    let paused = dispatch_settled(&f, &queued.id);
    assert!(paused.attempts.is_empty());
    assert_ne!(paused.status, TaskStatus::Failed, "{:?}", paused.result);
    assert_eq!(project_checkout_gate(&f).owner(), None);
}

/// Another path starts the job while this dispatch is still waiting.
fn started_elsewhere(mode: TaskMode) -> (Fixture, AssistantTask) {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, blocker) = dispatch_behind_another_writer(&f, mode);
    let current = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    f.host.assistant_tasks.begin_attempt(&current.id, current.revision, &current.owner).unwrap();
    drop(blocker);
    let after = dispatch_settled(&f, &queued.id);
    assert_eq!(after.status, TaskStatus::Running, "{:?}", after.result);
    assert_eq!(after.attempts.len(), 1);
    assert_eq!(after.attempts[0].status, TaskStatus::Running);
    (f, after)
}

#[test]
fn job_started_elsewhere_during_the_wait_is_left_alone() {
    let (f, _) = started_elsewhere(TaskMode::Isolated);
    assert_eq!(project_checkout_gate(&f).owner(), None);
}

#[test]
fn in_place_job_started_elsewhere_keeps_its_checkout_reservation() {
    let (f, running) = started_elsewhere(TaskMode::InPlace);
    assert_eq!(project_checkout_gate(&f).owner().as_deref(), Some(running.id.as_str()));
}

#[test]
fn note_saved_while_waiting_for_a_slot_survives() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let cwd = std::path::PathBuf::from(&f.input.project.cwd);
    let (_stop, mut stop) = tokio::sync::watch::channel(false);
    let mut slots: Vec<_> = (0..2).map(|_| f._runtime.block_on(f.host.assistant_isolated_slots.acquire(cwd.clone(), &mut stop)).unwrap()).collect();
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued = task(&f, &receipt);
    f.host.dispatch_queued(&queued).unwrap();
    eventually("the job to reach the slot wait", || task(&f, &receipt).result_data.unwrap().get("baselineSnapshot").is_some());
    owner_action(&f, &queued.id, "note", Some("Keep the old login page."));
    slots.pop();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.result_data.as_ref().unwrap()["queuedNotes"], json!(["Keep the old login page."]));
}

/// Where a held command and its test signal each other. A project command on
/// Linux runs in a jail with its own `/tmp`, so the files have to be in the
/// repository's `.git`, which that jail shares with every checkout of it.
fn hold_dir(f: &Fixture) -> std::path::PathBuf {
    f.base.join("repo").join(".git")
}

/// Holds the worktree's `npm ci` open until the returned file is written, and
/// returns once setup is inside it.
fn dispatch_and_hold_worktree_setup(f: &Fixture) -> (AssistantTask, std::path::PathBuf) {
    let root = std::path::Path::new(&f.input.project.cwd);
    let entered = hold_dir(f).join("setup-entered");
    let release = hold_dir(f).join("setup-release");
    std::fs::write(root.join("hold.js"), format!(
        "const fs=require('fs');fs.writeFileSync({},'');const end=Date.now()+60000;const wait=()=>{{if(!fs.existsSync({})&&Date.now()<end)setTimeout(wait,20)}};wait();",
        json!(entered.to_string_lossy()), json!(release.to_string_lossy()),
    )).unwrap();
    std::fs::write(root.join("package.json"), r#"{"name":"held","version":"1.0.0","scripts":{"preinstall":"node hold.js"}}"#).unwrap();
    std::fs::write(root.join("package-lock.json"), r#"{"name":"held","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"held","version":"1.0.0"}}}"#).unwrap();
    for args in [vec!["add", "."], vec!["commit", "-qm", "held setup"]] {
        assert!(crate::project_process::fixture_git_command().current_dir(root).args(args).status().unwrap().success());
    }
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued = task(f, &receipt);
    f.host.dispatch_queued(&queued).unwrap();
    eventually("worktree setup to start", || entered.exists());
    (queued, release)
}

#[test]
fn note_saved_during_worktree_setup_survives() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, release) = dispatch_and_hold_worktree_setup(&f);
    owner_action(&f, &queued.id, "note", Some("Keep the old login page."));
    std::fs::write(release, "").unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.result_data.as_ref().unwrap()["queuedNotes"], json!(["Keep the old login page."]));
}

fn saved_baseline_commit(task: &AssistantTask) -> Value {
    task.result_data.as_ref().unwrap()["baselineSnapshot"]["commit"].clone()
}

/// A baseline is a commit dated to the second, so a later capture differs.
fn let_the_clock_pass_a_second() {
    std::thread::sleep(Duration::from_millis(1100));
}

/// The held job stayed queued, and its worktree is at the saved baseline.
fn assert_held_with_its_worktree(f: &Fixture, held: &AssistantTask) {
    assert_eq!(held.status, TaskStatus::Queued, "{:?}", held.result);
    assert!(held.attempts.is_empty());
    let worktree = f.host.assistant_data_dir().join("apex-agent/tasks").join(&held.id).join("worktree");
    assert!(worktree.join("tracked.txt").is_file());
}

fn assert_restarted_on_the_same_baseline(f: &Fixture, held: &AssistantTask) {
    let finished = wait_for(f, &held.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.attempts.len(), 1);
    assert_eq!(saved_baseline_commit(&finished), saved_baseline_commit(held));
}

#[test]
fn job_held_back_during_worktree_setup_still_records_the_worktree() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, release) = dispatch_and_hold_worktree_setup(&f);
    let pause_assistant = |paused| f.host.change_assistant(&f.input.assistant_id, |assistant| { assistant.paused = paused; Ok(()) }).unwrap();
    pause_assistant(true);
    std::fs::write(release, "").unwrap();
    let held = dispatch_settled(&f, &queued.id);
    assert_held_with_its_worktree(&f, &held);
    let data = held.result_data.as_ref().unwrap();
    assert_ne!(data["executionPath"], json!(f.input.project.cwd));
    assert!(std::path::Path::new(data["executionPath"].as_str().unwrap()).join("tracked.txt").is_file());
    let_the_clock_pass_a_second();
    pause_assistant(false);
    f.host.redispatch_recovered_queued().unwrap();
    assert_restarted_on_the_same_baseline(&f, &held);
}

#[test]
fn job_paused_during_worktree_setup_restarts_when_resumed() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, release) = dispatch_and_hold_worktree_setup(&f);
    owner_action(&f, &queued.id, "pause", None);
    let held = dispatch_settled(&f, &queued.id);
    assert_held_with_its_worktree(&f, &held);
    std::fs::write(release, "").unwrap();
    let_the_clock_pass_a_second();
    owner_action(&f, &queued.id, "resume", None);
    assert_restarted_on_the_same_baseline(&f, &held);
}

/// Saves a note while the dispatch is inside the baseline capture, held there
/// by a Git filter on a changed file.
#[cfg(unix)]
fn note_saved_during_capture(mode: TaskMode) {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let mut queued = task(&f, &receipt);
    if mode == TaskMode::InPlace {
        let mut data = queued.result_data.clone().unwrap();
        data["mode"] = json!(mode);
        queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
    }
    let root = std::path::Path::new(&f.input.project.cwd);
    let (script, entered, release) = (hold_dir(&f).join("hold.sh"), hold_dir(&f).join("capture-entered"), hold_dir(&f).join("capture-release"));
    std::fs::write(&script, format!(
        "touch '{}'\ni=0\nwhile [ ! -e '{}' ] && [ $i -lt 1200 ]; do sleep 0.05; i=$((i+1)); done\ncat\n",
        entered.display(), release.display(),
    )).unwrap();
    assert!(crate::project_process::fixture_git_command().current_dir(root).args(["config", "filter.hold.clean", &format!("sh '{}'", script.display())]).status().unwrap().success());
    std::fs::write(root.join(".git/info/attributes"), "tracked.txt filter=hold\n").unwrap();
    std::fs::write(root.join("tracked.txt"), "changed\n").unwrap();
    f.host.dispatch_queued(&queued).unwrap();
    eventually("the capture to start", || entered.exists());
    owner_action(&f, &queued.id, "note", Some("Keep the old login page."));
    std::fs::write(release, "").unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.result_data.as_ref().unwrap()["queuedNotes"], json!(["Keep the old login page."]));
}

#[cfg(unix)]
#[test]
fn note_saved_during_the_isolated_capture_survives() {
    note_saved_during_capture(TaskMode::Isolated);
}

#[cfg(unix)]
#[test]
fn note_saved_during_the_in_place_capture_survives() {
    note_saved_during_capture(TaskMode::InPlace);
}

/// Saves a note at one step of the dispatch, after its setup was saved.
fn note_saved_at(step: &'static str) {
    for mode in [TaskMode::Isolated, TaskMode::InPlace] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
        let mut queued = task(&f, &receipt);
        if mode == TaskMode::InPlace {
            let mut data = queued.result_data.clone().unwrap();
            data["mode"] = json!(mode);
            queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
        }
        let (host, id) = (f.host.clone(), queued.id.clone());
        crate::assistant_service::DISPATCH_STEPS.lock().unwrap().insert((f.host.data_dir().to_path_buf(), step), Box::new(move || {
            let current = host.assistant_tasks.get(&id).unwrap().unwrap();
            let mut data = current.result_data.clone().unwrap();
            data["queuedNotes"] = json!(["Keep the old login page."]);
            host.assistant_tasks.set_result_data(&id, current.revision, &current.owner, Some(data)).unwrap();
        }));
        f.host.dispatch_queued(&queued).unwrap();
        let finished = wait_for(&f, &queued.id);
        assert_eq!(finished.status, TaskStatus::ReadyForReview, "{mode:?}: {:?}", finished.result);
        assert_eq!(finished.result_data.as_ref().unwrap()["queuedNotes"], json!(["Keep the old login page."]));
    }
}

#[test]
fn note_saved_just_before_the_execution_is_bound_survives() {
    note_saved_at("bind");
}

#[test]
fn note_saved_just_before_the_attempt_begins_survives() {
    note_saved_at("begin");
}

#[test]
fn queued_job_without_a_destination_says_why_it_cannot_start() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let mut queued = task(&f, &receipt);
    queued.destination = None;
    assert_eq!(f.host.dispatch_queued(&queued), Err("This job has no destination chat to start in.".into()));
    assert!(f.host.assistant_runs.lock().unwrap().is_empty());
}

#[test]
fn a_baseline_that_cannot_be_used_is_captured_again() {
    for case in ["unreadable", "commit gone"] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
        let queued = task(&f, &receipt);
        let mut data = queued.result_data.clone().unwrap();
        let gone = "0".repeat(40);
        data["baselineSnapshot"] = if case == "unreadable" {
            json!("junk")
        } else {
            let mut snapshot = serde_json::to_value(crate::assistant_git::capture(f.host.data_dir(), std::path::Path::new(&f.input.project.cwd), &queued.id, "baseline").unwrap()).unwrap();
            snapshot["commit"] = json!(gone);
            snapshot
        };
        let queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
        f.host.dispatch_queued(&queued).unwrap();
        let finished = wait_for(&f, &queued.id);
        assert_eq!(finished.status, TaskStatus::ReadyForReview, "{case}: {:?}", finished.result);
        let commit = saved_baseline_commit(&finished);
        assert!(commit.as_str().is_some_and(|commit| commit != gone), "{case}: {commit}");
    }
}

#[test]
fn a_spend_limit_saved_during_setup_survives() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let (queued, release) = dispatch_and_hold_worktree_setup(&f);
    let current = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: current.id.clone(), revision: current.revision, owner: current.owner.clone(),
        action: "set_budget".into(), mode: None, text: None, destination: None,
        new_worker_profiles: vec![], checks: None, spend_limit_micros: Some(5_000_000),
    })).unwrap();
    std::fs::write(release, "").unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert_eq!(finished.attempts.len(), 1);
    assert_eq!(finished.result_data.as_ref().unwrap()["spendLimitMicros"], 5_000_000);
}
