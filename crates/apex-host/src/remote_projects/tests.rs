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
            Some("queue" | "control" | "disconnect")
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
                peer.into(),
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
        .filter(|m| m.text == "Review complete.")
        .collect::<Vec<_>>();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].outside, Some(OutsideSource::Report));
    assert_eq!(a.events.len(), 1);
    assert_eq!(a.remote_projects.jobs.len(), 1);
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
    assert!(f.host.require_personal_drain(&before).unwrap_err().contains("remote project"));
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
