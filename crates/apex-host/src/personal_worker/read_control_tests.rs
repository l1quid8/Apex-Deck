use super::*;
use crate::assistant_tasks::TaskMode;
use crate::personal::controls::{ChatReplyTarget, CheckedChatReply};
use crate::personal::OutsideSource;
use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};
use crate::personal_workspace::ProjectTools;
use serde_json::json;

#[tokio::test]
async fn worker_change_after_read_needs_a_separate_request_not_an_unusable_yes() {
    let (host, root, id, task) = fixture_with_attempt("read-then-remove", TaskMode::ReadOnly);
    let f = Fixture { host, root, id };
    f.host
        .change_assistant(&f.id, |a| {
            a.projects[0].tools = ProjectTools::Full;
            a.modes.read = ActionMode::Auto;
            a.profile.as_mut().unwrap().access = apex_core::Access::Full;
            Ok(())
        })
        .unwrap();
    let roster = || {
        f.host
            .store()
            .room("thread")
            .unwrap()
            .unwrap()
            .snapshot
            .participants
    };
    f.host
        .room_create(
            THREAD.into(),
            roster(),
            Default::default(),
            Some(task.owner.cwd.clone()),
        )
        .unwrap();
    let fake = Fake::new(true);
    let remove = app_call(
        "app.thread.remove_agent",
        json!({"id":"thread","agentId":"lead"}),
    );
    alfred_says(&fake, app_call("app.thread.read", json!({"id":THREAD})));
    alfred_says(&fake, remove.clone());
    let reply = lookup_turn(
        &f,
        &fake,
        "read-first",
        "Read the other discussion and remove Lead from Copper.",
    )
    .await;
    assert!(
        reply.contains("separate message") && !reply.contains('?'),
        "{reply}"
    );
    let after_read = f.get();
    let answer = after_read
        .messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .unwrap();
    assert_eq!(answer.outside, Some(OutsideSource::Report));
    assert!(after_read
        .admin_receipts
        .iter()
        .any(|r| r.ok && r.tool == "app.thread.read"));
    assert!(!after_read.extra.contains_key("threadActionConfirmation"));
    assert!(!after_read.extra.contains_key("handoffControlConfirmations"));
    assert!(no_command_tasks(&f));
    assert_eq!(roster().len(), 1);
    alfred_says(&fake, remove);
    let question = lookup_turn(&f, &fake, "direct", "Remove Lead from Copper.").await;
    let ready = f.get();
    let offer = &ready.extra["threadActionConfirmation"];
    assert_eq!(offer["label"], question);
    assert!(question.contains("Remove Lead") && question.contains("can’t add Lead back"));
    assert_eq!(ready.messages.last().unwrap().outside, None);
    assert_eq!(roster().len(), 1);
    f.host
        .personal_handoff_chat_checked(CheckedChatReply {
            expected_host_id: ready.host_id.clone(),
            assistant_id: f.id.clone(),
            request_id: "phone:confirm".into(),
            text: "yes".into(),
            expected_after_event: ready.counters.event,
            expected_after_message: ready.counters.message,
            target: ChatReplyTarget::Handoff {
                event_id: offer["eventId"].as_str().unwrap().into(),
            },
        })
        .await
        .unwrap();
    assert!(roster().is_empty());
    assert_eq!(fake.runs(), 0);
    teardown(Arc::clone(&f.host), f.root.clone()).await;
}
