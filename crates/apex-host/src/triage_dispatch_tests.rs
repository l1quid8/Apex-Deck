use super::*;
use crate::task_branches::fixture::{git, Repo};
use crate::{Command, HostPaths};
use apex_core::{ParticipantConfig, RoomOptions, Speaker};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const PATCH: &str = "diff --git a/shared.txt b/shared.txt\n--- a/shared.txt\n+++ b/shared.txt\n@@ -1 +1 @@\n-a\n+review fixture\n";

#[derive(Debug, Default)]
struct MergeFixture {
    graphql: Option<Value>,
    merge_calls: Vec<Vec<String>>,
    merge_reply: Option<Value>,
}

/// The GitHub CLI projection after --jq. Unknown calls fail so a request cannot
/// silently switch from the immutable comparison to a moving branch or PR.
#[derive(Debug)]
pub(super) struct Github {
    base: String,
    head: String,
    merge: Mutex<MergeFixture>,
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
            && args.iter().any(|a| a.contains("mergeCommitAllowed"))
        {
            self.merge
                .lock()
                .unwrap()
                .graphql
                .clone()
                .ok_or_else(|| format!("Unexpected merge query: {args:?}"))?
                .to_string()
        } else if args.contains(&"PUT")
            && args.iter().any(|a| a.ends_with("/merge"))
        {
            let mut state = self.merge.lock().unwrap();
            state
                .merge_calls
                .push(args.iter().map(|s| (*s).to_owned()).collect());
            state
                .merge_reply
                .clone()
                .unwrap_or_else(|| json!({"sha": "99999999aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "merged": true, "message": "Merged"}))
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

fn review_project() -> (Repo, Arc<Host>, String, String) {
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
            merge: Mutex::new(MergeFixture::default()),
        })
        .unwrap();
    host.project_change(root.into(), None, "add").unwrap();
    (repo, host, base, head)
}

#[tokio::test(flavor = "multi_thread")]
async fn reviewer_commands_dispatch_once_to_the_selected_model_in_linked_and_dedicated_rooms() {
    let (repo, host, base, head) = review_project();
    let path = repo.root();
    let root = path.to_str().unwrap();
    // Make a personal-server definition visible to an ordinary Full profile
    // on every CI host. A review cannot advertise it to the model.
    std::fs::write(path.join(".mcp.json"), r#"{"mcpServers":{"fixture":{"command":"fixture-mcp","args":[]}}}"#).unwrap();
    let (url, mut requests, server) = serve_reviewer(head.clone()).await;
    let profile = |id: &str, model: &str| {
        serde_json::from_value::<ParticipantConfig>(json!({
            "id":id, "display_name":id, "access":"read",
            "backend":{"kind":"open_ai_compatible","base_url":url,"model":model}
        }))
        .unwrap()
    };
    let builder = profile("Builder", "builder-model");
    let mut reviewer = profile("Reviewer", "review-model");
    reviewer.access = apex_core::Access::Full;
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
        let tool_names: Vec<_> = provider["tools"].as_array().into_iter().flatten()
            .filter_map(|tool| tool["function"]["name"].as_str()).collect();
        if number == 7 { assert!(tool_names.contains(&"read_file")); }
        assert!(tool_names.iter().all(|name| !matches!(*name, "mcp_call" | "mcp_list_tools" | "write_file" | "run_command")), "unexpected tools on PR #{number}: {tool_names:?}");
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

#[tokio::test(flavor = "multi_thread")]
async fn dedicated_dispatch_respects_trash_and_recovers_a_deleted_destination() {
    use crate::triage_review_ledger::ReviewKey;
    let (repo, host, base, head) = review_project();
    let root = repo.root().canonicalize().unwrap();
    let (url, mut calls, server) = serve_reviewer(head.clone()).await;
    let reviewer: ParticipantConfig = serde_json::from_value(json!({
        "id":"Reviewer", "display_name":"Reviewer",
        "backend":{"kind":"open_ai_compatible","base_url":url,"model":"review-model"}
    }))
    .unwrap();
    host.session_save(json!({"profiles": [reviewer.clone()]}))
        .unwrap();
    let reviewer_id = crate::triage_review_dispatch::option_id(None, &reviewer);
    let key = ReviewKey {
        project: root.to_str().unwrap().into(),
        repository: "test/repo".into(),
        number: 8,
        base_head: base.clone(),
        head: "c".repeat(40),
        reviewer_id: reviewer_id.clone(),
    };
    // This review belongs to the previous head. The current one will first
    // try to reuse its room, which the person has put in Trash.
    let old = host
        .review_requests
        .reserve(key, None, "Reviewer", "Reviewer", "", &Default::default())
        .unwrap();
    host.room_create(
        old.room_id.clone(),
        vec![reviewer],
        RoomOptions::default(),
        Some(root.display().to_string()),
    )
    .unwrap();
    host.review_requests.accepted(&old.client_id).unwrap();
    host.room_set_trashed(old.room_id.clone(), true).unwrap();
    let args = json!({"root":root, "repository":"test/repo", "number":8, "head": head,
        "baseHead": base, "reviewer": reviewer_id, "body":"Review this change."});
    let dispatch = || wire(&host, "project_triage_dispatch_review", args.clone());
    assert!(dispatch()
        .await
        .unwrap_err()
        .to_lowercase()
        .contains("trash"));
    assert!(calls.try_recv().is_err());
    assert!(host
        .store
        .chat_meta(&old.room_id)
        .unwrap()
        .unwrap()
        .trashed_at
        .is_some());

    host.room_delete(old.room_id.clone()).unwrap();
    let receipt = dispatch().await.unwrap();
    let room = receipt["roomId"].as_str().unwrap();
    assert_ne!(room, old.room_id);
    assert!(host.store.room_deleted(&old.room_id).unwrap());
    assert_eq!(dispatch().await.unwrap()["roomId"], room);
    tokio::time::timeout(Duration::from_secs(10), calls.recv())
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while host.room_is_busy(room) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // This commit was delivered. Its room's deletion cannot replay the same
    // request in another room.
    host.room_delete(room.to_owned()).unwrap();
    assert!(dispatch().await.unwrap_err().contains("already requested"));
    assert!(calls.try_recv().is_err());
    server.abort();
    host.shutdown();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn antigravity_review_runs_with_read_permissions_in_both_work_rooms() {
    use std::os::unix::fs::PermissionsExt;
    const CHILD: &str = "APEX_TRIAGE_AGY_FIXTURE";

    // Discovery and execution both read process-wide PATH. Start a fresh
    // test process so other tests and the user's installed providers are isolated.
    let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) else {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::os::unix::fs::symlink("/usr/bin/git", bin.join("git")).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.env_clear();
        #[cfg(target_os = "linux")]
        {
            // Host Git runs in the real project jail. CI supplies the daemon
            // that answers its init/probe commands in place of the test binary.
            let init = std::env::var_os("APEX_JAIL_INIT")
                .expect("set APEX_JAIL_INIT to the built apex-daemon");
            child.env("APEX_JAIL_INIT", init);
            let bwrap = apex_adapters::linux_jail::find_bwrap(None)
                .expect("host tests require bubblewrap");
            std::os::unix::fs::symlink(bwrap, bin.join("bwrap")).unwrap();
        }
        let output = child
            .args(["--exact", "triage::dispatch_tests::antigravity_review_runs_with_read_permissions_in_both_work_rooms", "--nocapture"])
            .env("HOME", home.path()).env("PATH", &bin).env("SHELL", "/bin/false")
            .env(CHILD, home.path()).output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };

    let (repo, host, base, head) = review_project();
    let root = repo.root().to_str().unwrap();
    let install = |name: &str, script: &str| {
        let path = home.join("bin").join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let reply = json!({"event":"result","result":{"status":"SUCCESS","response":format!("Fixture reviewed.\nDeck review passed {head}")}});
    install(
        "agy",
        &format!(
            r#"#!/bin/sh
case " $* " in *" /usage "*) exit 1;; esac
printf '%s\n' "$@" > "$HOME/review-args"
/bin/cat > "$HOME/review-input"
echo turn >> "$HOME/review-count"
printf '%s\n' '{reply}'
"#
        ),
    );
    install(
        "gemini",
        "#!/bin/sh\necho unexpected >> \"$HOME/native-launches\"\nexit 99\n",
    );
    let builder: ParticipantConfig = serde_json::from_value(
        json!({"id":"builder","display_name":"Builder","backend":{"kind":"scripted"}}),
    )
    .unwrap();
    let reviewer: ParticipantConfig = serde_json::from_value(json!({
        "id":"saved-gemini","display_name":"Gemini reviewer","access":"full",
        "backend":{"kind":"agent","tool":"gemini","model":"fixture-argon"}
    }))
    .unwrap();
    host.session_save(json!({"profiles":[reviewer.clone()]}))
        .unwrap();
    host.room_create(
        "builder-room".into(),
        vec![builder.clone(), reviewer],
        RoomOptions::default(),
        Some(root.into()),
    )
    .unwrap();
    host.thread_git
        .record(
            "builder-room",
            host.data_dir(),
            repo.root(),
            &builder,
            &format!("Deck built {head}"),
        )
        .unwrap();

    let initial_worktrees = git(repo.root(), &["worktree", "list", "--porcelain"]);
    let mut linked_request = Value::Null;
    for number in [7, 8] {
        let mut args = json!({"root":root,"repository":"test/repo","number":number,"baseHead":base,"head":head});
        let options = wire(&host, "project_triage_reviewers", args.clone())
            .await
            .unwrap();
        let choice = options["reviewers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| {
                r["name"] == "Gemini reviewer"
                    && r["eligible"] == true
                    && r["linked"] == (number == 7)
            })
            .unwrap_or_else(|| panic!("{options}"));
        args["reviewer"] = choice["id"].clone();
        args["body"] = json!("Check migration compatibility");
        if number == 7 {
            linked_request = args.clone();
        }
        let dispatched = wire(&host, "project_triage_dispatch_review", args)
            .await
            .unwrap();
        let room = dispatched["roomId"].as_str().unwrap();
        assert_eq!(room == "builder-room", number == 7);
        let snapshot = host.store().room(room).unwrap().unwrap().snapshot;
        assert!(snapshot.kind.is_work());
        if number == 8 {
            assert_eq!(snapshot.participants.len(), 1);
            assert_eq!(snapshot.participants[0].access, apex_core::Access::Read);
        }
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let snapshot = host.store().room(room).unwrap().unwrap().snapshot;
                if snapshot.transcript.iter().any(|m| {
                    matches!(&m.speaker, Speaker::Bot(id) if id.as_str() == "saved-gemini")
                        && m.text.contains("Fixture reviewed.")
                }) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "agy did not reply: {:?}",
                host.store()
                    .room(room)
                    .unwrap()
                    .unwrap()
                    .snapshot
                    .transcript
            )
        });
        assert_eq!(git(repo.root(), &["worktree", "list", "--porcelain"]), initial_worktrees);
        assert!(git(repo.root(), &["for-each-ref", "refs/apex-copies/"]).is_empty());
        let argv = std::fs::read_to_string(home.join("review-args")).unwrap();
        let args: Vec<_> = argv.lines().collect();
        assert!(!args.contains(&"--dangerously-skip-permissions"));
        assert!(args.windows(2).any(|w| w == ["--model", "fixture-argon"]));
        let settings = args
            .windows(2)
            .find(|w| w[0] == "--settings")
            .expect("Read settings");
        let rules: Value = serde_json::from_str(settings[1]).unwrap();
        assert_eq!(
            rules["permissions"]["deny"],
            json!(["write_file(*)", "command(*)", "mcp(*)"])
        );
        let input: Value =
            serde_json::from_slice(&std::fs::read(home.join("review-input")).unwrap()).unwrap();
        let text = input["message"]["content"].as_str().unwrap();
        for expected in [
            &head[..],
            &base[..],
            "Check migration compatibility",
            "+review fixture",
        ] {
            assert!(text.contains(expected), "agy stdin missing {expected}");
        }
    }
    assert_eq!(
        std::fs::read_to_string(home.join("review-count"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    std::fs::remove_file(home.join("bin/agy")).unwrap();
    assert!(
        wire(&host, "project_triage_dispatch_review", linked_request)
            .await
            .is_err()
    );
    assert!(
        !home.join("native-launches").exists(),
        "stale Work selection switched executables"
    );
    host.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn triage_merge_lands_green_unlinked_pr_without_deck_review_and_enforces_commit_and_github_gates() {
    let (repo, host, base, head) = review_project();
    let root = repo.root().to_str().unwrap();
    let fixture = host.triage.github_fixture.get().unwrap();

    let pr_response = |mutate: &dyn Fn(&mut Value)| {
        let mut response = json!({
            "data": {
                "repository": {
                    "viewerPermission": "ADMIN",
                    "mergeCommitAllowed": true,
                    "squashMergeAllowed": true,
                    "rebaseMergeAllowed": true,
                    "pullRequest": {
                        "number": 8,
                        "state": "OPEN",
                        "isDraft": false,
                        "headRefOid": head,
                        "baseRefName": "main",
                        "baseRefOid": base,
                        "mergeable": "MERGEABLE",
                        "mergeStateStatus": "CLEAN",
                        "reviewDecision": null,
                        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}
                    }
                }
            }
        });
        mutate(&mut response);
        response
    };

    let merge_args = json!({
        "root": root,
        "repository": "test/repo",
        "number": 8,
        "baseHead": base,
        "head": head,
    });

    // Reject stale commits, drafts, failing/pending checks, conflicts, required reviews, read-only permissions, and already-merged PRs without issuing PUT /merge.
    let blocked_cases: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("already merged", Box::new(|v| v["data"]["repository"]["pullRequest"]["state"] = json!("MERGED"))),
        ("is closed", Box::new(|v| v["data"]["repository"]["pullRequest"]["state"] = json!("CLOSED"))),
        ("pull request changed", Box::new(|v| v["data"]["repository"]["pullRequest"]["headRefOid"] = json!("1".repeat(40)))),
        ("base commit changed", Box::new(|v| v["data"]["repository"]["pullRequest"]["baseRefOid"] = json!("2".repeat(40)))),
        ("Draft pull requests", Box::new(|v| v["data"]["repository"]["pullRequest"]["isDraft"] = json!(true))),
        ("merge conflicts", Box::new(|v| v["data"]["repository"]["pullRequest"]["mergeStateStatus"] = json!("DIRTY"))),
        ("requested changes", Box::new(|v| v["data"]["repository"]["pullRequest"]["reviewDecision"] = json!("CHANGES_REQUESTED"))),
        ("approving review", Box::new(|v| v["data"]["repository"]["pullRequest"]["reviewDecision"] = json!("REVIEW_REQUIRED"))),
        ("still running", Box::new(|v| v["data"]["repository"]["pullRequest"]["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"] = json!("PENDING"))),
        ("passing checks", Box::new(|v| v["data"]["repository"]["pullRequest"]["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"] = json!("FAILURE"))),
        ("behind main", Box::new(|v| v["data"]["repository"]["pullRequest"]["mergeStateStatus"] = json!("BEHIND"))),
        ("permission to merge", Box::new(|v| v["data"]["repository"]["viewerPermission"] = json!("READ"))),
    ];
    for (expected_err, mutate) in blocked_cases {
        fixture.merge.lock().unwrap().graphql = Some(pr_response(&*mutate));
        let err = wire(&host, "project_triage_merge", merge_args.clone())
            .await
            .unwrap_err();
        assert!(err.contains(expected_err), "expected '{expected_err}', got '{err}'");
    }
    assert!(fixture.merge.lock().unwrap().merge_calls.is_empty());

    // Active linked ThreadGit merge blocks duplicate direct merge.
    let mut active = Workflow::draft(root.into(), "external".into(), "test/repo".into(), head.clone(), "builder".into());
    active.pr = Some(8);
    active.phase = Phase::Checks;
    host.thread_git.put("active-room", active).unwrap();
    let room_opts = RoomOptions::default();
    host.room_create("active-room".into(), vec![], room_opts, Some(root.into())).unwrap();
    fixture.merge.lock().unwrap().graphql = Some(pr_response(&|_| {}));
    let busy_err = wire(&host, "project_triage_merge", merge_args.clone())
        .await
        .unwrap_err();
    assert!(busy_err.contains("already in progress"), "got: {busy_err}");
    assert!(fixture.merge.lock().unwrap().merge_calls.is_empty());
    host.room_set_trashed("active-room".into(), true).unwrap();

    // Clean unlinked green PR merges directly without any Deck agent review, pinned to exact head SHA.
    fixture.merge.lock().unwrap().graphql = Some(pr_response(&|_| {}));
    let merged = wire(&host, "project_triage_merge", merge_args.clone())
        .await
        .unwrap();
    assert_eq!(merged["number"], 8);
    assert_eq!(merged["base"], "main");
    assert_eq!(merged["sha"], "99999999aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert_eq!(merged["message"], "Merged PR #8 into main at 99999999.");
    let calls = fixture.merge.lock().unwrap().merge_calls.clone();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains(&"repos/test/repo/pulls/8/merge".to_owned()));
    assert!(calls[0].contains(&format!("sha={head}")));
    assert!(calls[0].contains(&"merge_method=merge".to_owned()));

    // Falls back to squash when merge commits are disabled on the repository.
    fixture.merge.lock().unwrap().graphql = Some(pr_response(&|v| {
        v["data"]["repository"]["mergeCommitAllowed"] = json!(false);
    }));
    wire(&host, "project_triage_merge", merge_args).await.unwrap();
    let calls = fixture.merge.lock().unwrap().merge_calls.clone();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].contains(&"merge_method=squash".to_owned()));

    host.shutdown();
}
