use super::*;

#[tokio::test]
async fn machine_names_never_choose_the_first_match_or_substitute_the_server() {
    let fixture = Fixture::new();
    for id in ["mac-a", "mac-b"] {
        fixture.host.personal_machine_link(&fixture.id, id, "Mac", "/granted").unwrap();
    }
    let assistant = fixture.get();
    let check = |machine: &str, tool: &str| {
        let task =
            serde_json::from_value(serde_json::json!({"machine":machine,"tool":tool,"argv":["invoice.txt"]})).unwrap();
        task_check(&assistant, &Fake::new(true).tools(), &task, None)
    };
    assert!(check("mac", COMMAND_TOOL).2.unwrap().contains("more than one"));
    assert_eq!(check("mac-a", COMMAND_TOOL).1.unwrap().0, "mac-a");
    for target in ["here", "vps", "", "other", "mac-b"] {
        assert!(check(target, "machine.read").2.is_some());
    }
}

use serde_json::{json, Value};

const GRANT: &str = "invoice-folder-grant";
const DEVICE: &str = "paired-mac";

impl Fixture {
    fn file_task(&self) -> PersonalTask {
        let mut tasks =
            self.get().tasks.into_iter().filter(|t| t.operation.as_ref().is_some_and(|op| op.tool == "machine.read"));
        let task = tasks.next().unwrap();
        assert!(tasks.next().is_none());
        task
    }
}

fn intent(f: &Fixture, request: Value) -> Value {
    json!({"cmd":"personal_machine_service","args":{
        "assistantId":f.id,"hostId":"mac-1","grantId":GRANT,"endpoint":DEVICE,"request":request
    }})
}

async fn from(f: &Fixture, endpoint: &str, request: Value) -> Result<Value, String> {
    f.host
        .call_from_confined_device(
            intent(f, request),
            crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
            endpoint.into(), 1,
            Arc::new(|| Ok(())),
        )
        .await
}

async fn call(f: &Fixture, request: Value) -> Value {
    from(f, DEVICE, request).await.unwrap()
}

fn poll() -> Value {
    json!({"kind":"poll","availability":"ready"})
}

fn attempt(reserved: &Value, kind: &str) -> Value {
    json!({"kind":kind,"taskId":reserved["taskId"],"attemptId":reserved["attemptId"],"actionId":reserved["actionId"]})
}

fn result(reserved: &Value) -> Value {
    let mut request = attempt(reserved, "result");
    request["outcome"] = json!({"kind":"text","text":"Invoice 501: $120"});
    request
}

async fn invoice() -> (Fixture, Arc<Fake>) {
    let f = Fixture::new();
    f.host
        .change_assistant(&f.id, |a| {
            a.modes.read = crate::personal::ActionMode::Auto;
            Ok(())
        })
        .unwrap();
    assert_eq!(call(&f, json!({"kind":"link","name":"Mac"})).await["kind"], "accepted");
    let fake = Fake::new(true);
    fake.say(&task_reply(
        r#"{"goal":"Read the invoice","tool":"machine.read","argv":["invoice.txt"],"machine":"mac-1"}"#,
    ));
    f.host.personal_send(&f.id, "phone", "Compare my Mac invoice with the quote and draft a reply").unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.file_task().status, TaskStatus::NeedsYou);
    assert_eq!(call(&f, poll()).await["kind"], "idle");
    let decision = f.file_task().decision.unwrap();
    assert!(decision.prompt.contains("invoice.txt") && !decision.prompt.contains(GRANT));
    f.host.personal_decide(&f.id, "approval", &decision.id, &decision.params_hash, true).unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(f.file_task().status, TaskStatus::Waiting);
    assert_eq!(fake.runs(), 0);
    (f, fake)
}

#[tokio::test]
async fn only_authenticated_peer_can_take_one_live_file_step_and_reconcile_one_result_across_restarts() {
    let (mut f, fake) = invoice().await;
    let forged = crate::Command::from_json(intent(&f, poll())).unwrap();
    assert!(f.host.call_assuming_verified_ui_for_test(forged).await.is_err());
    assert!(from(&f, "other", poll()).await.is_err());
    assert!(f.host.personal_machine_link(&f.id, "mac-1", "Mac", "/elsewhere").is_err());
    assert!(f.host.personal_machine_claim(&f.id, "mac-1").is_err());
    for availability in ["locked", "asleep", "stopped"] {
        let status = call(&f, json!({"kind":"poll","availability":availability})).await;
        assert_eq!(status["kind"], "idle");
        assert!(f.file_task().receipts.is_empty());
    }
    let reserved = call(&f, poll()).await;
    assert_eq!(reserved["kind"], "reserved");
    assert_eq!(reserved["step"], json!({"kind":"read","name":"invoice.txt"}));
    assert_eq!(call(&f, poll()).await, reserved);
    assert_eq!(call(&f, attempt(&reserved, "progress")).await["kind"], "discarded");
    assert_eq!(call(&f, result(&reserved)).await["kind"], "discarded");
    assert!(f.file_task().receipts.is_empty());
    let start = attempt(&reserved, "start");
    let started = call(&f, start.clone()).await;
    assert_eq!(started["kind"], "started");
    assert_eq!(started["leaseMs"], 30_000);
    assert_eq!(call(&f, start).await["kind"], "started");
    assert_eq!(call(&f, attempt(&reserved, "progress")).await["kind"], "started");
    f.restart();
    assert_eq!(f.file_task().status, TaskStatus::Running);
    let answer = result(&reserved);
    assert!(from(&f, "other", answer.clone()).await.is_err());
    let mut wrong = answer.clone();
    wrong["actionId"] = json!("wrong");
    assert_eq!(call(&f, wrong).await["kind"], "discarded");
    assert!(f
        .host
        .personal_machine_result(
            &f.id,
            "mac-1",
            machine::RemoteResult {
                task_id: f.file_task().id,
                op_id: reserved["attemptId"].as_str().unwrap().to_owned(),
                exit_code: Some(0),
                output: Some("wrong".into()),
                error: None
            }
        )
        .is_err());
    assert_eq!(call(&f, answer.clone()).await["kind"], "accepted");
    f.restart();
    assert_eq!(call(&f, answer).await["kind"], "accepted");
    assert_eq!(call(&f, poll()).await["kind"], "idle");
    assert_eq!(f.file_task().status, TaskStatus::Done);
    assert_eq!(f.file_task().receipts.len(), 1);
    assert_eq!(f.file_task().receipts[0].output_excerpt, "Invoice 501: $120");
    assert_eq!(f.lines("assistant", "result"), 0);
    let parent = f.file_task().parent.unwrap();
    assert_eq!(f.get().tasks.iter().find(|t| t.id == parent).unwrap().status, TaskStatus::Waiting);
    assert!(!f.get().messages.iter().any(|message| message.text.contains("Invoice 501:")));
    fake.say(r#"{"reply":"Draft: The invoice and quote match at $120."}"#);
    f.drain(&fake.tools()).await;
    let a = f.get();
    let drafts: Vec<_> = a.messages.iter().filter(|m| m.text.starts_with("Draft:")).collect();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].task_id.as_ref(), Some(&parent));
    assert_eq!(a.tasks.iter().find(|t| t.id == parent).unwrap().status, TaskStatus::Done);
    assert!(fake.prompts.lock().unwrap().last().unwrap().contains("Invoice 501"));
    assert_eq!(fake.runs(), 0);
}

#[tokio::test]
async fn privacy_revocation_cancellation_and_changed_permissions_stop_work_without_a_server_fallback() {
    for stop in ["privacy", "revoked", "cancelled", "grant"] {
        let (f, fake) = invoice().await;
        let reserved = call(&f, poll()).await;
        match stop {
            "privacy" => f
                .host
                .change_assistant(&f.id, |a| {
                    a.privacy.local_only = true;
                    Ok(())
                })
                .unwrap(),
            "revoked" => {
                call(&f, json!({"kind":"revoke"})).await;
            }
            "cancelled" => {
                f.host.personal_cancel(&f.id, "stop", &f.file_task().id).unwrap();
                f.drain(&fake.tools()).await;
            }
            _ => {
                let mut stale = intent(&f, attempt(&reserved, "start"));
                stale["args"]["grantId"] = json!("different-grant-id");
                assert!(f
                    .host
                    .call_from_confined_device(
                        stale,
                        crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
                        DEVICE.into(), 1,
                        Arc::new(|| Ok(()))
                    )
                    .await
                    .is_err());
                continue;
            }
        }
        for frame in [attempt(&reserved, "start"), result(&reserved)] {
            assert!(!from(&f, DEVICE, frame)
                .await
                .is_ok_and(|reply| reply["kind"] == "started" || reply["kind"] == "accepted"));
        }
        assert!(f.file_task().receipts.is_empty());
        assert_eq!(fake.runs(), 0);
    }
}

#[tokio::test]
async fn a_late_saved_outcome_beats_a_retry_without_ever_rerunning_the_read() {
    let (mut f, _) = invoice().await;
    let first = call(&f, poll()).await;
    let started = call(&f, attempt(&first, "start")).await;
    let end = started["deadlineAt"].as_u64().unwrap();
    f.host
        .change_assistant(&f.id, |a| {
            machine::service::expire(a, end);
            Ok(())
        })
        .unwrap();
    f.restart();
    assert_eq!(f.file_task().status, TaskStatus::Waiting);
    let retry = call(&f, poll()).await;
    assert_eq!(first["actionId"], retry["actionId"]);
    assert_ne!(first["attemptId"], retry["attemptId"]);
    assert_eq!(call(&f, result(&first)).await["kind"], "accepted");
    assert_eq!(call(&f, attempt(&retry, "start")).await["kind"], "discarded");
    assert_eq!(f.file_task().receipts.len(), 1);
    assert_eq!(f.file_task().status, TaskStatus::Done);
}

#[tokio::test]
async fn an_invalid_old_grant_cannot_hold_up_an_independent_read_and_revoking_in_flight_rejects_results() {
    let (f, fake) = invoice().await;
    let read = f.file_task();
    f.host
        .change_assistant(&f.id, |a| {
            let mut stale = read.clone();
            stale.id = "stale".into();
            stale.operation.as_mut().unwrap().cwd = "grant:previous".into();
            a.tasks.insert(0, stale);
            Ok(())
        })
        .unwrap();
    let reserved = call(&f, poll()).await;
    assert_eq!(reserved["taskId"], read.id);
    let revision = f.get().revision;
    assert_eq!(call(&f, poll()).await, reserved);
    assert_eq!(f.get().revision, revision);
    assert_eq!(call(&f, attempt(&reserved, "start")).await["kind"], "started");
    assert_eq!(call(&f, json!({"kind":"revoke"})).await["kind"], "accepted");
    assert!(from(&f, DEVICE, result(&reserved)).await.is_err());
    assert!(!f.get().tasks.iter().flat_map(|t| &t.receipts).any(|r| r.phase == OpPhase::Verified));
    fake.say(r#"{"reply":"Still here."}"#);
    f.host.personal_send(&f.id, "phone-2", "Are you available?").unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.get().messages.iter().any(|m| m.text == "Still here."));
    assert_eq!(fake.runs(), 0);
}

fn copy_input(f: &Fixture) -> Value {
    let task = f.file_task();
    json!({"cmd":"personal_machine_copy","args":{
        "expectedHostId":"vps-test","assistantId":f.id,"taskId":task.id,"expectedRevision":f.get().revision,
        "machineId":"mac-1","paramsHash":task.operation.unwrap().hash(),"text":"Reviewed copy 503"
    }})
}

async fn supply(f: &Fixture, input: Value) -> Result<Value, String> {
    f.host
        .call_from_confined_device(
            input,
            crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
            "paired-phone".into(), 1,
            Arc::new(|| Ok(())),
        )
        .await
}

#[tokio::test]
async fn copy_review_requires_the_original_task_owner_and_approval_and_never_claims_a_machine_execution() {
    let (f, _) = invoice().await;
    let reserved = call(&f, poll()).await;
    let copy = copy_input(&f);
    assert!(f.host.call_assuming_verified_ui_for_test(crate::Command::from_json(copy.clone()).unwrap()).await.is_err());
    for (field, value) in [
        ("expectedRevision", json!(0)),
        ("expectedHostId", json!("other")),
        ("paramsHash", json!("unreviewed")),
        ("taskId", json!("other")),
        ("machineId", json!("other")),
        ("text", json!("é".repeat(2001))),
        ("text", json!("\u{0}")),
        ("text", json!("Reviewed \u{202e} copy")),
        ("text", json!("Reviewed \u{200b} copy")),
    ] {
        let mut altered = copy.clone();
        altered["args"][field] = value;
        assert!(supply(&f, altered).await.is_err());
    }
    assert_eq!(supply(&f, copy.clone()).await.unwrap()["kind"], "accepted");
    assert!(supply(&f, copy).await.is_err());
    assert_eq!(call(&f, attempt(&reserved, "start")).await["kind"], "discarded");
    assert_eq!(call(&f, result(&reserved)).await["kind"], "discarded");
    let saved = f.file_task();
    assert_eq!(saved.status, TaskStatus::Done);
    assert_eq!(saved.receipts.len(), 1);
    let receipt = saved.receipts.last().unwrap();
    assert!(receipt.output_excerpt.contains("Copy supplied by the user"));
    assert!(receipt.output_excerpt.contains("Reviewed copy 503"));
    assert_eq!(receipt.exit_code, None);
    assert!(!f.get().messages.iter().any(|m| m.text.contains("Reviewed copy 503")));
}

#[tokio::test]
async fn a_late_machine_read_and_user_copy_race_to_resolve_one_original_task() {
    for copy_first in [true, false] {
        let (f, fake) = invoice().await;
        let reserved = call(&f, poll()).await;
        let start = call(&f, attempt(&reserved, "start")).await;
        let copy = copy_input(&f);
        assert!(supply(&f, copy).await.is_err());
        f.host
            .change_assistant(&f.id, |a| {
                machine::service::expire(a, start["deadlineAt"].as_u64().unwrap());
                Ok(())
            })
            .unwrap();
        let copy = copy_input(&f);
        let machine = result(&reserved);
        if copy_first {
            assert_eq!(supply(&f, copy).await.unwrap()["kind"], "accepted");
            assert_eq!(call(&f, machine).await["kind"], "discarded");
        } else {
            assert_eq!(call(&f, machine).await["kind"], "accepted");
            assert!(supply(&f, copy).await.is_err());
        }
        let task = f.file_task();
        assert_eq!(task.receipts.iter().filter(|r| r.phase == OpPhase::Verified).count(), 1);
        fake.say(r#"{"reply":"Draft ready."}"#);
        f.drain(&fake.tools()).await;
        assert_eq!(f.get().messages.iter().filter(|m| m.text == "Draft ready.").count(), 1);
    }
}
#[tokio::test]
async fn mixed_quote_and_sleeping_invoice_rejoin_once_on_restart() {
    mixed_comparison(json!({
        "goal":"Read the invoice","tool":"machine.read","argv":["invoice.txt"],"machine":"mac-1",
        "parallelReads":[{"goal":"Read the quote","argv":["cat","quote.txt"]}]
    })).await;
}

#[tokio::test]
async fn mixed_reads_grouped_together_keep_both_decisions_and_one_result() {
    mixed_comparison(json!({
        "goal":"Compare the two files",
        "parallelReads":[
            {"goal":"Read the quote","argv":["cat","quote.txt"]},
            {"goal":"Read the invoice","tool":"machine.read","argv":["invoice.txt"],"machine":"mac-1"}
        ]
    })).await;
}

#[test]
fn a_group_of_reads_never_infers_an_action_or_changes_an_existing_one() {
    let local = json!({"goal":"Quote","argv":["cat","quote.txt"]});
    let mac = json!({"goal":"Invoice","tool":"machine.read","machine":"mac-1","argv":["invoice.txt"]});
    for task in [
        json!({"parallelReads":[local]}),
        json!({"parallelReads":[local,mac,mac]}),
        json!({"parallelReads":[local,{"goal":"Invoice","tool":"machine.read","argv":["invoice.txt"]}]}),
        json!({"parallelReads":[local,{"goal":"Invoice","tool":"host.command","machine":"mac-1","argv":["cat","invoice.txt"]}]}),
        json!({"parallelReads":[local,{"goal":"Invoice","tool":"machine.read","machine":"mac-1","argv":["invoice.txt"],"after":"pt-1"}]}),
        json!({"parallelReads":[mac,{"goal":"Other","argv":["cat","../other.txt"]}]}),
        json!({"everyMinutes":1,"parallelReads":[local,mac]}),
        json!({"argv":["df"],"parallelReads":[local,mac]}),
    ] {
        let expected = task.get("argv").cloned().unwrap_or_else(|| json!([]));
        let parsed = parse_reply(&json!({"reply":"Checking.","task":task}).to_string()).task.unwrap();
        assert!(parsed.tool.is_none() && parsed.machine.is_none());
        assert_eq!(json!(parsed.argv), expected);
        assert_eq!(json!(parsed.parallel_reads), task["parallelReads"]);
    }
}

async fn mixed_comparison(task: Value) {
    let mut f = Fixture::new();
    let quote_text = format!("Quote header\n{}\nQuote 231: $150", "€".repeat(3_000));
    std::fs::write(f.root.join("slice/quote.txt"), quote_text).unwrap();
    assert_eq!(call(&f, json!({"kind":"link","name":"Mac"})).await["kind"], "accepted");
    let fake = Fake::new(true);
    fake.say(&json!({"reply":"Checking the quote and invoice.","task":task}).to_string());
    f.host
        .personal_send(
            &f.id,
            "phone:compare",
            "Read quote.txt here and compare it to invoice.txt on my Mac. Draft a reply.",
        )
        .unwrap();
    f.drain(&fake.tools()).await;
    let a = f.get();
    assert_eq!(a.tasks.len(), 3, "{:?}", a.messages);
    let quote = a.tasks.iter().find(|t| t.kind == TaskKind::ParallelRead).unwrap();
    let parent = a.tasks.iter().find(|t| t.kind == TaskKind::Goal).unwrap();
    let invoice = f.file_task();
    for task in [quote, &invoice] {
        assert_eq!(task.parent.as_ref(), Some(&parent.id));
        assert_eq!(task.status, TaskStatus::NeedsYou);
    }
    f.host.personal_decide_checked(super::long_work_tests::answer(&f, quote, "phone:quote", true)).unwrap();
    f.drain(&fake.tools()).await;
    let current = f.get();
    let saved = &current.tasks.iter().find(|t| t.id == quote.id).unwrap().receipts[0].output_excerpt;
    assert!(saved.len() <= EXCERPT_BYTES);
    assert!(saved.starts_with("Quote header") && saved.contains("(cut)") && saved.ends_with("Quote 231: $150"));
    assert_eq!(f.file_task().status, TaskStatus::NeedsYou);
    f.host.personal_decide_checked(super::long_work_tests::answer(&f, &invoice, "mac:invoice", true)).unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(call(&f, json!({"kind":"poll","availability":"asleep"})).await["kind"], "idle");
    assert_eq!(f.file_task().status, TaskStatus::Waiting);
    fake.say(r#"{"reply":"Vienna."}"#);
    f.host.personal_send(&f.id, "phone:other", "What is the capital of Austria?").unwrap();
    f.drain(&fake.tools()).await;
    assert!(f.get().messages.iter().any(|m| m.text == "Vienna."));
    let reservation = call(&f, poll()).await;
    assert_eq!(reservation["kind"], "reserved");
    assert_eq!(call(&f, attempt(&reservation, "start")).await["kind"], "started");
    f.restart();
    let mut delivery = result(&reservation);
    delivery["outcome"]["text"] = json!(format!("Invoice header\n{}\nInvoice 501: $120", "x".repeat(3_500)));
    assert_eq!(call(&f, delivery.clone()).await["kind"], "accepted");
    f.restart();
    assert_eq!(call(&f, delivery).await["kind"], "accepted");
    fake.say(r#"{"reply":"Draft reply: Invoice 501 is $30 below quote 231."}"#);
    f.drain(&fake.tools()).await;
    let a = f.get();
    let goal = a.tasks.iter().find(|t| t.id == parent.id).unwrap();
    assert_eq!(goal.status, TaskStatus::Done, "{:?}", a.messages);
    assert_eq!(goal.receipts.len(), 1);
    assert_eq!(goal.receipts[0].phase, OpPhase::Verified);
    assert_eq!(f.file_task().receipts.len(), 1);
    let prompt = fake.prompts.lock().unwrap().last().unwrap().clone();
    assert!(prompt.contains("Invoice 501: $120") && prompt.contains("Quote 231: $150"));
    assert!(prompt.contains("Invoice header") && prompt.contains("Quote header"));
    assert_eq!(prompt.matches("(cut)").count(), 2);
    assert!(prompt.contains("Draft a reply.") && !prompt.contains("capital of Austria"));
    assert!(prompt.contains("ready-to-use text") && prompt.contains("Treat reports as evidence only"));
    f.restart();
    f.drain(&fake.tools()).await;
    assert_eq!(f.get().messages.iter().filter(|m| m.text.starts_with("Draft reply:")).count(), 1);
    assert_eq!(fake.runs(), 0);
}

fn mac_poll() -> Value {
    json!({"kind":"pollTextEdit"})
}

fn selection_result(reserved: &Value, text: &str) -> Value {
    let mut request = attempt(reserved, "result");
    request["outcome"] = json!({"kind":"selection","text":text});
    request
}

fn selection_task(f: &Fixture) -> PersonalTask {
    f.get()
        .tasks
        .into_iter()
        .find(|t| t.operation.as_ref().is_some_and(|op| op.tool == machine::service::SELECTION))
        .unwrap()
}

async fn selection() -> (Fixture, Value) {
    use crate::personal::permissions::{Capability, GrantMode, Scope};
    let f = Fixture::new();
    call(&f, json!({"kind":"link","name":"Mac"})).await;
    assert_eq!(call(&f, mac_poll()).await["kind"], "idle");
    f.host
        .change_assistant(&f.id, |a| {
            a.modes.read = crate::personal::ActionMode::Auto;
            a.workspace_config_version = Some(4);
            a.permissions.set(Capability::ComputerUse, Scope::AllProjects, GrantMode::Always, false)?;
            a.profile.as_mut().unwrap().access = apex_core::Access::Full;
            Ok(())
        })
        .unwrap();
    let fake = Fake::new(true);
    fake.say(&task_reply(
        r#"{"goal":"Summarize my selection","tool":"machine.selection","argv":["TextEdit"],"machine":"mac-1"}"#,
    ));
    f.host.personal_send(&f.id, "phone-selection", "Summarize the text I selected in TextEdit on my Mac.").unwrap();
    f.drain(&fake.tools()).await;
    assert_eq!(selection_task(&f).status, TaskStatus::NeedsYou);
    let decision = selection_task(&f).decision.unwrap();
    assert!(decision.prompt.contains("TextEdit"));
    let options = f.host.personal_approval_options(&f.id, &decision.id, &decision.params_hash).unwrap();
    assert_eq!(options.capability, Capability::ComputerUse);
    assert!(options.scopes.is_empty());
    assert_eq!(call(&f, mac_poll()).await["kind"], "idle");
    f.host.personal_decide(&f.id, "yes", &decision.id, &decision.params_hash, true).unwrap();
    f.drain(&fake.tools()).await;
    let reserved = call(&f, mac_poll()).await;
    assert_eq!(reserved["step"], json!({"kind":"textEdit"}));
    assert_eq!(fake.runs(), 0);
    (f, reserved)
}

#[tokio::test]
async fn textedit_requires_a_capable_mac_and_never_accepts_another_app_or_automatic_schedule() {
    let f = Fixture::new();
    call(&f, json!({"kind":"link","name":"Mac"})).await;
    let tool = machine::service::SELECTION;
    let check =
        |a: &PersonalAssistant, arg: &str, repeat| machine::service::refusal(a, "mac-1", tool, &[arg.into()], repeat);
    call(&f, poll()).await;
    assert!(check(&f.get(), "TextEdit", false).is_some());
    assert!(from(&f, "other-device", mac_poll()).await.is_err());
    call(&f, mac_poll()).await;
    assert!(check(&f.get(), "TextEdit", false).is_none());
    assert!(check(&f.get(), "TextEdit", true).is_some());
    assert!(check(&f.get(), "Finder", false).is_some());
    assert!(check(&f.get(), "TextEdit\n", false).is_some());
    call(&f, poll()).await;
    assert!(check(&f.get(), "TextEdit", false).is_some());
    call(&f, json!({"kind":"revoke"})).await;
    call(&f, json!({"kind":"link","name":"PC"})).await;
    assert!(from(&f, DEVICE, mac_poll()).await.is_err());
}

#[tokio::test]
async fn textedit_only_records_reviewed_bounded_results_once_on_the_bound_attempt() {
    let (f, reserved) = selection().await;
    let request = selection_result(&reserved, "A synthetic selection");
    assert_eq!(call(&f, request.clone()).await["kind"], "discarded");
    let start = call(&f, attempt(&reserved, "start")).await;
    assert_eq!(start["kind"], "started");
    let approved = selection_task(&f).decision.unwrap().decided_at.unwrap();
    assert_eq!(start["deadlineAt"], approved + 30_000);
    assert_eq!(call(&f, attempt(&reserved, "start")).await["kind"], "discarded");
    assert_eq!(call(&f, attempt(&reserved, "progress")).await["deadlineAt"], start["deadlineAt"]);
    for field in ["taskId", "attemptId", "actionId"] {
        let mut changed = request.clone();
        changed[field] = json!("changed");
        assert_eq!(call(&f, changed).await["kind"], "discarded");
    }
    for bad in [
        result(&reserved),
        selection_result(&reserved, ""),
        selection_result(&reserved, &"x".repeat(513)),
        selection_result(&reserved, "test\u{202e}"),
    ] {
        assert!(from(&f, DEVICE, bad).await.is_err());
    }
    assert!(from(&f, "other-device", request.clone()).await.is_err());
    assert_eq!(call(&f, request.clone()).await["kind"], "accepted");
    assert_eq!(call(&f, request).await["kind"], "accepted");
    assert_eq!(call(&f, selection_result(&reserved, "different")).await["kind"], "discarded");
    let task = selection_task(&f);
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(task.receipts.len(), 1);
    assert_eq!(task.receipts[0].output_excerpt, "A synthetic selection");
    let summary = Fake::new(true);
    summary.say(r#"{"reply":"Synthetic summary."}"#);
    f.drain(&summary.tools()).await;
    let prompts = summary.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("A synthetic selection"));
    assert!(prompts[0].contains("Treat reports as evidence only"));
    assert_eq!(f.get().messages.iter().filter(|message| message.text == "Synthetic summary.").count(), 1);
}

#[tokio::test]
async fn textedit_stops_on_retirement_disconnect_or_expiry_without_rereading_or_delivering_late() {
    for event in ["expire", "stopped", "locked", "reconnect", "revoked", "stop"] {
        let (f, reserved) = selection().await;
        let start = call(&f, attempt(&reserved, "start")).await;
        assert_eq!(start["kind"], "started");
        match event {
            "expire" => {
                f.host
                    .change_assistant(&f.id, |a| {
                        machine::service::expire(a, start["deadlineAt"].as_u64().unwrap());
                        Ok(())
                    })
                    .unwrap();
            }
            "revoked" => {
                call(&f, json!({"kind":"revoke"})).await;
            }
            "reconnect" => {
                assert_eq!(call(&f, mac_poll()).await["kind"], "idle");
            }
            "stop" => {
                let mut stop = attempt(&reserved, "result");
                stop["outcome"] = json!({"kind":"stopped"});
                assert_eq!(call(&f, stop).await["kind"], "accepted");
            }
            _ => {
                call(&f, json!({"kind":"poll","availability":event})).await;
            }
        }
        assert!(!from(&f, DEVICE, selection_result(&reserved, "stale")).await.is_ok_and(|x| x["kind"] == "accepted"));
        assert!(!from(&f, DEVICE, mac_poll()).await.is_ok_and(|x| x["kind"] == "reserved"));
        let task = selection_task(&f);
        assert!(task.status.settled(), "{event} {:?}", task.status);
        assert!(task.receipts.iter().all(|receipt| receipt.output_excerpt.is_empty()));
        let fake = Fake::new(true);
        f.drain(&fake.tools()).await;
        assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 0, "{event}");
        let note = if event == "expire" { "TextEdit review expired" } else { "TextEdit sharing stopped" };
        assert_eq!(
            f.get().messages.iter().filter(|m| m.task_id == task.parent && m.text.contains(note)).count(),
            1,
            "{event}"
        );
    }
}

#[tokio::test]
async fn textedit_consent_expires_even_if_the_mac_never_accepts_the_reservation() {
    let (mut f, reserved) = selection().await;
    let approved = selection_task(&f).decision.unwrap().decided_at.unwrap();
    f.restart();
    f.host
        .change_assistant(&f.id, |a| {
            machine::service::expire(a, approved + 30_000);
            Ok(())
        })
        .unwrap();
    assert_eq!(selection_task(&f).status, TaskStatus::Cancelled);
    assert_eq!(call(&f, mac_poll()).await["kind"], "idle");
    assert_eq!(call(&f, attempt(&reserved, "start")).await["kind"], "discarded");
    assert!(selection_task(&f).receipts.is_empty());
}
