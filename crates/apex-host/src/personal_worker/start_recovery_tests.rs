use super::*;
use crate::personal::{controls::CheckedChatReply, PersonalAssistantView};

async fn ready(limit: u64) -> (Fixture, Arc<Fake>) {
    let f = Fixture::new();
    let project = phone_agents(&f);
    let mut session = f.host.store().session().unwrap().unwrap();
    for worker in session["profiles"].as_array_mut().unwrap() {
        worker["backend"] = serde_json::json!({"kind":"scripted","lines":["Review complete."]});
    }
    f.host.store().save_session(&session).unwrap();
    unverified_thread(&f);
    let fake = Fake::new(true);
    alfred_says(
        &fake,
        serde_json::json!({
            "reply": "On it.",
            "delegations": [review_job(&project, "Review the login", None, Some("Login"))]
        }),
    );
    f.host
        .personal_send(
            &f.id,
            "phone:prepare",
            "Have Opussy review the login bug in Old plans",
        )
        .unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.get().pending_handoffs[0].ready_for_consent());
    f.host
        .change_assistant(&f.id, |a| {
            a.budget.daily_limit_micros = Some(limit);
            a.budget.unknown_cost_ok = true;
            Ok(())
        })
        .unwrap();
    (f, fake)
}

fn consent(f: &Fixture, request: &str) -> CheckedChatReply {
    let a = f.get();
    CheckedChatReply {
        expected_host_id: a.host_id.clone(),
        assistant_id: a.id.clone(),
        request_id: request.into(),
        text: "yes".into(),
        expected_after_event: a.counters.event,
        expected_after_message: a.counters.message,
        target: PersonalAssistantView::from(&a)
            .chat_reply_target
            .expect("visible question"),
    }
}

#[tokio::test]
async fn a_checked_confirmation_does_not_spend_against_itself() {
    let (f, fake) = ready(1_000_000_000).await;
    let expected = 1_000_000_000 - f.get().spent_today(now());
    f.host
        .personal_chat_reply_checked(consent(&f, "phone:start"))
        .unwrap();
    f.drain(&fake.tools()).await;
    let tasks = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(tasks.len(), 1, "{:?}", f.get().messages);
    assert_eq!(
        tasks[0].result_data.as_ref().unwrap()["standingTrust"],
        true
    );
    assert_eq!(
        tasks[0].result_data.as_ref().unwrap()["spendLimitMicros"],
        expected
    );
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rejected_chat_start_needs_fresh_consent_after_restart_and_correction() {
    let (mut f, fake) = ready(0).await;
    let initial = f.get().pending_handoffs[0].clone();
    let first = consent(&f, "phone:first");
    f.host.personal_chat_reply_checked(first.clone()).unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.lines("assistant", "delegation_failed"), 1);
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    let retry = f.get().pending_handoffs[0].clone();
    assert!(retry.revision > initial.revision);
    assert!(retry.confirm_required && retry.ready_for_consent());
    assert_eq!(retry.source_event_id, initial.source_event_id);
    assert_eq!(retry.brief, initial.brief);
    assert_eq!(retry.mode, initial.mode);
    assert_eq!(retry.destination, initial.destination);
    assert!(last_reply(&f).contains(retry.plan.as_deref().unwrap()));
    f.restart();
    f.host
        .change_assistant(&f.id, |a| {
            a.budget.daily_limit_micros = None;
            Ok(())
        })
        .unwrap();
    assert!(
        f.host
            .personal_chat_reply_checked(first.clone())
            .unwrap()
            .duplicate
    );
    let mut stale = consent(&f, "phone:stale");
    stale.target = first.target;
    assert!(f.host.personal_chat_reply_checked(stale).is_err());
    f.host
        .personal_send(&f.id, "phone:correct", "use Methos")
        .unwrap();
    f.drain(&fake.tools()).await;
    assert!(last_reply(&f).contains("Methos"));
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    let answer = consent(&f, "mac:accept");
    f.host.personal_chat_reply_checked(answer.clone()).unwrap();
    f.drain(&fake.tools()).await;
    assert!(
        f.host
            .personal_chat_reply_checked(answer)
            .unwrap()
            .duplicate
    );
    let tasks = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].workers, vec!["mythos"]);
    assert_eq!(tasks[0].mode, initial.mode);
    assert_eq!(f.lines("assistant", "delegation_failed"), 1);
    assert_eq!(f.get().announcement_receipts.len(), 1);
    assert!(f.get().pending_handoffs.is_empty());
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rejected_start_tap_consumes_old_revision_and_can_be_cancelled() {
    let (f, _) = ready(0).await;
    let first = f.get().pending_handoffs[0].clone();
    let tap = |revision, start| {
        f.host
            .personal_handoff_tap(&f.id, &first.id, revision, start)
    };
    assert!(tap(first.revision, true).is_err());
    assert_eq!(f.lines("assistant", "delegation_failed"), 1);
    let retry = f.get().pending_handoffs[0].clone();
    assert!(retry.revision > first.revision);
    assert!(retry.confirm_required && retry.ready_for_consent());
    assert!(last_reply(&f).contains(retry.plan.as_deref().unwrap()));
    assert!(tap(first.revision, true).is_err());
    assert_eq!(tap(retry.revision, false).unwrap(), None);
    assert!(tap(retry.revision, true).is_err());
    assert_eq!(f.lines("assistant", "delegation_failed"), 1);
    assert!(f.get().pending_handoffs.is_empty());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn stopped_start_cannot_restore_the_consumed_plan() {
    let (f, _) = ready(0).await;
    let draft = f.get().pending_handoffs[0].clone();
    STOP_REPLY_AT.with(|point| point.set(Some("before-publication")));
    let result = f
        .host
        .personal_handoff_tap(&f.id, &draft.id, draft.revision, true);
    assert_eq!(STOP_REPLY_AT.with(|point| point.take()), None);
    assert!(result.is_err());
    assert!(f.get().pending_handoffs.is_empty());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn a_new_message_after_claim_prevents_consuming_the_earlier_confirmation() {
    let (f, fake) = ready(1_000_000_000).await;
    let first = consent(&f, "phone:confirm");
    f.host.personal_chat_reply_checked(first.clone()).unwrap();
    let tools = fake.tools();
    let (_, claimed) = f
        .host
        .personal_claim(&tools, &std::collections::HashSet::new(), 1, 1)
        .unwrap()
        .pop()
        .unwrap();
    f.host
        .personal_send(&f.id, "mac:change", "Hold on, I want a different agent.")
        .unwrap();
    let newer = f.get();
    f.host.personal_do(&tools, claimed).await.unwrap();
    assert_eq!(f.get().messages, newer.messages);
    assert_eq!(f.get().pending_handoffs, newer.pending_handoffs);
    assert!(f.host.personal_chat_reply_checked(first).unwrap().duplicate);
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn a_worker_waiting_after_consent_holds_a_reviewable_plan() {
    use crate::assistant_tasks::{AssistantLineage, HandoffPreparation, TaskOwner, TaskStatus};
    use crate::personal::controls::ChatReplyTarget;
    use crate::personal_workspace::AssistantRef;

    let (f, fake) = ready(1_000_000_000).await;
    let original = f.get().pending_handoffs[0].clone();
    let first = consent(&f, "phone:confirm");
    f.host.personal_chat_reply_checked(first.clone()).unwrap();
    let project = original.project.clone().unwrap();
    let ledger = &f.host.assistant_tasks;
    let job = ledger
        .prepare_handoff(HandoffPreparation {
            owner: TaskOwner {
                workspace_id: project.workspace_id.clone(),
                host_id: project.host_id.clone(),
                cwd: project.cwd.clone(),
                conversation_id: "earlier".into(),
            },
            request_id: "other".into(),
            batch_id: "other".into(),
            revision: 1,
            original_request: "Inspect".into(),
            brief: "Inspect".into(),
            destination: on_thread(&["jigga"]),
            mode: original.mode,
            review_criteria: vec![],
            context: None,
            lineage: Some(AssistantLineage {
                assistant: AssistantRef {
                    host_id: project.host_id.clone(),
                    assistant_id: f.id.clone(),
                },
                project,
                source_event_id: "other".into(),
                delegation_id: "other".into(),
            }),
        })
        .unwrap();
    let queued = ledger
        .set_destination(
            &job.id,
            job.revision,
            &job.owner,
            job.destination.unwrap(),
            job.brief,
        )
        .unwrap();
    let waiting = ledger
        .transition(
            &job.id,
            queued.revision,
            &job.owner,
            TaskStatus::NeedsYou,
            None,
        )
        .unwrap();
    f.drain(&fake.tools()).await;
    let held = f.get().pending_handoffs[0].clone();
    assert!(held.revision > original.revision);
    assert_eq!(held.plan, original.plan);
    assert!(last_reply(&f).contains(held.plan.as_deref().unwrap()));
    assert_eq!(ledger.list(None).unwrap().len(), 1);
    assert!(f
        .host
        .personal_chat_reply_checked(consent(&f, "mac:blocked"))
        .is_err());
    ledger
        .transition(
            &job.id,
            waiting.revision,
            &job.owner,
            TaskStatus::Cancelled,
            None,
        )
        .unwrap();
    let review = CheckedChatReply {
        text: "what needs approval?".into(),
        target: ChatReplyTarget::Review,
        ..consent(&f, "mac:review")
    };
    f.host.personal_chat_reply_checked(review).unwrap();
    assert_eq!(last_reply(&f), format!("{}?", held.plan.unwrap()));
    assert!(f.host.personal_chat_reply_checked(first).unwrap().duplicate);
    assert_eq!(ledger.list(None).unwrap().len(), 1);
    f.host
        .personal_chat_reply_checked(consent(&f, "mac:confirm"))
        .unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(ledger.list(None).unwrap().len(), 2);
    assert_eq!(f.get().announcement_receipts.len(), 1);
}
