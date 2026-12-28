#![cfg(feature = "remote")]
//! Desktop's actual stdio process pairs, reconnects, and verifies a real daemon.
use apex_daemon::{pairing::invites::HostInfo, protocol::Daemon, remote};
use apex_host::{test_support::isolated_host_assuming_verified_ui, HostPaths};
use iroh::SecretKey;
use serde_json::{json, Value};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

async fn event(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>, kind: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let line = lines.next_line().await.unwrap().expect("remote client stopped");
            let frame: Value = serde_json::from_str(&line).unwrap();
            if frame["type"] == kind { return frame; }
            assert_ne!(frame["type"], "closed", "transport closed: {frame}");
        }
    }).await.expect("remote client timed out")
}

async fn reply(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>, id: u64) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let line = event(lines, "line").await;
            let frame: Value = serde_json::from_str(line["line"].as_str().unwrap()).unwrap();
            if frame["id"] == id { return frame; }
        }
    }).await.expect("daemon reply timed out")
}

async fn closed(lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let line = lines.next_line().await.unwrap().expect("remote client stopped");
            let frame: Value = serde_json::from_str(&line).unwrap();
            if frame["type"] == "closed" { return frame; }
        }
    }).await.expect("remote client close timed out")
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_stdio_invitation_approval_reconnect_and_hello() {
    let folder = std::env::temp_dir().join(format!("desktop-pair-{}", SecretKey::generate().public()));
    std::fs::create_dir_all(&folder).unwrap();
    let paths = HostPaths { data: folder.clone(), downloads: None };
    let host = isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
    let daemon = Arc::new(Daemon::for_harness(host, &paths).unwrap());
    let endpoint = remote::bind(remote::key(&folder).unwrap(), None, 0).await.unwrap();
    let accept = tokio::spawn(remote::accept(daemon.clone(), endpoint.clone()));
    let port = endpoint.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
    let addr = format!("127.0.0.1:{port}");
    let invitation = daemon.invites.start(HostInfo { host: *endpoint.id().as_bytes(), name: "Studio".into(), relay: apex_pairing::RELAY.into(), addrs: vec![addr.clone()] }, apex_daemon::devices::now_ms());
    let key = SecretKey::generate();
    let spawn = || tokio::process::Command::new(env!("CARGO_BIN_EXE_apex-daemon"))
        .arg("remote-client").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true).spawn().unwrap();
    let mut pair = spawn();
    let mut input = pair.stdin.take().unwrap();
    let mut output = BufReader::new(pair.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n", json!({"op":"pair","key":key.to_bytes(),"link":invitation.to_link(),"label":"Test desktop"})).as_bytes()).await.unwrap();
    let claim = tokio::time::timeout(Duration::from_secs(15), daemon.invites.wait(&invitation.inv)).await.unwrap().unwrap();
    let shown = event(&mut output, "pairCode").await;
    assert_eq!(shown["code"], claim.code);
    assert_eq!(claim.label, "Test desktop");
    assert_eq!(claim.phone_id, key.public().to_string());
    let d = daemon.clone();
    let inv = invitation.inv;
    tokio::task::spawn_blocking(move || d.invites.approve(&inv, &claim.claim_id, &d.devices, apex_daemon::devices::now_ms())).await.unwrap().unwrap();
    let done = event(&mut output, "pairDone").await;
    assert_eq!(done["tier"], "full");
    assert_eq!(done["hostEndpointId"], endpoint.id().to_string());
    assert_eq!(done["relay"], apex_pairing::RELAY);
    drop(input);
    tokio::time::timeout(Duration::from_secs(10), pair.wait()).await.unwrap().unwrap();

    let mut connection = spawn();
    let mut input = connection.stdin.take().unwrap();
    let mut output = BufReader::new(connection.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n", json!({"op":"connect","key":key.to_bytes(),"hostEndpointId":endpoint.id().to_string(),"addrs":[addr],"relay":apex_pairing::RELAY})).as_bytes()).await.unwrap();
    event(&mut output, "opened").await;
    input.write_all(b"{\"id\":0,\"cmd\":\"hello\",\"args\":{\"protocol\":1}}\n").await.unwrap();
    let line = event(&mut output, "line").await;
    let welcome: Value = serde_json::from_str(line["line"].as_str().unwrap()).unwrap();
    assert_eq!(welcome["ok"]["host_id"], daemon.host_id);
    assert_eq!(done["hostId"], welcome["ok"]["host_id"]);
    drop(input);
    tokio::time::timeout(Duration::from_secs(10), connection.wait()).await.unwrap().unwrap();
    endpoint.close().await; accept.abort();
    drop(daemon);
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn paired_desktop_can_send_and_link_and_revoked_cannot() {
    let folder = std::env::temp_dir().join(format!("desktop-alfred-{}", SecretKey::generate().public()));
    std::fs::create_dir_all(&folder).unwrap();
    let paths = HostPaths { data: folder.clone(), downloads: None };
    let host = isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
    let daemon = Arc::new(Daemon::for_harness(host, &paths).unwrap());
    let profile = json!({"id":"alfred","display_name":"Alfred","access":"read","backend":{"kind":"agent","tool":"codex","model":null}});
    let assistant = daemon.host.personal_create(serde_json::from_value(json!({
        "name": "Alfred",
        "folder": folder.join("alfred"),
        "profile": profile,
    })).unwrap()).unwrap();
    let endpoint = remote::bind(remote::key(&folder).unwrap(), None, 0).await.unwrap();
    let accept = tokio::spawn(remote::accept(daemon.clone(), endpoint.clone()));
    let port = endpoint.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
    let addr = format!("127.0.0.1:{port}");
    let invitation = daemon.invites.start(HostInfo { host: *endpoint.id().as_bytes(), name: "VPS".into(), relay: apex_pairing::RELAY.into(), addrs: vec![addr.clone()] }, apex_daemon::devices::now_ms());
    let key = SecretKey::generate();
    let spawn = || tokio::process::Command::new(env!("CARGO_BIN_EXE_apex-daemon"))
        .arg("remote-client").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).kill_on_drop(true).spawn().unwrap();

    let mut pair = spawn();
    let mut input = pair.stdin.take().unwrap();
    let mut output = BufReader::new(pair.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n", json!({"op":"pair","key":key.to_bytes(),"link":invitation.to_link(),"label":"Work PC"})).as_bytes()).await.unwrap();
    let claim = tokio::time::timeout(Duration::from_secs(15), daemon.invites.wait(&invitation.inv)).await.unwrap().unwrap();
    event(&mut output, "pairCode").await;
    let d = daemon.clone();
    let inv = invitation.inv;
    tokio::task::spawn_blocking(move || d.invites.approve(&inv, &claim.claim_id, &d.devices, apex_daemon::devices::now_ms())).await.unwrap().unwrap();
    let done = event(&mut output, "pairDone").await;
    assert_eq!(done["tier"], "full");
    drop(input);
    tokio::time::timeout(Duration::from_secs(10), pair.wait()).await.unwrap().unwrap();

    // A paired desktop can send to Alfred and link a machine.
    let mut connection = spawn();
    let mut input = connection.stdin.take().unwrap();
    let mut output = BufReader::new(connection.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n", json!({"op":"connect","key":key.to_bytes(),"hostEndpointId":endpoint.id().to_string(),"addrs":[addr.clone()]})).as_bytes()).await.unwrap();
    event(&mut output, "opened").await;
    input.write_all(b"{\"id\":0,\"cmd\":\"hello\",\"args\":{\"protocol\":1}}\n").await.unwrap();
    let welcome = reply(&mut output, 0).await;
    assert_eq!(welcome["ok"]["host_id"], daemon.host_id);

    input.write_all(format!("{}\n", json!({
        "id": 1,
        "cmd": "personal_send",
        "args": { "assistantId": assistant.id, "requestId": "paired-send-1", "text": "Hello from paired desktop" }
    })).as_bytes()).await.unwrap();
    let sent = reply(&mut output, 1).await;
    assert_eq!(sent["ok"]["duplicate"], false, "{sent}");
    assert!(sent["ok"]["eventId"].is_string(), "{sent}");

    input.write_all(format!("{}\n", json!({
        "id": 2,
        "cmd": "personal_machine_link",
        "args": { "assistantId": assistant.id, "hostId": "pc-host-1", "name": "Work PC", "folder": "/work/project" }
    })).as_bytes()).await.unwrap();
    let linked = reply(&mut output, 2).await;
    assert!(linked["ok"]["assistant"].is_object(), "{linked}");

    let saved = daemon.host.personal_get(&assistant.id).unwrap();
    assert!(saved.messages.iter().any(|m| m.role == "human" && m.text == "Hello from paired desktop"));
    assert_eq!(saved.machines.len(), 1);
    assert_eq!(saved.machines[0].host_id, "pc-host-1");
    assert_eq!(saved.machines[0].name, "Work PC");
    assert_eq!(saved.machines[0].folder, "/work/project");
    let messages_before_revoke = saved.messages.len();

    // Revoking immediately closes the live connection and blocks reconnection, send, and link.
    daemon.devices.revoke(&key.public().to_string()).unwrap();
    let ended = closed(&mut output).await;
    assert_eq!(ended["code"], remote::close::REVOKED, "{ended}");
    drop(input);
    tokio::time::timeout(Duration::from_secs(10), connection.wait()).await.unwrap().unwrap();

    let mut revoked = spawn();
    let mut input = revoked.stdin.take().unwrap();
    let mut output = BufReader::new(revoked.stdout.take().unwrap()).lines();
    input.write_all(format!("{}\n", json!({"op":"connect","key":key.to_bytes(),"hostEndpointId":endpoint.id().to_string(),"addrs":[addr]})).as_bytes()).await.unwrap();
    let _ = input.write_all(format!("{}\n", json!({"id":0,"cmd":"hello","args":{"protocol":1}})).as_bytes()).await;
    let _ = input.write_all(format!("{}\n", json!({
        "id": 3,
        "cmd": "personal_send",
        "args": { "assistantId": assistant.id, "requestId": "revoked-send-1", "text": "Should be refused" }
    })).as_bytes()).await;
    let _ = input.write_all(format!("{}\n", json!({
        "id": 4,
        "cmd": "personal_machine_link",
        "args": { "assistantId": assistant.id, "hostId": "pc-host-2", "name": "Revoked PC", "folder": "/work/revoked" }
    })).as_bytes()).await;
    let refused = closed(&mut output).await;
    assert_eq!(refused["code"], remote::close::NOT_PAIRED, "{refused}");
    drop(input);
    tokio::time::timeout(Duration::from_secs(10), revoked.wait()).await.unwrap().unwrap();

    let after = daemon.host.personal_get(&assistant.id).unwrap();
    assert_eq!(after.messages.len(), messages_before_revoke);
    assert_eq!(after.machines.len(), 1);
    assert_eq!(after.machines[0].host_id, "pc-host-1");

    endpoint.close().await; accept.abort();
    drop(daemon);
    std::fs::remove_dir_all(folder).unwrap();
}
