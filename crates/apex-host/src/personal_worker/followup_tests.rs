use super::*;
use crate::assistant_tasks::TaskMode;
use crate::personal::{controls::CheckedChatReply, PersonalAssistantView};
use crate::personal_handoff::HandoffSlot;
use serde_json::json;

async fn say(f: &Fixture, fake: &Arc<Fake>, id: &str, text: &str) -> String {
    f.host.personal_send(&f.id, id, text).unwrap();
    f.drain(&fake.tools()).await;
    last_reply(f)
}

async fn choose_worker() -> (Fixture, Arc<Fake>, String) {
    let f = Fixture::new();
    let project = phone_agents(&f);
    let fake = Fake::new(true);
    alfred_says(
        &fake,
        json!({"reply":"Who?", "handoffDraft":{"brief":"Inspect the icons","project":project,"mode":"isolated"}}),
    );
    let question = say(
        &f,
        &fake,
        "job",
        "Inspect the icons in a new thread called “Icon grid”.",
    )
    .await;
    let draft = f.get().pending_handoffs[0].clone();
    assert_eq!(draft.mode, TaskMode::Isolated);
    assert_eq!(draft.missing, HandoffSlot::Workers, "{question}");
    assert!(question.contains("Opussy or Methos"), "{question}");
    (f, fake, question)
}

fn choose(f: &Fixture, fake: &Fake, worker: &str) {
    let draft = f.get().pending_handoffs[0].clone();
    alfred_says(
        fake,
        json!({"reply":"", "handoffUpdate":{"draftId":draft.id,"revision":draft.revision,"workers":[worker]}}),
    );
}

fn answer(f: &Fixture, key: &str, text: &str) -> CheckedChatReply {
    let a = f.get();
    let view = PersonalAssistantView::from(&a);
    CheckedChatReply {
        assistant_id: f.id.clone(),
        expected_host_id: a.host_id,
        request_id: key.into(),
        text: text.into(),
        expected_after_event: a.counters.event,
        expected_after_message: a.counters.message,
        target: view.chat_reply_target.unwrap(),
    }
}

#[tokio::test]
async fn indirect_worker_choice_and_read_only_limit_are_reviewed_together() {
    let (f, fake, _) = choose_worker().await;
    choose(&f, &fake, "mythos");
    let question = say(&f, &fake, "pick", "the latter, but no file changes").await;
    assert!(
        question.contains("Methos") && question.contains("read-only") && question.ends_with('?'),
        "{question}"
    );
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 2);
    assert!(fake.requests.lock().unwrap()[1].computer.is_none());
    assert!(fake.attachment_roots.lock().unwrap()[1].is_empty());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:yes", "yes"))
        .unwrap();
    f.drain(&fake.tools()).await;
    let tasks = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].workers, ["mythos"]);
    assert_eq!(tasks[0].mode, TaskMode::ReadOnly);
}

#[tokio::test]
async fn side_answer_does_not_reorder_the_host_worker_question() {
    let (f, fake, offered) = choose_worker().await;
    let explanation = "Read-only means the agent can inspect files without editing them.";
    alfred_says(&fake, json!({"reply":explanation,"keepRequest":true}));
    assert_eq!(
        say(&f, &fake, "explain", "What does read-only mean?").await,
        explanation
    );
    assert_eq!(f.get().pending_handoffs[0].mode, TaskMode::Isolated);
    let side = "Methos might be quicker, but I don’t know.";
    alfred_says(&fake, json!({"reply":side,"keepRequest":true}));
    assert_eq!(say(&f, &fake, "side", "Which is quicker?").await, side);
    choose(&f, &fake, "jigga");
    let question = say(&f, &fake, "pick", "go with the first").await;
    let reference: serde_json::Value = serde_json::from_str(
        fake.prompts
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .lines()
            .find(|line| line.starts_with('{'))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(reference["lastQuestion"], offered);
    assert_eq!(reference["lastAnswer"], side);
    assert_eq!(reference["workers"][0]["id"], "jigga");
    assert!(
        question.contains("Opussy") && question.ends_with('?'),
        "{question}"
    );
    let old = answer(&f, "mac:old", "yes");
    let adjusted = say(&f, &fake, "scope", "yes, but no file changes").await;
    assert!(
        adjusted.contains("read-only") && adjusted.ends_with('?'),
        "{adjusted}"
    );
    assert!(f.host.personal_chat_reply_checked(old).is_err());
    f.host
        .personal_chat_reply_checked(answer(&f, "mac:no", "no"))
        .unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.get().pending_handoffs.is_empty());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}

#[tokio::test]
async fn changed_worker_order_or_bad_update_asks_again_with_the_humans_limit() {
    for changed in [false, true] {
        let (f, fake, _) = choose_worker().await;
        if changed {
            let mut session = f.host.store().session().unwrap().unwrap();
            session["profiles"][0]["display_name"] = json!("New name");
            f.host.store().save_session(&session).unwrap();
            choose(&f, &fake, "jigga");
        } else {
            fake.say("I’ll do that.");
        }
        let question = say(&f, &fake, "pick", "the first, but no file changes").await;
        let draft = f.get().pending_handoffs[0].clone();
        assert_eq!(draft.missing, HandoffSlot::Workers, "{question}");
        assert_eq!(draft.mode, TaskMode::ReadOnly);
        assert!(draft.confirm_required && draft.destination.unwrap().workers.is_empty());
        assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    }
}
#[tokio::test]
async fn no_available_workers_ends_an_outdated_question_with_the_reason() {
    let (f, fake, _) = choose_worker().await;
    let mut session = f.host.store().session().unwrap().unwrap();
    session["profiles"] = json!([]);
    f.host.store().save_session(&session).unwrap();
    alfred_says(&fake, json!({"reply":"Any preference?"}));
    let reply = say(&f, &fake, "safer", "the latter, but no file changes").await;
    assert!(reply.contains("no saved agents"), "{reply}");
    assert!(f.get().pending_handoffs.is_empty());
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
}
