//! Loopback tests against the real daemon (no relay).
use super::*;
use apex_daemon::{
    pairing::invites::HostInfo,
    protocol::Daemon,
    remote,
};
use apex_host::{test_support::isolated_host_assuming_verified_ui, HostPaths};
use std::{path::PathBuf, time::Instant};

/// A throwaway data folder, removed on drop.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        let mut n = [0u8; 8];
        getrandom(&mut n);
        let p = std::env::temp_dir().join(format!("apex-remote-test-{}", n.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn getrandom(buf: &mut [u8]) {
    let k = SecretKey::generate();
    for (i, b) in buf.iter_mut().enumerate() {
        *b = k.to_bytes()[i % 32];
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// Every event the bridge sent, in order.
#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<Value>>>);

impl Events {
    fn sink(&self) -> Sink {
        let all = Arc::clone(&self.0);
        Arc::new(move |e: &str| all.lock().unwrap().push(serde_json::from_str(e).unwrap()))
    }

    fn of(&self, handle: u64) -> Vec<Value> {
        self.0.lock().unwrap().iter().filter(|e| e["handle"] == handle).cloned().collect()
    }

    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// Wait until `handle` has an event of `kind`, and return it.
    async fn wait(&self, handle: u64, kind: &str, within: Duration) -> Value {
        let until = Instant::now() + within;
        loop {
            if let Some(e) = self.of(handle).into_iter().find(|e| e["type"] == kind) {
                return e;
            }
            assert!(Instant::now() < until, "no {kind} for {handle}; got {:?}", self.of(handle));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Wait until `handle` reports `route`. A connection can open before a path
    /// is selected, so the first report may be "connecting".
    async fn wait_route(&self, handle: u64, route: &str, within: Duration) {
        let until = Instant::now() + within;
        while !self.of(handle).iter().any(|e| e["type"] == "route" && e["route"] == route) {
            assert!(Instant::now() < until, "no {route} route for {handle}; got {:?}", self.of(handle));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The handle's events end with exactly one `closed`.
    fn assert_closed_once(&self, handle: u64) -> Value {
        let mine = self.of(handle);
        let closed: Vec<_> = mine.iter().enumerate().filter(|(_, e)| e["type"] == "closed").collect();
        assert_eq!(closed.len(), 1, "one closed for {handle}: {mine:?}");
        assert_eq!(closed[0].0, mine.len() - 1, "nothing after closed for {handle}: {mine:?}");
        closed[0].1.clone()
    }
}

async fn bridge(mode: Mode) -> (Bridge, Events, String) {
    let events = Events::default();
    let b = Bridge::with_relay(tokio::runtime::Handle::current(), None, events.sink());
    let key = SecretKey::generate();
    let id = b.set_mode(Zeroizing::new(key.to_bytes()), mode).await.unwrap();
    assert_eq!(id, key.public().to_string());
    (b, events, id)
}

struct Server {
    daemon: Arc<Daemon>,
    endpoint: Endpoint,
    _data: Folder,
}

impl Server {
    async fn start() -> Server {
        let data = Folder::new();
        let paths = HostPaths { data: data.0.clone(), downloads: None };
        let host = isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
        // The sandbox probe and the Linux device policy are the daemon's to set.
        // Asking it for a harness instead of writing the literal keeps this file
        // out of its private fields — and keeps it compiling when one is added.
        let daemon = Arc::new(Daemon::for_harness(host, &paths).expect("a harness daemon"));
        let endpoint = remote::bind(remote::key(&data.0).unwrap(), None, 0).await.unwrap();
        tokio::spawn(remote::accept(Arc::clone(&daemon), endpoint.clone()));
        Server { daemon, endpoint, _data: data }
    }

    fn addr(&self) -> String {
        let port = self.endpoint.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
        format!("127.0.0.1:{port}")
    }

    fn id(&self) -> String {
        self.endpoint.id().to_string()
    }

    fn pair_phone(&self, id: &str) {
        self.daemon.devices.add(id, "Phone", false).unwrap();
    }

    /// An invitation naming `host`, reachable at this server.
    fn invite(&self, host: [u8; 32]) -> Invite {
        let info = HostInfo { host, name: "Test Mac".into(), relay: RELAY.into(), addrs: vec![self.addr()] };
        self.daemon.invites.start(info, apex_daemon::devices::now_ms())
    }
}

/// A UDP port that swallows everything, so a dial to it hangs.
fn black_hole() -> (std::net::UdpSocket, String) {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let a = s.local_addr().unwrap().to_string();
    (s, a)
}

const HELLO: &str = r#"{"id":0,"cmd":"hello","args":{"protocol":1}}"#;

#[tokio::test(flavor = "multi_thread")]
async fn two_connections_on_two_handles() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::Automatic).await;
    server.pair_phone(&id);
    let one = b.connect(&server.id(), &[server.addr()]).unwrap();
    let two = b.connect(&server.id(), &[server.addr()]).unwrap();
    assert_ne!(one, two);
    for h in [one, two] {
        events.wait(h, "opened", Duration::from_secs(10)).await;
        b.send(h, HELLO.into()).unwrap();
    }
    for h in [one, two] {
        let line = events.wait(h, "line", Duration::from_secs(10)).await;
        let v: Value = serde_json::from_str(line["line"].as_str().unwrap()).unwrap();
        assert_eq!(v["ok"]["host_id"], server.daemon.host_id);
        events.wait_route(h, "direct", Duration::from_secs(10)).await;
    }
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn close_during_a_hanging_connect_is_quick_and_final() {
    let (hole, addr) = black_hole();
    let (b, events, _) = bridge(Mode::Automatic).await;
    let host = SecretKey::generate().public().to_string();
    let started = Instant::now();
    let h = b.connect(&host, &[addr]).unwrap();
    assert!(started.elapsed() < Duration::from_millis(200), "connect returned before dialing");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let closing = Instant::now();
    b.close(h);
    assert!(closing.elapsed() < Duration::from_secs(1));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let closed = events.assert_closed_once(h);
    assert_eq!(closed["code"], close::CLOSED);
    assert!(events.of(h).iter().all(|e| e["type"] != "opened"));
    drop(hole);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pair_cancel_mid_pair_is_quick_and_final() {
    let (hole, addr) = black_hole();
    let (b, events, _) = bridge(Mode::Automatic).await;
    let invite = Invite { v: 1, host: *SecretKey::generate().public().as_bytes(), name: "Nowhere".into(), relay: RELAY.into(), addrs: vec![addr], inv: [7; 16], secret: [9; 32], exp: now_s() + 300, os: String::new() };
    let h = b.pair(&invite.to_link(), "Phone", now_s()).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let closing = Instant::now();
    b.close(h);
    assert!(closing.elapsed() < Duration::from_secs(1));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(events.assert_closed_once(h)["code"], close::CLOSED);
    assert!(events.of(h).iter().all(|e| e["type"] != "pairCode"));
    drop(hole);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_delivered_after_close() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::Automatic).await;
    server.pair_phone(&id);
    let h = b.connect(&server.id(), &[server.addr()]).unwrap();
    events.wait(h, "opened", Duration::from_secs(10)).await;
    // The reply is on its way when the handle closes.
    b.send(h, HELLO.into()).unwrap();
    b.close(h);
    tokio::time::sleep(Duration::from_millis(800)).await;
    events.assert_closed_once(h);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_outbound_queue_rejects_send() {
    let (hole, addr) = black_hole();
    let (b, _, _) = bridge(Mode::Automatic).await;
    let h = b.connect(&SecretKey::generate().public().to_string(), &[addr]).unwrap();
    // Nothing drains the queue while the dial hangs.
    for i in 0..OUT_LINES {
        b.send(h, format!("{{\"n\":{i}}}")).unwrap();
    }
    assert_eq!(b.send(h, "{}".into()), Err("busy".into()));
    assert!(b.send(h, "a\nb".into()).is_err());
    drop(hole);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_app_overflows_and_closes() {
    // A host that floods lines as soon as the phone opens its stream.
    let host_key = SecretKey::generate();
    let host = Endpoint::builder(presets::Minimal).secret_key(host_key.clone()).relay_mode(RelayMode::Disabled).alpns(vec![ALPN.to_vec()]).bind().await.unwrap();
    let port = host.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
    let flood = {
        let host = host.clone();
        tokio::spawn(async move {
            let conn = host.accept().await.unwrap().await.unwrap();
            let (send, _recv) = conn.accept_bi().await.unwrap();
            let mut out = FramedWrite::new(send, LinesCodec::new());
            for i in 0..(IN_EVENTS * 3) {
                if out.send(format!("{{\"n\":{i}}}")).await.is_err() {
                    break;
                }
            }
            let _ = conn.closed().await;
        })
    };
    let events = Events::default();
    let record = events.sink();
    // The app takes 20 ms per event.
    let slow: Sink = Arc::new(move |e: &str| {
        std::thread::sleep(Duration::from_millis(20));
        record(e)
    });
    let b = Bridge::with_relay(tokio::runtime::Handle::current(), None, slow);
    b.set_mode(Zeroizing::new(SecretKey::generate().to_bytes()), Mode::Automatic).await.unwrap();
    let h = b.connect(&host_key.public().to_string(), &[format!("127.0.0.1:{port}")]).unwrap();
    events.wait(h, "opened", Duration::from_secs(10)).await;
    // The host only sees the stream once the phone writes to it.
    b.send(h, "{}".into()).unwrap();
    let closed = events.wait(h, "closed", Duration::from_secs(30)).await;
    assert_eq!(closed["code"], close::OVERFLOW);
    events.assert_closed_once(h);
    b.shutdown().await;
    flood.abort();
    host.close().await;
}

#[test]
fn max_line_matches_the_daemon() {
    assert_eq!(MAX_LINE, apex_daemon::protocol::DEVICE_MAX_FRAME);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_reply_arrives_whole() {
    // A host that answers the phone's first line with a near-limit line.
    let host_key = SecretKey::generate();
    let host = Endpoint::builder(presets::Minimal).secret_key(host_key.clone()).relay_mode(RelayMode::Disabled).alpns(vec![ALPN.to_vec()]).bind().await.unwrap();
    let port = host.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
    let big = format!("{{\"pad\":\"{}\"}}", "\\\"".repeat((MAX_LINE - 64) / 2));
    assert!(big.len() > 7 * 1024 * 1024 && big.len() <= MAX_LINE);
    let echo = {
        let (host, big) = (host.clone(), big.clone());
        tokio::spawn(async move {
            let conn = host.accept().await.unwrap().await.unwrap();
            let (send, recv) = conn.accept_bi().await.unwrap();
            let mut input = FramedRead::new(recv, LinesCodec::new_with_max_length(MAX_LINE));
            let mut out = FramedWrite::new(send, LinesCodec::new());
            let got = input.next().await.unwrap().unwrap();
            out.send(big).await.unwrap();
            out.send(got.len().to_string()).await.unwrap();
            let _ = conn.closed().await;
        })
    };
    let (b, events, _) = bridge(Mode::Automatic).await;
    let h = b.connect(&host_key.public().to_string(), &[format!("127.0.0.1:{port}")]).unwrap();
    // The phone may send a line as large, too.
    let upload = format!("{{\"pad\":\"{}\"}}", "x".repeat(MAX_LINE - 64));
    b.send(h, upload.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let lines = loop {
        let lines: Vec<String> = events.of(h).iter().filter(|e| e["type"] == "line").map(|e| e["line"].as_str().unwrap().to_string()).collect();
        if lines.len() == 2 {
            break lines;
        }
        assert!(events.of(h).iter().all(|e| e["type"] != "closed"), "closed early: {:?}", events.of(h).iter().filter(|e| e["type"] != "line").collect::<Vec<_>>());
        assert!(Instant::now() < deadline, "no large reply");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(lines[0], big);
    assert_eq!(lines[1], upload.len().to_string());
    b.close(h);
    events.assert_closed_once(h);
    b.shutdown().await;
    echo.abort();
    host.close().await;
}

/// A line over the limit used to close the connection, and the app
/// reconnected and asked again, every few seconds. Now a reply that long
/// arrives as a refusal for its request, any other is skipped, and the
/// connection goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_too_long_is_skipped_and_the_connection_goes_on() {
    let host_key = SecretKey::generate();
    let host = Endpoint::builder(presets::Minimal).secret_key(host_key.clone()).relay_mode(RelayMode::Disabled).alpns(vec![ALPN.to_vec()]).bind().await.unwrap();
    let port = host.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
    let pad = "x".repeat(MAX_LINE + 1);
    let serve = {
        let (host, pad) = (host.clone(), pad.clone());
        tokio::spawn(async move {
            let conn = host.accept().await.unwrap().await.unwrap();
            let (send, recv) = conn.accept_bi().await.unwrap();
            let mut input = FramedRead::new(recv, LinesCodec::new_with_max_length(MAX_LINE));
            let mut out = FramedWrite::new(send, LinesCodec::new());
            input.next().await.unwrap().unwrap();
            out.send(format!("{{\"id\":7,\"ok\":\"{pad}\"}}")).await.unwrap();
            out.send(format!("{{\"event\":\"pty\",\"payload\":\"{pad}\",\"seq\":9}}")).await.unwrap();
            out.send("{\"id\":8,\"ok\":null}".to_string()).await.unwrap();
            let _ = conn.closed().await;
        })
    };
    let (b, events, _) = bridge(Mode::Automatic).await;
    let h = b.connect(&host_key.public().to_string(), &[format!("127.0.0.1:{port}")]).unwrap();
    b.send(h, "{}".into()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let lines = loop {
        let lines: Vec<String> = events.of(h).iter().filter(|e| e["type"] == "line").map(|e| e["line"].as_str().unwrap().to_string()).collect();
        if lines.len() == 2 {
            break lines;
        }
        assert!(events.of(h).iter().all(|e| e["type"] != "closed"), "closed: {:?}", events.of(h).iter().filter(|e| e["type"] != "line").collect::<Vec<_>>());
        assert!(Instant::now() < deadline, "lines so far: {}", lines.len());
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let refused: Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(refused["id"], 7);
    assert!(refused["err"].as_str().unwrap().contains("too large"), "{refused}");
    assert_eq!(lines[1], "{\"id\":8,\"ok\":null}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(events.of(h).iter().all(|e| e["type"] != "closed"));
    b.close(h);
    events.assert_closed_once(h);
    b.shutdown().await;
    serve.abort();
    host.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn handles_are_never_reused_after_shutdown() {
    let (hole, addr) = black_hole();
    let (first, _, _) = bridge(Mode::Automatic).await;
    let old = first.connect(&SecretKey::generate().public().to_string(), &[addr.clone()]).unwrap();
    first.shutdown().await;
    // A fresh start, as after a web view reload.
    let (second, events, _) = bridge(Mode::Automatic).await;
    let new = second.connect(&SecretKey::generate().public().to_string(), &[addr]).unwrap();
    assert!(new > old, "handle {new} repeats or precedes {old}");
    // Closing the stale handle must not touch the new connection.
    second.close(old);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(events.of(new).iter().all(|e| e["type"] != "closed"));
    assert!(events.of(old).is_empty());
    second.close(new);
    events.assert_closed_once(new);
    second.shutdown().await;
    drop(hole);
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_waits_and_nothing_fires_after() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::Automatic).await;
    server.pair_phone(&id);
    let (hole, addr) = black_hole();
    let live = b.connect(&server.id(), &[server.addr()]).unwrap();
    let hanging = b.connect(&SecretKey::generate().public().to_string(), &[addr]).unwrap();
    events.wait(live, "opened", Duration::from_secs(10)).await;
    b.send(live, HELLO.into()).unwrap();
    b.shutdown().await;
    assert_eq!(b.counts(), (0, 0));
    let n = events.len();
    events.assert_closed_once(live);
    events.assert_closed_once(hanging);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(events.len(), n, "no event after shutdown");
    assert!(b.connect(&server.id(), &[server.addr()]).is_err());
    drop(hole);
}

#[tokio::test(flavor = "multi_thread")]
async fn open_close_cycles_leak_nothing() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::Automatic).await;
    server.pair_phone(&id);
    for i in 0..100 {
        let h = b.connect(&server.id(), &[server.addr()]).unwrap();
        if i % 2 == 0 {
            events.wait(h, "opened", Duration::from_secs(10)).await;
        }
        b.close(h);
    }
    let until = Instant::now() + Duration::from_secs(10);
    while b.counts() != (0, 0) {
        assert!(Instant::now() < until, "still live: {:?}", b.counts());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_host_key_is_rejected() {
    let server = Server::start().await;
    let (b, events, _) = bridge(Mode::Automatic).await;
    // A real invitation from this server, but naming another machine's key.
    let mut invite = server.invite(*server.endpoint.id().as_bytes());
    let real = invite.clone();
    invite.host = *SecretKey::generate().public().as_bytes();
    let h = b.pair(&invite.to_link(), "Phone", now_s()).unwrap();
    let closed = events.wait(h, "closed", Duration::from_secs(30)).await;
    assert!([close::UNREACHABLE, close::WRONG_HOST].contains(&(closed["code"].as_u64().unwrap() as u32)), "{closed}");
    assert!(events.of(h).iter().all(|e| e["type"] != "pairCode"));
    // No proof reached the server: the real invitation is still unclaimed.
    let again = b.pair(&real.to_link(), "Phone", now_s()).unwrap();
    events.wait(again, "pairCode", Duration::from_secs(10)).await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_codes_match_and_approval_pairs() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::Automatic).await;
    let invite = server.invite(*server.endpoint.id().as_bytes());
    let h = b.pair(&invite.to_link(), "Test phone", now_s()).unwrap();
    let claim = tokio::time::timeout(Duration::from_secs(10), server.daemon.invites.wait(&invite.inv)).await.unwrap().unwrap();
    let shown = events.wait(h, "pairCode", Duration::from_secs(10)).await;
    assert_eq!(shown["code"], claim.code, "the phone works out the same code");
    assert_eq!(claim.phone_id, id);
    assert_eq!(claim.label, "Test phone");
    let daemon = Arc::clone(&server.daemon);
    tokio::task::spawn_blocking(move || daemon.invites.approve(&invite.inv, &claim.claim_id, &daemon.devices, apex_daemon::devices::now_ms())).await.unwrap().unwrap();
    let done = events.wait(h, "pairDone", Duration::from_secs(10)).await;
    assert_eq!(done["hostEndpointId"], server.id());
    assert_eq!(done["tier"], "full");
    // Now a paired phone.
    let c = b.connect(&server.id(), &[server.addr()]).unwrap();
    events.wait(c, "opened", Duration::from_secs(10)).await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_close_code_reaches_closed() {
    let server = Server::start().await;
    let (b, events, _) = bridge(Mode::Automatic).await;
    // Not paired: the daemon closes with NOT_PAIRED (1).
    let h = b.connect(&server.id(), &[server.addr()]).unwrap();
    let closed = events.wait(h, "closed", Duration::from_secs(10)).await;
    assert_eq!(closed["code"], remote::close::NOT_PAIRED);
    events.assert_closed_once(h);
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn direct_only_connects_without_a_relay() {
    let server = Server::start().await;
    let (b, events, id) = bridge(Mode::DirectOnly).await;
    server.pair_phone(&id);
    let h = b.connect(&server.id(), &[RELAY.into(), server.addr()]).unwrap();
    events.wait(h, "opened", Duration::from_secs(10)).await;
    events.wait_route(h, "direct", Duration::from_secs(10)).await;
    b.shutdown().await;
}

#[tokio::test]
async fn paired_clients_can_reconnect_without_direct_hints_in_automatic_mode() {
    let bridge = Bridge::new(tokio::runtime::Handle::current(), Events::default().sink());
    let host = SecretKey::generate().public();
    let home = bridge.0.relay.as_ref();
    let default_url: RelayUrl = RELAY.parse().unwrap();
    let legacy_url: RelayUrl = LEGACY_RELAY.parse().unwrap();
    let custom_url: RelayUrl = "https://relay.selfhosted.example:8443/".parse().unwrap();

    // Legacy saved machine with no stored relay races both official relays.
    let legacy_saved = target(host, &[], Mode::Automatic, home, None).unwrap();
    assert_eq!(legacy_saved.ip_addrs().count(), 0);
    let legacy_relays: Vec<_> = legacy_saved.relay_urls().collect();
    assert!(legacy_relays.contains(&&default_url), "{legacy_relays:?}");
    assert!(legacy_relays.contains(&&legacy_url), "{legacy_relays:?}");

    // New v1.2.0 machine pinned to connect.apexdeck.ai dials only connect.apexdeck.ai.
    let modern = target(host, &[], Mode::Automatic, home, Some(&default_url)).unwrap();
    assert_eq!(modern.relay_urls().collect::<Vec<_>>(), vec![&default_url]);

    // Machine paired on legacy apex-terminal.xyz also tries connect.apexdeck.ai in case it upgraded.
    let upgrading = target(host, &[], Mode::Automatic, home, Some(&legacy_url)).unwrap();
    let upgrading_relays: Vec<_> = upgrading.relay_urls().collect();
    assert!(upgrading_relays.contains(&&legacy_url), "{upgrading_relays:?}");
    assert!(upgrading_relays.contains(&&default_url), "{upgrading_relays:?}");

    // Machine on a self-hosted relay dials only that relay (no leak to Apex Cloud relays).
    let self_hosted = target(host, &[], Mode::Automatic, home, Some(&custom_url)).unwrap();
    assert_eq!(self_hosted.relay_urls().collect::<Vec<_>>(), vec![&custom_url]);

    assert!(target(host, &[], Mode::DirectOnly, home, None).is_err());
    assert!(target(host, &[], Mode::DirectOnly, home, Some(&custom_url)).is_err());
}

#[test]
fn direct_only_drops_relay_hints() {
    let host = SecretKey::generate().public();
    let relay: RelayUrl = RELAY.parse().unwrap();
    let legacy: RelayUrl = LEGACY_RELAY.parse().unwrap();
    let custom: RelayUrl = "https://relay.selfhosted.example/".parse().unwrap();
    let addrs = vec![RELAY.to_string(), "1.2.3.4:5".to_string()];
    let direct = target(host, &addrs, Mode::DirectOnly, Some(&relay), Some(&custom)).unwrap();
    assert!(direct.relay_urls().next().is_none(), "no relay in Direct only");
    assert_eq!(direct.ip_addrs().count(), 1);
    let auto = target(host, &addrs, Mode::Automatic, Some(&relay), Some(&relay)).unwrap();
    assert_eq!(auto.relay_urls().collect::<Vec<_>>(), vec![&relay]);
    // Both official relays are accepted in addrs; untrusted relays are still rejected.
    let legacy_hint = target(host, &[LEGACY_RELAY.into()], Mode::Automatic, Some(&relay), None).unwrap();
    assert!(legacy_hint.relay_urls().any(|u| u == &legacy));
    assert!(target(host, &["https://evil.example/".into()], Mode::Automatic, Some(&relay), None).is_err());
    assert!(target(host, &[RELAY.into()], Mode::DirectOnly, Some(&relay), None).is_err(), "Direct only needs an IP");
    // Pairing target dials strictly the invitation's relay.
    let pair_addr = target_for_pair(host, &["1.2.3.4:5".into()], Mode::Automatic, Some(&relay), &custom).unwrap();
    assert_eq!(pair_addr.relay_urls().collect::<Vec<_>>(), vec![&custom]);
    assert!(target_for_pair(host, &["1.2.3.4:5".into()], Mode::DirectOnly, Some(&relay), &custom).unwrap().relay_urls().next().is_none());
}

#[test]
fn known_answer_matches_apex_pairing() {
    let (proof, code) = pair_material(&[0x11; 32], &[0x22; 16], &[0x33; 32], &[0x44; 32], &[0x55; 32], &[0x66; 32]);
    let hex: String = proof.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "ab3c1a4d4d520bd93c0e5d85389306fb83245e3bc29032d82ec414a2764bd88f");
    assert_eq!(code, "064 257");
}

#[test]
fn modes_parse() {
    assert_eq!(Mode::parse("automatic"), Ok(Mode::Automatic));
    assert_eq!(Mode::parse("direct"), Ok(Mode::DirectOnly));
    assert!(Mode::parse("relay").is_err());
}
