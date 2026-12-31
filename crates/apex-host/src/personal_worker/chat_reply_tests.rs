use super::*;
use crate::personal::{
    controls::{ChatReplyTarget, CheckedChatReply},
    PersonalAssistantView,
};
use serde_json::{json, Value};

fn current(f: &Fixture) -> PersonalAssistantView {
    PersonalAssistantView::from(&f.get())
}

fn input(f: &Fixture, request: &str, text: &str, target: ChatReplyTarget) -> CheckedChatReply {
    let a = f.get();
    CheckedChatReply {
        expected_host_id: a.host_id,
        assistant_id: f.id.clone(),
        request_id: request.into(),
        text: text.into(),
        expected_after_event: a.counters.event,
        expected_after_message: a.counters.message,
        target,
    }
}

fn answer(f: &Fixture, request: &str, text: &str) -> CheckedChatReply {
    input(
        f,
        request,
        text,
        current(f).chat_reply_target.expect("exact current request"),
    )
}

fn review(f: &Fixture, request: &str, text: &str) -> PersonalAssistantView {
    f.host
        .personal_chat_reply_checked(input(f, request, text, ChatReplyTarget::Review))
        .unwrap()
        .assistant
}

fn machine(f: &Fixture, request: Value) -> Value {
    serde_json::to_value(
        f.host
            .personal_machine_service(
                &f.id,
                "mac-1",
                "paired-mac",
                "invoice-folder-grant",
                serde_json::from_value(request).unwrap(),
            )
            .unwrap(),
    )
    .unwrap()
}

async fn ask(f: &Fixture, fake: &Arc<Fake>, id: &str, text: &str) {
    fake.say(&task_reply(r#"{"goal":"Check free space","argv":["df","-h","/"]}"#));
    f.host.personal_send(&f.id, id, text).unwrap();
    f.drain(&fake.tools()).await;
}

async fn pair() -> (Fixture, Arc<Fake>) {
    let f = Fixture::new();
    let fake = Fake::new(true);
    std::fs::write(f.root.join("slice/quote.txt"), "Quote 231: $150").unwrap();
    assert_eq!(machine(&f, json!({"kind":"link","name":"Mac"}))["kind"], "accepted");
    fake.say(r#"{"reply":"Checking.","task":{"goal":"Read invoice","tool":"machine.read","argv":["invoice.txt"],"machine":"mac-1","parallelReads":[{"goal":"Read quote","argv":["cat","quote.txt"]}]}}"#);
    f.host
        .personal_send(
            &f.id,
            "phone:compare",
            "Read quote.txt here and compare it with invoice.txt on my Mac.",
        )
        .unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.get().tasks.len(), 3);
    (f, fake)
}

#[tokio::test]
async fn two_reviewed_reads_share_one_answer_and_survive_lost_ack_restart_and_machine_resume() {
    let (mut f, fake) = pair().await;
    let a = current(&f);
    let prompt = a.chat_prompt.as_ref().expect("combined prompt");
    assert!(
        prompt.text.contains("invoice.txt") && prompt.text.contains("quote.txt") && prompt.text.contains("both once")
    );
    assert!(!prompt.text.contains("invoice-folder-grant"));
    assert_eq!(prompt.message_id, a.messages.last().unwrap().id);
    assert_eq!(prompt.replaces.len(), 2);
    let request = answer(&f, "phone:both", "Yes, please!");
    let accepted = f.host.personal_chat_reply_checked(request.clone()).unwrap();
    assert!(!accepted.duplicate);
    let saved = f.get();
    assert_eq!(saved.messages.len(), a.messages.len() + 2);
    let asked = &saved.messages[a.messages.len() - 1];
    assert_eq!(asked.id, prompt.message_id);
    assert_eq!(asked.role, "system");
    assert_eq!(asked.kind, "asked");
    assert_eq!(asked.text, prompt.text);
    assert_eq!(asked.task_id, a.messages.last().unwrap().task_id);
    assert!(!super::super::context::assemble(&saved, "What happened?", now(), &[]).contains(&asked.text));
    assert!(accepted.assistant.chat_prompt.is_none());
    assert!(accepted.assistant.chat_reply_target.is_none());
    let pair = &saved.messages[a.messages.len()..];
    assert_eq!(
        (pair[0].role.as_str(), pair[0].text.as_str()),
        ("human", "Yes, please!")
    );
    assert_eq!(pair[1].role, "assistant");
    assert!(pair.iter().all(|m| m.event_id.as_ref() == Some(&accepted.event_id)));
    assert_eq!(
        saved
            .events
            .iter()
            .filter(|e| e.state == EventState::Done && matches!(e.source, EventSource::Decision { approve: true, .. }))
            .count(),
        2
    );
    assert!(saved.tasks[..2]
        .iter()
        .all(|t| t.decision.as_ref().unwrap().status == DecisionStatus::Approved));
    f.restart();
    assert!(f.host.personal_chat_reply_checked(request.clone()).unwrap().duplicate);
    assert!(f
        .host
        .personal_chat_reply_checked(CheckedChatReply {
            text: "no".into(),
            ..request.clone()
        })
        .is_err());
    f.drain(&fake.tools()).await;
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        machine(&f, json!({"kind":"poll","availability":"asleep"}))["kind"],
        "idle"
    );
    let claim = machine(&f, json!({"kind":"poll","availability":"ready"}));
    assert_eq!(claim["kind"], "reserved");
    let step = |kind: &str| json!({"kind":kind,"taskId":claim["taskId"],"attemptId":claim["attemptId"],"actionId":claim["actionId"]});
    assert_eq!(machine(&f, step("start"))["kind"], "started");
    let mut result = step("result");
    result["outcome"] = json!({"kind":"text","text":"Invoice 501: $120"});
    assert_eq!(machine(&f, result)["kind"], "accepted");
    fake.say(r#"{"reply":"Invoice 501 is $30 below quote 231."}"#);
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(request).unwrap().duplicate);
    let done = f.get();
    assert!(done
        .tasks
        .iter()
        .all(|t| t.status == TaskStatus::Done && t.receipts.len() == 1));
    assert_eq!(done.messages.iter().filter(|m| m.text == "Yes, please!").count(), 1);
    assert_eq!(done.messages.iter().filter(|m| *m == asked).count(), 1);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 2);
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn declining_both_reads_never_dispatches_a_read_or_a_paid_summary() {
    let (mut f, fake) = pair().await;
    let prompt = current(&f).chat_prompt.unwrap();
    let no = answer(&f, "phone:no", "No, thanks.");
    let accepted = f.host.personal_chat_reply_checked(no.clone()).unwrap();
    assert!(accepted
        .assistant
        .messages
        .last()
        .unwrap()
        .text
        .contains("won’t read either file"));
    f.restart();
    assert!(f.host.personal_chat_reply_checked(no).unwrap().duplicate);
    assert!(f.get().messages.iter().any(|m| m.kind == "asked" && m.text == prompt.text));
    f.drain(&fake.tools()).await;
    let a = f.get();
    assert!(a
        .tasks
        .iter()
        .all(|t| t.status == TaskStatus::Cancelled && t.receipts.is_empty()));
    assert!(a.tasks[..2]
        .iter()
        .all(|t| t.decision.as_ref().unwrap().status == DecisionStatus::Denied));
    assert!(!a.events.iter().any(|e| long_work::owner(&e.source).is_some()));
    assert_eq!(
        machine(&f, json!({"kind":"poll","availability":"ready"}))["kind"],
        "idle"
    );
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn a_stale_second_read_wrong_owner_partial_group_or_ambiguous_text_never_approves_the_first() {
    let (f, fake) = pair().await;
    let before = f.get();
    let valid = answer(&f, "mac:reply", "yes to both");
    for text in [
        "yes?",
        "yes!!",
        "“yes”",
        "yes, except the quote",
        "yes to everything",
        "yes\nthen send it",
        "sure?",
        "cancel that",
    ] {
        assert!(
            f.host
                .personal_chat_reply_checked(CheckedChatReply {
                    text: text.into(),
                    ..valid.clone()
                })
                .is_err(),
            "{text}"
        );
    }
    for wrong in [
        CheckedChatReply {
            request_id: "voice:1".into(),
            ..valid.clone()
        },
        CheckedChatReply {
            expected_host_id: "other".into(),
            ..valid.clone()
        },
        CheckedChatReply {
            expected_after_event: 0,
            ..valid.clone()
        },
        CheckedChatReply {
            expected_after_message: 0,
            ..valid.clone()
        },
    ] {
        assert!(f.host.personal_chat_reply_checked(wrong).is_err());
    }
    for n in 0..4 {
        let mut wrong = valid.clone();
        let ChatReplyTarget::Decisions { decisions } = &mut wrong.target else {
            panic!()
        };
        match n {
            0 => decisions[1].params_hash.push('0'),
            1 => decisions[1].expected_opened_at += 1,
            2 => {
                decisions.pop();
                wrong.text = "yes".into();
            }
            _ => decisions[1] = decisions[0].clone(),
        }
        assert!(f.host.personal_chat_reply_checked(wrong).is_err());
    }
    assert_eq!(before, f.get());
    f.host
        .change_assistant(&f.id, |a| {
            a.tasks[1].operation.as_mut().unwrap().argv[1] = "another.txt".into();
            Ok(())
        })
        .unwrap();
    assert!(f.host.personal_chat_reply_checked(valid).is_err());
    assert!(f.get().tasks[..2].iter().all(|t| t.status == TaskStatus::NeedsYou));
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn a_new_answer_or_intervening_chat_invalidates_yes_until_exact_review() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    let valid = answer(&f, "phone:yes", "yes");
    let counter = f.get().counters.event;
    f.host
        .change_assistant(&f.id, |a| {
            a.post("assistant", "chat", "Unrelated. Yes?".into(), None, None, now());
            Ok(())
        })
        .unwrap();
    assert_eq!(f.get().counters.event, counter);
    assert!(f.host.personal_chat_reply_checked(valid.clone()).is_err());
    assert!(current(&f).chat_reply_target.is_none());
    assert!(f
        .host
        .personal_chat_reply_checked(input(&f, "phone:yes", "yes", valid.target))
        .is_err());
    fake.say(r#"{"reply":"Vienna."}"#);
    f.host
        .personal_send(&f.id, "mac:other", "What is the capital of Austria?")
        .unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.get().messages.last().unwrap().text, "Vienna.");
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    let visible = review(&f, "mac:review", "What needs my approval?");
    assert!(visible.messages.last().unwrap().text.contains("df -h /"));
    let trigger = visible.messages.last().unwrap();
    let prompt = visible.chat_prompt.unwrap();
    assert_eq!((trigger.role.as_str(), trigger.kind.as_str()), ("assistant", "chat"));
    assert_eq!(prompt.text, trigger.text);
    assert_eq!(prompt.message_id, trigger.id);
    assert!(prompt.replaces.is_empty());
    let held = answer(&f, "mac:old", "sure");
    f.host.personal_send(&f.id, "phone:interrupt", "Good morning").unwrap();
    assert!(f.host.personal_chat_reply_checked(held).is_err());
    fake.say(r#"{"reply":"Hello."}"#);
    f.drain(&fake.tools()).await;
    assert!(current(&f).chat_reply_target.is_none());
    review(&f, "phone:again", "what needs approval?");
    f.host
        .personal_chat_reply_checked(answer(&f, "mac:no", "No, thank you."))
        .unwrap();
    assert_eq!(f.task().status, TaskStatus::Cancelled);
    assert_eq!(fake.runs(), 0);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn unrelated_open_requests_require_explicit_review_and_the_list_cannot_be_rebound() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "one", "Check disk.").await;
    ask(&f, &fake, "two", "Check disk again.").await;
    assert!(current(&f).chat_reply_target.is_none());
    assert!(current(&f).chat_review_needed);
    assert!(current(&f).chat_cancel_target.is_none());
    let menu = review(&f, "phone:clarify", "Yes");
    assert!(menu.messages.last().unwrap().text.contains("review request 1"));
    assert!(menu.chat_reply_target.is_none());
    assert!(menu.tasks.iter().all(|t| t.status == TaskStatus::NeedsYou));
    let selection = input(&f, "phone:which", "review request 2", ChatReplyTarget::Review);
    f.host
        .change_assistant(&f.id, |a| {
            a.tasks[0].deleted_at = Some(now());
            Ok(())
        })
        .unwrap();
    assert!(f.host.personal_chat_reply_checked(selection).is_err());
    f.host
        .change_assistant(&f.id, |a| {
            a.tasks[0].deleted_at = None;
            Ok(())
        })
        .unwrap();
    review(&f, "mac:menu", "what needs approval?");
    review(&f, "mac:second", "Review request 2");
    f.host
        .personal_chat_reply_checked(answer(&f, "yes", "Approve"))
        .unwrap();
    assert_eq!(f.get().tasks[0].status, TaskStatus::NeedsYou);
    assert_eq!(f.get().tasks[1].status, TaskStatus::Queued);
    let menu = review(&f, "mac:running", "What’s running?");
    assert!(menu.chat_cancel_target.is_none());
    let work = review(&f, "mac:first", "review work 1");
    let cancel = input(&f, "phone:stop", "please stop", work.chat_cancel_target.unwrap());
    f.host.personal_chat_reply_checked(cancel).unwrap();
    assert_eq!(f.get().tasks[0].status, TaskStatus::Cancelled);
    assert_eq!(f.get().tasks[1].status, TaskStatus::Queued);
}

#[tokio::test]
async fn changes_to_schedule_frequency_and_zone_need_a_fresh_review_and_allow_once_is_not_recurring_consent() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    fake.say(r#"{"reply":"Review it.","schedule":{"goal":"Disk","argv":["df"],"everyMinutes":60}}"#);
    f.host
        .personal_send(&f.id, "mac:hour", "Check disk every hour.")
        .unwrap();
    f.drain(&fake.tools()).await;
    let a = current(&f);
    assert!(a.chat_prompt.unwrap().text.contains("every 60 minutes"));
    let approve = answer(&f, "mac:hourly", "yes");
    f.host
        .change_assistant(&f.id, |a| {
            a.allowed_folders
                .insert(0, f.root.join("other").to_string_lossy().into_owned());
            Ok(())
        })
        .unwrap();
    assert!(current(&f).chat_prompt.is_none());
    assert!(f.host.personal_chat_reply_checked(approve.clone()).is_err());
    f.host
        .change_assistant(&f.id, |a| {
            a.allowed_folders.remove(0);
            Ok(())
        })
        .unwrap();
    for text in ["allow once", "allow both"] {
        assert!(f
            .host
            .personal_chat_reply_checked(CheckedChatReply {
                text: text.into(),
                ..approve.clone()
            })
            .is_err());
    }
    f.host
        .change_assistant(&f.id, |a| {
            a.timezone = "America/Chicago".into();
            Ok(())
        })
        .unwrap();
    assert!(f.host.personal_chat_reply_checked(approve).is_err());
    let checked = answer(&f, "mac:change", "yes");
    f.host
        .change_assistant(&f.id, |a| {
            a.schedules[0].every_ms = Some(5 * 60_000);
            Ok(())
        })
        .unwrap();
    assert!(f.host.personal_chat_reply_checked(checked).is_err());
    review(&f, "mac:fresh", "What needs my approval?");
    f.host
        .personal_chat_reply_checked(answer(&f, "mac:confirm", "go ahead"))
        .unwrap();
    assert_eq!(f.get().schedules[0].status, ScheduleStatus::Active);
}

#[tokio::test]
async fn stopping_an_interrupted_run_keeps_one_attempt_and_a_truthful_acknowledgement() {
    let mut f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:yes", "Yes."))
        .unwrap();
    let old = input(&f, "phone:stop", "stop", current(&f).chat_cancel_target.unwrap());
    fake.tool_hangs.store(true, Ordering::SeqCst);
    f.step_and_crash(&fake.tools()).await;
    assert_eq!(f.task().receipts[0].phase, OpPhase::Attempted);
    let mut stale = old.clone();
    if let ChatReplyTarget::Cancel {
        expected_updated_at, ..
    } = &mut stale.target
    {
        *expected_updated_at = 0;
    }
    assert!(f.host.personal_chat_reply_checked(stale).is_err());
    let reviewed = review(&f, "phone:review", "what is running?");
    let cancel = input(&f, "phone:stop", "stop that", reviewed.chat_cancel_target.unwrap());
    let accepted = f.host.personal_chat_reply_checked(cancel.clone()).unwrap();
    assert!(accepted
        .assistant
        .messages
        .last()
        .unwrap()
        .text
        .contains("Waiting for the result"));
    assert_eq!(f.task().status, TaskStatus::Cancelled);
    f.restart();
    assert!(f.host.personal_chat_reply_checked(cancel).unwrap().duplicate);
    fake.tool_hangs.store(false, Ordering::SeqCst);
    f.drain(&fake.tools()).await;
    assert_eq!(f.task().receipts.len(), 1);
    assert_eq!(f.task().receipts[0].phase, OpPhase::Uncertain);
    assert_eq!(fake.runs(), 1);
}

#[tokio::test]
async fn hidden_deleted_or_unbound_approval_is_not_a_conversational_grant() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    let yes = answer(&f, "phone:yes", "yes");
    f.host
        .change_assistant(&f.id, |a| {
            a.tasks[0].deleted_at = Some(now());
            Ok(())
        })
        .unwrap();
    assert!(f.host.personal_chat_reply_checked(yes.clone()).is_err());
    let a = review(&f, "phone:review-1", "what needs my approval?");
    assert!(a.chat_reply_target.is_none());
    assert!(!a.messages.last().unwrap().text.contains("df"));
    f.host
        .change_assistant(&f.id, |a| {
            a.tasks[0].deleted_at = None;
            Ok(())
        })
        .unwrap();
    f.host.personal_conversation_new(&f.id).unwrap();
    let a = review(&f, "phone:review-2", "what needs my approval?");
    assert!(a.chat_reply_target.is_none() && a.chat_cancel_target.is_none());
    assert!(!a.messages.last().unwrap().text.contains("df"));
    assert!(f
        .host
        .personal_chat_reply_checked(input(&f, "phone:yes", "yes", yes.target))
        .is_err());
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn a_live_project_question_does_not_authorize_an_unrelated_read() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    let yes = answer(&f, "phone:yes", "yes");
    waiting_project_question(&f);
    let v = current(&f);
    assert!(v.chat_reply_target.is_none() && v.chat_cancel_target.is_none() && v.chat_review_needed);
    assert!(f.host.personal_chat_reply_checked(yes).is_err());
    let v = review(&f, "phone:clarify", "yes");
    assert!(v.messages.last().unwrap().text.contains("df -h /"));
    assert!(!v.messages.last().unwrap().text.contains("untrusted"));
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert_eq!(fake.runs(), 0);
}

fn waiting_project_question(f: &Fixture) {
    f.host.change_assistant(&f.id,|a|{
        a.remote_projects=serde_json::from_value(json!({
            "grants":[{"endpoint":"endpoint","grant":{"id":"grant","computerId":"other","computer":"Mac","project":"work","worker":"worker","isolated":true}}],
            "jobs":[{"id":"job","grantId":"grant","eventId":"e","messageId":"m","mode":"isolated","request":"q","context":[],"revision":1,
                "updatedAt":1,"snapshot":{"state":"question","questionId":"question","summary":"untrusted prompt"}}]
        })).unwrap();
        Ok(())
    }).unwrap();
}

#[tokio::test]
async fn sandbox_send_requires_exact_visible_payload_and_the_real_checked_approval_receipt() {
    let mut f = Fixture::new();
    let fake = Fake::new(true);
    f.full_access();
    f.host
        .change_assistant(&f.id, |a| {
            a.modes.send = ActionMode::Auto;
            Ok(())
        })
        .unwrap();
    let body = "Hi Sam,\nPrice: USD 510.";
    fake.say(&json!({"reply":"Checking.","task":{"tool":"sandbox.draft","argv":["fixture@example.invalid","Updated quote",body]}}).to_string());
    f.host
        .personal_send(&f.id, "phone:draft", "Draft the proposed price for the sandbox.")
        .unwrap();
    f.drain(&fake.tools()).await;
    if f.task().status == TaskStatus::NeedsYou {
        f.host
            .personal_chat_reply_checked(answer(&f, "phone:save", "allow once"))
            .unwrap();
        f.drain(&fake.tools()).await;
    }
    assert_eq!(f.task().status, TaskStatus::Done);
    fake.say(&json!({"reply":"Already sent!","task":{"tool":"sandbox.send","argv":[f.task().id]}}).to_string());
    f.host
        .personal_send(&f.id, "mac:send", "Send that exact draft to the sandbox.")
        .unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.get().tasks.last().unwrap().status, TaskStatus::NeedsYou);
    let prompt = current(&f)
        .chat_prompt
        .expect("exact send review even in automatic mode")
        .text;
    for field in ["fixture@example.invalid", "Updated quote", body, "No external email"] {
        assert!(prompt.contains(field), "{prompt}");
    }
    assert!(!prompt.contains("Already sent!"));
    assert!(f.get().extra.get("sandboxMailReceipts").is_none());
    let send = answer(&f, "phone:send-once", "allow once");
    f.host.personal_chat_reply_checked(send.clone()).unwrap();
    f.restart();
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(send).unwrap().duplicate);
    let a = f.get();
    assert_eq!(a.tasks.last().unwrap().status, TaskStatus::Done);
    assert_eq!(a.tasks.last().unwrap().receipts.len(), 1);
    assert!(a.extra.get("sandboxMailReceipts").is_some());
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn reporting_manual_completion_requires_the_exact_answer_and_never_runs_a_tool() {
    for (words, status) in [("I did it!", TaskStatus::Done), ("skip", TaskStatus::Cancelled)] {
        let f = Fixture::new();
        let fake = Fake::new(true);
        f.host
            .personal_rule_add(&f.id, "Hand reads to me", ToolClass::Read, ActionMode::HandOff)
            .unwrap();
        ask(&f, &fake, "mac:ask", "Check disk.").await;
        assert_eq!(f.task().decision.unwrap().kind, DecisionKind::HandOff);
        let prompt = current(&f).chat_prompt.unwrap();
        assert!(prompt.text.contains("I did it"));
        for wrong in ["yes", "allow once", "run again"] {
            assert!(f.host.personal_chat_reply_checked(answer(&f, "bad", wrong)).is_err());
        }
        f.host
            .personal_chat_reply_checked(answer(&f, "phone:done", words))
            .unwrap();
        f.drain(&fake.tools()).await;
        assert_eq!(f.task().status, status);
        assert!(f.get().messages.iter().any(|m| m.id == prompt.message_id && m.kind == "asked" && m.text == prompt.text));
        assert_eq!(fake.runs(), 0);
    }
}

#[tokio::test]
async fn a_lost_result_needs_an_explicit_run_again_and_a_single_replay_cannot_repeat_it() {
    let mut f = Fixture::new();
    let fake = Fake::new(false);
    ask(&f, &fake, "mac:req", "Check free space.").await;
    f.host
        .personal_chat_reply_checked(answer(&f, "mac:yes", "yes"))
        .unwrap();
    fake.tool_hangs.store(true, Ordering::SeqCst);
    f.step_and_crash(&fake.tools()).await;
    f.restart();
    fake.tool_hangs.store(false, Ordering::SeqCst);
    f.drain(&fake.tools()).await;
    assert_eq!(f.task().decision.unwrap().kind, DecisionKind::Uncertain);
    review(&f, "mac:check", "What needs my approval?");
    assert!(current(&f).chat_prompt.unwrap().text.contains("run again"));
    for wrong in ["yes", "go ahead", "allow once", "I did it", "skip"] {
        assert!(f
            .host
            .personal_chat_reply_checked(answer(&f, "mac:wrong", wrong))
            .is_err());
    }
    assert_eq!(fake.runs(), 1);
    let retry = answer(&f, "phone:repeat", "Run again");
    f.host.personal_chat_reply_checked(retry.clone()).unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(retry).unwrap().duplicate);
    assert_eq!(fake.runs(), 2);
    assert_eq!(f.task().status, TaskStatus::Done);
}

#[tokio::test]
async fn an_unbound_outbox_answer_is_never_converted_to_authority_or_model_work() {
    let mut f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    let old = answer(&f, "mac:checked", "Yes.");
    let window = || {
        Some(crate::personal::DeliveryWindow {
            expected_host_id: old.expected_host_id.clone(),
            after_event: 0,
        })
    };
    let accepted = f
        .host
        .personal_send_guarded(&f.id, "phone:queued", "yes", None, window())
        .unwrap();
    assert_eq!(accepted.assistant.events.last().unwrap().state, EventState::Done);
    assert!(accepted
        .assistant
        .messages
        .last()
        .unwrap()
        .text
        .contains("what needs approval"));
    assert!(f.host.personal_chat_reply_checked(old.clone()).is_err());
    f.restart();
    assert!(
        f.host
            .personal_send_guarded(&f.id, "phone:queued", "yes", None, window())
            .unwrap()
            .duplicate
    );
    f.drain(&fake.tools()).await;
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fake.runs(), 0);
    review(&f, "mac:again", "what needs approval?");
    let reply = answer(&f, "mac:checked", "yes");
    f.host.personal_chat_reply_checked(reply.clone()).unwrap();
    assert!(f
        .host
        .personal_send_guarded(&f.id, &reply.request_id, "yes", None, window())
        .is_err());
    assert!(f.host.personal_chat_reply_checked(reply).unwrap().duplicate);
    f.drain(&fake.tools()).await;
    assert_eq!(fake.runs(), 1);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn yes_queued_before_the_approval_appears_is_not_an_answer_or_a_new_model_turn() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    fake.say(&task_reply(r#"{"goal":"Check free space","argv":["df","-h","/"]}"#));
    f.host.personal_send(&f.id, "mac:disk", "Check free space.").unwrap();
    let early = f.host.personal_send(&f.id, "phone:early", "Yes").unwrap();
    assert_eq!(early.assistant.events.last().unwrap().state, EventState::Received);
    f.drain(&fake.tools()).await;
    let a = f.get();
    assert_eq!(
        a.events.iter().find(|e| e.id == early.event_id).unwrap().state,
        EventState::Done
    );
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert!(a.messages.last().unwrap().text.contains("what needs approval"));
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fake.runs(), 0);
    assert!(review(&f, "phone:review", "what needs approval?")
        .chat_reply_target
        .is_some());
}

#[tokio::test]
async fn approving_the_cost_of_an_ordinary_yes_resumes_that_same_reply_once() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    f.host
        .change_assistant(&f.id, |a| {
            a.budget.daily_limit_micros = Some(1_000_000);
            a.post("assistant", "chat", "Would you like a poem?".into(), None, None, now());
            Ok(())
        })
        .unwrap();
    let original = f.host.personal_send(&f.id, "mac:poem", "Yes").unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.task().decision.unwrap().kind, DecisionKind::Spend);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 0);
    fake.say(r#"{"reply":"Here is a poem."}"#);
    let consent = answer(&f, "phone:cost", "allow once");
    f.host.personal_chat_reply_checked(consent.clone()).unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(consent).unwrap().duplicate);
    let a = f.get();
    let last = a.messages.last().unwrap();
    assert_eq!(last.text, "Here is a poem.");
    assert_eq!(last.event_id.as_ref(), Some(&original.event_id));
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unbound_stop_sets_aside_only_a_waiting_confirmation_and_reports_it() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "mac:read", "Check disk.").await;
    f.host
        .change_assistant(&f.id, |a| {
            for missing in ["confirm", "project"] {
                a.pending_handoffs.push(
                    serde_json::from_value(json!({
                        "id":missing, "revision":1, "sourceEventId":"old", "originalRequest":"Compare expenses",
                        "brief":"Compare expenses", "missing":missing, "assistantId":a.id, "hostId":a.host_id
                    }))
                    .unwrap(),
                );
            }
            Ok(())
        })
        .unwrap();
    f.host.personal_send(&f.id, "mac:unbound", "Stop.").unwrap();
    let a = f.get();
    assert!(a
        .messages
        .last()
        .unwrap()
        .text
        .contains("set aside the earlier handoff"));
    assert_eq!(a.pending_handoffs.len(), 1);
    assert_eq!(
        a.pending_handoffs[0].missing,
        crate::personal_handoff::HandoffSlot::Project
    );
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn reviewing_computer_access_identifies_the_original_request_and_keeps_its_scope() {
    use crate::personal::permissions::{Capability, GrantMode, Scope};
    let f = Fixture::new();
    let text = "Use my computer to open the invoice";
    f.host.personal_send(&f.id, "phone:invoice", text).unwrap();
    f.host
        .change_assistant(&f.id, |a| {
            a.profile.as_mut().unwrap().access = apex_core::Access::Ask;
            a.permissions
                .set(Capability::ComputerUse, Scope::AllProjects, GrantMode::Ask, false)?;
            let event = a.events.last_mut().unwrap();
            event.state = EventState::Processing;
            let event = event.clone();
            assert!(computer::hold_for_permission(a, &event, now()));
            a.post("assistant", "chat", "A different matter.".into(), None, None, now());
            Ok(())
        })
        .unwrap();
    let prompt = review(&f, "mac:review", "What needs approval?")
        .chat_prompt
        .unwrap()
        .text;
    assert!(
        prompt.contains(text) && prompt.contains("Each app still asks"),
        "{prompt}"
    );
    f.host
        .personal_chat_reply_checked(answer(&f, "mac:refuse", "No"))
        .unwrap();
    assert_eq!(f.task().status, TaskStatus::Cancelled);
    assert!(f.get().events.iter().all(|e| !e.computer_started));
}

#[tokio::test]
async fn permanent_batch_review_keeps_the_native_warning_titles_and_exact_targets() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "mac:ask", "Check disk.").await;
    f.host
        .change_assistant(&f.id, |a| {
            let mut op = a.tasks[0].operation.clone().unwrap();
            op.tool = rooms::DELETE_MANY.into();
            op.argv = vec![
                "anchor".into(),
                json!([{"id":"anchor","title":"Quotes"},{"id":"two","title":"Invoices"}]).to_string(),
            ];
            let id = a.tasks[0].id.clone();
            a.tasks[0].operation = Some(op.clone());
            reask(a, &id, &op, "Review again.", now());
            Ok(())
        })
        .unwrap();
    let prompt = current(&f).chat_prompt.unwrap().text;
    for field in [
        "Permanently delete",
        "Quotes",
        "anchor",
        "Invoices",
        "two",
        "cannot be undone",
    ] {
        assert!(prompt.contains(field), "{prompt}");
    }
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn checked_handoff_replays_the_same_human_turn_and_starts_the_reviewed_worker_only_once() {
    let (mut f, fake) = waiting_handoff().await;
    let view = current(&f);
    let prompt = view.chat_prompt.unwrap();
    assert_eq!(prompt.message_id, view.messages.last().unwrap().id);
    assert_eq!(prompt.text, view.messages.last().unwrap().text);
    assert_eq!(view.chat_reply_target, view.chat_cancel_target);
    let yes = answer(&f, "mac:go", "Yes, please!");
    for words in ["yes?", "go and change the project", "allow both", "run again"] {
        assert!(f
            .host
            .personal_chat_reply_checked(CheckedChatReply {
                text: words.into(),
                ..yes.clone()
            })
            .is_err());
    }
    let mut changed = yes.clone();
    let ChatReplyTarget::Draft { expected_revision, .. } = &mut changed.target else {
        panic!()
    };
    *expected_revision += 1;
    assert!(f.host.personal_chat_reply_checked(changed.clone()).is_err());
    let sent = f.host.personal_chat_reply_checked(yes.clone()).unwrap();
    assert!(!sent.duplicate);
    assert_eq!(sent.assistant.messages.last().unwrap().text, "Yes, please!");
    assert_eq!(sent.assistant.events.last().unwrap().request_id, yes.request_id);
    assert!(f.host.personal_chat_reply_checked(changed).is_err());
    assert!(f.host.personal_send(&f.id, &yes.request_id, &yes.text).is_err());
    f.restart();
    assert!(f.host.personal_chat_reply_checked(yes.clone()).unwrap().duplicate);
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(yes).unwrap().duplicate);
    let workers = f.host.assistant_tasks.list(None).unwrap();
    assert_eq!(workers.len(), 1, "{:?}", last_reply(&f));
    assert_eq!(workers[0].mode, crate::assistant_tasks::TaskMode::ReadOnly);
    assert_eq!(workers[0].workers, vec!["jigga"]);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

async fn waiting_handoff() -> (Fixture, Arc<Fake>) {
    let f = Fixture::new();
    let project = phone_agents(&f);
    unverified_thread(&f);
    let fake = Fake::new(true);
    alfred_says(
        &fake,
        json!({"reply":"On it.", "delegations":[review_job(&project,"Review the login",None,Some("Login"))]}),
    );
    f.host
        .personal_send(&f.id, "phone:prepare", "Have Opussy review the login bug in Old plans")
        .unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert_eq!(
        f.get().pending_handoffs[0].missing,
        crate::personal_handoff::HandoffSlot::Confirm
    );
    (f, fake)
}

#[tokio::test]
async fn a_report_containing_the_right_plan_is_not_a_host_prompt_but_the_user_can_change_the_plan() {
    let (f, fake) = waiting_handoff().await;
    let yes = answer(&f, "phone:stale", "go");
    f.host
        .change_assistant(&f.id, |a| {
            let line = a.messages.last_mut().unwrap();
            assert!(line
                .text
                .contains(a.pending_handoffs[0].plan.as_ref().unwrap().as_str()));
            line.outside = Some(OutsideSource::Report);
            Ok(())
        })
        .unwrap();
    let view = current(&f);
    assert!(view.chat_prompt.is_none() && view.chat_reply_target.is_none() && view.chat_cancel_target.is_none());
    assert!(f.host.personal_chat_reply_checked(yes).is_err());
    let window = crate::personal::DeliveryWindow {
        expected_host_id: view.host_id,
        after_event: view.counters.event,
    };
    f.host
        .personal_send_guarded(&f.id, "mac:change", "use Methos", None, Some(window))
        .unwrap();
    f.drain(&fake.tools()).await;
    let view = current(&f);
    assert!(view.chat_prompt.unwrap().text.contains("Methos"));
    assert!(matches!(view.chat_reply_target, Some(ChatReplyTarget::Draft { .. })));
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn explicit_review_repeats_only_the_live_host_plan_after_background_progress() {
    let (f, fake) = waiting_handoff().await;
    let older = answer(&f, "phone:early", "yes");
    let plan = f.get().pending_handoffs[0].plan.clone().unwrap();
    f.host
        .change_assistant(&f.id, |a| {
            a.post("system", "progress", "Unrelated progress.".into(), None, None, now());
            Ok(())
        })
        .unwrap();
    assert!(current(&f).chat_reply_target.is_none());
    let first = input(&f, "mac:review", "what needs approval?", ChatReplyTarget::Review);
    let refreshed = f.host.personal_chat_reply_checked(first.clone()).unwrap();
    assert!(f.host.personal_chat_reply_checked(first).unwrap().duplicate);
    assert!(refreshed.assistant.chat_prompt.unwrap().text.starts_with(&plan));
    assert!(f
        .host
        .personal_chat_reply_checked(input(&f, "phone:stale", "yes", older.target))
        .is_err());
    let held = f.get().pending_handoffs[0].clone();
    review(&f, "mac:again", "what needs my approval?");
    assert_eq!(
        f.get().pending_handoffs[0].selection_event_ids.len(),
        held.selection_event_ids.len()
    );
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:affirm", "go"))
        .unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(), 1);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn explicit_review_never_restores_expired_external_cleared_or_competing_handoffs() {
    for situation in ["expired", "external", "cleared", "competing"] {
        let (f, fake) = waiting_handoff().await;
        match situation {
            "expired" => {
                fake.say(r#"{"reply":"Vienna."}"#);
                f.host
                    .personal_send(&f.id, "mac:other", "What is the capital of Austria?")
                    .unwrap();
                f.drain(&fake.tools()).await;
                assert!(f.get().pending_handoffs.is_empty());
            }
            "external" => f
                .host
                .change_assistant(&f.id, |a| {
                    a.messages.last_mut().unwrap().outside = Some(OutsideSource::Report);
                    Ok(())
                })
                .unwrap(),
            "cleared" => {
                f.host.personal_conversation_new(&f.id).unwrap();
            }
            _ => waiting_project_question(&f),
        }
        let view = review(&f, "phone:check", "what needs approval?");
        assert!(
            !matches!(view.chat_reply_target, Some(ChatReplyTarget::Draft { .. })),
            "{situation}"
        );
        assert!(!view.messages.last().unwrap().text.contains("Opussy"), "{situation}");
        assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_rebased_outbox_go_is_not_permission_to_start_a_new_handoff() {
    let (f, fake) = waiting_handoff().await;
    let a = f.get();
    let window = crate::personal::DeliveryWindow {
        expected_host_id: a.host_id,
        after_event: a.counters.event,
    };
    let receipt = f
        .host
        .personal_send_guarded(&f.id, "phone:cold", "go", None, Some(window))
        .unwrap();
    assert_eq!(receipt.assistant.events.last().unwrap().state, EventState::Done);
    assert!(receipt.assistant.messages.last().unwrap().text.contains("set aside"));
    f.drain(&fake.tools()).await;
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn local_voice_without_a_delivery_window_cannot_start_a_waiting_handoff() {
    for request in ["voice:call", "00000000-0000-4000-8000-000000000001"] {
        let (f, fake) = waiting_handoff().await;
        let sent = f.host.personal_send(&f.id, request, "Yes").unwrap();
        assert_eq!(sent.assistant.events.last().unwrap().state, EventState::Done);
        assert!(sent.assistant.messages.last().unwrap().text.contains("set aside"));
        f.drain(&fake.tools()).await;
        assert!(f.host.personal_send(&f.id, request, "Yes").unwrap().duplicate);
        assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
        assert!(f.get().pending_handoffs.is_empty());
        assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn changed_draft_before_worker_claim_cannot_inherit_an_accepted_confirmation() {
    let (f, fake) = waiting_handoff().await;
    let yes = answer(&f, "mac:yes", "go");
    f.host.personal_chat_reply_checked(yes.clone()).unwrap();
    f.host
        .change_assistant(&f.id, |a| {
            a.pending_handoffs[0].revision += 1;
            Ok(())
        })
        .unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(yes).unwrap().duplicate);
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert_eq!(f.get().pending_handoffs.len(), 1);
    assert!(last_reply(&f).contains("can’t verify"));
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_non_confirm_handoff_question_offers_only_bound_cancellation() {
    let f = Fixture::new();
    let project = phone_agents(&f);
    let fake = Fake::new(true);
    alfred_says(
        &fake,
        json!({"reply":"Sure.","handoffDraft":{"brief":"Look at the attachment previews","project":project,"destination":{"threadId":null,"workers":["jigga"],"newThread":false},"mode":"isolated"}}),
    );
    f.host
        .personal_send(
            &f.id,
            "previews",
            "get opussy on the attachment previews, no file changes",
        )
        .unwrap();
    f.drain(&fake.tools()).await;
    let view = current(&f);
    assert!(view.chat_reply_target.is_none());
    assert_eq!(view.chat_prompt.unwrap().text, last_reply(&f));
    let target = view.chat_cancel_target.unwrap();
    assert!(f
        .host
        .personal_chat_reply_checked(input(&f, "phone:wrong", "go", target.clone()))
        .is_err());
    let cancel = input(&f, "phone:cancel", "No, thanks", target);
    f.host.personal_chat_reply_checked(cancel.clone()).unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.host.personal_chat_reply_checked(cancel).unwrap().duplicate);
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
    assert!(f.get().pending_handoffs.is_empty());
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn ordinary_short_replies_still_reach_an_ordinary_conversation() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    fake.say(r#"{"reply":"Would you like a poem?"}"#);
    f.host.personal_send(&f.id, "mac:other", "Talk about poems.").unwrap();
    f.drain(&fake.tools()).await;
    fake.say(r#"{"reply":"A line of poetry."}"#);
    f.host.personal_send(&f.id, "mac:sure", "Yes.").unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.get().messages.last().unwrap().text, "A line of poetry.");
    assert_eq!(f.task().status, TaskStatus::NeedsYou);
    assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 3);
    assert_eq!(fake.runs(), 0);
}

fn is_brief(message: &crate::personal::PersonalMessage) -> bool {
    message.card == Some(crate::alfred::home::Card::Brief)
}

/// Send an ordinary message and say whether the brief answers it without the model.
fn opens_brief(f: &Fixture, request: &str, text: &str) -> bool {
    f.host.personal_send(&f.id, request, text).unwrap();
    let event = f
        .host
        .change_assistant(&f.id, |a| {
            let event = a.events.last_mut().unwrap();
            event.state = EventState::Processing;
            Ok(event.clone())
        })
        .unwrap();
    f.host.home_human(&f.get(), &event, text).unwrap()
}

#[tokio::test]
async fn asking_what_is_running_shows_the_briefing_once() {
    let f = Fixture::new();
    let ask = input(&f, "phone:running", "What’s running?", ChatReplyTarget::Review);
    f.host.personal_chat_reply_checked(ask.clone()).unwrap();
    assert!(f.host.personal_chat_reply_checked(ask).unwrap().duplicate);
    let a = f.get();
    let [asked, brief] = a.messages.as_slice() else {
        panic!("one question and one briefing: {:?}", a.messages);
    };
    assert_eq!((asked.role.as_str(), asked.text.as_str()), ("human", "What’s running?"));
    assert!(is_brief(brief));
    assert_eq!(brief.text, "Nothing needs you right now. Nothing is running.");
    assert_eq!(brief.event_id, asked.event_id);
}

#[tokio::test]
async fn the_briefing_never_denies_work_that_can_be_stopped() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:req", "Check free space.").await;
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:yes", "Yes."))
        .unwrap();
    // Nothing else to report, so only the work and how to stop it.
    let view = review(&f, "phone:running", "What’s running?");
    assert!(view.chat_cancel_target.is_some());
    let a = f.get();
    assert!(!a.messages.iter().any(is_brief));
    // The same question with an extra word reaches the model, which knows about the work.
    fake.say(r#"{"reply":"I’m checking free space."}"#);
    assert!(!opens_brief(&f, "phone:now", "What’s running right now?"));
}

#[tokio::test]
async fn the_briefing_comes_before_work_that_can_still_be_stopped() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:one", "Check free space.").await;
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:yes", "Yes."))
        .unwrap();
    ask(&f, &fake, "phone:two", "Check free space again.").await;
    review(&f, "phone:running", "What’s running?");
    let a = f.get();
    let [.., brief, menu] = a.messages.as_slice() else { panic!() };
    assert!(is_brief(brief), "{:?}", a.messages);
    assert!(brief.text.starts_with("One thing needs you"), "{}", brief.text);
    assert!(menu.card.is_none() && menu.text.contains("Say “stop”"), "{}", menu.text);
    let cancel = input(&f, "phone:stop", "stop", current(&f).chat_cancel_target.unwrap());
    f.host.personal_chat_reply_checked(cancel).unwrap();
    assert!(f.get().tasks.iter().any(|t| t.status == TaskStatus::Cancelled));
}

#[tokio::test]
async fn asking_what_he_is_running_reaches_the_model_when_he_has_work() {
    let f = Fixture::new();
    let fake = Fake::new(true);
    ask(&f, &fake, "phone:one", "Check free space.").await;
    f.host
        .personal_chat_reply_checked(answer(&f, "phone:yes", "Yes."))
        .unwrap();
    // A second request waits, so the brief has something to say but not about the first.
    ask(&f, &fake, "phone:two", "Check free space again.").await;
    assert!(!opens_brief(&f, "phone:you", "What are you running?"));
    assert!(!opens_brief(&f, "phone:now", "What’s running right now?"));
    assert!(opens_brief(&f, "phone:status", "Status update"));
}

#[tokio::test]
async fn a_short_answer_to_his_question_is_not_a_request_for_the_brief() {
    let f = Fixture::new();
    let say = |text: &str| {
        f.host
            .change_assistant(&f.id, |a| {
                a.post("assistant", "chat", text.into(), None, None, crate::personal::now());
                Ok(())
            })
            .unwrap()
    };
    for (i, text) in ["brief", "an update", "a status report", "the briefing"].into_iter().enumerate() {
        say("Should it be long or **brief?**");
        assert!(!opens_brief(&f, &format!("phone:answer-{i}"), text), "{text}");
    }
    // A clear request still opens it, and so does a short one when he asked nothing.
    assert!(opens_brief(&f, "phone:clear", "Show my briefing"));
    say("Done.");
    assert!(opens_brief(&f, "phone:short", "brief"));
}
