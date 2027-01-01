use super::*;
use crate::personal::{PersonalAssistantView, PersonalDocument};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const LAPTOP: &str = "laptop-endpoint";
const GRANT: &str = "project-grant-100";
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    host: Arc<Host>,
    root: std::path::PathBuf,
    event: String,
    message: String,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "remote-project-{}-{}-{}",
            std::process::id(),
            now(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let host = Self::open(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("host-id"), "owner").unwrap();
        let a: PersonalAssistant = serde_json::from_value(json!({"id":"a","name":"A","style":"","hostId":"owner","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        host.store()
            .save_personal(&PersonalDocument {
                version: 1,
                assistants: vec![a],
                extra: Default::default(),
            })
            .unwrap();
        let source = host
            .personal_send("a", "phone:request", "Prepare a review in the project")
            .unwrap();
        host.change_assistant("a", |a| {
            a.events[0].state = EventState::Done;
            a.post(
                "assistant",
                "chat",
                "One suggestion".into(),
                None,
                Some(source.event_id.clone()),
                now(),
            );
            Ok(())
        })
        .unwrap();
        Self {
            host,
            root,
            event: source.event_id,
            message: source.assistant.messages[0].id.clone(),
        }
    }
    fn open(root: &std::path::Path) -> Arc<Host> {
        Host::new(
            crate::HostPaths {
                data: root.to_owned(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        )
    }
    fn intent(&self, request: Value) -> Value {
        let cmd = if matches!(
            request["kind"].as_str(),
            Some("queue" | "control" | "disconnect" | "chat")
        ) {
            "personal_project_request"
        } else {
            "personal_project_bridge"
        };
        json!({"cmd":cmd,"args":{"assistantId":"a","expectedHostId":"owner","grantId":GRANT,"request":request,"endpoint":LAPTOP}})
    }
    async fn invoke(&self, peer: &str, intent: Value) -> Result<Value, String> {
        self.host
            .call_from_confined_device(
                intent,
                crate::Caller::in_process(apex_core::GeneratedUiCapability::Unsupported),
                peer.into(), 1,
                Arc::new(|| Ok(())),
            )
            .await
    }
    async fn call(&self, request: Value) -> Result<Value, String> {
        let intent = self.intent(request);
        let peer = if intent["cmd"] == "personal_project_request" {
            "phone"
        } else {
            LAPTOP
        };
        self.invoke(peer, intent).await
    }
    async fn register(&self) {
        assert_eq!(self.call(json!({"kind":"register","computerId":"mac","computer":"Mac","project":"Design","worker":"Maya","isolated":false})).await.unwrap()["kind"],"accepted");
    }
    fn request(&self) -> Value {
        json!({"kind":"queue","eventId":self.event,"messageId":self.message,"mode":"readOnly"})
    }
    fn chat(&self, id: &str, text: &str, action: Value) -> Value {
        let a = self.saved();
        json!({"kind":"chat","requestId":id,"text":text,"expectedAfterEvent":a.counters.event,
            "expectedAfterMessage":a.counters.message,"action":action})
    }
    async fn work(&self) -> Value {
        let reply = self.call(json!({"kind":"poll"})).await.unwrap();
        assert_eq!(reply["kind"], "work");
        reply["job"].clone()
    }
    fn saved(&self) -> PersonalAssistant {
        self.host.personal_get("a").unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn report_for(j: &Value, state: Value) -> Value {
    json!({"kind":"report","jobId":j["id"],"revision":j["revision"],"snapshot":state})
}
fn question() -> Value {
    json!({"state":"question","taskId":"task","threadId":"room","runId":"run1","taskRevision":4,"questionId":"q1","summary":"Which note?"})
}

#[tokio::test]
async fn questions_without_short_choices_keep_the_addressed_reply_hint() {
    let f = Fixture::new();
    f.register().await;
    let a = f.saved();
    let grant = &a.remote_projects.grants[0].grant;
    for summary in ["Which label?", "Label\nBlue\nGreen", "Which label?\nBlue / Green\nRed", "Which label?\nBlue\n"] {
        assert!(question_intro(grant, Some("Design"), Some(summary), true).contains("“Tell Design”"));
    }
}

#[tokio::test]
async fn project_request_requires_an_exact_verified_source_and_the_original_endpoint() {
    let f = Fixture::new();
    assert!(f.call(f.request()).await.is_err());
    f.register().await;
    f.register().await;
    let mut other = f.intent(f.request());
    other["args"]["expectedHostId"] = json!("other");
    assert!(f.invoke("phone", other).await.is_err());
    let mut queue = f.request();
    for (key, bad) in [
        ("mode", json!("isolated")),
        ("messageId", json!("pm-2")),
        ("eventId", json!("pe-20")),
        ("context", json!(["pm-2", "pm-2"])),
    ] {
        let mut changed = queue.clone();
        changed[key] = bad;
        assert!(f.call(changed).await.is_err());
    }
    let cmd = crate::Command::from_json(f.intent(queue.clone())).unwrap();
    assert!(cmd.policy().provenance);
    assert!(matches!(
        cmd,
        crate::Command::PersonalProjectRequest { endpoint: None, .. }
    ));
    queue["context"] = json!(["pm-2"]);
    f.call(queue.clone()).await.unwrap();
    f.call(queue).await.unwrap();
    assert!(f.call(f.request()).await.is_err());
    assert!(f
        .invoke("other-endpoint", f.intent(json!({"kind":"poll"})))
        .await
        .is_err());
    let job = f.work().await;
    assert_eq!(job["context"][0]["role"], "assistant");
    assert_eq!(job["request"], "Prepare a review in the project");
    let saved = f.saved();
    assert_eq!(saved.remote_projects.jobs.len(), 1);
    assert_eq!(saved.remote_projects.grants.len(), 1);
    assert!(!serde_json::to_string(&PersonalAssistantView::from(&saved))
        .unwrap()
        .contains(LAPTOP));
    assert!(f.host.personal_archive("a", saved.revision, true).is_err());
}

#[tokio::test]
async fn cancellation_supersedes_only_the_exact_pending_project_reply() {
    let f = Fixture::new();
    f.register().await;
    f.call(f.request()).await.unwrap();
    let job = f.work().await;
    f.call(report_for(&job, question())).await.unwrap();
    let job = f.work().await;
    let answer = json!({"kind":"control","jobId":job["id"],"revision":job["revision"],"snapshot":question(),"control":{"kind":"answer","text":"300"}});
    f.call(answer.clone()).await.unwrap();
    let waiting = f.work().await;
    let mut cancel = json!({"kind":"control","jobId":job["id"],"revision":job["revision"],"snapshot":question(),"control":{"kind":"cancel"}});
    assert!(f.call(cancel.clone()).await.is_err());
    cancel["revision"] = waiting["revision"].clone();
    f.call(cancel.clone()).await.unwrap();
    f.call(cancel).await.unwrap();
    assert!(f.call(answer).await.is_err());
    let active = f.work().await;
    assert_eq!(active["pending"]["control"]["kind"], "cancel");
    let mut late = report_for(&active, question());
    late["resolvedControl"] = waiting["pending"]["id"].clone();
    assert!(f.call(late).await.is_err());
    assert_eq!(f.work().await, active);
}

#[tokio::test]
async fn phone_answer_is_bound_to_the_waiting_job_and_an_ack_lost_across_restart_is_idempotent() {
    let mut f = Fixture::new();
    f.register().await;
    f.call(f.request()).await.unwrap();
    let job = f.work().await;
    let question = question();
    let asked = report_for(&job, question.clone());
    f.call(asked.clone()).await.unwrap();
    f.host = Fixture::open(&f.root);
    f.call(asked).await.unwrap();
    let job = f.work().await;
    let answer = json!({"kind":"control","jobId":job["id"],"revision":job["revision"],"snapshot":question,"control":{"kind":"answer","text":"Only the summary"}});
    for key in ["runId", "threadId", "taskId", "questionId"] {
        let mut wrong = answer.clone();
        wrong["snapshot"][key] = json!("wrong");
        assert!(f.call(wrong).await.is_err());
    }
    f.call(answer.clone()).await.unwrap();
    let mut other = answer.clone();
    other["control"]["text"] = json!("Different");
    assert!(f.call(other).await.is_err());
    let mut active = f.work().await;
    assert_eq!(active["pending"]["control"]["text"], "Only the summary");
    let mut progress = report_for(
        &active,
        json!({"state":"running","taskId":"task","threadId":"room","runId":"run1","taskRevision":5}),
    );
    assert!(f.call(progress.clone()).await.is_err());
    progress["resolvedControl"] = active["pending"]["id"].clone();
    f.call(progress.clone()).await.unwrap();
    f.host = Fixture::open(&f.root);
    f.call(progress).await.unwrap();
    f.call(answer).await.unwrap();
    active = f.work().await;
    assert!(active.get("pending").is_none());
    let done = report_for(
        &active,
        json!({"state":"done","taskId":"task","threadId":"room","runId":"run1","taskRevision":6,"summary":"Review complete."}),
    );
    let mut wrong = done.clone();
    wrong["snapshot"]["threadId"] = json!("changed");
    assert!(f.call(wrong).await.is_err());
    f.call(done.clone()).await.unwrap();
    f.host = Fixture::open(&f.root);
    f.call(done).await.unwrap();
    f.call(f.request()).await.unwrap();
    assert_eq!(
        f.call(json!({"kind":"poll"})).await.unwrap()["kind"],
        "idle"
    );
    let a = f.saved();
    let result = a
        .messages
        .iter()
        .filter(|m| m.text.ends_with("\nReview complete."))
        .collect::<Vec<_>>();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].outside, Some(OutsideSource::Report));
    assert_eq!(a.events.len(), 1);
    assert_eq!(a.remote_projects.jobs.len(), 1);
}

#[tokio::test]
async fn a_checked_project_conversation_survives_restarts_without_repeating_work() {
    let mut f = Fixture::new();
    f.register().await;
    let text = "Ask Design to check the label.";
    let start = f.chat(
        "phone:start",
        text,
        json!({"kind":"queue","mode":"readOnly"}),
    );
    f.call(start.clone()).await.unwrap();
    f.host = Fixture::open(&f.root);
    f.call(start.clone()).await.unwrap();
    let saved = f.saved();
    let job = f.work().await;
    assert_eq!(job["request"], text);
    assert_eq!(job["context"], json!([]));
    assert_eq!(job["messageId"], saved.messages[2].id);
    assert_eq!(job["eventId"], saved.events[1].id);
    assert_eq!(saved.messages[2].text, text);
    assert_eq!(saved.messages[2].role, "human");
    assert_eq!(saved.messages[3].role, "assistant");
    assert_eq!(
        saved.messages[3].text,
        "I’ve queued a read-only request for your Mac."
    );
    assert!(saved.events.iter().all(|e| e.state == EventState::Done));
    assert_eq!(saved.events.len(), 2);
    assert_eq!(saved.remote_projects.jobs.len(), 1);
    let mut edited = start;
    edited["text"] = json!("Ask Design to do something else.");
    assert!(f.call(edited).await.is_err());

    f.call(report_for(&job, question())).await.unwrap();
    let job = f.work().await;
    let stale = f.chat("mac:answer", "Tell Design blue", json!({"kind":"control","jobId":job["id"],
        "revision":job["revision"],"snapshot":job["snapshot"],"control":{"kind":"answer","text":"blue"}}));
    let mut next = question();
    next["questionId"] = json!("q2");
    next["summary"] = json!("Which label?\nBlue\nGreen");
    let updated = report_for(&job, next);
    f.call(updated.clone()).await.unwrap();
    f.call(updated).await.unwrap();
    assert!(f.call(stale.clone()).await.is_err());
    let a = f.saved();
    let last = a.messages.last().unwrap();
    assert_eq!(last.outside, Some(OutsideSource::Report));
    assert_eq!(last.text, "Maya has a question.\nWhich label?\nBlue\nGreen");
    assert!(last.text.ends_with("\nWhich label?\nBlue\nGreen"));
    assert_eq!(last.event_id.as_deref(), job["eventId"].as_str());
    assert_eq!(a.messages.len(), 6);
    let mut answer = f.chat("mac:answer", "Tell Design blue", stale["action"].clone());
    assert!(f.call(answer.clone()).await.is_err());
    let job = f.work().await;
    answer["action"]["revision"] = job["revision"].clone();
    answer["action"]["snapshot"] = job["snapshot"].clone();
    let mut bad = answer.clone();
    bad["action"]["control"]["text"] = json!("private context");
    assert!(f.call(bad).await.is_err());
    f.call(answer.clone()).await.unwrap();
    f.host = Fixture::open(&f.root);
    f.call(answer.clone()).await.unwrap();
    let pending = f.work().await;
    assert!(f
        .saved()
        .messages
        .last()
        .unwrap()
        .text
        .contains("On your Mac, say “review Design”"));
    assert_eq!(pending["pending"]["control"], answer["action"]["control"]);
    let cancel = f.chat(
        "phone:cancel",
        "Cancel Design",
        json!({"kind":"control","jobId":pending["id"],
        "revision":pending["revision"],"snapshot":pending["snapshot"],"control":{"kind":"cancel"}}),
    );
    f.call(cancel.clone()).await.unwrap();
    f.call(cancel).await.unwrap();
    f.call(answer).await.unwrap();
    assert_eq!(f.work().await["pending"]["control"]["kind"], "cancel");
    assert_eq!(f.saved().messages.len(), 10);
    assert_eq!(f.saved().events.len(), 4);
}

async fn legacy_question() -> Fixture {
    let mut f = Fixture::new();
    f.register().await;
    f.call(f.request()).await.unwrap();
    let mut snapshot = question();
    snapshot["summary"] = json!("Which label?\nBlue\nGreen");
    f.call(report_for(&f.work().await, snapshot)).await.unwrap();
    f.host
        .change_assistant("a", |a| {
            let old = a.messages.last_mut().unwrap();
            old.role = "system".into();
            old.kind = "update".into();
            old.outside = None;
            old.text = "Design · Mac — The project worker has a question.".into();
            Ok(())
        })
        .unwrap();
    f.host = Fixture::open(&f.root);
    f
}

#[tokio::test]
async fn a_pre_chat_project_question_accepts_one_addressed_answer_after_upgrade() {
    let f = legacy_question().await;
    let view = serde_json::to_value(PersonalAssistantView::from(&f.saved())).unwrap();
    let job = &view["remoteProjects"]["jobs"][0];
    assert_eq!(job["messageId"], f.message);
    let answer = f.chat(
        "phone:legacy-answer",
        "Tell Design Blue",
        json!({"kind":"control","jobId":job["id"],"revision":job["revision"],
            "snapshot":job["snapshot"],"control":{"kind":"answer","text":"Blue"}}),
    );
    f.call(answer.clone()).await.unwrap();
    let pending = f.work().await;
    assert_eq!(pending["pending"]["control"], answer["action"]["control"]);
    assert_eq!(pending["snapshot"], job["snapshot"]);
    assert!(question_review(&f.saved()).is_none());
    f.call(answer).await.unwrap();
    assert_eq!(f.work().await, pending);
    assert_eq!(f.saved().events.len(), 2);
}

#[tokio::test]
async fn checked_status_shows_one_legacy_question_as_outside_evidence_only() {
    let f = legacy_question().await;
    let before = f.saved();
    let status = json!({"cmd":"personal_chat_reply_checked","args":{
        "assistantId":"a","expectedHostId":"owner","requestId":"phone:status","text":"What’s running?",
        "expectedAfterEvent":before.counters.event,"expectedAfterMessage":before.counters.message,
        "target":{"kind":"review"}}});
    f.invoke("phone", status.clone()).await.unwrap();
    f.invoke("phone", status).await.unwrap();
    let saved = f.saved();
    assert_eq!(saved.remote_projects, before.remote_projects);
    assert_eq!(saved.messages.len(), before.messages.len() + 3);
    let brief = &saved.messages[saved.messages.len() - 2];
    assert_eq!(brief.card, Some(crate::alfred::home::Card::Brief));
    assert!(brief.text.contains("1 project question") && !brief.text.contains("Blue"), "{}", brief.text);
    let last = saved.messages.last().unwrap();
    assert_eq!(last.outside, Some(OutsideSource::Report));
    assert!(last.text.contains("“Tell Design”"));
    assert_eq!(last.text.matches("Blue").count(), 1);
    assert!(last.text.ends_with("Which label?\nBlue\nGreen"));
    assert_ne!(last.event_id.as_ref(), Some(&f.event));
    let view = PersonalAssistantView::from(&saved);
    assert!(view.chat_reply_target.is_none() && view.chat_cancel_target.is_none());
}

#[tokio::test]
async fn project_status_never_restores_hidden_or_ambiguous_evidence() {
    let f = legacy_question().await;
    let mut a = f.saved();
    assert!(question_review(&a).is_some());
    a.privacy.local_only = true;
    assert!(question_review(&a).is_none());
    a.privacy.local_only = false;
    a.conversation_from = a.messages[0].at;
    assert!(question_review(&a).is_none());
    a.conversation_from = 0;
    let mut other = a.remote_projects.grants[0].clone();
    other.grant.id = "another-grant-200".into();
    let mut second = a.remote_projects.jobs[0].clone();
    second.grant_id = other.grant.id.clone();
    a.remote_projects.grants.push(other);
    a.remote_projects.jobs.push(second);
    assert!(question_review(&a).is_none());
}

#[tokio::test]
async fn rejected_chat_does_not_store_a_turn_or_grant_more_scope() {
    let f = Fixture::new();
    f.register().await;
    let ask = f.chat(
        "phone:one",
        "Ask Design to read notes",
        json!({"kind":"queue","mode":"readOnly"}),
    );
    let before = f.saved();
    for (key, bad) in [
        ("requestId", json!("phone:request")),
        ("expectedAfterEvent", json!(0)),
        ("expectedAfterMessage", json!(0)),
        (
            "text",
            json!("Ask Design to read notes\nAttached file: /private/note.txt"),
        ),
        ("action", json!({"kind":"queue","mode":"isolated"})),
        (
            "action",
            json!({"kind":"queue","mode":"readOnly","context":["pm-1"]}),
        ),
    ] {
        let mut change = ask.clone();
        change[key] = bad;
        assert!(f.call(change).await.is_err(), "{key}");
    }
    let mut changed = f.intent(ask.clone());
    changed["args"]["expectedHostId"] = json!("other");
    assert!(f.invoke("phone", changed).await.is_err());
    f.call(json!({"kind":"revoke"})).await.unwrap();
    assert!(f.call(ask).await.is_err());
    let after = f.saved();
    assert_eq!(after.messages, before.messages);
    assert_eq!(after.events.len(), before.events.len());
    assert!(after.remote_projects.jobs.is_empty());
}

fn check_deferred_brief(f: &Fixture, topic: &str) {
    let mut a = f.saved();
    let at = a.messages.last().unwrap().at;
    let minutes = a.local_minutes(at);
    let policy = a.policy.get_or_insert_with(Default::default);
    policy.brief.at = format!("{:02}:{:02}", minutes / 60, minutes % 60);
    let messages = a.messages.clone();
    let projects = std::mem::take(&mut a.remote_projects);
    f.host.tick_brief(&mut a, at);
    a.remote_projects = projects;
    f.host.tick_brief(&mut a, at);
    assert_eq!(a.messages, messages);
    assert!(f
        .host
        .personal_home("a")
        .unwrap()
        .activity
        .unwrap()
        .text
        .contains(topic));
    f.host.tick_brief(&mut a, at + 86_400_000);
    assert_eq!(a.messages.len(), messages.len() + 1);
    assert!(a.messages.last().unwrap().text.contains(topic));
}

#[tokio::test]
async fn a_specific_project_update_stays_last_without_a_second_automatic_brief() {
    let mut f = Fixture::new();
    f.register().await;
    f.call(f.chat(
        "phone:job",
        "Ask Design to check the label",
        json!({"kind":"queue","mode":"readOnly"}),
    ))
    .await
    .unwrap();
    let proposed = json!({"state":"proposed","taskId":"task","taskRevision":2});
    f.call(report_for(&f.work().await, proposed)).await.unwrap();
    f.host = Fixture::open(&f.root);
    assert!(f
        .saved()
        .messages
        .last()
        .unwrap()
        .text
        .contains("review Design"));
    check_deferred_brief(&f, "project proposal");
    f.call(report_for(&f.work().await, question()))
        .await
        .unwrap();
    check_deferred_brief(&f, "project question");
    let job = f.work().await;
    let reply = f.chat("phone:answer", "Tell Design blue", json!({"kind":"control",
        "jobId":job["id"],"revision":job["revision"],"snapshot":job["snapshot"],"control":{"kind":"answer","text":"blue"}}));
    f.call(reply).await.unwrap();
    check_deferred_brief(&f, "project action");
}

#[tokio::test]
async fn completing_a_review_repeats_only_changed_or_unseen_results() {
    for case in ["unchanged", "changed", "cleared", "new run"] {
        let mut f = Fixture::new();
        f.register().await;
        f.call(f.request()).await.unwrap();
        let mut snapshot = json!({"state":"review","taskId":"t","threadId":"thread","runId":"r",
            "taskRevision":2,"summary":"Label verified."});
        f.call(report_for(&f.work().await, snapshot.clone()))
            .await
            .unwrap();
        f.host = Fixture::open(&f.root);
        check_deferred_brief(&f, "project review");
        if case == "cleared" {
            f.host
                .change_assistant("a", |a| {
                    a.conversation_from = a.messages.last().unwrap().at;
                    Ok(())
                })
                .unwrap();
        }
        let before = f.saved().messages;
        let review = &before.last().unwrap().text;
        assert!(review.contains("On your Mac, say “Mark Design reviewed”"));
        assert!(review.ends_with("\nLabel verified."));
        snapshot["state"] = json!("done");
        snapshot["taskRevision"] = json!(3);
        if case == "changed" {
            snapshot["summary"] = json!("Different label.");
        }
        if case == "new run" {
            snapshot["runId"] = json!("r2");
        }
        f.call(report_for(&f.work().await, snapshot.clone()))
            .await
            .unwrap();
        let saved = f.saved();
        assert_eq!(&saved.messages[..before.len()], before.as_slice());
        let last = saved.messages.last().unwrap();
        assert_eq!(last.outside, Some(OutsideSource::Report));
        if case == "unchanged" {
            assert_eq!(last.text, "Design is complete.");
        } else {
            assert!(last.text.ends_with(snapshot["summary"].as_str().unwrap()));
        }
    }
}

#[tokio::test]
async fn project_progress_and_review_prompts_show_only_the_public_address() {
    let f = Fixture::new();
    let register = json!({"kind":"register","computerId":"mac","computer":"Mac","project":"Design","worker":"Maya","isolated":true});
    f.call(register.clone()).await.unwrap();
    let mut second = f.intent(register);
    second["args"]["grantId"] = json!("another-grant-22222");
    f.invoke(LAPTOP, second).await.unwrap();
    let start = f.chat(
        "phone:one",
        "Ask Design to work in an isolated copy",
        json!({"kind":"queue","mode":"isolated"}),
    );
    f.call(start).await.unwrap();
    let proposal = json!({"state":"proposed","taskId":"task","taskRevision":2});
    f.call(report_for(&f.work().await, proposal)).await.unwrap();
    let last = || f.saved().messages.pop().unwrap().text;
    assert!(last().contains("review link PROJECT-"));
    assert!(!last().contains(GRANT));
    let running = json!({"state":"running","taskId":"task","threadId":"room","runId":"run1","taskRevision":3});
    f.call(report_for(&f.work().await, running)).await.unwrap();
    assert!(last().contains("Maya is working on Design"));
    let review = json!({"state":"review","taskId":"task","threadId":"room","runId":"run1","taskRevision":4,"summary":"Label updated"});
    f.call(report_for(&f.work().await, review.clone()))
        .await
        .unwrap();
    assert!(last().contains("Show changes for link PROJECT-"));
    assert!(!last().contains("Mark link PROJECT- reviewed"));
    assert!(last().contains("Request changes to link PROJECT-"));
    let job = f.work().await;
    let note = f.chat("phone:two", "Request changes to link PROJECT-: check it", json!({"kind":"control",
        "jobId":job["id"],"revision":job["revision"],"snapshot":review,"control":{"kind":"requestChanges","text":"check it"}}));
    f.call(note).await.unwrap();
    let pending = f.work().await;
    let mut unchanged = report_for(&pending, review);
    unchanged["resolvedControl"] = pending["pending"]["id"].clone();
    f.call(unchanged.clone()).await.unwrap();
    f.call(unchanged).await.unwrap();
    assert!(last().contains("couldn’t verify a change"));
    assert_eq!(
        f.saved()
            .messages
            .iter()
            .filter(|m| m.text.contains("couldn’t verify a change"))
            .count(),
        1
    );
}

#[test]
fn numbered_work_and_short_link_collisions_do_not_reveal_private_ids() {
    let mut book = Book::default();
    let g = Grant {
        id: "a1b2c3d4-example".into(),
        project: "Work 3".into(),
        worker: "Maya".into(),
        computer_id: "laptop".into(),
        computer: "PC".into(),
        isolated: false,
    };
    book.publish("laptop", g.clone()).unwrap();
    assert_eq!(address(&book, &g).as_deref(), Some("link A1B2C3D4"));
    book.publish(
        "laptop",
        Grant {
            id: "a1b2c3d4-conflict".into(),
            ..g.clone()
        },
    )
    .unwrap();
    assert_eq!(address(&book, &g), None);
}

#[tokio::test]
async fn revoke_while_away_blocks_reports_and_stale_work_without_faking_a_cancellation() {
    let f = Fixture::new();
    f.register().await;
    f.call(f.request()).await.unwrap();
    let job = f.work().await;
    f.call(json!({"kind":"control","jobId":job["id"],"revision":1,"snapshot":job["snapshot"],"control":{"kind":"cancel"}})).await.unwrap();
    let pending = f.work().await;
    assert_eq!(pending["pending"]["control"]["kind"], "cancel");
    assert_eq!(pending["snapshot"]["state"], "waiting");
    f.host
        .change_assistant("a", |a| {
            a.privacy.local_only = true;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        f.call(json!({"kind":"poll"})).await.unwrap()["kind"],
        "paused"
    );
    assert_eq!(
        f.call(json!({"kind":"revoke"})).await.unwrap()["kind"],
        "revoked"
    );
    let late = report_for(&pending, question());
    assert_eq!(f.call(late).await.unwrap()["kind"], "revoked");
    let a = f.saved();
    assert!(!a.remote_projects.has_active());
    assert_eq!(a.remote_projects.jobs[0].snapshot.state, State::Failed);
    assert!(a.remote_projects.grants.is_empty());
}
#[tokio::test]
async fn owner_can_retire_a_lost_computer_without_implying_its_local_job_stopped() {
    let f = Fixture::new();
    f.register().await;
    let initial = f.saved().revision;
    f.call(f.request()).await.unwrap();
    let job = f.work().await;
    let status = report_for(&job, question());
    f.call(status.clone()).await.unwrap();
    let before = f.saved();
    let view = serde_json::to_value(PersonalAssistantView::from(&before)).unwrap();
    let shared = &view["remoteProjects"]["jobs"][0];
    assert_eq!(shared["snapshot"]["state"], "question");
    for key in ["request", "context", "lastControl"] {
        assert!(shared.get(key).is_none());
    }
    assert!(f
        .call(json!({"kind":"disconnect","expectedRevision":initial}))
        .await
        .is_err());
    assert!(before.remote_projects.has_active());
    assert!(f
        .host
        .require_personal_drain(&before)
        .unwrap_err()
        .contains("remote project"));
    let remove = json!({"kind":"disconnect","expectedRevision":before.revision});
    f.call(remove.clone()).await.unwrap();
    f.call(remove).await.unwrap();
    assert_eq!(f.call(status).await.unwrap()["kind"], "revoked");
    assert_eq!(f.call(json!({"kind":"register","computerId":"mac","computer":"Mac","project":"Design","worker":"Maya","isolated":false})).await.unwrap()["kind"], "revoked");
    let a = f.saved();
    assert!(!a.remote_projects.has_active());
    assert_eq!(a.remote_projects.jobs[0].snapshot.state, State::Failed);
    assert!(a.remote_projects.grants.is_empty());
    assert!(f.host.personal_archive("a", a.revision, true).is_ok());
}
