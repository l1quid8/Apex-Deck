//! Retrying phone alerts against a fake gateway and a fake Apple server.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Notify};

use super::*;
use crate::personal::now;

#[derive(Clone, Copy)]
enum Reply {
    Status(u16),
    /// A status with a `Retry-After` in seconds.
    After(u16, u64),
    /// Close the connection without answering.
    Drop,
    /// Never answer.
    Hang,
    /// Accept, but only once `Fake::release` is notified.
    Held,
}

#[derive(Clone)]
struct Request {
    phone: String,
    head: String,
    body: Value,
}

struct Fake {
    url: String,
    requests: mpsc::UnboundedReceiver<Request>,
    release: Arc<Notify>,
}

impl Fake {
    /// `script` maps a phone (its device token) to its replies in order; after
    /// them, and for unlisted phones, it accepts.
    async fn start(script: &[(&str, &[Reply])]) -> Fake {
        let script: HashMap<String, Vec<Reply>> =
            script.iter().map(|(phone, replies)| (phone.to_string(), replies.to_vec())).collect();
        let script = Arc::new(Mutex::new(script));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (seen, requests) = mpsc::unbounded_channel();
        let release = Arc::new(Notify::new());
        let held = release.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, script.clone(), seen.clone(), held.clone()));
            }
        });
        Fake { url, requests, release }
    }

    /// The requests that have arrived so far.
    fn arrived(&mut self) -> Vec<Request> {
        std::iter::from_fn(|| self.requests.try_recv().ok()).collect()
    }

    async fn next(&mut self) -> Request {
        tokio::time::timeout(Duration::from_secs(20), self.requests.recv()).await
            .expect("a request should arrive").unwrap()
    }
}

async fn serve(
    mut stream: tokio::net::TcpStream,
    script: Arc<Mutex<HashMap<String, Vec<Reply>>>>,
    seen: mpsc::UnboundedSender<Request>,
    release: Arc<Notify>,
) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&buf[..n]);
        let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&raw[..end]).into_owned();
        let length: usize = head.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse().ok())
            .unwrap_or(0);
        if raw.len() >= end + 4 + length {
            break (head, serde_json::from_slice::<Value>(&raw[end + 4..]).unwrap());
        }
    };
    // The gateway names the phone in the receipt, Apple in the path.
    let phone = match body["receipt"].as_str() {
        Some(receipt) => {
            let claims = decode_canonical_b64url(receipt.split('.').nth(1).unwrap()).unwrap();
            serde_json::from_slice::<Value>(&claims).unwrap()["token"].as_str().unwrap().to_owned()
        }
        None => head.split_whitespace().nth(1).unwrap().rsplit('/').next().unwrap().to_owned(),
    };
    let reply = {
        let mut script = script.lock().unwrap();
        match script.get_mut(&phone) {
            Some(replies) if !replies.is_empty() => replies.remove(0),
            _ => Reply::Status(200),
        }
    };
    let _ = seen.send(Request { phone, head, body });
    let (status, extra) = match reply {
        Reply::Status(status) => (status, String::new()),
        Reply::After(status, seconds) => (status, format!("Retry-After: {seconds}\r\n")),
        Reply::Drop => return,
        Reply::Hang => return std::future::pending().await,
        Reply::Held => {
            release.notified().await;
            (200, String::new())
        }
    };
    let response = format!("HTTP/1.1 {status} X\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(response.as_bytes()).await;
}

struct Deck {
    host: Arc<Host>,
    id: String,
    dir: tempfile::TempDir,
}

fn phone(n: u8) -> String {
    n.to_string().repeat(64)
}

/// A host with one assistant and these phones, registered with the gateway.
fn deck(phones: &[&str]) -> Deck {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(data.join("host-id"), "mac-1").unwrap();
    let host = Host::new(crate::HostPaths { data, downloads: None }, tokio::runtime::Handle::current());
    let profile = json!({"id":"p","display_name":"W","backend":{"kind":"open_ai_compatible","base_url":"http://127.0.0.1:9/v1","model":"m","api_key_env":null},"effort":null,"access":"ask"});
    let id = host.personal_create(serde_json::from_value(json!({
        "name": "Alfred", "style": "", "folder": project, "profile": profile
    })).unwrap()).unwrap().id;
    let info = host.personal_push_info().unwrap();
    let seconds = now() / 1000;
    for token in phones {
        let claims = serde_json::to_vec(&json!({
            "v": 1, "hostKey": info.host_key, "token": token, "topic": "dev.apexdeck.phone.nightly",
            "sandbox": false, "iat": seconds, "exp": seconds + 86_400
        })).unwrap();
        let receipt = format!("v1.{}.{}", b64(&claims), b64(&[9u8; 64]));
        host.personal_push_register(&id, token, Some("dev.apexdeck.phone.nightly"), Some(&receipt)).unwrap();
    }
    Deck { host, id, dir }
}

impl Deck {
    /// Save a delivered, unseen notice, as the clock leaves it before pushing.
    fn notice(&self, fingerprint: &str) -> Notice {
        self.host.change_assistant(&self.id, |a| {
            let notice = Notice {
                id: a.next_notice_id(), text: "Look".into(), task_id: None, question: None, urgent: true,
                at: 1, deliver_at: 1, delivered_at: Some(1), seen_at: None, fingerprint: fingerprint.into(),
            };
            a.notices.push(notice.clone());
            Ok(notice)
        }).unwrap()
    }

    async fn send(&self, url: &str, notice: &Notice) {
        let batch = BTreeMap::from([(self.id.clone(), vec![notice.clone()])]);
        self.host.send_via_gateway(batch, &self.host.personal_list().unwrap(), url).await;
    }

    /// Run the retries due at `at` without waiting for the clock.
    async fn retry(&self, at: u64) {
        let phones = self.host.push_retries.take_due(at);
        futures::future::join_all(phones.into_iter().map(|phone| self.host.retry_pushes(phone, at))).await;
    }

    fn waiting(&self) -> Vec<String> {
        let mut phones: Vec<String> = self.host.push_retries.waiting().into_iter().map(|m| m.token).collect();
        phones.sort();
        phones
    }
}

/// Comfortably after the first retry is due.
fn soon() -> u64 {
    now() + 60_000
}

#[tokio::test]
async fn a_503_then_200_gives_the_phone_exactly_one_accepted_alert() {
    let one = phone(1);
    let mut fake = Fake::start(&[(&one, &[Reply::Status(503)])]).await;
    let deck = deck(&[&one]);
    deck.host.start_push_retries();
    let notice = deck.notice("fp-1");
    let sent = now();
    deck.send(&fake.url, &notice).await;
    let first = fake.next().await;
    let second = fake.next().await;
    assert!(now() - sent >= 5_000, "the retry waits");
    assert_eq!(first.body, second.body);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(fake.arrived().is_empty());
    assert!(deck.waiting().is_empty());
}

#[tokio::test]
async fn phones_are_sent_to_side_by_side_and_only_the_one_that_missed_is_retried() {
    let (slow, failing) = (phone(1), phone(2));
    let mut fake = Fake::start(&[(&slow, &[Reply::Held]), (&failing, &[Reply::Status(503)])]).await;
    let deck = deck(&[&slow, &failing]);
    let notice = deck.notice("fp-1");
    let (release, url) = (fake.release.clone(), fake.url.clone());
    let mut arrived = Vec::new();
    // The second phone's request arrives while the first phone's is unanswered.
    tokio::join!(deck.send(&url, &notice), async {
        arrived.push(fake.next().await.phone);
        arrived.push(fake.next().await.phone);
        release.notify_one();
    });
    arrived.sort();
    assert_eq!(arrived, [slow.clone(), failing.clone()]);
    assert_eq!(deck.waiting(), [failing.clone()]);
    deck.retry(soon()).await;
    let again: Vec<String> = fake.arrived().into_iter().map(|r| r.phone).collect();
    assert_eq!(again, [failing]);
    assert!(deck.waiting().is_empty());
}

#[tokio::test]
async fn only_passing_failures_are_retried_and_403_and_410_are_saved_after_each_try() {
    let [hang, dropped, busy, rejected, gone, bad] = [1, 2, 3, 4, 5, 6].map(phone);
    let mut fake = Fake::start(&[
        (&hang, &[Reply::Hang]),
        (&dropped, &[Reply::Drop]),
        (&busy, &[Reply::After(429, 90), Reply::Status(410)]),
        (&rejected, &[Reply::Status(403)]),
        (&gone, &[Reply::Status(410)]),
        (&bad, &[Reply::Status(400)]),
    ]).await;
    let deck = deck(&[&hang, &dropped, &busy, &rejected, &gone, &bad]);
    *deck.host.push_retries.test_timeout.lock().unwrap() = Some(Duration::from_secs(1));
    let notice = deck.notice("fp-1");
    let before = now();
    deck.send(&fake.url, &notice).await;
    assert_eq!(fake.arrived().len(), 6);
    assert_eq!(deck.waiting(), [hang.clone(), dropped.clone(), busy.clone()]);
    let asked = deck.host.push_retries.waiting().into_iter().find(|m| m.token == busy).unwrap();
    assert!(asked.due >= before + 90_000, "the service asked for longer");
    let saved = deck.host.personal_get(&deck.id).unwrap().push_devices;
    assert!(!saved.iter().any(|d| d.token == gone));
    assert!(saved.iter().find(|d| d.token == rejected).unwrap().receipt.is_none());
    assert!(saved.iter().find(|d| d.token == bad).unwrap().receipt.is_some());

    deck.retry(now() + 100_000).await;
    assert_eq!(fake.arrived().len(), 3);
    assert!(deck.waiting().is_empty());
    assert!(!deck.host.personal_get(&deck.id).unwrap().push_devices.iter().any(|d| d.token == busy));
}

#[tokio::test]
async fn retries_run_out() {
    let one = phone(1);
    let mut fake = Fake::start(&[(&one, &[Reply::Status(500); 8])]).await;
    let deck = deck(&[&one]);
    let notice = deck.notice("fp-1");
    deck.send(&fake.url, &notice).await;
    for _ in 0..6 {
        deck.retry(u64::MAX).await;
    }
    assert_eq!(fake.arrived().len(), 5);
    assert!(deck.waiting().is_empty());
}

#[tokio::test]
async fn nothing_is_retried_once_it_is_no_longer_needed() {
    let changes: [(&str, fn(&mut crate::personal::PersonalAssistant)); 4] = [
        ("seen", |a| a.notices[0].seen_at = Some(2)),
        ("gone", |a| a.notices.clear()),
        ("archived", |a| a.archived_at = Some(2)),
        ("phone removed", |a| a.push_devices.clear()),
    ];
    let one = phone(1);
    for (case, change) in changes {
        let mut fake = Fake::start(&[(&one, &[Reply::Status(503)])]).await;
        let deck = deck(&[&one]);
        let notice = deck.notice("fp-1");
        deck.send(&fake.url, &notice).await;
        assert_eq!(fake.arrived().len(), 1, "{case}");
        deck.host.change_assistant(&deck.id, |a| {
            change(a);
            Ok(())
        }).unwrap();
        deck.retry(soon()).await;
        assert!(fake.arrived().is_empty(), "{case}");
        assert!(deck.waiting().is_empty(), "{case}");
    }
}

#[tokio::test]
async fn an_answered_question_and_a_finished_todo_are_not_retried() {
    let one = phone(1);
    // A decision that is no longer open has been answered.
    let mut fake = Fake::start(&[(&one, &[Reply::Status(503)])]).await;
    let first = deck(&[&one]);
    let notice = first.notice("decision:pd-1");
    first.send(&fake.url, &notice).await;
    first.retry(soon()).await;
    assert_eq!(fake.arrived().len(), 1);
    assert!(first.waiting().is_empty());

    let mut fake = Fake::start(&[(&one, &[Reply::Status(503)])]).await;
    let second = deck(&[&one]);
    let todo = |action: &str, id: Option<&str>| {
        let revision = second.host.personal_get(&second.id).unwrap().revision;
        second.host.personal_todo(serde_json::from_value(json!({
            "assistantId": second.id, "expectedRevision": revision, "action": action,
            "todoId": id, "text": "Buy cable", "remindAt": now() + 3_600_000
        })).unwrap()).unwrap();
    };
    todo("add", None);
    let reminder = second.host.personal_get(&second.id).unwrap().notices[0].clone();
    second.send(&fake.url, &reminder).await;
    assert_eq!(second.waiting(), [one.clone()]);
    todo("complete", reminder.task_id.as_deref());
    second.retry(soon()).await;
    assert_eq!(fake.arrived().len(), 1);
    assert!(second.waiting().is_empty());
}

#[tokio::test]
async fn quiet_hours_hold_a_retry_until_they_end_but_let_urgent_alerts_through() {
    const HOUR: u64 = 3_600_000;
    let one = phone(1);
    // 23:00 UTC, at least a day from now.
    let night = (now() / (24 * HOUR) + 1) * 24 * HOUR + 23 * HOUR;
    for through in [false, true] {
        let mut fake = Fake::start(&[(&one, &[Reply::Status(503)])]).await;
        let deck = deck(&[&one]);
        let notice = deck.notice("fp-1");
        deck.send(&fake.url, &notice).await;
        assert_eq!(fake.arrived().len(), 1);
        deck.host.change_assistant(&deck.id, |a| {
            a.quiet_hours = Some(crate::personal::QuietHours { start: "22:00".into(), end: "07:00".into() });
            a.timezone = "UTC".into();
            a.utc_offset_minutes = 0;
            a.policy.get_or_insert_with(Default::default).urgent_through_quiet = through;
            Ok(())
        }).unwrap();
        deck.retry(night).await;
        if through {
            assert_eq!(fake.arrived().len(), 1);
        } else {
            assert!(fake.arrived().is_empty());
            let held = deck.host.push_retries.waiting();
            assert_eq!(held.len(), 1);
            assert_eq!((held[0].due, held[0].retries), (night + 8 * HOUR, 1));
            deck.retry(night + 8 * HOUR).await;
            assert_eq!(fake.arrived().len(), 1);
        }
        assert!(deck.waiting().is_empty());
    }
}

#[tokio::test]
async fn waiting_retries_do_not_block_updates_or_shutdown() {
    let one = phone(1);
    let mut fake = Fake::start(&[(&one, &[Reply::Status(503), Reply::Status(503)])]).await;
    let deck = deck(&[&one]);
    let notice = deck.notice("fp-1");
    deck.send(&fake.url, &notice).await;
    assert_eq!(fake.arrived().len(), 1);
    deck.host.start_push_retries();

    // An update can start while an alert waits, and nothing is sent during it.
    deck.host.maintenance.try_begin("lease".into(), now() + 60_000, now(), || Ok(())).unwrap();
    for phone in deck.host.push_retries.take_due(u64::MAX) {
        for missed in phone {
            deck.host.push_retries.hold(missed, now());
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(fake.arrived().is_empty());
    deck.host.maintenance.cancel("lease").unwrap();
    fake.next().await;
    // It failed again, so it is waiting once more when the host shuts down.
    tokio::time::timeout(Duration::from_secs(5), async {
        while deck.waiting().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    deck.host.shutdown();
    assert!(deck.waiting().is_empty());
    tokio::time::timeout(Duration::from_secs(5), async {
        while !deck.host.push_retries.finished() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("the retry task ends");
}

#[tokio::test]
async fn the_direct_apple_route_retries_and_renews_an_old_sign_in() {
    let one = phone(1);
    let mut fake = Fake::start(&[(&one, &[Reply::Status(503), Reply::Status(200), Reply::Status(429)])]).await;
    let deck = deck(&[]);
    deck.host.personal_push_register(&deck.id, &one, Some("dev.apexdeck.phone.nightly"), None).unwrap();
    // A throwaway key, made here so that no key is ever saved in the repository.
    let pkcs8 = ring::signature::EcdsaKeyPair::generate_pkcs8(
        &ring::signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        &ring::rand::SystemRandom::new(),
    ).unwrap();
    let key_path = deck.dir.path().join("test-apns-key");
    std::fs::write(&key_path, base64::engine::general_purpose::STANDARD.encode(pkcs8.as_ref())).unwrap();
    let config = json!({"keyPath": key_path, "keyId": "TESTKEY", "teamId": "TESTTEAM", "topic": "dev.apexdeck.phone.nightly"});
    std::fs::write(deck.host.data_dir().join("apns.json"), config.to_string()).unwrap();
    *deck.host.push_retries.test_apns_base.lock().unwrap() = Some(fake.url.clone());
    let sign_in = |request: &Request| {
        request.head.lines().find(|line| line.to_ascii_lowercase().starts_with("authorization:")).unwrap().to_owned()
    };

    let notice = deck.notice("fp-1");
    deck.host.personal_push(vec![(deck.id.clone(), notice.clone())]).await;
    deck.retry(soon()).await;
    let first = fake.arrived();
    assert_eq!(first.len(), 2);
    assert!(first[0].head.starts_with(&format!("POST /3/device/{one} ")));
    assert_eq!(sign_in(&first[0]), sign_in(&first[1]));
    assert!(deck.waiting().is_empty());

    deck.host.personal_push(vec![(deck.id.clone(), notice)]).await;
    deck.host.push_retries.apns_token.lock().unwrap().as_mut().unwrap().signed_at -= APNS_TOKEN_MS;
    deck.retry(soon()).await;
    let second = fake.arrived();
    assert_eq!(second.len(), 2);
    assert_eq!(sign_in(&second[0]), sign_in(&first[0]));
    assert_ne!(sign_in(&second[1]), sign_in(&second[0]));
    assert!(deck.waiting().is_empty());
}
