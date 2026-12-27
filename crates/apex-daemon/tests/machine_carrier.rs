#![cfg(feature = "remote")]
//! Real loopback tests for the daemon machine carrier and `Trust::Machine` transport.
//! Every test runs strictly on `127.0.0.1` with temporary folders, `direct only`, and
//! short injected timings — never reaching the internet, VPS, Mac, or installed Apex Deck.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use apex_daemon::machine_carrier::{
    detect_sleep_wake, CarrierConfig, CarrierTiming, MachineCarrier,
};
use apex_daemon::pairing::invites::HostInfo;
use apex_daemon::pairing::{self, Invite, Transcript};
use apex_daemon::protocol::{self, Daemon, PROTOCOL};
use apex_daemon::remote::{self, close};
use apex_host::assistant_tasks::{TaskMode, TaskStatus};
use apex_host::events::HostEvent;
use apex_host::lock::DataLock;
use apex_host::personal::{OutsideSource, PersonalAssistant};
use apex_host::personal_remote::{
    LinkKeyInfo, MachineSyncReport, RemoteInboxDisposition, RemoteJob, RemoteJobState,
    MACHINE_ONLINE_WINDOW_MS,
};
use apex_host::personal_settings::{AllowedRemoteProject, RemoteProjectTools};
use apex_host::personal_workspace::ProjectRef;
use apex_host::test_support::{
    host_id, init_git_repo, isolated_host_assuming_verified_ui, list_assistant_tasks,
    protected_fixture_path, queue_remote_job, room_count, room_read_count, save_test_room,
};
use apex_host::HostPaths;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine as _};
use futures::{SinkExt, StreamExt};
use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use serde_json::{json, Value};
use tokio::task::JoinHandle;

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempHost {
    root: PathBuf,
    data: PathBuf,
    daemon: Arc<Daemon>,
}

impl Drop for TempHost {
    fn drop(&mut self) {
        self.daemon.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TempHost {
    fn new(local_id: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "apex-carrier-{local_id}-{}-{n}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("host-id"), local_id).unwrap();
        let paths = HostPaths {
            data: data.clone(),
            downloads: None,
        };
        let host =
            isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
        let daemon = Arc::new(Daemon::for_harness(host, &paths).unwrap());
        Self { root, data, daemon }
    }

    fn create_assistant(&self, name: &str, access: &str) -> PersonalAssistant {
        let folder = self.root.join(format!("alfred-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        self.daemon
            .host
            .personal_create(
                serde_json::from_value(json!({
                    "name": name,
                    "style": "Direct",
                    "folder": folder,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": name,
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": access,
                    }
                }))
                .unwrap(),
            )
            .unwrap()
    }

    fn save_workspace_and_worker(
        &self,
        workspace_id: &str,
        name: &str,
        folder: &str,
    ) -> ProjectRef {
        let dir = self.root.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.canonicalize().unwrap().to_string_lossy().into_owned();
        let local_id = host_id(&self.daemon.host).unwrap();
        let mut session = self
            .daemon
            .host
            .session_load()
            .unwrap()
            .unwrap_or_else(|| json!({ "version": 1, "workspaces": [], "profiles": [] }));
        session["workspaces"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "id": workspace_id, "hostId": local_id, "name": name, "path": cwd }));
        let profiles = session["profiles"].as_array_mut().unwrap();
        if !profiles.iter().any(|p| p["id"] == "jigga") {
            profiles.push(json!({
                "id": "jigga",
                "display_name": "Opussy",
                "persona": "",
                "access": "full",
                "backend": { "kind": "agent", "tool": "claude_code" },
            }));
        }
        self.daemon.host.session_save(session).unwrap();
        ProjectRef {
            host_id: local_id,
            workspace_id: workspace_id.into(),
            cwd,
        }
    }

    async fn start_remote(&self) -> (Endpoint, String, JoinHandle<()>) {
        let ep = remote::bind(remote::key(&self.data).unwrap(), None, 0)
            .await
            .unwrap();
        let port = ep
            .bound_sockets()
            .iter()
            .map(|a| a.port())
            .find(|p| *p != 0)
            .unwrap();
        let addr = format!("127.0.0.1:{port}");
        let accept = tokio::spawn(remote::accept(Arc::clone(&self.daemon), ep.clone()));
        (ep, addr, accept)
    }
}

fn fast_timing(clock: Option<Arc<dyn Fn() -> u64 + Send + Sync>>) -> CarrierTiming {
    CarrierTiming {
        sync_interval: Duration::from_millis(60),
        backoff_initial: Duration::from_millis(30),
        backoff_max: Duration::from_millis(120),
        superseded_wait: Duration::from_millis(180),
        rpc_timeout: Duration::from_secs(3),
        sleep_jump: Duration::from_secs(10),
        clock,
    }
}

fn local_endpoint_addr(server: &Endpoint) -> EndpointAddr {
    let port = server
        .bound_sockets()
        .iter()
        .map(|a| a.port())
        .find(|p| *p != 0)
        .unwrap();
    serde_json::from_value(json!({
        "id": server.id().to_string(),
        "addrs": [{ "Ip": format!("127.0.0.1:{port}") }]
    }))
    .unwrap()
}

fn link_pc_to_vps(
    vps: &TempHost,
    vps_ep: &Endpoint,
    vps_addr: &str,
    alfred_id: &str,
    pc: &TempHost,
    project: &ProjectRef,
    tools: RemoteProjectTools,
) -> LinkKeyInfo {
    let pc_host_id = host_id(&pc.daemon.host).unwrap();
    let vps_host_id = host_id(&vps.daemon.host).unwrap();
    let key = pc
        .daemon
        .host
        .personal_link_key(alfred_id, &vps_host_id)
        .unwrap();
    vps.daemon
        .host
        .personal_machine_link_with(
            alfred_id,
            &pc_host_id,
            "PC",
            &project.cwd,
            Some(&key.link_id),
            Some(&key.public_id),
            Some("windows"),
        )
        .unwrap();
    let allow_folder = pc.root.join("allow-folder");
    std::fs::create_dir_all(&allow_folder).unwrap();
    pc.daemon
        .host
        .personal_machine_allow_with_link(
            alfred_id,
            &vps_host_id,
            &allow_folder.to_string_lossy(),
            Some(&key.link_id),
            Some(&vps_ep.id().to_string()),
            vec![vps_addr.to_owned()],
        )
        .unwrap();
    pc.daemon
        .host
        .personal_remote_projects_set(
            alfred_id,
            &vps_host_id,
            &key.link_id,
            &[],
            vec![AllowedRemoteProject {
                workspace_id: project.workspace_id.clone(),
                cwd: project.cwd.clone(),
                tools,
                name: Some("apex-deck".into()),
            }],
        )
        .unwrap();
    key
}

fn queue_job(
    vps: &TempHost,
    alfred_id: &str,
    link_id: &str,
    job_id: &str,
    project: &ProjectRef,
) -> RemoteJob {
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    queue_remote_job(
        &vps.daemon.host,
        alfred_id,
        link_id,
        job_id,
        project,
        "Fix build",
        vec!["jigga".into()],
        TaskMode::Isolated,
        created_at,
    )
    .unwrap()
}

async fn wait_until<F>(timeout: Duration, mut pred: F)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    while !pred() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for condition"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct RawMachineClient {
    endpoint: Endpoint,
    connection: Connection,
    input: tokio_util::codec::FramedRead<iroh::endpoint::RecvStream, tokio_util::codec::LinesCodec>,
    output:
        tokio_util::codec::FramedWrite<iroh::endpoint::SendStream, tokio_util::codec::LinesCodec>,
}

impl RawMachineClient {
    async fn dial(secret: [u8; 32], server: &Endpoint) -> Self {
        let ep = remote::bind(SecretKey::from_bytes(&secret), None, 0)
            .await
            .unwrap();
        let conn = ep
            .connect(local_endpoint_addr(server), remote::ALPN)
            .await
            .unwrap();
        let (send, recv) = conn.open_bi().await.unwrap();
        let (input, output) = protocol::lines(recv, send);
        Self {
            endpoint: ep,
            connection: conn,
            input,
            output,
        }
    }

    async fn call(&mut self, frame: Value) -> Option<Value> {
        self.output.send(frame.to_string()).await.ok()?;
        let line = tokio::time::timeout(Duration::from_secs(5), self.input.next())
            .await
            .ok()??
            .ok()?;
        Some(serde_json::from_str(&line).unwrap())
    }

    async fn closed_code(&self) -> Option<u32> {
        match tokio::time::timeout(Duration::from_secs(5), self.connection.closed())
            .await
            .expect("connection closed in time")
        {
            ConnectionError::ApplicationClosed(c) => Some(c.error_code.into_inner() as u32),
            _ => None,
        }
    }

    async fn close(self) {
        self.connection.close(0u32.into(), b"bye");
        self.endpoint.close().await;
    }
}

async fn closed_with(connection: &Connection) -> (u32, String) {
    match tokio::time::timeout(Duration::from_secs(5), connection.closed()).await {
        Ok(ConnectionError::ApplicationClosed(c)) => (
            u32::try_from(c.error_code.into_inner()).unwrap_or(u32::MAX),
            String::from_utf8_lossy(&c.reason).into_owned(),
        ),
        Ok(other) => (u32::MAX, other.to_string()),
        Err(_) => (u32::MAX, "still open".into()),
    }
}

async fn pair_claim_as(
    key: SecretKey,
    server: &Endpoint,
    invite: &Invite,
) -> (Value, (u32, String)) {
    let ep = remote::bind(key.clone(), None, 0).await.unwrap();
    let conn = ep
        .connect(local_endpoint_addr(server), remote::PAIR_ALPN)
        .await
        .unwrap();
    let (send, recv) = conn.accept_bi().await.unwrap();
    let (mut input, mut output) = protocol::lines_up_to(recv, send, 4096);
    let first: Value = serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
    let challenge: [u8; 32] = B64
        .decode(first["challenge"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let mut ekm = [0u8; 32];
    conn.export_keying_material(&mut ekm, remote::PAIR_EKM_LABEL, b"")
        .unwrap();
    let phone = *key.public().as_bytes();
    let host = *conn.remote_id().as_bytes();
    let transcript = Transcript {
        invitation: &invite.inv,
        challenge: &challenge,
        host: &host,
        phone: &phone,
        ekm: &ekm,
    };
    let proof = pairing::proof(&invite.secret, &transcript);
    output
        .send(
            json!({
                "invitation": B64.encode(invite.inv),
                "label": "CarrierImposter",
                "proof": B64.encode(proof),
            })
            .to_string(),
        )
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&input.next().await.unwrap().unwrap()).unwrap();
    let closed = closed_with(&conn).await;
    ep.close().await;
    (reply, closed)
}

/// Test 12: Older server without `personal_machine_threads_v1` -> nothing sent,
/// nothing changed locally, `"Update Deck on ..."` recorded, no fallback.
#[tokio::test(flavor = "multi_thread")]
async fn test_12_older_server_without_capability_changes_nothing_and_records_update_line() {
    let pc = TempHost::new("pc-old");
    let project = pc.save_workspace_and_worker("ws-1", "apex-deck", "apex-deck");
    let sync_calls = Arc::new(AtomicUsize::new(0));
    let sync_calls_server = Arc::clone(&sync_calls);

    // Mock older server on 127.0.0.1 answering `Welcome` WITHOUT `personal_machine_threads_v1`.
    let mock_server = remote::bind(SecretKey::generate(), None, 0).await.unwrap();
    let mock_port = mock_server
        .bound_sockets()
        .iter()
        .map(|a| a.port())
        .find(|p| *p != 0)
        .unwrap();
    let mock_addr = format!("127.0.0.1:{mock_port}");
    let mock_ep_id = mock_server.id().to_string();
    let server_task = tokio::spawn({
        let server = mock_server.clone();
        async move {
            while let Some(incoming) = server.accept().await {
                let Ok(conn) = incoming.await else {
                    continue;
                };
                let counter = Arc::clone(&sync_calls_server);
                tokio::spawn(async move {
                    let Ok((send, recv)) = conn.accept_bi().await else {
                        return;
                    };
                    let (mut input, mut output) = protocol::lines(recv, send);
                    while let Some(Ok(line)) = input.next().await {
                        let req: Value = serde_json::from_str(&line).unwrap_or_default();
                        let id = req["id"].clone();
                        if req["cmd"] == "hello" {
                            let welcome = json!({
                                "id": id,
                                "ok": {
                                    "host_id": "old-vps",
                                    "boot_id": "b1",
                                    "protocol": PROTOCOL,
                                    "max_frame_bytes": 1024 * 1024,
                                    "last_seq": 0,
                                    "resumed": false,
                                    "version": "0.8.0",
                                    "capabilities": ["personal_assistant"]
                                }
                            });
                            let _ = output.send(welcome.to_string()).await;
                        } else {
                            counter.fetch_add(1, Ordering::SeqCst);
                            let _ = output
                                .send(json!({ "id": id, "err": "unexpected command" }).to_string())
                                .await;
                        }
                    }
                });
            }
        }
    });

    let key = pc.daemon.host.personal_link_key("asst-old", "old-vps").unwrap();
    let allow_dir = pc.root.join("allow");
    std::fs::create_dir_all(&allow_dir).unwrap();
    pc.daemon
        .host
        .personal_machine_allow_with_link(
            "asst-old",
            "old-vps",
            &allow_dir.to_string_lossy(),
            Some(&key.link_id),
            Some(&mock_ep_id),
            vec![mock_addr],
        )
        .unwrap();
    pc.daemon
        .host
        .personal_remote_projects_set(
            "asst-old",
            "old-vps",
            &key.link_id,
            &[],
            vec![AllowedRemoteProject {
                workspace_id: project.workspace_id.clone(),
                cwd: project.cwd.clone(),
                tools: RemoteProjectTools::Full,
                name: Some("apex-deck".into()),
            }],
        )
        .unwrap();

    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );

    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .and_then(|s| s.update_required)
            .is_some()
    })
    .await;

    let status = carrier.link_status(&key.link_id).unwrap();
    assert_eq!(
        status.update_required.as_deref(),
        Some("Update Deck on old-vps")
    );
    assert_eq!(status.sync_passes, 0);
    assert_eq!(
        sync_calls.load(Ordering::SeqCst),
        0,
        "must send ZERO sync calls to older server"
    );
    assert!(pc.daemon.host.personal_remote_inbox().unwrap().jobs.is_empty());

    carrier.shutdown().await;
    server_task.abort();
    mock_server.close().await;
}

/// Test 13 (no-thread parts): A daemon with NO Deck window connected carries ticked projects,
/// receives a job, saves its durable Accepted inbox outcome (without creating any thread in Step 4),
/// reports Accepted back to Alfred, and delivers a queued Result receipt as outside text.
#[tokio::test(flavor = "multi_thread")]
async fn test_13_window_closed_daemon_carries_projects_jobs_and_receipts() {
    let vps = TempHost::new("vps-13");
    let pc = TempHost::new("pc-13");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-13", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Ask,
    );

    // Start carrier with ZERO Deck windows attached to either daemon.
    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );

    // Wait for PC's ticked project catalog to reach Alfred.
    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| {
                a.machines
                    .into_iter()
                    .find(|m| m.link_id.as_deref() == Some(key.link_id.as_str()))
            })
            .is_some_and(|m| {
                m.projects.len() == 1 && m.projects[0].workspace_id == project.workspace_id
            })
    })
    .await;

    // Queue a remote job on VPS.
    let job = queue_job(&vps, &alfred.id, &key.link_id, "job-13-1", &project);

    // Carrier fetches the job, validates & saves Accepted in personal-remote-inbox-v1.json,
    // and reports Accepted back to Alfred!
    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| a.remote_jobs.into_iter().find(|j| j.id == job.id))
            .is_some_and(|j| j.state == RemoteJobState::Accepted && j.accepted_at.is_some())
    })
    .await;

    let inbox = pc.daemon.host.personal_remote_inbox().unwrap();
    assert_eq!(inbox.jobs.len(), 1);
    assert_eq!(inbox.jobs[0].disposition, RemoteInboxDisposition::Accepted);
    assert_eq!(
        room_count(&pc.daemon.host).unwrap(),
        0,
        "Step 4 does not create threads"
    );

    // Queue a Result receipt via the Step 5 seam; carrier delivers it as OutsideSource::Report and confirms it.
    let accepted_at = inbox.jobs[0].accepted_at;
    pc.daemon
        .host
        .personal_remote_queue_receipt(
            &key.link_id,
            MachineSyncReport::Result {
                report_id: "res-13-1".into(),
                job_id: job.id.clone(),
                receipt_id: "run-13:done".into(),
                run_id: Some("run-13".into()),
                accepted_at,
                outcome: None,
                text: "Finished fixing build on PC.".into(),
            },
        )
        .unwrap();

    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .is_some_and(|a| {
                a.messages.iter().any(|m| {
                    m.text.contains("Finished fixing build on PC.")
                        && m.outside == Some(OutsideSource::Report)
                })
            })
            && pc
                .daemon
                .host
                .personal_remote_inbox()
                .unwrap()
                .pending_receipts
                .is_empty()
    })
    .await;

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 15: A second DataLock on the same data folder fails; of two connections on
/// one link, the newer closes the older with `close::SUPERSEDED` and only the newer stays.
#[tokio::test(flavor = "multi_thread")]
async fn test_15_single_daemon_lock_and_newer_connection_supersedes_older() {
    let vps = TempHost::new("vps-15");
    let pc = TempHost::new("pc-15");

    // 1. Second DataLock on the same folder is refused.
    let first_lock = DataLock::acquire(&pc.data, "first-daemon").unwrap();
    let second_lock = DataLock::acquire(&pc.data, "second-daemon");
    assert!(
        second_lock.is_err(),
        "second daemon on the same folder must fail DataLock"
    );
    drop(first_lock);

    // 2. Two connections on one link: newer closes older with close::SUPERSEDED, only newer stays.
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-15", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );
    let secret = pc
        .daemon
        .host
        .personal_link_secret(&key.link_id)
        .unwrap()
        .unwrap();

    let mut older = RawMachineClient::dial(secret, &vps_ep).await;
    let h1 = older
        .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": PROTOCOL } }))
        .await
        .unwrap();
    assert!(h1.get("ok").is_some(), "{h1}");

    let mut newer = RawMachineClient::dial(secret, &vps_ep).await;
    let h2 = newer
        .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": PROTOCOL } }))
        .await
        .unwrap();
    assert!(h2.get("ok").is_some(), "{h2}");

    // Older connection MUST be closed with close::SUPERSEDED!
    assert_eq!(older.closed_code().await, Some(close::SUPERSEDED));

    // Newer connection stays alive and completes sync cleanly.
    let sync_reply = newer
        .call(json!({ "id": 1, "cmd": "personal_machine_sync", "args": { "reports": [] } }))
        .await
        .unwrap();
    assert!(sync_reply.get("ok").is_some(), "{sync_reply}");

    // Also confirm carrier records close::SUPERSEDED when a newer connection takes over its link.
    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;
    let mut usurper = RawMachineClient::dial(secret, &vps_ep).await;
    let _ = usurper
        .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": PROTOCOL } }))
        .await;
    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.last_close_code == Some(close::SUPERSEDED))
    })
    .await;

    usurper.close().await;
    newer.close().await;
    older.close().await;
    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 17: Cut connection / stop carrier without goodbye -> offline after 20s (injected clock),
/// jobs wait while away, and after reconnect/sleep-wake each is received and accepted once.
#[tokio::test(flavor = "multi_thread")]
async fn test_17_cut_connection_offline_after_20s_and_reconnect_accepts_once() {
    // Sleep-wake clock jump detector sanity check.
    assert!(detect_sleep_wake(
        1_000,
        30_000,
        Duration::from_millis(50),
        Duration::from_secs(10)
    ));
    assert!(!detect_sleep_wake(
        1_000,
        1_100,
        Duration::from_millis(50),
        Duration::from_secs(10)
    ));

    let vps = TempHost::new("vps-17");
    let pc = TempHost::new("pc-17");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-17", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Ask,
    );

    let clock_ms = Arc::new(AtomicU64::new(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
    ));
    let clock_fn = {
        let c = Arc::clone(&clock_ms);
        Arc::new(move || c.load(Ordering::SeqCst))
    };

    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(Some(clock_fn.clone()))),
    );
    wait_until(Duration::from_secs(10), || {
        vps.daemon.host.machine_last_seen(&key.link_id).is_some()
    })
    .await;
    let seen = vps.daemon.host.machine_last_seen(&key.link_id).unwrap();
    assert!(vps.daemon.host.is_machine_online(&key.link_id, seen + 1_000));

    // Cut the carrier cleanly/abruptly without goodbye (drop/shutdown simulates sleep/sign-out).
    carrier.shutdown().await;
    // It may have checked in again between the look above and the cut.
    let seen = vps.daemon.host.machine_last_seen(&key.link_id).unwrap();

    // 20s later (injected timestamp, zero real sleep!): machine counts as offline.
    assert!(!vps
        .daemon
        .host
        .is_machine_online(&key.link_id, seen + MACHINE_ONLINE_WINDOW_MS));

    // Queue a job while PC is away: stays Waiting on Alfred's host!
    let job = queue_job(&vps, &alfred.id, &key.link_id, "job-17-away", &project);
    assert_eq!(
        vps.daemon.host.personal_get(&alfred.id).unwrap().remote_jobs[0].state,
        RemoteJobState::Waiting
    );

    // PC returns (reconnects): job is delivered and accepted exactly once!
    let carrier2 = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(Some(clock_fn))),
    );
    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| a.remote_jobs.into_iter().find(|j| j.id == job.id))
            .is_some_and(|j| j.state == RemoteJobState::Accepted)
    })
    .await;
    assert_eq!(pc.daemon.host.personal_remote_inbox().unwrap().jobs.len(), 1);

    carrier2.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 18a: `--local-only` starts no carrier, and starting with zero links spawns zero workers.
#[tokio::test(flavor = "multi_thread")]
async fn test_18a_local_only_starts_no_carrier_and_zero_links_spawn_zero_workers() {
    let pc = TempHost::new("pc-18a");

    assert!(MachineCarrier::start_if_enabled(
        Arc::clone(&pc.daemon),
        true,
        CarrierConfig::direct_only(fast_timing(None)),
    )
    .is_none());

    let carrier = MachineCarrier::start_if_enabled(
        Arc::clone(&pc.daemon),
        false,
        CarrierConfig::direct_only(fast_timing(None)),
    )
    .unwrap();
    assert!(
        carrier.active_links().is_empty(),
        "must spawn zero tasks when nothing is linked"
    );

    carrier.shutdown().await;
}

/// Test 18b: Live link additions start independent workers without restart, and disallowing A
/// deletes A's key and stops only A while sibling link B continues syncing unaffected.
#[tokio::test(flavor = "multi_thread")]
async fn test_18b_live_link_add_and_offline_disallow_isolates_siblings() {
    let vps = TempHost::new("vps-18b");
    let pc = TempHost::new("pc-18b");
    let alfred_a = vps.create_assistant("AlfredA", "full");
    let alfred_b = vps.create_assistant("AlfredB", "full");
    let project = pc.save_workspace_and_worker("ws-18b", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;

    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    assert!(carrier.active_links().is_empty());

    // Live link addition without restart: link A starts syncing automatically.
    let key_a = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred_a.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );
    wait_until(Duration::from_secs(10), || {
        carrier.active_links() == vec![key_a.link_id.clone()]
            && carrier
                .link_status(&key_a.link_id)
                .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;

    // Add second assistant link B live: both A and B run independently.
    let key_b = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred_b.id,
        &pc,
        &project,
        RemoteProjectTools::Ask,
    );
    wait_until(Duration::from_secs(10), || {
        carrier.active_links().len() == 2
            && carrier
                .link_status(&key_b.link_id)
                .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;

    // Disallowing A offline deletes A's key and stops ONLY A while B continues unaffected.
    let vps_host_id = host_id(&vps.daemon.host).unwrap();
    let passes_b_before = carrier.link_status(&key_b.link_id).unwrap().sync_passes;
    pc.daemon
        .host
        .personal_machine_disallow(&alfred_a.id, &vps_host_id)
        .unwrap();
    assert!(pc
        .daemon
        .host
        .personal_link_secret(&key_a.link_id)
        .unwrap()
        .is_none());
    assert!(pc
        .daemon
        .host
        .personal_link_secret(&key_b.link_id)
        .unwrap()
        .is_some());
    wait_until(Duration::from_secs(10), || {
        carrier.active_links() == vec![key_b.link_id.clone()]
            && carrier
                .link_status(&key_b.link_id)
                .is_some_and(|s| s.sync_passes > passes_b_before)
    })
    .await;

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 18c: Identity separation blocks adding or pairing a device whose id is a live carrier id.
#[tokio::test(flavor = "multi_thread")]
async fn test_18c_identity_separation_blocks_adding_or_pairing_live_carrier_id() {
    let vps = TempHost::new("vps-18c");
    let pc = TempHost::new("pc-18c");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-18c", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    assert!(
        vps.daemon
            .devices
            .add(&key.public_id, "FakePhone", false)
            .is_err(),
        "devices.add must refuse a live machine carrier id"
    );

    let invite = vps.daemon.invites.start(
        HostInfo {
            host: *vps_ep.id().as_bytes(),
            name: "VPS".into(),
            relay: apex_daemon::pairing::RELAY.into(),
            addrs: vec![vps_addr.clone()],
        },
        apex_daemon::devices::now_ms(),
    );
    let secret = pc
        .daemon
        .host
        .personal_link_secret(&key.link_id)
        .unwrap()
        .unwrap();
    let (pair_reply, pair_closed) =
        pair_claim_as(SecretKey::from_bytes(&secret), &vps_ep, &invite).await;
    assert!(
        pair_reply["err"].is_string(),
        "pairing must refuse a live machine carrier id: {pair_reply} {pair_closed:?}"
    );
    assert_eq!(pair_closed.0, close::PAIR_DENIED);
    let _ = vps.daemon.invites.cancel(&invite.inv);

    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 18d: A machine key can run only its own sync; every other command and unknown fields are
/// refused, and a report targeting another link's job is returned in `rejectedReportIds` without
/// mutating that other link's job or failing the sync (Fix 4).
// Guard (Fix 4): break by returning Err on cross-link report in `personal_machine_sync_verified_at`
// in crates/apex-host/src/personal_remote.rs (or applying a report without checking `j.link_id == link_id`).
#[tokio::test(flavor = "multi_thread")]
async fn test_18d_machine_key_allows_only_own_sync_and_rejects_cross_link_report() {
    let vps = TempHost::new("vps-18d");
    let pc = TempHost::new("pc-18d");
    let alfred_a = vps.create_assistant("AlfredA", "full");
    let alfred_b = vps.create_assistant("AlfredB", "full");
    let project = pc.save_workspace_and_worker("ws-18d", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key_a = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred_a.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );
    let key_b = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred_b.id,
        &pc,
        &project,
        RemoteProjectTools::Ask,
    );

    let secret_b = pc
        .daemon
        .host
        .personal_link_secret(&key_b.link_id)
        .unwrap()
        .unwrap();
    let mut raw_b = RawMachineClient::dial(secret_b, &vps_ep).await;
    let welcome = raw_b
        .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": PROTOCOL } }))
        .await
        .unwrap();
    assert!(welcome.get("ok").is_some(), "{welcome}");

    for (id, cmd, args) in [
        (1u64, "pty_list", json!({})),
        (2, "personal_list", json!({})),
        (3, "devices_list", json!({})),
        (4, "voice_server_status", json!({})),
        (5, "pair_start", json!({ "tier": "full", "threads": "all" })),
        (
            6,
            "personal_machine_sync",
            json!({ "linkId": key_b.link_id, "reports": [] }),
        ),
    ] {
        let reply = raw_b
            .call(json!({ "id": id, "cmd": cmd, "args": args }))
            .await
            .unwrap();
        assert!(
            reply["err"].is_string(),
            "machine key must refuse {cmd}: {reply}"
        );
    }

    // Cross-link job report over real iroh connection: rejected by id, never mutates link A's job!
    let job_a = queue_job(&vps, &alfred_a.id, &key_a.link_id, "job-a-secret", &project);
    let cross_reply = raw_b
        .call(json!({
            "id": 7,
            "cmd": "personal_machine_sync",
            "args": {
                "reports": [{
                    "kind": "result",
                    "reportId": "r-cross",
                    "jobId": job_a.id,
                    "receiptId": "rc-cross",
                    "text": "forged"
                }]
            }
        }))
        .await
        .unwrap();
    assert!(
        cross_reply.get("ok").is_some(),
        "Fix 4: bad report must not fail the whole sync: {cross_reply}"
    );
    assert_eq!(cross_reply["ok"]["rejectedReportIds"], json!(["r-cross"]));
    assert_eq!(cross_reply["ok"]["confirmedReportIds"], json!([]));
    let alfred_a_after = vps.daemon.host.personal_get(&alfred_a.id).unwrap();
    assert_eq!(alfred_a_after.remote_jobs[0].state, RemoteJobState::Waiting);
    assert!(!alfred_a_after
        .messages
        .iter()
        .any(|m| m.text.contains("forged")));

    raw_b.close().await;
    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 18e: Unlinking on Alfred's host immediately closes the live connection (`close::REVOKED`)
/// and blocks subsequent reconnection (`close::NOT_PAIRED`).
#[tokio::test(flavor = "multi_thread")]
async fn test_18e_unlink_closes_live_connection_with_revoked_and_blocks_reconnect() {
    let vps = TempHost::new("vps-18e");
    let pc = TempHost::new("pc-18e");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-18e", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    let secret = pc
        .daemon
        .host
        .personal_link_secret(&key.link_id)
        .unwrap()
        .unwrap();
    let mut raw = RawMachineClient::dial(secret, &vps_ep).await;
    let welcome = raw
        .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": PROTOCOL } }))
        .await
        .unwrap();
    assert!(welcome.get("ok").is_some(), "{welcome}");

    let pc_host_id = host_id(&pc.daemon.host).unwrap();
    vps.daemon
        .host
        .personal_machine_unlink(&alfred.id, &pc_host_id)
        .unwrap();
    assert_eq!(raw.closed_code().await, Some(close::REVOKED));
    raw.close().await;

    let recon_ep = remote::bind(SecretKey::from_bytes(&secret), None, 0)
        .await
        .unwrap();
    let recon_conn = recon_ep
        .connect(local_endpoint_addr(&vps_ep), remote::ALPN)
        .await
        .unwrap();
    let closed_recon = closed_with(&recon_conn).await;
    assert_eq!(
        closed_recon.0,
        close::NOT_PAIRED,
        "unlinked key must be refused: {closed_recon:?}"
    );
    recon_ep.close().await;

    vps_accept.abort();
    vps_ep.close().await;
}

/// Test 18f: A revoked paired device id cannot be linked as a carrier id and never falls through
/// to machine lookup; an unreadable `devices.json` refuses machine connections fail-closed.
#[tokio::test(flavor = "multi_thread")]
async fn test_18f_revoked_device_cannot_link_and_unreadable_devices_json_fails_closed() {
    let vps = TempHost::new("vps-18f");
    let pc = TempHost::new("pc-18f");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-18f", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );
    let secret = pc
        .daemon
        .host
        .personal_link_secret(&key.link_id)
        .unwrap()
        .unwrap();

    // Revoked paired device cannot be linked as a carrier id and is refused on connect.
    let revoked_key = SecretKey::generate();
    let revoked_id = revoked_key.public().to_string();
    vps.daemon
        .devices
        .add(&revoked_id, "OldPhone", false)
        .unwrap();
    vps.daemon.devices.revoke(&revoked_id).unwrap();
    assert!(vps
        .daemon
        .host
        .personal_machine_link_with(
            &alfred.id,
            "pc-revoked",
            "PC",
            &project.cwd,
            Some("link-revoked-dev"),
            Some(&revoked_id),
            Some("windows"),
        )
        .is_err());

    let rev_ep = remote::bind(revoked_key, None, 0).await.unwrap();
    let rev_conn = rev_ep
        .connect(local_endpoint_addr(&vps_ep), remote::ALPN)
        .await
        .unwrap();
    assert_eq!(closed_with(&rev_conn).await.0, close::NOT_PAIRED);
    rev_ep.close().await;

    // A LIVE link whose key is listed as revoked in devices.json is refused as well.
    // Guard: break by making `Devices::lookup_status` ignore revoked ids (devices.rs).
    let linked_id = SecretKey::from_bytes(&secret).public().to_string();
    vps_accept.abort();
    vps_ep.close().await;
    vps.daemon.host.shutdown();
    let registry_path = vps.data.join("devices.json");
    let mut registry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry_path).unwrap()).unwrap();
    let revoked_entry = registry.to_string().replace(&revoked_id, &linked_id);
    assert!(revoked_entry.contains(&linked_id));
    registry = serde_json::from_str(&revoked_entry).unwrap();
    std::fs::write(&registry_path, registry.to_string()).unwrap();
    let paths = HostPaths {
        data: vps.data.clone(),
        downloads: None,
    };
    let host = isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
    let daemon = Arc::new(Daemon::for_harness(host, &paths).unwrap());
    let vps_ep = remote::bind(remote::key(&vps.data).unwrap(), None, 0)
        .await
        .unwrap();
    let vps_accept = tokio::spawn(remote::accept(Arc::clone(&daemon), vps_ep.clone()));
    let listed_ep = remote::bind(SecretKey::from_bytes(&secret), None, 0)
        .await
        .unwrap();
    let listed_conn = listed_ep
        .connect(local_endpoint_addr(&vps_ep), remote::ALPN)
        .await
        .unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(5), closed_with(&listed_conn)).await;
    assert_eq!(
        refused.expect("a revoked key must be refused at once").0,
        close::NOT_PAIRED
    );
    listed_ep.close().await;

    // Shut down that daemon, corrupt devices.json, and restart a fresh Daemon on the
    // same data folder so Devices::open loads the corrupt registry and fails closed.
    vps_accept.abort();
    vps_ep.close().await;
    daemon.host.shutdown();

    std::fs::write(vps.data.join("devices.json"), b"{not valid json!!!").unwrap();
    let corrupt_paths = HostPaths {
        data: vps.data.clone(),
        downloads: None,
    };
    let corrupt_host = isolated_host_assuming_verified_ui(
        corrupt_paths.clone(),
        tokio::runtime::Handle::current(),
    );
    let corrupt_daemon = Arc::new(Daemon::for_harness(corrupt_host, &corrupt_paths).unwrap());
    let corrupt_vps_ep = remote::bind(remote::key(&vps.data).unwrap(), None, 0)
        .await
        .unwrap();
    let corrupt_accept = tokio::spawn(remote::accept(
        Arc::clone(&corrupt_daemon),
        corrupt_vps_ep.clone(),
    ));

    let client_ep = remote::bind(SecretKey::from_bytes(&secret), None, 0)
        .await
        .unwrap();
    let client_conn = client_ep
        .connect(local_endpoint_addr(&corrupt_vps_ep), remote::ALPN)
        .await
        .unwrap();
    let closed_corrupt = closed_with(&client_conn).await;
    assert_eq!(
        closed_corrupt.0,
        close::NOT_PAIRED,
        "unreadable devices.json must refuse machine connections fail-closed: {closed_corrupt:?}"
    );

    client_ep.close().await;
    corrupt_accept.abort();
    corrupt_vps_ep.close().await;
    corrupt_daemon.host.shutdown();
}

// Guard (Fix 1): break by returning `ConnEnd::Cancelled` on `personal_remote_outbox_at` error in
// `run_single_connection` or breaking on `Ok(Err(_))` from `personal_link_active_secret` in
// `run_link_worker` (crates/apex-daemon/src/machine_carrier.rs).
#[tokio::test(flavor = "multi_thread")]
async fn test_fix_1_transient_local_error_retries_with_backoff_and_recovers() {
    let vps = TempHost::new("vps-fix1-err");
    let pc = TempHost::new("pc-fix1-err");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-fix1-err", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;

    // 1. Corrupt the local inbox ledger temporarily: worker must NOT exit; once restored it resumes.
    let inbox_fixture = protected_fixture_path(&pc.data.join("saved-chats-v1").join("personal-remote-inbox-v1.json"));
    let saved_inbox = std::fs::read(&inbox_fixture).ok();
    std::fs::write(&inbox_fixture, b"{corrupt inbox json!!!").unwrap();

    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        carrier.active_links(),
        vec![key.link_id.clone()],
        "transient outbox error must keep the link worker retrying"
    );
    let passes_while_corrupt = carrier.link_status(&key.link_id).unwrap().sync_passes;

    match saved_inbox {
        Some(bytes) => std::fs::write(&inbox_fixture, bytes).unwrap(),
        None => {
            let _ = std::fs::remove_file(&inbox_fixture);
        }
    }
    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes > passes_while_corrupt)
    })
    .await;
    carrier.shutdown().await;

    // 2. Corrupt the local link-keys ledger across carrier start: worker must retry with backoff
    //    instead of dying on the first `personal_link_active_secret` error, and connect once fixed.
    let keys_fixture = protected_fixture_path(&pc.data.join("saved-chats-v1").join("personal-link-keys-v1.json"));
    let saved_keys = std::fs::read(&keys_fixture).unwrap();
    std::fs::write(&keys_fixture, b"{corrupt keys json!!!").unwrap();

    let carrier2 = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        carrier2.active_links(),
        vec![key.link_id.clone()],
        "transient key lookup error must keep the link worker retrying"
    );

    std::fs::write(&keys_fixture, saved_keys).unwrap();
    wait_until(Duration::from_secs(10), || {
        carrier2
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;

    carrier2.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

// Guard (Fix 1): break by removing `WorkerCleanupGuard` from `run_link_worker` in
// crates/apex-daemon/src/machine_carrier.rs.
#[tokio::test(flavor = "multi_thread")]
async fn test_fix_1_removed_key_ends_worker_and_cleans_up_links_entry() {
    let vps = TempHost::new("vps-fix1-gone");
    let pc = TempHost::new("pc-fix1-gone");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-fix1-gone", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let _key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    // Delete the link-keys ledger while leaving `personal-machine.json` intact so `reconcile`
    // spawns the worker and `personal_link_active_secret` cleanly returns `Ok(None)`.
    let keys_fixture = protected_fixture_path(&pc.data.join("saved-chats-v1").join("personal-link-keys-v1.json"));
    std::fs::remove_file(&keys_fixture).unwrap();

    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    wait_until(Duration::from_secs(10), || carrier.active_links().is_empty()).await;

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

// Guard (Fix 7): break by re-adding the `daemon.host.events().listen` wake-all listener in
// `MachineCarrier::start` (crates/apex-daemon/src/machine_carrier.rs).
#[tokio::test(flavor = "multi_thread")]
async fn test_fix_7_host_events_do_not_wake_links_while_inbox_change_wakes_immediately() {
    let vps = TempHost::new("vps-fix7");
    let pc = TempHost::new("pc-fix7");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-fix7", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );
    save_test_room(
        &pc.daemon.host,
        "room-fix7-1",
        Some(project.cwd.clone()),
        "Initial Thread",
    )
    .unwrap();

    let mut slow_interval = fast_timing(None);
    slow_interval.sync_interval = Duration::from_secs(30);
    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(slow_interval),
    );
    wait_until(Duration::from_secs(10), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes >= 1)
    })
    .await;

    // The first sync may be followed at once by another; wait until the link is quiet.
    let mut passes_before = carrier.link_status(&key.link_id).unwrap().sync_passes;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = carrier.link_status(&key.link_id).unwrap().sync_passes;
        if now == passes_before {
            break;
        }
        passes_before = now;
    }
    let reads_before = room_read_count(&pc.daemon.host);

    // Emit noisy host events and save a new room: must NOT wake the link or read rooms!
    pc.daemon.host.events().emit(HostEvent::AssistantTasksChanged {
        workspace_id: project.workspace_id.clone(),
        revision: 1,
    });
    pc.daemon.host.events().emit(HostEvent::ThreadCatalogChanged {});
    pc.daemon
        .host
        .events()
        .emit(HostEvent::SessionChanged(json!({ "version": 1 })));
    save_test_room(
        &pc.daemon.host,
        "room-fix7-2",
        Some(project.cwd.clone()),
        "Extra Thread",
    )
    .unwrap();

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        carrier.link_status(&key.link_id).unwrap().sync_passes,
        passes_before,
        "AssistantTasksChanged/ThreadCatalogChanged/SessionChanged must not wake links"
    );
    assert_eq!(
        room_read_count(&pc.daemon.host),
        reads_before,
        "host events must not trigger room reads"
    );

    // Queuing a report emits `LocalInboxChanged { link_id }` and wakes the link immediately!
    pc.daemon
        .host
        .personal_remote_queue_receipt(
            &key.link_id,
            MachineSyncReport::Result {
                report_id: "res-wake-7".into(),
                job_id: "job-wake-7".into(),
                receipt_id: "rc-wake-7".into(),
                run_id: None,
                accepted_at: None,
                outcome: None,
                text: "Immediate wake".into(),
            },
        )
        .unwrap();
    wait_until(Duration::from_secs(3), || {
        carrier
            .link_status(&key.link_id)
            .is_some_and(|s| s.sync_passes > passes_before)
    })
    .await;

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

fn add_carrier_worker(host: &apex_host::Host, id: &str, name: &str, access: &str, backend: Value) {
    let mut session = host
        .session_load()
        .unwrap()
        .unwrap_or_else(|| json!({ "version": 1, "workspaces": [], "profiles": [] }));
    session["profiles"].as_array_mut().unwrap().push(json!({
        "id": id,
        "display_name": name,
        "persona": "",
        "access": access,
        "backend": backend,
    }));
    host.session_save(session).unwrap();
}

fn start_carrier_blocking_http_worker() -> (
    String,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let entered_tx = Arc::new(std::sync::Mutex::new(Some(entered_tx)));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let release_rx = Arc::clone(&release_rx);
            let entered_tx = Arc::clone(&entered_tx);
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut data = Vec::new();
                let mut buf = [0u8; 4096];
                let (end, len) = loop {
                    let Ok(n) = stream.read(&mut buf) else { return };
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buf[..n]);
                    if let Some(at) = data.windows(4).position(|s| s == b"\r\n\r\n") {
                        let header = String::from_utf8_lossy(&data[..at]);
                        let len = header
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|s| s.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        break (at + 4, len);
                    }
                };
                while data.len() < end + len {
                    let Ok(n) = stream.read(&mut buf) else { return };
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buf[..n]);
                }
                let is_get = data.starts_with(b"GET ");
                if !is_get {
                    if let Some(tx) = entered_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    let _ = release_rx.lock().unwrap().recv();
                }
                let body = if is_get {
                    r#"{"data":[]}"#.to_owned()
                } else {
                    format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        json!({"choices":[{"delta":{"content":"Done"}}]})
                    )
                };
                let ct = if is_get {
                    "application/json"
                } else {
                    "text/event-stream"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (format!("http://127.0.0.1:{port}/v1"), entered_rx, release_tx)
}

// Guard (Test 13): break by removing the `host.personal_remote_process_inbox_at(apply_now)` call
// in `run_single_connection` in crates/apex-daemon/src/machine_carrier.rs.
#[tokio::test(flavor = "multi_thread")]
async fn test_13_step5_window_closed_daemon_runs_job_and_reports_status() {
    let vps = TempHost::new("vps-13-s5");
    let pc = TempHost::new("pc-13-s5");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-13-s5", "apex-deck", "apex-deck");
    init_git_repo(std::path::Path::new(&project.cwd)).unwrap();
    add_carrier_worker(
        &pc.daemon.host,
        "coder",
        "Coder",
        "ask",
        json!({ "kind": "scripted", "lines": ["Fixed build from background daemon."] }),
    );
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    // Zero Deck windows connected on either daemon.
    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| {
                a.machines
                    .into_iter()
                    .find(|m| m.link_id.as_deref() == Some(key.link_id.as_str()))
            })
            .is_some_and(|m| m.projects.len() == 1)
    })
    .await;

    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let job = queue_remote_job(
        &vps.daemon.host,
        &alfred.id,
        &key.link_id,
        "job-13-s5-run",
        &project,
        "Fix build cleanly",
        vec!["coder".into()],
        TaskMode::Isolated,
        created_at,
    )
    .unwrap();

    // Daemon takes the job, creates task + thread, runs it, and reports Settled back to VPS!
    wait_until(Duration::from_secs(60), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| a.remote_jobs.into_iter().find(|j| j.id == job.id))
            .is_some_and(|j| {
                j.state == RemoteJobState::Settled
                    && j.machine_status == Some(TaskStatus::ReadyForReview)
                    && j.machine_task_id.is_some()
                    && j.thread_id.is_some()
                    && j.run_id.is_some()
            })
    })
    .await;

    let pc_tasks = list_assistant_tasks(&pc.daemon.host).unwrap();
    assert_eq!(pc_tasks.len(), 1);
    assert_eq!(pc_tasks[0].status, TaskStatus::ReadyForReview);
    assert_eq!(pc_tasks[0].attempts.len(), 1);
    assert!(room_count(&pc.daemon.host).unwrap() >= 1);
    assert!(pc.daemon.host.personal_remote_inbox().unwrap().jobs[0].job.is_none());
    assert!(list_assistant_tasks(&vps.daemon.host).unwrap().is_empty());
    assert_eq!(room_count(&vps.daemon.host).unwrap(), 0);

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

// Guard (Test 16): break by removing `personal_remote_process_inbox_only_at` from
// `Host::redispatch_recovered_queued` in crates/apex-host/src/assistant_service.rs.
#[test]
fn test_16_stop_daemon_mid_job_and_start_second_daemon_reports_interrupted() {
    struct DirCleanup(PathBuf);
    impl Drop for DirCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let pc_root = std::env::temp_dir().join(format!(
        "apex-carrier-pc16-{}-{n}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _cleanup = DirCleanup(pc_root.clone());
    let pc_data = pc_root.join("data");
    std::fs::create_dir_all(&pc_data).unwrap();
    std::fs::write(pc_data.join("host-id"), "pc-16").unwrap();

    let (base_url, entered_rx, release_tx) = start_carrier_blocking_http_worker();

    let rt_vps = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let vps = rt_vps.block_on(async { TempHost::new("vps-16") });
    let alfred = vps.create_assistant("Alfred", "full");
    let (vps_ep, vps_addr, vps_accept) = rt_vps.block_on(vps.start_remote());

    // Start daemon 1 on its own Tokio runtime so shutting it down simulates a real daemon stop mid-job.
    let rt1 = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let pc_paths = HostPaths {
        data: pc_data.clone(),
        downloads: None,
    };
    let pc_host_1 = isolated_host_assuming_verified_ui(pc_paths.clone(), rt1.handle().clone());
    let pc_daemon_1 = Arc::new(Daemon::for_harness(pc_host_1, &pc_paths).unwrap());

    let proj_dir = pc_root.join("apex-deck");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let proj_cwd = proj_dir.canonicalize().unwrap().to_string_lossy().into_owned();
    let project = ProjectRef {
        host_id: "pc-16".into(),
        workspace_id: "ws-16".into(),
        cwd: proj_cwd.clone(),
    };
    pc_daemon_1
        .host
        .session_save(json!({
            "version": 1,
            "workspaces": [{ "id": "ws-16", "hostId": "pc-16", "name": "apex-deck", "path": proj_cwd }],
            "profiles": [
                {
                    "id": "slow",
                    "display_name": "Slow",
                    "persona": "",
                    "access": "read",
                    "backend": { "kind": "open_ai_compatible", "base_url": base_url, "model": "fixture" }
                },
                {
                    "id": "fast",
                    "display_name": "Fast",
                    "persona": "",
                    "access": "read",
                    "backend": { "kind": "scripted", "lines": ["Fast job done."] }
                }
            ]
        }))
        .unwrap();

    let vps_host_id = host_id(&vps.daemon.host).unwrap();
    let key = pc_daemon_1
        .host
        .personal_link_key(&alfred.id, &vps_host_id)
        .unwrap();
    vps.daemon
        .host
        .personal_machine_link_with(
            &alfred.id,
            "pc-16",
            "PC",
            &project.cwd,
            Some(&key.link_id),
            Some(&key.public_id),
            Some("windows"),
        )
        .unwrap();
    let allow_dir = pc_root.join("allow");
    std::fs::create_dir_all(&allow_dir).unwrap();
    pc_daemon_1
        .host
        .personal_machine_allow_with_link(
            &alfred.id,
            &vps_host_id,
            &allow_dir.to_string_lossy(),
            Some(&key.link_id),
            Some(&vps_ep.id().to_string()),
            vec![vps_addr.clone()],
        )
        .unwrap();
    pc_daemon_1
        .host
        .personal_remote_projects_set(
            &alfred.id,
            &vps_host_id,
            &key.link_id,
            &[],
            vec![AllowedRemoteProject {
                workspace_id: project.workspace_id.clone(),
                cwd: project.cwd.clone(),
                tools: RemoteProjectTools::Full,
                name: Some("apex-deck".into()),
            }],
        )
        .unwrap();

    let carrier_1 = rt1.block_on(async {
        MachineCarrier::start(
            Arc::clone(&pc_daemon_1),
            CarrierConfig::direct_only(fast_timing(None)),
        )
    });

    // Queue job 1 (ReadOnly with blocking HTTP worker) and wait until daemon 1 is actively running it.
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let job_1 = queue_remote_job(
        &vps.daemon.host,
        &alfred.id,
        &key.link_id,
        "job-16-running",
        &project,
        "Long read-only inspection",
        vec!["slow".into()],
        TaskMode::ReadOnly,
        now_ms,
    )
    .unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("worker HTTP request entered while daemon 1 is running");

    rt1.block_on(wait_until(Duration::from_secs(10), || {
        list_assistant_tasks(&pc_daemon_1.host)
            .ok()
            .is_some_and(|tasks| {
                tasks.len() == 1
                    && tasks[0].status == TaskStatus::Running
                    && tasks[0].attempts.len() == 1
                    && tasks[0].execution_thread_id.is_some()
            })
            && vps
                .daemon
                .host
                .personal_get(&alfred.id)
                .ok()
                .and_then(|a| a.remote_jobs.into_iter().find(|j| j.id == job_1.id))
                .is_some_and(|j| j.state == RemoteJobState::Accepted)
    }));

    // Stop carrier 1, then accept an unstarted job 2 into daemon 1's inbox (without starting it)
    // right before daemon 1 stops mid-job.
    rt1.block_on(carrier_1.shutdown());
    let now_ms2 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let job_2 = queue_remote_job(
        &vps.daemon.host,
        &alfred.id,
        &key.link_id,
        "job-16-unstarted",
        &project,
        "Follow-up inspection",
        vec!["fast".into()],
        TaskMode::ReadOnly,
        now_ms2,
    )
    .unwrap();
    let pass = pc_daemon_1
        .host
        .personal_remote_outbox_at(&key.link_id, &[], None, now_ms2)
        .unwrap();
    let sync_resp = vps
        .daemon
        .host
        .personal_machine_sync_verified_at(
            &key.link_id,
            &key.public_id,
            None,
            pass.request,
            now_ms2,
            |_| Ok(()),
        )
        .unwrap();
    let apply_out = pc_daemon_1
        .host
        .personal_remote_apply_at(&key.link_id, sync_resp, now_ms2)
        .unwrap();
    assert_eq!(apply_out.accepted_job_ids, vec![job_2.id.clone()]);

    // Abruptly stop daemon 1 mid-job without letting job 1 finish.
    drop(pc_daemon_1);
    rt1.shutdown_timeout(Duration::from_millis(100));
    drop(release_tx);

    // Start daemon 2 on the EXACT SAME data folder (<data>/saved-chats-v1).
    let rt2 = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let pc_host_2 = isolated_host_assuming_verified_ui(pc_paths.clone(), rt2.handle().clone());
    let pc_daemon_2 = Arc::new(Daemon::for_harness(pc_host_2, &pc_paths).unwrap());

    // Immediately after startup (before fresh sync): job 1 is Interrupted (1 run), job 2 is held!
    let recovered_tasks = list_assistant_tasks(&pc_daemon_2.host).unwrap();
    assert_eq!(recovered_tasks.len(), 1);
    assert_eq!(recovered_tasks[0].status, TaskStatus::Interrupted);
    assert_eq!(recovered_tasks[0].attempts.len(), 1);
    let inbox_boot2 = pc_daemon_2.host.personal_remote_inbox().unwrap();
    let j2_entry = inbox_boot2
        .jobs
        .iter()
        .find(|j| j.job_id == job_2.id)
        .unwrap();
    assert!(j2_entry.held_until_fresh_sync);

    let carrier_2 = rt2.block_on(async {
        MachineCarrier::start(
            Arc::clone(&pc_daemon_2),
            CarrierConfig::direct_only(fast_timing(None)),
        )
    });

    // Daemon 2 reports job 1 as Interrupted (never re-runs it) and runs job 2 ONCE after fresh sync!
    rt2.block_on(wait_until(Duration::from_secs(30), || {
        let Ok(a) = vps.daemon.host.personal_get(&alfred.id) else {
            return false;
        };
        let j1_ok = a.remote_jobs.iter().find(|j| j.id == job_1.id).is_some_and(|j| {
            j.state == RemoteJobState::Settled
                && j.machine_status == Some(TaskStatus::Interrupted)
                && j.thread_id.is_some()
                && j.run_id.is_some()
        });
        let j2_ok = a.remote_jobs.iter().find(|j| j.id == job_2.id).is_some_and(|j| {
            j.state == RemoteJobState::Settled
                && j.machine_status == Some(TaskStatus::ReadyForReview)
                && j.thread_id.is_some()
                && j.run_id.is_some()
        });
        j1_ok && j2_ok
    }));

    let final_tasks = list_assistant_tasks(&pc_daemon_2.host).unwrap();
    assert_eq!(final_tasks.len(), 2);
    let t1 = final_tasks
        .iter()
        .find(|t| t.result_data.as_ref().and_then(|d| d["requestId"].as_str()) == Some(&job_1.id))
        .unwrap();
    assert_eq!(t1.status, TaskStatus::Interrupted);
    assert_eq!(t1.attempts.len(), 1, "interrupted job must have 1 thread and 1 run");
    let t2 = final_tasks
        .iter()
        .find(|t| t.result_data.as_ref().and_then(|d| d["requestId"].as_str()) == Some(&job_2.id))
        .unwrap();
    assert_eq!(t2.status, TaskStatus::ReadyForReview);
    assert_eq!(t2.attempts.len(), 1, "unstarted accepted job must start once after fresh sync");

    rt2.block_on(carrier_2.shutdown());
    pc_daemon_2.host.shutdown();
    drop(pc_daemon_2);
    rt2.shutdown_timeout(Duration::from_secs(2));

    vps_accept.abort();
    rt_vps.block_on(vps_ep.close());
    drop(vps);
    rt_vps.shutdown_timeout(Duration::from_secs(2));
}

// Guard (Step 6 daemon carrier): break by removing
// `self.reconcile_remote_delegation_results(&tasks);` in
// `Host::reconcile_delegation_results` in crates/apex-host/src/assistant_delegation.rs.
#[tokio::test(flavor = "multi_thread")]
async fn test_17_step6_window_closed_daemon_delivers_result_to_alfred_chat_once() {
    let vps = TempHost::new("vps-17-s6");
    let pc = TempHost::new("pc-17-s6");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-17-s6", "apex-deck", "apex-deck");
    init_git_repo(std::path::Path::new(&project.cwd)).unwrap();
    add_carrier_worker(
        &pc.daemon.host,
        "coder",
        "Coder",
        "ask",
        json!({ "kind": "scripted", "lines": ["Built and verified headless."] }),
    );
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(
        &vps,
        &vps_ep,
        &vps_addr,
        &alfred.id,
        &pc,
        &project,
        RemoteProjectTools::Full,
    );

    // Zero Deck windows connected on either daemon.
    let carrier = MachineCarrier::start(
        Arc::clone(&pc.daemon),
        CarrierConfig::direct_only(fast_timing(None)),
    );
    wait_until(Duration::from_secs(10), || {
        vps.daemon
            .host
            .personal_get(&alfred.id)
            .ok()
            .and_then(|a| {
                a.machines
                    .into_iter()
                    .find(|m| m.link_id.as_deref() == Some(key.link_id.as_str()))
            })
            .is_some_and(|m| m.projects.len() == 1)
    })
    .await;

    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let job = queue_remote_job(
        &vps.daemon.host,
        &alfred.id,
        &key.link_id,
        "job-17-s6-result",
        &project,
        "Build and verify headless",
        vec!["coder".into()],
        TaskMode::Isolated,
        created_at,
    )
    .unwrap();

    // Daemon runs the job with no window connected and delivers the result text to Alfred's chat!
    wait_until(Duration::from_secs(60), || {
        let Ok(a) = vps.daemon.host.personal_get(&alfred.id) else {
            return false;
        };
        let settled = a
            .remote_jobs
            .iter()
            .find(|j| j.id == job.id)
            .is_some_and(|j| j.state == RemoteJobState::Settled);
        let has_result = a.messages.iter().any(|m| {
            m.kind == "result"
                && m.task_id.as_deref() == Some(job.id.as_str())
                && m.text.contains("From PC:")
                && m.text.contains("Built and verified headless.")
                && m.outside == Some(OutsideSource::Report)
        });
        settled && has_result
    })
    .await;

    // Wait past additional carrier syncs to prove the result arrives strictly ONCE.
    tokio::time::sleep(Duration::from_millis(350)).await;
    let alfred_final = vps.daemon.host.personal_get(&alfred.id).unwrap();
    let result_msgs: Vec<_> = alfred_final
        .messages
        .iter()
        .filter(|m| m.kind == "result" && m.task_id.as_deref() == Some(job.id.as_str()))
        .collect();
    assert_eq!(result_msgs.len(), 1, "result text must reach Alfred's chat exactly once");
    assert!(result_msgs[0].text.contains("From PC:"));
    assert!(result_msgs[0].text.contains("Built and verified headless."));
    assert_eq!(result_msgs[0].outside, Some(OutsideSource::Report));
    assert!(pc
        .daemon
        .host
        .personal_remote_inbox()
        .unwrap()
        .pending_receipts
        .is_empty());

    carrier.shutdown().await;
    vps_accept.abort();
    vps_ep.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_starts_by_itself_once_its_settings_can_be_read_again() {
    let vps = TempHost::new("vps-unread");
    let pc = TempHost::new("pc-unread");
    let alfred = vps.create_assistant("Alfred", "full");
    let project = pc.save_workspace_and_worker("ws-unread", "apex-deck", "apex-deck");
    let (vps_ep, vps_addr, vps_accept) = vps.start_remote().await;
    let key = link_pc_to_vps(&vps, &vps_ep, &vps_addr, &alfred.id, &pc, &project, RemoteProjectTools::Full);
    let (file, aside) = (pc.daemon.data.join("host-id"), pc.daemon.data.join("host-id.aside"));
    std::fs::rename(&file, &aside).unwrap();
    std::fs::create_dir(&file).unwrap();
    let carrier = MachineCarrier::start(Arc::clone(&pc.daemon), CarrierConfig::direct_only(fast_timing(None)));
    assert!(carrier.active_links().is_empty());
    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&aside, &file).unwrap();
    // No setting changes: it looks again by itself.
    wait_until(Duration::from_secs(15), || carrier.link_status(&key.link_id).is_some_and(|s| s.sync_passes >= 1)).await;
    carrier.shutdown().await;
    vps_accept.abort();
}
