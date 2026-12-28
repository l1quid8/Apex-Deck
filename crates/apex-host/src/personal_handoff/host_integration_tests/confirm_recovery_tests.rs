use super::*;
use crate::assistant_tasks::{TaskMode, TaskStatus};
use crate::personal::{controls::CheckedChatReply, EventState, PersonalAssistant, PersonalAssistantView, PersonalDocument};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

struct ConfirmFixture {
    host: Arc<crate::Host>,
    root: PathBuf,
    assistant_id: String,
}

impl ConfirmFixture {
    fn new() -> Self {
        let seq = super::TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "handoff-confirm-recovery-{}-{}-{seq}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let host = crate::Host::new(
            crate::HostPaths {
                data: root.join("data"),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        std::fs::write(root.join("data/host-id"), "h").unwrap();
        let project_dir = root.join("apex-deck");
        std::fs::create_dir_all(&project_dir).unwrap();
        let cwd = project_dir.canonicalize().unwrap().to_string_lossy().into_owned();
        host.session_save(json!({
            "version": 1,
            "workspaces": [{"id": "w-apex", "hostId": "h", "name": "apex-deck", "path": cwd}],
            "profiles": [
                {"id": "methos", "display_name": "Methos", "persona": "", "backend": {"kind": "scripted", "lines": ["Icons done."]}, "access": "full"},
                {"id": "opussy", "display_name": "Opussy", "persona": "", "backend": {"kind": "scripted", "lines": ["Icons done."]}, "access": "full"}
            ]
        }))
        .unwrap();
        let assistant: PersonalAssistant = serde_json::from_value(json!({
            "id": "a", "hostId": "h", "name": "Alfred", "style": "",
            "workspaceConfigVersion": 4,
            "profile": {"id": "alfred", "display_name": "Alfred", "persona": "", "backend": {"kind": "scripted", "lines": ["Unscripted model call."]}, "access": "full"},
            "projects": [{"project": {"hostId": "h", "workspaceId": "w-apex", "cwd": cwd}, "tools": "full"}],
            "allowedFolders": [cwd], "paused": false, "revision": 1, "createdAt": 0,
            "modes": {"read": "auto", "write": "ask", "send": "ask", "spend": "ask"},
            "counters": {"message": 0, "event": 0, "task": 0, "decision": 0},
            "messages": [], "events": [], "tasks": []
        }))
        .unwrap();
        host.store()
            .save_personal(&PersonalDocument {
                version: 1,
                assistants: vec![assistant],
                extra: Default::default(),
            })
            .unwrap();
        Self {
            host,
            root,
            assistant_id: "a".into(),
        }
    }

    fn get(&self) -> PersonalAssistant {
        self.host.personal_get(&self.assistant_id).unwrap()
    }

    fn restart(&mut self) {
        self.host = crate::Host::new(
            crate::HostPaths {
                data: self.root.join("data"),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        self.host.personal_recover().unwrap();
        self.host.reconcile_personal_handoff_announcements().unwrap();
    }

    fn open_confirm_draft(&self, request_id: &str, text: &str) -> PendingHandoff {
        let sent = self.host.personal_send(&self.assistant_id, request_id, text).unwrap();
        self.host
            .change_assistant(&self.assistant_id, |a| {
                a.events
                    .iter_mut()
                    .find(|e| e.id == sent.event_id)
                    .unwrap()
                    .state = EventState::Processing;
                Ok(())
            })
            .unwrap();
        let state = self.get();
        let res = self
            .host
            .resolve_personal_handoff(&state, &sent.event_id, None, true)
            .unwrap();
        let HandoffResolution::Reply(reply) = res else {
            panic!("expected confirmation prompt");
        };
        self.host
            .change_assistant(&self.assistant_id, |a| {
                a.events
                    .iter_mut()
                    .find(|e| e.id == sent.event_id)
                    .unwrap()
                    .state = EventState::Done;
                a.post(
                    "assistant",
                    "chat",
                    reply.clone(),
                    None,
                    Some(sent.event_id.clone()),
                    crate::personal::now(),
                );
                Ok(())
            })
            .unwrap();
        let draft = self.get().pending_handoffs[0].clone();
        assert_eq!(draft.missing, HandoffSlot::Confirm);
        assert!(draft.ready_for_consent());
        draft
    }

    fn tap_input(&self, request_id: &str, draft: &PendingHandoff, selection: HandoffSelection) -> HandoffSelectInput {
        HandoffSelectInput {
            assistant_id: self.assistant_id.clone(),
            request_id: request_id.into(),
            draft_id: draft.id.clone(),
            expected_draft_revision: draft.revision,
            slot: HandoffSlot::Confirm,
            selection,
            owner: None,
        }
    }
}

impl Drop for ConfirmFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn tap_confirm_crash_after_atomic_stage_recovers_on_retry_without_losing_or_repeating() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-1",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let input = f.tap_input("yes-1", &draft, HandoffSelection::Confirm);
    let receipt_key = format!("handoff-select:{}", input.request_id);

    // Stage the exact atomic state written before recover_saved_reply creates the task:
    // draft removed, source_event carries saved_reply + Processing, unfinished receipt recorded.
    let project = draft.project.clone().unwrap();
    let destination = draft.destination.clone().unwrap();
    let prep = f
        .host
        .prepare_resolved_personal_handoff(
            &f.assistant_id,
            &draft.source_event_id,
            draft.brief.clone(),
            project,
            destination,
            draft.mode,
            "I’m starting **Icons** with Methos in a separate copy of apex-deck.".into(),
        )
        .unwrap();
    let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = prep else {
        panic!("expected fresh Stage prep");
    };
    f.host
        .change_assistant(&f.assistant_id, |a| {
            f.host
                .stage_resolved_personal_handoff_locked(a, &draft.source_event_id, &prepared, retryable)?;
            a.pending_handoffs.retain(|d| d.id != draft.id);
            let pending_receipt = HandoffSelectReceipt {
                draft: Some(draft.clone()),
                task_id: None,
                task_revision: None,
                duplicate: false,
            };
            a.extra
                .entry("handoffSelectReceipts")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap()
                .insert(receipt_key.clone(), json!([input, pending_receipt]));
            Ok(())
        })
        .unwrap();

    // Simulate SIGKILL right after the atomic commit (before any task is saved).
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    f.restart();
    assert_eq!(
        f.get()
            .events
            .iter()
            .find(|e| e.id == draft.source_event_id)
            .unwrap()
            .state,
        EventState::Received
    );

    // Retrying the exact same tap request settles cleanly on one task, never refused as cancelled.
    let retry = f.host.personal_handoff_select_impl(input.clone()).unwrap();
    assert!(retry.duplicate);
    assert!(retry.draft.is_none());
    let task_id = retry.task_id.clone().expect("task admitted on retry");

    // Replaying again stays idempotent with zero duplicate tasks or announcements.
    let replay = f.host.personal_handoff_select_impl(input).unwrap();
    assert!(replay.duplicate);
    assert_eq!(replay.task_id.as_deref(), Some(task_id.as_str()));
    let tasks = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, task_id);
    assert_eq!(tasks[0].mode, TaskMode::Isolated);
    assert_eq!(
        f.get()
            .messages
            .iter()
            .filter(|m| m.text.starts_with("I’m starting"))
            .count(),
        1
    );
    assert_eq!(f.get().announcement_receipts.len(), 1);
    assert!(f.get().pending_handoffs.is_empty());
}

#[tokio::test]
async fn tap_confirm_crash_after_task_admission_before_final_receipt_retry_is_idempotent() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-2",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let input = f.tap_input("yes-2", &draft, HandoffSelection::Confirm);
    let receipt_key = format!("handoff-select:{}", input.request_id);

    let first = f.host.personal_handoff_select_impl(input.clone()).unwrap();
    let task_id = first.task_id.clone().expect("admitted task");
    assert!(!first.duplicate);

    // Roll back only the post-admission receipt update, simulating SIGKILL between
    // recover_saved_reply completing and the final handoffSelectReceipts overwrite.
    f.host
        .change_assistant(&f.assistant_id, |a| {
            let unfinished = HandoffSelectReceipt {
                draft: Some(draft.clone()),
                task_id: None,
                task_revision: None,
                duplicate: false,
            };
            a.extra
                .get_mut("handoffSelectReceipts")
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(receipt_key.clone(), json!([input, unfinished]));
            Ok(())
        })
        .unwrap();

    f.restart();
    let retry = f.host.personal_handoff_select_impl(input).unwrap();
    assert!(retry.duplicate);
    assert!(retry.draft.is_none());
    assert_eq!(retry.task_id.as_deref(), Some(task_id.as_str()));
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
    assert_eq!(
        f.get()
            .messages
            .iter()
            .filter(|m| m.text.starts_with("I’m starting"))
            .count(),
        1
    );
}

#[tokio::test]
async fn tap_confirm_crash_before_commit_keeps_plan_open_with_no_auto_replay() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-3",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let input = f.tap_input("yes-3", &draft, HandoffSelection::Confirm);

    // Crash before the atomic commit persists: nothing starts automatically on restart.
    f.restart();
    let tools = crate::personal_worker::WorkerTools::real(f.host.data_dir());
    assert!(!f.host.personal_step(&tools).await.unwrap());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert_eq!(f.get().pending_handoffs.len(), 1);
    assert_eq!(f.get().pending_handoffs[0].revision, draft.revision);

    // Explicit retry after restart commits cleanly once.
    let retry = f.host.personal_handoff_select_impl(input).unwrap();
    assert!(!retry.duplicate);
    assert!(retry.task_id.is_some());
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
    assert!(f.get().pending_handoffs.is_empty());
}

#[tokio::test]
async fn rejected_tap_confirm_cannot_replay_after_limit_lifted_or_newer_revision_succeeds() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-4",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    f.host
        .change_assistant(&f.assistant_id, |a| {
            a.budget.daily_limit_micros = Some(0);
            a.budget.unknown_cost_ok = true;
            Ok(())
        })
        .unwrap();

    let first_input = f.tap_input("yes-4-r1", &draft, HandoffSelection::Confirm);
    assert!(f.host.personal_handoff_select_impl(first_input.clone()).is_err());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    let next_draft = f.get().pending_handoffs[0].clone();
    assert!(next_draft.revision > draft.revision);

    // Even if SIGKILL left the rejected receipt unfinished before finalization, lifting
    // the limit must never revive or auto-admit the rejected confirmation.
    f.host
        .change_assistant(&f.assistant_id, |a| {
            a.budget.daily_limit_micros = None;
            let unfinished = HandoffSelectReceipt {
                draft: Some(draft.clone()),
                task_id: None,
                task_revision: None,
                duplicate: false,
            };
            a.extra
                .get_mut("handoffSelectReceipts")
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(
                    format!("handoff-select:{}", first_input.request_id),
                    json!([first_input, unfinished]),
                );
            Ok(())
        })
        .unwrap();
    f.restart();
    assert!(f.host.personal_handoff_select_impl(first_input.clone()).is_err());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());

    // Confirming the newer revision with a fresh request id succeeds once.
    let second_input = f.tap_input("yes-4-r2", &next_draft, HandoffSelection::Confirm);
    let second = f.host.personal_handoff_select_impl(second_input).unwrap();
    assert!(second.task_id.is_some());
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);

    // Replaying the old rejected confirmation still fails even after the newer revision created a task.
    assert!(f.host.personal_handoff_select_impl(first_input).is_err());
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
}

#[tokio::test]
async fn tap_cancel_records_idempotent_receipt_atomically() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-5",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let cancel = f.tap_input("cancel-5", &draft, HandoffSelection::Cancel);

    let first = f.host.personal_handoff_select_impl(cancel.clone()).unwrap();
    assert!(!first.duplicate);
    assert!(first.task_id.is_none());
    assert!(f.get().pending_handoffs.is_empty());

    f.restart();
    let retry = f.host.personal_handoff_select_impl(cancel).unwrap();
    assert!(retry.duplicate);
    assert!(retry.task_id.is_none());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn typed_and_checked_confirm_stage_atomically_and_never_rerun_confirmation_after_crash() {
    for checked in [false, true] {
        let mut f = ConfirmFixture::new();
        let draft = f.open_confirm_draft(
            "ask-6",
            "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
        );
        let yes_event_id = if checked {
            let a = f.get();
            f.host
                .personal_chat_reply_checked(CheckedChatReply {
                    expected_host_id: a.host_id.clone(),
                    assistant_id: a.id.clone(),
                    request_id: "yes-6".into(),
                    text: "yes".into(),
                    expected_after_event: a.counters.event,
                    expected_after_message: a.counters.message,
                    target: PersonalAssistantView::from(&a)
                        .chat_reply_target
                        .expect("visible confirm prompt"),
                })
                .unwrap()
                .event_id
        } else {
            f.host
                .personal_send(&f.assistant_id, "yes-6", "yes")
                .unwrap()
                .event_id
        };
        f.host
            .change_assistant(&f.assistant_id, |a| {
                a.events
                    .iter_mut()
                    .find(|e| e.id == yes_event_id)
                    .unwrap()
                    .state = EventState::Processing;
                Ok(())
            })
            .unwrap();

        let before = f.get();
        let prep = f
            .host
            .prepare_resolved_personal_handoff(
                &f.assistant_id,
                &draft.source_event_id,
                draft.brief.clone(),
                draft.project.clone().unwrap(),
                draft.destination.clone().unwrap(),
                draft.mode,
                "I’m starting **Icons** with Methos in a separate copy of apex-deck.".into(),
            )
            .unwrap();
        let outcome = f
            .host
            .consume_and_stage_chat_handoff(&before, &draft, &yes_event_id, true, &prep)
            .unwrap();
        assert!(matches!(outcome, resolve::ConsumeChatHandoff::Staged));

        // Right after the single atomic commit (simulated SIGKILL before recover_saved_reply):
        // draft is consumed, yes_event remains Processing (until source settles) with a durable
        // handoffConfirmEvents marker so restart cannot rerun it, and source_event carries
        // saved_reply + Processing.
        let mid = f.get();
        assert!(mid.pending_handoffs.is_empty());
        assert_eq!(
            mid.events.iter().find(|e| e.id == yes_event_id).unwrap().state,
            EventState::Processing
        );
        assert_eq!(
            mid.extra
                .get("handoffConfirmEvents")
                .and_then(|v| v.get(&yes_event_id))
                .and_then(|v| v.as_str()),
            Some(draft.source_event_id.as_str())
        );
        let src = mid.events.iter().find(|e| e.id == draft.source_event_id).unwrap();
        assert_eq!(src.state, EventState::Processing);
        assert!(src.saved_reply.is_some());
        assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());

        // Restart and let worker recovery drain: source_event finishes admitting once,
        // yes_event settles to Done without rerunning or triggering a model call or stale-reply error.
        f.restart();
        let tools = crate::personal_worker::WorkerTools::real(f.host.data_dir());
        while f.host.personal_step(&tools).await.unwrap() {}

        let tasks = f.host.assistant_tasks.list(None).unwrap();
        assert_eq!(tasks.len(), 1, "checked={checked}");
        assert!(
            !matches!(tasks[0].status, TaskStatus::Proposed | TaskStatus::NeedsClarification),
            "checked={checked}: {:?}",
            tasks[0].status
        );
        assert!(
            tasks[0]
                .announcement_gate
                .as_ref()
                .is_some_and(|gate| gate.released_at_ms.is_some()),
            "checked={checked}: gate must be released before completion"
        );
        let after = f.get();
        assert_eq!(
            after.events.iter().find(|e| e.id == yes_event_id).unwrap().state,
            EventState::Done,
            "checked={checked}"
        );
        assert!(
            after
                .extra
                .get("handoffConfirmEvents")
                .and_then(|v| v.get(&yes_event_id))
                .is_none(),
            "checked={checked}: confirmation marker cleaned up once settled"
        );
        assert!(
            !after
                .messages
                .iter()
                .any(|m| m.text.contains("Unscripted model call") || m.text.contains("can’t verify that handoff reply")),
            "checked={checked}: {:?}",
            after.messages
        );
        assert_eq!(
            after
                .messages
                .iter()
                .filter(|m| m.text.starts_with("I’m starting"))
                .count(),
            1,
            "checked={checked}"
        );
    }
}

#[tokio::test]
async fn tap_confirm_crash_after_atomic_stage_recovers_in_background_without_client_retry() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-7",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let input = f.tap_input("yes-7", &draft, HandoffSelection::Confirm);
    let receipt_key = format!("handoff-select:{}", input.request_id);

    let project = draft.project.clone().unwrap();
    let destination = draft.destination.clone().unwrap();
    let prep = f
        .host
        .prepare_resolved_personal_handoff(
            &f.assistant_id,
            &draft.source_event_id,
            draft.brief.clone(),
            project,
            destination,
            draft.mode,
            "I’m starting **Icons** with Methos in a separate copy of apex-deck.".into(),
        )
        .unwrap();
    let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = prep else {
        panic!("expected fresh Stage prep");
    };
    f.host
        .change_assistant(&f.assistant_id, |a| {
            f.host
                .stage_resolved_personal_handoff_locked(a, &draft.source_event_id, &prepared, retryable)?;
            a.pending_handoffs.retain(|d| d.id != draft.id);
            let pending_receipt = HandoffSelectReceipt {
                draft: Some(draft.clone()),
                task_id: None,
                task_revision: None,
                duplicate: false,
            };
            a.extra
                .entry("handoffSelectReceipts")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap()
                .insert(receipt_key, json!([input, pending_receipt]));
            Ok(())
        })
        .unwrap();

    // Restart without any client retry: background personal_step drains the durable saved_reply.
    f.restart();
    let tools = crate::personal_worker::WorkerTools::real(f.host.data_dir());
    while f.host.personal_step(&tools).await.unwrap() {}

    let tasks = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(tasks.len(), 1);
    assert!(
        tasks[0]
            .announcement_gate
            .as_ref()
            .is_some_and(|gate| gate.released_at_ms.is_some()),
        "announcement gate must be released once source publication settles"
    );
    let after = f.get();
    assert!(after.pending_handoffs.is_empty());
    assert_eq!(after.announcement_receipts.len(), 1);
    assert_eq!(
        after
            .messages
            .iter()
            .filter(|m| m.text.starts_with("I’m starting"))
            .count(),
        1
    );
    assert!(!after.messages.iter().any(|m| m.text.contains("Unscripted model call")));
}

#[tokio::test]
async fn tap_confirm_crash_after_task_created_before_source_done_publishes_and_releases_once() {
    let mut f = ConfirmFixture::new();
    let draft = f.open_confirm_draft(
        "ask-8",
        "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
    );
    let input = f.tap_input("yes-8", &draft, HandoffSelection::Confirm);
    let receipt_key = format!("handoff-select:{}", input.request_id);

    let project = draft.project.clone().unwrap();
    let destination = draft.destination.clone().unwrap();
    let prep = f
        .host
        .prepare_resolved_personal_handoff(
            &f.assistant_id,
            &draft.source_event_id,
            draft.brief.clone(),
            project.clone(),
            destination.clone(),
            draft.mode,
            "I’m starting **Icons** with Methos in a separate copy of apex-deck.".into(),
        )
        .unwrap();
    let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = prep else {
        panic!("expected fresh Stage prep");
    };
    let frozen = prepared.delegations[0].clone();
    f.host
        .change_assistant(&f.assistant_id, |a| {
            f.host
                .stage_resolved_personal_handoff_locked(a, &draft.source_event_id, &prepared, retryable)?;
            a.pending_handoffs.retain(|d| d.id != draft.id);
            let pending_receipt = HandoffSelectReceipt {
                draft: Some(draft.clone()),
                task_id: None,
                task_revision: None,
                duplicate: false,
            };
            a.extra
                .entry("handoffSelectReceipts")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap()
                .insert(receipt_key, json!([input, pending_receipt]));
            Ok(())
        })
        .unwrap();

    // Admit the task with its unreleased AnnouncementGate, then simulate SIGKILL
    // before recover_saved_reply marks source_event Done or posts announcement_receipts.
    let current = f.get();
    let receipt = f
        .host
        .prepare_personal_delegation_with_preparation(
            crate::assistant_delegation::DelegationInput {
                assistant_id: f.assistant_id.clone(),
                project,
                source_event_id: draft.source_event_id.clone(),
                delegation_id: frozen.delegation_id.clone(),
                brief: frozen.brief.clone(),
                destination,
                mode: frozen.mode,
                review_criteria: vec![],
                expected_revision: current.revision,
            },
            Some(0),
            frozen.owner.clone(),
            frozen.revision,
            true,
            None,
        )
        .unwrap();
    let admitted_id = receipt["taskId"].as_str().unwrap().to_owned();

    f.restart();
    let pre = f.host.assistant_tasks.get(&admitted_id).unwrap().unwrap();
    assert!(
        pre.announcement_gate
            .as_ref()
            .is_some_and(|gate| gate.released_at_ms.is_none()),
        "gate stays unreleased until source publication completes"
    );

    let retry = f.host.personal_handoff_select_impl(input).unwrap();
    assert!(retry.duplicate);
    assert_eq!(retry.task_id.as_deref(), Some(admitted_id.as_str()));

    let post = f.host.assistant_tasks.get(&admitted_id).unwrap().unwrap();
    assert!(
        post.announcement_gate
            .as_ref()
            .is_some_and(|gate| gate.released_at_ms.is_some()),
        "retry completes publication and releases the gate"
    );
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
    assert_eq!(f.get().announcement_receipts.len(), 1);
    assert_eq!(
        f.get()
            .messages
            .iter()
            .filter(|m| m.text.starts_with("I’m starting"))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_background_recovery_and_tap_retry_admit_and_release_once() {
    for _ in 0..8 {
        let mut f = ConfirmFixture::new();
        let draft = f.open_confirm_draft(
            "ask-9",
            "Have Methos edit the avatar icons in a new thread called Icons under apex-deck.",
        );
        let input = f.tap_input("yes-9", &draft, HandoffSelection::Confirm);
        let receipt_key = format!("handoff-select:{}", input.request_id);

        let prep = f
            .host
            .prepare_resolved_personal_handoff(
                &f.assistant_id,
                &draft.source_event_id,
                draft.brief.clone(),
                draft.project.clone().unwrap(),
                draft.destination.clone().unwrap(),
                draft.mode,
                "I’m starting **Icons** with Methos in a separate copy of apex-deck.".into(),
            )
            .unwrap();
        let crate::personal_worker::ResolvedHandoffPrep::Stage { prepared, retryable, .. } = prep else {
            panic!("expected fresh Stage prep");
        };
        f.host
            .change_assistant(&f.assistant_id, |a| {
                f.host.stage_resolved_personal_handoff_locked(
                    a,
                    &draft.source_event_id,
                    &prepared,
                    retryable,
                )?;
                a.pending_handoffs.retain(|d| d.id != draft.id);
                let pending_receipt = HandoffSelectReceipt {
                    draft: Some(draft.clone()),
                    task_id: None,
                    task_revision: None,
                    duplicate: false,
                };
                a.extra
                    .entry("handoffSelectReceipts")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .unwrap()
                    .insert(receipt_key, json!([input, pending_receipt]));
                Ok(())
            })
            .unwrap();

        f.restart();
        let host_bg = f.host.clone();
        let host_retry = f.host.clone();
        let input_retry = input.clone();
        let tools = crate::personal_worker::WorkerTools::real(f.host.data_dir());
        let bg = tokio::spawn(async move {
            while host_bg.personal_step(&tools).await.unwrap() {}
        });
        let retry = tokio::task::spawn_blocking(move || host_retry.personal_handoff_select_impl(input_retry));
        let (bg_res, retry_res) = tokio::join!(bg, retry);
        bg_res.unwrap();
        let receipt = retry_res.unwrap().unwrap();
        assert!(receipt.duplicate);
        let task_id = receipt.task_id.expect("concurrent retry must settle on admitted task");

        let tasks = f.host.assistant_tasks.list(None).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, task_id);
        assert!(
            tasks[0]
                .announcement_gate
                .as_ref()
                .is_some_and(|gate| gate.released_at_ms.is_some()),
            "concurrent recovery must never strand an unreleased announcement gate"
        );
        let after = f.get();
        assert_eq!(
            after.messages.iter().filter(|m| m.kind == "delegation_failed").count(),
            0,
            "{:?}",
            after.messages
        );
        assert_eq!(after.announcement_receipts.len(), 1);
        assert_eq!(
            after
                .messages
                .iter()
                .filter(|m| m.text.starts_with("I’m starting"))
                .count(),
            1
        );
    }
}


