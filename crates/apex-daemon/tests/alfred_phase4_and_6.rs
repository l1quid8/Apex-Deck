#![cfg(feature = "remote")]
//! Real paired-daemon integration checks for Alfred Phase 4 (approved Mac
//! machine service over paired iroh) and Phase 6 (signed owner transfer
//! round-trip, rollback, and single-writer enforcement over daemon IPC).

use apex_daemon::{
    pairing::invites::HostInfo,
    protocol::{Daemon, Trust},
    remote,
};
use apex_host::{
    owner_transfer::{Identity, Role, Route},
    personal::{ScheduleStatus, TaskKind, TaskStatus},
    test_support::isolated_host_assuming_verified_ui,
    HostPaths,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use iroh::{PublicKey, SecretKey, Signature};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn temp_dir(prefix: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", SecretKey::generate().public()));
    std::fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

struct PeerIdentity {
    local: SecretKey,
    peer: PublicKey,
}
impl Identity for PeerIdentity {
    fn commit(&self, _: Option<&apex_host::owner_transfer::DevicePeer>, save: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        save()
    }
    fn sign(&self, bytes: &[u8]) -> String {
        STANDARD.encode(self.local.sign(bytes).to_bytes())
    }
    fn verify_peer(&self, bytes: &[u8], signature: &str) -> bool {
        let Ok(raw) = STANDARD.decode(signature) else {
            return false;
        };
        let Ok(sig) = Signature::try_from(raw.as_slice()) else {
            return false;
        };
        self.peer.verify(bytes, &sig).is_ok()
    }
    fn attempt(&self) -> Result<String, String> {
        let key = SecretKey::generate();
        let hex: String = key.to_bytes()[..16]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(hex)
    }
}

struct PairedClient {
    child: tokio::process::Child,
    input: tokio::process::ChildStdin,
    output: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    next_id: u64,
}

impl PairedClient {
    async fn pair(
        daemon: &Arc<Daemon>,
        endpoint: &iroh::Endpoint,
        addr: &str,
        key: &SecretKey,
        label: &str,
    ) {
        let invitation = daemon.invites.start(
            HostInfo {
                host: *endpoint.id().as_bytes(),
                name: "Fixture Server".into(),
                relay: apex_pairing::RELAY.into(),
                addrs: vec![addr.to_owned()],
            },
            apex_daemon::devices::now_ms(),
        );
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_apex-daemon"))
            .arg("remote-client")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        input
            .write_all(
                format!(
                    "{}\n",
                    json!({"op":"pair","key":key.to_bytes(),"link":invitation.to_link(),"label":label})
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let claim = tokio::time::timeout(Duration::from_secs(15), daemon.invites.wait(&invitation.inv))
            .await
            .unwrap()
            .unwrap();
        let shown = read_event(&mut output, "pairCode").await;
        assert_eq!(shown["code"], claim.code);
        let d = daemon.clone();
        let inv = invitation.inv;
        tokio::task::spawn_blocking(move || {
            d.invites
                .approve(&inv, &claim.claim_id, &d.devices, apex_daemon::devices::now_ms())
        })
        .await
        .unwrap()
        .unwrap();
        let done = read_event(&mut output, "pairDone").await;
        assert_eq!(done["tier"], "full");
        drop(input);
        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .unwrap()
            .unwrap();
    }

    async fn connect(endpoint: &iroh::Endpoint, addr: &str, key: &SecretKey) -> (Self, Value) {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_apex-daemon"))
            .arg("remote-client")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        input
            .write_all(
                format!(
                    "{}\n",
                    json!({"op":"connect","key":key.to_bytes(),"hostEndpointId":endpoint.id().to_string(),"addrs":[addr]})
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        read_event(&mut output, "opened").await;
        let mut client = Self {
            child,
            input,
            output,
            next_id: 1,
        };
        let welcome = client.raw_call("hello", json!({"protocol": 1})).await;
        (client, welcome)
    }

    async fn raw_call(&mut self, cmd: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"id": id, "cmd": cmd, "args": args});
        self.input
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
        self.input.flush().await.unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let line = read_event(&mut self.output, "line").await;
                let parsed: Value = serde_json::from_str(line["line"].as_str().unwrap()).unwrap();
                if parsed.get("id") == Some(&json!(id)) {
                    return parsed;
                }
            }
        })
        .await
        .expect("paired daemon reply timed out")
    }

    async fn call_ok(&mut self, cmd: &str, args: Value) -> Value {
        let reply = self.raw_call(cmd, args).await;
        assert!(reply.get("ok").is_some(), "expected ok for {cmd}: {reply}");
        reply["ok"].clone()
    }

    async fn close(mut self) {
        drop(self.input);
        let _ = tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await;
    }
}

async fn read_event(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    kind: &str,
) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let line = lines
                .next_line()
                .await
                .unwrap()
                .expect("remote client stopped");
            let frame: Value = serde_json::from_str(&line).unwrap();
            if frame["type"] == kind {
                return frame;
            }
            assert_ne!(frame["type"], "closed", "transport closed: {frame}");
        }
    })
    .await
    .expect("remote client timed out")
}

struct LocalClient {
    tx: futures::channel::mpsc::UnboundedSender<Result<String, std::io::Error>>,
    rx: futures::channel::mpsc::UnboundedReceiver<String>,
    _session: tokio::task::JoinHandle<apex_daemon::protocol::Ended>,
    next_id: u64,
}

impl LocalClient {
    async fn connect(daemon: &Arc<Daemon>, trust: Trust) -> (Self, Value) {
        let (in_tx, in_rx) = futures::channel::mpsc::unbounded();
        let (out_tx, out_rx) = futures::channel::mpsc::unbounded();
        let d = daemon.clone();
        let session = tokio::spawn(async move {
            apex_daemon::protocol::serve(d, trust, in_rx, out_tx).await
        });
        let mut client = Self {
            tx: in_tx,
            rx: out_rx,
            _session: session,
            next_id: 1,
        };
        let welcome = client.raw_call("hello", json!({"protocol": 1})).await;
        (client, welcome)
    }

    async fn raw_call(&mut self, cmd: &str, args: Value) -> Value {
        use futures::StreamExt;
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({"id": id, "cmd": cmd, "args": args}).to_string();
        self.tx.unbounded_send(Ok(frame)).unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while let Some(raw) = self.rx.next().await {
                let parsed: Value = serde_json::from_str(&raw).unwrap();
                if parsed.get("id") == Some(&json!(id)) {
                    return parsed;
                }
            }
            panic!("local session closed before reply to {cmd}");
        })
        .await
        .expect("local daemon reply timed out")
    }

    async fn call_ok(&mut self, cmd: &str, args: Value) -> Value {
        let reply = self.raw_call(cmd, args).await;
        assert!(reply.get("ok").is_some(), "expected ok for {cmd}: {reply}");
        reply["ok"].clone()
    }
}

async fn start_fixture_model(
    replies: Arc<Mutex<VecDeque<Value>>>,
    seen_prompts: Arc<Mutex<Vec<String>>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let replies = replies.clone();
            let seen_prompts = seen_prompts.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end;
                loop {
                    let n = stream.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }
                let header = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_len: usize = header
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    let n = stream.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                if header.starts_with("GET ") {
                    let body = r#"{"data":[{"id":"fixture-text","object":"model"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    return;
                }
                let req_body = String::from_utf8_lossy(&buf[header_end..header_end + content_len]).to_string();
                seen_prompts.lock().unwrap().push(req_body);
                let reply = replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| json!({"reply":"Unexpected extra call."}));
                let delta = json!({
                    "choices": [{"delta": {"content": reply.to_string()}}],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 1}
                });
                let sse = format!("data: {delta}\n\ndata: [DONE]\n\n");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse.len(),
                    sse
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/v1"), handle)
}

async fn wait_for<T>(label: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Some(value) = check() {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {label}");
}

#[tokio::test(flavor = "multi_thread")]
async fn phase4_paired_mac_machine_service_invoice_recovery_and_revocation() {
    if cfg!(windows) {
        // Uses POSIX `cat quote.txt` for the server-side parallel read fixture.
        return;
    }
    let dir = temp_dir("alfred-p4");
    let data = dir.0.join("vps-data");
    let vps_folder = dir.0.join("vps-files");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&vps_folder).unwrap();
    std::fs::write(vps_folder.join("quote.txt"), "Quote 231: USD 150.00").unwrap();

    let replies = Arc::new(Mutex::new(VecDeque::from([
        json!({
            "reply": "Checking the quote on the server and invoice.txt on your Mac.",
            "task": {
                "goal": "Read the invoice",
                "tool": "machine.read",
                "argv": ["invoice.txt"],
                "machine": "mac-1",
                "parallelReads": [{"goal": "Read the quote", "argv": ["cat", "quote.txt"]}]
            }
        }),
        json!({"reply": "Vienna."}),
        json!({"reply": "Draft reply: Invoice 501 ($116.71) is $33.29 below Quote 231 ($150.00)."}),
        json!({
            "reply": "Checking second Mac file.",
            "task": {"goal": "Read second file", "tool": "machine.read", "argv": ["later.txt"], "machine": "mac-1"}
        }),
        json!({"reply": "VPS chat still works with Mac revoked."}),
    ])));
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (base_url, model_server) = start_fixture_model(replies, prompts.clone()).await;

    let boot_vps = || async {
        let paths = HostPaths {
            data: data.clone(),
            downloads: None,
        };
        let host = isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
        let daemon = Arc::new(Daemon::for_harness(host, &paths).unwrap());
        daemon.host.start_personal_worker().unwrap();
        let endpoint = remote::bind(remote::key(&data).unwrap(), None, 0).await.unwrap();
        let accept = tokio::spawn(remote::accept(daemon.clone(), endpoint.clone()));
        let port = endpoint
            .bound_sockets()
            .iter()
            .map(|a| a.port())
            .find(|p| *p != 0)
            .unwrap();
        (daemon, endpoint, accept, format!("127.0.0.1:{port}"))
    };

    let (daemon, endpoint, accept, addr) = boot_vps().await;
    let profile = json!({
        "id": "pa",
        "display_name": "Alfred",
        "access": "ask",
        "backend": {"kind": "open_ai_compatible", "base_url": base_url, "model": "fixture-text"}
    });
    let assistant = daemon
        .host
        .personal_create(
            serde_json::from_value(json!({
                "name": "Alfred",
                "folder": vps_folder,
                "style": "",
                "profile": profile
            }))
            .unwrap(),
        )
        .unwrap();
    let assistant_id = assistant.id.clone();

    // Unpaired local connection must be refused by personal_machine_service.
    let (mut local_client, _) = LocalClient::connect(&daemon, Trust::Local).await;
    local_client
        .call_ok(
            "personal_configure",
            json!({
                "assistantId": assistant_id,
                "settings": {"modes": {"read": "ask", "write": "ask", "send": "ask", "spend": "ask"}}
            }),
        )
        .await;
    let refused = local_client
        .raw_call(
            "personal_machine_service",
            json!({
                "assistantId": assistant_id,
                "hostId": "mac-1",
                "grantId": "approved-folder-p4-1",
                "request": {"kind": "link", "name": "Mac"}
            }),
        )
        .await;
    assert_eq!(refused["err"], "Folder access requires a paired device.");

    // Pair a real desktop client over loopback iroh and link the Mac folder grant.
    let mac_key = SecretKey::generate();
    PairedClient::pair(&daemon, &endpoint, &addr, &mac_key, "Mac Fixture").await;
    let (mut mac_client, welcome) = PairedClient::connect(&endpoint, &addr, &mac_key).await;
    assert_eq!(welcome["ok"]["access"]["tier"], "full");
    assert!(welcome["ok"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("alfred_machine_v2")));

    let linked = mac_client
        .call_ok(
            "personal_machine_service",
            json!({
                "assistantId": assistant_id,
                "hostId": "mac-1",
                "grantId": "approved-folder-p4-1",
                "request": {"kind": "link", "name": "Mac"}
            }),
        )
        .await;
    assert_eq!(linked["kind"], "accepted");

    // Submit mixed quote + Mac invoice request; approve server read while Mac sleeps.
    mac_client
        .call_ok(
            "personal_send",
            json!({
                "assistantId": assistant_id,
                "requestId": "p4-compare",
                "text": "Read quote.txt here and compare it to invoice.txt on my Mac. Draft a reply."
            }),
        )
        .await;
    let held = wait_for("quote and invoice decisions", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        let quote = a.tasks.iter().find(|t| t.kind == TaskKind::ParallelRead)?;
        let invoice = a
            .tasks
            .iter()
            .find(|t| t.operation.as_ref().is_some_and(|op| op.tool == "machine.read"))?;
        (quote.status == TaskStatus::NeedsYou && invoice.status == TaskStatus::NeedsYou)
            .then_some((quote.clone(), invoice.clone()))
    })
    .await;
    let (quote_task, invoice_task) = held;
    let qd = quote_task.decision.as_ref().unwrap();
    let id = invoice_task.decision.as_ref().unwrap();
    mac_client
        .call_ok(
            "personal_decide",
            json!({
                "assistantId": assistant_id,
                "requestId": "approve-quote",
                "decisionId": qd.id,
                "paramsHash": qd.params_hash,
                "approve": true
            }),
        )
        .await;
    wait_for("server quote read verified while Mac unavailable", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        let q = a.tasks.iter().find(|t| t.id == quote_task.id)?;
        (q.status == TaskStatus::Done && q.receipts.len() == 1).then_some(())
    })
    .await;
    mac_client
        .call_ok(
            "personal_decide",
            json!({
                "assistantId": assistant_id,
                "requestId": "approve-invoice",
                "decisionId": id.id,
                "paramsHash": id.params_hash,
                "approve": true
            }),
        )
        .await;
    wait_for("invoice waiting for Mac", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        let inv = a.tasks.iter().find(|t| t.id == invoice_task.id)?;
        (inv.status == TaskStatus::Waiting).then_some(())
    })
    .await;

    // While Mac is asleep, polling returns idle and ordinary chat keeps working.
    let asleep = mac_client
        .call_ok(
            "personal_machine_service",
            json!({
                "assistantId": assistant_id,
                "hostId": "mac-1",
                "grantId": "approved-folder-p4-1",
                "request": {"kind": "poll", "availability": "asleep"}
            }),
        )
        .await;
    assert_eq!(asleep["kind"], "idle");
    mac_client
        .call_ok(
            "personal_send",
            json!({"assistantId": assistant_id, "requestId": "p4-side", "text": "What is the capital of Austria?"}),
        )
        .await;
    wait_for("unrelated chat reply while waiting on Mac", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        a.messages.iter().any(|m| m.text == "Vienna.").then_some(())
    })
    .await;

    // Mac wakes: poll -> reserved -> start -> started.
    let reserved = mac_client
        .call_ok(
            "personal_machine_service",
            json!({
                "assistantId": assistant_id,
                "hostId": "mac-1",
                "grantId": "approved-folder-p4-1",
                "request": {"kind": "poll", "availability": "ready"}
            }),
        )
        .await;
    assert_eq!(reserved["kind"], "reserved");
    assert_eq!(reserved["step"], json!({"kind": "read", "name": "invoice.txt"}));
    let started = mac_client
        .call_ok(
            "personal_machine_service",
            json!({
                "assistantId": assistant_id,
                "hostId": "mac-1",
                "grantId": "approved-folder-p4-1",
                "request": {
                    "kind": "start",
                    "taskId": reserved["taskId"],
                    "attemptId": reserved["attemptId"],
                    "actionId": reserved["actionId"]
                }
            }),
        )
        .await;
    assert_eq!(started["kind"], "started");

    // Simulate VPS restart mid-read, reconnect paired Mac, submit result twice (dropped-ack replay).
    mac_client.close().await;
    drop(local_client);
    endpoint.close().await;
    accept.abort();
    daemon.host.wind_down(Duration::from_secs(2)).await;
    drop(daemon);

    let (daemon, endpoint, accept, addr) = boot_vps().await;
    let (mut mac_client, _) = PairedClient::connect(&endpoint, &addr, &mac_key).await;
    let delivery = json!({
        "assistantId": assistant_id,
        "hostId": "mac-1",
        "grantId": "approved-folder-p4-1",
        "request": {
            "kind": "result",
            "taskId": reserved["taskId"],
            "attemptId": reserved["attemptId"],
            "actionId": reserved["actionId"],
            "outcome": {"kind": "text", "text": "Invoice 501: USD 116.71"}
        }
    });
    assert_eq!(
        mac_client
            .call_ok("personal_machine_service", delivery.clone())
            .await["kind"],
        "accepted"
    );
    // Replay the exact same result after a dropped acknowledgment: idempotent, no duplicate run.
    assert_eq!(
        mac_client
            .call_ok("personal_machine_service", delivery)
            .await["kind"],
        "accepted"
    );
    let reconciled = wait_for("merged draft after Mac invoice delivery", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        let goal = a.tasks.iter().find(|t| t.kind == TaskKind::Goal)?;
        (goal.status == TaskStatus::Done).then_some(a)
    })
    .await;
    assert_eq!(
        reconciled
            .messages
            .iter()
            .filter(|m| m.text.contains("$116.71"))
            .count(),
        1
    );
    assert_eq!(
        reconciled
            .tasks
            .iter()
            .find(|t| t.id == quote_task.id)
            .unwrap()
            .receipts
            .len(),
        1,
        "already completed server quote step must not repeat"
    );
    assert_eq!(
        reconciled
            .tasks
            .iter()
            .find(|t| t.id == invoice_task.id)
            .unwrap()
            .receipts
            .len(),
        1
    );
    assert!(prompts
        .lock()
        .unwrap()
        .iter()
        .any(|p| p.contains("USD 150.00") && p.contains("USD 116.71")));

    // Revoking the folder grant cancels a waiting Mac step and leaves VPS chat working.
    mac_client
        .call_ok(
            "personal_send",
            json!({"assistantId": assistant_id, "requestId": "p4-revoke-target", "text": "Read later.txt on my Mac."}),
        )
        .await;
    let second_inv = wait_for("second Mac task decision", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        a.tasks
            .iter()
            .find(|t| t.id != invoice_task.id && t.operation.as_ref().is_some_and(|op| op.tool == "machine.read"))
            .cloned()
    })
    .await;
    let sd = second_inv.decision.as_ref().unwrap();
    mac_client
        .call_ok(
            "personal_decide",
            json!({
                "assistantId": assistant_id,
                "requestId": "approve-second",
                "decisionId": sd.id,
                "paramsHash": sd.params_hash,
                "approve": true
            }),
        )
        .await;
    wait_for("second Mac task waiting", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        (a.tasks.iter().find(|t| t.id == second_inv.id)?.status == TaskStatus::Waiting).then_some(())
    })
    .await;
    assert_eq!(
        mac_client
            .call_ok(
                "personal_machine_service",
                json!({
                    "assistantId": assistant_id,
                    "hostId": "mac-1",
                    "grantId": "approved-folder-p4-1",
                    "request": {"kind": "revoke"}
                }),
            )
            .await["kind"],
        "accepted"
    );
    let after_revoke = daemon.host.personal_get(&assistant_id).unwrap();
    let cancelled = after_revoke
        .tasks
        .iter()
        .find(|t| t.id == second_inv.id)
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert!(cancelled
        .last_update
        .as_deref()
        .unwrap_or_default()
        .contains("Folder access was removed"));

    // Normal VPS chat continues working after Mac bridge stops.
    mac_client
        .call_ok(
            "personal_send",
            json!({"assistantId": assistant_id, "requestId": "p4-after-revoke", "text": "Still working?"}),
        )
        .await;
    wait_for("VPS chat reply after Mac revoked", || {
        let a = daemon.host.personal_get(&assistant_id).ok()?;
        a.messages
            .iter()
            .any(|m| m.text.contains("VPS chat still works"))
            .then_some(())
    })
    .await;

    mac_client.close().await;
    endpoint.close().await;
    accept.abort();
    model_server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn phase6_paired_owner_transfer_full_roundtrip_and_rollback_over_daemon_ipc() {
    let dir = temp_dir("alfred-p6");
    let src_data = dir.0.join("src");
    let dst_data = dir.0.join("dst");
    let src_folder = dir.0.join("src-folder");
    let dst_folder = dir.0.join("dst-folder");
    for d in [&src_data, &dst_data, &src_folder, &dst_folder] {
        std::fs::create_dir_all(d).unwrap();
    }

    let src_key = remote::key(&src_data).unwrap();
    let dst_key = remote::key(&dst_data).unwrap();
    let client_key = SecretKey::generate();
    let stranger_key = SecretKey::generate();

    let src_paths = HostPaths {
        data: src_data.clone(),
        downloads: None,
    };
    let dst_paths = HostPaths {
        data: dst_data.clone(),
        downloads: None,
    };
    let src_host = isolated_host_assuming_verified_ui(src_paths.clone(), tokio::runtime::Handle::current());
    let dst_host = isolated_host_assuming_verified_ui(dst_paths.clone(), tokio::runtime::Handle::current());
    let src_daemon = Arc::new(Daemon::for_harness(src_host, &src_paths).unwrap());
    let dst_daemon = Arc::new(Daemon::for_harness(dst_host, &dst_paths).unwrap());
    src_daemon.host.start_personal_worker().unwrap();
    dst_daemon.host.start_personal_worker().unwrap();

    let dst_endpoint = remote::bind(dst_key.clone(), None, 0).await.unwrap();
    let dst_accept = tokio::spawn(remote::accept(dst_daemon.clone(), dst_endpoint.clone()));
    let dst_port = dst_endpoint
        .bound_sockets()
        .iter()
        .map(|a| a.port())
        .find(|p| *p != 0)
        .unwrap();
    let dst_addr = format!("127.0.0.1:{dst_port}");

    let p6_replies = Arc::new(Mutex::new(VecDeque::from([
        json!({"reply": "Hi from Mac"}),
        json!({
            "reply": "I can run that hourly check.",
            "schedule": {
                "goal": "Hourly status check",
                "argv": ["echo", "PRIVATE_COMMAND"],
                "everyMinutes": 60
            }
        }),
        json!({"reply": "Reply from VPS"}),
        json!({"reply": "Back on Mac reply"}),
    ])));
    let p6_prompts = Arc::new(Mutex::new(Vec::new()));
    let (p6_base_url, p6_model_server) = start_fixture_model(p6_replies, p6_prompts).await;

    let profile = json!({
        "id": "pa",
        "display_name": "Alfred",
        "access": "ask",
        "backend": {"kind": "open_ai_compatible", "base_url": p6_base_url, "model": "fixture-text"}
    });
    let src_asst = src_daemon
        .host
        .personal_create(
            serde_json::from_value(json!({
                "name": "Alfred",
                "folder": src_folder,
                "style": "",
                "profile": profile,
                "workspaceVersion": 4
            }))
            .unwrap(),
        )
        .unwrap();
    let dst_profile_asst = dst_daemon
        .host
        .personal_create(
            serde_json::from_value(json!({
                "name": "Server Profile",
                "folder": dst_folder,
                "style": "",
                "profile": profile,
                "workspaceVersion": 4
            }))
            .unwrap(),
        )
        .unwrap();

    // Seed synthetic history, active memory, forgotten memory, and an active command schedule via real APIs.
    src_daemon.host.personal_memory_add(&src_asst.id, "PRIVATE_FORGOTTEN").unwrap();
    src_daemon.host.personal_memory_forget(&src_asst.id, "f-1").unwrap();
    src_daemon.host.personal_memory_add(&src_asst.id, "Keep concise answers").unwrap();
    {
        let (mut seed_client, _) = LocalClient::connect(&src_daemon, Trust::Local).await;
        seed_client
            .call_ok(
                "personal_send",
                json!({"assistantId": src_asst.id, "requestId": "seed-mac", "text": "Hello from Mac"}),
            )
            .await;
        wait_for("initial Mac turn settled before transfer", || {
            let a = src_daemon.host.personal_get(&src_asst.id).ok()?;
            (a.events.iter().any(|e| e.request_id == "seed-mac" && e.state == apex_host::personal::EventState::Done)
                && a.messages.iter().any(|m| m.text == "Hi from Mac"))
                .then_some(())
        })
        .await;
        seed_client
            .call_ok(
                "personal_send",
                json!({"assistantId": src_asst.id, "requestId": "seed-sched", "text": "Run hourly status check every 60 minutes."}),
            )
            .await;
        let sched = wait_for("proposed schedule before transfer", || {
            let a = src_daemon.host.personal_get(&src_asst.id).ok()?;
            a.schedules.first().filter(|s| s.decision.is_some()).cloned()
        })
        .await;
        let decision = sched.decision.as_ref().unwrap();
        seed_client
            .call_ok(
                "personal_decide",
                json!({
                    "assistantId": src_asst.id,
                    "requestId": "approve-seed-sched",
                    "decisionId": decision.id,
                    "paramsHash": decision.params_hash,
                    "approve": true
                }),
            )
            .await;
        wait_for("active schedule on source before transfer", || {
            let a = src_daemon.host.personal_get(&src_asst.id).ok()?;
            a.schedules
                .iter()
                .any(|s| s.id == sched.id && s.status == ScheduleStatus::Active)
                .then_some(())
        })
        .await;
    }
    let src_seeded = src_daemon.host.personal_get(&src_asst.id).unwrap();
    assert!(!src_seeded.allowed_folders.is_empty(), "source must hold a local folder grant before transfer");
    assert_eq!(src_seeded.schedules.len(), 1);
    assert_eq!(src_seeded.schedules[0].status, ScheduleStatus::Active);

    // Pair the authorized desktop client and a second unrelated device to destination.
    PairedClient::pair(&dst_daemon, &dst_endpoint, &dst_addr, &client_key, "Authorized Desktop").await;
    PairedClient::pair(&dst_daemon, &dst_endpoint, &dst_addr, &stranger_key, "Other Device").await;

    // 1. Default-off: before enabling route, neither daemon exposes transfer capabilities or accepts inspect.
    let (mut src_local, src_welcome_off) = LocalClient::connect(&src_daemon, Trust::Local).await;
    assert!(!src_welcome_off["ok"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("alfred_owner_transfer_v1")));
    assert_eq!(
        src_local
            .raw_call("personal_transfer", json!({"request": {"step": "inspect"}}))
            .await["err"],
        "This connection is not authorized to move Alfred."
    );
    let (dst_paired_off, dst_welcome_off) =
        PairedClient::connect(&dst_endpoint, &dst_addr, &client_key).await;
    assert!(!dst_welcome_off["ok"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("alfred_owner_transfer_v1")));
    dst_paired_off.close().await;
    drop(src_local);

    // 2. Enable matching route on both daemons with real Ed25519 signing/verification.
    let route = Route {
        controller: None,
        source_host_id: src_daemon.host_id.clone(),
        source_endpoint_id: src_key.public().to_string(),
        source_assistant_id: src_asst.id.clone(),
        destination_host_id: dst_daemon.host_id.clone(),
        destination_endpoint_id: dst_key.public().to_string(),
        profile_assistant_id: dst_profile_asst.id.clone(),
        client_endpoint_id: client_key.public().to_string(),
    };
    src_daemon
        .host
        .enable_owner_transfer(
            Role::Source,
            route.clone(),
            Arc::new(PeerIdentity {
                local: src_key.clone(),
                peer: dst_key.public(),
            }),
            256 * 1024,
        )
        .unwrap();
    dst_daemon
        .host
        .enable_owner_transfer(
            Role::Destination,
            route.clone(),
            Arc::new(PeerIdentity {
                local: dst_key.clone(),
                peer: src_key.public(),
            }),
            256 * 1024,
        )
        .unwrap();

    // Authorized sessions advertise both capabilities; unauthorized device does not.
    let (mut src_local, src_welcome) = LocalClient::connect(&src_daemon, Trust::Local).await;
    let (mut dst_paired, dst_welcome) =
        PairedClient::connect(&dst_endpoint, &dst_addr, &client_key).await;
    let (mut stranger, stranger_welcome) =
        PairedClient::connect(&dst_endpoint, &dst_addr, &stranger_key).await;
    for welcome in [&src_welcome, &dst_welcome] {
        let caps = welcome["ok"]["capabilities"].as_array().unwrap();
        assert!(caps.contains(&json!("alfred_owner_transfer_v1")));
        assert!(caps.contains(&json!("alfred_return_preview_v1")));
    }
    assert!(!stranger_welcome["ok"]["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("alfred_owner_transfer_v1")));
    assert_eq!(
        stranger
            .raw_call(
                "personal_transfer",
                json!({"expectedHostId": dst_daemon.host_id, "request": {"step": "inspect"}}),
            )
            .await["err"],
        "This connection is not authorized to move Alfred."
    );
    stranger.close().await;

    let dst_host_id = dst_daemon.host_id.clone();

    // 3. Rollback rehearsal: offer -> stage -> release staged copy + discard on source -> source stays writable.
    let dst_inspect = dst_paired
        .call_ok(
            "personal_transfer",
            json!({"expectedHostId": dst_host_id, "request": {"step": "inspect"}}),
        )
        .await;
    let src_inspect = src_local
        .call_ok("personal_transfer", json!({"request": {"step": "inspect"}}))
        .await;
    let offered = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "offer",
                    "ready": dst_inspect["ready"],
                    "approval": src_inspect["approval"],
                    "confirmCopy": true,
                    "files": []
                }
            }),
        )
        .await;
    assert_eq!(offered["approval"]["phase"], "offered");
    let proof_body = offered["proof"]["body"].as_str().unwrap();
    assert!(!proof_body.contains("PRIVATE_FORGOTTEN"));
    assert!(!proof_body.contains("PRIVATE_COMMAND"));
    let staged = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "stage",
                    "offer": offered["proof"],
                    "approval": dst_inspect["approval"]
                }
            }),
        )
        .await;
    assert_eq!(staged["approval"]["phase"], "staged");
    let released_stage = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "release",
                    "approval": staged["approval"],
                    "confirmReadOnly": true
                }
            }),
        )
        .await;
    assert_eq!(released_stage["approval"]["phase"], "released");
    let discarded = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "discard",
                    "approval": offered["approval"]
                }
            }),
        )
        .await;
    assert_eq!(discarded["approval"]["phase"], "discarded");

    // 4. Full round-trip over daemon IPC: offer -> stage -> freeze -> activate -> return -> release -> restore.
    let dst_inspect = dst_paired
        .call_ok(
            "personal_transfer",
            json!({"expectedHostId": dst_host_id, "request": {"step": "inspect"}}),
        )
        .await;
    let src_inspect = src_local
        .call_ok("personal_transfer", json!({"request": {"step": "inspect"}}))
        .await;
    let offered = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "offer",
                    "ready": dst_inspect["ready"],
                    "approval": src_inspect["approval"],
                    "confirmCopy": true,
                    "files": []
                }
            }),
        )
        .await;
    let staged = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "stage",
                    "offer": offered["proof"],
                    "approval": dst_inspect["approval"]
                }
            }),
        )
        .await;
    let frozen = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "freeze",
                    "staged": staged["proof"],
                    "approval": offered["approval"],
                    "confirmReadOnly": true
                }
            }),
        )
        .await;
    assert_eq!(frozen["approval"]["phase"], "frozen");

    // Single-writer check: queued old phone write on frozen source MUST be rejected!
    let frozen_send = src_local
        .raw_call(
            "personal_send_checked",
            json!({
                "assistantId": src_asst.id,
                "expectedHostId": src_daemon.host_id,
                "afterEvent": 0,
                "requestId": "old-phone-queued",
                "text": "Should fail while frozen"
            }),
        )
        .await;
    assert!(
        frozen_send.get("err").is_some(),
        "frozen source must reject writes: {frozen_send}"
    );

    // Activate destination over paired IPC and inspect permissions, memories, and schedules.
    let activated = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "activate",
                    "frozen": frozen["proof"],
                    "approval": staged["approval"],
                    "confirmProvider": true,
                    "confirmNewAccess": true
                }
            }),
        )
        .await;
    assert_eq!(activated["approval"]["phase"], "active");
    let moved_id = activated["targetId"].as_str().unwrap().to_owned();
    assert_ne!(moved_id, dst_profile_asst.id);

    let moved = dst_daemon.host.personal_get(&moved_id).unwrap();
    assert!(moved.allowed_folders.is_empty(), "destination must not inherit local folder grants");
    assert!(moved.schedules.is_empty(), "active command schedules must move as history only, not active");
    assert!(!serde_json::to_string(&moved).unwrap().contains("PRIVATE_FORGOTTEN"));
    assert!(serde_json::to_string(&moved).unwrap().contains("Keep concise answers"));

    // Record a real live conversation turn on the active destination owner via paired IPC!
    dst_paired
        .call_ok(
            "personal_send_checked",
            json!({
                "assistantId": moved_id,
                "expectedHostId": dst_host_id,
                "afterEvent": moved.counters.event,
                "requestId": "dst-live-turn",
                "text": "Hello on VPS"
            }),
        )
        .await;
    wait_for("destination live turn settled before return", || {
        let a = dst_daemon.host.personal_get(&moved_id).ok()?;
        (a.events.iter().any(|e| e.request_id == "dst-live-turn" && e.state == apex_host::personal::EventState::Done)
            && a.messages.iter().any(|m| m.text == "Reply from VPS"))
            .then_some(())
    })
    .await;

    // Return path: prepareReturn -> acceptPiece -> checkReturn -> release -> restore.
    let dst_active = dst_paired
        .call_ok(
            "personal_transfer",
            json!({"expectedHostId": dst_host_id, "request": {"step": "inspect"}}),
        )
        .await;
    let src_frozen = src_local
        .call_ok("personal_transfer", json!({"request": {"step": "inspect"}}))
        .await;
    let preview = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "prepareReturn",
                    "approval": dst_active["approval"],
                    "files": []
                }
            }),
        )
        .await["proof"]
        .clone();
    let count = preview["count"].as_u64().unwrap() as usize;
    assert!(count >= 1);
    for index in 0..count {
        let part = dst_paired
            .call_ok(
                "personal_transfer",
                json!({
                    "expectedHostId": dst_host_id,
                    "request": {
                        "step": "prepareReturn",
                        "approval": dst_active["approval"],
                        "files": [],
                        "index": index
                    }
                }),
            )
            .await["proof"]
            .clone();
        let accepted_piece = src_local
            .call_ok(
                "personal_transfer",
                json!({
                    "request": {
                        "step": "acceptPiece",
                        "approval": src_frozen["approval"],
                        "index": index,
                        "proof": part
                    }
                }),
            )
            .await;
        assert_eq!(accepted_piece["received"], json!(index + 1));
    }
    let checked = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "checkReturn",
                    "approval": src_frozen["approval"],
                    "preview": preview
                }
            }),
        )
        .await;
    let accepted_return = checked["acceptedReturn"].as_str().unwrap().to_owned();
    let released = dst_paired
        .call_ok(
            "personal_transfer",
            json!({
                "expectedHostId": dst_host_id,
                "request": {
                    "step": "release",
                    "approval": dst_active["approval"],
                    "acceptedReturn": accepted_return,
                    "files": [],
                    "confirmReadOnly": true
                }
            }),
        )
        .await;
    assert_eq!(released["approval"]["phase"], "released");

    // Destination is now read-only; writes must fail there while source restores.
    let dst_write_after_release = dst_paired
        .raw_call(
            "personal_send_checked",
            json!({
                "assistantId": moved_id,
                "expectedHostId": dst_host_id,
                "afterEvent": 0,
                "requestId": "late-dst-send",
                "text": "Should fail after release"
            }),
        )
        .await;
    assert!(
        dst_write_after_release.get("err").is_some(),
        "released destination must reject writes: {dst_write_after_release}"
    );

    let restored = src_local
        .call_ok(
            "personal_transfer",
            json!({
                "request": {
                    "step": "restore",
                    "approval": src_frozen["approval"],
                    "released": released["proof"],
                    "confirmRestore": true
                }
            }),
        )
        .await;
    assert_eq!(restored["approval"]["phase"], "restored");

    let returned = src_daemon.host.personal_get(&src_asst.id).unwrap();
    assert!(returned.messages.iter().any(|m| m.text == "Hello from Mac"));
    assert!(returned.messages.iter().any(|m| m.text == "Reply from VPS"));
    assert!(!serde_json::to_string(&returned).unwrap().contains("PRIVATE_FORGOTTEN"));
    assert_eq!(returned.schedules.len(), 1, "original schedule history must return on restore");
    assert_eq!(returned.schedules[0].status, ScheduleStatus::Proposed);
    assert!(returned.schedules[0].paused && returned.schedules[0].decision.is_none());
    // Source is writable again!
    let writable = src_local
        .call_ok(
            "personal_send_checked",
            json!({
                "assistantId": src_asst.id,
                "expectedHostId": src_daemon.host_id,
                "afterEvent": returned.counters.event,
                "requestId": "after-restore",
                "text": "Back on Mac"
            }),
        )
        .await;
    assert_eq!(writable["duplicate"], false);

    dst_paired.close().await;
    dst_endpoint.close().await;
    dst_accept.abort();
    src_daemon.host.wind_down(Duration::from_secs(2)).await;
    dst_daemon.host.wind_down(Duration::from_secs(2)).await;
    p6_model_server.abort();
}
