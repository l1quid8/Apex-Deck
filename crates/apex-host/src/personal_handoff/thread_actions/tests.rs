use super::*;
use crate::{
    assistant_tasks::{
        AssistantLineage, AssistantTask, HandoffPreparation, TaskDestination, TaskOwner,
    },
    monitor::{MonitorDocument, ProjectMonitor},
    personal::{
        controls::{ChatReplyTarget, CheckedChatReply},
        now,
        tests::delivery_machine,
    },
    personal_workspace::AssistantRef,
};
use std::{path::PathBuf, sync::Arc};

fn proposed_fixture(label: &str, mode: TaskMode) -> (Arc<Host>, PathBuf, String, AssistantTask) {
    let (host, root, id) = delivery_machine(label);
    let cwd = root
        .join("files")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let project = ProjectRef {
        host_id: "original".into(),
        workspace_id: "w".into(),
        cwd: cwd.clone(),
    };
    let owner = TaskOwner {
        host_id: project.host_id.clone(),
        workspace_id: project.workspace_id.clone(),
        cwd: cwd.clone(),
        conversation_id: "parent".into(),
    };
    let lead: ParticipantConfig = serde_json::from_value(json!({
        "id":"lead","display_name":"Lead","backend":{"kind":"scripted","lines":[]},"access":"read"
    }))
    .unwrap();
    let partner = json!({"id":"partner","display_name":"Partner","backend":{"kind":"scripted","lines":[]},"access":"full"});
    let mut workspaces = vec![json!({"id":"w","name":"Original","hostId":"original","path":cwd})];
    let execution_path = if mode == TaskMode::Isolated {
        std::fs::create_dir_all(root.join("private/worktree")).unwrap();
        #[cfg(unix)]
        let path = {
            std::os::unix::fs::symlink(root.join("private"), root.join("alias")).unwrap();
            root.join("alias/worktree")
        };
        #[cfg(not(unix))]
        let path = root.join("private/../private/worktree");
        workspaces.push(json!({"id":"old-worker","name":"worktree","family":"worktree","hostProjectRevision":1,"path":path}));
        path.to_string_lossy().into_owned()
    } else {
        cwd.clone()
    };
    host.session_save(json!({"version":1, "workspaces":workspaces, "profiles":[lead,partner]}))
        .unwrap();
    host.store()
        .save_monitors(&MonitorDocument {
            version: 1,
            monitors: vec![ProjectMonitor::connected(
                "w".into(),
                "parent".into(),
                cwd,
                "original".into(),
                now(),
            )],
        })
        .unwrap();
    host.change_assistant(&id, |a| {
        a.workspace_config_version = Some(4);
        a.projects = vec![AssistantProjectBinding {
            project: project.clone(),
            tools: ProjectTools::Ask,
        }];
        Ok(())
    })
    .unwrap();
    let task = host
        .assistant_tasks
        .prepare_handoff(HandoffPreparation {
            request_id: "hand".into(),
            batch_id: "batch".into(),
            owner: owner.clone(),
            revision: 1,
            original_request: "Private request".into(),
            brief: "Private brief".into(),
            destination: TaskDestination {
                thread_id: None,
                workers: vec!["lead".into()],
                new_thread: true,
                new_thread_title: Some("Copper".into()),
            },
            mode,
            review_criteria: vec![],
            context: None,
            lineage: Some(AssistantLineage {
                assistant: AssistantRef {
                    host_id: "original".into(),
                    assistant_id: id.clone(),
                },
                project,
                source_event_id: "old".into(),
                delegation_id: "delegation".into(),
            }),
        })
        .unwrap();
    let task = host
        .assistant_tasks
        .bind_execution(
            &task.id,
            task.revision,
            &owner,
            "thread".into(),
            mode,
            Some(json!({
                "executionPath":execution_path,"workerProfiles":[lead],"reviewDiff":"private diff"
            })),
        )
        .unwrap();
    host.room_create(
        "thread".into(),
        vec![lead],
        Default::default(),
        Some(execution_path),
    )
    .unwrap();
    host.chat_update_meta("thread".into(), Some("Copper".into()), None, None)
        .unwrap();
    (host, root, id, task)
}

pub(crate) fn fixture(label: &str, mode: TaskMode) -> (Arc<Host>, PathBuf, String, AssistantTask) {
    let (host, root, id, task) = proposed_fixture(label, mode);
    let task = host
        .assistant_tasks
        .transition(
            &task.id,
            task.revision,
            &task.owner,
            TaskStatus::Cancelled,
            None,
        )
        .unwrap();
    (host, root, id, task)
}

pub(crate) fn fixture_with_attempt(
    label: &str,
    mode: TaskMode,
) -> (Arc<Host>, PathBuf, String, AssistantTask) {
    let (host, root, id, task) = proposed_fixture(label, mode);
    let ledger = &host.assistant_tasks;
    let queued = ledger
        .set_destination(
            &task.id,
            task.revision,
            &task.owner,
            task.destination.unwrap(),
            task.brief,
        )
        .unwrap();
    let (running, run) = ledger
        .begin_attempt(&task.id, queued.revision, &task.owner)
        .unwrap();
    ledger
        .control(
            &task.id,
            running.revision,
            &task.owner,
            assistant_tasks::DesiredState::Cancelled,
            None,
        )
        .unwrap();
    let cancelled = ledger
        .finish_attempt(
            &task.id,
            &run,
            assistant_tasks::TaskOutcome {
                status: TaskStatus::Cancelled,
                result: None,
                result_data: running.result_data,
                usage: None,
            },
        )
        .unwrap();
    (host, root, id, cancelled)
}

pub(crate) async fn teardown(host: Arc<Host>, root: PathBuf) {
    use std::time::Duration;
    host.shutdown();
    tokio::time::timeout(Duration::from_secs(10), async {
        while host
            .maintenance
            .try_begin("teardown".into(), 60_000, 0, || Ok(()))
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("room snapshots did not finish");
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
}

fn offer(
    host: &Arc<Host>,
    id: &str,
    tool: &str,
    request: &str,
    agent: Option<&str>,
) -> CheckedChatReply {
    let serial = host.personal_get(id).unwrap().counters.event;
    let source = host
        .personal_send(id, &format!("phone:ask-{serial}"), request)
        .unwrap()
        .event_id;
    host.change_assistant(id, |a| {
        a.events.last_mut().unwrap().state = EventState::Processing;
        Ok(())
    })
    .unwrap();
    let mut argv = vec!["thread".to_owned()];
    argv.extend(agent.map(str::to_owned));
    let prompt = host
        .propose_model_handoff_control(id, &source, tool, &argv)
        .unwrap()
        .unwrap();
    assert!(
        prompt.contains("Copper") && prompt.contains("Original") && prompt.contains('?'),
        "{prompt}"
    );
    if tool == rooms::TRASH {
        assert!(prompt.contains("Trash?") && prompt.contains("files will stay"));
    }
    if tool == rooms::REMOVE {
        if agent == Some("lead") {
            assert!(prompt.ends_with("Messages stay here. You can’t add Lead back to this thread."));
        } else {
            assert!(!prompt.contains("can’t add"));
        }
    }
    host.change_assistant(id, |a| {
        a.events.last_mut().unwrap().state = EventState::Done;
        a.post(
            "assistant",
            "chat",
            prompt,
            None,
            Some(source.clone()),
            now(),
        );
        Ok(())
    })
    .unwrap();
    let current = host.personal_get(id).unwrap();
    let view = crate::personal::PersonalAssistantView::from(&current);
    let pending = &view.extra["threadActionConfirmation"];
    assert_eq!(pending["eventId"], source);
    assert_eq!(pending["label"], view.messages.last().unwrap().text);
    assert_eq!(pending["binding"]["assistantId"], id);
    assert_eq!(pending["binding"]["hostId"], current.host_id);
    assert_eq!(pending["binding"]["tool"], tool);
    let target = ChatReplyTarget::Handoff { event_id: source };
    CheckedChatReply {
        expected_host_id: current.host_id,
        assistant_id: id.into(),
        request_id: format!("phone:yes-{serial}"),
        text: "yes please".into(),
        expected_after_event: current.counters.event,
        expected_after_message: current.counters.message,
        target,
    }
}

async fn ask_removal(host: &Arc<Host>, id: &str, text: &str) -> CheckedChatReply {
    let serial = host.personal_get(id).unwrap().counters.event;
    let source = host.personal_send(id, &format!("phone:remove-{serial}"), text).unwrap().event_id;
    host.change_assistant(id, |a| {
        a.events.last_mut().unwrap().state = EventState::Processing;
        Ok(())
    }).unwrap();
    let before = host.personal_get(id).unwrap();
    assert!(host.personal_handoff_human_reply(&before, before.events.last().unwrap(), text).await.unwrap());
    let a = host.personal_get(id).unwrap();
    CheckedChatReply {
        expected_host_id: a.host_id,
        assistant_id: id.into(),
        request_id: format!("phone:confirm-{serial}"),
        text: "yes".into(),
        expected_after_event: a.counters.event,
        expected_after_message: a.counters.message,
        target: ChatReplyTarget::Handoff {event_id: source},
    }
}

fn original_message(host: &Host, id: &str, task: &AssistantTask) {
    host.change_assistant(id, |a| {
        a.post("human", "chat", task.original_request.clone(), None, Some("old".into()), now());
        a.post("assistant", "result", "Finished.".into(), Some(task.id.clone()), Some("old".into()), now());
        Ok(())
    }).unwrap();
}

#[tokio::test]
async fn remove_from_alfred_requires_consent_and_keeps_the_original_thread_and_restore() {
    let (host, root, id, task) = fixture_with_attempt("removal-chat", TaskMode::ReadOnly);
    original_message(&host, &id, &task);
    let current = || host.assistant_tasks.get(&task.id).unwrap().unwrap();
    let mut decline = ask_removal(&host, &id, "Remove this finished request from Alfred.").await;
    let a = host.personal_get(&id).unwrap();
    let pending = &a.extra["threadActionConfirmation"];
    assert_eq!(pending["binding"]["tool"], REMOVE_WORK);
    assert_eq!(pending["binding"]["taskId"], task.id);
    let prompt = &a.messages.last().unwrap().text;
    assert!(prompt.contains("Copper") && prompt.contains("Original") && prompt.contains("files will stay"), "{prompt}");
    decline.text = "cancel it".into();
    host.personal_handoff_chat_checked(decline).await.unwrap();
    assert_eq!(current(), task);

    let confirm = ask_removal(&host, &id, "Please remove the request for Copper in Original from Alfred.").await;
    let accepted = host.personal_handoff_chat_checked(confirm.clone()).await.unwrap();
    assert!(!accepted.duplicate);
    assert!(accepted.assistant.messages.last().unwrap().text.contains("restore it from your original message"));
    assert!(host.personal_handoff_chat_checked(confirm).await.unwrap().duplicate);
    let removed = current();
    assert!(assistant_tasks::is_deleted(&removed));
    assert_eq!(removed.revision, task.revision + 1);
    assert_eq!(removed.attempts, task.attempts);
    assert_eq!(removed.status, task.status);
    assert_eq!(host.store().room("thread").unwrap().unwrap().snapshot.participants[0].id.as_str(), "lead");
    assert!(host.require_not_trashed("thread").is_ok());
    assert!(accepted.assistant.messages.iter().any(|m| m.text == task.original_request));
    host.personal_task_lifecycle(crate::personal_task_lifecycle::LifecycleInput {
        expected_host_id: Some("original".into()), assistant_id: id.clone(), expected_revision: accepted.assistant.revision,
        action: "restore".into(), expected_deleted: vec![], tasks: vec![],
        task: Some(crate::personal_task_lifecycle::TaskRef {source:"delegated".into(),task_id:task.id.clone(),revision:Some(removed.revision)}),
    }).await.unwrap();
    assert!(!assistant_tasks::is_deleted(&current()));
    teardown(host, root).await;
}

#[tokio::test]
async fn an_indirect_removal_uses_model_meaning_but_requires_the_same_host_confirmation() {
    let (host, root, id, task) = fixture_with_attempt("remove-semantic", TaskMode::ReadOnly);
    original_message(&host, &id, &task);
    let context = host.worker_thread_context(&host.personal_get(&id).unwrap());
    assert!(context.contains(REMOVE_WORK) && context.contains("Original"), "{context}");
    let request = "That Copper check’s cluttering our chat. Tuck it away here, but leave the conversation alone.";
    assert!(removal_subject(request).is_none());
    let confirm = offer(&host, &id, REMOVE_WORK, request, None);
    assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
    let accepted = host.personal_handoff_chat_checked(confirm).await.unwrap();
    assert!(accepted.assistant.messages.last().unwrap().text.contains("restore it"));
    let hidden = host.assistant_tasks.get(&task.id).unwrap().unwrap();
    assert!(assistant_tasks::is_deleted(&hidden));
    assert_eq!(hidden.attempts, task.attempts);
    assert!(host.require_not_trashed("thread").is_ok());
    teardown(host, root).await;
}

#[tokio::test]
async fn removal_rejects_missing_messages_ambiguous_references_stale_work_and_lost_ownership() {
    let (host, root, id, task) = fixture("removal-stale", TaskMode::ReadOnly);
    let request = "Remove Copper from Alfred";
    let missing = ask_removal(&host, &id, request).await;
    assert!(host.personal_handoff_chat_checked(missing).await.is_err());
    original_message(&host, &id, &task);
    let unrelated = ask_removal(&host, &id, "Remove my jobs from Alfred").await;
    assert!(host.personal_handoff_chat_checked(unrelated).await.is_err());
    let indirect = ask_removal(&host, &id, "Remove this finished request from Alfred").await;
    assert!(host.personal_handoff_chat_checked(indirect).await.is_err());
    let confirm = ask_removal(&host, &id, request).await;
    let mut wrong = confirm.clone();
    wrong.expected_host_id = "somewhere-else".into();
    assert!(host.personal_handoff_chat_checked(wrong).await.is_err());
    host.chat_update_meta("thread".into(), Some("New title".into()), None, None).unwrap();
    assert!(host.personal_handoff_chat_checked(confirm).await.is_err());
    assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
    teardown(host, root).await;
}

#[tokio::test]
async fn removal_cannot_cancel_unfinished_work_or_turn_into_a_thread_command() {
    let (host, root, id, task) = proposed_fixture("removal-open", TaskMode::ReadOnly);
    original_message(&host, &id, &task);
    let confirm = ask_removal(&host, &id, "Remove Copper from Alfred").await;
    assert!(host.personal_handoff_chat_checked(confirm).await.is_err());
    assert_eq!(host.assistant_tasks.get(&task.id).unwrap().unwrap(), task);
    assert!(host.require_not_trashed("thread").is_ok());
    for words in ["Move Copper to Trash", "Remove Lead from Copper", "Delete the thread", "Don’t remove Copper from Alfred"] {
        assert!(removal_subject(words).is_none());
    }
    teardown(host, root).await;
}

#[tokio::test]
async fn one_time_conversational_review_controls_only_this_public_worker_thread() {
    let (host, root, id, task) = fixture("thread-conversation", TaskMode::ReadOnly);
    let roster = || {
        host.store()
            .room("thread")
            .unwrap()
            .unwrap()
            .snapshot
            .participants
    };
    let trashed = || {
        host.store()
            .chat_meta("thread")
            .unwrap()
            .unwrap()
            .trashed_at
            .is_some()
    };
    let mut declined = offer(
        &host,
        &id,
        rooms::ADD,
        "Can Partner join Copper?",
        Some("partner"),
    );
    declined.text = "no".into();
    host.personal_handoff_chat_checked(declined).await.unwrap();
    assert_eq!(roster().len(), 1);
    let add = offer(
        &host,
        &id,
        rooms::ADD,
        "Actually, bring Partner into Copper.",
        Some("partner"),
    );
    let pending = host.personal_get(&id).unwrap();
    assert!(pending.messages.last().unwrap().text.contains("read-only"));
    assert_eq!(roster().len(), 1);
    let accepted = host
        .personal_handoff_chat_checked(add.clone())
        .await
        .unwrap();
    assert!(!accepted.duplicate);
    let replay = host.personal_handoff_chat_checked(add).await.unwrap();
    assert!(replay.duplicate);
    assert_eq!(accepted.event_id, replay.event_id);
    assert_eq!(
        roster().len(),
        2,
        "{}",
        accepted.assistant.messages.last().unwrap().text
    );
    assert_eq!(
        roster()
            .iter()
            .find(|p| p.id.as_str() == "partner")
            .unwrap()
            .access,
        Access::Read
    );
    assert_eq!(
        host.saved_handoff_profiles()
            .unwrap()
            .iter()
            .find(|p| p.id.as_str() == "partner")
            .unwrap()
            .access,
        Access::Full
    );
    let remove = offer(
        &host,
        &id,
        rooms::REMOVE,
        "Take Partner out of Copper.",
        Some("partner"),
    );
    assert_eq!(roster().len(), 2);
    host.personal_handoff_chat_checked(remove).await.unwrap();
    assert_eq!(roster().len(), 1);
    assert_eq!(roster()[0].id.as_str(), "lead");
    let trash = offer(&host, &id, rooms::TRASH, "Move Copper to Trash.", None);
    assert!(!trashed());
    host.personal_handoff_chat_checked(trash).await.unwrap();
    assert!(trashed());
    let restore = offer(&host, &id, rooms::RESTORE, "Bring Copper back.", None);
    host.personal_handoff_chat_checked(restore).await.unwrap();
    assert!(!trashed());
    assert_eq!(
        host.assistant_tasks.get(&task.id).unwrap().unwrap().status,
        TaskStatus::Cancelled
    );
    teardown(host, root).await;
}

#[tokio::test]
async fn only_a_settled_attempt_offers_removal_of_the_original_worker() {
    let (host, root, id, task) = fixture_with_attempt("thread-retired", TaskMode::ReadOnly);
    let assistant = host.personal_get(&id).unwrap();
    let context = host.worker_thread_context(&assistant);
    assert!(context.contains("\"removable\":true") && context.contains(rooms::REMOVE));
    let catalog = host.chat_list().unwrap();
    let entry = &catalog["rooms"][0];
    assert_eq!(entry["assistantTaskId"], task.id);
    assert_eq!(entry["assistantTaskCanRemoveOriginal"], true);
    assert_eq!(entry["assistantTaskWorkers"], json!(["lead"]));
    let remove = offer(
        &host,
        &id,
        rooms::REMOVE,
        "Take Lead out of Copper.",
        Some("lead"),
    );
    let accepted = host.personal_handoff_chat_checked(remove).await.unwrap();
    assert!(
        host.store()
            .room("thread")
            .unwrap()
            .unwrap()
            .snapshot
            .participants
            .is_empty(),
        "{}",
        accepted.assistant.messages.last().unwrap().text
    );
    assert!(host
        .resolve_thread_action(&assistant, rooms::ADD, &["thread".into(), "lead".into()])
        .is_err());
    assert_eq!(
        host.assistant_tasks.get(&task.id).unwrap().unwrap().workers,
        task.workers
    );
    teardown(host, root).await;
}

#[tokio::test]
async fn isolated_thread_uses_canonical_project_only_for_scoped_actions() {
    let (host, root, id, task) = fixture("thread-isolated", TaskMode::Isolated);
    let mut assistant = host.personal_get(&id).unwrap();
    host.sync_alfred_projects(&mut assistant).unwrap();
    assert_eq!(assistant.projects.len(), 1);
    assert_eq!(assistant.projects[0].project.workspace_id, "w");
    assert!(host.personal_room_target(&assistant, "thread").is_err());
    let (read_target, _) = host
        .personal_room_read_snapshot(&assistant, "thread")
        .unwrap();
    assert_eq!(read_target.project, assistant.projects[0].project);
    assert_eq!(read_target.tools, ProjectTools::Off);
    assert!(read_target.bound_project().is_none());
    for write_tool in [rooms::SEND, rooms::RENAME, rooms::TRASH, rooms::DELETE, rooms::READ_FILE, rooms::EDIT_FILE] {
        assert!(host.personal_room_operation_target(&assistant, "thread", write_tool).is_err());
    }
    let context = host.worker_thread_context(&assistant);
    assert!(context.contains("Copper") && context.contains(rooms::ADD));
    assert!(context.contains("\"removable\":false"));
    assert!(host.chat_list().unwrap()["rooms"][0]
        .get("assistantTaskCanRemoveOriginal")
        .is_none());
    for forbidden in [
        "Private brief",
        "Private request",
        "private diff",
        "worktree",
        "session",
        "backend",
        "persona",
    ] {
        assert!(!context.contains(forbidden), "{context}");
    }
    let args = ["thread".into(), "partner".into()];
    let (add, _) = host
        .resolve_thread_action(&assistant, rooms::ADD, &args)
        .unwrap()
        .unwrap();
    assert_eq!(add.task_id, task.id);
    assert_eq!(add.agent_access, Some(Access::Full));
    let private = serde_json::to_string(&add).unwrap();
    assert!(!private.contains("worktree") && !private.contains("backend"));
    assert!(host
        .resolve_thread_action(&assistant, rooms::REMOVE, &["thread".into(), "lead".into()])
        .is_err());
    for tool in [
        rooms::DELETE,
        rooms::READ,
        rooms::SEND,
        rooms::APPROVE,
        rooms::RENAME,
    ] {
        assert!(host
            .resolve_thread_action(&assistant, tool, &args)
            .unwrap()
            .is_none());
    }
    assert!(host
        .resolve_thread_action(
            &assistant,
            rooms::ADD,
            &["ordinary".into(), "partner".into()]
        )
        .unwrap()
        .is_none());
    let mut other = assistant.clone();
    other.id = "other".into();
    assert!(host
        .resolve_thread_action(&other, rooms::ADD, &args)
        .is_err());
    assert!(host.worker_thread_context(&other).is_empty());
    let mut blocked = assistant.clone();
    blocked.allowed_folders.clear();
    assert!(host
        .resolve_thread_action(&blocked, rooms::ADD, &args)
        .is_err());
    blocked = assistant.clone();
    blocked.profile.as_mut().unwrap().access = Access::Read;
    assert!(host
        .resolve_thread_action(&blocked, rooms::ADD, &args)
        .is_err());
    blocked = assistant.clone();
    blocked.projects[0].tools = ProjectTools::Off;
    assert!(host
        .resolve_thread_action(&blocked, rooms::ADD, &args)
        .is_err());
    let input = offer(
        &host,
        &id,
        rooms::ADD,
        "Invite Partner to Copper.",
        Some("partner"),
    );
    let mut session = host.store().session().unwrap().unwrap();
    session["profiles"][1]["persona"] = json!("Changed after review");
    host.store().save_session(&session).unwrap();
    assert!(host.personal_handoff_chat_checked(input).await.is_err());
    assert_eq!(
        host.store()
            .room("thread")
            .unwrap()
            .unwrap()
            .snapshot
            .participants
            .len(),
        1
    );
    let mut linked = task.result_data.clone().unwrap();
    linked["delegationContext"] = json!([{"source":"projectRequest"}]);
    host.assistant_tasks
        .set_result_data(&task.id, task.revision, &task.owner, Some(linked))
        .unwrap();
    assert!(host
        .resolve_thread_action(&assistant, rooms::ADD, &args)
        .is_err());
    assert!(host.worker_thread_context(&assistant).is_empty());
    teardown(host, root).await;
}
