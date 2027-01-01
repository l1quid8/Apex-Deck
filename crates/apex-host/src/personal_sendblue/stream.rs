//! Sendblue's live account stream (`GET /api/v2/events`), as a doorbell for
//! the poller rather than a second way in.
//!
//! Nothing here starts a request. A `message.received` only makes the next
//! poll happen now, and the poll still applies every check it always did:
//! iMessage only, the owner's exact number, no tapbacks, no history. So the
//! stream can be wrong, late, duplicated or gone without changing what Alfred
//! is allowed to do. It can only make him faster.
//!
//! Besides the doorbell it carries three things the poll can't:
//!
//! - typing: while the owner is still typing after a text, pickup waits up to
//!   three seconds after they stop and never more than eight seconds in all,
//!   so "wait, also…" lands in the same turn and a lost "stopped typing" can
//!   never stall a message;
//! - delivery: `message.updated` says whether a reply really arrived, so an
//!   unclear reply can be cleared and a failed one is reported (never resent);
//! - line health: a blocked, degraded or reassigned line shows in Connections.
//!
//! The connection is outbound, so nothing is exposed. It is open only while a
//! local, unpaused, network-allowed assistant has texting switched on, and it
//! closes as soon as none does. While it is up the background poll stretches
//! from five seconds to thirty; when it drops the poll is back to five at once.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{base, e164, iso, push_bounded, read_state, write_state, Configure, Keys, State, MAX_SENT};
use crate::personal::now;
use crate::Host;

/// While the stream is up, a background poll this often is enough to catch
/// anything it missed.
const STREAM_FETCH_MS: u64 = 30_000;
/// Sendblue sends a keepalive every 15 seconds. Three missed ones is a dead
/// connection, however open the socket looks.
const WATCHDOG_MS: u64 = 45_000;
/// How often an open stream checks it is still wanted.
const CHECK_MS: u64 = 5_000;
/// Reconnect backoff ceiling.
const MAX_BACKOFF_MS: u64 = 60_000;
/// Pickup waits this long after the owner stops typing…
const QUIET_MS: u64 = 3_000;
/// …and never longer than this after the text arrived.
const CEILING_MS: u64 = 8_000;
/// Typing that starts this soon after a text counts as a follow-up to it.
const RECENT_MS: u64 = 2_000;
/// Outbound handles remembered for delivery updates.
const MAX_DELIVERIES: usize = 500;
/// Event ids remembered to drop a repeat, as Sendblue asks clients to.
const MAX_EVENT_IDS: usize = 512;
/// A connection that dies sooner than this after opening counts as a failure,
/// so a stream that opens and drops at once backs off instead of hammering.
const MIN_HEALTHY_MS: u64 = 10_000;
/// The only events asked for. Sendblue rejects an unknown name with a 400, so
/// this list is checked against its answer, not guessed.
const EVENT_TYPES: &str = "message.received,message.updated,typing.changed,line.assigned,line.unassigned,line.status.changed,line.blocked";
/// Delivery repair looks back this far before the oldest unsettled reply.
const REPAIR_SLACK_MS: u64 = 60_000;

// ---------------------------------------------------------------------------
// Server-sent events
// ---------------------------------------------------------------------------

/// One dispatched SSE frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub event: Option<String>,
    pub id: Option<String>,
    pub data: String,
}

/// An incremental `text/event-stream` reader. Bytes go in as they arrive, in
/// any split; whole frames come out. Comments (`: keepalive`) are dropped,
/// `retry:` is remembered, and CRLF, LF and lone CR all end a line.
#[derive(Default)]
pub(crate) struct Parser {
    line: Vec<u8>,
    /// The previous byte was a CR, so an LF right after it is the same line end.
    after_cr: bool,
    event: Option<String>,
    id: Option<String>,
    data: Vec<String>,
    /// The server's reconnect hint, in milliseconds.
    pub retry: Option<u64>,
}

impl Parser {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Vec<Frame> {
        let mut out = Vec::new();
        for &byte in bytes {
            if self.after_cr {
                self.after_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' => {
                    self.after_cr = true;
                    self.end_line(&mut out);
                }
                b'\n' => self.end_line(&mut out),
                _ => self.line.push(byte),
            }
        }
        out
    }

    fn end_line(&mut self, out: &mut Vec<Frame>) {
        let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
        if line.is_empty() {
            // A blank line dispatches whatever was gathered. Nothing gathered
            // (two blank lines, or a keepalive) dispatches nothing.
            if !self.data.is_empty() || self.event.is_some() {
                out.push(Frame { event: self.event.take(), id: self.id.clone(), data: std::mem::take(&mut self.data).join("\n") });
            }
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line.as_str(), ""),
        };
        match field {
            "data" => self.data.push(value.to_owned()),
            "event" => self.event = Some(value.to_owned()),
            "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
            "retry" => {
                if let Ok(ms) = value.trim().parse::<u64>() {
                    self.retry = Some(ms);
                }
            }
            _ => {}
        }
    }
}

/// Sendblue's account event: `{id, type, occurred_at, version, data}`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AccountEvent {
    pub id: Option<String>,
    pub kind: String,
    pub occurred_at: Option<String>,
    pub version: Option<Value>,
    pub data: Value,
}

impl AccountEvent {
    /// The type comes from the JSON, or from the frame's `event:` line when the
    /// JSON doesn't say. A frame that isn't JSON, or has no type, is skipped.
    pub(crate) fn from_frame(frame: &Frame) -> Option<AccountEvent> {
        let body: Value = serde_json::from_str(frame.data.trim()).ok()?;
        let kind = body.get("type").and_then(Value::as_str).map(str::to_owned)
            .or_else(|| frame.event.clone().filter(|event| !event.is_empty() && event != "message"))?;
        let data = match body.get("data") {
            Some(data) if data.is_object() => data.clone(),
            _ => body.clone(),
        };
        Some(AccountEvent {
            id: body.get("id").and_then(Value::as_str).map(str::to_owned).or_else(|| frame.id.clone()),
            kind,
            occurred_at: body.get("occurred_at").and_then(Value::as_str).map(str::to_owned),
            version: body.get("version").cloned(),
            data,
        })
    }
}

fn text<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty())
}

/// Every number a payload names under any of `keys`, normalised.
fn numbers(data: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter().filter_map(|key| text(data, key)).filter_map(e164).collect()
}

/// Does this payload concern `line`? Sendblue's fields swap meaning between
/// events (`from_number` is the sender on a text but the line on a typing
/// indicator), so the owner's own number is set aside and any other number
/// named must include the line. A payload that names nothing else is given the
/// benefit of the doubt: the worst a wrong match does is poll early.
fn about_line(data: &Value, line: &str, owner: &str) -> bool {
    let named: Vec<String> = numbers(data, &["sendblue_number", "from_number", "to_number", "line", "number"])
        .into_iter().filter(|number| number != owner).collect();
    named.is_empty() || named.iter().any(|number| number == line)
}

/// `is_typing`, `typing`, or a `state` word. `None` when the payload doesn't say.
pub(crate) fn typing_of(data: &Value) -> Option<bool> {
    for key in ["is_typing", "typing", "isTyping"] {
        if let Some(on) = data.get(key).and_then(Value::as_bool) {
            return Some(on);
        }
    }
    let state = text(data, "state").or_else(|| text(data, "status"))?.to_ascii_lowercase();
    match state.as_str() {
        "start" | "started" | "typing" | "on" | "active" => Some(true),
        "stop" | "stopped" | "idle" | "off" | "inactive" | "paused" => Some(false),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Typing debounce
// ---------------------------------------------------------------------------

/// What the poller should do after a stream event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wake {
    Now,
    At(u64),
    Nothing,
}

/// One line's typing state. Pure, so the timing rules can be tested exactly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Typing {
    received_at: u64,
    /// When the held text arrived; the eight-second ceiling counts from here.
    held_since: Option<u64>,
    release_at: u64,
}

impl Typing {
    /// A text arriving ends the typing that produced it, so it is picked up
    /// at once. Only typing that starts *after* a text holds it (see
    /// [`Typing::typing`]); a "typing" flag left over from before the text can
    /// never make every text wait out the ceiling when Sendblue sends no stop.
    pub(crate) fn received(&mut self, at: u64) -> Wake {
        self.received_at = at;
        self.held_since = None;
        self.release_at = 0;
        Wake::Now
    }

    pub(crate) fn typing(&mut self, at: u64, on: bool) -> Wake {
        if on {
            if let Some(since) = self.held_since {
                self.release_at = since + CEILING_MS;
                return Wake::At(self.release_at);
            }
            if self.received_at > 0 && at.saturating_sub(self.received_at) <= RECENT_MS {
                self.held_since = Some(self.received_at);
                self.release_at = self.received_at + CEILING_MS;
                return Wake::At(self.release_at);
            }
            return Wake::Nothing;
        }
        match self.held_since {
            Some(since) => {
                self.release_at = (at + QUIET_MS).min(since + CEILING_MS);
                Wake::At(self.release_at)
            }
            None => Wake::Nothing,
        }
    }

    /// When pickup may go ahead, while it is being held.
    pub(crate) fn held_until(&mut self, at: u64) -> Option<u64> {
        self.held_since?;
        if at >= self.release_at {
            self.held_since = None;
            return None;
        }
        Some(self.release_at)
    }
}

// ---------------------------------------------------------------------------
// Delivery
// ---------------------------------------------------------------------------

/// One part Sendblue accepted, waiting for its fate.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutboundDelivery {
    pub message_handle: String,
    /// The reply this part belongs to; `None` for a test text.
    #[serde(default)]
    pub message_id: Option<String>,
    /// How many parts that reply was sent in.
    #[serde(default = "one")]
    pub parts: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub updated_at: u64,
}

fn one() -> u32 {
    1
}

/// Saved with the rest of the line's state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Deliveries {
    #[serde(default)]
    outbound: Vec<OutboundDelivery>,
    #[serde(default)]
    pub last_status: Option<String>,
    /// Why the newest failed reply didn't arrive. Kept apart from
    /// `last_error`, which every good poll clears; this one stays until a
    /// later reply is delivered.
    #[serde(default)]
    pub last_failure: Option<String>,
}

fn delivered(status: &str) -> bool {
    matches!(status, "DELIVERED" | "READ")
}

fn failed(status: &str) -> bool {
    matches!(status, "ERROR" | "DECLINED" | "FAILED")
}

/// Later states win; an older event arriving late can't undo a newer one.
fn rank(status: &str) -> u8 {
    match status {
        "SENT" => 1,
        "DELIVERED" | "ERROR" | "DECLINED" | "FAILED" => 2,
        "READ" => 3,
        _ => 0,
    }
}

/// Remember a part Sendblue accepted, so its delivery update can find it.
pub(crate) fn record(state: &mut State, handle: &str, message_id: Option<&str>, parts: u32, at: u64) {
    let handle = handle.trim();
    if handle.is_empty() || state.delivery.outbound.iter().any(|known| known.message_handle.eq_ignore_ascii_case(handle)) {
        return;
    }
    state.delivery.outbound.push(OutboundDelivery {
        message_handle: handle.to_owned(),
        message_id: message_id.map(str::to_owned),
        parts: parts.max(1),
        status: "QUEUED".into(),
        error_message: None,
        updated_at: at,
    });
    if state.delivery.outbound.len() > MAX_DELIVERIES {
        let extra = state.delivery.outbound.len() - MAX_DELIVERIES;
        state.delivery.outbound.drain(..extra);
    }
}

/// Apply a `message.updated`. True if the state changed and should be saved.
///
/// A reply is cleared from "may not have arrived" only when every one of its
/// parts is confirmed: one delivered part says nothing about a part that never
/// got a handle. A failure is reported and the reply is marked unclear — it is
/// never sent again.
pub(crate) fn apply_update(state: &mut State, handle: &str, status: &str, error: Option<String>, at: u64) -> bool {
    let status = status.trim().to_ascii_uppercase();
    let Some(index) = state.delivery.outbound.iter().position(|known| known.message_handle.eq_ignore_ascii_case(handle.trim())) else {
        return false;
    };
    let known = &mut state.delivery.outbound[index];
    if status.is_empty() || status == known.status || rank(&status) < rank(&known.status) {
        return false;
    }
    known.status = status.clone();
    known.error_message = error.clone();
    known.updated_at = at;
    let message_id = known.message_id.clone();
    let parts = known.parts;
    state.delivery.last_status = Some(status.clone());
    if delivered(&status) {
        state.delivery.last_failure = None;
        if let Some(id) = message_id {
            let confirmed = state.delivery.outbound.iter()
                .filter(|part| part.message_id.as_deref() == Some(id.as_str()) && delivered(&part.status))
                .count();
            if confirmed >= parts as usize {
                state.unclear.retain(|unclear| unclear != &id);
            }
        }
    } else if failed(&status) {
        let why = error.map(|reason| format!(": {reason}")).unwrap_or_default();
        match message_id {
            Some(id) => {
                push_bounded(&mut state.unclear, id, MAX_SENT);
                state.delivery.last_failure = Some(format!("Sendblue couldn't deliver a reply{why}. It is not sent again."));
            }
            None => state.delivery.last_failure = Some(format!("Sendblue couldn't deliver the test text{why}.")),
        }
    }
    true
}

/// The most specific reason Sendblue gave.
fn reason_of(data: &Value) -> Option<String> {
    ["error_reason", "error_message", "error_detail", "error_key"].iter().find_map(|key| text(data, key)).map(str::to_owned)
}

// ---------------------------------------------------------------------------
// Line health
// ---------------------------------------------------------------------------

/// What Sendblue last said about a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineHealth {
    pub status: String,
    pub note: Option<String>,
}

pub(crate) fn health(number: &str, status: &str, degraded_since: Option<&str>) -> LineHealth {
    let status = status.trim().to_ascii_uppercase();
    let note = match status.as_str() {
        "ONLINE" | "" => None,
        "BLOCKED" => Some(format!("Sendblue reports {number} is blocked, so texts may not get through. Check the Sendblue dashboard.")),
        "DEGRADED" => Some(match degraded_since {
            Some(since) => format!("Sendblue reports {number} has been degraded since {since}. Texts may be slow or fail."),
            None => format!("Sendblue reports {number} is degraded. Texts may be slow or fail."),
        }),
        "UNASSIGNED" => Some(format!("{number} is no longer assigned to your Sendblue account, so texts to it won't reach this assistant. Pick the line Sendblue shows now and save it here.")),
        other => Some(format!("Sendblue reports {number} as {}. Texts may not get through.", other.to_ascii_lowercase())),
    };
    LineHealth { status, note }
}

/// The health of each of `lines` in a `GET /api/v2/lines/state` answer. A line
/// the account no longer lists is unassigned. An answer with no `data` list
/// says nothing about any line, so it gives no verdict at all rather than
/// calling every line unassigned.
pub(crate) fn health_from_snapshot(body: &Value, lines: &[String]) -> Vec<(String, LineHealth)> {
    let Some(entries) = body.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    lines.iter().map(|line| {
        let entry = entries.iter().find(|entry| text(entry, "sendblue_number").and_then(e164).as_deref() == Some(line.as_str()));
        let found = match entry {
            Some(entry) => health(line, text(entry, "status").unwrap_or("ONLINE"), text(entry, "degraded_since")),
            None => health(line, "UNASSIGNED", None),
        };
        (line.clone(), found)
    }).collect()
}

/// A `line.*` event's verdict for `line`, if it concerns that line.
pub(crate) fn health_from_event(kind: &str, data: &Value, line: &str) -> Option<LineHealth> {
    let named = numbers(data, &["sendblue_number", "number", "line"]);
    if !named.iter().any(|number| number == line) {
        return None;
    }
    let status = text(data, "status");
    Some(match kind {
        "line.blocked" => health(line, "BLOCKED", None),
        "line.unassigned" => health(line, "UNASSIGNED", None),
        "line.assigned" => health(line, status.unwrap_or("ONLINE"), text(data, "degraded_since")),
        _ => health(line, status?, text(data, "degraded_since")),
    })
}

// ---------------------------------------------------------------------------
// The controller
// ---------------------------------------------------------------------------

/// The stream's place on `Host`. Cheap to read from the poll loop.
pub(crate) struct Stream {
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    connected: AtomicBool,
    /// A `message.received` asked for a fetch that hasn't happened yet.
    force_fetch: AtomicBool,
    last_fetch: AtomicU64,
    /// The earliest pass the stream asked for since the last one began.
    requested: AtomicU64,
    typing: Mutex<HashMap<String, Typing>>,
    lines: Mutex<HashMap<String, LineHealth>>,
    /// Recent event ids, oldest first, plus a set for the lookup.
    event_ids: Mutex<(VecDeque<String>, HashSet<String>)>,
}

impl Default for Stream {
    fn default() -> Stream {
        Stream {
            task: Mutex::default(),
            connected: AtomicBool::new(false),
            force_fetch: AtomicBool::new(false),
            last_fetch: AtomicU64::new(0),
            requested: AtomicU64::new(u64::MAX),
            typing: Mutex::default(),
            lines: Mutex::default(),
            event_ids: Mutex::default(),
        }
    }
}

impl Stream {
    pub(crate) fn connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    pub(crate) fn line(&self, number: &str) -> Option<LineHealth> {
        self.lines.lock().unwrap_or_else(|error| error.into_inner()).get(number).cloned()
    }

    fn set_line(&self, number: String, health: LineHealth) {
        self.lines.lock().unwrap_or_else(|error| error.into_inner()).insert(number, health);
    }

    /// The earliest moment a held pickup may go ahead, if any line is held.
    fn held_until(&self, at: u64) -> Option<u64> {
        let mut typing = self.typing.lock().unwrap_or_else(|error| error.into_inner());
        typing.values_mut().filter_map(|line| line.held_until(at)).min()
    }

    /// Called as a pass begins: whatever the stream asked for is being served.
    pub(crate) fn begin_pass(&self) {
        self.requested.store(u64::MAX, Ordering::SeqCst);
    }

    /// Should this pass ask Sendblue for new texts? Always without the stream;
    /// with it, when a text is known to be waiting or thirty seconds have
    /// gone by — and never while the owner is still typing a follow-up.
    pub(crate) fn fetch_due(&self, at: u64) -> bool {
        if self.held_until(at).is_some() {
            return false;
        }
        let forced = self.force_fetch.swap(false, Ordering::SeqCst);
        if !self.connected() || forced || at >= self.last_fetch.load(Ordering::SeqCst).saturating_add(STREAM_FETCH_MS) {
            self.last_fetch.store(at, Ordering::SeqCst);
            return true;
        }
        false
    }

    /// When the next pass is due: the regular time, unless the stream asked for
    /// sooner while this pass ran or a held text is released before then.
    pub(crate) fn next_pass(&self, at: u64, regular: u64) -> u64 {
        let asked = self.requested.swap(u64::MAX, Ordering::SeqCst);
        let held = self.held_until(at).unwrap_or(u64::MAX);
        regular.min(asked).min(held)
    }

    /// True the first time an event id is seen. An event with no id can't be
    /// a known repeat, so it always counts as new; acting twice on one is
    /// harmless, since every action here is idempotent.
    pub(crate) fn first_sighting(&self, id: Option<&str>) -> bool {
        let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else { return true };
        let mut guard = self.event_ids.lock().unwrap_or_else(|error| error.into_inner());
        let (order, known) = &mut *guard;
        if !known.insert(id.to_owned()) {
            return false;
        }
        order.push_back(id.to_owned());
        while order.len() > MAX_EVENT_IDS {
            if let Some(old) = order.pop_front() {
                known.remove(&old);
            }
        }
        true
    }

    fn mark_down(&self) {
        self.connected.store(false, Ordering::SeqCst);
    }
}

impl Host {
    /// The lines this machine should be listening for: `(line, owner, assistant)`
    /// for every assistant that would poll here right now.
    fn sendblue_stream_lines(&self) -> Vec<(String, String, String)> {
        let Ok(assistants) = self.personal_list() else { return Vec::new() };
        assistants.into_iter().filter_map(|assistant| {
            let cfg = Configure::load(&assistant);
            if !cfg.enabled || !cfg.ready() || self.sendblue_paused(&assistant).is_some() {
                return None;
            }
            Some((cfg.sendblue_number, cfg.owner_number, assistant.id))
        }).collect()
    }

    /// Start the stream when an assistant here wants it, stop it the moment
    /// none does. Called from the worker loop, which every settings change wakes.
    pub(crate) fn personal_sendblue_stream_tick(self: &Arc<Self>) {
        let mut task = self.sendblue_stream.task.lock().unwrap_or_else(|error| error.into_inner());
        let running = task.as_ref().is_some_and(|handle| !handle.is_finished());
        let lines = self.sendblue_stream_lines();
        let wanted = !lines.is_empty();
        // Unrelated work wakes this loop too. Recheck keys on a line change or
        // a scheduled pass, without a Keychain read on every worker wake.
        if running && wanted && !self.sendblue.due(now()) && self.sendblue.listeners.covers(&lines) {
            return;
        }
        let ready = wanted && Keys::load().is_some();
        self.sendblue.listeners.sync(
            self.sendblue_listener_dir().as_deref(),
            lines.iter().filter(|_| ready).map(|(line, _, _)| line.as_str()),
        );
        if running && !wanted {
            if let Some(handle) = task.take() {
                handle.abort();
            }
            self.sendblue_stream.mark_down();
        } else if !running && ready {
            let owner = Arc::downgrade(self);
            *task = Some(self.runtime().spawn(run(owner)));
        }
    }

    /// Ask for a pass at `at` (or sooner, if one is already due sooner).
    fn sendblue_wake_at(&self, at: u64) {
        self.sendblue.next_poll.fetch_min(at, Ordering::SeqCst);
        self.sendblue_stream.requested.fetch_min(at, Ordering::SeqCst);
        self.personal_wake.notify_one();
    }

    /// A fresh connection may have missed texts while it was down: poll now,
    /// and find out how the lines are.
    async fn sendblue_stream_opened(&self, keys: &Keys) {
        self.sendblue_stream.connected.store(true, Ordering::SeqCst);
        self.sendblue_stream.force_fetch.store(true, Ordering::SeqCst);
        self.sendblue_wake_at(0);
        let wanted = self.sendblue_stream_lines();
        if wanted.is_empty() {
            return;
        }
        // The stream keeps no replay, so any delivery update sent while it was
        // down is gone. Ask the message list instead.
        for (line, _, assistant_id) in &wanted {
            self.sendblue_repair_deliveries(keys, line, assistant_id).await;
        }
        let lines: Vec<String> = wanted.into_iter().map(|(line, _, _)| line).collect();
        match fetch_lines(&base(), keys).await {
            Ok(body) => {
                for (line, found) in health_from_snapshot(&body, &lines) {
                    self.sendblue_stream.set_line(line, found);
                }
            }
            Err(error) => eprintln!("Sendblue line state: {error}"),
        }
    }

    /// Catch up on delivery updates the stream missed: every outbound message
    /// on this line updated since just before the oldest unsettled reply. Only
    /// replies this assistant recorded are touched, and only forward.
    async fn sendblue_repair_deliveries(&self, keys: &Keys, line: &str, assistant_id: &str) {
        let path = self.sendblue_path(assistant_id);
        let Some(since) = unsettled_since(&read_state(&path)) else { return };
        let since = iso(since.saturating_sub(REPAIR_SLACK_MS));
        let updates = match fetch_updates(&base(), keys, line, &since).await {
            Ok(updates) => updates,
            Err(error) => {
                eprintln!("Sendblue delivery repair: {error}");
                return;
            }
        };
        let lock = self.sendblue_lock(assistant_id);
        let _guard = lock.lock().await;
        let mut state = read_state(&path);
        let at = now();
        let mut changed = false;
        for message in &updates {
            let (Some(handle), Some(status)) = (text(message, "message_handle"), text(message, "status")) else { continue };
            changed |= apply_update(&mut state, handle, status, reason_of(message), at);
        }
        if changed {
            if let Err(error) = write_state(&path, &state) {
                eprintln!("Sendblue: {error}");
            }
        }
    }

    pub(crate) async fn sendblue_stream_event(&self, event: AccountEvent) {
        let at = now();
        let lines = self.sendblue_stream_lines();
        match event.kind.as_str() {
            "message.received" => {
                if event.data.get("is_outbound").and_then(Value::as_bool) == Some(true) {
                    return;
                }
                self.sendblue_stream.force_fetch.store(true, Ordering::SeqCst);
                let mut wake = Wake::Nothing;
                for (line, owner, _) in &lines {
                    let from = numbers(&event.data, &["from_number", "number"]);
                    if !about_line(&event.data, line, owner) || (!from.is_empty() && !from.iter().any(|number| number == owner)) {
                        continue;
                    }
                    let mut typing = self.sendblue_stream.typing.lock().unwrap_or_else(|error| error.into_inner());
                    wake = earliest(wake, typing.entry(line.clone()).or_default().received(at));
                }
                // A received text we couldn't place still deserves a look now.
                self.apply_wake(if lines.is_empty() { Wake::Nothing } else if wake == Wake::Nothing { Wake::Now } else { wake });
            }
            "typing.changed" => {
                let Some(on) = typing_of(&event.data) else { return };
                let who = numbers(&event.data, &["number", "from_number", "contact_number"]);
                let mut wake = Wake::Nothing;
                for (line, owner, _) in &lines {
                    if !who.iter().any(|number| number == owner) || !about_line(&event.data, line, owner) {
                        continue;
                    }
                    let mut typing = self.sendblue_stream.typing.lock().unwrap_or_else(|error| error.into_inner());
                    wake = earliest(wake, typing.entry(line.clone()).or_default().typing(at, on));
                }
                self.apply_wake(wake);
            }
            "message.updated" => {
                let Some(handle) = text(&event.data, "message_handle") else { return };
                let Some(status) = text(&event.data, "status") else { return };
                for (line, owner, assistant_id) in &lines {
                    if !about_line(&event.data, line, owner) {
                        continue;
                    }
                    let lock = self.sendblue_lock(assistant_id);
                    let _guard = lock.lock().await;
                    let path = self.sendblue_path(assistant_id);
                    let mut state = read_state(&path);
                    if apply_update(&mut state, handle, status, reason_of(&event.data), at) {
                        if let Err(error) = write_state(&path, &state) {
                            eprintln!("Sendblue: {error}");
                        }
                    }
                }
            }
            kind if kind.starts_with("line.") => {
                for (line, _, _) in &lines {
                    if let Some(found) = health_from_event(kind, &event.data, line) {
                        self.sendblue_stream.set_line(line.clone(), found);
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_wake(&self, wake: Wake) {
        match wake {
            Wake::Now => self.sendblue_wake_at(0),
            Wake::At(at) => self.sendblue_wake_at(at),
            Wake::Nothing => {}
        }
    }
}

fn earliest(a: Wake, b: Wake) -> Wake {
    match (a, b) {
        (Wake::Now, _) | (_, Wake::Now) => Wake::Now,
        (Wake::At(x), Wake::At(y)) => Wake::At(x.min(y)),
        (Wake::At(x), Wake::Nothing) | (Wake::Nothing, Wake::At(x)) => Wake::At(x),
        (Wake::Nothing, Wake::Nothing) => Wake::Nothing,
    }
}

/// No overall timeout: a stream is meant to stay open. The watchdog decides
/// when it has gone quiet for too long.
fn stream_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .user_agent("apex-deck-assistant")
        .build()
        .map_err(|error| format!("Could not start the Sendblue stream: {error}"))
}

/// When the oldest reply still waiting to hear it arrived was recorded.
pub(crate) fn unsettled_since(state: &State) -> Option<u64> {
    state.delivery.outbound.iter().filter(|part| rank(&part.status) < 2).map(|part| part.updated_at).min()
}

/// Outbound messages on `line` updated since `since`, oldest first. One page:
/// this is a repair, and the next reconnect picks up whatever it leaves.
pub(crate) async fn fetch_updates(base: &str, keys: &Keys, line: &str, since: &str) -> Result<Vec<Value>, String> {
    let response = super::client()?
        .get(format!("{base}/api/v2/messages"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .query(&[
            ("is_outbound", "true"),
            ("sendblue_number", line),
            ("updated_at_gte", since),
            ("order_direction", "asc"),
            ("limit", "100"),
        ])
        .send()
        .await
        .map_err(|error| format!("Could not reach Sendblue: {error}"))?;
    let status = response.status().as_u16();
    let raw = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
    if status >= 300 {
        return Err(super::complaint(status, &body));
    }
    body.get("data").and_then(Value::as_array).cloned().ok_or_else(|| "Sendblue's answer had no message list.".to_owned())
}

pub(crate) async fn fetch_lines(base: &str, keys: &Keys) -> Result<Value, String> {
    let response = super::client()?
        .get(format!("{base}/api/v2/lines/state"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .send()
        .await
        .map_err(|error| format!("Could not reach Sendblue: {error}"))?;
    let status = response.status().as_u16();
    let raw = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
    if status >= 300 {
        return Err(super::complaint(status, &body));
    }
    Ok(body)
}

/// A little spread so many machines don't reconnect in step.
fn jitter(ms: u64) -> u64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    ms + nanos % (ms / 4 + 1)
}

/// Is the stream still wanted, and is the host still taking work?
fn still_wanted(owner: &Weak<Host>) -> bool {
    let Some(host) = owner.upgrade() else { return false };
    host.maintenance.enter().is_ok() && !host.sendblue_stream_lines().is_empty()
}

/// How one connection ended.
enum Ended {
    /// It worked for a while and then closed or went quiet: come straight back.
    Clean,
    /// It never got going: back off.
    Failed(Option<u64>),
    /// Nobody wants it any more.
    Stop,
}

/// Connect, read, reconnect, until nobody wants the stream.
async fn run(owner: Weak<Host>) {
    let mut misses: u32 = 0;
    let mut retry_hint = 1_000u64;
    loop {
        if !still_wanted(&owner) {
            break;
        }
        let ended = connect_once(&owner, &mut retry_hint).await;
        if let Some(host) = owner.upgrade() {
            host.sendblue_stream.mark_down();
        }
        let wait = match ended {
            Ended::Stop => break,
            Ended::Clean => {
                misses = 0;
                retry_hint
            }
            Ended::Failed(asked) => {
                misses = misses.saturating_add(1);
                asked.unwrap_or_else(|| (1_000u64 << misses.min(6)).min(MAX_BACKOFF_MS))
            }
        };
        tokio::time::sleep(Duration::from_millis(jitter(wait.clamp(500, MAX_BACKOFF_MS)))).await;
    }
    if let Some(host) = owner.upgrade() {
        host.sendblue_stream.mark_down();
    }
}

async fn connect_once(owner: &Weak<Host>, retry_hint: &mut u64) -> Ended {
    let Some(keys) = Keys::load() else { return Ended::Stop };
    let client = match stream_client() {
        Ok(client) => client,
        Err(error) => {
            eprintln!("{error}");
            return Ended::Failed(None);
        }
    };
    let response = client
        .get(format!("{}/api/v2/events", base()))
        .query(&[("types", EVENT_TYPES)])
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .header(reqwest::header::ACCEPT, "text/event-stream")
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            eprintln!("Sendblue stream: could not connect: {error}");
            return Ended::Failed(None);
        }
    };
    let status = response.status().as_u16();
    if status >= 300 {
        let asked = super::retry_after(response.headers()).map(|seconds| seconds.saturating_mul(1_000));
        eprintln!("Sendblue stream: answered {status}");
        // A refused key won't fix itself quickly; the poll reports it.
        return Ended::Failed(asked.or(if matches!(status, 401 | 403) { Some(MAX_BACKOFF_MS) } else { None }));
    }
    {
        let Some(host) = owner.upgrade() else { return Ended::Stop };
        host.sendblue_stream_opened(&keys).await;
    }
    let opened = now();
    // Closing soon after opening is a failure in disguise: back off.
    let ended = |opened: u64| if now().saturating_sub(opened) < MIN_HEALTHY_MS { Ended::Failed(None) } else { Ended::Clean };
    let mut body = response.bytes_stream();
    let mut parser = Parser::default();
    let mut last_byte = now();
    loop {
        match tokio::time::timeout(Duration::from_millis(CHECK_MS), body.next()).await {
            Ok(Some(Ok(bytes))) => {
                last_byte = now();
                let frames = parser.push(&bytes);
                if let Some(retry) = parser.retry {
                    *retry_hint = retry;
                }
                for frame in frames {
                    let Some(event) = AccountEvent::from_frame(&frame) else { continue };
                    let Some(host) = owner.upgrade() else { return Ended::Stop };
                    if host.sendblue_stream.first_sighting(event.id.as_deref()) {
                        host.sendblue_stream_event(event).await;
                    }
                }
            }
            Ok(Some(Err(error))) => {
                eprintln!("Sendblue stream: {error}");
                return ended(opened);
            }
            // Sendblue rotates the stream every fifteen minutes at most.
            Ok(None) => return ended(opened),
            Err(_) => {
                if !still_wanted(owner) {
                    return Ended::Stop;
                }
                if now().saturating_sub(last_byte) > WATCHDOG_MS {
                    eprintln!("Sendblue stream: no keepalive for {}s, reconnecting", WATCHDOG_MS / 1_000);
                    return Ended::Clean;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
