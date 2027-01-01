use super::*;
use crate::personal::PersonalAssistant;
use serde_json::json;
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LINE: &str = "+15551234567";
const OWNER: &str = "+15559876543";

// ----- parser -------------------------------------------------------------

#[test]
fn frames_survive_any_split_and_any_line_ending() {
    let raw = b"retry: 5000\r\n: ready\r\n\r\n: keepalive\n\nid: 7\nevent: message.received\ndata: {\"a\":\ndata: 1}\n\ndata: second\r\rdata: third\r\n\r\n";
    // Whole, and one byte at a time: the same frames.
    let mut whole = Parser::default();
    let all = whole.push(raw);
    let mut drip = Parser::default();
    let dripped: Vec<Frame> = raw.iter().flat_map(|byte| drip.push(&[*byte])).collect();
    assert_eq!(all, dripped);
    assert_eq!(whole.retry, Some(5000));
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[0], Frame { event: Some("message.received".into()), id: Some("7".into()), data: "{\"a\":\n1}".into() });
    assert_eq!(all[1].data, "second");
    // The id carries over to later frames, as the SSE spec says.
    assert_eq!(all[1].id.as_deref(), Some("7"));
    assert_eq!(all[2].data, "third");
}

#[test]
fn keepalives_alone_dispatch_nothing() {
    let mut parser = Parser::default();
    assert!(parser.push(b"retry: 5000\n: ready\n\n: keepalive\n\n: keepalive\n\n").is_empty());
}

#[test]
fn account_events_read_the_envelope_or_the_event_line() {
    let frame = Frame { event: None, id: None, data: json!({"id":"ev1","type":"message.updated","occurred_at":"2026-12-11T00:00:00Z","version":1,"data":{"message_handle":"h","status":"DELIVERED"}}).to_string() };
    let event = AccountEvent::from_frame(&frame).unwrap();
    assert_eq!(event.kind, "message.updated");
    assert_eq!(event.id.as_deref(), Some("ev1"));
    assert_eq!(event.data["status"], "DELIVERED");
    let bare = Frame { event: Some("typing.changed".into()), id: Some("9".into()), data: json!({"number": OWNER, "is_typing": true}).to_string() };
    let event = AccountEvent::from_frame(&bare).unwrap();
    assert_eq!(event.kind, "typing.changed");
    assert_eq!(event.data["is_typing"], true);
    assert_eq!(event.id.as_deref(), Some("9"));
    // Not JSON, or no type anywhere: skipped.
    assert!(AccountEvent::from_frame(&Frame { data: "hello".into(), ..Frame::default() }).is_none());
    assert!(AccountEvent::from_frame(&Frame { data: "{}".into(), ..Frame::default() }).is_none());
}

#[test]
fn the_owners_number_never_hides_which_line_a_payload_is_about() {
    // A typing indicator: `number` is the owner, `from_number` the line.
    assert!(about_line(&json!({"number": OWNER, "from_number": LINE}), LINE, OWNER));
    assert!(about_line(&json!({"number": OWNER}), LINE, OWNER));
    // A text: `from_number` is the owner, `sendblue_number` the line.
    assert!(about_line(&json!({"from_number": OWNER, "sendblue_number": LINE}), LINE, OWNER));
    // Another line on the same account is not this one.
    assert!(!about_line(&json!({"from_number": OWNER, "sendblue_number": "+15550001111"}), LINE, OWNER));
}

#[test]
fn typing_is_read_from_any_of_its_spellings() {
    assert_eq!(typing_of(&json!({"is_typing": true})), Some(true));
    assert_eq!(typing_of(&json!({"typing": false})), Some(false));
    assert_eq!(typing_of(&json!({"state": "started"})), Some(true));
    assert_eq!(typing_of(&json!({"state": "STOP"})), Some(false));
    assert_eq!(typing_of(&json!({"state": "maybe"})), None);
    assert_eq!(typing_of(&json!({})), None);
}

// ----- debounce -----------------------------------------------------------

#[test]
fn a_text_with_nobody_typing_is_picked_up_now() {
    let mut line = Typing::default();
    assert_eq!(line.received(1_000), Wake::Now);
    assert_eq!(line.held_until(1_000), None);
}

#[test]
fn typing_after_a_text_waits_three_seconds_after_it_stops() {
    let mut line = Typing::default();
    assert_eq!(line.received(10_000), Wake::Now);
    // Starts a follow-up a second later: held, to the ceiling for now.
    assert_eq!(line.typing(11_000, true), Wake::At(18_000));
    assert_eq!(line.held_until(12_000), Some(18_000));
    // Stops at 12s: three seconds of quiet, then go.
    assert_eq!(line.typing(12_000, false), Wake::At(15_000));
    assert_eq!(line.held_until(14_999), Some(15_000));
    assert_eq!(line.held_until(15_000), None);
}

#[test]
fn a_text_ends_the_typing_that_produced_it() {
    // Sendblue may never send "stopped typing" when the text goes out. The
    // text itself must end that typing, or every text waits out the ceiling.
    let mut line = Typing::default();
    assert_eq!(line.typing(0, true), Wake::Nothing, "typing with nothing waiting holds nothing");
    assert_eq!(line.received(5_000), Wake::Now);
    assert_eq!(line.held_until(5_000), None);
    // Even a typing flag from long ago, never stopped, can't hold a text.
    let mut stale = Typing::default();
    stale.typing(0, true);
    assert_eq!(stale.received(120_000), Wake::Now);
}

#[test]
fn a_new_text_while_held_releases_the_hold() {
    let mut line = Typing::default();
    line.received(1_000);
    assert_eq!(line.typing(2_000, true), Wake::At(9_000));
    // The follow-up arrives: its typing is over, pick both up now.
    assert_eq!(line.received(4_000), Wake::Now);
    assert_eq!(line.held_until(4_000), None);
}

#[test]
fn a_lost_stop_event_never_holds_past_eight_seconds() {
    let mut line = Typing::default();
    line.received(1_000);
    assert_eq!(line.typing(1_500, true), Wake::At(9_000));
    // More typing doesn't move the ceiling.
    assert_eq!(line.typing(8_000, true), Wake::At(9_000));
    // A stop near the end can't push past it either.
    assert_eq!(line.typing(8_500, false), Wake::At(9_000));
    assert_eq!(line.held_until(9_000), None);
}

#[test]
fn typing_long_after_a_text_does_not_hold() {
    let mut line = Typing::default();
    line.received(1_000);
    assert_eq!(line.typing(1_000 + RECENT_MS + 1, true), Wake::Nothing);
    assert_eq!(line.held_until(4_000), None);
}

#[test]
fn a_held_line_skips_the_fetch_and_sets_the_next_pass() {
    let stream = Stream::default();
    stream.connected.store(true, Ordering::SeqCst);
    stream.force_fetch.store(true, Ordering::SeqCst);
    stream.typing.lock().unwrap().entry(LINE.into()).or_default().received(1_000);
    stream.typing.lock().unwrap().get_mut(LINE).unwrap().typing(1_500, true);
    assert!(!stream.fetch_due(2_000), "held while typing");
    assert_eq!(stream.next_pass(2_000, 7_000), 7_000.min(9_000));
    assert_eq!(stream.next_pass(2_000, 60_000), 9_000);
    // Released: the forced fetch is still owed and happens.
    assert!(stream.fetch_due(9_000));
}

#[test]
fn the_poll_stretches_only_while_the_stream_is_up() {
    let stream = Stream::default();
    assert!(stream.fetch_due(1_000), "no stream: every pass fetches");
    assert!(stream.fetch_due(6_000));
    stream.connected.store(true, Ordering::SeqCst);
    assert!(!stream.fetch_due(11_000), "stream up: thirty seconds between safety-net fetches");
    assert!(stream.fetch_due(6_000 + STREAM_FETCH_MS));
    stream.force_fetch.store(true, Ordering::SeqCst);
    assert!(stream.fetch_due(6_000 + STREAM_FETCH_MS + 1), "a doorbell fetches at once");
    stream.mark_down();
    assert!(stream.fetch_due(6_000 + STREAM_FETCH_MS + 2), "stream gone: back to every pass");
}

#[test]
fn a_doorbell_during_a_pass_is_not_overwritten_by_its_end() {
    let stream = Stream::default();
    stream.begin_pass();
    stream.requested.fetch_min(0, Ordering::SeqCst);
    assert_eq!(stream.next_pass(1_000, 6_000), 0);
    // Served: the next pass goes back to the regular time.
    assert_eq!(stream.next_pass(1_000, 6_000), 6_000);
}

// ----- delivery -----------------------------------------------------------

fn unclear_state(id: &str) -> State {
    State { unclear: vec![id.into()], ..State::default() }
}

#[test]
fn a_delivered_reply_clears_may_not_have_arrived_only_when_every_part_did() {
    let mut state = unclear_state("m1");
    record(&mut state, "h1", Some("m1"), 2, 1);
    record(&mut state, "h2", Some("m1"), 2, 1);
    assert!(apply_update(&mut state, "h1", "DELIVERED", None, 2));
    assert_eq!(state.unclear, vec!["m1".to_owned()], "one part of two says nothing about the other");
    assert!(apply_update(&mut state, "H2", "read", None, 3), "handles match whatever the case");
    assert!(state.unclear.is_empty());
    assert_eq!(state.delivery.last_status.as_deref(), Some("READ"));
}

#[test]
fn a_failed_reply_is_reported_and_never_resent() {
    let mut state = State::default();
    record(&mut state, "h1", Some("m1"), 1, 1);
    assert!(apply_update(&mut state, "h1", "ERROR", Some("Recipient not on iMessage".into()), 2));
    assert_eq!(state.unclear, vec!["m1".to_owned()]);
    let error = state.delivery.last_failure.clone().unwrap();
    assert!(error.contains("Recipient not on iMessage") && error.contains("not sent again"), "{error}");
    assert!(state.sent.is_empty() && state.attempted.is_empty(), "nothing queued to send");
    // A good poll clears `last_error`; the failure must outlive it.
    state.last_error = None;
    assert!(state.delivery.last_failure.is_some());
    // It goes once a later reply is delivered.
    record(&mut state, "h2", Some("m2"), 1, 3);
    assert!(apply_update(&mut state, "h2", "DELIVERED", None, 4));
    assert_eq!(state.delivery.last_failure, None);
}

#[test]
fn a_late_sent_never_undoes_delivered_and_strangers_are_ignored() {
    let mut state = State::default();
    record(&mut state, "h1", Some("m1"), 1, 1);
    assert!(apply_update(&mut state, "h1", "DELIVERED", None, 2));
    assert!(!apply_update(&mut state, "h1", "SENT", None, 3));
    assert!(!apply_update(&mut state, "h1", "DELIVERED", None, 4), "a repeat changes nothing");
    assert!(!apply_update(&mut state, "someone-else", "ERROR", None, 5));
    assert_eq!(state.delivery.outbound[0].status, "DELIVERED");
    assert!(state.last_error.is_none() && state.delivery.last_failure.is_none());
}

#[test]
fn a_failed_test_text_is_shown_without_touching_replies() {
    let mut state = State::default();
    record(&mut state, "t1", None, 1, 1);
    assert!(apply_update(&mut state, "t1", "DECLINED", Some("Not opted in".into()), 2));
    assert!(state.unclear.is_empty());
    assert!(state.delivery.last_failure.unwrap().contains("test text: Not opted in"));
}

#[test]
fn delivery_memory_is_bounded_and_old_state_files_still_load() {
    let mut state = State::default();
    for index in 0..(MAX_DELIVERIES + 20) {
        record(&mut state, &format!("h{index}"), Some("m"), 1, 1);
    }
    assert_eq!(state.delivery.outbound.len(), MAX_DELIVERIES);
    assert_eq!(state.delivery.outbound[0].message_handle, "h20");
    let old: State = serde_json::from_value(json!({"watermark": "2026-01-01T00:00:00Z", "seen": ["a"]})).unwrap();
    assert_eq!(old.delivery, Deliveries::default());
}

#[test]
fn only_unsettled_replies_set_the_repair_window() {
    let mut state = State::default();
    assert_eq!(unsettled_since(&state), None, "nothing waiting, nothing to repair");
    record(&mut state, "h1", Some("m1"), 1, 5_000);
    record(&mut state, "h2", Some("m2"), 1, 9_000);
    assert!(apply_update(&mut state, "h1", "DELIVERED", None, 6_000));
    assert_eq!(unsettled_since(&state), Some(9_000), "a delivered reply no longer counts");
    assert!(apply_update(&mut state, "h2", "SENT", None, 9_500));
    assert_eq!(unsettled_since(&state), Some(9_500), "SENT is still waiting to hear");
}

#[test]
fn a_repeated_event_id_is_acted_on_once_and_memory_is_bounded() {
    let stream = Stream::default();
    assert!(stream.first_sighting(Some("ev-1")));
    assert!(!stream.first_sighting(Some("ev-1")), "Sendblue may send an event twice");
    assert!(!stream.first_sighting(Some(" ev-1 ")));
    assert!(stream.first_sighting(None) && stream.first_sighting(None), "no id can't be a known repeat");
    assert!(stream.first_sighting(Some("")));
    for index in 0..MAX_EVENT_IDS {
        assert!(stream.first_sighting(Some(&format!("x{index}"))));
    }
    assert!(stream.first_sighting(Some("ev-1")), "the oldest id has been forgotten");
    assert_eq!(stream.event_ids.lock().unwrap().0.len(), MAX_EVENT_IDS);
}

#[test]
fn the_types_filter_names_only_events_sendblue_accepts() {
    // Sendblue's answer to an unknown name, read live on 2026-12-11.
    let accepted = ["message.received", "message.created", "message.updated", "typing.changed", "line.assigned",
        "line.unassigned", "line.status.changed", "line.blocked", "contact.created"];
    for kind in EVENT_TYPES.split(',') {
        assert!(accepted.contains(&kind), "{kind} would make Sendblue refuse the stream");
    }
}

// ----- line health --------------------------------------------------------

#[test]
fn the_line_snapshot_names_trouble_and_silence_is_fine() {
    let body = json!({"status":"OK","data":[
        {"worker_id":"w","sendblue_number":LINE,"status":"ONLINE","degraded_since":null,"assignment":"shared"},
        {"worker_id":"x","sendblue_number":"+15550001111","status":"DEGRADED","degraded_since":"2026-12-10T00:00:00Z"}
    ],"snapshot_at":"2026-12-11T00:00:00Z"});
    let found = health_from_snapshot(&body, &[LINE.into(), "+15550001111".into(), "+15550002222".into()]);
    assert_eq!(found[0].1, LineHealth { status: "ONLINE".into(), note: None });
    assert_eq!(found[1].1.status, "DEGRADED");
    assert!(found[1].1.note.as_deref().unwrap().contains("2026-12-10"));
    assert_eq!(found[2].1.status, "UNASSIGNED", "a line the account no longer lists");
}

#[test]
fn line_events_only_move_their_own_line() {
    let blocked = health_from_event("line.blocked", &json!({"sendblue_number": LINE}), LINE).unwrap();
    assert_eq!(blocked.status, "BLOCKED");
    assert!(blocked.note.unwrap().contains("blocked"));
    assert!(health_from_event("line.blocked", &json!({"sendblue_number": "+15550001111"}), LINE).is_none());
    let back = health_from_event("line.status.changed", &json!({"sendblue_number": LINE, "status": "ONLINE"}), LINE).unwrap();
    assert_eq!(back, LineHealth { status: "ONLINE".into(), note: None });
    assert!(health_from_event("line.status.changed", &json!({"sendblue_number": LINE}), LINE).is_none(), "no status, no verdict");
    assert_eq!(health_from_event("line.unassigned", &json!({"number": LINE}), LINE).unwrap().status, "UNASSIGNED");
}

#[test]
fn a_snapshot_without_a_data_list_gives_no_verdict() {
    assert!(health_from_snapshot(&json!({"status":"OK"}), &[LINE.into()]).is_empty());
    assert!(health_from_snapshot(&json!({"status":"OK","data":null}), &[LINE.into()]).is_empty());
    let empty = health_from_snapshot(&json!({"status":"OK","data":[]}), &[LINE.into()]);
    assert_eq!(empty[0].1.status, "UNASSIGNED", "an empty list does name the line as gone");
}

// ----- the wire -----------------------------------------------------------

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
}

/// A stand-in for Sendblue. `/api/v2/events` answers with the next script in
/// `streams` (frames written with a short pause between them, then the
/// connection closes, or stays open while `hold` is set); `lines/state` and
/// `messages` answer canned JSON.
struct Wire {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Wire {
    fn count(&self, prefix: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|seen| seen.method == "GET" && seen.path.starts_with(prefix)).count()
    }
}

async fn wire(streams: Vec<(Vec<String>, bool)>, lines: Value) -> Wire {
    wire_with(streams, lines, json!([])).await
}

/// As `wire`, with `updates` served to the outbound delivery-repair query.
async fn wire_with(streams: Vec<(Vec<String>, bool)>, lines: Value, updates: Value) -> Wire {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let scripts = Arc::new(Mutex::new(std::collections::VecDeque::from(streams)));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let record = record.clone();
            let scripts = scripts.clone();
            let lines = lines.clone();
            let updates = updates.clone();
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                    }
                }
                let head = String::from_utf8_lossy(&buffer).to_string();
                let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let path = parts.next().unwrap_or_default().to_owned();
                record.lock().unwrap().push(Seen { method, path: path.clone() });
                if path.starts_with("/api/v2/events") {
                    let script = scripts.lock().unwrap().pop_front();
                    let Some((frames, hold)) = script else {
                        let _ = socket.write_all(b"HTTP/1.1 503 X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                        return;
                    };
                    let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").await;
                    for frame in frames {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        if socket.write_all(frame.as_bytes()).await.is_err() {
                            return;
                        }
                        let _ = socket.flush().await;
                    }
                    if hold {
                        // Keep the socket open until the client goes away.
                        let mut sink = [0u8; 64];
                        let _ = socket.read(&mut sink).await;
                    }
                    return;
                }
                let body = if path.starts_with("/api/v2/lines/state") {
                    lines.to_string()
                } else if path.contains("is_outbound=true") {
                    json!({"status": "OK", "data": updates, "pagination": {"total": 1}}).to_string()
                } else {
                    json!({"status": "OK", "data": [], "pagination": {"total": 0}}).to_string()
                };
                let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    Wire { base, seen }
}

fn sse(kind: &str, data: Value) -> String {
    format!("data: {}\n\n", json!({"id": format!("ev-{kind}"), "type": kind, "occurred_at": "2026-12-11T00:00:00Z", "version": 1, "data": data}))
}

struct Setup {
    _guard: std::sync::MutexGuard<'static, ()>,
    host: Arc<Host>,
    dir: PathBuf,
}

impl Drop for Setup {
    fn drop(&mut self) {
        if let Some(handle) = self.host.sendblue_stream.task.lock().unwrap().take() {
            handle.abort();
        }
        std::env::remove_var("SENDBLUE_API_BASE");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Setup {
    fn path(&self) -> PathBuf {
        self.host.sendblue_path("a")
    }
    fn state(&self) -> State {
        read_state(&self.path())
    }
}

async fn setup(base: &str) -> Setup {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let guard = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    std::env::set_var("SENDBLUE_API_BASE", base);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("sendblue-stream-{}-{}-{seq}", std::process::id(), now()));
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("host-id"), "h").unwrap();
    apex_adapters::keys::use_file(&data);
    apex_adapters::keys::save(super::super::KEY_ID, "key-id").unwrap();
    apex_adapters::keys::save(super::super::KEY_SECRET, "secret").unwrap();
    let host = crate::Host::new(crate::HostPaths { data: data.clone(), downloads: None }, tokio::runtime::Handle::current());
    let assistant: PersonalAssistant = serde_json::from_value(json!({
        "id":"a","name":"Alfred","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,
        "revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},
        "messages":[],"events":[],"tasks":[],"privacy":{"localOnly":false},
        "sendblue":{"sendblueNumber":LINE,"ownerNumber":OWNER,"enabled":true,"notices":"off"}
    })).unwrap();
    host.store().save_personal(&crate::personal::PersonalDocument { version: 1, assistants: vec![assistant], extra: Default::default() }).unwrap();
    write_state(&host.sendblue_path("a"), &State { watermark: Some("2020-01-01T00:00:00Z".into()), ..State::default() }).unwrap();
    Setup { _guard: guard, host, dir }
}

async fn until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stream_rings_the_doorbell_confirms_delivery_and_reports_the_line() {
    let lines = json!({"status":"OK","data":[{"worker_id":"w","sendblue_number":LINE,"status":"ONLINE","degraded_since":null,"assignment":"shared"}],"snapshot_at":"x"});
    let first = vec![
        "retry: 600\n: ready\n\n".to_owned(),
        sse("message.updated", json!({"message_handle": "out-1", "status": "DELIVERED", "sendblue_number": LINE})),
        sse("line.blocked", json!({"sendblue_number": LINE})),
    ];
    let second = vec![": ready\n\n".to_owned(), sse("message.received", json!({"from_number": OWNER, "sendblue_number": LINE, "is_outbound": false}))];
    let wire = wire(vec![(first, false), (second, true)], lines).await;
    let setup = setup(&wire.base).await;
    let mut state = setup.state();
    state.unclear = vec!["m1".into()];
    record(&mut state, "out-1", Some("m1"), 1, 1);
    write_state(&setup.path(), &state).unwrap();

    setup.host.personal_sendblue_stream_tick();
    until("the stream opens and reads the line state", || wire.count("/api/v2/lines/state") >= 1).await;
    // Opening asks for an immediate catch-up poll.
    assert!(setup.host.sendblue.due(now()));
    until("delivery clears the unclear reply", || setup.state().unclear.is_empty()).await;
    assert_eq!(setup.state().delivery.last_status.as_deref(), Some("DELIVERED"));
    until("the blocked line shows", || setup.host.sendblue_stream.line(LINE).is_some_and(|line| line.status == "BLOCKED")).await;
    let status = setup.host.personal_sendblue_status("a").unwrap();
    assert_eq!(status.line_status.as_deref(), Some("BLOCKED"));
    assert!(status.line_health_note.unwrap().contains("blocked"));
    assert_eq!(status.last_delivery_status.as_deref(), Some("DELIVERED"));

    // The server closes; the stream comes back on its own, and a text rings.
    until("it reconnects after the server closes", || wire.count("/api/v2/events") >= 2).await;
    until("the second connection is up", || setup.host.sendblue_stream.connected()).await;
    setup.host.sendblue.defer(now() + 60_000);
    setup.host.sendblue_stream.last_fetch.store(now(), Ordering::SeqCst);
    until("a received text reaches the debounce", || setup.host.sendblue_stream.typing.lock().unwrap().get(LINE).is_some_and(|line| line.received_at > 0)).await;
    assert!(setup.host.sendblue.due(now()) && setup.host.sendblue_stream.force_fetch.load(Ordering::SeqCst), "and makes a poll due now");
    assert!(setup.host.personal_sendblue_status("a").unwrap().stream_connected);
    // That poll does ask Sendblue, even inside the thirty-second window.
    let before = wire.count("/api/v2/messages");
    setup.host.personal_sendblue_pass().await;
    assert_eq!(wire.count("/api/v2/messages"), before + 1);
    // And the next pass, with no doorbell, leaves Sendblue alone.
    setup.host.sendblue.defer(0);
    setup.host.personal_sendblue_pass().await;
    assert_eq!(wire.count("/api/v2/messages"), before + 1, "stream up: no fetch inside thirty seconds");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_only_closes_the_stream_and_nothing_reconnects() {
    let lines = json!({"status":"OK","data":[{"sendblue_number":LINE,"status":"ONLINE"}]});
    let wire = wire(vec![(vec![": ready\n\n".to_owned()], true), (vec![": ready\n\n".to_owned()], true)], lines).await;
    let setup = setup(&wire.base).await;
    setup.host.personal_sendblue_stream_tick();
    until("the stream opens", || setup.host.sendblue_stream.connected()).await;
    setup.host.change_assistant("a", |assistant| {
        assistant.privacy.local_only = true;
        Ok(())
    }).unwrap();
    setup.host.personal_sendblue_stream_tick();
    assert!(!setup.host.sendblue_stream.connected(), "closed at once");
    assert!(setup.host.sendblue_stream.task.lock().unwrap().is_none());
    assert!(!setup.host.personal_sendblue_status("a").unwrap().stream_connected);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(wire.count("/api/v2/events"), 1, "no new connection while local-only is on");
    // And a pause, after local-only is lifted, keeps it closed too.
    setup.host.change_assistant("a", |assistant| {
        assistant.privacy.local_only = false;
        assistant.paused = true;
        Ok(())
    }).unwrap();
    setup.host.personal_sendblue_stream_tick();
    assert!(setup.host.sendblue_stream.task.lock().unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typing_after_a_text_holds_pickup_and_its_stop_releases_it() {
    let lines = json!({"status":"OK","data":[{"sendblue_number":LINE,"status":"ONLINE"}]});
    let frames = vec![
        ": ready\n\n".to_owned(),
        sse("message.received", json!({"from_number": OWNER, "sendblue_number": LINE})),
        sse("typing.changed", json!({"number": OWNER, "from_number": LINE, "is_typing": true})),
    ];
    let wire = wire(vec![(frames, true)], lines).await;
    let setup = setup(&wire.base).await;
    setup.host.personal_sendblue_stream_tick();
    until("the stream opens", || setup.host.sendblue_stream.connected()).await;
    until("the text is held while the owner types", || setup.host.sendblue_stream.held_until(now()).is_some()).await;
    let release = setup.host.sendblue_stream.held_until(now()).unwrap();
    assert!(release <= now() + CEILING_MS, "never more than eight seconds");
    assert!(!setup.host.sendblue_stream.fetch_due(now()), "no pickup mid-sentence");
    // A stranger typing doesn't move it.
    setup.host.sendblue_stream_event(AccountEvent { id: None, kind: "typing.changed".into(), occurred_at: None, version: None, data: json!({"number": "+15550001111", "is_typing": false}) }).await;
    assert_eq!(setup.host.sendblue_stream.held_until(now()), Some(release));
    // The owner stops: three seconds of quiet, then the fetch is due.
    setup.host.sendblue_stream_event(AccountEvent { id: None, kind: "typing.changed".into(), occurred_at: None, version: None, data: json!({"number": OWNER, "is_typing": false}) }).await;
    let quiet = setup.host.sendblue_stream.held_until(now()).unwrap();
    assert!(quiet <= now() + QUIET_MS && quiet <= release);
    until("released after the quiet", || setup.host.sendblue_stream.fetch_due(now())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconnect_repairs_delivery_updates_the_stream_missed() {
    let lines = json!({"status":"OK","data":[{"sendblue_number":LINE,"status":"ONLINE"}]});
    let updates = json!([
        {"message_handle": "out-1", "status": "DELIVERED", "is_outbound": true, "sendblue_number": LINE},
        {"message_handle": "not-ours", "status": "ERROR", "is_outbound": true, "sendblue_number": LINE}
    ]);
    let wire = wire_with(vec![(vec![": ready\n\n".to_owned()], true)], lines, updates).await;
    let setup = setup(&wire.base).await;
    let mut state = setup.state();
    state.unclear = vec!["m1".into()];
    record(&mut state, "out-1", Some("m1"), 1, now());
    write_state(&setup.path(), &state).unwrap();

    setup.host.personal_sendblue_stream_tick();
    until("the missed delivery is repaired", || setup.state().unclear.is_empty()).await;
    let state = setup.state();
    assert_eq!(state.delivery.last_status.as_deref(), Some("DELIVERED"));
    assert!(state.delivery.last_failure.is_none(), "someone else's failed message is not ours to report");
    let seen = wire.seen.lock().unwrap().clone();
    let events = seen.iter().find(|seen| seen.path.starts_with("/api/v2/events")).unwrap();
    assert!(events.path.contains("types=message.received"), "{}", events.path);
    let repair = seen.iter().find(|seen| seen.path.contains("is_outbound=true")).unwrap();
    assert!(repair.path.contains("updated_at_gte=") && repair.path.contains("sendblue_number="), "{}", repair.path);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_waiting_means_no_repair_request() {
    let lines = json!({"status":"OK","data":[{"sendblue_number":LINE,"status":"ONLINE"}]});
    let wire = wire(vec![(vec![": ready\n\n".to_owned()], true)], lines).await;
    let setup = setup(&wire.base).await;
    setup.host.personal_sendblue_stream_tick();
    until("the stream opens and reads the line state", || wire.count("/api/v2/lines/state") >= 1).await;
    assert_eq!(wire.seen.lock().unwrap().iter().filter(|seen| seen.path.contains("is_outbound=true")).count(), 0);
}

#[tokio::test]
async fn a_stopped_personal_worker_releases_its_line_while_the_host_stays_up() {
    let wire = wire(vec![(vec![": ready\n\n".into()], true)], json!([])).await;
    let setup = setup(&wire.base).await;
    let host = &setup.host;
    let root = host.sendblue_listener_dir().unwrap();
    let other = super::super::listeners::Listeners::default();
    other.sync(Some(&root), [LINE].into_iter());
    let warning = || other.warning(Some(&root), LINE);
    let tools = crate::personal_worker::WorkerTools {
        reason: Arc::new(|_, _, _| panic!("no messages to answer")),
        execute: Arc::new(|_, _| panic!("no operations to run")),
        tool: Arc::new(|_| None),
    };

    for _ in 0..2 {
        assert_eq!(warning(), None);
        host.start_personal_worker_with(tools.clone()).unwrap();
        until("the worker registers the line", || warning().is_some_and(|note| note.contains("duplicate replies"))).await;
        let worker = host.personal_worker.lock().unwrap().take().unwrap();
        worker.abort();
        assert!(worker.await.unwrap_err().is_cancelled());
        assert_eq!(warning(), None, "a stopped worker cannot answer texts");
        assert!(host.personal_sendblue_status("a").unwrap().enabled);
    }
}

#[tokio::test]
async fn duplicate_warning_follows_active_local_lines_without_changing_texting() {
    let wire = wire(vec![], json!([])).await;
    let setup = setup(&wire.base).await;
    let host = &setup.host;
    let root = host.sendblue_listener_dir().unwrap();
    let other = super::super::listeners::Listeners::default();
    let sees_host = || other.warning(Some(&root), LINE).is_some();
    let status = || host.personal_sendblue_status("a").unwrap();
    assert!(status().line_warning.is_none());
    assert!(!sees_host(), "viewing settings never advertises a listener");

    host.personal_sendblue_stream_tick();
    assert!(sees_host(), "the worker advertises without an open settings page");
    other.sync(Some(&root), [LINE].into_iter());
    let both = status();
    assert!(both.enabled && both.connected);
    assert!(both.line_warning.as_deref().unwrap().contains("duplicate replies"));
    assert!(both.line_health_note.is_none());
    assert!(sees_host());

    for reason in ["pause", "local only", "remote", "archived"] {
        host.change_assistant("a", |assistant| {
            assistant.paused = reason == "pause";
            assistant.privacy.local_only = reason == "local only";
            assistant.host_id = if reason == "remote" { "away" } else { "h" }.into();
            assistant.archived_at = (reason == "archived").then_some(1);
            Ok(())
        }).unwrap();
        host.personal_sendblue_stream_tick();
        assert!(!sees_host(), "{reason}");
        assert!(status().line_warning.is_none(), "{reason}");
    }
    host.change_assistant("a", |assistant| { assistant.archived_at = None; Ok(()) }).unwrap();
    host.personal_sendblue_stream_tick();
    assert!(sees_host());
    let mut cfg = Configure::load(&host.personal_get("a").unwrap());
    cfg.enabled = false;
    assert!(host.personal_sendblue_configure("a", cfg.clone()).await.unwrap().line_warning.is_none());
    host.personal_sendblue_stream_tick();
    assert!(!sees_host());
    cfg.enabled = true;
    assert!(host.personal_sendblue_configure("a", cfg.clone()).await.unwrap().line_warning.is_some());
    host.personal_sendblue_stream_tick();
    assert!(sees_host());

    // A key provided by the environment is a valid fallback for a removed key.
    if std::env::var_os(super::super::KEY_SECRET).is_none() {
        apex_adapters::keys::remove(super::super::KEY_SECRET).unwrap();
        host.personal_sendblue_stream_tick();
        assert!(!sees_host());
        assert!(status().line_warning.is_none());
        apex_adapters::keys::save(super::super::KEY_SECRET, "secret").unwrap();
        host.personal_sendblue_stream_tick();
        assert!(sees_host());
    }
    cfg.sendblue_number = "+15550002222".into();
    let changed = host.personal_sendblue_configure("a", cfg.clone()).await.unwrap();
    assert!(changed.line_warning.is_none());
    host.personal_sendblue_stream_tick();
    assert!(!sees_host());
    assert!(other.warning(Some(&root), &cfg.sendblue_number).is_some());
    host.personal_sendblue_disconnect("a").await.unwrap();
    host.personal_sendblue_stream_tick();
    assert!(other.warning(Some(&root), &cfg.sendblue_number).is_none());
    assert!(wire.seen.lock().unwrap().iter().all(|req| req.method != "POST"));
}
