//! C2 client: JSON-RPC 2.0 lines to the helper on the reserved channel.
//! ids start at 2 and strictly increase on the wire. At most one ordinary
//! request is in flight (a gate that the *reply* releases, even if the caller
//! was cancelled); `driver/fence` and `driver/stop` bypass the gate. Responses
//! are read with an explicit 4 MiB bound, separate from `helper_channel::rpc`.
use super::session::ActCharge;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, OwnedMutexGuard};
use tokio::task::JoinHandle;

pub(super) const MAX_LINE: usize = 4 * 1024 * 1024;
const CALL_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Debug, PartialEq)]
pub(super) enum RpcError {
    /// The channel closed (or the helper broke protocol) before a reply.
    Closed,
    /// The helper answered with an error; the string is its short code.
    Refused(String),
    Timeout,
}

#[derive(Debug, PartialEq)]
pub(super) enum Note {
    Takeover(String),
    Confirmed { action_id: String, approved: bool },
    /// The bound window materially repainted. `generation` is the helper's binding, and `revision` its own
    /// increasing count within it: a new binding counts from one again, so the generation decides whether a
    /// notice is even about the window on screen, and out-of-order revisions can't move the count backwards.
    Frame { generation: u64, revision: u64 },
    Ended(String),
}

type Reply = Result<Value, RpcError>;

/// What the helper last saw of the person: how long since their own input, and whether the bound app is
/// still in front.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Idle { pub ms: u64, pub front: bool,
    /// Escape was pressed since the takeover.
    pub escaped: bool,
    /// How long ago Escape was last pressed, whether or not anything was bound or held.
    pub escape_ms: Option<u64>,
}

impl Idle {
    pub(super) fn escaped_since(&self, from: std::time::Instant) -> bool {
        self.escape_ms.map_or(self.escaped, |ms| u128::from(ms) <= from.elapsed().as_millis())
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum NotQueued { FrameChanged, Unavailable }

struct Pending {
    tx: oneshot::Sender<Reply>,
    charge: Option<ActCharge>,
    // Dropped (releasing the gate) only when the helper has answered.
    _gate: Option<OwnedMutexGuard<()>>,
}
struct UnpublishedCue {
    id: String,
    interrupted: bool,
}
struct State {
    next_id: u64,
    pending: HashMap<u64, Pending>,
    // A confirmation read before the app event is queued consumes this
    // one-shot listener even if the session loop sees the note much later.
    unpublished_cue: Option<UnpublishedCue>,
    closed: bool,
    // Ordered by binding first, then by revision within that binding.
    frame: (u64, u64),
}

pub(super) struct DriverRpc {
    session: String,
    state: Arc<Mutex<State>>,
    out: mpsc::UnboundedSender<Vec<u8>>,
    gate: Arc<tokio::sync::Mutex<()>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl DriverRpc {
    /// `reader` must hold no buffered bytes. Notifications arrive on the
    /// returned channel, which closes when the helper side ends or misbehaves.
    pub(super) fn start<S>(
        stream: S,
        session: &str,
    ) -> (Self, mpsc::UnboundedReceiver<Note>)
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        let (read_half, mut write_half) = tokio::io::split(stream);
        let (out, mut lines) = mpsc::unbounded_channel::<Vec<u8>>();
        let (notes_tx, notes) = mpsc::unbounded_channel();
        let state = Arc::new(Mutex::new(State {
            next_id: 2,
            pending: HashMap::new(),
            unpublished_cue: None,
            closed: false,
            frame: (0, 0),
        }));
        let writer = tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if write_half.write_all(&line).await.is_err() {
                    break;
                }
            }
        });
        let reader = tokio::spawn(read_loop(
            BufReader::new(read_half),
            state.clone(),
            notes_tx,
            session.to_string(),
        ));
        (
            Self {
                session: session.to_string(),
                state,
                out,
                gate: Arc::default(),
                tasks: Mutex::new(vec![writer, reader]),
            },
            notes,
        )
    }

    /// Cut both tasks now (dropping the socket halves), whoever still holds us.
    pub(super) fn shutdown(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
        fail_all(&self.state);
    }

    /// Write one request synchronously (no await before the bytes are queued,
    /// so a fence is on the wire before anything the caller does next).
    fn send(&self, method: &str, params: Value, gate: Option<OwnedMutexGuard<()>>) -> oneshot::Receiver<Reply> {
        self.enqueue(&mut self.state.lock().unwrap(), method, params, gate, None).unwrap_or_else(|_| {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(RpcError::Closed));
            rx
        })
    }

    fn enqueue(&self, state: &mut State, method: &str, mut params: Value, gate: Option<OwnedMutexGuard<()>>,
        charge: Option<ActCharge>) -> Result<oneshot::Receiver<Reply>, NotQueued> {
        if state.closed { return Err(NotQueued::Unavailable); }
        params["session"] = json!(self.session);
        let id = state.next_id;
        let line = format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        );
        if line.len() > 64 * 1024 || self.out.send(line.into_bytes()).is_err() {
            return Err(NotQueued::Unavailable);
        }
        state.next_id += 1;
        let (tx, rx) = oneshot::channel();
        state.pending.insert(id, Pending { tx, charge, _gate: gate });
        Ok(rx)
    }

    pub(super) async fn wait(rx: oneshot::Receiver<Reply>) -> Reply {
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Err(_) => Err(RpcError::Timeout),
            Ok(Err(_)) => Err(RpcError::Closed),
            Ok(Ok(reply)) => reply,
        }
    }

    async fn call(&self, method: &str, params: Value) -> Reply {
        let gate = self.gate.clone().lock_owned().await;
        Self::wait(self.send(method, params, Some(gate))).await
    }

    /// A correction without a new invocation must pin the same native window.
    /// A helper that ignored this parameter cannot supply the acknowledgement.
    pub(super) async fn target(&self, hint: Option<&super::session::TargetHint>, preserve: bool) -> Reply {
        let params = match hint {
            Some(_) if preserve => return Err(RpcError::Refused("target_unavailable".into())),
            Some(h) => {
                let mut p = json!({"pid":h.pid,"bundle_id":h.bundle});
                if let Some(w) = h.window {
                    p["window"] = json!(w);
                }
                // That window or `target_gone`; never another window of the app.
                if h.exact {
                    p["exact"] = json!(true);
                }
                p
            }
            None if preserve => json!({"preserve_window":true}),
            None => json!({}),
        };
        let result = self.call("driver/target", params).await?;
        if preserve && (result["preserved"] != true || result["bound"] != true) {
            return Err(RpcError::Refused("target_unavailable".into()));
        }
        Ok(result)
    }

    pub(super) async fn observe(&self, view: u64, image: bool, planning_generation: u64) -> Reply {
        self.observe_for_action(view, image, planning_generation, None, false, None).await
    }

    /// The helper may opt into a strictly native, single-field projection. A
    /// second read names the draft view it must match and cannot use a picture.
    pub(super) async fn observe_for_action(&self, view: u64, image: bool, planning_generation: u64,
        kind: Option<&str>, timing: bool, result_position: Option<usize>) -> Reply {
        // A previous signed helper accepted ax+image without the two secure
        // tree checks. Its strict parser rejects this new detail instead.
        let detail = if image { "ax+safe-image-v1" } else { "ax" };
        let mut params = json!({"view":view,"detail":detail,"planning_generation":planning_generation});
        if timing { params["visual_timing"] = json!(true); }
        if let Some(kind) = kind { params["native_action"] = json!(kind); }
        if let Some(position) = result_position { params["result_position"] = json!(position); }
        self.call("driver/observe", params).await
    }

    /// A repaint while waiting for the ordinary RPC slot precedes the fresh
    /// proof. Once the read is queued, no newer revision can replace its
    /// baseline. A different capture never receives this refresh.
    pub(super) fn refresh_start(&self, slot: OwnedMutexGuard<()>, capture: u64, view: u64,
        gen: u64, kind: &str, from: u64, result_position: Option<usize>) -> ((u64,u64), Result<oneshot::Receiver<Reply>, NotQueued>) {
        let mut state = self.state.lock().unwrap();
        let baseline = state.frame;
        if baseline.0 != capture { return (baseline,Err(NotQueued::FrameChanged)); }
        let mut params = json!({"view":view,"detail":"ax","planning_generation":gen,
            "native_action":kind,"native_from":from});
        if let Some(position) = result_position { params["result_position"] = json!(position); }
        (baseline,self.enqueue(&mut state,"driver/observe",params,Some(slot),None))
    }

    /// Direct operations keep the document and other tab titles in the helper.
    pub(super) async fn observe_direct(&self, view: u64, gen: u64, kind: &'static str, operation: &Value, from: Option<u64>) -> Reply {
        let mut params = json!({"view":view,"detail":"ax","planning_generation":gen,
            "native_action":kind,(kind):operation});
        if let Some(from) = from { params["native_from"] = json!(from); }
        self.call("driver/observe",params).await
    }

    #[cfg(test)]
    async fn cue(&self, action_id: &str, pending: bool) -> Reply {
        self.call("driver/cue", json!({"action_id":action_id,"pending":pending})).await
    }

    /// Caller holds the generation lock. A later interruption will queue
    /// its fence strictly after this request, never before it.
    pub(super) fn cue_start(&self, slot: OwnedMutexGuard<()>, id: &str, gen: u64,
        navigation: Option<(Value, u64)>, autopilot: bool,
    ) -> Result<oneshot::Receiver<Reply>, NotQueued> {
        let params = if let Some((mut fields, rev)) = navigation {
            fields["planning_generation"] = json!(gen);
            fields["intent_revision"] = json!(rev);
            json!({"action_id":id,"pending":true,"autopilot":autopilot,"navigation":fields,"await_shown":true})
        } else {
            if autopilot { return Err(NotQueued::Unavailable); }
            json!({"action_id":id,"pending":true,"planning_generation":gen,"await_shown":true})
        };
        let mut state = self.state.lock().unwrap();
        let reply = self.enqueue(&mut state, "driver/cue", params, Some(slot), None)?;
        if !autopilot {
            state.unpublished_cue = Some(UnpublishedCue { id: id.to_owned(), interrupted: false });
        }
        Ok(reply)
    }

    /// The question is on the person's screen, whole: from now on ⌘↵ can approve it. Only for a helper that said it waits
    /// for this, since an older one ends the session over it.
    pub(super) fn cue_shown(&self, id: &str) {
        drop(self.send("driver/cue", json!({"action_id":id,"shown":true}), None));
    }

    pub(super) fn cue_off_start(&self, slot: OwnedMutexGuard<()>, id: &str)
        -> Result<oneshot::Receiver<Reply>, NotQueued> {
        let mut state = self.state.lock().unwrap();
        if state.unpublished_cue.as_ref().is_some_and(|c| c.id == id) { state.unpublished_cue = None; }
        self.enqueue(&mut state, "driver/cue", json!({"action_id":id,"pending":false}), Some(slot), None)
    }

    /// Serialize queuing the app event with reading the helper's notification.
    /// The callback only sends to the in-memory channel and never waits.
    /// None means a takeover or revocation already owns the transition.
    pub(super) fn publish_cue(&self, id: &str, publish: impl FnOnce() -> bool) -> Option<bool> {
        let mut state = self.state.lock().unwrap();
        let Some(cue) = state.unpublished_cue.as_ref().filter(|c| c.id == id) else { return Some(false) };
        let interrupted = cue.interrupted;
        state.unpublished_cue = None;
        if interrupted { return None; }
        Some(!state.closed && publish())
    }

    /// Read-only: the windows and apps on one display, with a picture of it when asked. Changes neither the
    /// binding nor the fence. Titles are on-screen text: untrusted, and never logged.
    pub(super) async fn desktop(&self, image: bool) -> Reply {
        self.call("driver/desktop", json!({"image":image})).await
    }

    /// Whether the person has let go. Anything short of a whole, well-formed answer is None, so a held task
    /// stays held.
    pub(super) async fn idle(&self) -> Option<Idle> {
        let reply = self.call("driver/idle", json!({})).await.ok()?;
        Some(Idle { ms: reply["idle_ms"].as_u64()?, front: reply["front"].as_bool()?, escaped: reply["escaped"] == true,
            escape_ms: reply["escape_ms"].as_u64() })
    }

    /// Read-only: which installed app a spoken name means. Refused `app_not_found` / `target_refused`.
    pub(super) async fn resolve_app(&self, name: &str) -> Reply {
        self.call("driver/resolve_app", json!({"name":name})).await
    }

    /// Read-only: the host name of the page in the bound window and whether the browser says it finished
    /// loading. For the Host's own check after a browser handoff; never shown to a model or logged.
    pub(super) async fn page(&self) -> Reply {
        self.call("driver/page", json!({})).await
    }

    /// After waiting for the slot, the caller rechecks access and the current
    /// generation before synchronously queueing the prepared navigation.
    pub(super) fn navigate_start(&self, slot: OwnedMutexGuard<()>, id: &str, gen: u64, rev: u64) -> oneshot::Receiver<Reply> {
        self.send("driver/navigate", json!({"action_id":id,"planning_generation":gen,"intent_revision":rev}), Some(slot))
    }

    pub(super) fn frame(&self) -> (u64, u64) {
        self.state.lock().unwrap().frame
    }

    pub(super) async fn act_slot(&self) -> OwnedMutexGuard<()> {
        self.gate.clone().lock_owned().await
    }

    /// After acquiring the ordinary request slot, check and enqueue synchronously
    /// under the same lock used to record repaint notices from the helper.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn act_start(&self, slot: OwnedMutexGuard<()>, frame: (u64, u64),
        binding: Value, proposal: Value, value: Option<&str>, into: Option<&str>, arm: bool, repaints: Option<&[String]>,
        charge: ActCharge,
    ) -> Result<oneshot::Receiver<Reply>, NotQueued> {
        let mut params = json!({"binding":binding,"proposal":proposal});
        if arm {
            params["arm"] = json!(true);
        }
        // The helper checks the control and these beside it; only another window or a lost picture still voids the step.
        if let Some(beside) = repaints {
            params["repaints"] = json!(beside);
        }
        if let Some(value) = value {
            params["value"] = json!(value);
        }
        if let Some(into) = into {
            params["into"] = json!(into);
        }
        let mut state = self.state.lock().unwrap();
        if frame.0 != state.frame.0 || repaints.is_none() && frame.1 != state.frame.1 { return Err(NotQueued::FrameChanged); }
        self.enqueue(&mut state, "driver/act", params, Some(slot), Some(charge))
    }

    pub(super) async fn dial(&self, view: u64, target: &str, op: &str, value: Option<f64>) -> Reply {
        let mut params = json!({"view":view,"ref":target,"op":op});
        if let Some(value) = value {
            params["value"] = json!(value);
        }
        self.call("driver/dial", params).await
    }

    /// Queue a fence update now and return its (ungated) reply handle.
    /// `intent_revision` lets the helper check the binding's intent exactly
    /// (§3.3 five-field re-check) instead of by high-water mark.
    pub(super) fn fence_start(
        &self,
        open: bool,
        planning_generation: u64,
        intent_revision: u64,
        island_rects: Option<&[[i64; 4]]>,
    ) -> oneshot::Receiver<Reply> {
        let mut params = json!({"open":open,"planning_generation":planning_generation,
                                "intent_revision":intent_revision});
        if let Some(rects) = island_rects {
            params["island_rects"] = json!(rects);
        }
        self.send("driver/fence", params, None)
    }

    /// Exemption rects only: leaves the fence, the generation and any approval
    /// exactly as they are (the Island resizing must not void a ⌘↵).
    pub(super) fn fence_rects(&self, island_rects: &[[i64; 4]]) -> oneshot::Receiver<Reply> {
        self.send("driver/fence", json!({"island_rects":island_rects}), None)
    }

    pub(super) async fn fence(&self, open: bool, planning_generation: u64, intent_revision: u64) -> Reply {
        Self::wait(self.fence_start(open, planning_generation, intent_revision, None)).await
    }

    /// Open the fence for an Autopilot act: the helper admits the act without a ⌘↵ capture
    /// and clears that standing admission on any takeover, stop, cue-off or fence close.
    pub(super) async fn fence_autopilot(&self, planning_generation: u64, intent_revision: u64) -> Reply {
        Self::wait(self.send("driver/fence", json!({"open":true,"planning_generation":planning_generation,
            "intent_revision":intent_revision,"autopilot":true}), None)).await
    }

    pub(super) async fn stop(&self) -> Reply {
        Self::wait(self.send("driver/stop", json!({}), None)).await
    }
}

impl Drop for DriverRpc {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn fail_all(state: &Mutex<State>) {
    let mut state = state.lock().unwrap();
    state.closed = true;
    for (_, pending) in state.pending.drain() {
        let _ = pending.tx.send(Err(RpcError::Closed));
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    mut reader: BufReader<R>,
    state: Arc<Mutex<State>>,
    notes: mpsc::UnboundedSender<Note>,
    session: String,
) {
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
            .await;
        // EOF, error, over-long or unterminated ⇒ the channel is finished.
        if !matches!(read, Ok(n) if n > 0) || line.last() != Some(&b'\n') || line.len() > MAX_LINE {
            break;
        }
        let Ok(message) = serde_json::from_slice::<Value>(&line) else { break };
        if let Some(id) = message["id"].as_u64() {
            // Admission locks the session before the RPC table. Release the
            // table before acquiring the session lock to settle a receipt.
            let entry = { state.lock().unwrap().pending.remove(&id) };
            let Some(pending) = entry else { break };
            let reply = match message.get("error") {
                Some(error) if !error.is_null() => Err(RpcError::Refused(code_of(error))),
                _ => message
                    .get("result")
                    .cloned()
                    .map(Ok)
                    .unwrap_or(Err(RpcError::Closed)),
            };
            if let (Some(charge), Ok(value)) = (pending.charge, &reply) {
                charge.settle(value);
            }
            let _ = pending.tx.send(reply);
            continue;
        }
        let params = &message["params"];
        if params["session"] != session.as_str() {
            break;
        }
        let note = match message["method"].as_str() {
            // Revocation is unconditional. Only known diagnostics may reach the activity log.
            Some("driver/ended") => Note::Ended(match params["reason"].as_str() {
                Some(reason @ ("tap_loss" | "screen_lock_or_away" | "session_ended" | "app_stop"
                    | "escape" | "deadline" | "socket_closed" | "protocol_end")) => reason,
                _ => "unknown",
            }.into()),
            Some("driver/takeover") => match params["reason"].as_str() {
                Some(r @ ("pointer" | "keyboard" | "escape" | "tap_lost" | "locked")) => {
                    Note::Takeover(r.into())
                }
                _ => break,
            },
            Some("driver/confirmed") => match (params["action_id"].as_str(), params["approved"].as_bool()) {
                (Some(id), Some(approved)) => {
                    let mut state = state.lock().unwrap();
                    if state.unpublished_cue.as_ref().is_some_and(|c| c.id == id && !c.interrupted) {
                        state.unpublished_cue = None;
                    }
                    Note::Confirmed { action_id: id.into(), approved }
                }
                _ => break,
            },
            // Additive: a helper that never sends it still works, and one that does must count up. A
            // helper that sends no generation is generation 1, so an older build's notices still count.
            Some("driver/frame") => match params["revision"].as_u64() {
                Some(revision) => {
                    // Record a repaint before waking any subsequent fence waiter.
                    // Waiting for the session loop would race the next RPC reply.
                    let generation = params["generation"].as_u64().unwrap_or(1);
                    let mut state = state.lock().unwrap();
                    if (generation, revision) <= state.frame { continue; }
                    state.frame = (generation, revision);
                    Note::Frame { generation, revision }
                }
                None => break,
            },
            _ => break,
        };
        if matches!(note, Note::Ended(_) | Note::Takeover(_)) {
            if let Some(cue) = state.lock().unwrap().unpublished_cue.as_mut() { cue.interrupted = true; }
        }
        if notes.send(note).is_err() {
            break;
        }
    }
    fail_all(&state);
    // Dropping `notes` tells the session the helper is gone.
}

fn code_of(error: &Value) -> String {
    error["message"]
        .as_str()
        .or_else(|| error["data"]["code"].as_str())
        .unwrap_or("refused")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(48)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixStream;

    async fn line(r: &mut BufReader<UnixStream>) -> Value {
        let mut l = String::new();
        r.read_line(&mut l).await.unwrap();
        serde_json::from_str(&l).unwrap()
    }
    async fn send(r: &mut BufReader<UnixStream>, v: Value) {
        r.get_mut().write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn a_notification_already_read_prevents_publication_even_before_the_session_loop_runs() {
        for (method, params, allow) in [
            ("driver/takeover", json!({"session":"s","reason":"pointer"}), false),
            ("driver/ended", json!({"session":"s","reason":"app_stop"}), false),
            ("driver/confirmed", json!({"session":"s","action_id":"a","approved":true}), false),
            ("driver/confirmed", json!({"session":"s","action_id":"old","approved":true}), true),
        ] {
            let (host, helper) = UnixStream::pair().unwrap();
            let mut helper = BufReader::new(helper);
            let (rpc, mut notes) = DriverRpc::start(host, "s");
            let rx = rpc.cue_start(rpc.act_slot().await, "a", 7, None, false).unwrap();
            let q = line(&mut helper).await;
            send(&mut helper, json!({"jsonrpc":"2.0","method":method,"params":params})).await;
            send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"result":{"pending":true}})).await;
            assert!(DriverRpc::wait(rx).await.is_ok());
            let publication = rpc.publish_cue("a", || true);
            assert_eq!(publication == Some(true), allow, "{method}");
            assert_eq!(publication.is_none(), method != "driver/confirmed");
            assert_eq!(rpc.publish_cue("a", || true), Some(false));
            assert!(notes.recv().await.is_some());
        }
    }

    #[tokio::test]
    async fn ids_increase_from_two_and_fence_bypasses_the_gate() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        let rpc = Arc::new(rpc);
        let a = tokio::spawn({ let r = rpc.clone(); async move { r.observe(1, false, 1).await } });
        let first = line(&mut helper).await;
        assert_eq!((first["id"].clone(), first["method"].clone()), (json!(2), json!("driver/observe")));
        assert_eq!(first["params"]["session"], "s");
        // A second ordinary call must wait for the first reply…
        let b = tokio::spawn({ let r = rpc.clone(); async move { r.cue("a", true).await } });
        // …but a fence goes straight out while observe is still in flight.
        let fence = tokio::spawn({ let r = rpc.clone(); async move { r.fence(false, 3, 1).await } });
        let second = line(&mut helper).await;
        assert_eq!((second["id"].clone(), second["method"].clone()), (json!(3), json!("driver/fence")));
        send(&mut helper, json!({"jsonrpc":"2.0","id":3,"result":{"open":false,"planning_generation":3}})).await;
        assert!(fence.await.unwrap().is_ok());
        send(&mut helper, json!({"jsonrpc":"2.0","id":2,"result":{"view":1}})).await;
        assert_eq!(a.await.unwrap().unwrap()["view"], 1);
        let third = line(&mut helper).await;
        assert_eq!((third["id"].clone(), third["method"].clone()), (json!(4), json!("driver/cue")));
        send(&mut helper, json!({"jsonrpc":"2.0","id":4,"error":{"code":-32000,"message":"not_allowed"}})).await;
        assert_eq!(b.await.unwrap(), Err(RpcError::Refused("not_allowed".into())));
    }

    #[tokio::test]
    async fn a_cancelled_caller_still_holds_the_gate_until_the_helper_replies() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        let rpc = Arc::new(rpc);
        let a = tokio::spawn({ let r = rpc.clone(); async move { r.observe(1, false, 1).await } });
        let first = line(&mut helper).await;
        a.abort();
        let _ = a.await;
        let b = tokio::spawn({ let r = rpc.clone(); async move { r.observe(2, false, 1).await } });
        assert!(tokio::time::timeout(Duration::from_millis(150), line(&mut helper)).await.is_err());
        send(&mut helper, json!({"jsonrpc":"2.0","id":first["id"],"result":{}})).await;
        let next = line(&mut helper).await;
        assert_eq!(next["params"]["view"], 2);
        send(&mut helper, json!({"jsonrpc":"2.0","id":next["id"],"result":{"view":2}})).await;
        assert!(b.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn native_refresh_pins_the_frame_at_enqueue_even_when_the_slot_was_busy() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, mut notes) = DriverRpc::start(host, "s");
        let frame = |g,r| json!({"jsonrpc":"2.0","method":"driver/frame",
            "params":{"session":"s","generation":g,"revision":r}});
        let busy = rpc.act_slot().await;
        let slot = rpc.act_slot();
        tokio::pin!(slot);
        assert!(tokio::time::timeout(Duration::from_millis(10),&mut slot).await.is_err());
        send(&mut helper,frame(7,2)).await;
        assert_eq!(notes.recv().await,Some(Note::Frame { generation:7,revision:2 }));
        drop(busy);
        let (baseline,pending) = rpc.refresh_start(slot.await,7,5,12,"newline",4,None);
        assert_eq!(baseline,(7,2));
        let request = line(&mut helper).await;
        assert_eq!(request["method"],"driver/observe");
        assert_eq!(request["params"],json!({"session":"s","native_action":"newline",
            "detail":"ax","native_from":4,"view":5,"planning_generation":12}));
        send(&mut helper,frame(7,3)).await;
        send(&mut helper,json!({"jsonrpc":"2.0","id":request["id"],"result":{}})).await;
        assert!(DriverRpc::wait(pending.unwrap()).await.is_ok());
        assert_eq!(baseline,(7,2));
        assert_eq!(rpc.frame(),(7,3));
        send(&mut helper,frame(8,1)).await;
        assert_eq!(notes.recv().await,Some(Note::Frame { generation:7,revision:3 }));
        assert_eq!(notes.recv().await,Some(Note::Frame { generation:8,revision:1 }));
        let (_,pending) = rpc.refresh_start(rpc.act_slot().await,7,6,12,"newline",4,None);
        assert_eq!(pending.unwrap_err(),NotQueued::FrameChanged);
        let _fence = rpc.fence_start(false,13,2,None);
        let next = line(&mut helper).await;
        assert_eq!(next["method"],"driver/fence");
        assert_eq!(next["id"],3);
    }

    #[tokio::test]
    async fn notifications_are_demuxed_and_bad_ones_close_the_channel() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, mut notes) = DriverRpc::start(host, "s");
        send(&mut helper, json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":"s","reason":"pointer"}})).await;
        send(&mut helper, json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":"s","action_id":"ab","approved":true}})).await;
        assert_eq!(notes.recv().await, Some(Note::Takeover("pointer".into())));
        assert_eq!(notes.recv().await, Some(Note::Confirmed { action_id: "ab".into(), approved: true }));
        let pending = tokio::spawn(async move { rpc.observe(1, false, 1).await });
        let _ = line(&mut helper).await;
        send(&mut helper, json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":"other","reason":"pointer"}})).await;
        assert_eq!(notes.recv().await, None);
        assert_eq!(pending.await.unwrap(), Err(RpcError::Closed));
    }

    #[tokio::test]
    async fn a_failed_act_enqueue_is_not_a_sent_action_and_does_not_skip_a_wire_id() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        let too_large = "x".repeat(65536);
        let owner = Arc::new(Mutex::new(crate::apex_driver::session::Core::new("s".into())));
        assert_eq!(rpc.act_start(rpc.act_slot().await, rpc.frame(), json!({}), json!({}),
            Some(&too_large), None, false, None, ActCharge::new(&owner, "a", 1)).unwrap_err(), NotQueued::Unavailable);
        let _pending = rpc.fence_start(false, 1, 1, None);
        assert_eq!(line(&mut helper).await["id"], 2);
        rpc.shutdown();
        assert_eq!(rpc.act_start(rpc.act_slot().await, rpc.frame(), json!({}), json!({}),
            None, None, false, None, ActCharge::new(&owner, "b", 2)).unwrap_err(), NotQueued::Unavailable);
    }

    #[tokio::test]
    async fn a_routine_step_outlives_a_repaint_but_not_another_window() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, mut notes) = DriverRpc::start(host, "s");
        let owner = Arc::new(Mutex::new(crate::apex_driver::session::Core::new("s".into())));
        let at = |g: u64, r: u64| json!({"jsonrpc":"2.0","method":"driver/frame","params":{"session":"s","generation":g,"revision":r}});
        send(&mut helper, at(7, 2)).await;
        notes.recv().await;
        for (seen, repaints, goes) in [((7, 2), false, true), ((7, 1), false, false), ((7, 1), true, true), ((6, 2), true, false)] {
            let beside = ["e4".to_string()];
            let sent = rpc.act_start(rpc.act_slot().await, seen, json!({}), json!({}), None, None, false, repaints.then_some(&beside[..]), ActCharge::new(&owner, "a", 1));
            assert_eq!(sent.is_ok(), goes, "{seen:?} {repaints}");
            if !goes { continue }
            let act = line(&mut helper).await;
            assert_eq!(act["params"]["repaints"], if repaints { json!(["e4"]) } else { Value::Null });
            send(&mut helper, json!({"jsonrpc":"2.0","id":act["id"],"result":{}})).await;
            let _ = DriverRpc::wait(sent.unwrap()).await;
        }
    }

    #[tokio::test]
    async fn helper_end_accepts_only_fixed_diagnostic_codes() {
        for (reason, expected) in [(json!("tap_loss"), "tap_loss"), (json!("window name"), "unknown"), (Value::Null, "unknown")] {
            let (host, helper) = UnixStream::pair().unwrap();
            let mut helper = BufReader::new(helper);
            let (_rpc, mut notes) = DriverRpc::start(host, "s");
            send(&mut helper, json!({"jsonrpc":"2.0","method":"driver/ended","params":{"session":"s","reason":reason}})).await;
            assert_eq!(notes.recv().await, Some(Note::Ended(expected.into())));
        }
    }

    #[tokio::test]
    async fn oversize_and_unknown_replies_end_the_channel() {
        for bad in [true, false] {
            let (host, helper) = UnixStream::pair().unwrap();
            let mut helper = BufReader::new(helper);
            let (rpc, mut notes) = DriverRpc::start(host, "s");
            if bad {
                let helper_stream = helper.get_mut();
                let blob = vec![b'x'; MAX_LINE + 16];
                let write = async { let _ = helper_stream.write_all(&blob).await; };
                tokio::select! { _ = write => {}, n = notes.recv() => assert_eq!(n, None) }
            } else {
                send(&mut helper, json!({"jsonrpc":"2.0","id":99,"result":{}})).await;
                assert_eq!(notes.recv().await, None);
            }
            assert_eq!(rpc.fence(false, 1, 1).await, Err(RpcError::Closed));
        }
    }

    #[tokio::test]
    async fn desktop_carries_a_large_picture_and_idle_reads_both_fields() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        let picture = "A".repeat(2 * 1024 * 1024);
        let answer = async {
            let q = line(&mut helper).await;
            assert_eq!(q["method"], "driver/desktop");
            assert_eq!(q["params"], json!({"session":"s","image":true}));
            send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"result":{"windows":[],"apps":[],
                "image":{"format":"jpeg","base64":picture}}})).await;
        };
        let (reply, ()) = tokio::join!(rpc.desktop(true), answer);
        assert_eq!(reply.unwrap()["image"]["base64"].as_str().unwrap().len(), picture.len());
        let answer = async {
            let q = line(&mut helper).await;
            assert_eq!(q["method"], "driver/idle");
            assert_eq!(q["params"], json!({"session":"s"}));
            send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"result":{"idle_ms":1234,"front":true}})).await;
        };
        let (idle, ()) = tokio::join!(rpc.idle(), answer);
        assert_eq!(idle, Some(Idle { ms: 1234, front: true, escaped: false, escape_ms: None }));
    }

    #[tokio::test]
    async fn a_malformed_or_refused_idle_is_none_and_a_refused_desktop_keeps_its_code() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        for (key, body) in [
            ("result", json!({})),
            ("result", json!({"idle_ms":5000})),
            ("result", json!({"front":true})),
            ("result", json!({"idle_ms":-1,"front":true})),
            ("result", json!({"idle_ms":"5000","front":true})),
            ("result", json!({"idle_ms":5000,"front":1})),
            ("error", json!({"message":"refused"})),
        ] {
            let answer = async {
                let q = line(&mut helper).await;
                let mut reply = json!({"jsonrpc":"2.0","id":q["id"]});
                reply[key] = body.clone();
                send(&mut helper, reply).await;
            };
            let (idle, ()) = tokio::join!(rpc.idle(), answer);
            assert_eq!(idle, None, "{body}");
        }
        let answer = async {
            let q = line(&mut helper).await;
            send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"error":{"message":"not_allowed"}})).await;
        };
        let (reply, ()) = tokio::join!(rpc.desktop(false), answer);
        assert_eq!(reply, Err(RpcError::Refused("not_allowed".into())));
        rpc.shutdown();
        assert_eq!(rpc.desktop(false).await, Err(RpcError::Closed));
        assert_eq!(rpc.idle().await, None);
    }

    #[tokio::test]
    async fn desktop_and_idle_wait_behind_an_act_in_flight() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        let rpc = Arc::new(rpc);
        let owner = Arc::new(Mutex::new(crate::apex_driver::session::Core::new("s".into())));
        let _act = rpc.act_start(rpc.act_slot().await, rpc.frame(), json!({}), json!({}),
            None, None, false, None, ActCharge::new(&owner, "a", 1)).unwrap();
        let act = line(&mut helper).await;
        assert_eq!(act["method"], "driver/act");
        let desktop = tokio::spawn({ let r = rpc.clone(); async move { r.desktop(false).await } });
        tokio::task::yield_now().await;
        let idle = tokio::spawn({ let r = rpc.clone(); async move { r.idle().await } });
        assert!(tokio::time::timeout(Duration::from_millis(150), line(&mut helper)).await.is_err());
        send(&mut helper, json!({"jsonrpc":"2.0","id":act["id"],"result":{}})).await;
        for _ in 0..2 {
            let q = line(&mut helper).await;
            send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"result":{"idle_ms":1,"front":false}})).await;
        }
        assert!(desktop.await.unwrap().is_ok());
        assert_eq!(idle.await.unwrap(), Some(Idle { ms: 1, front: false, escaped: false, escape_ms: None }));
    }

    #[tokio::test]
    async fn an_exact_window_hint_is_sent_as_exact_and_a_plain_one_is_not() {
        let (host, helper) = UnixStream::pair().unwrap();
        let mut helper = BufReader::new(helper);
        let (rpc, _notes) = DriverRpc::start(host, "s");
        for exact in [true, false] {
            let hint = crate::apex_driver::session::TargetHint { pid: 1, bundle: "b".into(), window: Some(2), exact };
            let answer = async {
                let q = line(&mut helper).await;
                assert_eq!(q["params"].get("exact"), exact.then_some(&json!(true)));
                send(&mut helper, json!({"jsonrpc":"2.0","id":q["id"],"result":{"bound":true}})).await;
            };
            let (reply, ()) = tokio::join!(rpc.target(Some(&hint), false), answer);
            assert!(reply.is_ok());
        }
    }

    #[tokio::test]
    async fn dropping_closes_both_halves() {
        let (host, mut helper) = UnixStream::pair().unwrap();
        let (rpc, _notes) = DriverRpc::start(host, "s");
        drop(rpc);
        let mut byte = [0];
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), helper.read(&mut byte)).await.unwrap().unwrap(), 0);
    }
}
