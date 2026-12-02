use super::*;
use crate::task_branches::fixture::{git, Repo};
use crate::{Command, HostPaths};
use apex_core::{ParticipantConfig, RoomOptions, Speaker};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const PATCH: &str = "diff --git a/shared.txt b/shared.txt\n--- a/shared.txt\n+++ b/shared.txt\n@@ -1 +1 @@\n-a\n+review fixture\n";

/// The GitHub CLI projection after --jq. Unknown calls fail so a request cannot
/// silently switch from the immutable comparison to a moving branch or PR.
#[derive(Debug)]
pub(super) struct Github {
    base: String,
    head: String,
}

impl Github {
    pub(super) fn output(&self, args: &[&str], limit: usize) -> Result<(String, bool), String> {
        let text = if args.contains(&"graphql")
            && args.iter().any(|a| a.contains("pullRequests(states:OPEN"))
        {
            let rows: Vec<_> = [(7, "fix/sample"), (8, "external")].into_iter().map(|(number, branch)| json!({
                "number":number, "title":"Sample change", "bodyText":"", "url":format!("https://github.com/test/repo/pull/{number}"),
                "headRefName":branch, "headRefOid":self.head, "baseRefName":"main", "baseRefOid":self.base,
                "isCrossRepository":false, "viewerDidAuthor":true, "isDraft":false, "mergeStateStatus":"CLEAN",
                "updatedAt":"2026-12-01", "comments":{"totalCount":0}, "additions":1, "deletions":1, "commits":{"nodes":[]}
            })).collect();
            json!({"data":{"repository":{"defaultBranchRef":{"name":"main"},"pullRequests":{
                "nodes":rows,"pageInfo":{"hasNextPage":false}
            }},"search":{"nodes":[]}}})
            .to_string()
        } else if args.contains(&"graphql")
            && args.iter().any(|a| a.contains("timelineItems(last:10"))
        {
            "[]".into()
        } else if args.contains(&"repos/test/repo/pulls/7")
            || args.contains(&"repos/test/repo/pulls/8")
        {
            format!("open\t{}\t{}", self.head, self.base)
        } else if args
            .contains(&format!("repos/test/repo/compare/{}...{}", self.base, self.head).as_str())
        {
            PATCH.into()
        } else {
            return Err(format!("Unexpected GitHub fixture arguments: {args:?}"));
        };
        assert!(text.len() <= limit);
        Ok((text, false))
    }
}

/// The real Work adapter sends the selected model the prompt over HTTP.
async fn serve_reviewer(
    head: String,
) -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<()>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sent, requests) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let post = line.starts_with("POST ");
            let mut length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).await.unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let (kind, body) = if post {
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).await.unwrap();
                sent.send(serde_json::from_slice(&bytes).unwrap()).unwrap();
                let delta = json!({"choices":[{"delta":{"content":format!("Checked the patch.\nDeck review passed {head}")}}]});
                (
                    "text/event-stream",
                    format!("data: {delta}\n\ndata: [DONE]\n\n"),
                )
            } else {
                ("application/json", r#"{"object":"list","data":[]}"#.into())
            };
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
        }
    });
    (url, requests, server)
}

async fn wire(host: &Arc<Host>, cmd: &str, args: Value) -> Result<Value, String> {
    let command = Command::from_json(json!({"cmd":cmd,"args":args}))?;
    // Box the full dispatcher so concurrent wire requests fit the default test stack.
    Box::pin(host.call(command)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn reviewer_commands_dispatch_once_to_the_selected_model_in_linked_and_dedicated_rooms() {
    let repo = Repo::new();
    let path = repo.root();
    let root = path.to_str().unwrap();
    let base = git(path, &["rev-parse", "main"]);
    git(path, &["switch", "-qc", "fix/sample"]);
    std::fs::write(path.join("shared.txt"), "review fixture\n").unwrap();
    git(path, &["commit", "-qam", "Sample change"]);
    let head = git(path, &["rev-parse", "HEAD"]);
    git(
        path,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/test/repo.git",
        ],
    );
    let host = crate::test_support::isolated_host_assuming_verified_ui(
        HostPaths {
            data: repo.data.path().into(),
            downloads: None,
        },
        tokio::runtime::Handle::current(),
    );
    host.triage
        .github_fixture
        .set(Github {
            base: base.clone(),
            head: head.clone(),
        })
        .unwrap();
    host.project_change(root.into(), None, "add").unwrap();
    let (url, mut requests, server) = serve_reviewer(head.clone()).await;
    let profile = |id: &str, model: &str| {
        serde_json::from_value::<ParticipantConfig>(json!({
            "id":id, "display_name":id, "access":"read",
            "backend":{"kind":"open_ai_compatible","base_url":url,"model":model}
        }))
        .unwrap()
    };
    let builder = profile("Builder", "builder-model");
    let reviewer = profile("Reviewer", "review-model");
    host.session_save(json!({"profiles":[reviewer.clone()]}))
        .unwrap();
    host.room_create(
        "builder-room".into(),
        vec![builder.clone(), reviewer.clone()],
        RoomOptions::default(),
        Some(root.into()),
    )
    .unwrap();
    host.thread_git
        .record(
            "builder-room",
            host.data_dir(),
            path,
            &builder,
            &format!("Deck built {head}"),
        )
        .unwrap();

    for number in [7, 8] {
        let args = json!({"root":root,"repository":"test/repo","number":number,"baseHead":base,"head":head});
        let list = wire(&host, "project_triage_reviewers", args.clone())
            .await
            .unwrap();
        let rows = list["reviewers"].as_array().unwrap();
        let selected = rows
            .iter()
            .find(|r| r["name"] == "Reviewer" && r["eligible"] == true)
            .expect("eligible model");
        assert_eq!(selected["linked"], number == 7);
        let mut dispatch = args.clone();
        dispatch["reviewer"] = selected["id"].clone();
        dispatch["body"] = json!("Inspect the shared.txt migration");
        for (key, value) in [
            ("head", "0".repeat(40)),
            ("baseHead", "f".repeat(40)),
            ("reviewer", "unknown".into()),
        ] {
            let mut stale = dispatch.clone();
            stale[key] = json!(value);
            assert!(
                wire(&host, "project_triage_dispatch_review", stale)
                    .await
                    .is_err(),
                "{key}"
            );
        }
        let (first, retry) = tokio::join!(
            wire(&host, "project_triage_dispatch_review", dispatch.clone()),
            wire(&host, "project_triage_dispatch_review", dispatch)
        );
        let first = first.unwrap();
        let retry = retry.unwrap();
        let room = first["roomId"].as_str().unwrap();
        assert_eq!(room == "builder-room", number == 7);
        assert_eq!(retry["roomId"], room);
        let provider = tokio::time::timeout(Duration::from_secs(15), requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(provider["model"], "review-model");
        let prompt = provider["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["content"].to_string())
            .collect::<Vec<_>>()
            .join(" ");
        for expected in [
            "Inspect the shared.txt migration",
            "+review fixture",
            &base,
            &head,
        ] {
            assert!(
                prompt.contains(expected),
                "missing {expected} in reviewer request"
            );
        }
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let queue = wire(&host, "project_triage_queue", json!({"root":root}))
                    .await
                    .unwrap();
                let row = queue["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["number"] == number)
                    .unwrap();
                if row["reviewRequests"][0]["status"] == "passed" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the exact review reply updates this PR revision");
        let snapshot = host.store().room(room).unwrap().unwrap().snapshot;
        let posts: Vec<_> = snapshot
            .transcript
            .iter()
            .filter(|m| {
                m.client_message_id
                    .as_deref()
                    .is_some_and(|k| k.starts_with("triage-review-"))
            })
            .collect();
        assert_eq!(posts.len(), 1, "same request dispatched twice");
        assert!(snapshot.transcript.iter().any(
            |m| matches!(&m.speaker, Speaker::Bot(id) if id.as_str() == "Reviewer")
                && m.reply_to_client_message_id == posts[0].client_message_id
        ));
    }
    assert!(
        requests.try_recv().is_err(),
        "retry sent an extra provider turn"
    );
    server.abort();
    let ledger = crate::test_support::protected_fixture_path(
        &host.data_dir().join("triage-reviews-v1.json"),
    );
    std::fs::write(ledger, b"unreadable ledger").unwrap();
    let queue = wire(&host, "project_triage_queue", json!({"root":root}))
        .await
        .unwrap();
    let items = queue["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|pr| pr.get("reviewRequests").is_none()));
    host.shutdown();
}
