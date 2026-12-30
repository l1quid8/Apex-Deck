use super::*;

fn command(preview: &Preview, op: &str) -> Command {
    Command {
        version: 1,
        op: op.into(),
        seq: preview.next,
        session: preview.session.clone(),
        text: (op == "text").then(|| "A little warmer".into()),
        ..Default::default()
    }
}

#[test]
fn preview_is_bound_and_ordered_without_a_writer() {
    let mut state = Preview::new().unwrap();
    assert_eq!(state.session.len(), 64);
    assert_ne!(state.session, Preview::new().unwrap().session);
    for op in ["text", "mute", "pause", "resume", "click", "approve"] {
        assert_eq!(state.advance(command(&state, op)), None);
    }
    let mut wrong = command(&state, "consent");
    wrong.session = Preview::new().unwrap().session;
    assert_eq!(state.advance(wrong), None);
    let replay = command(&state, "consent");
    assert_eq!(state.advance(command(&state, "consent")), Some("ready"));
    assert_eq!(state.advance(replay), None);
    let mut stale = command(&state, "text");
    stale.seq = 1;
    assert_eq!(state.advance(stale), None);
    for words in ["  ".to_string(), "🌙".repeat(257)] {
        let mut bad = command(&state, "text");
        bad.text = Some(words);
        assert_eq!(state.advance(bad), None);
    }
    assert_eq!(state.advance(command(&state, "text")), Some("ready"));
    assert_eq!(state.advance(command(&state, "pause")), Some("paused"));
    assert_eq!(state.advance(command(&state, "text")), None);
    assert_eq!(state.advance(command(&state, "mute")), Some("paused"));
    assert!(state.muted);
    assert_eq!(state.advance(command(&state, "resume")), Some("ready"));
    assert!(state.muted);
    assert_eq!(state.advance(command(&state, "unmute")), Some("ready"));
    assert_eq!(state.advance(command(&state, "stop")), Some("ended"));
    assert_eq!(state.advance(command(&state, "resume")), None);
}

#[test]
fn no_extra_authority_or_ambient_context() {
    for field in [
        "goal", "grant", "threadId", "session", "seq", "text", "target",
    ] {
        let mut value = json!({"version":1, "op":"reserve"});
        value[field] = json!("unexpected");
        assert!(serde_json::from_value::<Opening>(value).is_err());
    }
    assert!(serde_json::from_value::<Command>(
        json!({"version":1,"op":"consent","session":"fake","seq":1,"text":null})
    )
    .is_err());
}

#[tokio::test]
async fn helper_ack_must_explicitly_hold_the_reservation() {
    for (response, expected) in [
        (json!({"version":1,"reserved":true}), Some(true)),
        (json!({"version":1,"reserved":false}), Some(false)),
        (json!({"version":2,"reserved":true}), None),
        (json!({"registered":true}), None),
    ] {
        let (client, server) = UnixStream::pair().unwrap();
        let session = Preview::new().unwrap().session;
        let mut server = BufReader::new(server);
        let mut client = BufReader::new(client);
        let peer = async {
            let req = read::<serde_json::Value>(&mut server).await.unwrap();
            assert_eq!(req["method"], "driver/reserve");
            assert_eq!(req["params"], json!({"version":1,"session":session}));
            let answer = json!({"jsonrpc":"2.0","id":1,"result":response});
            server
                .get_mut()
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .unwrap();
        };
        let (held, ()) = tokio::join!(reserve_helper(&mut client, &session), peer);
        assert_eq!(held, expected);
    }
}

#[tokio::test]
async fn helper_or_app_loss_closes_both_sides_even_mid_command() {
    for lose_helper in [true, false] {
        let (server, app) = UnixStream::pair().unwrap();
        let (control, mut helper) = UnixStream::pair().unwrap();
        let mut app = BufReader::new(app);
        let task = tokio::spawn(run(
            BufReader::new(server),
            BufReader::new(control),
            Preview::new().unwrap(),
        ));
        let first: serde_json::Value = read(&mut app).await.unwrap();
        assert_eq!(first["state"], "reserved");
        let consent = json!({"op":"consent","seq":1,"version":1,"session":first["session"]});
        app.get_mut()
            .write_all(format!("{consent}\n").as_bytes())
            .await
            .unwrap();
        assert_eq!(
            read::<serde_json::Value>(&mut app).await.unwrap()["state"],
            "ready"
        );
        app.get_mut().write_all(b"{").await.unwrap();
        if lose_helper {
            helper.shutdown().await.unwrap();
        } else {
            app.get_mut().shutdown().await.unwrap();
        }
        assert!(timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .is_none());
        let mut byte = [0];
        assert_eq!(helper.read(&mut byte).await.unwrap(), 0);
        assert_eq!(app.read(&mut byte).await.unwrap(), 0);
    }
}

#[test]
fn dependency_boundary() {
    for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/apex_driver")).unwrap()
    {
        let path = file.unwrap().path();
        if path.ends_with("tests.rs") || !path.extension().is_some_and(|x| x == "rs") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        for name in [
            "ConcurrentRoom",
            "TurnLifecycleHook",
            "ParticipantId",
            "TurnRequest",
            "ComputerTurn",
            "crate::computer",
            "crate::Host",
            "personal_worker",
            "personal_voice",
            "live_room_state",
            "participant_holds",
            "api_tools",
            "room::",
            "thread_id",
        ] {
            assert!(!source.contains(name), "unexpected dependency: {name}");
        }
    }
    assert!(!include_str!("../computer.rs").contains("apex_driver"));
}

#[tokio::test]
async fn unknown_peer_cannot_reserve_or_receive_a_token() {
    for role in [false, true] {
        let (a, _b) = UnixStream::pair().unwrap();
        assert!(authenticate(BufReader::new(a), role).await.is_none());
    }
}

#[tokio::test]
async fn reserve_requires_newline_within_frame_limit() {
    for (size, terminated, accepted) in
        [(32, false, false), (8192, true, true), (8193, true, false)]
    {
        let (a, mut b) = UnixStream::pair().unwrap();
        let mut frame = br#"{"version":1,"op":"reserve"}"#.to_vec();
        frame.resize(size - usize::from(terminated), b' ');
        if terminated {
            frame.push(b'\n');
        }
        // Darwin's socket buffer can be only 8192 bytes. Start the reader
        // alongside the writer and keep it alive until both sides finish.
        let mut reader = BufReader::new(a);
        let send = async {
            b.write_all(&frame).await.unwrap();
            b.shutdown().await.unwrap();
        };
        let ((), request) = timeout(Duration::from_secs(2), async {
            tokio::join!(send, read::<Opening>(&mut reader))
        })
        .await
        .expect("reserve framing stalled");
        assert_eq!(
            request.is_some(),
            accepted,
            "size={size}, newline={terminated}"
        );
    }
}

#[test]
fn independent_switches_and_emergency_revoke_before_failed_writes() {
    use crate::authority_file::{fixture_path, tests::track_writes};
    use crate::computer::Computer;
    for failed in ["computer-enabled.json", "driver-preview-enabled.json"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let driver = LiveSessionCoordinator::new(root);
        let ucu = Computer::new(root);
        let untouched = || panic!("product setting crossed into UCU");
        assert!(!*driver.enabled.borrow());
        assert_eq!(driver.change(Setting::Enable, untouched), "enabled");
        assert!(*LiveSessionCoordinator::new(root).enabled.borrow());
        assert!(!ucu.enabled());
        ucu.set_enabled(true).unwrap();
        let generation = ucu.generation("fixture");
        assert_eq!(driver.change(Setting::Disable, untouched), "disabled");
        assert!(!*driver.enabled.borrow());
        assert!(ucu.enabled());
        assert_eq!(ucu.generation("fixture"), generation);
        assert_eq!(driver.change(Setting::Enable, untouched), "enabled");
        let subscription = driver.enabled.subscribe();
        ucu.set_enabled(false).unwrap();
        assert!(*driver.enabled.borrow());
        assert!(!subscription.has_changed().unwrap());
        assert!(ucu.generation("fixture") > generation);
        ucu.set_enabled(true).unwrap();
        let generation = ucu.generation("fixture");

        let target = fixture_path(&root.join(failed));
        std::fs::remove_file(&target).unwrap();
        std::fs::create_dir(target).unwrap();
        let (reply, writes) = track_writes(|| {
            driver.change(Setting::Emergency, || {
                assert!(!*driver.enabled.borrow());
                assert!(subscription.has_changed().unwrap());
                ucu.set_enabled(false).is_ok()
            })
        });
        assert_eq!(reply, "save_failed");
        assert_eq!(
            writes,
            [
                root.join("computer-enabled.json"),
                driver.settings.clone(),
                root.join("driver-capabilities.json")
            ]
        );
        assert!(!ucu.enabled());
        assert!(ucu.generation("fixture") > generation);
        assert!(!*driver.enabled.borrow());
        if failed == "driver-preview-enabled.json" {
            assert_eq!(driver.change(Setting::Enable, untouched), "save_failed");
            assert!(!*driver.enabled.borrow());
        }
    }
}

#[tokio::test]
async fn disabled_never_starts_helper_and_cutoff_drops_stalled_session_before_save() {
    let tmp = tempfile::tempdir().unwrap();
    let driver = LiveSessionCoordinator::new(tmp.path());
    let (server, app) = UnixStream::pair().unwrap();
    driver
        .reserve(BufReader::new(server), |_| async {
            panic!("started while disabled")
        })
        .await
        .unwrap();
    let reply = read::<serde_json::Value>(&mut BufReader::new(app))
        .await
        .unwrap();
    assert_eq!(reply, json!({"version":1,"state":"disabled"}));

    driver.enabled.send_replace(true);
    let (server, app) = UnixStream::pair().unwrap();
    let (control, helper) = UnixStream::pair().unwrap();
    let peer = driver.clone();
    let task = tokio::spawn(async move {
        peer.reserve(BufReader::new(server), |app| {
            run(app, BufReader::new(control), Preview::new().unwrap())
        })
        .await
    });
    let mut app = BufReader::new(app);
    assert_eq!(
        read::<serde_json::Value>(&mut app).await.unwrap()["state"],
        "reserved"
    );
    app.get_mut().write_all(b"{").await.unwrap();
    let result = tokio::task::spawn_blocking(move || {
        driver.change(Setting::Emergency, || {
            use std::io::Read;
            let mut byte = [0];
            assert_eq!(helper.into_std().unwrap().read(&mut byte).unwrap(), 0);
            assert_eq!(
                app.into_inner()
                    .into_std()
                    .unwrap()
                    .read(&mut byte)
                    .unwrap(),
                0
            );
            true
        })
    });
    assert_eq!(
        timeout(Duration::from_secs(2), result)
            .await
            .unwrap()
            .unwrap(),
        "disabled"
    );
    assert!(task.await.unwrap().is_none());
}

// ───────────────────────── session loop: fake app + fake helper ─────────────
mod live {
    mod planned;
    mod planned_desktop;
    mod planned_safety;
    use super::*;
    use crate::apex_driver::decision::{
        BoxFut, Capabilities, Decider, Decision, DecisionConfig, DecisionError, DecisionRequest,
        Level, Proposal, Route, Target, Verb, ADAPTER_VERSION, SCHEMA_VERSION,
    };
    use crate::apex_driver::decision::{read_request, Request, Step};

    /// The Return the Host itself sends after a named edit for these words, if they are one clear Return alone.
    fn host_return(then: &str) -> Option<String> {
        match read_request(then, &HashMap::new()) {
            Request::Steps(s) => match s.as_slice() { [Step::Return(chord)] => Some(chord.clone()), _ => None },
            _ => None,
        }
    }
    fn submit_key(then: &str) -> bool {
        host_return(then).is_some()
    }
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex as StdMutex;
    use tokio::sync::{mpsc, watch};

    fn prop(view: u64, verb: Verb) -> Proposal {
        Proposal { view, verb, note: None }
    }
    fn click(view: u64, target: &str) -> Proposal {
        prop(view, Verb::Click { target: target.into() })
    }
    fn finish(view: u64) -> Proposal {
        prop(view, Verb::Finish { refs: vec![] })
    }
    fn point(view: u64, target: &str) -> Proposal {
        prop(view, Verb::Point { target: Target::Ref(target.into()) })
    }
    fn inspect(view: u64, target: &str) -> Proposal {
        prop(view, Verb::Inspect { target: Target::Ref(target.into()) })
    }
    fn replace_field(view: u64, target: &str, value: &str) -> Proposal {
        prop(view, Verb::ReplaceField { target: target.into(), value: value.into() })
    }

    type Log = Arc<StdMutex<Vec<(String, serde_json::Value)>>>;
    /// Every request line the host sent, whole (id, method, params), in wire order.
    type Raw = Arc<StdMutex<Vec<serde_json::Value>>>;
    type Reply = dyn Fn(&str, &serde_json::Value) -> Option<serde_json::Value> + Send + Sync;

    fn observation(view: u64) -> serde_json::Value {
        json!({"view":view,"scene":1,"app":"Calculator","window_title":"Calculator",
               "image_size":[100,100],"image":null,"withheld":null,
               "elements":[{"ref":"e1","role":"AXButton","label":"Blue adapter","enabled":true,"frame":[1,1,5,5],"value":null,"actions":["press"]},
                           {"ref":"e2","role":"AXTextField","label":"Note","enabled":true,"frame":[1,9,5,5],"value":null,"actions":[]}]})
    }

    /// With `APEX_DRIVER_TEST_AUDIT=<file>`, one line per act the host sent: its fence, its target as last shown, and
    /// the test. For reading what a handover does across every scenario here, not an assertion.
    fn audit(method: &str, params: &serde_json::Value, result: &serde_json::Value) {
        thread_local!(static SEEN: std::cell::RefCell<(serde_json::Value, bool)> = Default::default());
        let Some(path) = std::env::var_os("APEX_DRIVER_TEST_AUDIT") else { return };
        SEEN.with_borrow_mut(|(shown, auto)| match method {
            "driver/observe" => *shown = result["elements"].clone(),
            "driver/fence" => *auto = params["autopilot"] == true,
            "driver/act" => {
                let p = &params["proposal"];
                let id = if p["ref"].is_null() { &p["at_ref"] } else { &p["ref"] };
                let target = shown.as_array().and_then(|l| l.iter().find(|e| &e["ref"] == id)).cloned();
                let line = json!({"test":std::thread::current().name(),"autopilot":*auto,"act":p,"value":params["value"],"target":target});
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
                file.write_all(format!("{line}\n").as_bytes()).unwrap();
            }
            _ => {}
        });
    }

    fn default_reply(method: &str, p: &serde_json::Value) -> Option<serde_json::Value> {
        Some(match method {
            "driver/target" if p["preserve_window"] == true =>
                json!({"app":"Calculator","window_title":"Calculator","bound":true,"preserved":true}),
            "driver/target" => json!({"app":"Calculator","window_title":"Calculator","bound":true}),
            "driver/observe" => observation(p["view"].as_u64().unwrap()),
            "driver/fence" => json!({"open":p["open"],"planning_generation":p["planning_generation"]}),
            "driver/cue" => json!({"pending":p["pending"]}),
            "driver/act" => json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                "status":"verified","effects":1,"detail":"selection_changed","next_view":null}),
            // Someone is busy at the Mac, so a task they took over stays held, but nobody has pressed Escape.
            "driver/idle" => json!({"idle_ms":0,"front":false,"escaped":false,"escape_ms":86_400_000}),
            _ => json!({}),
        })
    }

    /// Fake helper: logs every request, answers via `reply`, and can inject lines.
    fn helper(peer: UnixStream, reply: Arc<Reply>) -> (Log, Raw, mpsc::UnboundedSender<serde_json::Value>) {
        let log: Log = Arc::default();
        let raw: Raw = Arc::default();
        let raw_seen = raw.clone();
        let (inject, mut injected) = mpsc::unbounded_channel::<serde_json::Value>();
        let (read_half, mut write_half) = peer.into_split();
        let (lines_tx, mut lines) = mpsc::unbounded_channel::<serde_json::Value>();
        tokio::spawn(async move {
            let mut r = BufReader::new(read_half);
            while let Some(v) = read_from::<serde_json::Value, _>(&mut r).await {
                if lines_tx.send(v).is_err() {
                    break;
                }
            }
        });
        let seen = log.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(req) = lines.recv() => {
                        let method = req["method"].as_str().unwrap().to_string();
                        seen.lock().unwrap().push((method.clone(), req["params"].clone()));
                        raw_seen.lock().unwrap().push(req.clone());
                        // The closure also sees the request id (`__id`) so a script can answer by id.
                        let mut params = req["params"].clone();
                        params["__id"] = req["id"].clone();
                        if let Some(result) = reply(&method, &params) {
                            audit(&method, &params, &result);
                            // `{"__error": "<code>"}` stands for the helper refusing with that code.
                            let answer = match result["__error"].as_str() {
                                Some(code) => json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":code}}),
                                None => json!({"jsonrpc":"2.0","id":req["id"],"result":result}),
                            };
                            if write_half.write_all(format!("{answer}\n").as_bytes()).await.is_err() { break }
                        }
                    }
                    Some(v) = injected.recv() => {
                        if write_half.write_all(format!("{v}\n").as_bytes()).await.is_err() { break }
                        // The real helper immediately closes the reservation after driver/ended.
                        if v["method"] == "driver/ended" { break; }
                    }
                    else => break,
                }
            }
        });
        (log, raw, inject)
    }

    type Script = dyn Fn(usize, &DecisionRequest) -> Result<Proposal, DecisionError> + Send + Sync;
    struct FakeDecider {
        script: Box<Script>,
        calls: AtomicUsize,
        goals: StdMutex<Vec<String>>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
        block: bool,
        /// When set, every decision waits for a permit before it answers, so a notice can land
        /// mid-thought.
        hold: Option<Arc<tokio::sync::Semaphore>>,
    }
    impl Decider for FakeDecider {
        fn decide<'a>(&'a self, _c: &'a DecisionConfig, request: DecisionRequest, mut cancel: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            Box::pin(async move {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                self.goals.lock().unwrap().push(request.goal.clone());
                if let Some(hold) = &self.hold {
                    let _ = hold.acquire().await;
                }
                if self.block {
                    let _ = cancel.wait_for(|c| *c).await;
                    self.cancelled.store(true, Ordering::SeqCst);
                    return Err(DecisionError::Cancelled);
                }
                (self.script)(n, &request).map(|proposal| Decision { proposal, more: Vec::new(), usage: Default::default() })
            })
        }
    }
    fn view_of(r: &DecisionRequest) -> u64 {
        r.observation.view
    }
    fn decider(script: impl Fn(usize, &DecisionRequest) -> Result<Proposal, DecisionError> + Send + Sync + 'static, block: bool) -> Arc<FakeDecider> {
        Arc::new(FakeDecider { script: Box::new(script), calls: 0.into(), goals: Default::default(), cancelled: Default::default(), block, hold: None })
    }
    fn holding_decider(
        script: impl Fn(usize, &DecisionRequest) -> Result<Proposal, DecisionError> + Send + Sync + 'static,
        hold: Arc<tokio::sync::Semaphore>,
    ) -> Arc<FakeDecider> {
        Arc::new(FakeDecider { script: Box::new(script), calls: 0.into(), goals: Default::default(),
            cancelled: Default::default(), block: false, hold: Some(hold) })
    }
    fn click_then_finish(n: usize, r: &DecisionRequest) -> Result<Proposal, DecisionError> {
        let view = view_of(r);
        Ok(if n == 0 { click(view, "e1") } else { finish(view) })
    }

    struct App {
        r: BufReader<UnixStream>,
        session: String,
        seq: u64,
        seen: VecDeque<serde_json::Value>,
        /// Every line the host wrote to the app (for the C3 transcript fixture).
        lines: Vec<serde_json::Value>,
    }
    impl App {
        async fn send(&mut self, op: &str, extra: serde_json::Value) -> u64 {
            let seq = self.seq;
            self.seq += 1;
            let mut v = json!({"version":1,"op":op,"session":self.session,"seq":seq});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            self.r.get_mut().write_all(format!("{v}\n").as_bytes()).await.unwrap();
            seq
        }
        async fn next(&mut self) -> serde_json::Value {
            if let Some(v) = self.seen.pop_front() {
                return v;
            }
            let v = timeout(Duration::from_secs(3), read_from::<serde_json::Value, _>(&mut self.r))
                .await
                .expect("app read timed out")
                .expect("app channel closed");
            self.lines.push(v.clone());
            v
        }
        /// Read until `pred`, returning everything read (the match last).
        async fn until(&mut self, pred: impl Fn(&serde_json::Value) -> bool) -> Vec<serde_json::Value> {
            let mut all = Vec::new();
            loop {
                let v = self.next().await;
                let done = pred(&v);
                all.push(v);
                if done {
                    return all;
                }
            }
        }
        /// Read through the end of a goal: `phase: ready`, then the final shelf the host sends
        /// after it (ready first, or the app's `ready` would clear that sentence on arrival).
        async fn goal_over(&mut self) -> Vec<serde_json::Value> {
            let mut all = self.until(|v| v["phase"] == "ready").await;
            if let Some(v) = self.seen.pop_front() {
                if v["event"] == "shelf" { all.push(v) } else { self.seen.push_front(v) }
                return all;
            }
            if let Ok(Some(v)) = timeout(Duration::from_millis(300), read_from::<serde_json::Value, _>(&mut self.r)).await {
                self.lines.push(v.clone());
                if v["event"] == "shelf" { all.push(v) } else { self.seen.push_front(v) }
            }
            all
        }
        async fn event(&mut self, name: &str) -> serde_json::Value {
            self.until(|v| v["event"] == name).await.pop().unwrap()
        }
        async fn quiet(&mut self) -> Vec<serde_json::Value> {
            let mut out = Vec::new();
            while let Ok(Some(v)) = timeout(Duration::from_millis(200), read_from::<serde_json::Value, _>(&mut self.r)).await {
                self.lines.push(v.clone());
                out.push(v);
            }
            out
        }
    }

    struct Rig {
        app: App,
        log: Log,
        raw: Raw,
        inject: mpsc::UnboundedSender<serde_json::Value>,
        task: tokio::task::JoinHandle<Option<()>>,
        core: session::Shared,
        decider: Arc<FakeDecider>,
        /// Live switch for `supervised`, read by the capability closure.
        supervised: Arc<std::sync::atomic::AtomicBool>,
        autopilot: Arc<std::sync::atomic::AtomicBool>,
        /// Live switch for `decide`, read by the capability closure.
        decide: Arc<std::sync::atomic::AtomicBool>,
        consent_reply: serde_json::Value,
    }
    impl Rig {
        fn count(&self, method: &str) -> usize {
            self.log.lock().unwrap().iter().filter(|(m, _)| m == method).count()
        }
        fn methods(&self) -> Vec<String> {
            self.log.lock().unwrap().iter().map(|(m, _)| m.clone()).collect()
        }
        fn helper_says(&self, v: serde_json::Value) {
            self.inject.send(v).unwrap();
        }
    }

    async fn rig(decider: Arc<FakeDecider>, level: Level, supervised: bool, reply: Arc<Reply>, prep: impl FnOnce(&mut Preview)) -> Rig {
        rig_voice(decider, level, supervised, reply, prep, "off", false).await
    }
    async fn rig_voice(decider: Arc<FakeDecider>, level: Level, supervised: bool, reply: Arc<Reply>, prep: impl FnOnce(&mut Preview), voice: &str, voice_local: bool) -> Rig {
        rig_caps(decider, level, supervised, true, reply, prep, voice, voice_local).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn rig_caps(decider: Arc<FakeDecider>, level: Level, supervised: bool, decide: bool, reply: Arc<Reply>, prep: impl FnOnce(&mut Preview), voice: &str, voice_local: bool) -> Rig {
        let supervised_flag = Arc::new(std::sync::atomic::AtomicBool::new(supervised));
        let flag = supervised_flag.clone();
        let autopilot_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let autopilot_read = autopilot_flag.clone();
        let decide_flag = Arc::new(std::sync::atomic::AtomicBool::new(decide));
        let decide_read = decide_flag.clone();
        let (server, app) = UnixStream::pair().unwrap();
        let (control, peer) = UnixStream::pair().unwrap();
        let (log, raw, inject) = helper(peer, reply);
        let mut preview = Preview::new().unwrap();
        let d = decider.clone();
        preview.deps = Deps {
            decider: d,
            caps: Arc::new(move || Capabilities { decide: decide_read.load(Ordering::SeqCst), supervised: flag.load(Ordering::SeqCst), autopilot: autopilot_read.load(Ordering::SeqCst), voice_cloud: true, voice_local, ..Default::default() }),
            profile: Arc::new(move |_| Some((DecisionConfig { base_url: "http://x".into(), route: Route::ChatCompletions, model: "m".into(), key_name: None }, level, false))),
            mint: Arc::new(|route| Box::pin(async move {
                if matches!(route.as_str(), "openai" | "gemini" | "gemini_live") {
                    Ok(crate::apex_driver::voice_token::Minted { token: "ek_test_token".into(), expires_at: 1_800_000_000, model: "gpt-4o-transcribe".into() })
                } else { Err("unavailable") }
            })),
            saved_agents: Arc::new(Vec::new),
            activity: crate::apex_driver::activity::Activity::off(),
            // Exact commands are proved by themselves here. `tests/live/planned.rs` turns this on; the variable runs
            // every exact test with planning on, to see what a handover changes.
            general: std::env::var_os("APEX_DRIVER_TEST_GENERAL").is_some(),
        };
        prep(&mut preview);
        let core = preview.core.clone();
        // Send any test selection through the real consent decoder and recheck.
        let consent = {
            let mut state = core.lock().unwrap();
            let mut fields = json!({"profile":state.profile.take().unwrap_or_else(|| "p".into()),"voice":voice});
            if let Some(id) = state.agent_id.take() { fields["agent_id"] = json!(id); }
            fields
        };
        let task = tokio::spawn(run(BufReader::new(server), BufReader::new(control), preview));
        let mut app = App { r: BufReader::new(app), session: String::new(), seq: 1, seen: VecDeque::new(), lines: Vec::new() };
        let first = app.next().await;
        assert_eq!(first["state"], "reserved");
        assert!(first.get("seq").is_none());
        app.session = first["session"].as_str().unwrap().to_string();
        app.send("consent", consent).await;
        let ready = app.next().await;
        assert_eq!((ready["state"].clone(), ready["seq"].clone()), (json!("ready"), json!(1)));
        Rig { app, log, raw, inject, task, core, decider, supervised: supervised_flag, autopilot: autopilot_flag, decide: decide_flag, consent_reply: ready }
    }
    fn default() -> Arc<Reply> {
        Arc::new(default_reply)
    }
    fn is_confirm(v: &serde_json::Value) -> bool {
        v["event"] == "confirm"
    }
    async fn goal(app: &mut App, text: &str) {
        app.send("goal", json!({"text":text,"source":"typed"})).await;
        assert_eq!(app.next().await["state"], "ready");
    }

    /// With model decisions switched off, no target is ever bound. The goal must say so at once,
    /// not wait ten seconds for a window and then blame the missing app.
    #[tokio::test]
    async fn decisions_off_says_so_immediately_instead_of_blaming_the_window() {
        let mut r = rig_caps(decider(click_then_finish, false), Level::Supervised, true, false, default(), |_| {}, "off", false).await;
        goal(&mut r.app, "press the blue adapter").await;
        let said = tokio::time::timeout(Duration::from_secs(3), r.app.until(|v| v["message"]["spans"][0]["text"].is_string()))
            .await
            .expect("decisions-off must answer well before the 10 s target wait");
        assert_eq!(said.last().unwrap()["message"]["spans"][0]["text"], "Model decisions are switched off");
        assert_eq!(r.count("driver/target"), 0);
        assert_eq!(r.count("driver/observe"), 0);
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
    }

    fn saved_agent(access: apex_core::Access) -> (apex_core::ParticipantConfig, String) {
        let mut agent: apex_core::ParticipantConfig = serde_json::from_value(json!({
            "id": "codex-sub",
            "display_name": "Codex",
            "backend": { "kind": "agent", "tool": "codex", "model": "gpt-6.1-terra" },
            "persona": "",
            "access": access,
        })).unwrap();
        agent.media = None;
        let origin = apex_adapters::live_decision::subscription_origin(apex_core::AgentTool::Codex);
        let pid = apex_core::computer_live::profile_id("", &origin, "subscription", "gpt-6.1-terra");
        (agent, pid)
    }

    fn with_saved_profile(vision: bool) -> impl FnOnce(&mut Preview) {
        move |p| {
            let (agent, pid) = saved_agent(apex_core::Access::Full);
            let (config, _) = crate::apex_driver::agents::resolve_qual_target("agent:codex-sub", &[agent], |_| true).unwrap();
            p.deps.profile = Arc::new(move |id| (id == Some(pid.as_str())).then(|| (config.clone(), Level::Supervised, vision)));
        }
    }

    fn model() -> DecisionConfig {
        DecisionConfig { base_url: "https://a.example/v1".into(), route: Route::ChatCompletions, model: "m".into(), key_name: Some("KEY".into()) }
    }
    /// The profile the rig talks to, with or without a recorded vision pass.
    fn with_vision(vision: bool) -> impl FnOnce(&mut Preview) {
        move |p| p.deps.profile = Arc::new(move |_| Some((model(), Level::Supervised, vision)))
    }
    /// A helper that attaches a picture whenever the host asked for one (`ax+safe-image-v1`).
    fn picture_when_asked() -> Arc<Reply> {
        Arc::new(|m, p| {
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" && p["detail"] == "ax+safe-image-v1" {
                result["image"] = json!({"format":"jpeg","base64":"AQID"});
            }
            Some(result)
        })
    }
    async fn approve(r: &mut Rig) -> serde_json::Value {
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        confirm
    }
    /// Approves each card there is until the goal is over: only paying shows one. Returns how many.
    async fn paid(r: &mut Rig) -> (Vec<serde_json::Value>, usize) {
        let (mut all, mut cards) = (Vec::new(), 0);
        loop {
            let mut seen = r.app.until(|v| is_confirm(v) || v["phase"] == "ready").await;
            let last = seen.last().unwrap().clone();
            if is_confirm(&last) {
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":last["action_id"],"approved":true}}));
                cards += 1;
                all.append(&mut seen);
                continue;
            }
            r.app.seen.push_front(last);
            seen.pop();
            all.append(&mut seen);
            all.append(&mut r.app.goal_over().await);
            return (all, cards);
        }
    }
    fn click_at(view: u64, at: [u32; 2]) -> Proposal {
        prop(view, Verb::ClickAt { at })
    }
    fn last_shelf(seen: &[serde_json::Value]) -> String {
        seen.iter().rev().find(|v| v["event"] == "shelf").unwrap()["message"]["spans"][0]["text"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn visual_timing_is_opt_in_and_never_joins_a_model_prompt_or_app_event() {
        for mode in ["shot", "ocr", "missing", "extra", "wrong_view", "reversed", "too_old", "bad_type", "no_image"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("redacted.jsonl");
            let vision = !matches!(mode, "ocr" | "no_image");
            let reply: Arc<Reply> = Arc::new(move |m, p| {
                let mut result = default_reply(m, p)?;
                if m != "driver/observe" { return Some(result); }
                if vision { result["image"] = json!({"format":"jpeg","base64":"AQID"}); }
                if mode == "missing" { return Some(result); }
                let mut meta = json!({"source":"one_shot","view":p["view"],"request_age_ms":127,"completion_age_ms":82});
                match mode {
                    "ocr" => meta = json!({"source":"stream_ocr","view":p["view"],"display_age_ms":430,"reused":true}),
                    "extra" => meta["title"] = json!("MUST_STAY_OUT"),
                    "wrong_view" => meta["view"] = json!(0),
                    "reversed" => meta["completion_age_ms"] = json!(128),
                    "too_old" => meta["request_age_ms"] = json!(600001),
                    "bad_type" => meta["request_age_ms"] = json!(true),
                    _ => {}
                }
                result["visual_timing"] = meta;
                Some(result)
            });
            let fake = decider(move |_, r| {
                assert_eq!(r.observation.image.is_some(), vision);
                let body = serde_json::to_string(&r.observation).unwrap();
                assert!(!body.contains("timing") && !body.contains("age_ms") && !body.contains("MUST_STAY_OUT"));
                Ok(finish(view_of(r)))
            }, false);
            let mut r = rig(fake, Level::Supervised, true, reply, |p| {
                with_vision(vision)(p);
                p.deps.activity = crate::apex_driver::activity::Activity::at(path.clone());
            }).await;
            goal(&mut r.app, "find the blue adapter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(last_shelf(&seen), "All done", "{mode}");
            assert!(r.log.lock().unwrap().iter().any(|(m,p)| m=="driver/observe" && p["visual_timing"]==true));
            assert_eq!(r.decider.calls.load(Ordering::SeqCst), 1);
            let activity = std::fs::read_to_string(&path).unwrap();
            assert!(!activity.contains("MUST_STAY_OUT") && !activity.contains("AQID"));
            let app = serde_json::to_string(&r.app.lines).unwrap();
            assert!(!app.contains("age_ms") && !app.contains("timing"));
            let logged = activity.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .find(|e| e["event"]=="observe").unwrap();
            assert!(logged["observe_ms"].is_u64());
            match mode {
                "shot" => assert_eq!(logged["visual_timing"], json!({"source":"one_shot","request_age_ms":127,"completion_age_ms":82})),
                "ocr" => assert_eq!(logged["visual_timing"], json!({"source":"stream_ocr","display_age_ms":430,"reused":true})),
                _ => assert!(logged["visual_timing"].is_null(), "{mode}"),
            }
        }
    }

    /// The image is the profile's own record, nothing else: a profile without `vision` is never
    /// asked for a picture, and a helper that sends one anyway has it dropped before the model.
    #[tokio::test]
    async fn images_are_never_sent_for_a_profile_without_vision() {
        let reply: Arc<Reply> = Arc::new(|m, p| {
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" {
                assert_eq!(p["detail"], "ax");
                result["image"] = json!({"format":"jpeg","base64":"AQID"});
            }
            Some(result)
        });
        let fake = decider(|_, r| {
            assert!(!r.allow_image);
            assert!(r.observation.image.is_none());
            assert!(apex_adapters::live_decision::build_prompt(r).unwrap().image.is_none());
            Ok(finish(view_of(r)))
        }, false);
        let mut r = rig(fake, Level::Supervised, true, reply, with_vision(false)).await;
        goal(&mut r.app, "find the blue adapter").await;
        let seen = r.app.goal_over().await;
        assert_eq!(last_shelf(&seen), "All done");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 1);
        assert!(!serde_json::to_string(&r.app.lines).unwrap().contains("AQID"));
    }

    #[tokio::test]
    async fn observe_watches_for_takeover_in_the_current_plan() {
        let mut r = rig(decider(|_, r| Ok(finish(view_of(r))), false),
            Level::Supervised, true, default(), with_vision(true)).await;
        goal(&mut r.app, "find the blue adapter").await;
        assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
        assert_eq!(r.count("driver/act"), 0);
        let gen = r.core.lock().unwrap().planning_generation;
        for _ in 0..100 {
            {
                let log = r.log.lock().unwrap();
                let read = log.iter().position(|(m, _)| m == "driver/observe").unwrap();
                assert_eq!(log[read].1["planning_generation"], gen);
                if log[read + 1..].iter().any(|(m, p)| m == "driver/fence" && p["open"] == false
                    && p["planning_generation"] == gen) { return; }
            }
            tokio::task::yield_now().await;
        }
        panic!("input watch never ended after Finish");
    }

    /// A vision profile gets the picture (and only through the image side of the prompt).
    #[tokio::test]
    async fn a_vision_profile_gets_the_picture_beside_the_text() {
        let fake = decider(|_, r| {
            assert!(r.allow_image && r.observation.image.is_some());
            let prompt = apex_adapters::live_decision::build_prompt(r).unwrap();
            assert!(prompt.image.is_some() && !prompt.user_text.contains("AQID"));
            Ok(finish(view_of(r)))
        }, false);
        let mut r = rig(fake, Level::Supervised, true, picture_when_asked(), with_vision(true)).await;
        goal(&mut r.app, "find the blue adapter").await;
        assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
        assert!(!serde_json::to_string(&r.app.lines).unwrap().contains("AQID"));
    }

    /// A picture the helper held back (a password field, a sheet): this step is planned from the
    /// text alone, and the goal goes on instead of ending. `at` is not allowed in that step.
    #[tokio::test]
    async fn a_withheld_image_falls_back_to_a_text_only_step() {
        let reply: Arc<Reply> = Arc::new(|m, p| {
            let result = default_reply(m, p)?;
            if m == "driver/observe" { assert_eq!(p["detail"], "ax+safe-image-v1"); }
            Some(result)
        });
        let fake = decider(|n, r| {
            assert!(!r.allow_image && r.observation.image.is_none());
            Ok(if n == 0 { click_at(view_of(r), [10, 10]) } else { finish(view_of(r)) })
        }, false);
        let mut r = rig(fake, Level::Supervised, true, reply, with_vision(true)).await;
        goal(&mut r.app, "find the blue adapter").await;
        let seen = r.app.goal_over().await;
        assert_ne!(last_shelf(&seen), "I couldn’t safely share this window. Turn off screenshots to use text only");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 1, "it asked the model, text only");
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0), "an `at` without a picture acts on nothing");
        // And a plain text answer in the same situation completes the goal.
        let fake = decider(|_, r| { assert!(!r.allow_image); Ok(finish(view_of(r))) }, false);
        let mut r = rig(fake, Level::Supervised, true, default(), with_vision(true)).await;
        goal(&mut r.app, "find the blue adapter").await;
        assert_eq!(last_shelf(&r.app.goal_over().await), "All done");
    }

    /// Qualification can be redone while a goal runs. The picture goes only if the same profile
    /// still has vision after the capture.
    #[tokio::test]
    async fn vision_lost_after_the_capture_stops_the_picture_going_out() {
        let observed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = observed.clone();
        let reply: Arc<Reply> = Arc::new(move |m, p| {
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" {
                seen.store(true, Ordering::SeqCst);
                result["image"] = json!({"format":"jpeg","base64":"AQID"});
            }
            Some(result)
        });
        let fake = decider(|_, _| unreachable!("no request may be made"), false);
        let mut r = rig(fake, Level::Supervised, true, reply, move |p| {
            p.deps.profile = Arc::new(move |_| Some((model(), Level::Supervised, !observed.load(Ordering::SeqCst))));
        }).await;
        goal(&mut r.app, "find the blue adapter").await;
        assert_eq!(last_shelf(&r.app.goal_over().await), "Window sharing changed. Please try again");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn at_without_a_screenshot_in_this_step_is_refused() {
        let fake = decider(|_, r| Ok(click_at(view_of(r), [10, 10])), false);
        let mut r = rig(fake, Level::Supervised, true, default(), with_vision(false)).await;
        goal(&mut r.app, "click the thumbnail").await;
        let seen = r.app.goal_over().await;
        assert_eq!(last_shelf(&seen), "The model gave an answer I can't use, so nothing changed — try again");
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    #[tokio::test]
    async fn at_outside_the_screenshot_is_refused() {
        // `image_size` in the rig's observation is 100 x 100.
        for at in [[100, 5], [5, 100], [4000, 4000]] {
            let fake = decider(move |_, r| Ok(click_at(view_of(r), at)), false);
            let mut r = rig(fake, Level::Supervised, true, picture_when_asked(), with_vision(true)).await;
            goal(&mut r.app, "click the thumbnail").await;
            let seen = r.app.goal_over().await;
            assert_eq!(last_shelf(&seen), "The model gave an answer I can't use, so nothing changed — try again", "{at:?}");
            assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0), "{at:?}");
        }
    }

    #[tokio::test]
    async fn click_at_asks_in_words_and_forwards_the_pixel() {
        let fake = decider(|n, r| Ok(if n == 0 { click_at(view_of(r), [99, 40]) } else { finish(view_of(r)) }), false);
        let photo = picture_when_asked();
        let reply: Arc<Reply> = Arc::new(move |m,p| {
            let mut v = photo(m,p)?;
            if m=="driver/observe" {
                v["elements"][0]["label"] = json!("Thumbnail");
                v["elements"][0]["frame"] = json!([85,35,15,12]);
            }
            Some(v)
        });
        let mut r = rig(fake, Level::Supervised, true, reply, with_vision(true)).await;
        goal(&mut r.app, "click the thumbnail").await;
        let confirm = approve(&mut r).await;
        assert_eq!(confirm["message"]["spans"][0]["text"], "Click here?");
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"] == "Clicking there"), "{seen:?}");
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["proposal"], json!({"verb":"click","view":1,"at":[99,40],"at_ref":"e1"}));
        assert_eq!(r.core.lock().unwrap().effects, 1);
    }

    #[tokio::test]
    async fn scroll_and_type_at_use_their_own_words_and_forward_the_pixel() {
        use crate::apex_driver::decision::Direction;
        let fake = decider(|n, r| {
            let v = view_of(r);
            Ok(match n {
                0 => prop(v, Verb::ScrollAt { at: [20, 30], direction: Direction::Down, steps: 2 }),
                1 => prop(v, Verb::TypeTextAt { at: [50, 60], value: "v1".into() }),
                _ => finish(v),
            })
        }, false);
        let photo = picture_when_asked();
        let reply: Arc<Reply> = Arc::new(move |m,p| {
            let mut v = photo(m,p)?;
            if m=="driver/observe" {
                v["elements"][0]["label"] = json!("Video list");
                v["elements"][0]["role"] = json!("AXList");
                v["elements"][0]["frame"] = json!([10,20,30,20]);
                if p["view"]==2 {
                    v["elements"][1]["label"] = json!("Comment");
                    v["elements"][1]["frame"] = json!([40,50,20,20]);
                }
            }
            Some(v)
        });
        let mut r = rig(fake, Level::Supervised, true, reply, with_vision(true)).await;
        goal(&mut r.app, "scroll the video list down and then type “preview” in the comment box").await;
        assert_eq!(approve(&mut r).await["message"]["spans"][0]["text"], "Scroll down here?");
        assert_eq!(approve(&mut r).await["message"]["spans"][0]["text"], "Type “preview” there?");
        r.app.goal_over().await;
        let log = r.log.lock().unwrap();
        let acts: Vec<_> = log.iter().filter(|(m, _)| m == "driver/act").map(|(_, p)| p.clone()).collect();
        assert_eq!(acts[0]["proposal"], json!({"verb":"scroll","view":1,"at":[20,30],"at_ref":"e1","direction":"down","steps":2}));
        assert_eq!(acts[1]["proposal"], json!({"verb":"type_text","view":2,"at":[50,60],"at_ref":"e2","value":"v1"}));
        assert_eq!(acts[1]["value"], "preview");
    }

    /// Preview level (or supervised off) shows where but never acts, `at` included.
    #[tokio::test]
    async fn an_at_verb_needs_supervised_like_any_click() {
        let fake = decider(|_, r| Ok(click_at(view_of(r), [10, 10])), false);
        let mut r = rig(fake, Level::Preview, false, picture_when_asked(), |p| {
            p.deps.profile = Arc::new(|_| Some((model(), Level::Preview, true)));
        }).await;
        goal(&mut r.app, "click the thumbnail").await;
        let seen = r.app.goal_over().await;
        assert_eq!(last_shelf(&seen), "I can show you where, but clicking needs supervised mode");
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    fn stale_reply(detail: &'static str, status: &'static str) -> Arc<Reply> {
        Arc::new(move |m, p| {
            if m == "driver/act" {
                return Some(json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                    "status":status,"effects":0,"detail":detail,"next_view":null}));
            }
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" && p["detail"] == "ax+safe-image-v1" {
                result["image"] = json!({"format":"jpeg","base64":"AQID"});
                result["elements"].as_array_mut().unwrap().push(json!({"ref":"e3","role":"AXButton","label":"Thumbnail",
                    "frame":[8,8,5,5],"value":null,"actions":["press"],"enabled":true}));
            }
            Some(result)
        })
    }

    /// The pixels moved under an `at` click, so nothing was pressed: look again and re-plan, but
    /// at most twice, so a page that keeps moving can't loop forever.
    #[tokio::test]
    async fn changed_pixels_re_plan_at_most_twice() {
        let receipts = Arc::new(StdMutex::new(Vec::new()));
        let seen = receipts.clone();
        let fake = decider(move |_, r| {
            seen.lock().unwrap().push(r.last_receipt.as_ref().map(|x| x.detail.clone()));
            Ok(click_at(view_of(r), [10, 10]))
        }, false);
        let mut r = rig(fake, Level::Supervised, true, stale_reply("content_changed", "stale"), with_vision(true)).await;
        goal(&mut r.app, "click the thumbnail").await;
        for _ in 0..3 { approve(&mut r).await; }
        let seen = r.app.goal_over().await;
        assert_eq!(last_shelf(&seen), "The screen moved on, so I didn't do it");
        assert_eq!((r.count("driver/act"), r.count("driver/observe"), r.decider.calls.load(Ordering::SeqCst)), (3, 3, 3));
        assert_eq!(*receipts.lock().unwrap(), [None, Some("content_changed".to_string()), Some("content_changed".to_string())],
            "each re-plan sees the stale receipt");
        assert_eq!(r.core.lock().unwrap().effects, 0);
    }

    /// Only `content_changed` on an `at` act re-plans. A moved window, or any refusal, ends the goal.
    #[tokio::test]
    async fn other_refusals_and_stale_reasons_still_end_the_goal() {
        for (detail, status, sentence) in [
            ("window_moved", "stale", "The screen moved on, so I didn't do it"),
            ("spot_covered", "refused", "I wasn't able to do that"),
            ("content_changed", "refused", "I wasn't able to do that"),
        ] {
            let fake = decider(|_, r| Ok(click_at(view_of(r), [10, 10])), false);
            let mut r = rig(fake, Level::Supervised, true, stale_reply(detail, status), with_vision(true)).await;
            goal(&mut r.app, "click the thumbnail").await;
            approve(&mut r).await;
            let seen = r.app.goal_over().await;
            assert_eq!(last_shelf(&seen), sentence, "{detail} {status}");
            assert_eq!((r.count("driver/act"), r.decider.calls.load(Ordering::SeqCst)), (1, 1), "{detail} {status}");
        }
    }

    /// A ref click that goes stale keeps ending the goal, whatever the detail says.
    #[tokio::test]
    async fn a_stale_ref_click_never_re_plans() {
        let fake = decider(click_then_finish, false);
        let mut r = rig(fake, Level::Supervised, true, stale_reply("content_changed", "stale"), with_vision(true)).await;
        goal(&mut r.app, "press the blue adapter").await;
        approve(&mut r).await;
        assert_eq!(last_shelf(&r.app.goal_over().await), "The screen moved on, so I didn't do it");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 1);
    }

    /// A typed correction needs a positive acknowledgement of the original binding.
    #[tokio::test]
    async fn unhinted_correction_requires_the_same_window_before_observation() {
        for acknowledge in [false, true] {
            let first = std::sync::atomic::AtomicBool::new(true);
            let reply: Arc<Reply> = Arc::new(move |m, p| {
                if m != "driver/target" { return default_reply(m, p); }
                let first = first.swap(false, Ordering::SeqCst);
                // An old helper picks another app but never supplies proof.
                let same = p["preserve_window"] == true && acknowledge;
                Some(json!({"app":if first || same {"Calculator"} else {"Other"},
                    "window_title":"Test","bound":true,"preserved":same}))
            });
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            r.app.send("text", json!({"text":"press the blue adapter"})).await;
            assert_eq!(r.app.next().await["state"], "ready");
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), usize::from(acknowledge));
            assert_eq!(r.count("driver/observe") > 0, acknowledge);
            let log = r.log.lock().unwrap();
            let targets: Vec<_> = log.iter().filter(|(m, _)| m == "driver/target").map(|(_, p)| p).collect();
            assert_eq!(targets.len(), 2);
            assert!(targets[0].get("preserve_window").is_none());
            assert_eq!(targets[1]["preserve_window"], true);
        }
    }

    /// An explicit invocation carries the Option+Space hint on each new goal.
    #[tokio::test]
    async fn every_goal_retargets_the_app_the_person_was_in() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        r.app.send("goal", json!({"text":"press the blue adapter","source":"typed","app_pid":412,"app_bundle":"com.apple.systempreferences","app_window":77})).await;
        assert_eq!(r.app.next().await["state"], "ready");
        let _ = r.app.until(is_confirm).await;
        r.app.send("goal", json!({"text":"press the blue adapter","source":"typed","app_pid":9,"app_bundle":"com.apple.Safari"})).await;
        let _ = r.app.until(|v| v["state"] == "ready").await;
        for _ in 0..100 {
            if r.count("driver/target") >= 3 { break; }
            sleep(Duration::from_millis(20)).await;
        }
        let log = r.log.lock().unwrap();
        let targets: Vec<_> = log.iter().filter(|(m, _)| m == "driver/target").map(|(_, p)| p.clone()).collect();
        // [0] is the hint-less bind at consent; then one bind per goal.
        assert_eq!(targets.len(), 3, "{targets:?}");
        assert!(targets[0].get("pid").is_none());
        assert_eq!((targets[1]["pid"].clone(), targets[1]["bundle_id"].clone(), targets[1]["window"].clone()),
            (json!(412), json!("com.apple.systempreferences"), json!(77)));
        assert_eq!((targets[2]["pid"].clone(), targets[2]["bundle_id"].clone()), (json!(9), json!("com.apple.Safari")));
        assert!(targets[2].get("window").is_none());
    }

    #[tokio::test]
    async fn browser_navigation_after_target_refusal_uses_no_model_window_or_input() {
        let reply: Arc<Reply> = Arc::new(|m, p| match m {
            "driver/target" => Some(json!({"__error":"target_unavailable"})),
            "driver/navigate" => Some(json!({"action_id":p["action_id"],"accepted":true,"frontmost":true})),
            _ => default_reply(m, p),
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "open brave browser and go to youtube").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Open youtube.com in Brave?");
        assert_eq!(r.count("driver/navigate"), 0);
        let id = confirm["action_id"].clone();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":id,"approved":true}}));
        let done = r.app.goal_over().await;
        assert_eq!(done.last().unwrap()["message"]["spans"][0]["text"], "Sent the address to Brave");
        assert_eq!(r.count("driver/navigate"), 1);
        assert_eq!(r.count("driver/observe") + r.count("driver/act") + r.decider.calls.load(Ordering::SeqCst), 0);
        let log = r.log.lock().unwrap();
        let cue = &log.iter().find(|(m, _)| m == "driver/cue").unwrap().1;
        let dispatch = &log.iter().find(|(m, _)| m == "driver/navigate").unwrap().1;
        assert_eq!(cue["navigation"]["url"], "https://youtube.com/");
        assert_eq!(cue["navigation"]["browser"], "Brave");
        assert_eq!(dispatch["action_id"], id);
        for key in ["planning_generation", "intent_revision"] {
            assert_eq!(cue["navigation"][key], dispatch[key]);
        }
        assert!(log.iter().all(|(m,p)| m != "driver/fence" || p["open"] != true));
        let core = r.core.lock().unwrap();
        assert!(core.navigation.is_none() && core.goal.is_none() && !core.acting);
        assert_eq!(core.effects, 1);
    }

    #[tokio::test]
    async fn browser_navigation_autopilot_does_not_open_input_or_ask() {
        let reply: Arc<Reply> = Arc::new(|m, p| match m {
            "driver/target" => Some(json!({"__error":"target_unavailable"})),
            "driver/cue" if p["autopilot"] == true => Some(json!({"pending":false,"prepared":true})),
            "driver/navigate" => Some(json!({"action_id":p["action_id"],"accepted":true,"frontmost":true})),
            _ => default_reply(m, p),
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open brave browser and go to youtube").await;
        let done = r.app.goal_over().await;
        assert!(!done.iter().any(is_confirm));
        assert_eq!(r.count("driver/navigate"), 1);
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
        assert!(r.log.lock().unwrap().iter().all(|(m,p)| m != "driver/fence" || p["open"] != true));
    }

    fn launch_reply(resolve: serde_json::Value, launched: &'static str) -> Arc<Reply> {
        let launched_yet = Arc::new(std::sync::atomic::AtomicBool::new(false));
        Arc::new(move |m, p| match m {
            "driver/target" => Some(if !launched_yet.load(Ordering::SeqCst) {
                json!({"app":"Calculator","window_title":"Calculator","bound":true,"bundle_id":"com.apple.calculator","pid":10,
                    "preserved":p["preserve_window"]==true})
            } else {
                json!({"app":"TextEdit","window_title":"Untitled","bound":true,"bundle_id":launched,"pid":11,
                    "preserved":p["preserve_window"]==true})
            }),
            "driver/resolve_app" => Some(resolve.clone()),
            "driver/cue" if p["autopilot"] == true => Some(json!({"pending":false,"prepared":true})),
            "driver/navigate" => {
                launched_yet.store(true, Ordering::SeqCst);
                Some(json!({"action_id":p["action_id"],"accepted":true,"frontmost":true}))
            }
            "driver/page" => Some(json!({"host":"www.youtube.com","loaded":true})),
            _ => default_reply(m, p),
        })
    }

    /// `launch_reply` for Brave, with the bound window's page answered by `page` (called with each poll's number).
    fn brave_with_page(page: impl Fn(usize) -> serde_json::Value + Send + Sync + 'static) -> Arc<Reply> {
        let base = launch_reply(json!({"app":"Brave Browser","bundle_id":"com.brave.Browser"}), "com.brave.Browser");
        let polls = std::sync::atomic::AtomicUsize::new(0);
        Arc::new(move |m, p| match m {
            "driver/page" => Some(page(polls.fetch_add(1, Ordering::SeqCst))),
            _ => base(m, p),
        })
    }

    fn last_text(done: &[serde_json::Value]) -> String {
        done.last().unwrap()["message"]["spans"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn open_app_asks_once_then_works_in_it() {
        let reply = launch_reply(json!({"app":"TextEdit","bundle_id":"com.apple.TextEdit"}), "com.apple.TextEdit");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "open TextEdit and click the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Open TextEdit?");
        assert_eq!(r.count("driver/navigate"), 0);
        let id = confirm["action_id"].clone();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":id,"approved":true}}));
        // The rest of the goal now runs in TextEdit: the planner is asked and proposes a click.
        let _ = r.app.until(is_confirm).await;
        assert_eq!(r.count("driver/navigate"), 1);
        assert!(r.count("driver/target") >= 2);
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 1);
        let log = r.log.lock().unwrap();
        let cue = &log.iter().find(|(m, p)| m == "driver/cue" && !p["navigation"].is_null()).unwrap().1;
        assert_eq!(cue["navigation"]["app_bundle"], "com.apple.TextEdit");
        assert!(cue["navigation"]["url"].is_null());
        let resolve = &log.iter().find(|(m, _)| m == "driver/resolve_app").unwrap().1;
        assert_eq!(resolve["name"], "textedit");
    }

    #[tokio::test]
    async fn navigate_with_a_rest_clause_rebinds_then_works_in_the_page() {
        let reply = launch_reply(json!({"app":"Brave Browser","bundle_id":"com.brave.Browser"}), "com.brave.Browser");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open brave and go to youtube and search for jazz").await;
        let _ = r.app.goal_over().await;
        assert_eq!(r.count("driver/navigate"), 1);
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 1);
    }

    /// Review of d4c0365a: the rest of the goal waited a fixed 1.5 s, then worked in whatever the tab showed.
    /// Now it starts only once the bound window shows the site it opened, finished loading.
    #[tokio::test]
    async fn navigate_with_a_rest_clause_waits_for_the_page_it_opened() {
        let reply = brave_with_page(|poll| match poll {
            0 => json!({"host":null,"loaded":null}),
            1 => json!({"host":"www.youtube.com","loaded":false}),
            _ => json!({"host":"www.youtube.com","loaded":true}),
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open brave and go to youtube and search for jazz").await;
        let _ = r.app.goal_over().await;
        assert_eq!(r.count("driver/page"), 3);
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 1);
        let methods = r.methods();
        let ready = methods.iter().rposition(|m| m == "driver/page").unwrap();
        let first_look = methods.iter().position(|m| m == "driver/observe").unwrap();
        assert!(first_look > ready, "nothing looked at the page before it was ready: {methods:?}");
    }

    #[tokio::test]
    async fn navigate_with_a_rest_clause_stops_when_the_page_never_shows() {
        // Another site (a search page, or YouTube Studio, instead of YouTube), a page that never finishes, or no
        // page at all.
        for page in [json!({"host":"search.brave.com","loaded":true}), json!({"host":"studio.youtube.com","loaded":true}),
            json!({"host":"www.youtube.com","loaded":false}), json!({})] {
            let reply = brave_with_page(move |_| page.clone());
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "open brave and go to youtube and search for jazz").await;
            let done = r.app.goal_over().await;
            assert_eq!(last_text(&done), "Opened youtube.com in Brave, but the page didn't finish loading");
            assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
            assert_eq!(r.count("driver/observe") + r.count("driver/act"), 0);
            assert!(r.count("driver/page") >= 2, "it asked more than once before giving up");
        }
    }

    #[tokio::test]
    async fn navigate_with_a_rest_clause_stops_when_another_window_is_in_front() {
        let reply = launch_reply(json!({"app":"Brave Browser","bundle_id":"com.brave.Browser"}), "com.apple.Notes");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "go to youtube on brave and search for jazz").await;
        let done = r.app.goal_over().await;
        assert_eq!(last_text(&done), "Opened youtube.com in Brave, but I couldn't work in its window");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(r.count("driver/act"), 0);
    }

    #[tokio::test]
    async fn navigate_without_a_rest_clause_is_unchanged() {
        let reply = launch_reply(json!({"app":"Brave Browser","bundle_id":"com.brave.Browser"}), "com.brave.Browser");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open brave and go to youtube").await;
        let done = r.app.goal_over().await;
        assert_eq!(last_text(&done), "Sent the address to Brave");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn open_app_autopilot_without_rest_just_opens_it() {
        let reply = launch_reply(json!({"app":"Brave Browser","bundle_id":"com.brave.Browser"}), "com.brave.Browser");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open brave browser").await;
        let done = r.app.goal_over().await;
        assert!(!done.iter().any(is_confirm));
        assert_eq!(last_text(&done), "Opened Brave Browser");
        assert_eq!(r.count("driver/navigate"), 1);
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
        assert!(r.log.lock().unwrap().iter().all(|(m,p)| m != "driver/fence" || p["open"] != true));
        assert_eq!(r.core.lock().unwrap().effects, 1);
    }

    #[tokio::test]
    async fn open_app_stops_when_a_different_window_comes_forward() {
        let reply = launch_reply(json!({"app":"TextEdit","bundle_id":"com.apple.TextEdit"}), "com.apple.Notes");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open TextEdit and type hello").await;
        let done = r.app.goal_over().await;
        assert_eq!(last_text(&done), "Opened TextEdit, but I couldn't work in its window");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(r.count("driver/act"), 0);
    }

    /// Independent review, 2026-12-22: Escape while the app was still opening was seen by nobody, and the rest went ahead.
    #[tokio::test]
    async fn escape_while_an_app_opens_stops_what_comes_after() {
        for escapes in [false, true] {
            let inner = launch_reply(json!({"app":"TextEdit","bundle_id":"com.apple.TextEdit"}), "com.apple.TextEdit");
            let pressed: Arc<StdMutex<Option<std::time::Instant>>> = Default::default();
            let reply: Arc<Reply> = Arc::new(move |m, p| {
                if m == "driver/navigate" && escapes { *pressed.lock().unwrap() = Some(std::time::Instant::now()) }
                match *pressed.lock().unwrap() {
                    Some(at) if m == "driver/idle" => Some(json!({"idle_ms":0,"front":true,"escaped":false,"escape_ms":at.elapsed().as_millis() as u64})),
                    _ => inner(m, p),
                }
            });
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "open TextEdit and click the blue adapter").await;
            let done = r.app.goal_over().await;
            assert_eq!((r.count("driver/navigate"), r.count("driver/act")), (1, usize::from(!escapes)), "{done:?}");
            if escapes { assert_eq!(last_text(&done), "Stopped, because you pressed Escape") }
        }
    }

    #[tokio::test]
    async fn open_refused_app_never_launches() {
        let reply = launch_reply(json!({"__error":"target_refused"}), "com.apple.keychainaccess");
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "open keychain access").await;
        let done = r.app.goal_over().await;
        assert_eq!(last_text(&done), "I can't work in that app");
        assert_eq!(r.count("driver/navigate") + r.count("driver/cue"), 0);
    }

    #[tokio::test]
    async fn open_ambiguous_or_unexpected_refusal_stops_without_acting() {
        for (code, text) in [
            ("app_ambiguous", "More than one app has that name. Say its full name"),
            ("not_allowed", "I couldn't look up that app"),
        ] {
            let reply = launch_reply(json!({"__error":code}), "com.apple.TextEdit");
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "open textedit and type hello").await;
            let done = r.app.goal_over().await;
            assert_eq!(last_text(&done), text);
            assert_eq!(r.decider.calls.load(Ordering::SeqCst), 0);
            assert_eq!(r.count("driver/navigate") + r.count("driver/act"), 0);
        }
    }

    #[tokio::test]
    async fn open_unknown_name_is_an_ordinary_goal() {
        let fallback = launch_reply(json!({"__error":"app_not_found"}), "com.apple.calculator");
        let reply: Arc<Reply> = Arc::new(move |m,p| {
            let mut v = fallback(m,p)?;
            if m=="driver/observe" { v["elements"][0]["role"] = json!("AXLink"); }
            Some(v)
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "open the blue adapter").await;
        let _ = r.app.until(is_confirm).await;
        assert_eq!(r.count("driver/navigate"), 0);
        assert!(r.decider.calls.load(Ordering::SeqCst) >= 1);
    }

    #[tokio::test]
    async fn browser_navigation_warns_without_verified_focus_and_never_retries() {
        for (frontmost, warning) in [
            (Some(false), "Opened in Brave, but it's behind other windows"),
            (None, "I couldn't verify that Brave came forward"),
        ] {
            let reply: Arc<Reply> = Arc::new(move |m, p| match m {
                "driver/navigate" => {
                    let mut v = json!({"action_id":p["action_id"],"accepted":true});
                    if let Some(front) = frontmost { v["frontmost"] = json!(front); }
                    Some(v)
                }
                _ => default_reply(m, p),
            });
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
            goal(&mut r.app, "open brave and go to youtube").await;
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                "session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
            let done = r.app.goal_over().await;
            assert_eq!(done.last().unwrap()["message"]["spans"][0]["text"], warning);
            assert_eq!(r.count("driver/navigate"), 1);
            assert_eq!(r.count("driver/act"), 0);
        }
    }

    #[tokio::test]
    async fn browser_navigation_is_blocked_on_decline_or_revocation() {
        for revoked in [false, true] {
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
            goal(&mut r.app, "open Youtube in Brave").await;
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            if revoked { r.supervised.store(false, Ordering::SeqCst); }
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                "session":r.app.session,"action_id":confirm["action_id"],"approved":revoked}}));
            r.app.goal_over().await;
            assert_eq!(r.count("driver/navigate"), 0);
        }
    }

    #[tokio::test]
    async fn browser_navigation_requires_valid_address_access_and_budget() {
        for (site, allowed, exhausted) in [("file:///etc", true, false), ("youtube", false, false), ("youtube", true, true)] {
            let mut r = rig(decider(click_then_finish, false), Level::Supervised, allowed, default(), |_| {}).await;
            if exhausted { r.core.lock().unwrap().effects = u32::MAX; }
            goal(&mut r.app, &format!("Open Brave and visit {site}")).await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/cue") + r.count("driver/navigate") + r.decider.calls.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn supervised_click_needs_the_helpers_approval_then_one_act_then_finishes() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Click “Blue adapter”?");
        assert_eq!(confirm["message"]["cue"], "⌘↵ · Esc");
        // Nothing may have been acted before the helper reports approval.
        assert_eq!(r.count("driver/act"), 0);
        assert_eq!(r.count("driver/observe"), 1);
        let action = confirm["action_id"].clone();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":action,"approved":true}}));
        let cleared = r.app.event("confirm_cleared").await;
        assert_eq!(cleared["outcome"], "approved");
        let done = r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        assert!(done.iter().any(|v| v["phase"] == "acting"));
        let methods = r.methods();
        let log = r.log.lock().unwrap();
        let open = log.iter().position(|(m, p)| m == "driver/fence" && p["open"] == true).unwrap();
        let pos = |m: &str| methods.iter().position(|x| x == m).unwrap();
        assert!(pos("driver/cue") < open && open < pos("driver/act"));
        let act = log.iter().find(|(m, _)| m == "driver/act").unwrap().1.clone();
        assert_eq!(act["binding"]["owner"]["kind"], "driver_session");
        assert_eq!(act["binding"]["owner"]["session"], r.app.session);
        assert_eq!(act["binding"]["action_id"], action);
        // The fence that opened for this act names the same generation and intent as the binding.
        let fence = &log[open].1;
        assert_eq!(fence["planning_generation"], act["binding"]["planning_generation"]);
        assert_eq!(fence["intent_revision"], act["binding"]["intent_revision"]);
        assert_eq!(act["proposal"], json!({"verb":"click","view":act["binding"]["view"],"ref":"e1"}));
        drop(log);
        assert_eq!(r.core.lock().unwrap().effects, 1);
        // `ready` arrived just before "All done", so the app keeps the sentence.
        assert_eq!(done.iter().rev().nth(1).map(|v| v["phase"].clone()), Some(json!("ready")), "{done:?}");
    }

    #[tokio::test]
    async fn onset_closes_the_fence_first_and_a_late_confirmation_is_ignored() {
        check_pending_interrupt("onset", json!({"epoch":1,"utterance":1}), "ready", "listening").await;
    }

    #[tokio::test]
    async fn pause_closes_the_fence_first_and_a_late_confirmation_is_ignored() {
        check_pending_interrupt("pause", json!({}), "paused", "paused").await;
    }

    async fn check_pending_interrupt(op: &str, params: serde_json::Value, state: &str, phase: &str) {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        let before = r.methods().len();
        r.app.send(op, params).await;
        let seen = r.app.until(|v| v["phase"] == phase).await;
        assert_eq!(seen[0]["state"], state);
        assert!(seen.iter().any(|v| v["event"] == "confirm_cleared" && v["outcome"] == "invalidated"));
        // The very next thing the helper heard was the closing fence, then cue off.
        sleep(Duration::from_millis(100)).await;
        let log = r.log.lock().unwrap().clone();
        assert_eq!(log[before].0, "driver/fence");
        assert_eq!(log[before].1["open"], false);
        assert!(log.iter().skip(before).any(|(m, p)| m == "driver/cue" && p["pending"] == false));
        drop(log);
        // A confirmation that arrives after the interruption must not dispatch anything.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        sleep(Duration::from_millis(200)).await;
        let methods = r.methods();
        assert!(!methods.iter().any(|m| m == "driver/act"));
        assert!(!r.log.lock().unwrap().iter().any(|(m, p)| m == "driver/fence" && p["open"] == true));
        assert!(r.app.quiet().await.iter().all(|v| v["event"] != "confirm_cleared"));
    }

    #[tokio::test]
    async fn a_speech_goal_never_approves_and_replaces_the_pending_cue() {
        let mut r = rig(decider(|n, r| { let v = view_of(r); Ok(if n == 0 { click(v, "e1") } else { finish(v) }) }, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(is_confirm).await;
        r.app.send("goal", json!({"text":"yes approve it, go ahead","source":"speech","epoch":1,"utterance":3})).await;
        let seen = r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        assert!(seen.iter().any(|v| v["event"] == "confirm_cleared" && v["outcome"] == "invalidated"));
        assert_eq!(r.count("driver/act"), 0);
        assert!(!r.log.lock().unwrap().iter().any(|(m, p)| m == "driver/fence" && p["open"] == true));
        assert_eq!(r.core.lock().unwrap().effects, 0);
    }

    #[tokio::test]
    async fn a_receipt_for_another_action_stops_the_loop() {
        let reply: Arc<Reply> = Arc::new(|m, p| {
            if m == "driver/act" {
                return Some(json!({"action_id":"00000000000000000000000000000000","view":p["binding"]["view"],
                    "status":"verified","effects":1,"detail":"selection_changed","next_view":null}));
            }
            default_reply(m, p)
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.goal_over().await;
        sleep(Duration::from_millis(200)).await;
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(r.count("driver/observe"), 1, "no next observation after a foreign receipt");
        assert_eq!(r.core.lock().unwrap().effects, 0);
    }

    #[tokio::test]
    async fn declining_with_escape_acts_on_nothing() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":false}}));
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["event"] == "confirm_cleared" && v["outcome"] == "declined"));
        assert_eq!(r.count("driver/act"), 0);
    }

    #[tokio::test]
    async fn stop_during_inference_cancels_the_model_and_ends_the_helper() {
        let d = decider(|_, _| unreachable!(), true);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(|v| v["phase"] == "thinking").await;
        timeout(Duration::from_secs(2), async { while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await } }).await.unwrap();
        let seq = r.app.send("stop", json!({})).await;
        let ended = r.app.next().await;
        assert_eq!((ended["state"].clone(), ended["seq"].clone()), (json!("ended"), json!(seq)));
        let methods = r.methods();
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
        assert!(methods.iter().any(|m| m == "driver/stop"));
        assert!(!methods.iter().any(|m| m == "driver/act"));
    }

    fn panel_helper(mode: &'static str) -> Arc<Reply> {
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
        Arc::new(move |m,p| {
            if m == "driver/observe" && p["native_action"] == "tab" {
                return Some(json!({"native_kind":"tab","view":p["view"],"native_ref":"e3"}));
            }
            if m == "driver/fence" {
                if matches!(mode,"slow_open"|"moved") && p["open"] == true { return None; }
                if let Some(gen) = p["planning_generation"].as_u64() {
                    generation.store(gen,Ordering::SeqCst);
                } else {
                    return Some(json!({"open":mode=="open",
                        "planning_generation":generation.load(Ordering::SeqCst)+u64::from(mode=="wrong_generation")}));
                }
            }
            let mut reply = default_reply(m,p)?;
            if m == "driver/target" { reply["bundle_id"] = json!("com.brave.Browser"); }
            if m == "driver/act" { reply["detail"] = json!("changed"); }
            Some(reply)
        })
    }

    #[tokio::test]
    async fn approved_native_action_waits_for_its_own_panel_and_closed_helper_fence() {
        for mode in ["matched","slow_open","moved","old","wrong_frame","late","wrong_generation","open","interrupted"] {
            let helper = panel_helper(mode);
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(false,Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            let expanded = json!([[25,0,400,66]]);
            r.app.send("island_rects",json!({"rects":bar})).await;
            assert_eq!(r.app.next().await["state"],"ready");
            goal(&mut r.app,"Switch to the tab titled “Práctica | News”.").await;
            let cue = r.app.until(is_confirm).await.pop().unwrap();
            r.app.send("island_rects",json!({"rects":expanded})).await;
            r.app.until(|v|v["state"]=="ready").await;
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                "session":r.app.session,"action_id":cue["action_id"],"approved":true}}));
            let request = r.app.event("progress").await;
            assert_eq!(request["panel_id"],cue["action_id"]);
            assert_eq!(r.count("driver/act"),0);
            assert!(!r.log.lock().unwrap().iter().any(|(m,p)|m=="driver/fence" && p["open"]==true));
            if mode == "interrupted" {
                r.app.send("pause",json!({})).await;
                r.app.until(|v|v["phase"]=="paused").await;
                assert_eq!(r.count("driver/act"),0);
                continue;
            }
            r.app.send("island_rects",json!({"rects":bar})).await;
            r.app.until(|v|v["state"]=="ready").await;
            if mode != "late" {
                let id = if mode == "old" { json!("f".repeat(32)) } else { request["panel_id"].clone() };
                let now = if mode == "wrong_frame" { expanded.clone() } else { bar.clone() };
                r.app.send("island_rects",json!({"rects":now,"panel_id":id})).await;
            }
            if matches!(mode,"slow_open"|"moved") {
                let open = timeout(Duration::from_secs(2),async {
                    loop {
                        let request = r.raw.lock().unwrap().iter()
                            .find(|v| v["method"] == "driver/fence" && v["params"]["open"] == true).cloned();
                        if let Some(request) = request { break request; }
                        sleep(Duration::from_millis(2)).await;
                    }
                }).await.unwrap();
                if mode == "slow_open" {
                    sleep(Duration::from_millis(1050)).await;
                } else {
                    for change in [&expanded,&bar] {
                        let seq = r.app.send("island_rects",json!({"rects":change})).await;
                        r.app.until(|v|v["seq"]==seq).await;
                    }
                }
                r.helper_says(json!({"jsonrpc":"2.0","id":open["id"],
                    "result":default_reply("driver/fence",&open["params"]).unwrap()}));
            }
            let done = r.app.goal_over().await;
            assert_eq!(r.core.lock().unwrap().rects,vec![[25,0,400,28]]);
            assert_eq!(last_text(&done).contains("Switched"),mode=="matched","{mode}");
            assert_eq!(r.count("driver/act"),usize::from(mode=="matched"),"{mode}");
            if !matches!(mode,"matched"|"slow_open"|"moved") {
                assert!(!r.log.lock().unwrap().iter().any(|(m,p)|m=="driver/fence" && p["open"]==true));
            }
            r.app.send("island_rects",json!({"rects":expanded,"panel_id":request["panel_id"]})).await;
            r.app.until(|v|v["state"]=="ready").await;
            assert_eq!(r.core.lock().unwrap().rects,vec![[25,0,400,28]]);
            assert_eq!(r.count("driver/act"),usize::from(mode=="matched"));
        }
    }

    #[tokio::test]
    async fn local_document_is_never_submitted_as_a_hostname() {
        for request in ["Open Summit.txt in Safari.", "Open Paper.TEXT in Google Chrome.",
            "Open Example.txt in Brave and refresh.", "Open Brave and go to Notes.txt"] {
            let d = decider(click_then_finish, false);
            let reply: Arc<Reply> = Arc::new(|m,p| match m {
                "driver/navigate" => Some(json!({"action_id":p["action_id"],"accepted":true,"frontmost":true})),
                _ => default_reply(m,p),
            });
            let mut r = rig(d.clone(),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            let _ = r.app.goal_over().await;
            assert_eq!(r.count("driver/navigate") + r.count("driver/act") + r.count("driver/cue")
                + d.calls.load(Ordering::SeqCst),0,"{request}");
        }
        for address in ["https://example.txt", "example.org/notes.txt", "https://example.org/guide.text"] {
            assert!(super::super::navigation::address(address).is_some(),"{address}");
        }
    }

    #[tokio::test]
    async fn folder_and_peer_conditions_are_checked_twice_before_the_exact_finder_action() {
        for (request, action, name, source, folder) in [
            ("In the test folder, create a folder called April.", "create_folder","April","folder",Some("test")),
            ("Inside the Maps folder, create a folder named “Spring Plan-3”.", "create_folder","Spring Plan-3","folder",Some("Maps")),
            ("Inside the test folder, open the folder named Receipts.", "open_folder","Receipts","folder",Some("test")),
            ("In the MAPS folder, select “Field Trip.pdf”.", "select","Field Trip.pdf","folder",Some("MAPS")),
            ("With similar filenames visible, select Report Final.pdf.", "select","Report Final.pdf","similar_files",None),
            ("With similar file names visible, select “Ice Cap.png”.", "select","Ice Cap.png","similar_files",None),
        ] {
            for mode in ["ok","unsupported","old","changed","path","unknown","decline"] {
                let d = decider(|_,r| Ok(press_key(view_of(r),"return")),false);
                let helper: Arc<Reply> = Arc::new(move |m,p| {
                    if m=="driver/observe" && p["native_action"]=="item" {
                        let mut info = json!({"native_kind":"item","view":p["view"],"native_ref":"e4"});
                        if mode!="old" { info["confirmed_source"] = json!(source); }
                        if mode=="path" { info["path"] = json!(true); }
                        if mode=="changed" && p["view"]==2 { info["confirmed_source"] = json!("other"); }
                        return Some(info);
                    }
                    let mut reply = default_reply(m,p)?;
                    if m=="driver/target" && mode!="unsupported" { reply["bundle_id"] = json!("com.apple.finder"); }
                    if m=="driver/act" {
                        reply["detail"] = json!("changed");
                        if mode=="unknown" { reply["status"] = json!("uncertain"); }
                    }
                    Some(reply)
                });
                let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
                r.autopilot.store(mode!="decline",Ordering::SeqCst);
                goal(&mut r.app,request).await;
                if mode=="decline" {
                    let cue = r.app.until(|v|is_confirm(v)||v["phase"]=="ready").await.pop().unwrap();
                    assert!(is_confirm(&cue));
                    let text = cue["message"]["spans"][0]["text"].as_str().unwrap();
                    assert!(text.contains(name) && text.contains(folder.unwrap_or("similar")), "{text}");
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                        "session":r.app.session,"action_id":cue["action_id"],"approved":false}}));
                }
                let done = r.app.goal_over().await;
                let success = match action {
                    "select" => "Selected the requested item",
                    "create_folder" => "Created the requested folder",
                    _ => "Opened the requested folder",
                };
                assert_eq!(last_text(&done).contains(success),mode=="ok","{request} {mode}: {}",last_text(&done));
                r.app.send("continue",json!({})).await;
                r.app.until(|v|v["phase"]=="ready").await;
                assert_eq!(r.count("driver/act"),usize::from(matches!(mode,"ok"|"unknown")),"{mode}");
                assert_eq!(r.count("driver/observe"),match mode { "unsupported"=>0, "old"|"path"=>1, _=>2 },"{mode}");
                assert_eq!(r.count("driver/navigate")+r.count("driver/resolve_app")+d.calls.load(Ordering::SeqCst),0);
                let mut op = json!({"action":action,"name":name,"source":source});
                if let Some(parent) = folder { op["parent"] = json!(parent); }
                for (m,p) in r.log.lock().unwrap().iter() {
                    if m=="driver/observe" { assert_eq!(p["item"],op); assert_eq!(p["detail"],"ax"); }
                    if m=="driver/act" { assert_eq!(p["proposal"],json!({"verb":"item","view":2,"operation":op})); }
                }
            }
        }
    }

    #[tokio::test]
    async fn a_browser_or_finder_follow_up_never_opens_a_namesake_instead() {
        for request in ["Open Safari and search for jazz", "Open Google Chrome and click “Badge required”",
            "Open Finder and select notes.txt"] {
            let reply = launch_reply(json!({"app":"Safari","bundle_id":"com.brave.Browser"}), "com.brave.Browser");
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/resolve_app"),1,"{request}");
            for op in ["driver/navigate","driver/cue","driver/observe","driver/act"] {
                assert_eq!(r.count(op),0,"{request} {op}");
            }
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0);
        }
    }

    #[tokio::test]
    async fn handoff_requires_an_independent_action_even_when_the_app_can_be_opened() {
        for request in [
            "Go to example.org in Safari and search for jazz on youtube.com",
            "Go to example.org in Safari and search for “jazz” on news.example.org",
            "Open Safari and search for jazz on youtube.com",
            "Open Safari and click the blue adapter a green badge required",
            "Open Safari and click Save required",
            "Open Safari and click upon approval",
            "Open Safari and click on approval needed",
            "Open Safari and click badge visible",
            "Go to example.org in Safari and click upon approval",
            "Open Safari and click the Badge required",
            "Open Safari and click on the Badge required button",
            "Go to example.org in Safari and click Badge required!",
            "Open Safari and click the badge—required",
            "Open Safari and type hello unless authorized",
            "Open Safari and click Never Continue",
            "Open Safari and search for jazz approval required",
            "Open Safari and type the badge required in the Note box",
            "Open TextEdit and click don’t continue",
            "Open Safari and click Badge required",
            "Open Safari and click “Save required”",
            "Open Safari and select report.txt",
            "Open Safari and open the file “Plan.txt” in TextEdit",
            "Go to example.org in Safari and select report.txt",
            "Open TextEdit and switch to the tab titled “Notes”",
            "Open TextEdit and open a new tab",
            "Open Safari, the Blue folder must be visible",
            "Go to example.org in Safari, a green icon must be visible",
            "Open Safari, a green badge required",
            "Open Safari and click the blue adapter if the green icon appears",
            "Go to example.org in Safari and click the blue adapter, with a warning visible",
            "Open Safari and type hello, a green icon must be visible",
            "Open Safari and search for jazz when a green icon appears",
            "Open Safari, type “Hello” only if permitted",
            "Open Safari, the button reads “click”",
            "Open Safari and “click the green icon”",
            "Open Safari, type this into",
            "Open Safari, click “Go” and wait for me",
        ] {
            let reply = launch_reply(json!({"app":"Safari","bundle_id":"com.apple.Safari"}), "com.apple.Safari");
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            for op in ["driver/navigate","driver/resolve_app","driver/cue","driver/observe","driver/act"] {
                assert_eq!(r.count(op),0,"{request} {op}");
            }
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0,"{request}");
        }
    }

    #[tokio::test]
    async fn an_unverified_folder_condition_cannot_become_a_launch_search_or_selection() {
        for request in [
            "In the Home folder, create a folder called “../Inbox”.",
            "In the Maps folder, create a folder named Tmp.app.",
            "In the Maps folder, create a folder called .Draft.",
            "In the Maps folder, create a folder called Blue and open it.",
            "In the Maps folder, create a folder called Work if possible.",
            "In the Maps folder, create a folder called Work over the existing one.",
            "In the Maps folder, create a folder called Work in Apps.",
            "With similar filenames visible, create a folder called Mine.",
            "Inside a folder, open the folder named Maps.",
            "Inside the ../Sales folder, open the folder named Maps.",
            "Inside the sales folder, open the folder named Maps then open Mail.",
            "Open the folder named Maps inside the sales folder.",
            "Select Maps.pdf with similar files visible",
            "With similar filenames visible, select Maps.pdf and press Return.",
            "With similar filenames visible, select all.",
            "With similar filenames visible, open “Notes.txt” with TextEdit.",
            "In the Projects folder, select Report.pdf if it is new.",
            "Inside the test folder, open example.org in Brave.",
            "Open Brave, if similar filenames are visible.",
            "Open Safari, with the Blue folder visible",
            "Open Safari, with similar-looking filenames visible",
            "Open Brave, with similarly named files visible.",
            "Open Brave, with a red warning present.",
            "Go to example.org in Safari, with similarly named files visible.",
            "Launch Mail, under a restriction.",
            "Open Safari, if a green icon appears.",
            "Open Brave, only when the desktop is blank.",
            "Open Brave, as long as the Blue folder is visible",
            "Open Chrome, when these files are similar",
            "Select the file if similar names are present",
            "Select Report.pdf if the folder is named Maps.",
        ] {
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,Arc::new(default_reply),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            for op in ["driver/act","driver/observe","driver/navigate","driver/resolve_app","driver/cue"] {
                assert_eq!(r.count(op),0,"{request} {op}");
            }
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0,"{request}");
        }
    }

    #[tokio::test]
    async fn local_list_item_needs_two_matching_reads_and_one_verified_effect() {
        for (request, action, name) in [
            ("Select Field Trip.pdf.", "select", "Field Trip.pdf"),
            ("Open the folder named Running Pause.", "open_folder", "Running Pause"),
            ("Select the file named Pause Video.txt.", "select", "Pause Video.txt"),
            ("Open the folder named Maps.", "open_folder", "Maps"),
            ("Open the folder named “Notes.txt”.", "open_folder", "Notes.txt"),
            ("Open Summit.txt in TextEdit.", "open_document", "Summit.txt"),
            ("From Finder, open “My Trail.txt” with TextEdit.", "open_document", "My Trail.txt"),
        ] {
            for mode in ["ok", "missing", "wrong_ref", "extra", "unsupported", "uncertain", "refused", "bare"] {
                let d = decider(|_,r| Ok(finish(view_of(r))), false);
                let helper: Arc<Reply> = Arc::new(move |m,p| {
                    if m == "driver/observe" && p["native_action"] == "item" {
                        if mode == "missing" { return Some(json!({})); }
                        let mut v = json!({"native_kind":"item", "view":p["view"], "native_ref":"e4"});
                        if p["view"]==2 && mode=="wrong_ref" { v["native_ref"] = json!("e5"); }
                        if mode=="extra" { v["path"] = json!(true); }
                        return Some(v);
                    }
                    let mut reply = default_reply(m,p)?;
                    if m=="driver/target" && mode!="unsupported" { reply["bundle_id"] = json!("com.apple.finder"); }
                    if m=="driver/act" && mode!="bare" {
                        reply["detail"] = json!("changed");
                        if mode=="uncertain" { reply["status"] = json!("uncertain"); }
                    }
                    Some(reply)
                });
                let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
                r.autopilot.store(mode!="refused",Ordering::SeqCst);
                goal(&mut r.app,request).await;
                if mode=="refused" {
                    let cue = r.app.until(|v| is_confirm(v) || v["phase"]=="ready").await.pop().unwrap();
                    assert!(is_confirm(&cue));
                    assert!(cue["message"]["spans"][0]["text"].as_str().unwrap().contains(name));
                    if action=="open_document" {
                        assert!(cue["message"]["spans"][0]["text"].as_str().unwrap().contains("TextEdit"));
                    }
                    if action=="open_folder" {
                        assert!(!cue["message"]["spans"][0]["text"].as_str().unwrap().contains("in this window"));
                    }
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                        "session":r.app.session,"action_id":cue["action_id"],"approved":false}}));
                }
                let done = r.app.goal_over().await;
                assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
                let success = match action {
                    "select" => "Selected the requested item",
                    "open_document" => "Opened the requested document",
                    _ => "Opened the requested folder",
                };
                assert_eq!(last_text(&done).contains(success),mode=="ok","{mode}: {}",last_text(&done));
                r.app.send("continue",json!({})).await;
                r.app.until(|v|v["phase"]=="ready").await;
                assert_eq!(r.count("driver/act"),usize::from(matches!(mode,"ok"|"uncertain"|"bare")),"{mode}");
                assert_eq!(r.count("driver/observe"),match mode {
                    "unsupported"=>0, "missing"|"extra"=>1, _=>2
                },"{mode}");
                assert_eq!(r.count("driver/navigate"),0);
                let mut operation = json!({"action":action,"name":name});
                if action=="open_document" { operation["application"]=json!("TextEdit"); }
                for (method,p) in r.log.lock().unwrap().iter() {
                    if method=="driver/observe" {
                        assert_eq!(p["detail"],"ax");
                        assert_eq!(p["item"],operation);
                        if p["view"]==2 { assert_eq!(p["native_from"],1); }
                    } else if method=="driver/act" {
                        assert_eq!(p["proposal"],json!({"verb":"item","view":2,"operation":operation}));
                        assert_eq!(p.as_object().unwrap().len(),3);
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn page_condition_is_never_an_unquoted_query_or_launch_hint() {
        for text in [
            "Search for lavender on the results page",
            "Search for lavender on this results page",
            "Search for lavender on that search results page",
            "Search for red flowers from results.",
            "Look up blue on the search results page",
            "Open Brave and search for news with results visible",
            "Search for “news” on the results page and press Enter",
            "From results, open Mail and type “go”",
            "Go to example.org in Brave, if the current tab is blank",
            "Open Brave and go to example.org, unless the tab is empty",
            "Open example.org in Chrome and only if this is a blank tab",
            "Go to example.org in Brave, with the current tab blank",
            "Launch Safari, when a tab is empty",
            "Open example.org in Brave, provided the tab is still blank",
        ] {
            assert!(super::super::session::WebSource::requested(text),"{text}");
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,Arc::new(default_reply),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,text).await;
            r.app.goal_over().await;
            for op in ["driver/act","driver/observe","driver/navigate","driver/resolve_app","driver/cue"] {
                assert_eq!(r.count(op),0,"{text} {op}");
            }
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0,"{text}");
        }
    }

    #[tokio::test]
    async fn a_blank_tab_needs_the_requested_browser_and_two_bound_address_actions() {
        for mode in ["ok","manual","alias","empty","scheme","decline","no_browser","other_browser","missing","changed",
            "phase","extra","swap","failed","unknown","second","bad_submit","lost","compound","path","creds","condition"] {
            let d = decider(|_,r| Ok(press_key(view_of(r),"return")),false);
            let panel = panel_helper("matched");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/fence" { return panel(m,p); }
                if m == "driver/observe" && p["native_action"] == "tab" {
                    let mut read = json!({"native_kind":"tab","view":p["view"],"native_ref":"e3",
                        "confirmed_source":"blank","confirmed_phase":p["tab"]["phase"]});
                    match mode {
                        "missing" => { read.as_object_mut().unwrap().remove("confirmed_source"); }
                        "changed" if p["view"]==2 => read["confirmed_source"]=json!("results"),
                        "phase" => read["confirmed_phase"]=json!("load"),
                        "extra" => read["title"]=json!("ignored"),
                        "swap" if p["view"]==2 => read["native_ref"]=json!("e4"),
                        "second" if p["view"]==4 => read["confirmed_phase"]=json!("stage"),
                        _=>{}
                    }
                    return Some(read);
                }
                let mut reply = default_reply(m,p)?;
                if m == "driver/target" && mode != "no_browser" {
                    reply["bundle_id"]=json!(if mode=="other_browser" {"com.apple.Safari"} else {"com.brave.Browser"});
                }
                if m == "driver/act" {
                    let first = p["binding"]["view"]==2;
                    reply["detail"]=json!(if first {"address_staged"} else {"address_loaded"});
                    if first && mode=="unknown" || !first && mode=="bad_submit" { reply["detail"]=json!("changed"); }
                    if first && mode=="failed" || !first && mode=="lost" { reply["status"]=json!("not_checked"); }
                }
                Some(reply)
            });
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(!matches!(mode,"manual"|"decline"),Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            if matches!(mode,"manual"|"decline") {
                r.app.send("island_rects",json!({"rects":bar})).await;
                assert_eq!(r.app.next().await["state"],"ready");
            }
            goal(&mut r.app,match mode {
                "alias" => "From a blank tab, open YouTube in Brave.",
                "empty" => "In an empty tab, open https://example.org/ in Brave.",
                "scheme" => "On an empty tab, open https://youtube in Brave.",
                "path" => "From a blank tab, open example.org/private in Brave.",
                "creds" => "From a blank tab, open user@example.org in Brave.",
                "condition" => "From a blank tab with a message open, open example.org in Brave.",
                "compound" => "From a blank tab, open example.org in Brave and search for lavender.",
                _ => "From a blank tab, open example.org in Brave.",
            }).await;
            if matches!(mode,"manual"|"decline") {
                let first = approve(&mut r).await;
                let progress = r.app.event("progress").await;
                assert_eq!(progress["panel_id"],first["action_id"]);
                r.app.send("island_rects",json!({"rects":bar,"panel_id":first["action_id"]})).await;
                let second = r.app.until(is_confirm).await.pop().unwrap();
                assert_ne!(first["action_id"],second["action_id"]);
                for cue in [&first,&second] { assert!(cue["message"].to_string().contains("https://example.org/")); }
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":second["action_id"],"approved":mode=="manual"}}));
                if mode=="manual" {
                    let progress = r.app.event("progress").await;
                    assert_eq!(progress["panel_id"],second["action_id"]);
                    r.app.send("island_rects",json!({"rects":bar,"panel_id":second["action_id"]})).await;
                }
            }
            let done = r.app.goal_over().await;
            let success = matches!(mode,"ok"|"manual"|"alias"|"empty");
            let expected = if success || matches!(mode,"lost"|"bad_submit") {2}
                else if matches!(mode,"failed"|"unknown"|"second"|"decline") {1} else {0};
            assert_eq!(r.count("driver/act"),expected,"{mode}: {}",last_text(&done));
            assert_eq!(last_text(&done)=="Opened the requested site in the same tab",success,"{mode}");
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            assert_eq!(r.count("driver/navigate"),0,"{mode}");
            let url = if mode=="alias" {"https://youtube.com/"} else {"https://example.org/"};
            {
                let log = r.log.lock().unwrap();
                for (m,p) in log.iter() {
                    if m=="driver/observe" || m=="driver/act" {
                        let view = if m=="driver/observe" { &p["view"] } else { &p["binding"]["view"] };
                        let op = json!({"browser":"Brave","address":url,"source":"blank",
                            "phase":if view.as_u64().unwrap()<=2 {"stage"} else {"load"}});
                        if m=="driver/observe" {
                            assert_eq!(p["detail"],"ax");
                            assert_eq!(p["tab"],op);
                        } else {
                            assert_eq!(p["proposal"],json!({"verb":"tab","view":view,"operation":op}));
                            assert!(p.get("arm").is_none() && p.get("value").is_none());
                        }
                    }
                }
            }
            r.app.send("continue",json!({})).await;
            r.app.until(|v|v["phase"]=="ready").await;
            assert_eq!(r.count("driver/act"),expected,"{mode} retried");
        }
    }

    #[tokio::test]
    async fn source_page_stays_bound_through_new_tab_approval() {
        for mode in ["ok","variant","legacy","lost","changed","extra","unknown","compound","wrong_target"] {
            let d = decider(|_,r| Ok(press_key(view_of(r),"cmd+t")),false);
            let panel = panel_helper("matched");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/fence" { return panel(m,p); }
                if m == "driver/observe" && p["native_action"] == "tab" {
                    let mut read = json!({"native_kind":"tab","view":p["view"],"native_ref":"e4"});
                    if mode != "legacy" && !(mode == "lost" && p["view"] == 2) {
                        read["confirmed_source"] = json!(if mode == "changed" && p["view"] == 2 { "home" } else { "results" });
                    }
                    if mode == "extra" { read["url"] = json!("private"); }
                    return Some(read);
                }
                let mut reply = default_reply(m,p)?;
                if m == "driver/target" && mode != "wrong_target" { reply["bundle_id"] = json!("com.brave.Browser"); }
                if m == "driver/act" { reply["detail"] = json!("changed"); }
                Some(reply)
            });
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(mode != "ok",Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            if mode == "ok" {
                r.app.send("island_rects",json!({"rects":bar})).await;
                assert_eq!(r.app.next().await["state"],"ready");
            }
            goal(&mut r.app,match mode {
                "variant" => "On the results page, open the link “Brief | Harbor” in a new active tab.",
                "unknown" => "From a list, open “Brief | Harbor” in a new active tab.",
                "compound" => "From results, open “Brief | Harbor” in a new active tab and then close it.",
                _ => "From results, open “Brief | Harbor” in a new tab and switch to it.",
            }).await;
            if mode == "ok" {
                let cue = r.app.until(|v| is_confirm(v) || v["phase"]=="ready").await.pop().unwrap();
                assert!(is_confirm(&cue),"the qualified link never reached approval");
                assert!(cue["message"]["spans"][0]["text"].as_str().unwrap().contains("results"));
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":cue["action_id"],"approved":true}}));
                let progress = r.app.event("progress").await;
                assert_eq!(progress["panel_id"],cue["action_id"]);
                r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
            }
            let done = r.app.goal_over().await;
            let ok = matches!(mode,"ok"|"variant");
            assert_eq!(r.count("driver/act"),usize::from(ok),"{mode}");
            assert_eq!(last_text(&done).contains("Opened the link in a new tab"),ok,"{mode}");
            assert_eq!(r.count("driver/navigate")+d.calls.load(Ordering::SeqCst),0,"{mode}");
            assert_eq!(r.count("driver/observe"),match mode {
                "wrong_target"|"unknown"|"compound"=>0,"legacy"|"extra"=>1,_=>2
            },"{mode}");
            let op = json!({"title":"Brief | Harbor","disposition":"new_active","source":"results"});
            for (m,p) in r.log.lock().unwrap().iter() {
                if m=="driver/observe" { assert_eq!(p["tab"],op); assert_eq!(p["detail"],"ax"); }
                if m=="driver/act" { assert_eq!(p["proposal"],json!({"verb":"tab","view":2,"operation":op})); }
            }
        }
    }

    #[tokio::test]
    async fn opening_a_named_link_does_not_create_a_blank_tab_or_lose_the_link() {
        for mode in ["ok","unsupported","changed","untrusted","extra","decline","uncertain","bare","invalid"] {
            // A model may propose a blank tab before preserving the source
            // link. It must never be asked to improvise this operation.
            let d = decider(|n,r| Ok(if n==0 { press_key(view_of(r),"cmd+t") } else { finish(view_of(r)) }),false);
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/observe" && p["native_action"] == "tab" {
                    if mode=="unsupported" { return Some(json!({})); }
                    let mut v = json!({"native_kind":"tab","view":p["view"],"native_ref":"e4"});
                    if p["view"]==2 && mode=="changed" { v["native_ref"] = json!("e5"); }
                    if mode=="extra" { v["image"] = json!(true); }
                    return Some(v);
                }
                let mut reply = default_reply(m,p)?;
                if m=="driver/target" && mode!="untrusted" { reply["bundle_id"] = json!("com.brave.Browser"); }
                if m=="driver/act" && mode!="bare" {
                    reply["detail"] = json!("changed");
                    if mode=="uncertain" { reply["status"] = json!("uncertain"); }
                }
                Some(reply)
            });
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(mode!="decline",Ordering::SeqCst);
            goal(&mut r.app,if mode=="invalid" {
                "Open “Brief | Harbor” in a new tab and switch to it, then close the original."
            } else { "Open “Brief | Harbor” in a new tab and switch to it." }).await;
            if mode=="decline" {
                let cue = r.app.until(|v| is_confirm(v) || v["phase"]=="ready").await.pop().unwrap();
                assert!(is_confirm(&cue));
                assert_eq!(cue["message"]["spans"][0]["text"],"Open “Brief | Harbor” in a new tab and switch to it?");
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":cue["action_id"],"approved":false}}));
            }
            let done = r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            assert_eq!(last_text(&done).contains("Opened the link in a new tab"),mode=="ok","{mode}: {}",last_text(&done));
            r.app.send("continue",json!({})).await;
            r.app.until(|v|v["phase"]=="ready").await;
            assert_eq!(r.count("driver/act"),usize::from(matches!(mode,"ok"|"uncertain"|"bare")),"{mode}");
            assert_eq!(r.count("driver/observe"),match mode {
                "untrusted"|"invalid"=>0,"unsupported"|"extra"=>1,_=>2
            },"{mode}");
            assert_eq!(r.count("driver/navigate"),0);
            let operation = json!({"title":"Brief | Harbor","disposition":"new_active"});
            for (method,p) in r.log.lock().unwrap().iter() {
                if method=="driver/observe" {
                    assert_eq!(p["detail"],"ax");
                    assert_eq!(p["tab"],operation);
                    if p["view"]==2 { assert_eq!(p["native_from"],1); }
                } else if method=="driver/act" {
                    assert_eq!(p["proposal"],json!({"verb":"tab","view":2,"operation":operation}));
                    assert_eq!(p.as_object().unwrap().len(),3);
                }
            }
        }
    }

    #[tokio::test]
    async fn inventory_count_never_disappears_during_goal_normalization() {
        let mut unexpected = Vec::new();
        for request in [
            "Type “X” with 2 windows open.",
            "When exactly three browser tabs are open, switch to the tab titled “City”.",
            "With two browser windows, type “ok”.",
            "Type “ready” if two document windows are open.",
            "If 3 other tabs are open, click “Next”.",
            "Type “Go” while there are 2 tabs.",
            "With one window, switch to the tab titled “City”.",
            "There are three tabs, click “City”.",
            "Assuming two windows, click “City”.",
            "Provided there are two windows, click “City”.",
            "Two other tabs remain. Click “City”.",
            "In this app I can see 2 extra windows. Press “Go”.",
            "Only proceed given three tabs. Close “Blue”.",
            "Type “Done” into the Notes field assuming two tabs remain open.",
            "Type “Done” into the Notes field with two windows open.",
            "“With two windows, append \"X\" to File.txt.”",
            "\"With three tabs, switch to the tab titled “Plan”.\"",
            "“Type Ready with two windows open.”",
            "When 2 tabs are open, please click on the selected tab.",
            "Open Brave and then switch to “City” when 2 tabs are open.",
            "With 4 tabs open, select a tab titled “City” and then close it.",
            "Click on “More” when there are two or three tabs.",
            "In a group of 3 tabs, select “City”.",
            "When there are 2 tabs in this window, launch Calendar.",
            "Open Calendar then click “Today” if three tabs are open.",
            "If exactly two windows are open, add “abc” at the end of Notes.txt.",
        ] {
            let d = decider(click_then_finish,false);
            let mut r = rig(d.clone(),Level::Supervised,true,Arc::new(default_reply),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let observed = r.count("driver/observe");
            let acted = r.count("driver/act");
            if calls + observed + acted != 0 { unexpected.push((request,calls,observed,acted)); }
        }
        assert!(unexpected.is_empty(), "Dropped inventory conditions: {unexpected:?}");
    }

    #[tokio::test]
    async fn inventory_count_must_survive_every_read_and_both_actions() {
        for (kind,said,count) in [
            ("document","With two windows open, add “Next” at the end of Notes.txt.",2),
            ("tab","With three tabs, switch to the tab titled “Café”.",3),
        ] {
            for mode in ["match","old","missing","wrong","lost","after_raise","late"] {
                let d = decider(|_,r| Ok(finish(view_of(r))),false);
                let helper: Arc<Reply> = Arc::new(move |m,p| {
                    if m=="driver/observe" && p["native_action"]==kind {
                        let view = p["view"].as_u64().unwrap();
                        let mut reply = json!({"view":view,"native_kind":kind,"native_ref":"e2"});
                        if p[kind]["kind"]=="focus" { reply["focused"] = json!(false); }
                        if mode=="missing" { return Some(json!({})); }
                        if mode!="old" && !(mode=="lost" && view==2) {
                            let wrong = mode=="wrong" || mode=="after_raise" && view==3 || mode=="late" && view==4;
                            reply["confirmed_count"] = json!(if wrong { count+1 } else { count });
                        }
                        return Some(reply);
                    }
                    let mut reply = default_reply(m,p)?;
                    if m=="driver/target" && kind=="tab" { reply["bundle_id"] = json!("com.brave.Browser"); }
                    if m=="driver/act" { reply["detail"] = json!("changed"); }
                    Some(reply)
                });
                let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
                r.autopilot.store(true,Ordering::SeqCst);
                goal(&mut r.app,said).await;
                r.app.goal_over().await;
                assert_eq!(d.calls.load(Ordering::SeqCst),0,"{kind} {mode}");
                let (reads,acts) = match mode {
                    "old"|"missing"|"wrong" => (1,0),
                    "lost" => (2,0),
                    _ if kind=="tab" => (2,1),
                    "after_raise" => (3,1),
                    "late" => (4,1),
                    _ => (4,2),
                };
                assert_eq!(r.count("driver/observe"),reads,"{kind} {mode}");
                assert_eq!(r.count("driver/act"),acts,"{kind} {mode}");
                for (method,p) in r.log.lock().unwrap().iter() {
                    let op = match method.as_str() {
                        "driver/observe" => &p[kind],
                        "driver/act" => &p["proposal"]["operation"],
                        _ => continue,
                    };
                    if kind=="tab" {
                        assert_eq!(*op,json!({"title":"Café","tab_count":count}));
                    } else {
                        assert_eq!(op["window_count"],count);
                        assert_eq!(op["name"],"Notes.txt");
                        if op["kind"]=="append" { assert_eq!(op["text"],"Next"); }
                        else { assert_eq!(op["kind"],"focus"); }
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn a_named_tab_has_two_local_proofs_and_one_outcome_without_a_model() {
        for mode in ["ok","untrusted","stale","extra","missing","uncertain","declined","duplicate"] {
            let d = decider(|_,r| Ok(finish(view_of(r))),false);
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/observe" && p["native_action"] == "tab" {
                    if mode == "missing" { return Some(json!({})); }
                    let mut response = json!({"native_kind":"tab","view":p["view"],"native_ref":"e3"});
                    if p["view"] == 2 {
                        if mode == "stale" { response["native_ref"] = json!("e4"); }
                        if mode == "extra" { response["image"] = json!(true); }
                        if mode == "duplicate" { return Some(json!({"error":"ambiguous"})); }
                    }
                    return Some(response);
                }
                let mut reply = default_reply(m,p)?;
                if m == "driver/target" && mode != "untrusted" { reply["bundle_id"] = json!("com.brave.Browser"); }
                if m == "driver/act" {
                    reply["detail"] = json!("changed");
                    if mode == "uncertain" { reply["status"] = json!("uncertain"); }
                }
                Some(reply)
            });
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(mode != "declined",Ordering::SeqCst);
            goal(&mut r.app,"Switch to the tab titled “Práctica | News”." ).await;
            if mode == "declined" {
                let cue = r.app.until(is_confirm).await.pop().unwrap();
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":cue["action_id"],"approved":false}}));
            }
            let done = r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            assert_eq!(last_text(&done).contains("Switched"),mode == "ok","{mode}: {:?}",last_text(&done));
            let progress: Vec<_> = done.iter().filter(|v| v["event"] == "progress").collect();
            if matches!(mode,"ok"|"uncertain") {
                assert_eq!(progress.len(),1);
                assert_eq!(progress[0]["message"],super::super::protocol::shelf_message("status","Switching tabs"));
                assert!(done.windows(2).any(|w| w[0]["phase"] == "acting" && w[1]["event"] == "progress"));
            } else { assert!(progress.is_empty()); }
            if mode == "uncertain" {
                r.app.send("continue",json!({})).await;
                r.app.until(|v|v["phase"]=="ready").await;
            }
            assert_eq!(r.count("driver/act"),usize::from(matches!(mode,"ok"|"uncertain")));
            assert_eq!(r.count("driver/observe"),match mode { "untrusted" => 0, "missing" => 1, _ => 2 });
            let log = r.log.lock().unwrap();
            for (method,p) in log.iter() {
                if method == "driver/observe" {
                    assert_eq!(p["detail"],"ax");
                    assert_eq!(p["tab"],json!({"title":"Práctica | News"}));
                    if p["view"] == 2 { assert_eq!(p["native_from"],1); }
                } else if method == "driver/act" {
                    assert_eq!(p["proposal"],json!({"verb":"tab","view":2,"operation":{"title":"Práctica | News"}}));
                    assert_eq!(p.as_object().unwrap().len(),3);
                }
            }
        }
    }

    #[tokio::test]
    async fn named_append_checks_window_then_field_without_reusing_an_approval() {
        for mode in ["already", "behind", "ambiguous", "shape", "moved", "unknown", "changed", "uncertain", "revoked",
            "manual", "decline_raise", "decline_append"] {
            let d = decider(|_,r| Ok(finish(view_of(r))),false);
            let panel = panel_helper("matched");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/fence" { return panel(m,p); }
                if m == "driver/observe" && p["native_action"] == "document" {
                    let mut reply = json!({"view":p["view"],"native_kind":"document","native_ref":"e2"});
                    if p["document"]["kind"] == "focus" {
                        if mode == "ambiguous" { return Some(json!({})); }
                        reply["focused"] = json!(mode=="already" || (mode=="moved" && p["view"]==2));
                        if mode == "shape" { reply["focused"] = json!(1); }
                    } else if mode == "changed" && p.get("native_from").is_some() {
                        reply["native_ref"] = json!("e5");
                    }
                    return Some(reply);
                }
                let mut reply = default_reply(m,p)?;
                if m == "driver/act" {
                    let focus = p["proposal"]["operation"]["kind"] == "focus";
                    reply["detail"] = json!("changed");
                    if (focus && mode=="unknown") || (!focus && mode=="uncertain") {
                        reply["status"] = json!("uncertain");
                    }
                    if focus && mode=="revoked" { reply["effects"] = json!(0); }
                }
                Some(reply)
            });
            let mut r = rig(d.clone(), Level::Supervised, true, helper, with_vision(true)).await;
            let manual = matches!(mode,"manual"|"decline_raise"|"decline_append");
            r.autopilot.store(!manual,Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            if manual {
                r.app.send("island_rects",json!({"rects":bar})).await;
                assert_eq!(r.app.next().await["state"],"ready");
            }
            goal(&mut r.app,"Append “ ready” to “Shared Notes.txt”.").await;
            if manual {
                let first = r.app.until(is_confirm).await.pop().unwrap();
                assert_eq!(r.count("driver/act"),0);
                assert_eq!(r.count("driver/observe"),2);
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":first["action_id"],"approved":mode!="decline_raise"}}));
                if mode != "decline_raise" {
                    let progress = r.app.event("progress").await;
                    assert_eq!(progress["panel_id"],first["action_id"]);
                    r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
                    let second = r.app.until(is_confirm).await.pop().unwrap();
                    assert_eq!(r.count("driver/act"),1);
                    assert_eq!(r.count("driver/observe"),4);
                    assert_ne!(first["action_id"],second["action_id"]);
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                        "session":r.app.session,"action_id":second["action_id"],"approved":mode=="manual"}}));
                    if mode == "manual" {
                        let progress = r.app.event("progress").await;
                        assert_eq!(progress["panel_id"],second["action_id"]);
                        r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
                    }
                }
            }
            let done = r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            let log = r.log.lock().unwrap();
            let sent: Vec<_> = log.iter().filter(|(m,_)| m=="driver/act").map(|(_,p)|p).collect();
            let want: &[&str] = match mode {
                "already" => &["append"],
                "behind" | "uncertain" | "manual" => &["focus","append"],
                "unknown" | "changed" | "revoked" | "decline_append" => &["focus"],
                _ => &[],
            };
            assert_eq!(sent.len(),want.len(),"{mode}");
            for (p,expected) in sent.iter().zip(want) {
                let op = &p["proposal"]["operation"];
                assert_eq!(op["kind"],*expected,"{mode}");
                assert_eq!(op["name"],"Shared Notes.txt");
                if *expected=="focus" { assert!(op.get("text").is_none()); }
                else { assert_eq!(op["text"]," ready"); }
            }
            if sent.len()==2 {
                assert_ne!(sent[0]["binding"]["action_id"],sent[1]["binding"]["action_id"]);
                assert_eq!(sent[0]["binding"]["view"],2);
                assert_eq!(sent[1]["binding"]["view"],4);
            }
            if matches!(mode,"ambiguous"|"shape"|"moved"|"unknown"|"revoked"|"decline_raise") {
                assert!(log.iter().all(|(_,p)| p["document"]["kind"]!="append"),"{mode}");
            }
            assert_eq!(last_text(&done).contains("Updated the document"),matches!(mode,"already"|"behind"|"manual"),"{mode}");
        }
    }

    #[tokio::test]
    async fn guarded_document_conditions_never_grant_a_writable_handle_or_a_planner_turn() {
        let mut failed = Vec::new();
        for request in [
            "With “Agenda” on the first line, add “Budget” on a new line below.",
            "In a blank document, type “Workshop agenda”.",
            "With “Project ” at the cursor, type “update”.",
            "With “Save this document” at the cursor, type “late” and click Next.",
            "With “Plan” on the second line, append “Done” on a new line.",
            "In a blank document, type “Test” then send it.",
            "With “A” at the cursor, type v2.",
            "Type “X” if the document is blank.",
            "Write “X” if the document is blank.",
            "With “A” at the cursor, paste “B”.",
            "Type “X” with “Header” on the first line.",
            "If the first line reads “Header”, put “work” below.",
            "Please write “Y” when the document is empty.",
            "Type “X” into an empty document, then press Return.",
            "Type “X” if the file is empty.",
            "Type “X” unless the editor is blank.",
            "Replace the message with “Y” when the counter turns green.",
            "When there is no draft, write “Y”.",
        ] {
            let d = decider(|_, r| Ok(finish(view_of(r))), false);
            let mut r = rig(d.clone(), Level::Supervised, true, Arc::new(default_reply), with_vision(true)).await;
            goal(&mut r.app, request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let acts = r.count("driver/act");
            if calls != 0 || acts != 0 { failed.push((request, calls, acts)); }
        }
        assert!(failed.is_empty(), "Unexpected (request, planner calls, dispatches): {failed:?}");
    }

    #[tokio::test]
    async fn guarded_selection_must_not_invite_a_model_to_pick_or_expand_a_range() {
        let mut escaped = Vec::new();
        for request in [
            "With a sentence selected, replace the selection with “We are ready.”",
            "With a word selected, replace the selection with “Review”.",
            "With text selected, replace the selection with “Done”.",
            "With two sentences selected, replace the selection with “Ready”.",
            "With a sentence selected, replace the selection with “Ready” then send it.",
            "With a sentence selected, paste “Ready”.",
            "From a selected sentence, replace the selection with “Ready”.",
            "A sentence is currently selected. Paste “Ready”.",
            "A word is selected, please type “Ready”.",
            "With the selection made, type Ready.",
            "Replace the selection with “Ready” if a sentence is selected.",
        ] {
            let d = decider(|_,r| Ok(finish(view_of(r))),false);
            let mut r = rig(d.clone(), Level::Supervised, true, Arc::new(default_reply), with_vision(true)).await;
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let acted = r.count("driver/act");
            if calls != 0 || acted != 0 { escaped.push((request,calls,acted)); }
        }
        assert!(escaped.is_empty(), "Unexpected (request, planner calls, dispatches): {escaped:?}");
    }

    #[tokio::test]
    async fn conditional_menu_requests_cannot_become_unrelated_clicks_or_shortcuts() {
        let mut errors = Vec::new();
        for request in [
            "After a seeded edit, undo the last edit.",
            "After editing a saved local file, save this document.",
            "After a change undo the last edit",
            "With an unsaved edit, please save the file.",
            "If the folder is open, undo.",
            "In the draft, could you undo my previous change?",
            "Once I have typed a note, save it.",
            "Undo the last edit only if the title matches.",
            "In that window: save the document.",
            "Please, after that edit — undo it.",
            "Type “Ready”, then save this file.",
            "Type “Ready” and undo the last edit.",
            "Type “Ready” into Note, then save.",
            "Click “Draft”, then save the file.",
            "Open TextEdit, then undo the last edit.",
            "Save the file and close this window.",
            "Save as “Copy.txt”.",
            "Save changes under a new name.",
            "Undo in the other window.",
            "Save it unless I say stop.",
            "If the last edit was typing, click Undo.",
            "After editing the title, click Save.",
            "If the last edit was typing, click “Undo”.",
            "After editing the title, click “Save”.",
            "After editing the title, press the button named “Save”.",
            "If the draft is visible, click on the menu item labeled “Undo Typing”.",
            "Select the toolbar control called “Save” after the edit.",
            "Click the “Save” button if the document is edited.",
            "Click Undo if the edit was made here.",
            "Please (Undo) the last paste.",
            "Type Ready, save the document.",
            "Search for summer, undo the last edit.",
            "Type Done, please undo.",
            "Press the Save button once the editor is ready.",
            "After opening the editor, click “Undo Typing”.",
            "Press Enter then click Save if the file changed.",
        ] {
            let d = decider(click_then_finish,false);
            let mut r = rig(d.clone(),Level::Supervised,true,Arc::new(default_reply),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let acts = r.count("driver/act");
            let reads = r.count("driver/observe");
            let launches = r.count("driver/resolve_app");
            if calls + acts + reads + launches != 0 { errors.push((request,calls,acts,reads,launches)); }
        }
        assert!(errors.is_empty(),"Unexpected (request, planner, acts, reads, launches): {errors:?}");
    }

    #[tokio::test]
    async fn missing_action_authority_never_reaches_approval_or_the_helper() {
        let mut unexpected = Vec::new();
        for request in [
            "With a note open, replace the heading with “Plan”.",
            "On the results page, play the third video.",
            "From the calendar, copy the invitation into the email draft.",
            "With a working draft, switch to the channel named “Planning”.",
            "Move Draft.txt into Archives.",
            "Rename Budget.pdf to Forecast.pdf.",
            "Click “Archive”.",
            "On a report, find “Summary”.",
            "After editing the title, press the button named “Save”.",
        ] {
            for proposed in ["return","cmd+return","kp_enter","cmd+a","cmd+s","delete","click","write","field"] {
                for auto in [false,true] {
                    let d = decider(move |n,r| {
                        let v = view_of(r);
                        Ok(if n>0 { finish(v) } else { match proposed {
                            "click" => click(v,"e1"),
                            "write" => type_text(v,None,"v1"),
                            "field" => replace_field(v,"e2","v1"),
                            keys => press_key(v,keys),
                        }})
                    },false);
                    let mut r = rig(d,Level::Supervised,true,default(),|_|{}).await;
                    r.autopilot.store(auto,Ordering::SeqCst);
                    goal(&mut r.app,request).await;
                    let seen = r.app.until(|v| v["phase"]=="ready" || is_confirm(v)).await;
                    if seen.iter().any(is_confirm) || r.count("driver/act")!=0 || r.count("driver/cue")!=0 {
                        unexpected.push((request,proposed,auto));
                    }
                }
            }
        }
        assert!(unexpected.is_empty(),"Unexpected approvals or actions ({}): {unexpected:?}",unexpected.len());
    }

    #[tokio::test]
    async fn a_named_action_needs_its_recipient_even_in_a_valid_picture() {
        let mut wrong = Vec::new();
        for mode in ["pronoun","unresolved","wrong_pixel","hidden","duplicate","overlap","other_box","cursor","wrong_way","alias","passive","link"] {
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let mut v = default_reply(m,p)?;
                if m=="driver/observe" {
                    v["image"] = json!({"format":"jpeg","base64":"AQID"});
                    if mode=="overlap" { v["elements"][1]["frame"]=json!([1,1,4,4]); }
                    if mode=="hidden" { v["elements"][0]["enabled"]=json!(false); }
                    if mode=="passive" { v["elements"][0]["actions"]=json!([]); }
                    if mode=="link" { v["elements"][0]["role"]=json!("AXLink"); }
                    if mode=="duplicate" { v["elements"][1]["label"]=json!("Blue adapter"); }
                    if mode=="alias" { v["elements"][1]["ref"]=json!("e1"); }
                    if mode=="wrong_way" { v["elements"][0]["role"]=json!("AXList"); }
                    if mode=="cursor" {
                        v["elements"][1]["label"]=json!("Document");
                        v["elements"][1]["role"]=json!("AXTextArea");
                    }
                }
                Some(v)
            });
            let d=decider(move |n,r| {
                let v=view_of(r);
                Ok(if n>0 {finish(v)} else {match mode {
                    "pronoun"|"unresolved" => click(v,"e1"),
                    "cursor" => type_text(v,None,"v1"),
                    "other_box" => prop(v,Verb::TypeTextAt{at:[2,2],value:"v1".into()}),
                    "wrong_way" => prop(v,Verb::Scroll{target:"e1".into(),direction:crate::apex_driver::decision::Direction::Up,steps:1}),
                    "wrong_pixel" => click_at(v,[3,10]),
                    _ => click_at(v,[2,2]),
                }})
            },false);
            let request=match mode {
                "pronoun"=>"Press it", "unresolved"=>"Open Blue adapter",
                "cursor"=>"Write “Hello” in the document", "other_box"=>"Write “Hello” in Note",
                "wrong_way"=>"Scroll down the list", _=>"Click Blue adapter",
            };
            let mut r=rig(d,Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            if r.count("driver/act")+r.count("driver/cue")>0 {wrong.push(mode);}
        }
        assert!(wrong.is_empty(),"{wrong:?}");
    }

    #[tokio::test]
    async fn arbitrary_keys_never_spend_the_armed_destination_after_a_named_edit() {
        for key in ["return","cmd+return","kp_enter","cmd+a"] {
            let d=decider(move |n,r| Ok(match n {
                0=>replace_field(view_of(r),"e2","v1"),
                1=>press_key(view_of(r),key),
                _=>finish(view_of(r)),
            }),false);
            let mut r=rig(d,Level::Supervised,true,default(),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"Type Sample into Note and then click Blue adapter").await;
            r.app.goal_over().await;
            assert_eq!(acts_sent(&r),["replace_field"],"{key}");
            assert!(keys_sent(&r).is_empty());
        }
    }

    #[tokio::test]
    async fn a_blank_tab_shortcut_needs_a_browser_and_the_exact_requested_key() {
        for (browser,key,acts) in [(false,"cmd+t",0),(true,"cmd+w",0),(true,"cmd+t",1)] {
            let reply:Arc<Reply>=Arc::new(move |m,p| {
                let mut v=default_reply(m,p)?;
                if browser && m=="driver/target" { v["bundle_id"]=json!("com.apple.Safari"); }
                Some(v)
            });
            let d=decider(move |_,r|Ok(press_key(view_of(r),key)),false);
            let mut r=rig(d,Level::Supervised,true,reply,|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"Open a new tab.").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),acts,"{key} browser={browser}");
        }
    }

    #[tokio::test]
    async fn verified_named_insertion_ends_without_another_provider_observation() {
        let d=decider(|n,r|Ok(if n==0 {type_text(view_of(r),Some("e2"),"v1")}else{finish(view_of(r))}),false);
        let mut r=rig(d.clone(),Level::Supervised,true,default(),|_|{}).await;
        r.autopilot.store(true,Ordering::SeqCst);
        goal(&mut r.app,"Write “Local only” in the note").await;
        r.app.goal_over().await;
        assert_eq!((r.count("driver/act"),r.count("driver/observe"),d.calls.load(Ordering::SeqCst)),(1,1,1));
    }

    #[tokio::test]
    async fn a_planner_cannot_report_an_incomplete_ordinary_request_as_finished() {
        for completed in [0,1] {
            let reply:Arc<Reply>=Arc::new(|m,p| {
                let mut v=default_reply(m,p)?;
                if m=="driver/observe" { v["elements"][0]["role"]=json!("AXList"); }
                Some(v)
            });
            let d=decider(move |n,r|Ok(if n==completed {finish(view_of(r))} else {
                prop(view_of(r),Verb::Scroll{target:"e1".into(),direction:crate::apex_driver::decision::Direction::Down,steps:2})
            }),false);
            let mut r=rig(d,Level::Supervised,true,reply,|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"Scroll down the list twice").await;
            let seen=r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),completed);
            assert_ne!(last_shelf(&seen),"All done");
        }
    }

    #[tokio::test]
    async fn heading_replacement_never_drops_a_document_or_offers_a_planner_fallback() {
        let mut unexpected = Vec::new();
        for request in [
            "In the agenda, replace “Monday” with “Thursday”.",
            "In the report, replace “West” with “East” then send it.",
            "In the summary, replace “Title” with “News” if ready.",
            "In the budget.txt, replace “draft” with “final”.",
            "In the “Schedule”, replace “Feb” with “Mar”.",
            "In the log, replace v1 with “text”.",
            "If open, in the log, replace “A” with “B”.",
            "In the report: replace “Trip” with “Meeting”.",
            "In the report — replace “Trip” with “Meeting”.",
            "In the folder/notes, replace “Jan” with “June”.",
            "Replace “May” with “June” in the schedule.",
            "Replace Monday with “Friday” in the schedule.",
            "Replace “Monday” with Friday in the schedule.",
            "Replace Monday with Friday in the schedule.",
            "Change Monday to Friday in the schedule.",
            "Change “Monday” to Friday within the schedule.",
            "Change Monday to “Friday” under June.",
            "Type “Done” in the Heading field under the schedule.",
            "Type “Done” in the Change field and submit.",
            "Type “Done” in the Heading field if the editor is clear.",
            "Type “Done” in the Heading field in the Notes field.",
            "Type “Done” in the Change field, then click Confirm.",
            "Type “Done” in the Change field under the Heading field.",
            "Type Ready only if under the Schedule heading",
            "Type Ready under the Schedule heading",
            "Search for apple only if under the Schedule heading",
            "Search for a change in the plan if approved",
            "Type change in status only when approved",
            "Please type “Done” into the Two Windows field.\n",
            "Please \ttype “Done” in the Heading field.",
            "Please type “Done” in the Heading field.\u{2028}",
            "In the schedule, replace Friday with Tuesday.",
            "In the title field, replace “Draft” with “Final”.",
            "In the message box, replace “Left” with “Right”.",
            "In the contact form field, replace “No” with “Yes”.",
            "Under the Schedule heading, change “Monday” to “Friday”.",
            "Change “Monday” to “Friday” under the Schedule heading.",
            "Could you, please under the Schedule heading, change “A” to “B”?",
            "Please use the document headed “Titles” and click “Done”.",
            "Replace “Item” with “Next” within the meeting heading.",
            "In the report, change “First” to “Last”.",
            "Open the document headed “Weekly”, then type “hi”.",
            "Inside the heading “Schedule”, click “Next”.",
            "In the document headed “Log”, replace “A” with “B” then save.",
            "In the document headed “”, replace “A” with “B”.",
            "In the document headed v1, replace “A” with “B”.",
            "In the document headed “Plan”, replace “A” with “A”.",
            "In the blank document, replace “A” with “B”.",
            "“In the schedule, replace \"Feb\" with \"Mar\".”",
        ] {
            let d = decider(click_then_finish,false);
            let mut r = rig(d.clone(),Level::Supervised,true,Arc::new(default_reply),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let acted = r.count("driver/act");
            let reads = r.count("driver/observe");
            let expected = usize::from(request.starts_with("In the agenda,"));
            if calls + acted != 0 || reads != expected { unexpected.push((request,calls,reads,acted)); }
        }
        assert!(unexpected.is_empty(),"Unexpected requests: {unexpected:?}");
    }

    /// These say which document or which words they mean. The planner can't prove either, so it never gets them.
    #[tokio::test]
    async fn an_edit_of_one_document_that_cannot_be_proven_ends_there() {
        for request in ["In the schedule, replace “Monday” with “Friday”.", "In the document headed “Notes”, replace “Dawn” with “Dusk”.",
            "With a word selected, replace the selected text with “ready”.", "With “Notes” on the first line, add “Next” on a new line below.",
            "In a blank document, type “New title”."] {
            for mode in ["ref", "extra", "missing", "fallback", "refused", "no_window"] {
                let d = decider(|_,r| Ok(finish(view_of(r))), false);
                let helper: Arc<Reply> = Arc::new(move |m,p| {
                    if m == "driver/target" && mode == "no_window" { return Some(json!({"__error":"no_window"})); }
                    if m == "driver/observe" && p["native_action"] == "document" && mode != "fallback" {
                        if mode == "refused" { return Some(json!({"__error":"target_changed"})); }
                        let mut read = json!({"native_kind":"document","native_ref":"e2","view":p["view"]});
                        if p["view"] == 2 {
                            if mode == "ref" { read["native_ref"] = json!("e1"); }
                            if mode == "extra" { read["value"] = json!("test"); }
                            if mode == "missing" { return Some(json!({})); }
                        }
                        return Some(read);
                    }
                    default_reply(m,p)
                });
                let mut r = rig(d.clone(), Level::Supervised, true, helper, |p| { with_vision(true)(p); p.deps.general = true; }).await;
                r.autopilot.store(true, Ordering::SeqCst);
                goal(&mut r.app, request).await;
                r.app.goal_over().await;
                sleep(Duration::from_millis(50)).await;
                assert_eq!((d.calls.load(Ordering::SeqCst), r.count("driver/act")), (0, 0), "{request} {mode}");
                assert!(r.core.lock().unwrap().goal.is_none(), "{request} {mode}");
            }
        }
    }

    #[tokio::test]
    async fn document_commands_require_two_equivalent_reads_and_one_native_act() {
        for (request, operation) in [
            ("In the schedule, replace “Monday” with “Friday”.",
                json!({"kind":"replace_words","scope":"named","heading":"schedule","find":"Monday","text":"Friday"})),
            ("In the Meeting Notes, replace “June 1” with “June 2”.",
                json!({"kind":"replace_words","scope":"named","heading":"meeting notes","find":"June 1","text":"June 2"})),
            ("In the document headed “Notes”, replace “Dawn” with “Dusk”.",
                json!({"kind":"replace_words","scope":"heading","heading":"notes","find":"Dawn","text":"Dusk"})),
            ("With a sentence selected, replace the selection with “All set.”",
                json!({"kind":"replace_selection","unit":"sentence","text":"All set."})),
            ("With a word selected, replace the selected text with “ready”.",
                json!({"kind":"replace_selection","unit":"word","text":"ready"})),
            ("Replace the selected word with “ready”.",
                json!({"kind":"replace_selection","unit":"word","text":"ready"})),
            ("Please replace the selected sentence with “All set.”",
                json!({"kind":"replace_selection","unit":"sentence","text":"All set."})),
            ("With text selected, replace the selection with “Go”.",
                json!({"kind":"replace_selection","unit":"text","text":"Go"})),
            ("With “Notes” on the first line, add “Next” on a new line below.",
                json!({"kind":"line_after","expected":"Notes","text":"Next"})),
            ("With “Part ” at the cursor, type “two”.",
                json!({"kind":"insert_after","expected":"Part ","text":"two","scope":"focused_editor"})),
            ("In a blank document, type “New title”.", json!({"kind":"fill_blank","text":"New title"})),
            ("Undo the last edit.", json!({"kind":"undo"})),
            ("Save this document.", json!({"kind":"save"})),
            ("Add “Next topic” on a new line below.", json!({"kind":"new_line","text":"Next topic"})),
            ("Replace “Tuesday” with “Friday”.", json!({"kind":"replace","find":"Tuesday","text":"Friday"})),
            ("Find “résumé” and select its second occurrence.", json!({"kind":"select","find":"résumé","ordinal":2})),
        ] {
            for mode in ["ok", "ref", "extra", "fallback", "uncertain", "missing", "invoked"] {
                let d = decider(|_,r| Ok(finish(view_of(r))), false);
                let helper: Arc<Reply> = Arc::new(move |m,p| {
                    if m == "driver/observe" && p["native_action"] == "document" && mode != "fallback" {
                        let mut read = json!({"native_kind":"document","native_ref":"e2","view":p["view"]});
                        if p["view"] == 2 {
                            if mode == "ref" { read["native_ref"] = json!("e1"); }
                            if mode == "extra" { read["value"] = json!("test"); }
                            if mode == "missing" { return Some(json!({})); }
                        }
                        return Some(read);
                    }
                    let mut reply = default_reply(m,p)?;
                    if m == "driver/act" { reply["detail"] = json!("changed"); }
                    if m == "driver/act" && mode == "uncertain" { reply["status"] = json!("uncertain"); }
                    if m == "driver/act" && mode == "invoked" {
                        reply["status"] = json!("not_checked");
                        reply["detail"] = json!("not_checked");
                    }
                    Some(reply)
                });
                let mut r = rig(d.clone(), Level::Supervised, true, helper, with_vision(true)).await;
                r.autopilot.store(true, Ordering::SeqCst);
                goal(&mut r.app, request).await;
                let done = r.app.goal_over().await;
                let deliver = matches!(mode, "ok" | "uncertain" | "invoked");
                if deliver && matches!(operation["kind"].as_str(),Some("undo" | "save")) {
                    let sentence = last_text(&done);
                    assert!(sentence.contains("couldn't verify"),"{request} {mode} {sentence}");
                    assert_eq!(sentence.contains("requested"),mode == "invoked","{sentence}");
                    assert!(r.core.lock().unwrap().goal.is_none());
                    r.app.send("continue",json!({})).await;
                    r.app.until(|v|v["phase"]=="ready").await;
                }
                assert_eq!(d.calls.load(Ordering::SeqCst), 0, "{request} {mode}");
                assert_eq!(r.count("driver/act"), usize::from(deliver), "{mode}");
                assert_eq!(r.count("driver/observe"), if mode == "fallback" { 1 } else { 2 });
                let log = r.log.lock().unwrap();
                for (_,p) in log.iter().filter(|(method,_)| method == "driver/observe") {
                    assert_eq!(p["detail"], "ax");
                    assert_eq!(p["document"], operation);
                    if p["view"] == 2 { assert_eq!(p["native_from"], 1); }
                }
                for (_,p) in log.iter().filter(|(method,_)| method == "driver/act") {
                    assert_eq!(p["proposal"], json!({"verb":"document","view":2,"operation":operation}));
                    assert_eq!(p["binding"]["view"], 2);
                    assert_eq!(p["session"],r.app.session);
                    assert_eq!(p.as_object().unwrap().len(), 3);
                }
            }
        }
    }

    #[tokio::test]
    async fn a_local_document_is_never_edited_on_decline_revocation_or_spent_budget() {
        for mode in ["declined","revoked","budget","ok","preview"] {
            let d = decider(click_then_finish, false);
            let generation = std::sync::atomic::AtomicU64::new(0);
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/fence" {
                    if let Some(gen) = p["planning_generation"].as_u64() {
                        generation.store(gen,Ordering::SeqCst);
                    } else {
                        return Some(json!({"open":false,"planning_generation":generation.load(Ordering::SeqCst)}));
                    }
                }
                if m == "driver/observe" && p["native_action"] == "document" {
                    return Some(json!({"native_kind":"document","native_ref":"e2","view":p["view"]}));
                }
                let mut answer = default_reply(m,p)?;
                if m == "driver/act" { answer["detail"] = json!("changed"); }
                Some(answer)
            });
            let level = if mode == "preview" { Level::Preview } else { Level::Supervised };
            let mut r = rig(d.clone(),level,true,helper, |_| {}).await;
            let bar = json!([[10,0,380,30]]);
            r.app.send("island_rects",json!({"rects":bar})).await;
            assert_eq!(r.app.next().await["state"],"ready");
            if mode == "budget" { r.core.lock().unwrap().effects = u32::MAX; }
            goal(&mut r.app,"Replace “oak” with “pine”.").await;
            if !matches!(mode,"budget"|"preview") {
                let cue = r.app.until(is_confirm).await.pop().unwrap();
                assert_eq!(r.count("driver/act"),0);
                if mode == "revoked" { r.supervised.store(false,Ordering::SeqCst); }
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":cue["action_id"],"approved":mode!="declined"}}));
                if mode == "ok" {
                    let progress = r.app.event("progress").await;
                    assert_eq!(progress["panel_id"],cue["action_id"]);
                    r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
                }
            }
            r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0);
            assert_eq!(r.count("driver/act"),usize::from(mode=="ok"),"{mode}");
            let core = r.core.lock().unwrap();
            assert!(core.goal.is_none() && !core.acting);
        }
    }

    // State-qualified field edits have no cursor, screenshot, or planner fallback.
    fn field_proof(label: &'static str, initial: &'static str, fault: &'static str) -> Arc<Reply> {
        Arc::new(move |m, p| {
            if m != "driver/observe" { return default_reply(m,p); }
            let view = p["view"].as_u64().unwrap();
            let mut o = observation(view);
            let field = &mut o["elements"][1];
            field["label"] = json!(label);
            field["role"] = json!("AXTextArea");
            field["value"] = json!(initial);
            if fault == "plain" || (fault == "fallback" && view > 1) { return Some(o); }
            if fault == "changed" && view > 1 { field["value"] = json!("changed draft"); }
            if fault == "duplicate" {
                let mut other = field.clone();
                other["ref"] = json!("e3");
                o["elements"].as_array_mut().unwrap().push(other);
            }
            let kind = if fault == "downgrade" { json!("replace") } else { p["native_action"].clone() };
            Some(json!({"observation":o,"native_kind":kind,"native_ref":"e2"}))
        })
    }

    #[tokio::test]
    async fn field_condition_checks_before_one_replacement_and_never_arms_return() {
        for (request, label, before, after, kind) in [
            ("With a search field open, type “Lunch at noon” in the message box.", "Message the room", "", "Lunch at noon", "replace_with_search"),
            ("With the search box open, type “Spare 🎈” into the Notes field.", "Notes", "", "Spare 🎈", "replace_with_search"),
            ("With an empty composer, type hello world in the message box.", "Message the room", "", "hello world", "replace_empty"),
            ("With a draft present, replace the message with “Meet at 4”.", "Message the room", "prior", "Meet at 4", "replace_draft"),
            ("With the Notes field empty, type “ Friday, then send ” into Notes.", "Notes", "", " Friday, then send ", "replace_empty"),
            ("With a nonempty Bio field, replace the Bio field with “tea ☕”.", "Bio", "old text", "tea ☕", "replace_draft"),
        ] {
            for auto in [true,false] {
                let d = decider(click_then_finish,false);
                let mut r = rig(d,Level::Supervised,true,field_proof(label,before,""),with_vision(true)).await;
                r.autopilot.store(auto,Ordering::SeqCst);
                goal(&mut r.app,request).await;
                if !auto {
                    let prompt = approve(&mut r).await;
                    let text = prompt["message"]["spans"][0]["text"].as_str().unwrap();
                    assert!(text.contains(label) && !text.contains(after));
                    assert!(text.contains(if before.is_empty() { "empty" } else { "draft" }));
                    if kind == "replace_with_search" { assert!(text.contains("search")); }
                }
                let seen = r.app.goal_over().await;
                assert_eq!(r.decider.calls.load(Ordering::SeqCst),0,"{request}");
                assert_eq!(r.count("driver/act"),1,"{request}");
                assert_eq!(r.count("driver/observe"),2);
                let log = r.log.lock().unwrap();
                for (_,p) in log.iter().filter(|(m,_)| m == "driver/observe") {
                    assert_eq!(p["native_action"],kind);
                    assert_eq!(p["detail"],"ax");
                }
                let act = &log.iter().find(|(m,_)| m == "driver/act").unwrap().1;
                assert_eq!(act["value"],after);
                assert_ne!(act["arm"],true);
                assert_eq!(act["proposal"],json!({"verb":"replace_field","view":2,"ref":"e2","value":"v1"}));
                assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],"Typed without submitting");
            }
        }
    }

    #[tokio::test]
    async fn field_condition_cannot_be_discarded_as_a_comment() {
        for command in [
            "Type “tea” with the composer having no text.",
            "Type “tea” once the composer clears.",
            "Type “tea” after the draft is removed.",
            "Type “tea” only for a completely empty composer.",
            "Type “tea” into Message, assuming the draft is gone.",
            "Type “tea” after it clears.",
            "Type “tea” when ready and don't press Return.",
            "Type “tea” with no text in the message box.",
            "Type “tea” if there is no draft.",
            "If the message box contains a draft, open Notes and type “tea”.",
            "Type “tea” now that the search box is open.",
            "Type “tea” as long as the search box is open.",
            "Type “tea” after the search box opens.",
            "Type “tea” once the search box opens.",
            "Type tea after the search box opens.",
            "Type tea once the search box opens.",
            "Type tea now that the search box is open.",
            "Type tea as long as the search box is open.",
            "Type lunch now that the composer is empty.",
            "Type lunch provided the draft has cleared.",
            "Type coffee assuming the notes field was blank.",
            "With a search field open, type “tea” into Search.",
            "With a search box open, replace the message with “tea”.",
            "With a search field open, type “tea” into the message box and send.",
            "With a search field open, type “tea”.",
            "With search results focused, type “tea” into the message box.",
            "With a full composer, type “tea” into Message.",
            "With a draft present, type “tea” in the message box. Then send.",
            "With a draft present, type “tea” in the message box in the other room.",
            "With an empty composer, type tea and send in the message box.",
        ] {
            let malicious = decider(|_,r|Ok(type_text(view_of(r),None,"v1")),false);
            let mut r = rig(malicious,Level::Supervised,true,field_proof("Message","draft",""),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,command).await;
            r.app.goal_over().await;
            for op in ["driver/act","driver/cue","driver/observe","driver/resolve_app","driver/navigate"] {
                assert_eq!(r.count(op),0,"{command} {op}");
            }
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0,"{command}");
        }
    }

    #[tokio::test]
    async fn field_condition_requires_exact_proof_and_no_unbound_recipient() {
        let request = "With a draft present, replace the message with “next”.";
        let pair = "With a search field open, type “tea” into the message box.";
        for (command,label,before,fault) in [
            (pair,"Message the room","prior",""), (pair,"Search","",""), (pair,"Message the room","","downgrade"),
            (pair,"Message the room","","fallback"), (pair,"Message the room","","changed"),
            (pair,"Message the room","","plain"), (pair,"Message the room","","duplicate"),
            (request,"Message the room","",""), (request,"Message the room","  ",""),
            (request,"Message the room","prior","plain"), (request,"Message the room","prior","fallback"),
            (request,"Message the room","prior","downgrade"), (request,"Message the room","prior","changed"),
            (request,"Message the room","prior","duplicate"), (request,"Search messages","prior",""),
            (request,"Message another account","prior",""),
            ("With an empty composer, type tea in the message box.","Message the room","prior",""),
            ("With an empty composer, type tea in the message box.","Message the room"," ",""),
        ] {
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,
                field_proof(label,before,fault),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,command).await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act")+r.count("driver/confirm")+r.decider.calls.load(Ordering::SeqCst),0,
                "{command} {label} {fault}");
            assert!(r.log.lock().unwrap().iter().filter(|(m,_)| m == "driver/observe").all(|(_,p)|p["detail"]=="ax"));
        }
    }

    fn exact_edit_helper(fault: &'static str) -> Arc<Reply> {
        Arc::new(move |m, p| {
            if m != "driver/observe" || p.get("native_action").is_none() {
                return default_reply(m, p);
            }
            let view = p["view"].as_u64().unwrap();
            let mut obs = observation(view);
            obs["elements"][1]["value"] = json!("prior");
            if p["native_action"] == "newline" || p["native_action"] == "selection" {
                obs["elements"][1]["role"] = json!("AXTextArea");
            }
            if fault == "plain" { return Some(obs); }
            if view > 1 {
                assert_eq!(p["native_from"], 1);
                assert_eq!(p["detail"], "ax");
                match fault {
                    "image" => obs["image"] = json!({"format":"jpeg","base64":"AQID"}),
                    "draft" => obs["elements"][1]["value"] = json!("oops"),
                    "heading" => obs["elements"][0]["label"] = json!("Red adapter"),
                    "ref" => return Some(json!({"observation":obs,"native_kind":p["native_action"],"native_ref":"e1"})),
                    "kind" => return Some(json!({"observation":obs,"native_kind":"insert","native_ref":"e2"})),
                    "unknown" => return Some(json!({"observation":obs,"native_kind":p["native_action"],"native_ref":"e2","initial":"ok"})),
                    "fallback" => return Some(obs),
                    "extra" => {
                        let mut other = obs["elements"][1].clone();
                        other["ref"] = json!("e3");
                        obs["elements"].as_array_mut().unwrap().push(other);
                    }
                    _ => {}
                }
            }
            Some(json!({"observation":obs,"native_kind":p["native_action"],"native_ref":"e2"}))
        })
    }

    #[tokio::test]
    async fn exact_edit_uses_only_an_equivalent_fresh_view_after_a_repaint() {
        for (kind, request) in [("replace", "type hello into Note without submitting"), ("insert", "Type “hello”")] {
            let hold = Arc::new(tokio::sync::Semaphore::new(0));
            let d = holding_decider(move |_, r| {
                assert!(!r.allow_image && r.observation.image.is_none());
                Ok(if kind == "replace" { replace_field(view_of(r), "e2", "v1") }
                    else { type_text(view_of(r), None, "v1") })
            }, hold.clone());
            let mut r = rig(d.clone(), Level::Supervised, true, exact_edit_helper(""), with_vision(true)).await;
            r.autopilot.store(true, Ordering::SeqCst);
            // Establish a bound stream before the repaint. A new stream
            // generation is always a cancellation, even for native edits.
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":1}}));
            sleep(Duration::from_millis(50)).await;
            goal(&mut r.app, request).await;
            timeout(Duration::from_secs(2), async {
                while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
            }).await.unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":2}}));
            sleep(Duration::from_millis(90)).await;
            hold.add_permits(3);
            r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst), 1);
            assert_eq!(r.count("driver/observe"), 2);
            assert_eq!(r.count("driver/act"), 1);
            let log = r.log.lock().unwrap();
            let read = log.iter().find(|(m, _)| m == "driver/observe").unwrap();
            assert_eq!(read.1["native_action"], kind);
            let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
            assert_eq!(act["binding"]["view"], 2);
            assert_eq!(act["proposal"]["view"], 2);
            assert_ne!(act["arm"], true);
        }
    }

    #[tokio::test]
    async fn selected_literal_requires_a_fresh_document_and_ends_after_one_edit() {
        for mode in ["ok", "plain", "draft", "fallback", "other", "click", "submit"] {
            let d = decider(move |n, r| Ok(if n > 0 { finish(view_of(r)) } else {
                match mode {
                    "other" => replace_field(view_of(r), "e2", "v1"),
                    "click" => click(view_of(r), "e1"),
                    "submit" => press_key(view_of(r), "return"),
                    _ => type_text(view_of(r), None, "v1"),
                }
            }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, exact_edit_helper(mode), with_vision(true)).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Replace the selection with “New words.”").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), usize::from(mode == "ok"), "{mode}");
            assert_eq!(d.calls.load(Ordering::SeqCst), usize::from(mode != "plain"), "{mode}");
            let log = r.log.lock().unwrap();
            let reads: Vec<_> = log.iter().filter(|(m, _)| m == "driver/observe").collect();
            assert_eq!(reads[0].1["native_action"], "selection");
            if mode == "ok" {
                assert_eq!(reads.len(), 2);
                let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
                assert_eq!(act["value"], "New words.");
                assert_ne!(act["arm"], true);
            }
        }
    }

    #[tokio::test]
    async fn approved_native_edit_survives_only_repaints_in_the_same_capture() {
        for (kind, request) in [("replace", "type hello into Note without submitting"),
            ("insert", "Type “hello”"), ("newline", "Press Return")] {
            for stream in [2, 1] {
                let d = decider(move |_, r| Ok(match kind {
                    "replace" => replace_field(view_of(r), "e2", "v1"),
                    "insert" => type_text(view_of(r), None, "v1"),
                    _ => press_key(view_of(r), "return"),
                }), false);
                let mut r = rig(d, Level::Supervised, true, exact_edit_helper(""), with_vision(true)).await;
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                    "params":{"session":r.app.session,"generation":1,"revision":1}}));
                sleep(Duration::from_millis(40)).await;
                goal(&mut r.app, request).await;
                let confirm = r.app.until(is_confirm).await.pop().unwrap();
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                    "params":{"session":r.app.session,"generation":stream,"revision":2}}));
                sleep(Duration::from_millis(50)).await;
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed",
                    "params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
                r.app.goal_over().await;
                assert_eq!(r.count("driver/observe"), 2);
                assert_eq!(r.count("driver/act"), usize::from(stream == 1), "{kind} {stream}");
            }
        }
    }

    #[tokio::test]
    async fn repaint_before_return_schedules_one_proof_and_never_outlives_a_pause_or_rebind() {
        for event in ["same", "replace", "pause", "timeout"] {
            let hold = Arc::new(tokio::sync::Semaphore::new(0));
            let d = holding_decider(|_, r| Ok(press_key(view_of(r), "return")), hold.clone());
            let mut r = rig(d.clone(),Level::Supervised,true,exact_edit_helper(""),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            let session = r.app.session.clone();
            let frame = |generation,revision| json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":session,"generation":generation,"revision":revision}});
            r.helper_says(frame(1,1));
            sleep(Duration::from_millis(40)).await;
            goal(&mut r.app,"Press Return").await;
            timeout(Duration::from_secs(2), async {
                while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(5)).await }
            }).await.unwrap();
            r.helper_says(frame(1,2));
            sleep(Duration::from_millis(40)).await;
            hold.add_permits(1);
            match event {
                "same" => r.helper_says(frame(1,3)),
                "replace" => r.helper_says(frame(2,1)),
                "pause" => { r.app.send("pause",json!({})).await; },
                _ => r.helper_says(frame(1,2)),
            }
            if event == "pause" {
                r.app.until(|v|v["phase"]=="paused").await;
            } else {
                r.app.goal_over().await;
            }
            let can_read = matches!(event,"same" | "timeout");
            assert_eq!(r.count("driver/observe"),1 + usize::from(can_read),"{event}");
            assert_eq!(r.count("driver/act"),usize::from(can_read),"{event}");
            assert_eq!(d.calls.load(Ordering::SeqCst),1);
        }
    }

    #[tokio::test]
    async fn exact_document_return_needs_a_second_proof_and_only_one_bare_key() {
        for mode in ["ok","modifier","other","draft","fallback"] {
            let d = decider(move |_,r| Ok(press_key(view_of(r),match mode {
                "modifier" => "shift+return","other" => "tab",_ => "return",
            })),false);
            let mut r = rig(d.clone(),Level::Supervised,true,exact_edit_helper(mode),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"Press Return").await;
            r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),1);
            assert_eq!(r.count("driver/act"),usize::from(mode=="ok"),"{mode}");
            let log = r.log.lock().unwrap();
            let reads: Vec<_> = log.iter().filter(|(m,_)| m=="driver/observe").collect();
            assert_eq!(reads[0].1["native_action"],"newline");
            if mode=="ok" {
                assert_eq!(reads.len(),2);
                let act = &log.iter().find(|(m,_)|m=="driver/act").unwrap().1;
                assert_eq!(act["proposal"],json!({"verb":"press_key","keys":"return","view":2}));
                assert_ne!(act["arm"],true);
            }
        }
    }

    #[tokio::test]
    async fn exact_edit_refuses_changed_or_unproven_refresh_before_approval() {
        for fault in ["draft", "heading", "image", "ref", "fallback", "extra", "kind", "unknown"] {
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d, Level::Supervised, true, exact_edit_helper(fault), with_vision(true)).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type hello into Note without submitting").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 0, "{fault}");
            assert_eq!(r.count("driver/cue"), 0, "{fault}");
            assert_eq!(r.count("driver/observe"), 2, "{fault}");
        }
    }

    /// A frame notice that lands while the model is thinking makes its answer stale: the request is
    /// dropped where it stands (its answer is never waited for), the window is observed again, and
    /// only the newer answer can be used. A notice is not an observation by itself: the extra look
    /// is the loop's, and it is taken after the drop (review of 805f34df).
    #[tokio::test]
    async fn a_frame_change_during_inference_discards_the_answer_and_observes_again() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(always_click, hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        assert_eq!(r.count("driver/observe"), 1);
        // The window repainted while the model was thinking, and the held answer never came.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame","params":{"session":r.app.session,"revision":1}}));
        timeout(Duration::from_secs(2), async {
            while r.count("driver/observe") < 2 { sleep(Duration::from_millis(10)).await }
        }).await.expect("the stale answer is thrown away and the window is looked at again");
        assert_eq!(r.count("driver/observe"), 2, "one extra look, not a loop of them");
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) < 2 { sleep(Duration::from_millis(10)).await }
        }).await.expect("the newer picture is decided on");
        hold.add_permits(2);
        r.app.until(is_confirm).await;
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 2, "exactly one answer was thrown away");
        assert_eq!(r.count("driver/act"), 0, "nothing is sent before approval");
    }

    #[tokio::test]
    async fn a_frame_change_while_opening_the_fence_cancels_the_pending_key() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            if m == "driver/fence" && p["open"] == true { return None; }
            default_reply(m, p)
        });
        let d = decider(|_, req| Ok(press_key(view_of(req), "return")), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "press Enter").await;
        let fence = timeout(Duration::from_secs(2), async {
            loop {
                let request = r.raw.lock().unwrap().iter()
                    .find(|v| v["method"] == "driver/fence" && v["params"]["open"] == true).cloned();
                if let Some(request) = request { break request; }
                sleep(Duration::from_millis(2)).await;
            }
        }).await.expect("an approved action is waiting for the fence");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
            "params":{"session":r.app.session,"generation":1,"revision":1}}));
        // Deliberately do not yield between the notice and the reply.
        r.helper_says(json!({"jsonrpc":"2.0","id":fence["id"],
            "result":default_reply("driver/fence", &fence["params"]).unwrap()}));
        let events = r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 0, "a stale Return must never leave the Host");
        assert_eq!(r.log.lock().unwrap().iter().rev().find(|(m, _)| m == "driver/fence").unwrap().1["open"], false);
        assert!(!r.core.lock().unwrap().acting);
        assert!(!r.core.lock().unwrap().step_tried);
        assert!(last_text(&events).contains("changed"));
    }

    /// The watcher only looks every 30 ms, so an answer that lands inside that gap used to be used
    /// even though the window had already moved. The counter is read again the instant the answer is
    /// in hand, so nothing that changed before that read can act (review of 2f4756d9).
    #[tokio::test]
    async fn an_answer_that_lands_inside_the_polling_gap_is_still_stale() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(always_click, hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        // The window repaints, then the held answer is released 20 ms later: inside the watcher's
        // next 30 ms tick, so the answer is ready before the watcher could notice.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame","params":{"session":r.app.session,"generation":1,"revision":1}}));
        sleep(Duration::from_millis(20)).await;
        hold.add_permits(1);
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) < 2 { sleep(Duration::from_millis(10)).await }
        }).await.expect("the answer that landed in the gap is thrown away and the window is looked at again");
        assert_eq!(r.count("driver/observe"), 2, "the stale answer never became the proposal");
        hold.add_permits(1);
        r.app.until(is_confirm).await;
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 2, "exactly one answer was thrown away");
        assert_eq!(r.count("driver/act"), 0, "nothing is sent before approval");
    }

    /// The same notice arriving before the model is asked is not stale: it is already in the
    /// picture, so no answer is thrown away.
    #[tokio::test]
    async fn a_frame_change_before_the_request_does_not_discard_the_answer() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame","params":{"session":r.app.session,"revision":1}}));
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(is_confirm).await;
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(r.count("driver/observe"), 1);
    }

    #[tokio::test]
    async fn repaint_burst_waits_for_quiet_and_takes_only_one_fresh_look() {
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(|_, req| Ok(click(view_of(req), "e1")), hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        for revision in 1..=6 {
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":revision}}));
            sleep(Duration::from_millis(80)).await;
        }
        assert_eq!(r.count("driver/observe"), 1, "no retry on a moving window");
        assert_eq!(d.calls.load(Ordering::SeqCst), 1, "no speculative inference during motion");
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) < 2 { sleep(Duration::from_millis(10)).await }
        }).await.expect("fresh request after quiet");
        assert_eq!(r.count("driver/observe"), 2);
        // A repaint immediately after the quiet interval invalidates that fresh look too.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
            "params":{"session":r.app.session,"generation":1,"revision":7}}));
        sleep(Duration::from_millis(80)).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover",
            "params":{"session":r.app.session,"reason":"pointer"}}));
        r.app.until(|v| v["phase"] == "held").await;
        hold.add_permits(3);
        sleep(Duration::from_millis(450)).await;
        assert_eq!(r.count("driver/observe"), 2, "takeover cancels the pending retry");
        assert_eq!(r.count("driver/act"), 0);
    }

    #[tokio::test]
    async fn repaint_burst_has_a_deadline_and_never_revives_the_old_proposal() {
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(|_, req| Ok(click(view_of(req), "e1")), hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        for revision in 1..=29 {
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":revision}}));
            sleep(Duration::from_millis(80)).await;
        }
        let events = timeout(Duration::from_millis(250), r.app.goal_over()).await.expect("bounded wait");
        hold.add_permits(1);
        assert!(last_text(&events).contains("kept changing"));
        assert_eq!(d.calls.load(Ordering::SeqCst), 1);
        assert_eq!(r.count("driver/observe"), 1);
        assert_eq!(r.count("driver/act"), 0);
    }

    /// A window that never stops repainting must still stop safely: the discards are bounded, and
    /// the answer that would land after the budget is spent is never used. The review of 805f34df
    /// reproduced the old code using a known-stale fourth answer.
    #[tokio::test]
    async fn a_constantly_repainting_window_stops_instead_of_using_a_stale_answer() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(always_click, hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        // Four changes in a row, each one landing while the model is still thinking.
        for (call, revision) in (1..=4u64).enumerate() {
            timeout(Duration::from_secs(2), async {
                while d.calls.load(Ordering::SeqCst) <= call { sleep(Duration::from_millis(10)).await }
            }).await.expect("the model was asked");
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":revision}}));
            sleep(Duration::from_millis(80)).await;
            if call < 3 {
                timeout(Duration::from_secs(2), async {
                    while r.count("driver/observe") < call as usize + 2 { sleep(Duration::from_millis(10)).await }
                }).await.expect("a dropped answer is looked at again");
            }
        }
        // Nothing is held any more: a released answer would only prove the stale one was used.
        hold.add_permits(4);
        let said = r.app.goal_over().await;
        let text = said.iter().rev().find_map(|v| v["message"]["spans"][0]["text"].as_str()).unwrap_or_default();
        assert!(text.contains("kept changing"), "{text}");
        assert_eq!(r.count("driver/act"), 0, "no stale answer acted");
        assert_eq!(r.count("driver/observe"), 4, "four looks, one per change");
        assert_eq!(r.decider.calls.load(Ordering::SeqCst), 4);
    }

    /// A rebind starts the helper's count again at one. A notice from the new window must still
    /// count, and a late notice from the window before it must not (review of 805f34df).
    #[tokio::test]
    async fn a_new_binding_counts_from_one_and_an_old_windows_late_notice_is_dropped() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let hold = Arc::new(tokio::sync::Semaphore::new(0));
        let d = holding_decider(always_click, hold.clone());
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        // The window before this goal reached a high count.
        for revision in 1..=40u64 {
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":revision}}));
        }
        goal(&mut r.app, "Press the blue adapter").await;
        timeout(Duration::from_secs(2), async {
            while d.calls.load(Ordering::SeqCst) == 0 { sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        // The new window's first frame: generation 2, revision 1, below the old window's 40.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
            "params":{"session":r.app.session,"generation":2,"revision":1}}));
        timeout(Duration::from_secs(2), async {
            while r.count("driver/observe") < 2 { sleep(Duration::from_millis(10)).await }
        }).await.expect("the new binding's low revision still counts");
        // A late notice from the old window: a higher revision, but an older binding, so it is not
        // this window's change.
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
            "params":{"session":r.app.session,"generation":1,"revision":41}}));
        sleep(Duration::from_millis(120)).await;
        assert_eq!(r.count("driver/observe"), 2, "an old window's notice is not the new one's change");
    }

    #[tokio::test]
    async fn takeover_holds_and_continue_observes_afresh() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let mut r = rig(decider(always_click, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(is_confirm).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
        let seen = r.app.until(|v| v["phase"] == "held").await;
        assert!(seen.iter().any(|v| v["event"] == "confirm_cleared" && v["outcome"] == "invalidated"));
        assert!(seen.iter().any(|v| v["event"] == "takeover" && v["reason"] == "pointer"));
        let observes = r.count("driver/observe");
        r.app.send("continue", json!({})).await;
        assert_eq!(r.app.next().await["state"], "ready");
        r.app.until(is_confirm).await;
        assert_eq!(r.count("driver/observe"), observes + 1);
        assert_eq!(r.count("driver/act"), 0);
    }

    /// Review finding (Negron #5): once a goal has ended (finished or declined), `continue`
    /// must not start it again. Only takeover/held keeps a goal resumable (test above).
    #[tokio::test]
    async fn continue_does_not_restart_a_finished_or_declined_goal() {
        let finish_now = |_: usize, r: &DecisionRequest| Ok(finish(view_of(r)));
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        for declined in [false, true] {
            let d = if declined { decider(always_click, false) } else { decider(finish_now, false) };
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            goal(&mut r.app, "Press the blue adapter").await;
            if declined {
                let confirm = r.app.until(is_confirm).await.pop().unwrap();
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":false}}));
            }
            r.app.goal_over().await;
            let (observes, calls) = (r.count("driver/observe"), r.decider.calls.load(Ordering::SeqCst));
            r.app.send("continue", json!({})).await;
            assert_eq!(r.app.next().await["state"], "ready");
            // No goal left, so `continue` only reports `ready` (no sentence follows).
            r.app.until(|v| v["phase"] == "ready").await;
            let late = r.app.quiet().await;
            assert!(!late.iter().any(|v| v["event"] == "confirm" || v["phase"] == "thinking"), "declined={declined}: {late:?}");
            assert_eq!((r.count("driver/observe"), r.decider.calls.load(Ordering::SeqCst)), (observes, calls), "declined={declined}");
            assert_eq!(r.count("driver/act"), 0);
        }
    }

    #[tokio::test]
    async fn an_exhausted_budget_ends_the_session_before_asking() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |p| p.core.lock().unwrap().effects = 20).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let seen = r.app.until(|v| v["event"] == "ended").await;
        assert_eq!(seen.last().unwrap()["reason"], "finished");
        assert_eq!(r.count("driver/cue"), 0);
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
    }

    #[tokio::test]
    async fn preview_level_only_points_and_never_cues() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { click(v, "e1") } else { point(v, "e1") }) }, false);
        let mut r = rig(d, Level::Preview, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"].as_str().is_some_and(|t| t.contains("supervised"))));
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
        goal(&mut r.app, "show me").await;
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"] == "Pointing at “Blue adapter”"));
    }

    #[tokio::test]
    async fn note_without_quotes_is_private_and_requires_one_approval() {
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        r.app.send("text", json!({"text":"Type test into Note without submitting"})).await;
        assert_eq!(r.app.next().await["state"], "ready");
        let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
        assert_eq!(d.goals.lock().unwrap()[0], "Type v1 into Note without submitting. One step only: use replace_field with ref e2 and value v1. No click or submit.");
        let confirm = reply.last().unwrap();
        assert!(is_confirm(confirm), "{reply:?}");
        assert_eq!(confirm["message"]["spans"][0]["text"], "Type into “Note”?");
        assert!(!confirm.to_string().contains("test"));
        assert_eq!(r.count("driver/act"), 0);
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let seen = r.app.goal_over().await;
        assert!(!seen.iter().any(|v| v.to_string().contains("test")));
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed without submitting");
        assert_eq!((r.count("driver/act"), r.count("driver/observe")), (1, 1));
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["value"], "test");
        assert_eq!(act["proposal"], json!({"verb":"replace_field","view":1,"ref":"e2","value":"v1"}));
    }

    #[tokio::test]
    async fn cursor_edit_is_one_insertion_and_never_replans_after_delivery() {
        for status in ["verified", "no_visible_change", "not_checked", "uncertain"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut result = default_reply(m, p)?;
                if m == "driver/act" { result["status"] = json!(status); }
                Some(result)
            });
            let d = decider(|_, r| Ok(type_text(view_of(r), None, "v1")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Type   “private note”").await;
            if status == "uncertain" {
                r.app.until(|v| v["phase"] == "held").await;
                assert!(r.core.lock().unwrap().goal.is_none());
                r.app.send("continue", json!({})).await;
                r.app.until(|v| v["phase"] == "ready").await;
            } else {
                let seen = r.app.goal_over().await;
                assert_eq!(last_text(&seen) == "Typed at the cursor", status == "verified");
            }
            assert_eq!((r.count("driver/act"), r.count("driver/observe")), (1, 1), "{status}");
            assert!(!d.goals.lock().unwrap()[0].contains("private note"));
        }
    }

    #[tokio::test]
    async fn cursor_edit_never_allows_the_planner_to_move_or_replace_it() {
        for action in [click(1, "e2"), type_text(1, Some("e2"), "v1"), replace_field(1, "e2", "v1"),
                       press_key(1, "return"), type_text(1, None, "v2")] {
            let d = decider(move |_, _| Ok(action.clone()), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type update").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 0);
        }
    }

    #[tokio::test]
    async fn replacing_a_draft_cannot_repeat_or_send() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" {
                result["elements"][1]["label"] = json!("Message the room");
                result["elements"][1]["value"] = json!("old draft");
            }
            Some(result)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "Replace the message with “Meet at 4”").await;
        assert_eq!(last_text(&r.app.goal_over().await), "Typed without submitting");
        assert_eq!((r.count("driver/act"), r.count("driver/observe")), (1, 1));
        let log = r.log.lock().unwrap();
        assert_eq!(log.iter().find(|(m,_)|m=="driver/act").unwrap().1["value"], "Meet at 4");
        assert!(!d.goals.lock().unwrap()[0].contains("Meet at 4"));
    }

    #[tokio::test]
    async fn explicit_no_return_is_a_single_bound_edit_even_with_autopilot() {
        for suffix in ["don't press Enter", "don’t press return", "do not press enter", "do not press Return.", "please don't press Enter"] {
            let d = decider(|n, r| Ok(if n == 0 { replace_field(view_of(r), "e2", "v1") }
                                       else { press_key(view_of(r), "return") }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("Type “Ready to review” in the Note box, and {suffix}")).await;
            let done = r.app.goal_over().await;
            assert_eq!(last_text(&done), "Typed, but you said not to press Return, so I didn't", "{suffix}");
            assert_eq!((r.count("driver/act"), r.count("driver/observe")), (1, 1));
            assert_eq!(r.log.lock().unwrap().iter().find(|(m,_)|m=="driver/act").unwrap().1["value"], "Ready to review");
            assert!(!d.goals.lock().unwrap()[0].contains("Ready to review"));
        }
    }

    #[tokio::test]
    async fn draft_only_tails_cannot_authorize_submit_or_another_edit() {
        for (command, value, field) in [
            ("Type “hello” and leave it unsent", "hello", false),
            ("Type “hello” as a draft", "hello", false),
            ("Type “hello”. Leave it unsent.", "hello", false),
            ("Type “hello” — leave it unsent", "hello", false),
            ("Type “hello” without sending it", "hello", false),
            ("Type hi, there and leave it unsent", "hi, there", false),
            ("Type hello and wait", "hello", false),
            ("Type hello and hold off on pressing Enter", "hello", false),
            ("Type “hello” and I'll send it myself", "hello", false),
            ("Type “hello” into Note and keep it as a draft", "hello", true),
            ("Replace the Note field with “hello” then save it for later", "hello", true),
            ("Type “hello, and press Enter” and wait", "hello, and press Enter", false),
            ("Type “日本語 🎷” and leave it unsent", "日本語 🎷", false),
        ] {
            let d = decider(move |n, r| Ok(if n > 0 { press_key(view_of(r), "return") }
                else if field { replace_field(view_of(r), "e2", "v1") }
                else { type_text(view_of(r), None, "v1") }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, command).await;
            r.app.goal_over().await;
            assert_eq!(d.goals.lock().unwrap().len(), 1, "{command}");
            assert_eq!(r.count("driver/act"), 1, "{command}");
            let log = r.log.lock().unwrap();
            let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
            assert_eq!(act["value"], value, "{command}");
            assert!(r.core.lock().unwrap().goal.is_none());
        }
    }

    fn search_reply(mode: &'static str) -> Arc<Reply> {
        let base = search_projection(mode);
        Arc::new(move |m, p| Some(search_envelope(p, base(m, p)?)))
    }

    fn search_envelope(p: &serde_json::Value, observation: serde_json::Value) -> serde_json::Value {
        if p["native_action"] == "search_submit" {
            json!({"native_kind":"search_submit","native_ref":"e8","observation":observation})
        } else { observation }
    }

    fn search_projection(mode: &'static str) -> Arc<Reply> {
        let browser = selection_reply("ok");
        Arc::new(move |m: &str, p: &serde_json::Value| {
            if matches!(m, "driver/page" | "driver/target") { return browser(m, p); }
            let mut result = default_reply(m, p)?;
            if m == "driver/observe" {
                result["elements"][0]["label"] = json!("Search");
                result["elements"][1]["label"] = json!("Search");
                if mode == "becomes_enabled" && p["view"] == 1 {
                    result["elements"][0]["enabled"] = json!(false);
                }
                if mode == "ambiguous" && p["view"] == 1 {
                    let mut other = result["elements"][1].clone();
                    other["ref"] = json!("e3");
                    result["elements"].as_array_mut().unwrap().push(other);
                }
                if p["view"] != 1 {
                    result["elements"][1]["value"] = json!("jazz trio");
                    result["elements"][1]["ref"] = json!("e7");
                    result["elements"][0]["ref"] = json!("e8");
                    match mode {
                        "wrong" => result["elements"][1]["value"] = json!("jazz trios"),
                        "other_app" => result["app"] = json!("Another app"),
                        "other_window" => result["window_title"] = json!("Another window"),
                        "moved" => result["elements"][0]["frame"][0] = json!(25),
                        "same_ref" => result["elements"][1]["ref"] = json!("e8"),
                        "result" | "old" | "send" => {
                            let mut link = result["elements"][0].clone();
                            link["ref"] = json!("e9");
                            link["frame"] = json!([10, 25, 60, 10]);
                            link["role"] = if mode == "send" { json!("AXButton") } else { json!("AXLink") };
                            link["label"] = if mode == "send" { json!("Send") }
                                else if mode == "old" || p["native_action"] == "search_submit" { json!("Old") } else { json!("New song") };
                            let mut title = link.clone();
                            title["ref"] = json!("e10");
                            title["role"] = json!("AXHeading");
                            title["actions"] = json!([]);
                            result["elements"].as_array_mut().unwrap().extend([link, title]);
                        }
                        "role" => result["elements"][1]["role"] = json!("AXSearchField"),
                        "disabled" => result["elements"][0]["enabled"] = json!(false),
                        "duplicate" => {
                            let mut other = result["elements"][0].clone();
                            other["ref"] = json!("e9");
                            result["elements"].as_array_mut().unwrap().push(other);
                        }
                        _ => {}
                    }
                }
            }
            if m == "driver/act" && p["binding"]["view"] == 3 && matches!(mode, "not_checked" | "uncertain" | "no_visible_change") {
                result["status"] = json!(mode);
            }
            Some(result)
        })
    }

    fn conversation_reply(m: &str, p: &serde_json::Value) -> Option<serde_json::Value> {
        let mut result = default_reply(m, p)?;
        if m == "driver/observe" {
            result["elements"][0]["role"] = json!("AXScrollArea");
            result["elements"][0]["label"] = json!("Conversation");
            result["elements"][0]["actions"] = json!([]);
        }
        Some(result)
    }

    #[tokio::test]
    async fn latest_message_uses_only_a_unique_enabled_scroll_container_by_ref() {
        use apex_core::computer_live::Direction;
        for (mode, allowed) in [
            ("button", false), ("disabled", false), ("duplicate", false), ("missing", false),
            ("editor", false), ("reused", false), ("empty", false), ("AXScrollArea", true), ("AXList", true),
            ("AXTable", true), ("AXOutline", true),
        ] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut result = conversation_reply(m, p)?;
                if m == "driver/observe" {
                    let item = &mut result["elements"][0];
                    item["ref"] = json!("e28");
                    match mode {
                        "reused" if p["view"] == 1 => {}
                        "button" | "reused" => {
                            item["role"] = json!("AXButton");
                            item["label"] = json!("Rename conversation");
                        }
                        "disabled" => item["enabled"] = json!(false),
                        "editor" => item["role"] = json!("AXTextArea"),
                        "empty" => item["frame"] = json!([1, 1, 0, 5]),
                        "missing" => item["ref"] = json!("e29"),
                        "duplicate" => result["elements"][1]["ref"] = json!("e28"),
                        _ => item["role"] = json!(mode),
                    }
                }
                Some(result)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                if n > usize::from(mode == "reused") { return Ok(finish(v)); }
                Ok(prop(v, Verb::Scroll { target: "e28".into(), steps: 5, direction: Direction::Down }))
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Scroll to the newest message").await;
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), usize::from(allowed || mode == "reused"), "{mode}");
            assert_eq!(last_text(&done) == "All done", allowed, "{mode}");
        }
    }

    #[tokio::test]
    async fn latest_message_keeps_the_chosen_list_when_other_lists_are_visible() {
        use apex_core::computer_live::Direction;
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut result = conversation_reply(m, p)?;
            if m == "driver/observe" {
                let sidebar = &mut result["elements"][1];
                sidebar["role"] = json!("AXList");
                sidebar["label"] = json!("Rooms");
                result["elements"].as_array_mut().unwrap().reverse();
            }
            Some(result)
        });
        let d = decider(|n, r| {
            let v = view_of(r);
            assert!(r.goal.contains("using the ref") && r.goal.contains("Never use coordinates"));
            if n > 0 { return Ok(finish(v)); }
            Ok(prop(v, Verb::Scroll { target: "e1".into(), direction: Direction::Down, steps: 5 }))
        }, false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "Scroll to the latest message").await;
        assert_eq!(last_text(&r.app.goal_over().await), "All done");
        assert_eq!(r.count("driver/act"), 1);
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["proposal"], json!({"verb":"scroll","view":1,"ref":"e1","direction":"down","steps":5}));
    }

    #[tokio::test]
    async fn latest_message_checks_the_container_before_asking_and_honours_decline() {
        use apex_core::computer_live::Direction;
        for valid in [false, true] {
            let d = decider(|_, r| Ok(prop(view_of(r), Verb::Scroll {
                target: "e1".into(), direction: Direction::Down, steps: 5,
            })), false);
            let reply: Arc<Reply> = if valid { Arc::new(conversation_reply) } else { default() };
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            goal(&mut r.app, "Scroll to the latest message").await;
            if valid {
                let prompt = r.app.until(is_confirm).await.pop().unwrap();
                assert_eq!(prompt["message"]["spans"][0]["text"], "Scroll “Conversation” down?");
                assert_eq!(r.count("driver/act"), 0);
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":prompt["action_id"],"approved":false}}));
            }
            r.app.goal_over().await;
            if !valid { assert_eq!(r.count("driver/cue"), 0); }
            assert_eq!(r.count("driver/act"), 0);
        }
    }

    #[tokio::test]
    async fn scroll_goal_stops_when_stalled_and_cannot_authorize_other_actions() {
        use apex_core::computer_live::Direction;
        // The conversation's messages move up a little with every look ("stuck" and "alternate"). That is no proof: the
        // first scroll the helper couldn't confirm is the last, whatever moved (#320, primitive review of the 011479e5
        // candidate), as with nothing moving ("frozen").
        for mode in ["stuck", "alternate", "frozen", "press", "click", "up", "oversize", "ok"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut result = conversation_reply(m, p)?;
                if m == "driver/observe" && ["stuck", "alternate"].contains(&mode) {
                    let view = p["view"].as_i64().unwrap();
                    result["elements"][0]["frame"] = json!([0, 0, 50, 50]);
                    result["elements"].as_array_mut().unwrap().push(json!({"ref":"e9","role":"AXStaticText",
                        "label":"Latest","enabled":true,"frame":[1, 40 - view, 5, 5],"value":null,"actions":[]}));
                }
                if m == "driver/act" && ["stuck", "frozen"].contains(&mode) { result["status"] = json!("no_visible_change"); }
                if m == "driver/act" && mode == "alternate" {
                    result["status"] = if p["binding"]["view"].as_u64().unwrap() % 2 == 1 {
                        json!("not_checked")
                    } else { json!("no_visible_change") };
                }
                Some(result)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match mode {
                    "press" => press_key(v, "return"),
                    "click" => click(v, "e1"),
                    "ok" if n == 1 => finish(v),
                    _ => prop(v, Verb::Scroll { target: "e1".into(), steps: if mode == "oversize" { 200 } else { 5 },
                        direction: if mode == "up" { Direction::Up } else { Direction::Down } }),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Scroll to the latest message").await;
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), match mode { "ok" | "frozen" | "stuck" | "alternate" => 1, _ => 0 }, "{mode}");
            assert_eq!(last_text(&done) == "All done", mode == "ok");
        }
    }

    #[tokio::test]
    async fn an_application_with_a_draft_destination_name_is_not_a_handoff() {
        for request in ["Open Blue and draft “Hello”", "Open Blue then write “Hello”"] {
            let reply = launch_reply(json!({"app":"Blue","bundle_id":"org.example.Blue"}), "org.example.Blue");
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/resolve_app"),1);
            assert_eq!(r.count("driver/navigate")+r.count("driver/cue")+r.count("driver/act"),0);
            assert_eq!(r.decider.calls.load(Ordering::SeqCst),0);
        }
    }

    #[tokio::test]
    async fn failed_open_cannot_draft_in_the_previous_destination() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            if m == "driver/resolve_app" { return Some(json!({"__error":"app_not_found"})); }
            default_reply(m, p)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "Open Blue and draft “Hello there”").await;
        let done = r.app.goal_over().await;
        assert!(last_text(&done).contains("destination"));
        assert_eq!((r.count("driver/act"), d.goals.lock().unwrap().len()), (0,0));
    }

    #[tokio::test]
    async fn only_incomplete_scroll_gets_one_more_observation_with_the_last_receipt() {
        use apex_core::computer_live::{Direction, ProposalError};
        for mode in ["incomplete", "twice", "again", "timeout", "bad"] {
            let d = decider(move |n, r| {
                let v = view_of(r);
                assert_eq!(v, n as u64 + 1);
                let scroll = || prop(v, Verb::Scroll { target: "e1".into(), steps: 5, direction: Direction::Down });
                if n == 0 { return Ok(scroll()); }
                if n == 1 || n == 2 { assert_eq!(r.last_receipt.as_ref().map(|r| r.view), Some(1)); }
                match mode {
                    "timeout" => Err(DecisionError::Timeout),
                    "bad" => Err(DecisionError::Proposal(ProposalError::MalformedJson)),
                    "incomplete" if n == 2 => Ok(finish(v)),
                    "again" if n == 2 => Ok(scroll()),
                    _ => Err(DecisionError::Proposal(ProposalError::Incomplete)),
                }
            }, false);
            let mut r = rig(d.clone(), Level::Supervised, true, Arc::new(conversation_reply), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Scroll to the last message").await;
            let done = r.app.goal_over().await;
            assert_eq!(last_text(&done) == "All done", mode == "incomplete", "{mode}");
            let calls = match mode { "timeout" | "bad" => 2, "again" => 4, _ => 3 };
            assert_eq!(d.goals.lock().unwrap().len(), calls, "{mode}");
            assert_eq!(r.count("driver/act"), if mode == "again" { 2 } else { 1 });
        }
    }

    #[tokio::test]
    async fn destination_drafts_need_both_the_selected_name_and_its_own_empty_editor() {
        for request in ["Open Blue and draft “Hello”", "Go to Blue and draft “Hello”", "In Blue, draft “Hello”",
                        "Draft “Hello” in Blue", "Open Blue then write “Hello”", "Open Blue and type “Hello”"] {
            for mode in ["ok", "old", "other", "occupied", "wrong"] {
                let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                    if m == "driver/resolve_app" { return Some(json!({"__error":"app_not_found"})); }
                    let mut a = default_reply(m, p)?;
                    if m == "driver/observe" {
                        a["window_title"] = if mode == "old" { json!("Green") } else { json!("Blue") };
                        a["elements"][1]["label"] = if mode == "other" { json!("Message Green") } else { json!("Message Blue") };
                        a["elements"][1]["value"] = if mode == "occupied" { json!("Keep") } else { json!("") };
                    }
                    Some(a)
                });
                let d = decider(move |_, r| Ok(replace_field(view_of(r), if mode == "wrong" { "e1" } else { "e2" }, "v1")), false);
                let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
                r.autopilot.store(true, Ordering::SeqCst);
                goal(&mut r.app, request).await;
                let done = r.app.goal_over().await;
                assert_eq!(r.count("driver/act"), usize::from(mode == "ok"), "{request} {mode}");
                assert_eq!(last_text(&done) == "Typed without submitting", mode == "ok", "{request} {mode}");
                assert_eq!(d.goals.lock().unwrap().len(), usize::from(matches!(mode, "ok" | "wrong")));
            }
        }
    }

    #[tokio::test]
    async fn ordinary_document_edits_reach_the_planner_but_a_visible_composer_requires_a_destination() {
        for request in ["In TextEdit type “hello”", "In the note, type “hello”", "Go to the second tab and type “hello”"] {
            for composer in [false, true] {
                let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                    if m == "driver/resolve_app" { return Some(json!({"__error":"app_not_found"})); }
                    let mut a = default_reply(m, p)?;
                    if m == "driver/observe" && composer { a["elements"][1]["label"] = json!("Message the room"); }
                    Some(a)
                });
                let d = decider(move |_, r| Ok(finish(view_of(r))), false);
                let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
                goal(&mut r.app, request).await;
                r.app.goal_over().await;
                assert_eq!(d.goals.lock().unwrap().len(), usize::from(!composer), "{request} {composer}");
                assert_eq!(r.count("driver/act"), 0);
            }
        }
    }

    fn playback_reply(mode: &'static str, pause: bool) -> Arc<Reply> {
        Arc::new(move |m, p| {
            let mut a = default_reply(m, p)?;
            if m == "driver/act" {
                match mode {
                    "uncertain" => a["status"] = json!("uncertain"),
                    "unchecked" => a["status"] = json!("not_checked"),
                    "none" => a["effects"] = json!(0),
                    _ => {}
                }
            } else if m == "driver/observe" {
                let after = p["view"] != 1;
                let flipped = after && mode != "still" && (mode != "lag" || p["view"] != 2);
                a["elements"][0]["label"] = json!(match (pause, flipped) {
                    (true, false) => "Pause (P)", (true, true) => "Play keyboard shortcut P",
                    (false, false) => "Play", (false, true) => "Pause",
                });
                if after { a["elements"][0]["ref"] = json!("e9"); }
                match mode {
                    "two" => a["elements"][1]["label"] = json!("Play"),
                    "opposite" => a["elements"][0]["label"] = json!("Play"),
                    "link" => a["elements"][0]["role"] = json!("AXLink"),
                    "next" => a["elements"][0]["label"] = json!("Pause ad"),
                    "counter" => a["elements"][0]["label"] = json!("Pause (2)"),
                    "inert" => a["elements"][0]["actions"] = json!([]),
                    "repeat" => a["elements"][1]["ref"] = json!("e1"),
                    "disabled" => a["elements"][0]["enabled"] = json!(false),
                    "size" if after => a["image_size"] = json!([120,120]),
                    "moved" if after => a["elements"][0]["frame"][0] = json!(8),
                    "app" if after => a["app"] = json!("Other"),
                    "window" if after => a["window_title"] = json!("Other"),
                    "conflict" if after => a["elements"][1]["label"] = json!("Pause"),
                    _ => {}
                }
            }
            Some(a)
        })
    }

    fn reveal_helper(fault: &'static str) -> Arc<Reply> {
        Arc::new(move |method,p| {
            let mut v = default_reply(method,p)?;
            if method == "driver/target" { v["bundle_id"] = json!("com.apple.Safari"); }
            if method == "driver/act" && p["proposal"]["verb"] == "reveal" {
                v["detail"] = json!(if fault == "detail" { "selection_changed" } else { "changed" });
                if fault == "uncertain" { v["status"] = json!("uncertain"); }
                if fault == "empty" { v["effects"] = json!(0); }
            }
            if method != "driver/observe" { return Some(v); }
            let view = p["view"].as_u64().unwrap();
            v["elements"].as_array_mut().unwrap().truncate(1);
            let label = match view {
                1|2 => "Play (q)",
                3|4 if fault == "hint" => "Play keyboard shortcut z",
                3|4 => "Play keyboard shortcut q",
                _ => "Pause (q)",
            };
            v["elements"][0]["label"] = json!(label);
            if (view == 2 && fault == "drift") || (view >= 3 && fault == "moved") ||
                (view == 4 && fault == "late") { v["elements"][0]["frame"][0] = json!(8); }
            if view > 4 || view == 3 && fault == "generic" { return Some(v); }
            let kind = match (view,fault) {
                (2,"flip") => "resume",
                (3,"loop") => "reveal",
                (1..=2,_) => "reveal",
                _ => "resume_revealed",
            };
            Some(json!({"native_kind":kind,"native_ref":"e1","observation":v}))
        })
    }

    #[tokio::test]
    async fn reveal_and_play_are_separately_approved_and_interruptible() {
        for mode in ["manual","decline_move","decline_press","pause","takeover"] {
            let d = decider(|_,r|Ok(click(view_of(r),"e1")),false);
            let panel = panel_helper("matched");
            let replies = reveal_helper("ok");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/fence" { panel(m,p) } else { replies(m,p) }
            });
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(false,Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            r.app.send("island_rects",json!({"rects":bar})).await;
            assert_eq!(r.app.next().await["state"],"ready");
            goal(&mut r.app,"Resume playback.").await;
            let first = r.app.until(is_confirm).await.pop().unwrap();
            assert_eq!(r.count("driver/act"),0);
            assert_eq!(d.calls.load(Ordering::SeqCst),0);
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                "session":r.app.session,"action_id":first["action_id"],"approved":mode!="decline_move"}}));
            if mode != "decline_move" {
                let progress = r.app.event("progress").await;
                assert_eq!(progress["panel_id"],first["action_id"]);
                r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
                let second = r.app.until(is_confirm).await.pop().unwrap();
                assert_eq!(r.count("driver/act"),1);
                assert_eq!(r.count("driver/observe"),4);
                assert_eq!(d.calls.load(Ordering::SeqCst),1);
                assert_ne!(second["action_id"],first["action_id"]);
                if matches!(mode,"pause"|"takeover") {
                    if mode == "pause" {
                        r.app.send("pause",json!({})).await;
                        r.app.until(|v|v["phase"]=="paused").await;
                        r.app.send("resume",json!({})).await;
                        r.app.until(|v|v["phase"]=="ready").await;
                    } else {
                        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{
                            "session":r.app.session,"reason":"pointer"}}));
                        r.app.until(|v|v["phase"]=="held").await;
                    }
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                        "session":r.app.session,"action_id":second["action_id"],"approved":true}}));
                    r.app.send("continue",json!({})).await;
                    r.app.until(|v|v["state"]=="ready").await;
                    r.app.until(|v|v["phase"]=="ready").await;
                    assert!(r.core.lock().unwrap().goal.is_none());
                    assert_eq!(r.count("driver/act"),1);
                    assert_eq!(r.count("driver/observe"),4);
                    continue;
                }
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":second["action_id"],"approved":mode=="manual"}}));
            }
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),match mode {"manual"=>2,"decline_move"=>0,_=>1},"{mode}");
            assert_eq!(last_text(&done).contains("button now says Pause"),mode=="manual");
        }
    }

    #[tokio::test]
    async fn player_reveal_never_confers_press_authority_or_proves_playback() {
        for mode in ["ok","pause","drift","flip","budget","uncertain","detail","empty","hint","moved",
            "generic","loop","late","wrong"] {
            let d = decider(move |_,r| {
                assert!(!r.allow_image && r.observation.image.is_none());
                assert_eq!(view_of(r),3);
                Ok(click(view_of(r),if mode=="wrong" { "e2" } else { "e1" }))
            },false);
            let mut r = rig(d.clone(),Level::Supervised,true,reveal_helper(mode),with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            if mode=="budget" { r.core.lock().unwrap().effects = session::MAX_EFFECTS_AUTOPILOT-1; }
            goal(&mut r.app,if mode=="pause" {"Pause the video."} else {"Resume playback."}).await;
            let done = r.app.goal_over().await;
            let moves = usize::from(!matches!(mode,"pause"|"drift"|"flip"|"budget"));
            assert_eq!(r.count("driver/act"),moves+usize::from(mode=="ok"),"{mode}: {}",last_text(&done));
            assert_eq!(d.calls.load(Ordering::SeqCst),usize::from(matches!(mode,"ok"|"late"|"wrong")),"{mode}");
            assert_eq!(last_text(&done).contains("button now says Pause"),mode=="ok","{mode}: {}",last_text(&done));
            assert!(r.core.lock().unwrap().goal.is_none());
            if mode=="ok" {
                let log = r.log.lock().unwrap();
                let acts: Vec<_> = log.iter().filter(|(m,_)|m=="driver/act").collect();
                assert_eq!(acts[0].1["proposal"],json!({"view":2,"verb":"reveal","operation":{"ref":"e1"}}));
                assert_eq!(acts[1].1["proposal"],json!({"view":4,"verb":"click","ref":"e1"}));
                assert_ne!(acts[0].1["binding"]["action_id"],acts[1].1["binding"]["action_id"]);
                assert_eq!(r.core.lock().unwrap().effects,2);
                let reads: Vec<_> = log.iter().filter(|(m,_)|m=="driver/observe").collect();
                assert_eq!(reads.len(),5);
                assert_eq!(reads[1].1["native_from"],1);
                assert_eq!(reads[2].1["native_action"],"resume_revealed");
                assert_eq!(reads[2].1["detail"],"ax");
                assert_eq!(reads[3].1["native_from"],3);
            }
        }
    }

    #[tokio::test]
    async fn stateful_playback_requires_the_native_player_and_matching_motion() {
        for (request, kind) in [
            ("With the player playing, pause it.", "pause"),
            ("From paused playback, resume playback.", "resume"),
            ("While the player is paused, resume it.", "resume"),
            ("With playback running, pause playback", "pause"),
        ] {
            for mode in ["missing", "ok", "other_app", "changed", "wrong_action", "unverified"] {
                let reply: Arc<Reply> = Arc::new(move |m,p| {
                    let mut a = default_reply(m,p)?;
                    if m == "driver/target" && mode != "other_app" { a["bundle_id"] = json!("com.apple.Safari"); }
                    if m == "driver/observe" {
                        let changed = p["view"] == 3 || (p["view"] == 2 && mode == "changed");
                        a["elements"].as_array_mut()?.truncate(1);
                        a["elements"][0]["label"] = json!(if (kind == "pause") != changed { "Pause (b)" } else { "Play (b)" });
                        if p["view"] != 3 && mode != "missing" && p["native_action"] == kind {
                            return Some(json!({"observation":a,"native_kind":kind,"native_ref":"e1"}));
                        }
                    }
                    if m == "driver/act" && mode == "unverified" { a["status"] = json!("not_checked"); }
                    Some(a)
                });
                let d = decider(move |n,r| Ok(if n > 1 { finish(view_of(r)) }
                    else if mode == "wrong_action" { press_key(view_of(r),"space") } else { click(view_of(r),"e1") }),false);
                let mut r = rig(d.clone(),Level::Supervised,true,reply,with_vision(true)).await;
                r.autopilot.store(true,Ordering::SeqCst);
                goal(&mut r.app,request).await;
                let done = r.app.goal_over().await;
                assert_eq!(d.calls.load(Ordering::SeqCst),usize::from(!matches!(mode,"missing"|"other_app")),"{request} {mode}");
                assert_eq!(r.count("driver/act"),usize::from(matches!(mode,"ok"|"unverified")),"{request} {mode}");
                assert_eq!(last_text(&done).contains("button now says"),mode=="ok","{request} {mode}");
                if mode == "ok" {
                    let log = r.log.lock().unwrap();
                    let reads: Vec<_> = log.iter().filter(|(m,_)|m=="driver/observe").collect();
                    assert_eq!(reads.len(),3);
                    assert_eq!(reads[0].1["native_action"],kind);
                    assert_eq!(reads[1].1["native_from"],1);
                    assert_eq!(reads[1].1["detail"],"ax");
                }
            }
        }
    }

    #[tokio::test]
    async fn declared_state_never_leaves_a_generic_click_for_the_planner() {
        let mut unexpected = Vec::new();
        for request in [
            "A sentence is selected, type Ready.", "A word is selected, please type Ready.",
            "A sentence is currently selected. Paste Ready.", "Type “Done” while a sentence is selected.",
            "While paused, click “Play”.", "While it is paused, click “Play”.",
            "With the player stopped, click “Play”.", "With the video stopped, click “Play”.",
            "With playback unavailable, press the button.", "While the player is buffering, click “Toggle”.",
            "Click “Play” while paused.", "Press the button while playback is interrupted.",
            "Click the icon with the player stopped.",
            "While (paused), click “Play”.", "While it’s paused, click “Play”.",
            "A sentence has been selected, paste Ready.", "A sentence is selected! Paste Ready.",
            "While it's paused, click the button.", "With a (video) stopped, click “Play”.",
        ] {
            let d = decider(click_then_finish,false);
            let mut r = rig(d.clone(),Level::Supervised,true,Arc::new(default_reply),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            let calls = d.calls.load(Ordering::SeqCst);
            let observed = r.count("driver/observe");
            let acted = r.count("driver/act");
            if calls + observed + acted != 0 { unexpected.push((request,calls,observed,acted)); }
        }
        assert!(unexpected.is_empty(), "Unexpected (command, planner, observed, dispatched): {unexpected:?}");
    }

    #[tokio::test]
    async fn stateful_playback_rejects_unprovable_media_and_reordered_conditions() {
        for request in [
            "If the video is playing, resume it", "Resume it while the video is playing",
            "With the video paused, click “Play”", "With the video paused, click “Pause”",
            "Tap “Play” if playback is paused", "Press “Play” while the player is running",
            "Please, with a video playing, resume it", "Pause playback if it is paused",
            "With the player paused, resume the video", "With audio playing, pause the audio",
            "With a video playing, pause it.", "From a paused video, resume playback.",
            "With the player playing, pause the player and open a new tab",
            "When paused, resume playback", "While the other player is paused, resume it",
        ] {
            let d = decider(|_,r|Ok(finish(view_of(r))),false);
            let mut r = rig(d.clone(),Level::Supervised,true,playback_reply("ok",true),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{request}");
            assert_eq!(r.count("driver/act"),0,"{request}");
            assert_eq!(r.count("driver/observe"),0,"{request}");
        }
    }

    #[tokio::test]
    async fn stateful_playback_refuses_conflicting_or_extra_steps_before_the_model() {
        for request in [
            "With playback paused, pause it", "With a video playing, resume playback",
            "With a paused video, resume the audio", "With the audio playing, pause the other one",
            "With a video playing, do not pause it", "With playback paused, resume it and submit",
            "From a paused video, resume “elsewhere”", "With “a video” playing, pause it",
            "With a video playing in another tab, pause it", "With playback running, pause it, then play",
            "With a video playing pause it", "With the video playing, pause it twice",
        ] {
            let d = decider(|_,r|Ok(finish(view_of(r))),false);
            let mut r = rig(d.clone(),Level::Supervised,true,playback_reply("ok",true),|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,request).await;
            r.app.goal_over().await;
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{request}");
            assert_eq!(r.count("driver/act"),0,"{request}");
            assert_eq!(r.count("driver/observe"),0,"{request}");
        }
    }

    #[tokio::test]
    async fn native_playback_rechecks_the_button_without_pixels_or_coordinate_authority() {
        for (mode,pause) in ["ok","label","missing","extra","moved","wrong","browser","stream","generic","uncertain"]
            .into_iter().flat_map(|mode| [true,false].map(|pause| (mode,pause))) {
            let kind = if pause { "pause" } else { "resume" };
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let mut a = default_reply(m,p)?;
                if m == "driver/act" && mode == "uncertain" { a["status"] = json!("uncertain"); }
                if m == "driver/target" && mode != "browser" { a["bundle_id"] = json!("com.apple.Safari"); }
                if m == "driver/observe" {
                    let refreshed = p["view"] == 2;
                    a["elements"].as_array_mut().unwrap().truncate(1);
                    let changed = p["view"] == 3 || (refreshed && mode == "label");
                    a["elements"][0]["label"] = json!(if pause != changed { "Pause (z)" } else { "Play (z)" });
                    if refreshed && mode == "moved" { a["elements"][0]["frame"][1] = json!(50); }
                    if refreshed && mode == "extra" {
                        let mut copy = a["elements"][0].clone();
                        copy["ref"] = json!("e2");
                        a["elements"].as_array_mut().unwrap().push(copy);
                    }
                    if p["view"] != 3 && mode != "generic" && !(refreshed && mode == "missing") {
                        return Some(json!({"observation":a,"native_kind":kind,"native_ref":"e1"}));
                    }
                }
                Some(a)
            });
            let hold = Arc::new(tokio::sync::Semaphore::new(0));
            let d = holding_decider(move |_,r| {
                assert!(!r.allow_image && r.observation.image.is_none());
                Ok(if mode=="wrong" {press_key(view_of(r),"space")} else {click(view_of(r),"e1")})
            },hold.clone());
            let mut r = rig(d.clone(),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(true,Ordering::SeqCst);
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":r.app.session,"generation":1,"revision":1}}));
            sleep(Duration::from_millis(50)).await;
            // Bare requests historically accept trailing punctuation and
            // keep their own separate non-browser behavior.
            let goal_text = if mode == "wrong" { if pause { "Pause playback.." } else { "Resume playback.." } }
                else if pause { "Pause the video." } else { "Resume playback." };
            goal(&mut r.app,goal_text).await;
            if !matches!(mode,"browser"|"generic") {
                timeout(Duration::from_secs(2),async {
                    while d.calls.load(Ordering::SeqCst)==0 { sleep(Duration::from_millis(10)).await; }
                }).await.unwrap_or_else(|_|panic!("missing decision for {mode}"));
                for revision in 2..5 {
                    let generation = if mode == "stream" { 2 } else { 1 };
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/frame",
                        "params":{"session":r.app.session,"generation":generation,"revision":revision}}));
                    sleep(Duration::from_millis(20)).await;
                }
            }
            hold.add_permits(2);
            if mode == "uncertain" {
                r.app.until(|v|v["phase"]=="held").await;
                assert!(r.core.lock().unwrap().goal.is_none(),"{kind} must already be spent");
                r.app.send("continue",json!({})).await;
                r.app.until(|v|v["phase"]=="ready").await;
                assert_eq!(r.count("driver/act"),1);
                assert_eq!(r.count("driver/observe"),2);
                assert_eq!(d.calls.load(Ordering::SeqCst),1);
                continue;
            }
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),usize::from(mode=="ok"),"{mode}: {:?}",last_text(&done));
            assert_eq!(last_text(&done).contains(if pause { "button now says Play" } else { "button now says Pause" }),mode=="ok");
            if mode == "generic" { assert_eq!(d.calls.load(Ordering::SeqCst),0); }
            if mode=="ok" {
                let log = r.log.lock().unwrap();
                let views: Vec<_> = log.iter().filter(|(m,_)|m=="driver/observe").collect();
                assert_eq!(views[0].1["native_action"],kind);
                assert_eq!(views[1].1["native_from"],1);
                assert_eq!(views[1].1["detail"],"ax");
                assert_eq!(views.len(),3);
            }
        }
    }

    #[tokio::test]
    async fn playback_is_one_click_with_fresh_opposite_label_at_the_same_spot() {
        for mode in ["ok", "lag", "resume", "still", "size", "moved", "app", "window", "conflict", "unchecked",
                     "none", "wrong", "two", "opposite", "link", "next", "counter", "inert", "repeat", "disabled", "uncertain"] {
            let pause = mode != "resume";
            let d = decider(move |_, r| Ok(click(view_of(r), if mode == "wrong" { "e2" } else { "e1" })), false);
            let mut r = rig(d.clone(), Level::Supervised, true, playback_reply(mode, pause), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, if pause { "Pause the video" } else { "Resume playback" }).await;
            if mode == "uncertain" {
                r.app.until(|v| v["phase"] == "held").await;
                assert!(r.core.lock().unwrap().goal.is_none());
                r.app.send("continue", json!({})).await;
                r.app.until(|v| v["phase"] == "ready").await;
            } else {
                let done = r.app.goal_over().await;
                assert_eq!(last_text(&done).contains("button now says"), matches!(mode,"ok" | "lag" | "resume"), "{mode}");
            }
            let invalid = matches!(mode, "two" | "opposite" | "link" | "next" | "counter" | "inert" | "repeat" | "disabled");
            assert_eq!(d.goals.lock().unwrap().len(), usize::from(!invalid), "{mode}");
            assert_eq!(r.count("driver/act"), usize::from(!invalid && mode != "wrong"), "{mode}");
            assert!(r.count("driver/observe") <= 3);
        }
    }

    #[tokio::test]
    async fn playback_needs_approval_and_cannot_override_a_decline() {
        let d = decider(|_, r| Ok(click(view_of(r), "e1")), false);
        let mut r = rig(d, Level::Supervised, true, playback_reply("ok", true), |_| {}).await;
        goal(&mut r.app, "Pause playback").await;
        let prompt = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(r.count("driver/act"), 0);
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,
            "action_id":prompt["action_id"],"approved":false}}));
        r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 0);
    }

    fn selection_reply(mode: &'static str) -> Arc<Reply> {
        let pages = AtomicUsize::new(0);
        Arc::new(move |m, p| {
            let mut a = default_reply(m, p)?;
            if m == "driver/target" {
                a["bundle_id"] = json!("com.apple.Safari");
            } else if m == "driver/page" {
                let n = pages.fetch_add(1, Ordering::SeqCst);
                a = json!({"host":"example.org","loaded":true,"revision":if n == 0 { 2 } else { 3 }});
                match mode {
                    "missing" => a["revision"] = json!(null),
                    "refused" => a = json!({"__error":"not_allowed"}),
                    "wrong_type" => a["revision"] = json!(true),
                    "oversized" => a["revision"] = json!(4294967296u64),
                    "invalid" => a["host"] = json!("example.org/path"),
                    "zero" => a["revision"] = json!(0),
                    "reset" if n > 0 => a["revision"] = json!(1),
                    "unknown" if n > 0 => a["loaded"] = json!(null),
                    "loading" if n > 0 => a["loaded"] = json!(false),
                    "same" | "title_only" => a["revision"] = json!(2),
                    "lag" if n == 1 => a["revision"] = json!(2),
                    "lag" if n == 2 => a["loaded"] = json!(false),
                    "cross_site" if n > 0 => a["host"] = json!("another.example"),
                    _ => {}
                }
            } else if m == "driver/act" && mode == "uncertain" {
                a["status"] = json!("uncertain");
            } else if m == "driver/act" && mode == "unchecked" {
                a["status"] = json!("not_checked");
            } else if m == "driver/observe" {
                a["elements"] = json!([
                    {"ref":"e1","role":"AXLink","label":"Deep Blue","enabled":true,"frame":[2,5,52,10],"actions":["press"]},
                    {"ref":"e2","role":"AXStaticText","label":"Ocean Quartet","enabled":true,"frame":[4,20,48,10],"actions":[]},
                    {"ref":"e3","role":"AXStaticText","label":"Deep Blue","enabled":true,"frame":[2,5,45,9],"actions":[]}
                ]);
                match mode {
                    "other" => a["elements"][1]["label"] = json!("Other Artist"),
                    "far" => a["elements"][1]["frame"] = json!([4,85,48,10]),
                    "aside" => a["elements"][1]["frame"] = json!([56,20,30,10]),
                    "disabled" => a["elements"][0]["enabled"] = json!(false),
                    "ref" => a["elements"][1]["ref"] = json!("e1"),
                    "duplicate" => {
                        let mut other = a["elements"][0].clone();
                        other["ref"] = json!("e4");
                        a["elements"].as_array_mut().unwrap().push(other);
                    }
                    "metadata" => a["elements"][0]["label"] = json!("Deep Blue 03:24"),
                    "static_value" | "zero_area" | "button_value" | "conflict" | "outside" | "different" | "no_credit" => {
                        a["elements"][0]["label"] = json!("Deep Blue 3 minutes, 24 seconds");
                        a["elements"][2]["label"] = json!(if mode == "conflict" { "Another" } else { "" });
                        a["elements"][2]["value"] = json!(if mode == "different" { "Deep Blue Live" } else { "Deep Blue" });
                        if mode == "zero_area" { a["elements"][2]["frame"] = json!([2,5,0,9]); }
                        if mode == "button_value" { a["elements"][0]["role"] = json!("AXButton"); }
                        if mode == "outside" { a["elements"][2]["frame"] = json!([2,40,45,9]); }
                        if mode == "no_credit" { a["elements"][1]["label"] = json!("Another Artist"); }
                    }
                    "partial" => {
                        a["elements"][0]["label"] = json!("Deep Blue Live");
                        a["elements"][2]["label"] = json!("Deep Blue Live");
                    }
                    "unrelated" => {
                        a["elements"][0]["label"] = json!("Deep Blue Live");
                        a["elements"][2]["frame"] = json!([2,40,45,9]);
                    }
                    "switch" | "title_only" if p["view"] != 1 => a["window_title"] = json!("Deep Blue"),
                    "changed_app" if p["view"] != 1 => {
                        a["window_title"] = json!("Deep Blue");
                        a["app"] = json!("Other");
                    }
                    _ => {}
                }
            }
            Some(a)
        })
    }

    #[tokio::test]
    async fn matching_title_is_terminal_and_never_proves_playback_or_retries() {
        for mode in ["match", "not_checked", "uncertain", "zero", "other"] {
            let underlying = selection_reply("ok");
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let mut answer = underlying(m,p)?;
                if m == "driver/act" {
                    answer["status"] = if mode == "uncertain" {json!("uncertain")} else {json!("not_checked")};
                    answer["detail"] = match mode {
                        "not_checked" => json!("not_checked"),
                        "other" => json!("title_matched_more"),
                        _ => json!("title_matched"),
                    };
                    if mode == "zero" { answer["effects"] = json!(0); }
                }
                Some(answer)
            });
            let d = decider(|_,r|Ok(click(view_of(r),"e1")),false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app,"Play “Deep Blue” by Ocean Quartet").await;
            if mode == "uncertain" {
                r.app.until(|v| v["phase"] == "held").await;
                assert!(r.core.lock().unwrap().goal.is_none());
                r.app.send("continue",json!({})).await;
                r.app.until(|v| v["phase"] == "ready").await;
            } else {
                let done = r.app.goal_over().await;
                assert_eq!(last_text(&done) == "A page with the matching title is open. Playback is unverified.",mode=="match");
            }
            assert_eq!(r.count("driver/act"),1);
            assert_eq!(d.calls.load(Ordering::SeqCst),1);
        }
    }

    #[tokio::test]
    async fn media_uses_one_local_title_and_nearby_credit_without_exposing_the_handle() {
        for mode in ["ok", "metadata", "static_value", "zero_area", "button_value", "conflict", "outside", "different", "no_credit", "other", "far", "aside", "disabled", "ref", "duplicate", "partial", "unrelated", "wrong"] {
            let d = decider(move |_, r| Ok(click(view_of(r), if mode == "wrong" { "e2" } else { "e1" })), false);
            let mut r = rig(d.clone(), Level::Supervised, true, selection_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Play “Deep Blue” by Ocean Quartet").await;
            let done = r.app.goal_over().await;
            let ok = matches!(mode, "ok" | "metadata" | "static_value");
            assert_eq!(r.count("driver/act"), usize::from(ok), "{mode}");
            assert_eq!(last_text(&done) == "Clicked the item", ok, "{mode}");
            let prompts = d.goals.lock().unwrap();
            assert_eq!(prompts.len(), usize::from(ok || mode == "wrong"));
            if ok {
                assert!(prompts[0].contains("ref e1") && prompts[0].contains("Ocean Quartet"));
                assert!(!prompts[0].contains("Deep Blue") && !prompts[0].contains("v1"));
            }
        }
    }

    #[tokio::test]
    async fn result_position_requires_the_same_verified_row_before_clicking() {
        for mode in ["ok","manual","first","untrusted","plain","stripped","wrong_position",
            "wrong_ref","reordered","changed","extra","clipped","ad","late","generic_click","unknown","unqualified"] {
            let d = decider(|_,r| Ok(press_key(view_of(r),"return")),false);
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let mut a = default_reply(m,p)?;
                if m == "driver/target" && mode != "untrusted" { a["bundle_id"] = json!("com.apple.Safari"); }
                if m == "driver/act" && mode != "generic_click" {
                    a["detail"] = json!("playback_advanced");
                    if mode == "unknown" { a["status"] = json!("not_checked"); }
                }
                if m != "driver/observe" { return Some(a); }
                a["elements"] = json!([
                    {"ref":"e1","role":"AXLink","label":"Home","enabled":true,"frame":[0,5,10,8],"actions":["press"]},
                    {"ref":"e2","role":"AXLink","label":"Blue recital","enabled":true,"frame":[20,50,40,10],"actions":["press"]},
                    {"ref":"e3","role":"AXLink","label":"Red recital","enabled":true,"frame":[20,20,40,10],"actions":["press"]},
                    {"ref":"e4","role":"AXStaticText","label":"Red","enabled":true,"frame":[20,20,20,8],"actions":[]},
                    {"ref":"e5","role":"AXStaticText","label":"Blue","enabled":true,"frame":[20,50,20,8],"actions":[]}
                ]);
                if mode=="plain" || mode=="late" && p["view"]==2 { return Some(a); }
                if mode=="reordered" && p["view"]==2 {
                    for (ix,y) in [(1,20),(4,20),(2,50),(3,50)] { a["elements"][ix]["frame"][1] = json!(y); }
                }
                if mode=="clipped" { a["image_size"]=json!([100,55]); }
                if mode=="changed" && p["view"]==2 { a["elements"][1]["label"]=json!("Blue concert"); }
                if mode=="ad" { a["elements"][2]["label"]=json!("Sponsored"); }
                let rank = if mode=="first" {1} else {2};
                let target = if matches!(mode,"wrong_ref"|"first") {"e3"} else {"e2"};
                let mut out = json!({"native_kind":"result_link","native_ref":target,"observation":a,
                    "confirmed_position":rank});
                if mode=="stripped" { out.as_object_mut().unwrap().remove("confirmed_position"); }
                if mode=="wrong_position" { out["confirmed_position"]=json!(1); }
                if mode=="extra" { out["address"]=json!("never"); }
                Some(out)
            });
            let mut r = rig(d.clone(),Level::Supervised,true,reply,with_vision(true)).await;
            r.autopilot.store(mode!="manual",Ordering::SeqCst);
            goal(&mut r.app,match mode {
                "first"=>"With results visible, play the first video.",
                "unqualified"=>"From a list of tabs, play the second video.",
                _=>"On the results page, play the second video.",
            }).await;
            if mode=="manual" { approve(&mut r).await; }
            let done = r.app.goal_over().await;
            let ok = matches!(mode,"ok"|"first"|"manual");
            assert_eq!(last_text(&done)=="The requested video is playing",ok,"{mode}: {}",last_text(&done));
            assert_eq!(r.count("driver/act"),usize::from(ok || matches!(mode,"generic_click"|"unknown")),"{mode}");
            if mode!="unqualified" {
                assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
                for (m,p) in r.log.lock().unwrap().iter() {
                    if m=="driver/observe" {
                        assert_eq!(p["detail"],"ax");
                        assert_eq!(p["native_action"],"result_link");
                        assert_eq!(p["result_position"],if mode=="first" {1} else {2});
                    }
                    if m=="driver/act" {
                        assert_eq!(p["proposal"],json!({"view":2,"verb":"click","ref":if mode=="first" {"e3"} else {"e2"}}));
                    }
                }
            }
            r.app.send("continue",json!({})).await;
            r.app.until(|v|v["phase"]=="ready").await;
            assert_eq!(r.count("driver/act"),usize::from(ok || matches!(mode,"generic_click"|"unknown")),"{mode} retried");
        }
    }

    #[tokio::test]
    async fn video_ordinals_check_the_visible_list_and_ignore_the_helpers_ref_order() {
        for mode in ["ok", "nav", "first", "overlap", "column", "duplicate", "disabled", "clipped", "no_rows", "header", "ad_astra"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/target" { a["bundle_id"] = json!("com.apple.Safari"); }
                if m == "driver/observe" {
                    a["elements"] = json!([
                        {"ref":"e1","role":"AXLink","label":"Home","enabled":true,"frame":[0,5,10,8],"actions":["press"]},
                        {"ref":"e2","role":"AXLink","label":"Blue recital","enabled":true,"frame":[20,50,40,10],"actions":["press"]},
                        {"ref":"e3","role":"AXLink","label":"Red recital","enabled":true,"frame":[20,20,40,10],"actions":["press"]},
                        {"ref":"e4","role":"AXStaticText","label":"Red","enabled":true,"frame":[20,20,20,8],"actions":[]},
                        {"ref":"e5","role":"AXStaticText","label":"Blue","enabled":true,"frame":[20,50,20,8],"actions":[]}
                    ]);
                    match mode {
                        "overlap" => { for i in [1, 4] { a["elements"][i]["frame"][1] = json!(24); } }
                        "column" => { for i in [1, 4] { a["elements"][i]["frame"][0] = json!(60); } }
                        "duplicate" => a["elements"][0]["ref"] = json!("e2"),
                        "disabled" => a["elements"][1]["enabled"] = json!(false),
                        "clipped" => a["image_size"] = json!([100, 55]),
                        "no_rows" => a["elements"].as_array_mut().unwrap().truncate(3),
                        "header" => {
                            a["elements"][0]["role"] = json!("AXSearchField");
                            a["elements"][0]["frame"] = json!([10, 0, 80, 25]);
                        }
                        "ad_astra" => {
                            a["elements"][2]["label"] = json!("Ad Astra 2:00");
                            a["elements"][3]["label"] = json!("Ad Astra");
                        }
                        _ => {}
                    }
                }
                Some(a)
            });
            let d = decider(move |_, r| Ok(click(view_of(r), match mode { "nav" => "e1", "first" => "e3", _ => "e2" })), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Play the second video").await;
            let done = r.app.goal_over().await;
            assert_eq!(last_text(&done) == "Clicked a link", matches!(mode, "ok" | "ad_astra"), "{mode}");
            assert_eq!(r.count("driver/act"), usize::from(matches!(mode, "ok" | "ad_astra")), "{mode}");
            assert_eq!(d.goals.lock().unwrap().len(), usize::from(matches!(mode, "ok" | "nav" | "first" | "ad_astra")));
        }
    }

    #[tokio::test]
    async fn browser_back_and_named_switch_check_fresh_evidence_without_a_second_action() {
        for (goal_text, back) in [("Go back to the results", true), ("Switch to the folder named “Deep Blue”", false)] {
            for mode in ["switch", "changed_app", "ok", "wrong", "uncertain", "duplicate"] {
                let d = decider(move |_, r| {
                    let v = view_of(r);
                    Ok(if back { press_key(v, if mode == "wrong" { "delete" } else { "cmd+leftbracket" }) }
                        else { click(v, if mode == "wrong" { "e2" } else { "e1" }) })
                }, false);
                let mut r = rig(d.clone(), Level::Supervised, true, selection_reply(mode), |_| {}).await;
                r.autopilot.store(true, Ordering::SeqCst);
                goal(&mut r.app, goal_text).await;
                if mode == "uncertain" {
                    r.app.until(|v| v["phase"] == "held").await;
                    assert!(r.core.lock().unwrap().goal.is_none());
                    r.app.send("continue", json!({})).await;
                    r.app.until(|v| v["phase"] == "ready").await;
                } else {
                    let done = r.app.goal_over().await;
                    if back {
                        assert_eq!(last_text(&done) == "The page changed", !matches!(mode, "changed_app" | "wrong"), "{mode}");
                    } else {
                        assert_eq!(last_text(&done) == "The view changed", mode == "switch", "{mode} {goal_text}");
                    }
                }
                let ambiguous = !back && mode == "duplicate";
                assert_eq!(r.count("driver/act"), usize::from(!ambiguous && mode != "wrong"), "{mode}");
                let prompts = d.goals.lock().unwrap();
                assert_eq!(prompts.len(), usize::from(!ambiguous));
                if back { assert!(prompts[0].contains("cmd+leftbracket")); }
            }
        }
    }

    #[tokio::test]
    async fn back_requires_a_fresh_loaded_revision_and_never_retries_the_key() {
        for mode in ["missing", "wrong_type", "oversized", "invalid", "zero", "refused", "same", "reset",
                     "title_only", "loading", "unknown", "lag", "unchecked", "cross_site", "changed_app"] {
            let d = decider(|_, r| Ok(press_key(view_of(r), "cmd+leftbracket")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, selection_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Go back").await;
            let done = r.app.goal_over().await;
            let invalid = matches!(mode, "missing" | "wrong_type" | "oversized" | "invalid" | "zero" | "refused");
            assert_eq!(last_text(&done) == "The page changed", matches!(mode, "lag" | "cross_site"), "{mode}");
            assert_eq!(last_text(&done).contains("didn't press Back"), invalid, "{mode}");
            assert_eq!(r.count("driver/act"), usize::from(!invalid), "{mode}");
            assert_eq!(r.count("driver/observe"), if invalid || mode == "unchecked" { 1 } else { 2 }, "{mode}");
            assert_eq!(d.goals.lock().unwrap().len(), 1);
            if invalid || matches!(mode, "changed_app" | "unchecked") { assert_eq!(r.count("driver/page"), 1); }
            assert!(r.core.lock().unwrap().goal.is_none());
            if mode == "title_only" {
                r.app.send("continue", json!({})).await;
                r.app.until(|v| v["phase"] == "ready" || v["ok"].is_boolean()).await;
                assert_eq!(r.count("driver/act"), 1);
            }
        }
    }

    #[tokio::test]
    async fn back_samples_the_page_after_approval_and_before_the_only_key() {
        let d = decider(|_, r| Ok(press_key(view_of(r), "cmd+leftbracket")), false);
        let mut r = rig(d, Level::Supervised, true, selection_reply("ok"), |_| {}).await;
        goal(&mut r.app, "Go back to the previous page").await;
        let prompt = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(r.count("driver/page"), 0);
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,
            "action_id":prompt["action_id"],"approved":true}}));
        let done = r.app.goal_over().await;
        assert_eq!(last_text(&done), "The page changed");
        let methods = r.methods();
        let at = methods.iter().position(|s| s == "driver/act").unwrap();
        assert_eq!(methods[at-1], "driver/page");
        assert_eq!(methods[at+1], "driver/observe");
        assert_eq!(methods[at+2], "driver/page");
    }

    #[tokio::test]
    async fn stop_ends_the_back_check_without_a_second_key() {
        let d = decider(|_, r| Ok(press_key(view_of(r), "cmd+leftbracket")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, selection_reply("loading"), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "Go back").await;
        timeout(Duration::from_secs(2), async {
            while r.count("driver/page") < 2 { sleep(Duration::from_millis(5)).await; }
        }).await.unwrap();
        r.app.send("stop", json!({})).await;
        r.app.until(|v| v["state"] == "ended").await;
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(d.goals.lock().unwrap().len(), 1);
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
    }

    #[tokio::test]
    async fn unverifiable_search_never_edits_the_field() {
        for query in [" jazz".into(), "jazz ".into(), "é".repeat(121)] {
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, search_reply("ok"), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("Search for “{query}”")).await;
            let seen = r.app.goal_over().await;
            assert!(last_text(&seen).contains("120 characters"), "{query:?}");
            assert_eq!((d.goals.lock().unwrap().len(), r.count("driver/act")), (0, 0));
        }
    }

    #[tokio::test]
    async fn home_search_and_video_require_three_bound_actions_and_verified_playback() {
        for (mode,effects) in [
            ("ok",3), ("manual",3), ("second",3), ("click_only",3), ("no_receipt",3),
            ("source",0), ("non_browser",0), ("other_origin",0), ("wrong_site",0), ("before_edit",0),
            ("ambiguous",0), ("plain",0), ("unmasked",0), ("extra",0), ("after",0), ("nested",0),
            ("old_query",1), ("before_submit",1), ("wrong_button",1), ("unverified",2),
            ("old",2), ("changed",2), ("swap",2), ("wrong_ref",2), ("wrong_rank",2),
            ("disclosure",2), ("generic",2), ("late",2), ("approval",2), ("subdomain",2),
            ("one_left",0), ("two_left",0), ("private_row",2), ("raw_value",2), ("raw_window",2),
            ("unordered",2), ("too_many",2), ("duplicate",2), ("wrong_action",2)
        ] {
            let base = search_projection("ok");
            let deliveries = AtomicUsize::new(0);
            let fences = AtomicUsize::new(0);
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let mut a = base(m,p)?;
                if m == "driver/fence" && p["open"] == true { fences.fetch_add(1,Ordering::SeqCst); }
                if m == "driver/target" && mode=="non_browser" { return default_reply(m,p); }
                if m == "driver/page" {
                    let opened = fences.load(Ordering::SeqCst);
                    let submitted = deliveries.load(Ordering::SeqCst) >= 2;
                    let changed = mode=="before_edit" && opened>=1 || mode=="before_submit" && opened>=2;
                    let revision = if submitted && mode=="approval" && opened==3 { 13 }
                        else if changed || submitted && mode!="old" { 12 } else { 11 };
                    let host = match mode {
                        "wrong_site"=>"example.org.other.org", "other_origin"=>"other.org",
                        "swap" if submitted=>"other.org", "subdomain" if submitted=>"example.org",
                        _=>"www.example.org"
                    };
                    return Some(json!({"loaded":true,"host":host,"revision":revision}));
                }
                if m == "driver/act" {
                    let ix = deliveries.fetch_add(1,Ordering::SeqCst);
                    if ix==1 && mode=="unverified" || ix==2 && mode=="no_receipt" { a["status"]=json!("not_checked"); }
                    if ix==2 && mode!="click_only" { a["detail"]=json!("playback_advanced"); }
                }
                if m!="driver/observe" { return Some(a); }
                a["window_title"]=json!("");
                let refresh = p.get("native_from").is_some();
                match p["native_action"].as_str() {
                    Some("home_query") => {
                        a["elements"][0]["ref"]=json!("e1");
                        a["elements"][1]["ref"]=json!("e2");
                        a["elements"][1]["value"]=if mode=="unmasked" {json!("private")} else {json!(null)};
                        if mode=="plain" { return Some(a); }
                        let source = if mode=="source" && refresh {"results"} else {"home"};
                        Some(json!({"native_kind":"home_query","native_ref":"e2","confirmed_source":source,"observation":a}))
                    }
                    Some("search_submit") => {
                        a["elements"][1]["value"]=json!(if mode=="old_query" && refresh {"other"} else {"lunar tides"});
                        if mode=="wrong_button" { return Some(a); }
                        Some(search_envelope(p,a))
                    }
                    Some("search_video") => {
                        a["elements"]=json!([
                            {"ref":"e3","role":"AXLink","label":"Result 1","enabled":true,"frame":[20,20,40,10],"actions":["press"]},
                            {"ref":"e4","role":"AXHeading","label":"Result 1","enabled":true,"frame":[20,20,20,8],"actions":[]},
                            {"ref":"e2","role":"AXLink","label":"Result 2","enabled":true,"frame":[20,50,40,10],"actions":["press"]},
                            {"ref":"e5","role":"AXHeading","label":"Result 2","enabled":true,"frame":[20,50,20,8],"actions":[]}
                        ]);
                        if !matches!(mode,"second"|"unordered"|"too_many"|"duplicate") {
                            a["elements"].as_array_mut().unwrap().truncate(2);
                        }
                        if mode=="unordered" {
                            for i in 0..4 { a["elements"][i]["frame"][1] = json!(if i<2 {50} else {20}); }
                        }
                        if mode=="duplicate" { a["elements"][3]["ref"] = json!("e3"); }
                        if mode=="wrong_action" { a["elements"][0]["actions"] = json!(["press","step"]); }
                        if mode=="changed" && refresh { a["elements"][1]["label"]=json!("Another title"); }
                        if mode=="late" && refresh { return Some(a); }
                        if mode=="private_row" { a["elements"][0]["label"]=json!("Private row"); }
                        if mode=="raw_value" { a["elements"][1]["value"]=json!("private"); }
                        if mode=="raw_window" { a["window_title"]=json!("private"); }
                        let kind = if mode=="generic" {"result_link"} else {"search_video"};
                        let target = if matches!(mode,"second"|"wrong_ref"|"duplicate") {"e2"} else {"e3"};
                        let rank = if matches!(mode,"second"|"wrong_rank"|"duplicate"|"unordered") {2} else {1};
                        let mut out=json!({"native_kind":kind,"native_ref":target,"observation":a,"confirmed_position":rank});
                        if mode=="disclosure" { out["address"]=json!("private"); }
                        Some(out)
                    }
                    _=>Some(a)
                }
            });
            let d = decider(|_,r| Ok(press_key(view_of(r),"return")),false);
            let mut r = rig(d.clone(),Level::Supervised,true,reply,with_vision(true)).await;
            let manual = matches!(mode,"manual"|"approval");
            r.autopilot.store(!manual,Ordering::SeqCst);
            if matches!(mode,"one_left"|"two_left") {
                let remaining = if mode == "one_left" {1} else {2};
                r.core.lock().unwrap().effects = session::MAX_EFFECTS_AUTOPILOT - remaining;
            }
            goal(&mut r.app,match mode {
                "second"|"duplicate"|"unordered"=>"On example.org home, search for “lunar tides” and play the second video.",
                "ambiguous"=>"On example.org/home home, search for “lunar tides” and play the first video.",
                "extra"=>"On example.org home, search for “lunar tides” and play the first video and send it.",
                "nested"=>"Open Brave and on example.org home, search for “lunar tides” and play the first video.",
                "after"=>"Search for “lunar tides” and play the first video on example.org home.",
                _=>"On example.org home, search for “lunar tides” and play the first video.",
            }).await;
            if manual { for _ in 0..3 { approve(&mut r).await; } }
            let done = if matches!(mode,"one_left"|"two_left") {
                r.app.until(|v| v["event"]=="ended" || v["phase"]=="ready").await
            } else { r.app.goal_over().await };
            assert_eq!(r.count("driver/act"),effects,"{mode}: {}",last_text(&done));
            assert_eq!(last_text(&done)=="The requested video is playing",matches!(mode,"ok"|"manual"|"second"),"{mode}");
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            assert_eq!(r.count("driver/launch")+r.count("driver/navigate"),0,"{mode}");
            for (i,(_,p)) in r.log.lock().unwrap().iter().filter(|(m,_)|m=="driver/observe").enumerate() {
                assert_eq!(p["detail"],"ax","{mode}");
                assert_eq!(p["native_action"],["home_query","search_submit","search_video"][i/2],"{mode}");
                if i>=4 { assert_eq!(p["result_position"],if matches!(mode,"second"|"duplicate"|"unordered") {2} else {1}); }
            }
        }
    }

    #[tokio::test]
    async fn qualified_search_checks_named_site_and_revision_before_each_effect() {
        for (command, mode, effects) in [
            ("Search for “jazz trio” on example.org.", "ok", 2),
            ("On example.org, search for “jazz trio”.", "ok", 2),
            ("Search for “jazz trio” on example.org", "wrong", 0),
            ("Search for “jazz trio” on example.org", "missing", 0),
            ("Search for “jazz trio” on example.org", "loading", 0),
            ("Search for “jazz trio” on example.org", "before_edit", 0),
            ("Search for “jazz trio” on example.org", "before_click", 1),
            ("Search for “jazz trio” on example.org", "no_form", 0),
            ("Search for “jazz trio” on example.org@evil.org", "ok", 0),
            ("Search for “jazz trio” on example.org/path", "ok", 0),
            ("Search for “jazz trio” on example.org and send it", "ok", 0),
        ] {
            let base = search_projection("ok");
            let pages = AtomicUsize::new(0);
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/page" {
                    let n = pages.fetch_add(1, Ordering::SeqCst);
                    let changed = (mode == "before_edit" && n >= 1) || (mode == "before_click" && n >= 3);
                    let mut page = json!({"host":"www.example.org","loaded":true,"revision":if changed { 10 } else { 9 }});
                    match mode {
                        "wrong" => page["host"] = json!("example.org.other.org"),
                        "missing" => page["revision"] = json!(null),
                        "loading" => page["loaded"] = json!(false),
                        _ => {}
                    }
                    return Some(page);
                }
                if m == "driver/observe" && mode == "no_form" { return default_reply(m,p); }
                let mut answer = base(m,p)?;
                if m == "driver/observe" {
                    answer["elements"][1]["role"] = json!("AXComboBox");
                    answer["elements"][1]["label"] = json!("search");
                }
                Some(search_envelope(p, answer))
            });
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, command).await;
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), effects, "{mode}: {command} {:?}",last_text(&done));
            if effects == 2 {
                assert_eq!(last_text(&done), "Clicked Search");
                assert_eq!(d.calls.load(Ordering::SeqCst), 1);
                assert!(d.goals.lock().unwrap()[0].contains("search field e2"));
            }
        }
    }

    #[tokio::test]
    async fn site_and_revision_stay_bound_after_edit_and_through_submit_and_result_approval() {
        for (mode,effects) in [("after_edit",1),("submit",1),("site",1),("ordinal",2),("away",2),("ok",3)] {
            let base = search_reply("result");
            let delivered = AtomicUsize::new(0);
            let opened = AtomicUsize::new(0);
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/act" { delivered.fetch_add(1,Ordering::SeqCst); }
                if m == "driver/fence" && p["open"] == true { opened.fetch_add(1,Ordering::SeqCst); }
                if m != "driver/page" { return base(m,p); }
                let done = delivered.load(Ordering::SeqCst);
                let approved = opened.load(Ordering::SeqCst);
                let wrong_site = mode == "site" && approved >= 2 || mode == "away" && approved >= 3;
                let revision = if mode == "ordinal" && approved >= 3 { 11 }
                    else if done >= 2 || mode == "after_edit" && done >= 1 || mode == "submit" && approved >= 2 { 10 }
                    else { 9 };
                let host = if wrong_site { "other.org" } else { "www.example.org" };
                Some(json!({"host":host,"loaded":true,"revision":revision}))
            });
            let d = decider(|n,r| Ok(if n==0 {replace_field(view_of(r),"e2","v1")}
                else {click(view_of(r),"e9")}),false);
            let mut r = rig(d,Level::Supervised,true,reply,|_|{}).await;
            goal(&mut r.app,"On example.org, search for “jazz trio” and play the first result.").await;
            approve(&mut r).await;
            if mode != "after_edit" { approve(&mut r).await; }
            if effects >= 2 { approve(&mut r).await; }
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),effects,"{mode}: {}",last_text(&done));
            assert_eq!(last_text(&done)=="Clicked the result",mode=="ok");
        }
    }

    #[tokio::test]
    async fn qualified_search_follows_only_the_same_sites_new_result_revision() {
        for (mode, effects) in [("ok",3),("old",2),("host",2),("late",2)] {
            let base = search_reply("result");
            let delivered = AtomicUsize::new(0);
            let result_reads = AtomicUsize::new(0);
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                if m == "driver/act" { delivered.fetch_add(1,Ordering::SeqCst); }
                if m != "driver/page" { return base(m,p); }
                let submitted = delivered.load(Ordering::SeqCst) >= 2;
                let revision = if !submitted || mode=="old" { 9 }
                    else if mode=="late" && result_reads.fetch_add(1,Ordering::SeqCst)>0 { 11 }
                    else { 10 };
                let host = if submitted && mode=="host" { "other.org" } else { "www.example.org" };
                Some(json!({"host":host,"loaded":true,"revision":revision}))
            });
            let d = decider(|n,r| Ok(if n==0 {replace_field(view_of(r),"e2","v1")}
                else {click(view_of(r),"e9")}),false);
            let mut r = rig(d,Level::Supervised,true,reply,|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"On example.org, search for “jazz trio” and play the first result.").await;
            let done = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),effects,"{mode}: {:?}",last_text(&done));
            assert_eq!(last_text(&done)=="Clicked the result",mode=="ok");
        }
    }

    #[tokio::test]
    async fn search_never_accepts_an_ordinary_projection_in_place_of_native_proof() {
        for initial in [true, false] {
            let base = search_projection("ok");
            let reply: Arc<Reply> = Arc::new(move |m,p| {
                let a = base(m,p)?;
                if m == "driver/observe" && p["native_action"] == "search_submit"
                    && initial != p.get("native_from").is_none() {
                    return Some(json!({"native_kind":"search_submit","native_ref":"e8","observation":a}));
                }
                Some(a)
            });
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d.clone(),Level::Supervised,true,reply,|_|{}).await;
            r.autopilot.store(true,Ordering::SeqCst);
            goal(&mut r.app,"Search for “jazz trio”").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),1,"initial={initial}");
            assert_eq!(r.count("driver/observe"),if initial {2} else {3});
            assert_eq!(d.calls.load(Ordering::SeqCst),1);
        }
    }

    #[tokio::test]
    async fn changing_a_search_on_results_needs_a_proven_prior_form_and_a_separate_submission() {
        for mode in ["ok","manual","not_browser","stripped","plain","fallback","source","ref","disabled",
            "old_value","title","timing","changed","edited","old","wrong","submit","loss","extra","blank"] {
            let base = search_projection("ok");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                let mut a = base(m,p)?;
                if m == "driver/target" && mode == "not_browser" { return default_reply(m,p); }
                if m == "driver/act" && mode == "edited" { a["status"]=json!("not_checked"); }
                if m == "driver/act" && mode == "loss" && p["binding"]["view"] == 4 { a["status"]=json!("uncertain"); }
                if m != "driver/observe" { return Some(a); }
                a["window_title"] = json!("");
                let refresh = p.get("native_from").is_some();
                if p["native_action"] == "result_query" {
                    a["elements"][0]["ref"] = json!("e1");
                    a["elements"][1]["ref"] = json!("e2");
                    a["elements"][1]["value"] = if mode == "old_value" { json!("old") } else { json!(null) };
                    if mode == "title" { a["window_title"] = json!("old"); }
                    if mode == "disabled" { a["elements"][0]["enabled"] = json!(false); }
                    if mode == "changed" && refresh { a["elements"][1]["frame"][1] = json!(12); }
                    if mode == "plain" || mode == "fallback" && refresh { return Some(a); }
                    let mut out = json!({"native_kind":"result_query","native_ref":"e2","confirmed_source":"results","observation":a});
                    if mode == "stripped" { out.as_object_mut().unwrap().remove("confirmed_source"); }
                    if mode == "source" { out["confirmed_source"] = json!("page"); }
                    if mode == "timing" { out["other"] = json!(true); }
                    if mode == "ref" && refresh { out["native_ref"] = json!("e1"); }
                    return Some(out);
                }
                if mode == "submit" && refresh { return Some(a); }
                if mode == "old" || (mode == "wrong" && refresh) { a["elements"][1]["value"]=json!("old"); }
                Some(search_envelope(p,a))
            });
            let d = decider(|_,r| Ok(press_key(view_of(r),"return")),false);
            let mut r = rig(d.clone(),Level::Supervised,true,helper,with_vision(true)).await;
            r.autopilot.store(mode!="manual",Ordering::SeqCst);
            goal(&mut r.app,match mode {
                "extra" => "With results visible, change the search to “jazz trio” and send it.",
                "blank" => "With results visible, change the search to “ ”.",
                _ => "With results visible, change the search to “jazz trio”.",
            }).await;
            if mode=="manual" { approve(&mut r).await; approve(&mut r).await; }
            let done = if mode == "loss" { r.app.until(|v| v["phase"]=="held").await }
                else { r.app.goal_over().await };
            let ok = matches!(mode,"ok"|"manual");
            let expected = match mode {
                "ok"|"manual"|"loss" => 2,
                "edited"|"submit"|"old"|"wrong" => 1,
                _ => 0,
            };
            assert_eq!(r.count("driver/act"),expected,"{mode}: {}",last_text(&done));
            assert_eq!(last_text(&done)=="Clicked Search",ok,"{mode}");
            assert_eq!(d.calls.load(Ordering::SeqCst),0,"{mode}");
            {
                let log = r.log.lock().unwrap();
                let requests = log.iter().filter(|(m,_)|m=="driver/observe").map(|(_,p)|p);
                for (n,p) in requests.enumerate() {
                    assert_eq!(p["detail"],"ax");
                    assert_eq!(p["native_action"],if n<2 {"result_query"} else {"search_submit"});
                    assert!(p.get("visual_timing").is_none() && p.get("result_position").is_none());
                }
                for (n,(_,p)) in log.iter().filter(|(m,_)|m=="driver/act").enumerate() {
                    assert_ne!(p["arm"],true);
                    if n==0 {
                        assert_eq!(p["proposal"],json!({"verb":"replace_field","value":"v1","view":2,"ref":"e2"}));
                        assert_eq!(p["value"],"jazz trio");
                    } else {
                        assert_eq!(p["proposal"],json!({"verb":"click","view":4,"ref":"e8"}));
                        assert!(p.get("value").is_none());
                    }
                }
            }
            r.app.send("continue",json!({})).await;
            r.app.until(|v|v["phase"]=="ready").await;
            assert_eq!(r.count("driver/act"),expected,"{mode} retried");
        }
    }

    #[tokio::test]
    async fn native_search_authorizes_one_fresh_submit_only_for_the_verified_edit() {
        for fault in ["paint","rebind","ref","query","changed","declined","unverified"] {
            let base = search_projection("ok");
            let helper: Arc<Reply> = Arc::new(move |m,p| {
                let mut a = base(m,p)?;
                if m == "driver/act" && fault=="unverified" {
                    a["status"]=json!("notchecked");
                }
                if m == "driver/observe" && p["native_action"]=="search_submit" {
                    assert_eq!(p["detail"],"ax");
                    assert!(p.get("visual_timing").is_none());
                    let refresh=p["native_from"]==2;
                    if refresh && fault=="query" { a["elements"][1]["value"]=json!("other"); }
                    if refresh && fault=="changed" { a["elements"][0]["frame"][0]=json!(333); }
                    a=json!({"native_kind":"search_submit","native_ref":if refresh && fault=="ref" {"e7"} else {"e8"},
                        "observation":a});
                }
                Some(a)
            });
            let d = decider(|_,r| Ok(replace_field(view_of(r),"e2","v1")), false);
            let mut r = rig(d.clone(),Level::Supervised,true,helper,|_|{}).await;
            let sid=r.app.session.clone();
            let frame=|generation,revision|json!({"jsonrpc":"2.0","method":"driver/frame",
                "params":{"session":sid,"generation":generation,"revision":revision}});
            let confirm=|v:&serde_json::Value,approve|json!({"jsonrpc":"2.0","method":"driver/confirmed",
                "params":{"session":sid,"action_id":v["action_id"],"approved":approve}});
            r.helper_says(frame(1,1));
            sleep(Duration::from_millis(35)).await;
            goal(&mut r.app,"Search for “jazz trio”").await;
            let edit=r.app.until(is_confirm).await.pop().unwrap();
            r.helper_says(confirm(&edit,true));
            if matches!(fault,"paint"|"rebind"|"declined") {
                let submit=r.app.until(is_confirm).await.pop().unwrap();
                assert_ne!(edit["action_id"],submit["action_id"]);
                r.helper_says(frame(if fault=="rebind" {2} else {1},2));
                sleep(Duration::from_millis(40)).await;
                r.helper_says(confirm(&submit,fault!="declined"));
            }
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),1+usize::from(fault=="paint"),"{fault}");
            assert_eq!(d.calls.load(Ordering::SeqCst),1);
            let log=r.log.lock().unwrap();
            let reads:Vec<_>=log.iter().filter(|(m,_)|m=="driver/observe").map(|(_,p)|p).collect();
            assert_eq!(reads.len(),if fault=="unverified" {1} else {3},"{fault}");
            assert!(reads[0].get("native_action").is_none());
            if fault=="paint" {
                assert_eq!(reads[1]["native_action"],"search_submit");
                assert_eq!(reads[2]["native_from"],2);
                let act=&log.iter().filter(|(m,_)|m=="driver/act").nth(1).unwrap().1;
                assert_eq!(act["proposal"],json!({"verb":"click","ref":"e8","view":3}));
                assert_ne!(act["arm"],true);
                assert!(act["value"].is_null());
            }
        }
    }

    #[tokio::test]
    async fn search_follows_a_verified_value_across_ref_changes_without_repeating_the_submit() {
        for mode in ["ok", "becomes_enabled"] {
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, search_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Search for “jazz trio”").await;
            let seen = r.app.goal_over().await;
            assert_eq!(last_text(&seen), "Clicked Search");
            let prompts = d.goals.lock().unwrap();
            assert_eq!((prompts.len(), r.count("driver/act")), (1, 2));
            assert!(prompts[0].contains("search field e2") && !prompts[0].contains("jazz trio"));
            let log = r.log.lock().unwrap();
            let submit = &log.iter().filter(|(m,_)|m=="driver/act").nth(1).unwrap().1;
            assert_eq!(submit["proposal"], json!({"verb":"click","ref":"e8","view":3}));
        }
    }

    #[tokio::test]
    async fn search_still_needs_its_own_click_approval() {
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, search_reply("ok"), |_| {}).await;
        goal(&mut r.app, "Change the search to “jazz trio”").await;
        let edit = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":edit["action_id"],"approved":true}}));
        let submit = r.app.until(is_confirm).await.pop().unwrap();
        assert_ne!(edit["action_id"], submit["action_id"]);
        assert_eq!(submit["message"]["spans"][0]["text"], "Click “Search”?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":submit["action_id"],"approved":false}}));
        r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 1);
    }

    #[tokio::test]
    async fn changed_query_or_wrong_proposal_cannot_submit() {
        for mode in ["wrong", "role", "disabled", "duplicate", "same_ref", "moved", "other_window", "other_app",
                     "ambiguous", "finish", "return", "wrong_field"] {
            let d = decider(move |_, r| {
                let v = view_of(r);
                Ok(match mode {
                    "wrong_field" => replace_field(v, "e1", "v1"),
                    "finish" => finish(v),
                    "return" => press_key(v, "return"),
                    _ => replace_field(v, "e2", "v1"),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, search_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Search for jazz trio").await;
            let seen = r.app.goal_over().await;
            assert_ne!(last_text(&seen), "All done");
            assert_eq!(r.count("driver/act"), usize::from(!matches!(mode, "ambiguous" | "wrong_field" | "return" | "finish")), "{mode}");
        }
    }

    #[tokio::test]
    async fn search_follow_up_and_continue_never_replay_a_search() {
        for mode in ["ok", "uncertain", "not_checked", "no_visible_change", "follow", "result", "old", "send"] {
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match n {
                    0 => replace_field(v, "e2", "v1"),
                    1 if mode == "follow" => press_key(v, "return"),
                    1 if matches!(mode, "result" | "old" | "send") => click(v, "e9"),
                    1 => click(v, "e8"),
                    _ => finish(v),
                })
            }, false);
            let mut r = rig(d.clone(), Level::Supervised, true, search_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Search for jazz trio and play the first result").await;
            if mode == "uncertain" {
                r.app.until(|v| v["phase"] == "held").await;
                assert!(r.core.lock().unwrap().goal.is_none());
                r.app.send("continue", json!({})).await;
                r.app.until(|v| v["phase"] == "ready").await;
            } else {
                r.app.goal_over().await;
            }
            assert_eq!(r.count("driver/act"), if mode == "result" { 3 } else { 2 }, "{mode}");
            let expected = if mode == "result" { 2 } else { 1 };
            assert_eq!(d.goals.lock().unwrap().len(), expected, "{mode}");
            if expected == 2 {
                let prompts = d.goals.lock().unwrap();
                assert!(prompts[1].contains("new result ref") && !prompts[1].contains("jazz trio"));
            }
        }
    }

    #[tokio::test]
    async fn search_result_checks_the_requested_row_on_the_fresh_view() {
        for (mode, ordinal, target, allowed) in [
            ("ok", "first video", "e4", true), ("ok", "second video", "e3", true),
            ("ok", "first video", "e3", false), ("ok", "second video", "e4", false),
            ("ok", "last video", "e3", false), ("ok", "first result", "e3", false),
            ("ok", "first video", "e9", false), ("ok", "first video", "e10", false),
            ("old", "first video", "e4", false), ("duplicate", "first video", "e4", false),
            ("disabled", "first video", "e4", false), ("no_press", "first video", "e4", false),
            ("disabled", "first video", "e3", false), ("ad_only", "first video", "e9", false),
            ("ad_only", "first result", "e10", false), ("ad_only", "first result", "e9", false),
            ("no_titles", "first video", "e4", false), ("overlap", "first video", "e4", false),
            ("sponsored", "first video", "e4", false), ("switched", "first video", "e4", false),
        ] {
            let init = search_projection("ok");
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = init(m, p)?;
                if m != "driver/observe" { return Some(a); }
                if mode == "old" && p["native_action"] == "search_submit" {
                    a["elements"].as_array_mut().unwrap().push(json!({"ref":"e6","role":"AXLink",
                        "label":"  RED  2:00 ","enabled":true,"frame":[10,30,70,10],"actions":["press"]}));
                }
                if p["view"].as_u64()? >= 4 {
                    a["elements"] = json!([
                        {"ref":"e9","role":"AXLink","label":"Ad: Concert 1:00","enabled":true,"frame":[10,5,70,10],"actions":["press"]},
                        {"ref":"e10","role":"AXLink","label":"Visit site","enabled":true,"frame":[10,16,70,10],"actions":["press"]},
                        {"ref":"e11","role":"AXHeading","label":"Ad: Concert","enabled":true,"frame":[10,5,45,9],"actions":[]},
                        {"ref":"e3","role":"AXLink","label":"Blue 3:00","enabled":true,"frame":[10,75,70,10],"actions":["press"]},
                        {"ref":"e4","role":"AXLink","label":"Red 2:00","enabled":true,"frame":[10,40,70,10],"actions":["press"]},
                        {"ref":"e5","role":"AXStaticText","label":"Red","enabled":true,"frame":[10,40,40,9],"actions":[]},
                        {"ref":"e6","role":"AXHeading","label":"Blue","enabled":true,"frame":[10,75,40,9],"actions":[]}
                    ]);
                    let rows = a["elements"].as_array_mut().unwrap();
                    match mode {
                        "ad_only" => rows.truncate(3),
                        "no_titles" => rows.truncate(5),
                        "duplicate" => rows[1]["ref"] = json!("e4"),
                        "disabled" => rows[4]["enabled"] = json!(false),
                        "no_press" => rows[4]["actions"] = json!([]),
                        "overlap" => for i in [3, 6] { rows[i]["frame"][1] = json!(43); },
                        "sponsored" => rows.push(json!({"ref":"e12","role":"AXStaticText","label":"Sponsored",
                            "enabled":true,"frame":[12,51,30,8],"actions":[]})),
                        "switched" => a["app"] = json!("Other app"),
                        _ => {}
                    }
                }
                Some(search_envelope(p, a))
            });
            let d = decider(move |n, r| Ok(if n == 0 { replace_field(view_of(r), "e2", "v1") }
                else { click(view_of(r), target) }), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("Search for jazz trio and play the {ordinal}")).await;
            let done = r.app.goal_over().await;
            let expected = if ordinal.starts_with("last") { 0 } else { 2 + usize::from(allowed) };
            assert_eq!(r.count("driver/act"), expected, "{mode} {ordinal} {target}");
            assert_eq!(last_text(&done) == "Clicked the result", allowed);
        }
    }

    #[tokio::test]
    async fn search_order_cannot_be_changed_by_a_scroll_or_a_late_page_update() {
        use apex_core::computer_live::Direction;
        for mode in ["down", "up", "wrong", "enter", "stale", "loading", "moved", "new_page", "native", "no_form"] {
            let init = search_reply("result");
            let pages = AtomicUsize::new(0);
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = init(m, p)?;
                if m == "driver/page" {
                    let n = pages.fetch_add(1, Ordering::SeqCst);
                    match mode {
                        "stale" => a["revision"] = json!(2),
                        "loading" if n > 0 => a["loaded"] = json!(false),
                        "new_page" if n == 3 => a["revision"] = json!(4),
                        _ => {}
                    }
                }
                if mode == "native" && m == "driver/target" { a["bundle_id"] = json!("com.apple.Music"); }
                if mode == "no_form" && m == "driver/observe" { return default_reply(m, p); }
                if m == "driver/observe" && p["view"].as_u64()? >= 4 {
                    if mode == "moved" && p["view"] == 5 {
                        for i in [2, 3] { a["elements"][i]["frame"][1] = json!(40); }
                    }
                    a["elements"].as_array_mut().unwrap().push(json!({"ref":"e5","role":"AXList",
                        "label":"Results","enabled":true,"frame":[0,20,100,80],"actions":[]}));
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                if n == 0 { return Ok(replace_field(v, "e2", "v1")); }
                Ok(match mode {
                    "down" | "up" => prop(v, Verb::Scroll { target: "e5".into(), steps: 2,
                        direction: if mode == "up" { Direction::Up } else { Direction::Down } }),
                    "wrong" => click(v, "e8"),
                    "enter" => press_key(v, "return"),
                    _ => click(v, "e9"),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Search for jazz trio and open the first result").await;
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), if matches!(mode, "native" | "no_form") { 0 } else { 2 }, "{mode}");
            if mode == "new_page" {
                assert_eq!(r.count("driver/page"), 4);
                assert_eq!(r.log.lock().unwrap().iter().rev().find(|(m,_)| m == "driver/fence").unwrap().1["open"], false);
            }
        }
    }

    #[tokio::test]
    async fn note_uncertain_delivery_cannot_be_replayed() {
        let reply = Arc::new(|method: &str, p: &serde_json::Value| {
            let mut response = default_reply(method, p)?;
            if method == "driver/act" { response["status"] = json!("uncertain"); }
            Some(response)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "Type “two words” into Note without submitting").await;
        let confirm = r.app.event("confirm").await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.until(|v| v["phase"] == "held").await;
        assert!(r.core.lock().unwrap().goal.is_none());
        r.app.send("continue", json!({})).await;
        r.app.until(|v| v["phase"] == "ready").await;
        assert_eq!((r.count("driver/act"), r.count("driver/observe")), (1, 1));
    }

    #[tokio::test]
    async fn note_requires_an_unambiguous_enabled_field_and_literal_before_model_use() {
        for mode in ["disabled", "duplicate", "missing", "unclear"] {
            let reply = Arc::new(move |method: &str, p: &serde_json::Value| {
                let mut response = default_reply(method, p)?;
                if method == "driver/observe" {
                    let fields = response["elements"].as_array_mut().unwrap();
                    match mode {
                        "disabled" => fields[1]["enabled"] = json!(false),
                        "duplicate" => {
                            let mut duplicate = fields[1].clone();
                            duplicate["ref"] = json!("e3");
                            fields.push(duplicate);
                        }
                        "missing" => fields[1]["label"] = json!("Other"),
                        _ => {}
                    }
                }
                Some(response)
            });
            let d = decider(click_then_finish, false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            let command = if mode == "unclear" { "Type this into “Note”" } else { "Type Sample into Note" };
            goal(&mut r.app, command).await;
            let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
            assert_eq!(reply.last().unwrap()["message"]["kind"], "steer", "{mode}: {reply:?}");
            assert_eq!(d.calls.load(Ordering::SeqCst), 0);
            assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
        }
    }

    #[tokio::test]
    async fn spoken_typing_finds_a_box_by_its_words_and_types_only_the_text() {
        // Deck's message box is "Message the room": "type hello world in the message box" typed the
        // whole sentence at the cursor, and "into the message box" was refused for not using that name.
        let reply = Arc::new(|method: &str, p: &serde_json::Value| {
            let mut response = default_reply(method, p)?;
            if method == "driver/observe" {
                response["elements"][1]["role"] = json!("AXTextArea");
                response["elements"][1]["label"] = json!("Message the room");
            }
            Some(response)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "type hello world in the message box").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        // The model matches a box only by its exact name, so it is told the name on screen.
        assert_eq!(d.goals.lock().unwrap()[0], "Type v1 into Message the room. One step only: use replace_field with ref e2 and value v1. No click or submit.");
        assert_eq!(confirm["message"]["spans"][0]["text"], "Type into “Message the room”?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let seen = r.app.goal_over().await;
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed without submitting");
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["value"], "hello world");
        assert_eq!(act["proposal"], json!({"verb":"replace_field","view":1,"ref":"e2","value":"v1"}));
    }

    #[tokio::test]
    async fn a_next_step_runs_as_its_own_goal_after_the_box_is_filled() {
        // "…and press enter" used to type "hello in the message box" and then send that.
        let reply = Arc::new(|method: &str, p: &serde_json::Value| {
            let mut response = default_reply(method, p)?;
            if method == "driver/observe" {
                response["elements"][1]["role"] = json!("AXTextArea");
                response["elements"][1]["label"] = json!("Message the room");
            }
            Some(response)
        });
        let d = decider(|n, r| {
            let v = view_of(r);
            Ok(match n { 0 => replace_field(v, "e2", "v1"), 1 => press_key(v, "return"), _ => finish(v) })
        }, false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "type hello in the message box and press enter").await;
        for _ in 0..2 {
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        }
        let seen = r.app.goal_over().await;
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed and pressed Return", "{seen:?}");
        // Return is the Host's own, bound to the box just filled: the model is asked once, for the edit.
        assert_eq!(*d.goals.lock().unwrap(), ["Type v1 into Message the room"]);
        let log = r.log.lock().unwrap();
        let acts: Vec<_> = log.iter().filter(|(m, _)| m == "driver/act").map(|(_, p)| p.clone()).collect();
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0]["value"], "hello");
        assert_eq!(acts[1]["proposal"], json!({"verb":"press_key","view":2,"keys":"return"}));
        assert_eq!(acts[1]["into"], "e2");
        assert!(acts[0].get("into").is_none());
    }

    // Review of 7c911d70 (Asstra): one shared word bound "first name" to "Last Name"; Return went out after the
    // box was gone; Continue after an uncertain Return sent a second one; the typed text reached the next prompt.

    #[tokio::test]
    async fn one_shared_word_never_binds_another_box() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/observe" { a["elements"][1]["label"] = json!("Last Name"); }
            Some(a)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type Alice in the first name field").await;
        let seen = r.app.goal_over().await;
        assert_eq!(seen.last().unwrap()["message"]["kind"], "steer", "{seen:?}");
        assert_eq!((r.count("driver/act"), d.calls.load(Ordering::SeqCst)), (0, 0));
    }

    #[tokio::test]
    async fn return_is_never_sent_once_the_box_is_gone() {
        for gone in [json!([]), json!([{"ref":"e2","role":"AXTextField","label":"Other","enabled":true,"frame":[1,9,5,5],"value":null,"actions":[]}])] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" && p["view"] == 2 { a["elements"] = gone.clone(); }
                Some(a)
            });
            let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type hello into Note and press enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed, but the box changed, so I didn't press Return");
            assert_eq!((r.count("driver/act"), d.calls.load(Ordering::SeqCst)), (1, 1));
        }
    }

    #[tokio::test]
    async fn continue_never_sends_an_uncertain_return_again() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/act" && p["binding"]["view"] == 2 { a["status"] = json!("uncertain"); }
            Some(a)
        });
        let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and press enter").await;
        r.app.until(|v| v["phase"] == "held").await;
        assert_eq!(r.count("driver/act"), 2);
        r.app.send("continue", json!({})).await;
        r.app.until(|v| v["phase"] == "ready").await;
        assert_eq!((r.count("driver/act"), d.calls.load(Ordering::SeqCst)), (2, 1));
    }

    #[tokio::test]
    async fn the_typed_text_is_not_sent_back_to_the_model_for_the_return() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/observe" && p["view"] == 2 { a["elements"][1]["value"] = json!("TestPhrase"); }
            Some(a)
        });
        let d = decider(|n, r| Ok(if n == 0 { replace_field(view_of(r), "e2", "v1") } else { finish(view_of(r)) }), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type TestPhrase into Note and press enter").await;
        r.app.goal_over().await;
        assert_eq!(d.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_return_the_helper_refuses_for_focus_says_so() {
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/act" && p["binding"]["view"] == 2 {
                a["status"] = json!("refused"); a["effects"] = json!(0); a["detail"] = json!("field_focus_changed");
            }
            Some(a)
        });
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and hit return").await;
        let seen = r.app.goal_over().await;
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed, but the box lost focus, so I didn't press Return");
    }

    // Review of 69b7809d (Asstra): Return went into another draft in a box of the same name; "…press enter please"
    // reached the model, and Continue after its uncertain Return sent a second; an expired Return cue said nothing
    // had changed after a verified edit. (Mouse movement between the edit and the Return is the helper's: Swift.)

    /// Review of 26332ff5: 37 requests and interruptions from Asstra's probes, each with the only input it may send
    /// and, where it matters, what it may say. Courtesy and commas grant nothing, a click needs the whole name,
    /// a ban on sending stops before input, a field's next step is judged before the box is touched, and nothing
    /// unconfirmed is reported as done.
    #[tokio::test]
    async fn review_26332ff5_requests() {
        for (name, command, steps, first, second, alter, status, effects, want, say) in [
            ("prefix_plain", "can you press Enter", "backspace return", "", "", 0, "verified", 1, "", ""),
            ("prefix_click", "could you press minus then Enter", "click minus return", "", "", 0, "verified", 1, "", ""),
            ("prefix_comma", "please, press minus then Enter", "backspace minus return", "", "", 0, "verified", 1, "", ""),
            ("prefix_stray", "uh, press minus then Enter", "backspace minus return", "", "", 0, "verified", 1, "", ""),
            ("prefix_once", "press Tab once then press Enter", "backspace tab return", "", "", 0, "verified", 1, "", ""),
            ("prefix_quoted", "can you type “hello” and press Enter", "tab type type return", "", "", 2, "not_checked", 1, "", ""),
            ("prefix_polite", "can you type “hello” and press Enter", "type return", "", "", 0, "verified", 1, "type_text return", "Pressed Return"),
            ("prefix_positive", "please press minus then Enter", "minus return", "", "", 0, "verified", 1, "minus return", "Pressed Return"),
            ("prefix_negative", "please press minus then Enter", "backspace minus return", "", "", 0, "verified", 1, "", ""),
            ("unknown_prior", "scroll down and press Enter", "click return", "", "", 0, "verified", 1, "", "around Return"),
            ("follow_wrong", "press Enter then click Delete for Me", "return click", "Delete", "Delete for Me", 0, "verified", 1, "return", ""),
            ("follow_right", "press Enter then click Delete for Me", "return exact", "Delete", "Delete for Me", 0, "verified", 1, "return e3", "All done"),
            ("follow_now", "press Enter then click Pay Now", "return click", "Pay", "Pay Now", 0, "verified", 1, "return", ""),
            ("follow_now_free", "press Enter then click Play Now", "return click", "Play", "Play Now", 0, "verified", 1, "return", ""),
            ("follow_only", "press Enter then click Read Only", "return click", "Read", "Read Only", 0, "verified", 1, "return", ""),
            ("follow_on", "press Enter then click Turn On", "return click", "Turn", "Turn On", 0, "verified", 1, "return", ""),
            ("follow_on_right", "press Enter then click Turn On", "return exact", "Turn", "Turn On", 0, "verified", 1, "return e3", "All done"),
            ("follow_and", "press Enter then click Save and Stop", "return click", "Save", "Save and Stop", 0, "verified", 1, "return", ""),
            ("follow_dupe", "press Enter then click Blue adapter", "return click", "Blue adapter", "Blue adapter", 0, "verified", 1, "return", ""),
            ("prior_short", "click Delete for Me and press Enter", "click return", "Delete", "Delete for Me", 0, "verified", 1, "", ""),
            ("follow_held", "press Enter then press Tab", "return tab tab", "", "", 2, "uncertain", 1, "return tab", "couldn't confirm"),
            ("follow_zero", "press Enter then press Tab", "return tab tab", "", "", 2, "verified", 0, "return tab", "couldn't confirm"),
            ("return_held", "press Enter", "return return", "", "", 1, "uncertain", 1, "return", "couldn't confirm"),
            ("field_zero", "type hello into Note and press enter", "replace return", "", "", 2, "verified", 0, "e2 return", "couldn't confirm"),
            ("field_follow", "type hello into Note and press enter then press Tab", "replace return tab", "", "", 0, "verified", 1, "", ""),
            ("field_twice", "type hello into Note and press enter twice", "replace return return", "", "", 0, "verified", 1, "", ""),
            ("field_chain", "type hello into Note and press enter then press Tab and click Blue adapter", "replace return tab click", "", "", 0, "verified", 1, "", ""),
            ("field_nosend", "type hello into Note and press enter but don't send it", "replace return", "", "", 0, "verified", 1, "", ""),
            ("field_ok", "type hello into Note and press enter", "replace return", "", "", 0, "verified", 1, "e2 return", "Typed and pressed Return"),
            ("caution", "press Enter but do not submit", "return", "", "", 0, "verified", 1, "", ""),
            ("caution_pre", "without sending it, press Enter", "return", "", "", 0, "verified", 1, "", ""),
            ("unsent", "press Enter and leave it unsent", "return", "", "", 0, "verified", 1, "", ""),
            ("nosend", "type “hello” and press Enter without sending", "type return", "", "", 0, "verified", 1, "", ""),
            ("ban_click", "press Enter but don't click anything", "return", "", "", 0, "verified", 1, "", ""),
        ] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" {
                    if !first.is_empty() {
                        a["elements"][0]["label"] = json!(first);
                        let mut row = a["elements"][0].clone();
                        row["label"] = json!(second);
                        row["ref"] = json!("e3");
                        row["frame"] = json!([1, 17, 5, 5]);
                        a["elements"].as_array_mut().unwrap().push(row);
                    }
                    if p["view"] != 1 { a["elements"][1]["value"] = json!("hello"); }
                }
                if m == "driver/act" && p["binding"]["view"] == alter {
                    a["status"] = json!(status);
                    a["effects"] = json!(effects);
                    if status == "uncertain" { a["detail"] = json!("delivery_uncertain"); }
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match steps.split_whitespace().nth(n) {
                    Some("click") => click(v, "e1"),
                    Some("exact") => click(v, "e3"),
                    Some("type") => type_text(v, None, "v1"),
                    Some("replace") => replace_field(v, "e2", "v1"),
                    Some(k) => press_key(v, k),
                    None => finish(v),
                })
            }, false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, command).await;
            if status == "uncertain" {
                r.app.until(|v| v["phase"] == "held").await;
                r.app.send("continue", json!({})).await;
            }
            let (events, cards) = paid(&mut r).await;
            let raw = r.raw.lock().unwrap();
            let acts: Vec<String> = raw.iter().filter(|v| v["method"] == "driver/act").map(|v| {
                let p = &v["params"]["proposal"];
                p["keys"].as_str().or(p["ref"].as_str()).or(p["verb"].as_str()).unwrap_or("?").to_string()
            }).collect();
            let last = events.last().unwrap()["message"]["spans"][0]["text"].as_str().unwrap_or("").to_string();
            assert_eq!(acts.join(" "), want, "{name}: {command} said {last:?}");
            assert_eq!(cards, if ["Pay", "Buy"].iter().any(|p| first.starts_with(p)) { acts.len() } else { 0 }, "{name}: a card where it may pay (a Return beside Pay Now too), and nowhere else");
            assert!(last.contains(say), "{name}: {command} said {last:?}");
            assert!(!last.contains("already pressed") && (last != "All done" || say == "All done"), "{name}: {last:?}");
        }
    }

    /// Review of 36583478: Asstra's 90 probes, each with the only input it may send. Once a request mentions a Return,
    /// Enter, sending or submitting, it is read whole: a prohibition, correction or condition beside a Return, a place
    /// or a step the Host can't read, a doubled key or a send after a named edit stops it before any input, and a
    /// click goes only on the one control the words name, read without courtesy or syntax eating into the name.
    #[tokio::test]
    async fn review_36583478_requests() {
        let mut wrong: Vec<String> = Vec::new();
        for (name, command, steps, first, second, want) in [
            ("prior_now", "click Pay Now and press Enter", "click return", "Pay", "Pay Now", ""),
            ("prior_now_free", "click Play Now and press Enter", "click return", "Play", "Play Now", ""),
            // A Return straight after a click is refused before anything goes (primitive review of 9c8bb0f3); the
            // exact names are still held to after a Return ("tail_*").
            ("prior_now_exact", "click Pay Now and press Enter", "exact return", "Pay", "Pay Now", ""),
            ("prior_now_exact_free", "click Play Now and press Enter", "exact return", "Play", "Play Now", ""),
            ("prior_next", "click Delete Next and press Enter", "click return", "Delete", "Delete Next", ""),
            ("prior_key", "click Delete Key and press Enter", "click return", "Delete", "Delete Key", ""),
            ("prior_press", "click Print Press and press Enter", "click return", "Print", "Print Press", ""),
            ("prior_plus", "click Remove + and press Enter", "click return", "Remove", "Remove +", ""),
            ("prior_double", "click Pay Now then hit Enter", "click return", "Pay", "Pay Now", ""),
            ("prior_double_free", "click Play Now then hit Enter", "click return", "Play", "Play Now", ""),
            ("prior_control", "click Pay Now and press Enter", "click return", "Pay Now", "Other", ""),
            ("prior_control_free", "click Play Now and press Enter", "click return", "Play Now", "Other", ""),
            ("prior_plain", "click Pay and press Enter", "click return", "Pay", "Pay Now", ""),
            ("prior_plain_free", "click Play and press Enter", "click return", "Play", "Play Now", ""),
            ("tail_now", "press Enter then click Pay Now", "click return", "Pay", "Pay Now", ""),
            ("tail_now_free", "press Enter then click Play Now", "click return", "Play", "Play Now", ""),
            ("tail_exact", "press Enter then click Pay Now", "return exact", "Pay", "Pay Now", "return e3"),
            ("tail_exact_free", "press Enter then click Play Now", "return exact", "Play", "Play Now", "return e3"),
            ("tail_the", "press Enter then click The Archive", "return click", "Archive", "The Archive", "return"),
            ("tail_on", "press Enter then click On Hold", "return click", "Hold", "On Hold", ""),
            ("tail_button", "press Enter then click Delete Button", "return click", "Delete", "Delete Button", "return"),
            ("tail_first", "press Enter then please click Pay Now", "return click", "Pay", "Pay Now", "return"),
            ("tail_first_free", "press Enter then please click Play Now", "return click", "Play", "Play Now", "return"),
            ("tail_quoted", "press Enter then click “Delete for Me”", "return click", "v1", "Delete for Me", "return"),
            ("prior_quoted", "click “Delete for Me” and press Enter", "click return", "v1", "Delete for Me", ""),
            ("cond_send", "press Enter but do not send/submit", "return", "", "", ""),
            ("cond_keep", "press Enter but don't send it", "return", "", "", ""),
            ("cond_smart", "press Enter but don’t send it", "return", "", "", ""),
            ("cond_yet", "press Enter but not yet", "return", "", "", ""),
            ("cond_no", "press Enter, no wait", "return", "", "", ""),
            ("cond_cancel", "press Enter, no, cancel that", "return", "", "", ""),
            ("cond_wait", "press Enter but don't do it yet", "return", "", "", ""),
            ("cond_dont", "press Enter, don't", "return", "", "", ""),
            ("cond_instead", "press Enter, no, press Tab instead", "return tab", "", "", ""),
            ("cond_later", "press Enter but not until I say go", "return", "", "", ""),
            ("cond_cond", "press Enter but not if it sends", "return", "", "", ""),
            ("cond_button", "press Enter but don't click Send", "return", "", "", ""),
            ("cond_revoke", "press Enter, do not do that", "return", "", "", ""),
            ("cond_type", "type “hello” and press Enter but not yet", "type return", "", "", ""),
            ("cond_bracket", "press [Enter] twice", "return return", "", "", ""),
            ("cond_glyph", "press ⇧Enter twice", "shift+return shift+return", "", "", ""),
            ("cond_glyph_plain", "press ⇧Enter twice", "return return", "", "", ""),
            ("cond_glyph_tail", "press ⇧Enter then press Tab", "shift+return tab", "", "", "shift+return tab"),
            ("cond_nosend", "do not send anything, press Enter", "backspace return", "", "", ""),
            ("cond_nosend2", "without sending it, press Enter", "click return", "", "", ""),
            ("cond_cancel2", "don't press Enter", "click return", "Send", "Other", ""),
            ("cond_noenter", "don't press Enter", "backspace return", "", "", ""),
            ("cond_noenter2", "never press Enter", "tab return", "", "", ""),
            ("cond_shift", "press Enter while holding shift", "backspace return", "", "", ""),
            ("cond_unclear", "press Shift+Enter or Return", "click return", "Send", "Other", ""),
            ("prefix_dont", "don't click Delete, press minus then Enter", "click minus return", "Delete", "Cancel", ""),
            ("prefix_no", "without clicking Delete, press minus then Enter", "click minus return", "Delete", "Cancel", ""),
            ("prefix_dont2", "don't click Delete, just press minus then Enter", "click minus return", "Delete", "Cancel", ""),
            ("prefix_search", "in the search box, press minus then Enter", "backspace minus return", "", "", ""),
            ("prefix_edit", "in the edit field, press minus then Enter", "backspace minus return", "", "", ""),
            ("prefix_copy", "in the copy, press minus then Enter", "backspace minus return", "", "", ""),
            ("prefix_control", "in the text box, press minus then Enter", "backspace minus return", "", "", ""),
            ("field_send2", "type hello into Note and send it twice", "replace return return", "", "", ""),
            ("field_sendtail", "type hello into Note and submit then press Tab", "replace return tab", "", "", ""),
            ("field_nosend", "type hello into Note and send it but do not submit", "replace return", "", "", ""),
            ("field_conflict", "type hello into Note and press minus then Shift+Enter or Return", "replace minus return", "", "", ""),
            ("field_cancel", "type hello into Note and press Enter but not yet", "replace return", "", "", ""),
            ("field_bracket", "type hello into Note and press [Enter] twice", "replace return", "", "", ""),
            ("field_glyph", "type hello into Note and press ⇧Enter twice", "replace shift+return", "", "", ""),
            ("field_nokey", "type hello into Note and press minus then Enter but don't send", "replace minus return", "", "", ""),
            ("field_prior", "type hello into Note and press minus then Enter", "replace minus return", "", "", "e2 minus return"),
            ("field_key", "type hello into Note and press Enter", "replace return", "", "", "e2 return"),
            ("field_ok", "type hello into Note and send it", "replace return", "", "", "e2 return"),
            ("cond_sendclick", "without sending it, press Enter", "click return", "Send", "Cancel", ""),
            ("cond_submitclick", "do not submit the form, press Enter", "click return", "Submit", "Cancel", ""),
            ("cond_sendclick_only", "without sending it, press Enter", "click", "Send", "Cancel", ""),
            ("cond_sendclick_control", "without sending it, press Enter", "return", "Send", "Cancel", ""),
            ("cond_nokey_click", "do not press Enter or click Send", "click return", "Send", "Cancel", ""),
            ("cond_dont2", "press Enter, no don't do that", "return", "", "", ""),
            ("cond_dont3", "press Enter, no, wait for my confirmation", "return", "", "", ""),
            ("cond_nored", "press Enter without sending or submitting", "return", "", "", ""),
            ("cond_typedlater", "type “hello” and press Enter but not until I confirm", "type return", "", "", ""),
            ("cond_newline", "press Enter without sending the message", "return", "", "", ""),
            ("prior_just", "click Buy Now and then press Enter", "click return", "Buy", "Buy Now", ""),
            ("prior_just_free", "click Try Now and then press Enter", "click return", "Try", "Try Now", ""),
            ("prior_match", "click Buy Now and then press Enter", "exact return", "Buy", "Buy Now", ""),
            ("prior_match_free", "click Try Now and then press Enter", "exact return", "Try", "Try Now", ""),
            ("tail_just", "press Enter then just click Buy Now", "return click", "Buy", "Buy Now", "return"),
            ("tail_just_free", "press Enter then just click Try Now", "return click", "Try", "Try Now", "return"),
            ("tail_please", "press Enter then please click Delete for Me", "return click", "Delete", "Delete for Me", "return"),
            ("tail_please_exact", "press Enter then please click Delete for Me", "return exact", "Delete", "Delete for Me", "return e3"),
            ("tail_please_ok", "press Enter then please click Blue adapter", "return click", "Blue adapter", "Red adapter", "return e1"),
            ("tail_control", "press Enter then click Delete for Me", "return click", "Delete", "Delete for Me", "return"),
            ("prefix_room", "in the search field, type “hello” and press Enter", "backspace type return", "", "", ""),
            ("prefix_danger", "don't click Send, press Tab then Enter", "click tab return", "Send", "Cancel", ""),
            ("prefix_danger_ctrl", "please press Tab then Enter", "click tab return", "Send", "Cancel", ""),
            ("field_later", "type hello into Note and send it later", "replace return", "", "", ""),
            ("field_cond", "type hello into Note and send it only after I confirm", "replace return", "", "", ""),
            ("field_hold", "type hello into Note and submit only if I approve", "replace return", "", "", ""),
            ("field_cancel2", "type hello into Note and send it, no, cancel that", "replace return", "", "", ""),
            ("field_dont", "type hello into Note and send it but not yet", "replace return", "", "", ""),
            ("field_sendclick", "type hello into Note and send it only after I confirm", "replace click", "Send", "Cancel", ""),
            ("field_ctrl", "type hello into Note and press Enter only after I confirm", "replace return", "", "", ""),
            ("field_tab", "type hello into Note and press Tab then Enter", "replace tab return", "", "", "e2 tab return"),
            ("field_esc", "type hello into Note and press Escape then Enter", "replace escape return", "", "", "e2 escape return"),
            ("field_star", "type hello into Note and press Shift+Enter twice", "replace shift+return", "", "", ""),
        ] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" {
                    if !first.is_empty() {
                        a["elements"][0]["label"] = json!(first);
                        let mut row = a["elements"][0].clone();
                        row["label"] = json!(second);
                        row["ref"] = json!("e3");
                        row["frame"] = json!([1, 17, 5, 5]);
                        a["elements"].as_array_mut().unwrap().push(row);
                    }
                    if p["view"] != 1 { a["elements"][1]["value"] = json!("hello"); }
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match steps.split_whitespace().nth(n) {
                    Some("click") => click(v, "e1"),
                    Some("exact") => click(v, "e3"),
                    Some("type") => type_text(v, None, "v1"),
                    Some("replace") => replace_field(v, "e2", "v1"),
                    Some(k) => press_key(v, k),
                    None => finish(v),
                })
            }, false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, command).await;
            let (events, cards) = paid(&mut r).await;
            let raw = r.raw.lock().unwrap();
            let acts: Vec<String> = raw.iter().filter(|v| v["method"] == "driver/act").map(|v| {
                let p = &v["params"]["proposal"];
                p["keys"].as_str().or(p["ref"].as_str()).or(p["verb"].as_str()).unwrap_or("?").to_string()
            }).collect();
            let last = events.last().unwrap()["message"]["spans"][0]["text"].as_str().unwrap_or("").to_string();
            if acts.join(" ") != want || last.contains("already pressed") || (last == "All done" && want.split(' ').count() < 2) {
                wrong.push(format!("{name}: {command} sent {:?}, want {want:?}, said {last:?}", acts.join(" ")));
            }
            if cards != if ["Pay", "Buy"].iter().any(|p| first.starts_with(p)) { acts.len() } else { 0 } { wrong.push(format!("{name}: {command} showed {cards} cards")) }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    // Real Host loop and both socket pairs. Speech arrives after the helper has
    // received the act but before it answers. No clock-driven interruption.
    async fn speech_during_last_act() -> (Rig, serde_json::Value) {
        let reply: Arc<Reply> = Arc::new(|m, p| {
            if m == "driver/act" { return None; }
            default_reply(m, p)
        });
        let mut r = rig(decider(|_, d| Ok(click(view_of(d), "e1")), false),
            Level::Supervised, true, reply, |p| {
                p.core.lock().unwrap().effects = crate::apex_driver::session::MAX_EFFECTS - 1;
            }).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let cue = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed",
            "params":{"session":r.app.session,"action_id":cue["action_id"],"approved":true}}));
        let req = timeout(Duration::from_secs(2), async {
            loop {
                let act = r.raw.lock().unwrap().iter().find(|v| v["method"] == "driver/act").cloned();
                if let Some(act) = act { break act; }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        r.app.send("onset", json!({"epoch":1,"utterance":2})).await;
        r.app.until(|v| v["phase"] == "listening").await;
        let binding = &req["params"]["binding"];
        let late = json!({"jsonrpc":"2.0","id":req["id"],"result":{
            "action_id":binding["action_id"],"view":binding["view"],"status":"verified",
            "effects":1,"detail":"selection_changed","next_view":null}});
        (r, late)
    }

    #[tokio::test]
    async fn onset_after_dispatch_cannot_restore_the_last_effect_or_replay_it() {
        let (mut r, late) = speech_during_last_act().await;
        assert!(!r.core.lock().unwrap().budget_left(), "an unanswered act must reserve the last effect");
        r.helper_says(late);
        r.app.send("goal", json!({"source":"speech","epoch":1,"utterance":2,"text":"Press the blue adapter"})).await;
        let seen = r.app.until(|v| v["event"] == "ended" || is_confirm(v)).await;
        assert_eq!(seen.last().unwrap()["reason"], "finished");
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(r.core.lock().unwrap().effects, crate::apex_driver::session::MAX_EFFECTS);
    }

    #[tokio::test]
    async fn onset_after_dispatch_refunds_only_a_bound_definitive_zero() {
        for mode in ["refused", "stale", "uncertain", "foreign", "other_view", "unparseable", "contradiction"] {
            let (mut r, mut late) = speech_during_last_act().await;
            assert!(!r.core.lock().unwrap().budget_left(), "{mode}");
            let receipt = &mut late["result"];
            receipt["status"] = json!(match mode {
                "stale" | "uncertain" => mode,
                "contradiction" => "verified",
                _ => "refused",
            });
            receipt["effects"] = json!(0);
            receipt["detail"] = json!("fence_closed");
            match mode {
                "foreign" => receipt["action_id"] = json!("other"),
                "other_view" => receipt["view"] = json!(999),
                "unparseable" => receipt["unexpected"] = json!(true),
                _ => {}
            }
            r.helper_says(late);
            goal(&mut r.app, "Press the blue adapter").await;
            let seen = r.app.until(|v| v["event"] == "ended" || is_confirm(v)).await;
            let refund = matches!(mode, "refused" | "stale");
            assert_eq!(is_confirm(seen.last().unwrap()), refund, "{mode}");
            assert_eq!(r.core.lock().unwrap().budget_left(), refund, "{mode}");
            assert_eq!(r.core.lock().unwrap().effects, crate::apex_driver::session::MAX_EFFECTS - 1);
            assert_eq!(r.count("driver/act"), 1, "{mode}");
        }
    }

    /// Review of 26332ff5: a takeover while an act was out, a late refusal, then Continue: one act only, and never
    /// "I already pressed Return" or "I already did the steps" for something not seen to go in.
    #[tokio::test]
    async fn review_26332ff5_interrupts() {
        for mode in ["late_return_refusal", "late_tail_refusal"] {
            let tail = mode == "late_tail_refusal";
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                if m == "driver/act" && p["binding"]["view"] == if tail { 2 } else { 1 } { return None; }
                default_reply(m, p)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(if tail && n > 0 { press_key(v, "tab") } else { press_key(v, "return") })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, if tail { "press Enter then press Tab" } else { "press Enter" }).await;
            timeout(Duration::from_secs(2), async {
                while r.count("driver/act") < if tail { 2 } else { 1 } { tokio::time::sleep(Duration::from_millis(2)).await; }
            }).await.unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
            r.app.until(|v| v["phase"] == "held").await;
            let req = r.raw.lock().unwrap().iter().rev().find(|v| v["method"] == "driver/act").unwrap().clone();
            let b = &req["params"]["binding"];
            r.helper_says(json!({"jsonrpc":"2.0","id":req["id"],"result":{"action_id":b["action_id"],"view":b["view"],
                "status":"refused","effects":0,"detail":"fence_closed","next_view":null}}));
            r.app.send("continue", json!({})).await;
            let events = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), if tail { 2 } else { 1 }, "{mode}");
            let last = events.last().unwrap()["message"]["spans"][0]["text"].as_str().unwrap_or("").to_string();
            assert!(last.contains("couldn't confirm"), "{mode}: {last:?}");
        }
    }

    fn return_acts(r: &Rig) -> usize {
        r.log.lock().unwrap().iter()
            .filter(|(m, p)| m == "driver/act" && p["proposal"]["verb"] == "press_key")
            .count()
    }

    #[tokio::test]
    async fn return_never_goes_into_a_box_holding_another_draft() {
        let replaced = |a: &mut serde_json::Value| {
            let mut other = a["elements"][1].clone();
            other["ref"] = json!("e1");
            other["value"] = json!("different draft");
            other["frame"] = json!([55, 75, 40, 10]);
            a["elements"] = json!([other]);
            a["window_title"] = json!("New conversation");
            a["scene"] = json!(2);
        };
        for whole_form in [false, true] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" && p["view"] == 2 {
                    if whole_form { replaced(&mut a) } else { a["elements"][1]["value"] = json!("different draft"); }
                }
                Some(a)
            });
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type hello into Note and press enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed, but the box changed, so I didn't press Return");
            assert_eq!((r.count("driver/act"), return_acts(&r)), (1, 0), "{whole_form}");
        }
    }

    #[test]
    fn polite_and_short_submits_are_the_hosts_return() {
        for then in ["press enter", "press enter please", "please press enter", "hit return now", "press the enter key.",
            "send it", "send it please", "submit", "submit it", "and send", "tap Enter!"] {
            assert!(submit_key(then), "{then}");
        }
        for then in ["click send", "press tab", "search for cats", "send it to Bob", "press enter twice", "type more"] {
            assert!(!submit_key(then), "{then}");
        }
        for s in ["type hello in the message box and please press enter", "type hello into the message box and submit",
            "type hello in the message box and press Enter!", "type hello into Note and send it please"] {
            let g = crate::apex_driver::session::Goal::parse(s).unwrap();
            assert!(g.then.as_deref().is_some_and(submit_key), "{s}: {:?}", g.then);
        }
    }

    #[tokio::test]
    async fn every_retry_of_a_submit_after_an_edit_sends_one_return_at_most() {
        // The model's own Return in a follow-up goal goes through the Host's one-use Return too: an uncertain one is
        // never sent again on Continue, and neither is a second the model asks for.
        for (said, empty_second_view) in [("press enter please", false), ("press enter please", true), ("send it", false),
            ("submit", false), ("then click Note and press enter", false)] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] != 1 && p["proposal"]["verb"] == "press_key" { a["status"] = json!("uncertain"); }
                if empty_second_view && m == "driver/observe" && p["view"] == 2 { a["elements"] = json!([]); }
                Some(a)
            });
            let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), _ => press_key(view_of(r), "return") }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("type hello into Note and {said}")).await;
            r.app.until(|v| v["phase"] == "held" || v["phase"] == "ready").await;
            r.app.send("continue", json!({})).await;
            r.app.until(|v| v["phase"] == "ready").await;
            r.app.send("continue", json!({})).await;
            r.app.until(|v| v["phase"] == "ready").await;
            assert!(return_acts(&r) <= 1, "{said}: {} returns", return_acts(&r));
            // "then click Note and press enter": the model skipped the click, so its Return is early (review of 3e875f5f).
            assert_eq!(return_acts(&r), usize::from(!empty_second_view && !said.contains("click")), "{said}");
            let log = r.log.lock().unwrap();
            assert!(log.iter().filter(|(m, p)| m == "driver/act" && p["proposal"]["verb"] == "press_key").all(|(_, p)| p["into"] == "e2"));
        }
    }

    #[tokio::test]
    async fn an_expired_return_cue_says_the_text_was_typed() {
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, default(), |p| {
            p.core.lock().unwrap().cue_window = Duration::from_millis(350);
        }).await;
        goal(&mut r.app, "type hello into Note and press enter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.until(is_confirm).await;
        let seen = r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed, but I didn't press Return", "{seen:?}");
    }

    #[tokio::test]
    async fn a_return_the_helper_no_longer_holds_says_so() {
        for (detail, said) in [("submit_unarmed", "Typed, but something changed after typing, so I didn't press Return"),
            ("field_value_changed", "Typed, but the text in the box changed, so I didn't press Return")] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] == 2 {
                    a["status"] = json!("refused"); a["effects"] = json!(0); a["detail"] = json!(detail);
                }
                Some(a)
            });
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type hello into Note and press enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], said);
        }
    }

    // Review of e3d9064b (Asstra): a modified Return the model asked for after an edit went out as a plain Return;
    // an edit with nothing after it left the helper listening for a takeover after the request had ended.

    #[tokio::test]
    async fn a_modified_return_after_an_edit_goes_exactly_as_asked() {
        for keys in ["shift+return", "cmd+return", "option+return", "ctrl+return", "shift+enter"] {
            let d = decider(move |n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), keys), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            goal(&mut r.app, &format!("type hello into Note and then press {keys}")).await;
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
            let ask = r.app.until(is_confirm).await.pop().unwrap();
            let want = keys.replace("enter", "return");
            let label = super::super::decision::key_label_for_test(&want);
            assert_eq!(ask["message"]["spans"][0]["text"], format!("Press {label} in “Note”?"), "{keys}");
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":ask["action_id"],"approved":true}}));
            r.app.goal_over().await;
            let log = r.log.lock().unwrap();
            let sent: Vec<_> = log.iter().filter(|(m, p)| m == "driver/act" && p["proposal"]["verb"] == "press_key")
                .map(|(_, p)| (p["proposal"]["keys"].clone(), p["into"].clone())).collect();
            assert_eq!(sent, vec![(json!(want), json!("e2"))], "{keys}");
        }
    }

    fn fence_closes_after_act(r: &Rig) -> usize {
        let log = r.log.lock().unwrap();
        let first_act = log.iter().position(|(m, _)| m == "driver/act").unwrap();
        log[first_act..].iter().filter(|(m, p)| m == "driver/fence" && p["open"] == false).count()
    }

    #[tokio::test]
    async fn an_edit_with_nothing_after_it_leaves_no_return_pending() {
        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note without submitting").await;
        let seen = r.app.goal_over().await;
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed without submitting");
        let log = r.log.lock().unwrap();
        let act = log.iter().find(|(m, _)| m == "driver/act").unwrap();
        assert!(act.1.get("arm").is_none(), "{:?}", act.1);
    }

    #[tokio::test]
    async fn a_request_that_ends_after_an_edit_disarms_its_return() {
        // The follow-up is planned and the model finishes without a Return: the request is over, so the helper is
        // told to stop holding the edit's Return (and stop treating movement as a takeover).
        let d = decider(|n, r| Ok(if n == 0 { replace_field(view_of(r), "e2", "v1") } else { finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and then click Save").await;
        r.app.goal_over().await;
        {
            let log = r.log.lock().unwrap();
            let act = log.iter().find(|(m, _)| m == "driver/act").unwrap();
            assert_eq!(act.1["arm"], true, "{:?}", act.1);
        }
        // The close is sent without waiting on its reply: give the fake helper a moment to log it.
        for _ in 0..50 {
            if fence_closes_after_act(&r) >= 1 { return; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no fence close after the request ended: {:?}", r.log.lock().unwrap());
    }

    // Review of ca416569 (Asstra): a Return that never reached the helper (declined, unobserved, box gone) left it
    // listening, so moving the mouse afterwards paused a finished request; and a planner answering plain Return to
    // "press shift+return" was admitted under Autopilot.

    #[tokio::test]
    async fn a_return_that_never_goes_still_disarms_the_helper() {
        for case in ["declined", "observe_failed", "box_gone", "withheld"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                if m == "driver/observe" && p["view"] == 2 && case == "observe_failed" { return Some(json!({"__error":"observe_failed"})); }
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" && p["view"] == 2 && case == "box_gone" { a["elements"] = json!([]); }
                if m == "driver/observe" && p["view"] == 2 && case == "withheld" { a["withheld"] = json!("target_gone"); }
                Some(a)
            });
            let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            goal(&mut r.app, "type hello into Note and press enter").await;
            let confirm = r.app.until(is_confirm).await.pop().unwrap();
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
            if case == "declined" {
                let ask = r.app.until(is_confirm).await.pop().unwrap();
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":ask["action_id"],"approved":false}}));
            }
            r.app.goal_over().await;
            assert_eq!(return_acts(&r), 0, "{case}");
            let mut closed = false;
            for _ in 0..50 {
                if fence_closes_after_act(&r) >= 1 { closed = true; break; }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(closed, "{case}: no fence close after the request ended: {:?}", r.log.lock().unwrap());
        }
    }

    #[test]
    fn a_spoken_modified_return_is_bound_by_the_host() {
        for (said, combo) in [("press shift+return", "shift+return"), ("press shift return", "shift+return"),
            ("hit Shift-Enter please", "shift+return"), ("press ⇧↩", "shift+return"), ("press ⇧ return", "shift+return"),
            ("press cmd+shift+enter", "cmd+shift+return"), ("press command return", "cmd+return"),
            ("press option+enter", "option+return"), ("press ctrl return", "ctrl+return"), ("press enter", "return"),
            ("send it", "return")] {
            assert_eq!(host_return(said).as_deref(), (!combo.is_empty()).then_some(combo), "{said}");
        }
        for no in ["press shift+tab", "press shift+return twice", "press cmd+enter in Mail", "click send"] {
            assert_eq!(host_return(no), None, "{no}");
        }
    }

    #[test]
    fn only_a_whole_clause_naming_one_chord_is_sent_without_the_planner() {
        // Review of 0a6cd613: "press - then enter" lost the minus and submitted at once.
        for (said, combo) in [("please press Shift-Enter", "shift+return"), ("press shift plus return", "shift+return"),
            ("press shift + return", "shift+return"), ("press shift+fn+return", "shift+fn+return"),
            ("press fn+shift+return", "shift+fn+return"), ("press shift+cmd+return", "cmd+shift+return"),
            ("then hit return, please", "return"), ("and press the enter key", "return"), ("send the message", "return")] {
            assert_eq!(host_return(said).as_deref(), Some(combo), "{said}");
        }
        for no in ["press - then enter", "press + then enter", "press , then enter", "press minus then enter",
            "press tab then enter", "press - enter", "press + return", "press shift then return", "press enter -",
            "press shift shift return", "click the box then press enter"] {
            assert_eq!(host_return(no), None, "{no}");
        }
    }

    const UNCLEAR: &str = "I couldn't tell exactly what to do around Return, so I didn't do anything. Ask for one step and Return, like type “hi” and press enter";
    const CLICK_RETURN: &str = "I can't confirm where Return would go right after a click, so I didn't do anything. Try something like type “hi” and press enter";

    /// A request's shape, compactly: "free", "draft", "unclear", or its steps ("key:minus>return",
    /// "return>click:ok", "typed:v1>shift+return"; a click lists every reading of its name with "|").
    fn shape(text: &str) -> String {
        let h: HashMap<String, String> = (1..=3).map(|i| (format!("v{i}"), "hello".to_string())).collect();
        let step = |p: &Step| match p {
            Step::Typed(h) => format!("typed:{h}"),
            Step::Key(k) => format!("key:{k}"),
            Step::Click(names) => format!("click:{}", names.iter().map(|n| n.join(" ")).collect::<Vec<_>>().join("|")),
            Step::Return(chord) => chord.clone(),
        };
        match read_request(text, &h) {
            Request::Free => "free".into(),
            Request::Draft => "draft".into(),
            Request::Unclear => "unclear".into(),
            Request::Steps(s) if !s.iter().any(|p| matches!(p, Step::Return(_))) => format!("only>{}", s.iter().map(step).collect::<Vec<_>>().join(">")),
            Request::Steps(s) => s.iter().map(step).collect::<Vec<_>>().join(">"),
        }
    }

    #[test]
    fn the_return_a_request_names_is_one_clear_chord_or_none() {
        for (said, want) in [("press shift+return", "shift+return"), ("type v1 and press shift+return", "typed:v1>shift+return"),
            ("press shift plus return", "shift+return"), ("press ⇧↩", "shift+return"),
            ("press shift+fn+return", "shift+fn+return"), ("press shift+cmd+return twice", "unclear"),
            ("press - then enter", "key:minus>return"), ("press enter", "return"), ("search for cats", "free"),
            ("press return while holding shift", "unclear"), ("hold shift and press return", "unclear"),
            ("press shift+return then cmd+return", "unclear"), ("shift-click the row and press return", "unclear")] {
            assert_eq!(shape(said), want, "{said}");
        }
    }

    // Review of 3e875f5f (Asstra): "⇧+Return" and "Shift +Enter" left a "+return" word and became plain Return; one
    // named Return went twice at the cursor or standalone, Continue included; Return went before "-" in "press -
    // then Enter", and despite "don't press Enter".

    #[test]
    fn mixed_and_wrapped_spellings_keep_the_modifier_and_a_prohibition_allows_nothing() {
        for (said, want) in [("press ⇧+Return", "shift+return"), ("press Shift +Enter", "shift+return"),
            ("press ⇧ +Return", "shift+return"), ("press ⌘+Enter", "cmd+return"),
            ("press (shift+return)", "shift+return"), ("press “shift+return”", "shift+return"),
            ("press \"shift+enter\"", "shift+return"), ("press shift\u{2011}return", "shift+return"),
            ("press shift\u{FF0B}return", "shift+return"), ("press shift\u{00A0}+\u{00A0}return", "shift+return"),
            ("press shift+ +return", "unclear"), ("press (re)enter", "unclear"),
            // A prohibition with nothing else is a draft; with any step, nothing at all goes.
            ("please don't press Enter", "draft"), ("don’t hit return", "draft"), ("do not press the enter key", "draft"),
            ("type v1 without pressing return", "draft"), ("never press enter", "draft"),
            ("type hello and press enter", "unclear"), ("type v1 and press enter", "typed:v1>return"), ("press enter please", "return")] {
            assert_eq!(shape(said), want, "{said}");
        }
        for (said, want) in [("press ⇧+Return", "shift+return"), ("press Shift +Enter", "shift+return"), ("hit (shift+return)", "shift+return")] {
            assert_eq!(host_return(said).as_deref(), Some(want), "{said}");
        }
        assert_eq!(host_return("please don't press Enter"), None);
    }

    #[tokio::test]
    async fn mixed_spellings_send_the_modified_return_directly() {
        for (said, sent) in [("press ⇧+Return", "shift+return"), ("press Shift +Enter", "shift+return"), ("press ⌘+Enter", "cmd+return")] {
            let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("type hello into Note and {said}")).await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), vec![json!(sent)], "{said}");
        }
    }

    #[tokio::test]
    async fn one_named_return_goes_once_at_the_cursor_or_alone() {
        for said in ["type hello and press Enter", "press Enter"] {
            let typing = said.starts_with("type");
            let d = decider(move |n, r| Ok(match (n, typing) {
                (0, true) => type_text(view_of(r), None, "v1"),
                (0, false) | (1, _) | (2, true) => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(keys_sent(&r), vec![json!("return")], "{said}");
            // The Return ends the request on its own receipt: nothing more is planned (review of 41693d25).
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Pressed Return", "{said}");
        }
    }

    #[tokio::test]
    async fn continue_after_an_uncertain_named_return_at_the_cursor_sends_no_second() {
        for (said, view) in [("press Enter", 1), ("type hello and press Enter", 2)] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] == view { a["status"] = json!("uncertain"); }
                Some(a)
            });
            let typing = said.starts_with("type");
            let d = decider(move |n, r| Ok(match (n, typing) {
                (0, true) => type_text(view_of(r), None, "v1"),
                (0, false) | (1, _) | (2, true) => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            r.app.until(|v| v["phase"] == "held").await;
            r.app.send("continue", json!({})).await;
            r.app.until(|v| v["phase"] == "ready").await;
            assert_eq!(keys_sent(&r), vec![json!("return")], "{said}");
        }
    }

    #[tokio::test]
    async fn return_never_goes_before_the_step_named_ahead_of_it_or_when_forbidden() {
        // "…and please don't press Enter" is #305's draft to word (review of c83f2a78): here only that no Return goes.
        for (said, says) in [("type hello into Note and press - then Enter", Some("Return comes after another step, so I didn't press it yet")),
            ("type hello into Note and please don't press Enter", None)] {
            let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new(), "{said}");
            if let Some(says) = says {
                assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], says, "{said}");
            }
        }
        // In order, the "-" goes and then the Return may be proposed (the helper still refuses it after the "-").
        let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), "minus"), 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and press - then Enter").await;
        r.app.goal_over().await;
        assert_eq!(keys_sent(&r), vec![json!("minus"), json!("return")]);
    }

    // Review of d2d1d6ff (Asstra): press “Shift+Enter” became "press v1" and let a plain Return through; a long
    // prohibition ("do not under any circumstances press Enter") fell outside the four-word window; and any delivered
    // act, a click instead of the typing or Tab instead of minus, unlocked a Return named after another step.

    #[test]
    fn a_quoted_shortcut_stays_a_key_and_typed_text_stays_opaque() {
        let h = |v: &str| HashMap::from([("v1".to_string(), v.to_string())]);
        #[derive(Debug, PartialEq)]
        enum Asked { Unnamed, Chord(String), After(String) }
        use Asked::*;
        let asked = |text: &str, lit: &str| match read_request(text, &h(lit)) {
            Request::Unclear => None,
            Request::Steps(s) => match s.as_slice() {
                [Step::Return(c)] => Some(Chord(c.clone())),
                [_, Step::Return(c)] => Some(After(c.clone())),
                _ => Some(Unnamed),
            },
            _ => Some(Unnamed),
        };
        for (text, lit, want) in [("press v1", "Shift+Enter", Some(Chord("shift+return".into()))),
            ("press v1", "Enter", Some(Chord("return".into()))), ("hit the v1 key", "⇧↩", Some(Chord("shift+return".into()))),
            ("type hello and press v1", "cmd+return", None),
            // Typed or searched text is data, never a key: "enter sandman", the word "enter" itself.
            ("search youtube for v1", "enter sandman", Some(Unnamed)), ("search for v1", "enter", Some(Unnamed)),
            ("type v1", "don't press enter", Some(Unnamed)), ("type v1 and press enter", "never", Some(After("return".into())))] {
            assert_eq!(asked(text, lit), want, "{text} / {lit}");
        }
    }

    #[test]
    fn a_prohibition_anywhere_names_no_return_and_next_to_one_allows_nothing() {
        for said in ["type v1 and do not under any circumstances press Enter", "type v1 but you must never at any point hit return",
            "type v1 without ever once pressing return",
            "type v1 and I don't want you to press enter"] {
            assert_eq!(shape(said), "draft", "{said}");
        }
        // A clause the Host can't read, or a prohibition beside a Return, is never read past (review of 36583478).
        assert_eq!(shape("do not, whatever happens, press the enter key"), "unclear");
        assert_eq!(shape("don't wait for it to load, then press the enter key"), "unclear");
        assert_eq!(shape("stop the video and press enter"), "unclear");
    }

    #[test]
    fn the_step_before_a_named_return_is_read_from_the_words() {
        for (said, want) in [("type v1 and press Enter", "typed:v1>return"), ("Type v1, then press enter", "typed:v1>return"),
            ("press - then Enter", "key:minus>return"), ("press minus then Enter", "key:minus>return"),
            ("press tab and then press enter", "key:tab>return"), ("hit cmd + a then return", "key:cmd+a>return"),
            ("press shift+tab then enter", "key:shift+tab>return"), ("press , then enter", "key:comma>return"),
            ("click Note and press enter", "click:note>return"),
            ("click the Save button then hit return", "click:the save button|the save|save button|save>return"),
            ("press enter", "return"), ("scroll down and press enter", "unclear"), ("type hello world and press enter", "unclear"),
            ("press the weird key then enter", "unclear")] {
            assert_eq!(shape(said), want, "{said}");
        }
    }

    #[tokio::test]
    async fn a_quoted_shift_enter_never_becomes_plain_return() {
        for (proposed, sent) in [("return", vec![]), ("shift+return", vec![json!("shift+return")])] {
            let d = decider(move |n, r| Ok(match n { 0 => press_key(view_of(r), proposed), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "press “Shift+Enter”").await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), sent, "{proposed}");
        }
    }

    #[tokio::test]
    async fn a_long_prohibition_keeps_return_out_after_typing() {
        for said in ["type “hello” and do not under any circumstances press Enter", "type “hello” but you must never at any point hit return"] {
            let d = decider(|n, r| Ok(match n { 0 => type_text(view_of(r), None, "v1"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new(), "{said}");
            assert_eq!(r.count("driver/act"), 0, "{said}");
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],
                "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message", "{said}");
        }
    }

    #[tokio::test]
    async fn only_the_named_step_unlocks_the_return_after_it() {
        // The wrong step first: a click instead of typing, Tab or Left instead of minus. In a request that is only
        // that step and its Return, the wrong step itself never goes either (review of 41693d25).
        for (said, first, keys) in [("type “hello” and press Enter", click(1, "e1"), vec![]),
            ("press minus then Enter", press_key(1, "tab"), Vec::<serde_json::Value>::new()),
            ("press - then Enter", press_key(1, "left"), vec![])] {
            let first = Arc::new(std::sync::Mutex::new(Some(first)));
            let d = decider(move |n, r| Ok(match n {
                0 => { let mut p = first.lock().unwrap().take().unwrap(); p.view = view_of(r); p }
                1 | 2 => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(keys_sent(&r), keys, "{said}");
            assert_eq!(r.count("driver/act"), 0, "{said}");
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],
                "That wasn't exactly the step you asked for, so I didn't do it", "{said}");
        }
        // The first step is checked on its own even when a step follows the Return (review of 7f4ac432).
        let d = decider(|n, r| Ok(match n { 0 => press_key(view_of(r), "tab"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "press - then Enter, then click OK").await;
        let seen = r.app.goal_over().await;
        assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new());
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],
            "That wasn't exactly the step you asked for, so I didn't do it");
        // A comma alone makes nothing longer (review of 26332ff5).
        let d = decider(|n, r| Ok(match n { 0 => press_key(view_of(r), "tab"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "in this box, press - then Enter").await;
        r.app.goal_over().await;
        assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new());
        // A step the Host can't read before the one named ahead of the Return stops the request before any input
        // (review of 36583478: the model's steps on the way were free).
        let d = decider(|n, r| Ok(match n { 0 => press_key(view_of(r), "tab"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "focus the box, press - then Enter").await;
        let seen = r.app.goal_over().await;
        assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new());
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], UNCLEAR);
        // The right step first: the Return follows it, once.
        for (said, first, keys) in [("type “hello” and press Enter", type_text(1, None, "v1"), vec![json!("return")]),
            ("press minus then Enter", press_key(1, "minus"), vec![json!("minus"), json!("return")]),
            ("press - then Enter", press_key(1, "minus"), vec![json!("minus"), json!("return")])] {
            let first = Arc::new(std::sync::Mutex::new(Some(first)));
            let d = decider(move |n, r| Ok(match n {
                0 => { let mut p = first.lock().unwrap().take().unwrap(); p.view = view_of(r); p }
                1 => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), keys, "{said}");
        }
        // A chain the Host can't bind ("scroll down and press enter") gets no Return at all.
        let d = decider(|n, r| Ok(match n { 0 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "scroll down and press enter").await;
        r.app.goal_over().await;
        assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_cursor_chain_never_replaces_a_box_before_its_return() {
        // Review of f2fa1fd7: the model replaced Note instead of typing at the cursor, and Return followed.
        for first in [replace_field(1, "e2", "v1"), type_text(1, Some("e2"), "v1")] {
            let first = Arc::new(std::sync::Mutex::new(Some(first)));
            let d = decider(move |n, r| Ok(match n {
                0 => { let mut p = first.lock().unwrap().take().unwrap(); p.view = view_of(r); p }
                1 | 2 => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type “hello” and press Enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 0, "nothing at all goes");
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],
                "I'd have typed somewhere other than the cursor, so I didn't. Say which box, like type “hi” into Message");
        }
    }

    #[tokio::test]
    async fn only_a_verified_step_unlocks_the_return_after_it() {
        // Review of f2fa1fd7: a not_checked or no_visible_change typing receipt unlocked Return.
        for status in ["not_checked", "no_visible_change"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] == 1 { a["status"] = json!(status); }
                Some(a)
            });
            let d = decider(|n, r| Ok(match n { 0 => type_text(view_of(r), None, "v1"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type “hello” and press Enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new(), "{status}");
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"],
                "I tried to type that once but couldn't confirm it went in, so I stopped", "{status}");
        }
        // Uncertain, then Continue: still no Return.
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/act" && p["binding"]["view"] == 1 { a["status"] = json!("uncertain"); }
            Some(a)
        });
        let d = decider(|n, r| Ok(match n { 0 => type_text(view_of(r), None, "v1"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type “hello” and press Enter").await;
        r.app.until(|v| v["phase"] == "held").await;
        r.app.send("continue", json!({})).await;
        r.app.goal_over().await;
        assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_return_after_a_click_is_refused_before_the_click() {
        // Review of f2fa1fd7: "click Blue" accepted "Blue adapter". Primitive review of 9c8bb0f3: nothing proves where
        // a Return after a click goes, so "click Blue and press enter" sends nothing at all, even with exactly one
        // control named "Blue" on screen.
        let screen = |labels: &'static [&'static str]| Arc::new(move |m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/observe" {
                let els: Vec<_> = labels.iter().enumerate().map(|(i, l)| json!({"ref":format!("b{i}"),"role":"AXButton",
                    "label":l,"enabled":true,"frame":[1, 1 + 8 * i as i64, 5, 5],"value":null,"actions":["press"]})).collect();
                a["elements"] = json!(els);
            }
            Some(a)
        });
        for (labels, acts, keys) in [(&["Blue adapter"][..], 0, vec![]), (&["Delete Blue"][..], 0, vec![]),
            (&["Blue", "Blue"][..], 0, vec![]), (&["Blue", "Red"][..], 0, vec![])] {
            let d = decider(|n, r| Ok(match n { 0 => click(view_of(r), "b0"), 1 | 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, screen(labels), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "click Blue and press enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!((r.count("driver/act"), keys_sent(&r)), (acts, keys), "{labels:?}");
            assert_eq!(last_text(&seen), CLICK_RETURN, "{labels:?}");
        }
    }

    #[tokio::test]
    async fn a_quoted_shift_enter_after_typing_goes_as_asked() {
        // Review of f2fa1fd7: the right chord was refused because the step before it read as "press v2".
        for (proposed, keys) in [("shift+return", vec![json!("shift+return")]), ("return", vec![])] {
            let d = decider(move |n, r| Ok(match n { 0 => type_text(view_of(r), None, "v1"), 1 => press_key(view_of(r), proposed), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "type “hello” and press “Shift+Enter”").await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), keys, "{proposed}");
        }
    }

    // Review of 41693d25 (Asstra): a named Return gated only Return keys. Tab, Escape, Backspace, ⌘A or a click
    // went in its place or after it, and Finish said "All done" with no Return pressed.

    /// Runs `said` with the model proposing `steps` in order (then Finish), and returns the keys sent, the number
    /// of acts, and the last sentence.
    async fn named_return_run(said: &str, steps: Vec<Proposal>) -> (Vec<serde_json::Value>, usize, serde_json::Value) {
        let steps = Arc::new(std::sync::Mutex::new(steps.into_iter()));
        let d = decider(move |_, r| Ok(match steps.lock().unwrap().next() {
            Some(mut p) => { p.view = view_of(r); p }
            None => finish(view_of(r)),
        }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, said).await;
        let seen = r.app.goal_over().await;
        (keys_sent(&r), r.count("driver/act"), seen.last().unwrap()["message"]["spans"][0]["text"].clone())
    }

    #[tokio::test]
    async fn once_return_is_due_nothing_else_goes_in_its_place() {
        let others = || vec![press_key(1, "tab"), press_key(1, "backspace"), press_key(1, "left"), press_key(1, "escape"),
            press_key(1, "cmd+a"), click(1, "e1")];
        for other in others() {
            let what = format!("{:?}", other.verb);
            let (keys, acts, said) = named_return_run("type “hello” and press Enter", vec![type_text(1, None, "v1"), other]).await;
            assert_eq!((keys, acts), (vec![], 1), "{what}");
            assert_eq!(said, "Return was next, so I didn't do anything else", "{what}");
        }
        for (said, want) in [("press Enter", "Return"), ("press Shift+Enter", "⇧Return")] {
            for other in others() {
                let what = format!("{said}: {:?}", other.verb);
                let (keys, acts, says) = named_return_run(said, vec![other]).await;
                assert_eq!((keys, acts), (vec![], 0), "{what}");
                assert_eq!(says, format!("{want} was next, so I didn't do anything else"), "{what}");
            }
        }
        // The right Return still goes.
        let (keys, _, said) = named_return_run("press Shift+Enter", vec![press_key(1, "shift+return")]).await;
        assert_eq!((keys, said), (vec![json!("shift+return")], json!("Pressed ⇧Return")));
    }

    #[tokio::test]
    async fn the_return_that_ends_a_request_ends_it() {
        for other in [press_key(1, "tab"), press_key(1, "backspace"), press_key(1, "left"), click(1, "e1"), press_key(1, "return")] {
            let what = format!("{:?}", other.verb);
            let (keys, acts, said) = named_return_run("type “hello” and press Enter", vec![type_text(1, None, "v1"), press_key(1, "return"), other.clone()]).await;
            assert_eq!((keys, acts, said), (vec![json!("return")], 2, json!("Pressed Return")), "{what}");
            let (keys, acts, said) = named_return_run("press Enter please", vec![press_key(1, "return"), other]).await;
            assert_eq!((keys, acts, said), (vec![json!("return")], 1, json!("Pressed Return")), "{what}");
        }
        // Words after the Return ask for more, so the request goes on past it.
        let (keys, _, said) = named_return_run("press Enter then press Tab", vec![press_key(1, "return"), press_key(1, "tab")]).await;
        assert_eq!((keys, said), (vec![json!("return"), json!("tab")], json!("All done")));
    }

    #[tokio::test]
    async fn finish_before_the_named_return_is_not_done() {
        // Finish names the step it skipped: the Return, or the typing before it.
        for (said, steps, acts, want) in [("type “hello” and press Enter", vec![type_text(1, None, "v1")], 1, "I didn't press Return, so that isn't done"),
            ("type “hello” and press Enter", vec![], 0, "I didn't type that, so that isn't done"), ("press Enter", vec![], 0, "I didn't press Return, so that isn't done")] {
            let (keys, n, says) = named_return_run(said, steps).await;
            assert_eq!((keys, n), (vec![], acts), "{said}");
            assert_eq!(says, want, "{said}");
        }
        // Without a named Return, Finish is the model's to say (#305 words it "Typed at the cursor").
        let (_, acts, says) = named_return_run("type “hello”", vec![type_text(1, None, "v1")]).await;
        assert_eq!(acts, 1);
        assert_ne!(says, "I didn't press Return, so that isn't done");
    }

    /// The keys of every press the helper was asked for, in order.
    fn keys_sent(r: &Rig) -> Vec<serde_json::Value> {
        r.log.lock().unwrap().iter().filter(|(m, p)| m == "driver/act" && p["proposal"]["verb"] == "press_key")
            .map(|(_, p)| p["proposal"]["keys"].clone()).collect()
    }

    /// Every act's verb and, for keys, the combo: "return", "tab", "click", "type".
    fn acts_sent(r: &Rig) -> Vec<String> {
        r.log.lock().unwrap().iter().filter(|(m, _)| m == "driver/act")
            .map(|(_, p)| match p["proposal"]["verb"].as_str().unwrap() {
                "press_key" => p["proposal"]["keys"].as_str().unwrap().to_string(),
                "type_text" => "type".into(),
                v => v.to_string(),
            }).collect()
    }

    #[tokio::test]
    async fn words_after_a_named_return_end_the_request_or_name_its_one_next_step() {
        // Review of 7f4ac432: an unrecognized suffix turned off both the end on Return and the first-step check.
        let plan = |steps: Vec<Proposal>| {
            let steps = Arc::new(steps);
            decider(move |n, r| Ok(match steps.get(n) {
                Some(p) => { let mut p = p.clone(); p.view = view_of(r); p }
                None => finish(view_of(r)),
            }), false)
        };
        let ret = || press_key(1, "return");
        for (said, steps, acts, says) in [
            ("press Enter only", vec![ret(), click(1, "e1")], vec!["return"], "Pressed Return"),
            ("press Enter once", vec![ret(), press_key(1, "backspace")], vec!["return"], "Pressed Return"),
            ("press Enter for me", vec![ret(), click(1, "e1")], vec!["return"], "Pressed Return"),
            ("press minus then Enter for me", vec![press_key(1, "tab"), press_key(1, "minus"), ret()], vec![],
                "That wasn't exactly the step you asked for, so I didn't do it"),
            ("type “hello” and press Enter for me", vec![press_key(1, "tab"), type_text(1, None, "v1"), ret()], vec![],
                "That wasn't exactly the step you asked for, so I didn't do it"),
            ("press minus then Enter for me", vec![press_key(1, "minus"), ret(), press_key(1, "tab")], vec!["minus", "return"], "Pressed Return"),
            // One step named after it: exactly that step, once, and the request ends on it.
            ("press Enter then press Tab", vec![ret(), press_key(1, "backspace")], vec!["return"],
                "That wasn't exactly the step you asked for, so I didn't do it"),
            ("press Enter then press Tab", vec![ret(), finish(1)], vec!["return"], "I didn't press Tab, so that isn't done"),
            ("press Enter then press Tab", vec![ret(), press_key(1, "tab"), press_key(1, "tab")], vec!["return", "tab"], "All done"),
            ("press Enter then press Tab", vec![press_key(1, "tab"), ret()], vec![], "Return was next, so I didn't do anything else"),
            // Anything the Host can't bind to one step: nothing at all.
            ("press Enter twice", vec![ret(), ret()], vec![], ""),
            ("press Enter then press Tab and click OK", vec![ret(), press_key(1, "tab")], vec![], ""),
            ("press Enter but don't click anything, then press Tab", vec![ret(), press_key(1, "tab")], vec![], ""),
            // A prohibition, a stop or a condition beside the Return is never read past (review of 36583478).
            ("press Enter and stop", vec![ret(), press_key(1, "tab")], vec![], ""),
            ("press Enter but don't click anything", vec![ret(), click(1, "e1")], vec![], ""),
        ] {
            let mut r = rig(plan(steps), Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(acts_sent(&r), acts, "{said}");
            let says = if says.is_empty() { UNCLEAR } else { says };
            assert_eq!(last_text(&seen), says, "{said}");
        }
    }

    #[tokio::test]
    async fn the_step_before_a_named_return_goes_once_and_must_be_verified() {
        // Review of 7f4ac432: an unverified first step was retried, and the second, verified one unlocked Return.
        // (A click before a Return is refused before it goes: `a_return_after_a_click_is_refused_before_the_click`.)
        for (said, first, status) in [("type “hello” and press Enter", type_text(1, None, "v1"), "not_checked"),
            ("type “hello” and press Enter", type_text(1, None, "v1"), "no_visible_change"),
            ("press minus then Enter", press_key(1, "minus"), "no_visible_change")] {
            let first = Arc::new(first);
            let f = first.clone();
            let d = decider(move |n, r| Ok(match n {
                0 | 1 => { let mut p = (*f).clone(); p.view = view_of(r); p }
                2 => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let reply: Arc<Reply> = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] == 1 { a["status"] = json!(status); }
                Some(a)
            });
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let seen = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 1, "{said} {status}: the step went once, nothing after");
            let says = last_text(&seen);
            assert!(says.starts_with("I tried to ") && says.ends_with(" once but couldn't confirm it went in, so I stopped"), "{said} {status}: {says}");
        }
        // Uncertain, then Continue: the step is not repeated and Return never goes.
        for (said, first) in [("type “hello” and press Enter", type_text(1, None, "v1")), ("press minus then Enter", press_key(1, "minus"))] {
            let first = Arc::new(first);
            let f = first.clone();
            let d = decider(move |n, r| Ok(match n {
                0 | 1 => { let mut p = (*f).clone(); p.view = view_of(r); p }
                _ => press_key(view_of(r), "return"),
            }), false);
            let reply = Arc::new(|m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" && p["binding"]["view"] == 1 { a["status"] = json!("uncertain"); }
                Some(a)
            });
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            r.app.until(|v| v["phase"] == "held").await;
            r.app.send("continue", json!({})).await;
            let seen = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 1, "{said}");
            let says = last_text(&seen);
            assert!(says.starts_with("I tried to ") && says.ends_with(" once but couldn't confirm it went in, so I didn't go on"), "{said}: {says}");
        }
    }

    #[tokio::test]
    async fn an_act_goes_only_through_a_fence_open_for_its_generation_with_capabilities_still_on() {
        // Primitive review of c83f2a78: an Ok fence reply that left the fence closed, or supervised pulled while the
        // fence request was outstanding, still reached driver/act.
        for case in ["closed", "other_generation", "revoked"] {
            let pulled: Arc<std::sync::OnceLock<Arc<std::sync::atomic::AtomicBool>>> = Arc::new(std::sync::OnceLock::new());
            let p2 = pulled.clone();
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/fence" && p["open"] == true {
                    match case {
                        "closed" => a["open"] = json!(false),
                        "other_generation" => a["planning_generation"] = json!(p["planning_generation"].as_u64().unwrap() + 7),
                        _ => p2.get().unwrap().store(false, Ordering::SeqCst),
                    }
                }
                Some(a)
            });
            let d = decider(|_, r| Ok(press_key(view_of(r), "return")), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            pulled.set(r.supervised.clone()).unwrap();
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "press Enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 0, "{case}");
            assert!(!last_text(&seen).starts_with("Pressed"), "{case}: {seen:?}");
        }
    }

    #[tokio::test]
    async fn an_unconfirmed_return_is_never_reported_pressed() {
        // Primitive review of c83f2a78: "not checked" and "no visible change" were reported as a Return that went.
        for status in ["not_checked", "no_visible_change"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/act" { a["status"] = json!(status); }
                Some(a)
            });
            let d = decider(|_, r| Ok(press_key(view_of(r), "return")), false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "press Enter").await;
            let seen = r.app.goal_over().await;
            assert_eq!(r.count("driver/act"), 1, "{status}");
            assert_eq!(last_text(&seen), "I tried to press Return once but couldn't confirm it went in, so I stopped", "{status}");
        }
    }

    #[tokio::test]
    async fn a_return_interrupted_before_approval_is_not_reported_pressed() {
        // Review of 7f4ac432: takeover before approval, then Continue, said "I already pressed Return for that".
        for how in ["takeover", "pause"] {
            let d = decider(|_, r| Ok(press_key(view_of(r), "return")), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            goal(&mut r.app, "press Enter").await;
            r.app.until(is_confirm).await;
            if how == "takeover" {
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
                r.app.until(|v| v["phase"] == "held").await;
            } else {
                r.app.send("pause", json!({})).await;
                r.app.until(|v| v["phase"] == "paused").await;
                r.app.send("resume", json!({})).await;
                r.app.until(|v| v["state"] == "ready").await;
            }
            assert_eq!(r.count("driver/act"), 0, "{how}");
            r.app.send("continue", json!({})).await;
            // Nothing went, so the Return is asked for again rather than reported done.
            let seen = r.app.until(|v| is_confirm(v) || v["phase"] == "ready" && v.get("state").is_none()).await;
            let second = seen.last().unwrap().clone();
            if how == "pause" {
                // Pause ends the goal: Continue starts nothing, and nothing claims a Return went.
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert_eq!(r.count("driver/act"), 0);
                assert!(!r.app.lines.iter().any(|v| v.to_string().contains("already pressed")), "{:?}", r.app.lines);
                continue;
            }
            assert!(is_confirm(&second), "{how}: {seen:?}");
            assert_eq!(r.count("driver/act"), 0, "{how}");
            r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,
                "action_id":second["action_id"],"approved":true}}));
            let seen = r.app.goal_over().await;
            assert_eq!(acts_sent(&r), vec!["return"], "{how}");
            assert_eq!(last_text(&seen), "Pressed Return", "{how}");
        }
        // A zero-effect receipt never says it went.
        let reply = Arc::new(|m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/act" { a["effects"] = json!(0); }
            Some(a)
        });
        let d = decider(|_, r| Ok(press_key(view_of(r), "return")), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "press Enter").await;
        let seen = r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 1);
        assert_eq!(last_text(&seen), "I tried to press Return once but couldn't confirm it went in, so I stopped");
    }

    #[tokio::test]
    async fn a_named_modified_return_binds_the_planner_with_or_without_a_named_box() {
        // Review of 0a6cd613: with no named box, or with spoken spellings, a planner's plain Return was admitted.
        for said in ["press shift+return", "type hello and press shift+return",
            "type hello into Note and press shift plus return twice", "type hello into Note and press return while holding shift",
            "type hello into Note and press ⇧↩ twice", "type hello into Note and press shift+fn+return twice"] {
            let d = decider(|n, r| Ok(match n {
                0 if r.goal.contains("Note") => replace_field(view_of(r), "e2", "v1"),
                0 if r.goal.to_lowercase().starts_with("type") => type_text(view_of(r), None, "v1"),
                0 | 1 => press_key(view_of(r), "return"),
                _ => finish(view_of(r)),
            }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), Vec::<serde_json::Value>::new(), "{said}");
        }
    }

    #[tokio::test]
    async fn the_same_modifiers_in_any_order_are_the_same_chord_and_still_go_once() {
        for (said, planned, sent) in [("press shift+cmd+return", "cmd+shift+return", "cmd+shift+return"),
            ("press cmd+shift+return", "shift+cmd+return", "cmd+shift+return"),
            ("press fn+shift+return", "fn+shift+return", "shift+fn+return")] {
            let d = decider(move |n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 | 2 => press_key(view_of(r), planned), _ => finish(view_of(r)) }), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("type hello into Note and {said}")).await;
            r.app.goal_over().await;
            assert_eq!(keys_sent(&r), vec![json!(sent)], "{said}");
        }
    }

    #[tokio::test]
    async fn a_literal_key_before_enter_is_planned_and_pressed_first() {
        for (said, key) in [("press - then Enter", "minus"), ("press + then Enter", "shift+equal")] {
            let d = decider(move |n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), key), 2 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
            let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &format!("type hello into Note and {said}")).await;
            r.app.goal_over().await;
            assert!(d.calls.load(Ordering::SeqCst) >= 2, "{said}: the key is planned, not skipped");
            let sent = keys_sent(&r);
            assert_eq!(sent.first(), Some(&json!(key)), "{said}: {sent:?}");
        }
    }

    #[tokio::test]
    async fn a_planner_answering_plain_return_to_a_spoken_shift_return_is_refused() {
        // "…then press shift+return twice" isn't a bare key command, so it is planned. The model answers
        // plain Return: under Autopilot the Host still refuses, since the person's words name ⇧Return.
        let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), 1 => press_key(view_of(r), "return"), _ => finish(view_of(r)) }), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and then press shift+return twice").await;
        let seen = r.app.goal_over().await;
        assert_eq!(return_acts(&r), 0);
        // "twice" can't be one Return: nothing goes, not even the edit (reviews of 7f4ac432 and 26332ff5).
        assert_eq!(r.count("driver/act"), 0);
        assert!(seen.last().unwrap()["message"]["spans"][0]["text"].as_str().unwrap().starts_with("I couldn't tell exactly what you want after typing"));
    }

    #[tokio::test]
    async fn a_spoken_shift_return_goes_as_shift_return_without_the_planner() {
        let d = decider(|n, r| Ok(match n { 0 => replace_field(view_of(r), "e2", "v1"), _ => press_key(view_of(r), "return") }), false);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, Ordering::SeqCst);
        goal(&mut r.app, "type hello into Note and press shift+return").await;
        let seen = r.app.goal_over().await;
        assert_eq!(d.calls.load(Ordering::SeqCst), 1, "only the edit is planned");
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "Typed and pressed ⇧Return");
        let log = r.log.lock().unwrap();
        let sent: Vec<_> = log.iter().filter(|(m, p)| m == "driver/act" && p["proposal"]["verb"] == "press_key")
            .map(|(_, p)| (p["proposal"]["keys"].clone(), p["into"].clone())).collect();
        assert_eq!(sent, vec![(json!("shift+return"), json!("e2"))]);
    }

    #[tokio::test]
    async fn a_box_that_isnt_there_is_named_before_any_model_call() {
        let d = decider(click_then_finish, false);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "type hello in the chat box").await;
        let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
        let last = reply.last().unwrap();
        assert_eq!(last["message"]["kind"], "steer", "{reply:?}");
        assert_eq!(last["message"]["spans"][0]["text"], "I couldn't find “chat box”. Boxes I can see: Note");
        assert_eq!(d.calls.load(Ordering::SeqCst), 0);
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    #[tokio::test]
    async fn note_refuses_unknown_handles_and_substitutes_before_a_cue() {
        for proposal in [replace_field(1, "e2", "v2"), replace_field(1, "e1", "v1"), click(1, "e1")] {
            let d = decider(move |_, _| Ok(proposal.clone()), false);
            let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
            goal(&mut r.app, "type Sample into Note").await;
            let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
            assert_eq!(reply.last().unwrap()["message"]["kind"], "steer", "{reply:?}");
            assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
        }
    }

    fn type_text(view: u64, target: Option<&str>, value: &str) -> Proposal {
        prop(view, Verb::TypeText { target: target.map(Into::into), value: value.into() })
    }
    fn press_key(view: u64, keys: &str) -> Proposal {
        prop(view, Verb::PressKey { keys: keys.into() })
    }

    #[tokio::test]
    async fn type_text_without_a_target_is_dispatched_and_resolved_locally() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { type_text(v, None, "v1") } else { finish(v) }) }, false);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Type “hello there”").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(d.goals.lock().unwrap()[0],
            "Type v1 at the current cursor using type_text with value v1. Omit ref and at. Do not click, replace or submit.");
        assert_eq!(confirm["message"]["spans"][0]["text"], "Type “hello there”?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"] == "Typing “hello there”"), "{seen:?}");
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["value"], "hello there");
        assert_eq!(act["proposal"], json!({"verb":"type_text","view":1,"value":"v1"}));
    }

    #[tokio::test]
    async fn type_text_names_its_target_and_long_text_is_cut_in_the_shelf() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { type_text(v, Some("e2"), "v1") } else { finish(v) }) }, false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Write “abcdefghijklmnopqrstuvwxyz0123456789” in the note").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Type “abcdefghijklmnopqrstuvwxyz0123…”?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.goal_over().await;
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["proposal"], json!({"verb":"type_text","view":1,"ref":"e2","value":"v1"}));
        assert_eq!(act["value"], "abcdefghijklmnopqrstuvwxyz0123456789");
    }

    #[tokio::test]
    async fn type_text_with_a_ref_not_on_screen_is_refused_before_a_cue() {
        let d = decider(|_, r| Ok(type_text(view_of(r), Some("e9"), "v1")), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Write “hi” in the note").await;
        r.app.goal_over().await;
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    #[tokio::test]
    async fn an_unconfirmed_act_never_ends_as_all_done_and_typing_never_aims_at_a_control() {
        // Primitive review of 0a262acf: typing aimed at a button went in and Finish said "All done"; two scrolls the
        // helper couldn't confirm, on an unchanged screen, went in and Finish said "All done".
        use crate::apex_driver::decision::Direction;
        for (kind, status, acts, says) in [
            ("button", "not_checked", vec![], "That isn't somewhere I can type, so I didn't type anything"),
            ("type", "not_checked", vec!["type"], "I stopped there, but I couldn't confirm every step went in"),
            ("type", "no_visible_change", vec!["type"], "I stopped there, but I couldn't confirm every step went in"),
            ("type", "verified", vec!["type"], "All done"),
            ("scroll", "not_checked", vec!["scroll"], "I couldn't confirm the last scroll moved anything, so I stopped"),
            ("scroll", "no_visible_change", vec!["scroll"], "I couldn't confirm the last scroll moved anything, so I stopped"),
            ("scroll", "verified", vec!["scroll", "scroll"], "All done"),
            ("scroll-once", "not_checked", vec!["scroll"], "I stopped there, but I couldn't confirm every step went in"),
        ] {
            let reply: Arc<Reply> = Arc::new(move |m, p| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" {
                    a["elements"][0]["role"] = json!("AXList");
                    if kind == "button" { a["elements"][0]["role"] = json!("AXButton"); }
                    if kind == "type" {
                        a["elements"][1]["role"] = json!("AXTextArea");
                        a["elements"][1]["label"] = json!("Document");
                    }
                }
                if m == "driver/act" {
                    a["status"] = json!(status);
                    a["effects"] = json!(1);
                    a["detail"] = json!(if status == "verified" { "changed" } else { status });
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                let scroll = prop(v, Verb::Scroll { target: "e1".into(), steps: 3, direction: Direction::Down });
                Ok(match (n, kind) {
                    (0, "button") => type_text(v, Some("e1"), "v1"),
                    (0, "type") => type_text(v, Some("e2"), "v1"),
                    (0 | 1, "scroll") | (0, "scroll-once") => scroll,
                    _ => finish(v),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, match kind {
                "scroll" => "Scroll down the list twice",
                "scroll-once" => "Scroll down the list",
                _ => "Write “hello there” in the document",
            }).await;
            let seen = r.app.goal_over().await;
            assert_eq!(acts_sent(&r), acts, "{kind} {status}");
            assert_eq!(last_shelf(&seen), says, "{kind} {status}");
        }
    }

    #[tokio::test]
    async fn no_scroll_follows_one_the_helper_could_not_confirm() {
        // Primitive reviews of 0a262acf, ab9f59fb, 9c8bb0f3 and the 011479e5 candidate: after an unconfirmed scroll, a
        // clock elsewhere, a click in between, a reordered or relabelled list, a list moved whole or replaced, and an
        // unrelated control moving inside it each let a second scroll go. Now nothing the screen shows does: only the
        // helper's own proof of the scroll ("verified") lets another go, whatever moved in between.
        use crate::apex_driver::decision::Direction;
        let stopped = "I couldn't confirm the last scroll moved anything, so I stopped";
        for (case, status, acts, says) in [
            ("clock", "not_checked", vec!["scroll"], stopped),
            // A request to scroll cannot be used to click an unrelated button.
            ("click_between", "not_checked", vec!["scroll"], "I couldn't match that action to your request, so I stopped"),
            ("rows_moved", "not_checked", vec!["scroll"], stopped),
            ("floating_button", "no_visible_change", vec!["scroll"], stopped),
            ("other_list", "no_visible_change", vec!["scroll"], stopped),
            ("confirmed", "verified", vec!["scroll", "scroll"], "All done"),
        ] {
            let reply: Arc<Reply> = Arc::new(move |m, p| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" {
                    let view = p["view"].as_i64().unwrap();
                    a["elements"][0]["role"] = json!("AXList");
                    a["elements"][0]["frame"] = json!([0, 0, 50, 50]);
                    a["elements"].as_array_mut().unwrap().push(json!({"ref":"e3","role":"AXButton",
                        "label":format!("10:0{view}"),"enabled":true,"frame":[60,60,5,5],"value":null,"actions":["press"]}));
                    match case {
                        // The list's own rows moving the scrolled way is no proof either: the helper's is the only one.
                        "rows_moved" => a["elements"][1]["frame"] = json!([1, 20 - view, 5, 5]),
                        "floating_button" => a["elements"][2]["frame"] = json!([10, 40 - view, 5, 5]),
                        "other_list" if view > 1 => a["elements"][0]["label"] = json!("Conversation B"),
                        _ => {}
                    }
                }
                if m == "driver/act" && p["proposal"]["verb"] == "scroll" {
                    a["status"] = json!(status);
                    a["detail"] = json!(status);
                    if status == "verified" { a["effects"] = json!(1); }
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                let scroll = prop(v, Verb::Scroll { target: "e1".into(), steps: 3, direction: Direction::Down });
                Ok(match (case, n) {
                    ("click_between", 1) => click(v, "e3"),
                    ("click_between", 2) | (_, 0 | 1) => scroll,
                    _ => finish(v),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Scroll down the list twice").await;
            let seen = r.app.goal_over().await;
            assert_eq!(acts_sent(&r), acts, "{case}");
            assert_eq!(last_shelf(&seen), says, "{case}");
        }
    }

    #[tokio::test]
    async fn continue_keeps_an_unproven_scroll_and_never_says_all_done_after_it() {
        // Primitive review of 94d1cfe1: after an uncertain scroll ("delivery_uncertain", one effect) the goal held, and
        // Continue started it again with both marks cleared, so a second scroll went in, or Finish said "All done". The
        // marks belong to the goal: an uncertain receipt, or none at all before a takeover, keeps them across Continue.
        use crate::apex_driver::decision::Direction;
        let stopped = "I couldn't confirm the last scroll moved anything, so I stopped";
        let unproven = "I stopped there, but I couldn't confirm every step went in";
        for (how, next, acts, says) in [
            ("uncertain", "scroll", vec!["scroll"], stopped),
            ("uncertain", "finish", vec!["scroll"], unproven),
            ("no_receipt", "scroll", vec!["scroll"], stopped),
            ("no_receipt", "finish", vec!["scroll"], unproven),
            ("uncertain_click", "finish", vec!["click"], unproven),
            ("uncertain_click", "scroll", vec!["click"], "I couldn't match that action to your request, so I stopped"),
        ] {
            for autopilot in [true, false] {
                // "no_receipt": the act's answer is held back until after the takeover, and then it is "verified": a
                // receipt for an interrupted generation settles nothing.
                let late: Arc<StdMutex<Option<serde_json::Value>>> = Arc::default();
                let held_back = late.clone();
                let reply: Arc<Reply> = Arc::new(move |m, p| {
                    let mut a = default_reply(m, p)?;
                    if m == "driver/observe" && how != "uncertain_click" {
                        a["elements"][0]["role"] = json!("AXList");
                    }
                    if m == "driver/act" && p["binding"]["view"] == 1 {
                        if how == "no_receipt" {
                            *held_back.lock().unwrap() = Some(json!({"jsonrpc":"2.0","id":p["__id"],"result":a}));
                            return None;
                        }
                        a["status"] = json!("uncertain");
                        a["detail"] = json!("delivery_uncertain");
                        a["effects"] = json!(1);
                    }
                    Some(a)
                });
                let d = decider(move |n, r| {
                    let v = view_of(r);
                    let scroll = prop(v, Verb::Scroll { target: "e1".into(), steps: 3, direction: Direction::Down });
                    Ok(match (n, how, next) {
                        (0, "uncertain_click", _) => click(v, "e1"),
                        (0, _, _) | (1, _, "scroll") => scroll,
                        _ => finish(v),
                    })
                }, false);
                let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
                r.autopilot.store(autopilot, Ordering::SeqCst);
                // Continuing an uncertain click cannot authorize a different action.
                goal(&mut r.app, if how == "uncertain_click" { "Click Blue adapter" } else { "Scroll to the latest message" }).await;
                let approve = |r: &Rig, confirm: &serde_json::Value| r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed",
                    "params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
                if !autopilot {
                    let confirm = r.app.until(is_confirm).await.pop().unwrap();
                    approve(&r, &confirm);
                }
                if how == "no_receipt" {
                    while r.count("driver/act") == 0 { tokio::time::sleep(Duration::from_millis(5)).await; }
                    r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
                    r.app.until(|v| v["phase"] == "held").await;
                    let answer = late.lock().unwrap().take().unwrap();
                    r.helper_says(answer);
                } else {
                    r.app.until(|v| v["phase"] == "held").await;
                }
                r.app.send("continue", json!({})).await;
                let seen = r.app.goal_over().await;
                assert!(!seen.iter().any(is_confirm),"Continue cannot authorize another action");
                assert_eq!(acts_sent(&r), acts, "{how} {next} autopilot={autopilot}");
                assert_eq!(last_shelf(&seen), says, "{how} {next} autopilot={autopilot}");
            }
        }
    }

    #[tokio::test]
    async fn no_click_is_armed_for_a_return() {
        // Primitive review of 9c8bb0f3: a click is confirmed by a change in the clicked control itself, so it never
        // proves the field a Return would go into. "click Pay Now and press Enter" sends nothing and arms nothing,
        // and "press Enter then click Pay Now" never arms its click either.
        for word in ["Pay", "Play"] {
        let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
            let mut a = default_reply(m, p)?;
            if m == "driver/observe" {
                a["elements"][0]["label"] = json!(word);
                let mut row = a["elements"][0].clone();
                row["label"] = json!(format!("{word} Now"));
                row["ref"] = json!("e3");
                row["frame"] = json!([1, 17, 5, 5]);
                a["elements"].as_array_mut().unwrap().push(row);
            }
            Some(a)
        });
        for (said, first, want) in [(format!("click {word} Now and press Enter"), "click", 0), (format!("press Enter then click {word} Now"), "return", 2)] {
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match (n, first) {
                    (0, "click") | (1, "return") => click(v, "e3"),
                    (0, _) | (1, _) => press_key(v, "return"),
                    _ => finish(v),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply.clone(), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, &said).await;
            let (seen, cards) = paid(&mut r).await;
            assert_eq!(cards, if word == "Pay" { want } else { 0 }, "{said}");
            let log = r.log.lock().unwrap();
            let acts: Vec<&serde_json::Value> = log.iter().filter(|(m, _)| m == "driver/act").map(|(_, p)| p).collect();
            assert_eq!(acts.len(), want, "{said}: {acts:?}");
            assert!(acts.iter().all(|a| a.get("arm").is_none()), "{said}: {acts:?}");
            if want == 0 { assert_eq!(last_text(&seen), CLICK_RETURN, "{said}"); }
        }
        }
    }

    #[tokio::test]
    async fn typing_never_carries_a_return_or_tab() {
        // Primitive review of c83f2a78: "hello\n\n" previewed as "hello" and the helper typed two Returns. Neither
        // verb carries a control key: nothing is cued or sent.
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { type_text(v, None, "v1") } else { finish(v) }) }, false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Write “line one\n\tline two” in the document").await;
        let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
        assert_eq!(reply.last().unwrap()["message"]["kind"], "steer", "{reply:?}");
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));

        let d = decider(|_, r| Ok(replace_field(view_of(r), "e2", "v1")), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Write “line one\nline two” in the note").await;
        let reply = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
        assert_eq!(reply.last().unwrap()["message"]["kind"], "steer", "{reply:?}");
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    #[test]
    fn type_text_literal_rules() {
        use crate::apex_driver::decision::type_text_literal_ok as ok;
        // Typing is literal text only: a Return or Tab is always its own step (primitive review of c83f2a78).
        assert!(!ok("a\nb\tc"));
        assert!(!ok("hello\n"));
        assert!(!ok("hello\t"));
        assert!(ok("a b c"));
        assert!(ok(&"x".repeat(4000)));
        assert!(!ok(&"x".repeat(4001)));
        assert!(!ok(""));
        assert!(!ok("a\rb"));
        assert!(!ok("a\u{1b}b"));
        assert!(!ok("a\u{2028}b"));
    }

    #[tokio::test]
    async fn press_key_needs_no_element_and_says_what_it_presses() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { press_key(v, "cmd+t") } else { finish(v) }) }, false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press Command+T").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Press ⌘T?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let seen = r.app.goal_over().await;
        assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"] == "Pressing ⌘T"), "{seen:?}");
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["proposal"], json!({"verb":"press_key","view":1,"keys":"cmd+t"}));
        assert!(act["value"].is_null());
    }

    #[tokio::test]
    async fn typed_text_stays_in_the_host_and_is_resolved_locally() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { replace_field(v, "e2", "v1") } else { finish(v) }) }, false);
        let mut r = rig(d.clone(), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Type \"secret words\" into the note").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(d.goals.lock().unwrap()[0], "Type v1 into the note. One step only: use replace_field with ref e2 and value v1. No click or submit.");
        assert!(!confirm.to_string().contains("secret"));
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let seen = r.app.goal_over().await;
        assert!(!seen.iter().any(|v| v.to_string().contains("secret")));
        let log = r.log.lock().unwrap();
        let act = log.iter().find(|(m, _)| m == "driver/act").unwrap().1.clone();
        assert_eq!(act["value"], "secret words");
        assert_eq!(act["proposal"]["value"], "v1");
    }

    #[tokio::test]
    async fn pr1_flows_still_answer_with_seq_and_unknown_ops_end_the_session() {
        let mut r = rig(decider(click_then_finish, false), Level::Preview, false, default(), |_| {}).await;
        for (op, state) in [("pause", "paused"), ("mute", "paused"), ("resume", "ready"), ("unmute", "ready")] {
            let seq = r.app.send(op, json!({})).await;
            let mut v = r.app.next().await;
            while v["event"].is_string() { v = r.app.next().await; }
            assert_eq!((v["state"].clone(), v["seq"].clone()), (json!(state), json!(seq)), "{op}");
        }
        r.app.send("approve", json!({})).await;
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_none());
    }

    #[tokio::test]
    async fn dial_is_forwarded_and_refused_while_a_cue_is_pending() {
        let reply: Arc<Reply> = Arc::new(|m, p| if m == "driver/dial" { Some(json!({"value":0.4,"min":0,"max":1})) } else { default_reply(m, p) });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        let v = r.app.next().await;
        // The reply keeps the session's state so the app's reply decoder accepts it.
        assert_eq!((v["state"].clone(), v["max"].clone(), v["seq"].clone()), (json!("ready"), json!(1), json!(2)));
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(is_confirm).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"set","value":0.5})).await;
        let v = r.app.next().await;
        assert_eq!((v["state"].clone(), v["refused"].clone()), (json!("ready"), json!("not_allowed")));
        assert_eq!(r.count("driver/dial"), 1);
    }

    #[tokio::test]
    async fn dial_release_cannot_commit_a_pending_value_after_revocation() {
        let reply: Arc<Reply> = Arc::new(|m, p| if m == "driver/dial" { Some(json!({"value":0.4,"min":0,"max":1})) } else { default_reply(m, p) });
        // Preview-only session: decide on, supervised off.
        let mut r = rig(decider(click_then_finish, false), Level::Preview, false, reply.clone(), |_| {}).await;
        for (op, args) in [("begin", json!({"view":1,"ref":"e1","dial_op":"begin"})), ("set", json!({"view":1,"ref":"e1","dial_op":"set","value":0.5}))] {
            r.app.send("dial", args).await;
            let v = r.app.next().await;
            assert_eq!((v["state"].clone(), v["refused"].clone()), (json!("ready"), json!("not_allowed")), "{op}");
        }
        assert_eq!(r.count("driver/dial"), 0);
        // A preview profile cannot drive a dial even with the global switch on.
        r.supervised.store(true, Ordering::SeqCst);
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        assert_eq!(r.app.next().await["refused"], json!("not_allowed"));
        assert_eq!(r.count("driver/dial"), 0);

        // Numeric fields defer the actual write until release. Revoke after
        // the last set, so there is no intervening command to catch it.
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        assert_eq!(r.app.next().await["max"], json!(1));
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"set","value":0.5})).await;
        assert_eq!(r.app.next().await["max"], json!(1));
        r.supervised.store(false, Ordering::SeqCst);
        for op in ["end", "set", "revert"] {
            let mut args = json!({"view":1,"ref":"e1","dial_op":op});
            if op == "set" { args["value"] = json!(0.6); }
            r.app.send("dial", args).await;
            assert_eq!(r.app.next().await["refused"], json!("not_allowed"), "{op}");
        }
        for _ in 0..50 {
            if r.count("driver/fence") > 0 { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(r.log.lock().unwrap().iter().any(|(m,p)| m == "driver/fence" && p["open"] == false));
        let ops: Vec<String> = r.log.lock().unwrap().iter()
            .filter(|(m, _)| m == "driver/dial")
            .map(|(_, p)| p["op"].as_str().unwrap_or_default().to_string())
            .collect();
        assert_eq!(ops, ["begin", "set"]);
    }

    #[tokio::test]
    async fn island_rects_go_to_the_helper_as_a_rects_only_fence_update() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        r.app.send("island_rects", json!({"rects":[[10,20,300,40]]})).await;
        assert_eq!(r.app.next().await["state"], "ready");
        for _ in 0..50 {
            if r.count("driver/fence") > 0 { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let log = r.log.lock().unwrap();
        let fence = log.iter().find(|(m, _)| m == "driver/fence").unwrap().1.clone();
        // No open/generation: it must not close a fence or void an approval.
        assert_eq!(fence["island_rects"], json!([[10,20,300,40]]));
        assert!(fence.get("open").is_none() && fence.get("planning_generation").is_none());
    }

    /// Every line shape the host sends the app, across the main flows. The Swift app's
    /// `C3TranscriptTests` decodes this same file, so a wire change on either side fails a test.
    /// Regenerate with `APEX_WRITE_FIXTURES=1 cargo test -p apex-host --lib --features apexdriver-preview c3_transcript`.
    #[tokio::test]
    async fn c3_transcript_matches_the_committed_fixture_the_app_decodes() {
        const FIXTURE: &str = include_str!("../../../../docs/apexdriver/fixtures/c3-host-lines.jsonl");
        fn normalise(v: &mut serde_json::Value, session: &str) {
            match v {
                serde_json::Value::String(s) if s == session => *s = "a".repeat(64),
                serde_json::Value::Object(map) => {
                    for (k, x) in map.iter_mut() {
                        if k == "action_id" || k == "panel_id" { *x = json!("b".repeat(32)); } else { normalise(x, session); }
                    }
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(|x| normalise(x, session)),
                _ => {}
            }
        }
        let mut all: Vec<String> = Vec::new();
        let mut collect = |app: App| {
            for mut v in app.lines {
                normalise(&mut v, &app.session);
                all.push(v.to_string());
            }
        };
        // 1. Supervised click → approve → finish, with dial, rects, pause/resume, mute, stop.
        let reply: Arc<Reply> = Arc::new(|m, p| if m == "driver/dial" { Some(json!({"value":0.4,"min":0,"max":1})) } else { default_reply(m, p) });
        let mut r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}, "cloud", false).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        r.app.next().await;
        r.app.send("island_rects", json!({"rects":[[10,20,300,40]]})).await;
        r.app.next().await;
        r.app.send("voice_token", json!({"route":"openai"})).await;
        let minted = r.app.next().await;
        assert_eq!((minted["state"].clone(), minted["token"].clone(), minted["model"].clone()), (json!("ready"), json!("ek_test_token"), json!("gpt-4o-transcribe")));
        goal(&mut r.app, "press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"set","value":0.5})).await;
        r.app.next().await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.goal_over().await;
        for op in ["pause", "resume", "mute", "unmute", "stop"] {
            r.app.send(op, json!({})).await;
            r.app.until(|v| v["state"].is_string()).await;
        }
        collect(std::mem::replace(&mut r.app, App { r: BufReader::new(UnixStream::pair().unwrap().0), session: String::new(), seq: 0, seen: VecDeque::new(), lines: Vec::new() }));
        // 2. Takeover → held, then declined with Esc.
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let mut r = rig(decider(always_click, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        r.app.until(is_confirm).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/takeover","params":{"session":r.app.session,"reason":"pointer"}}));
        r.app.until(|v| v["phase"] == "held").await;
        r.app.send("continue", json!({})).await;
        r.app.next().await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":false}}));
        r.app.goal_over().await;
        collect(std::mem::replace(&mut r.app, App { r: BufReader::new(UnixStream::pair().unwrap().0), session: String::new(), seq: 0, seen: VecDeque::new(), lines: Vec::new() }));
        // 3. Preview level: point, then ask.
        for pick in 0..2 {
            let script = move |_: usize, r: &DecisionRequest| Ok(if pick == 0 { point(view_of(r), "e1") } else {
                prop(view_of(r), Verb::Ask { reason: crate::apex_driver::decision::AskReason::AmbiguousTarget, candidates: vec![] })
            });
            let mut r = rig(decider(script, false), Level::Preview, false, default(), |_| {}).await;
            goal(&mut r.app, "show me the blue adapter").await;
            r.app.goal_over().await;
            collect(std::mem::replace(&mut r.app, App { r: BufReader::new(UnixStream::pair().unwrap().0), session: String::new(), seq: 0, seen: VecDeque::new(), lines: Vec::new() }));
        }
        // 4. By Feel: inspecting a slider hands the person a draggable word.
        let reply = slider_helper("Warmth", || Some(json!({"value":0.4,"min":0,"max":1})));
        let mut r = rig(decider(inspect_then_finish("e3"), false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "make it a little warmer").await;
        r.app.goal_over().await;
        collect(std::mem::replace(&mut r.app, App { r: BufReader::new(UnixStream::pair().unwrap().0), session: String::new(), seq: 0, seen: VecDeque::new(), lines: Vec::new() }));
        // 5. Both forms of direct progress come from real supervised flows.
        for auto in [false,true] {
            let mut r = rig(decider(click_then_finish,false),Level::Supervised,true,panel_helper("matched"),with_vision(true)).await;
            r.autopilot.store(auto, Ordering::SeqCst);
            let bar = json!([[25,0,400,28]]);
            r.app.send("island_rects",json!({"rects":bar})).await;
            assert_eq!(r.app.next().await["state"],"ready");
            goal(&mut r.app,"Switch to the tab titled “Practice notes”.").await;
            if !auto {
                let cue = r.app.until(is_confirm).await.pop().unwrap();
                r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
                    "session":r.app.session,"action_id":cue["action_id"],"approved":true}}));
                let progress = r.app.event("progress").await;
                assert_eq!(progress["panel_id"],cue["action_id"]);
                r.app.send("island_rects",json!({"rects":bar,"panel_id":progress["panel_id"]})).await;
            }
            r.app.goal_over().await;
            assert_eq!(r.count("driver/act"),1);
            let mut lines = std::mem::take(&mut r.app.lines);
            lines.retain(|v| v["event"] == "progress");
            assert_eq!(lines.len(),1);
            assert_eq!(lines[0].get("panel_id").is_none(),auto);
            normalise(&mut lines[0],&r.app.session);
            all.push(lines[0].to_string());
        }
        all.sort();
        all.dedup();
        let produced = all.join("\n") + "\n";
        if std::env::var_os("APEX_WRITE_FIXTURES").is_some() {
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/apexdriver/fixtures/c3-host-lines.jsonl"), &produced).unwrap();
        }
        assert_eq!(FIXTURE, produced, "C3 transcript drifted: regenerate with APEX_WRITE_FIXTURES=1");
    }

    /// The one flow both C2 fixtures describe: target at consent, a dial, the Island rects, a goal, the
    /// cue, the helper's approval, one act, the next observation, and Stop.
    async fn c2_flow(reply: Arc<Reply>, confirmed: Option<serde_json::Value>) -> (Vec<serde_json::Value>, String) {
        let script = |n: usize, r: &DecisionRequest| Ok(match n { 0 => click(view_of(r), "e1"), 1 => finish(view_of(r)), _ => inspect(view_of(r), "e1") });
        let mut r = rig_voice(decider(script, false), Level::Supervised, true, reply, |_| {}, "cloud", false).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        r.app.next().await;
        r.app.send("island_rects", json!({"rects":[[10,20,300,40]]})).await;
        r.app.next().await;
        goal(&mut r.app, "press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        // The app draws the question and says so, and only then may the helper take ⌘↵ for it.
        r.app.send("island_rects", json!({"rects":[[10,20,300,40]],"panel_id":confirm["action_id"]})).await;
        r.app.until(|v| v["state"].is_string()).await;
        for _ in 0..100 {
            if r.raw.lock().unwrap().iter().any(|v| v["params"]["shown"] == true) { break; }
            sleep(Duration::from_millis(10)).await;
        }
        let note = confirmed.unwrap_or_else(|| json!({"jsonrpc":"2.0","method":"driver/confirmed",
            "params":{"session":"a".repeat(64),"action_id":"b".repeat(32),"approved":true}}));
        // The helper's own notification line, with the placeholder session and action filled in.
        let note = note.to_string()
            .replace(&"a".repeat(64), &r.app.session)
            .replace(&"b".repeat(32), confirm["action_id"].as_str().unwrap());
        r.helper_says(serde_json::from_str(&note).unwrap());
        let done = r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        assert!(done.iter().any(|v| v["phase"] == "acting"));
        assert_eq!(done.iter().rev().nth(1).map(|v| v["phase"].clone()), Some(json!("ready")), "{done:?}");
        // By Feel: a second goal whose model asks to `inspect` makes the host send a read-only probe
        // (C2 `driver/dial` op `probe`) and answer the app with the adjustable word.
        goal(&mut r.app, "make it a little warmer").await;
        let seen = r.app.goal_over().await;
        let span = adjust_span(&seen).unwrap_or_else(|| panic!("no adjustable word: {seen:?}"));
        assert!(span["adjust"]["value"].is_number() && span["adjust"]["min"].as_f64() == Some(0.0) && span["adjust"]["max"].as_f64() == Some(1.0), "{span}");
        r.app.send("stop", json!({})).await;
        r.app.until(|v| v["state"] == "ended").await;
        for _ in 0..100 {
            if r.count("driver/stop") > 0 { break; }
            sleep(Duration::from_millis(20)).await;
        }
        let action = confirm["action_id"].as_str().unwrap().to_string();
        let session = r.app.session.clone();
        let raw = r.raw.lock().unwrap().clone();
        (raw.into_iter().map(|mut v| { normalise_c2(&mut v, &session, &action); v }).collect(), session)
    }

    fn normalise_c2(v: &mut serde_json::Value, session: &str, action: &str) {
        match v {
            serde_json::Value::String(s) if s == session => *s = "a".repeat(64),
            serde_json::Value::String(s) if s == action => *s = "b".repeat(32),
            serde_json::Value::Object(map) => map.values_mut().for_each(|x| normalise_c2(x, session, action)),
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| normalise_c2(x, session, action)),
            _ => {}
        }
    }

    /// Host → helper (C2). The Swift `LiveSession` replays exactly these lines in
    /// `LiveSessionTests.testHostRequestFixtureIsAcceptedAndRepliesMatchTheCommittedLines`.
    /// Regenerate with `APEX_WRITE_FIXTURES=1`.
    #[tokio::test]
    async fn c2_host_requests_match_the_committed_fixture_the_helper_replays() {
        const FIXTURE: &str = include_str!("../../../../docs/apexdriver/fixtures/c2-host-requests.jsonl");
        let reply: Arc<Reply> = Arc::new(|m, p| match m {
            "driver/dial" => Some(json!({"value":0.4,"min":0,"max":1})),
            "driver/cue" if p["await_shown"] == true => Some(json!({"pending":true,"waits":true})),
            _ => default_reply(m, p),
        });
        let (lines, _) = c2_flow(reply, None).await;
        let produced: String = lines.iter().map(|v| format!("{v}\n")).collect();
        if std::env::var_os("APEX_WRITE_FIXTURES").is_some() {
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/apexdriver/fixtures/c2-host-requests.jsonl"), &produced).unwrap();
        }
        assert_eq!(FIXTURE, produced, "C2 requests drifted: regenerate with APEX_WRITE_FIXTURES=1");
    }

    /// A helper that takes no ⌘↵ until it hears that the question is on screen.
    fn waiting_helper() -> Arc<Reply> {
        Arc::new(|m, p| match m {
            "driver/cue" if p["await_shown"] == true => Some(json!({"pending":true,"waits":true})),
            _ => default_reply(m, p),
        })
    }
    fn told(r: &Rig) -> Vec<String> {
        r.log.lock().unwrap().iter().filter(|(m, p)| m == "driver/cue" && p["shown"] == true)
            .map(|(_, p)| p["action_id"].as_str().unwrap().to_string()).collect()
    }
    async fn draws(r: &mut Rig, id: &str) {
        r.app.send("island_rects", json!({"rects":[[10,20,300,40]],"panel_id":id})).await;
        r.app.until(|v| v["state"].is_string()).await;
        sleep(Duration::from_millis(30)).await;
    }

    #[tokio::test]
    async fn the_helper_hears_that_a_question_is_on_screen_only_from_the_app() {
        let mut r = rig(decider(|n, r| click_then_finish(n % 2, r), false), Level::Supervised, true, waiting_helper(), |_| {}).await;
        goal(&mut r.app, "press the blue adapter").await;
        let id = r.app.until(is_confirm).await.pop().unwrap()["action_id"].as_str().unwrap().to_string();
        draws(&mut r, &"c".repeat(32)).await;
        assert!(told(&r).is_empty(), "that was another question");
        draws(&mut r, &id).await;
        assert_eq!(told(&r), [id.clone()]);
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":id,"approved":true}}));
        r.app.goal_over().await;
        draws(&mut r, &id).await;
        assert_eq!(told(&r).len(), 1, "it is closed");
        // This app says so when it has drawn one, so time alone no longer counts.
        goal(&mut r.app, "press the blue adapter").await;
        let next = r.app.until(is_confirm).await.pop().unwrap()["action_id"].as_str().unwrap().to_string();
        sleep(Duration::from_millis(450)).await;
        assert_eq!(told(&r).len(), 1);
        draws(&mut r, &next).await;
        assert_eq!(told(&r), [id, next]);
    }

    /// An app from before this never says so. It has a moment to draw the question, and then ⌘↵ works as it did.
    #[tokio::test]
    async fn an_older_app_still_gets_its_questions_answered_unless_it_cuts_them() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, waiting_helper(), |_| {}).await;
        goal(&mut r.app, "press the blue adapter").await;
        let id = r.app.until(is_confirm).await.pop().unwrap()["action_id"].as_str().unwrap().to_string();
        assert!(told(&r).is_empty());
        sleep(Duration::from_millis(450)).await;
        assert_eq!(told(&r), [id]);
        // It shows 160 characters of this one, so nobody saw all of it.
        let helper: Arc<Reply> = Arc::new(|m, p| match m {
            "driver/observe" if p["native_action"] == "document" => Some(json!({"native_kind":"document","native_ref":"e2","view":p["view"]})),
            _ => waiting_helper()(m, p),
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, helper, with_vision(true)).await;
        goal(&mut r.app, &format!("Replace “{}” with “{}”.", "a ".repeat(45).trim(), "b ".repeat(45).trim())).await;
        let asked = r.app.until(is_confirm).await.pop().unwrap();
        let words: String = asked["message"]["spans"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap()).collect();
        assert!(words.chars().count() > 160 && words.contains(&"b b b b".to_string()), "the app gets all of it: {words}");
        sleep(Duration::from_millis(450)).await;
        assert!(told(&r).is_empty());
    }

    /// An older helper ends the session over a request it doesn't know, and takes ⌘↵ from the start.
    #[tokio::test]
    async fn an_older_helper_is_told_nothing_new() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "press the blue adapter").await;
        let id = r.app.until(is_confirm).await.pop().unwrap()["action_id"].as_str().unwrap().to_string();
        draws(&mut r, &id).await;
        sleep(Duration::from_millis(450)).await;
        assert!(told(&r).is_empty());
    }

    /// Helper → host (C2): the Swift `LiveSession`'s real replies and notification (c2-helper-lines.jsonl,
    /// produced by `testHostRequestFixtureIsAcceptedAndRepliesMatchTheCommittedLines`) drive the host's
    /// whole supervised flow. Every reply must parse with the host's own types (strict observation, receipt,
    /// notification) or the flow could not reach "All done".
    #[tokio::test]
    async fn c2_helper_lines_drive_the_host_flow_to_the_end() {
        const HELPER: &str = include_str!("../../../../docs/apexdriver/fixtures/c2-helper-lines.jsonl");
        let mut results = std::collections::HashMap::new();
        let mut notification = None;
        for line in HELPER.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            match v["id"].as_u64() {
                Some(id) => { results.insert(id, v["result"].clone()); }
                None => notification = Some(v),
            }
        }
        assert!(results.len() >= 9 && notification.is_some());
        let results = Arc::new(results);
        let reply: Arc<Reply> = Arc::new(move |_method, p| {
            let mut result = results.get(&p["__id"].as_u64()?)?.clone();
            // The fixture's receipt names the placeholder action; answer for the real one.
            if let Some(action) = p["binding"]["action_id"].as_str() {
                result = serde_json::from_str(&result.to_string().replace(&"b".repeat(32), action)).unwrap();
            }
            Some(result)
        });
        let (sent, _) = c2_flow(reply, notification).await;
        // The scripted ids must line up with the fixture, or replies would have gone to the wrong calls.
        // Each finished goal also closes its input watch. Compare the actual
        // sequence, including the two close requests, instead of just its size.
        let expected: Vec<serde_json::Value> = include_str!("../../../../docs/apexdriver/fixtures/c2-host-requests.jsonl")
            .lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(sent, expected);
        assert_eq!(sent.last().unwrap()["method"], "driver/stop");
        // The By Feel probe is on the wire as a read-only dial, and nothing in it carries a value.
        let probe = sent.iter().find(|v| v["method"] == "driver/dial" && v["params"]["op"] == "probe").expect("a probe request");
        assert!(probe["params"].get("value").is_none());
    }

    /// What the Swift app sends (`C3AppLinesTests` asserts the app's encoder produces exactly these
    /// lines): the host's parser and state machine must accept every one, in order.
    #[test]
    fn app_lines_are_accepted_by_the_host_state_machine() {
        const LINES: &str = include_str!("../../../../docs/apexdriver/fixtures/c3-app-lines.jsonl");
        let mut preview = Preview::new().unwrap();
        preview.session = "a".repeat(64);
        let mut ops = Vec::new();
        for line in LINES.lines() {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            if value.get("session").is_none() {
                // An opening line: no session and no seq.
                let opening: Opening = serde_json::from_str(line).expect("opening parses");
                assert!(value.get("seq").is_none());
                ops.push(opening.op);
                continue;
            }
            let command: Command = serde_json::from_str(line).expect("command parses");
            let op = command.op.clone();
            assert!(preview.advance(command).is_some(), "host refused `{op}`: {line}");
            ops.push(op);
        }
        assert_eq!(ops.first().map(String::as_str), Some("reserve"));
        for op in ["goal", "onset", "continue", "dial", "island_rects", "pause", "mute", "text", "capability", "profiles"] {
            assert!(ops.iter().any(|o| o == op), "fixture lacks `{op}`");
        }
    }

    #[tokio::test]
    async fn helper_ending_the_reservation_ends_the_app_session() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/ended","params":{"session":r.app.session}}));
        assert_eq!(r.app.event("ended").await["reason"], "revoked");
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
        let _ = r.decider;
    }

    // ── review fixes ─────────────────────────────────────────────────────────

    async fn delayed_cue(window: Duration) -> (Rig, serde_json::Value) {
        let reply: Arc<Reply> = Arc::new(|m, p| {
            if m == "driver/cue" && p["pending"] == true { None } else { default_reply(m, p) }
        });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |p| {
            p.core.lock().unwrap().cue_window = window;
        }).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let request = timeout(Duration::from_secs(2), async {
            loop {
                let request = r.raw.lock().unwrap().iter().find(|q| q["method"] == "driver/cue").cloned();
                if let Some(request) = request { break request; }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        (r, request)
    }

    fn acknowledge_cue(r: &Rig, request: &serde_json::Value, result: serde_json::Value) {
        r.helper_says(json!({"jsonrpc":"2.0","id":request["id"],"result":result}));
    }

    async fn check_unseen_cue(r: &mut Rig) {
        let seen = timeout(Duration::from_secs(2), r.app.goal_over()).await.expect("a missing tap must end the goal");
        assert!(!seen.iter().any(|v| is_confirm(v) || v["event"] == "confirm_cleared"), "{seen:?}");
        assert_eq!(r.count("driver/act"), 0);
        assert!(!r.log.lock().unwrap().iter().any(|(m, p)| m == "driver/fence" && p["open"] == true));
    }

    #[tokio::test]
    async fn cue_admission_sends_the_bound_generation_and_accepts_a_current_reply() {
        let (mut r, q) = delayed_cue(Duration::from_secs(3)).await;
        assert_eq!(q["params"]["planning_generation"], r.core.lock().unwrap().planning_generation);
        acknowledge_cue(&r, &q, json!({"pending":true}));
        assert_eq!(approve(&mut r).await["action_id"], q["params"]["action_id"]);
        r.app.goal_over().await;
        assert_eq!(r.count("driver/act"), 1);
    }

    #[tokio::test]
    async fn cue_admission_requires_a_real_pending_acknowledgment() {
        for result in [json!({"pending":false}), json!({}), json!({"pending":1}), json!({"pending":"true"})] {
            let (mut r, q) = delayed_cue(Duration::from_millis(350)).await;
            acknowledge_cue(&r, &q, result);
            check_unseen_cue(&mut r).await;
        }
    }

    #[tokio::test]
    async fn cue_admission_rechecks_deadline_after_a_delayed_answer() {
        let (mut r, q) = delayed_cue(Duration::from_millis(400)).await;
        r.core.lock().unwrap().cue.as_mut().unwrap().deadline = std::time::Instant::now();
        acknowledge_cue(&r, &q, json!({"pending":true}));
        check_unseen_cue(&mut r).await;
    }

    #[tokio::test]
    async fn cue_admission_discards_approval_before_publication_even_if_ack_immediately_follows() {
        let (mut r, q) = delayed_cue(Duration::from_millis(600)).await;
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{
            "session":r.app.session,"action_id":q["params"]["action_id"],"approved":true}}));
        acknowledge_cue(&r, &q, json!({"pending":true}));
        check_unseen_cue(&mut r).await;
    }

    #[tokio::test]
    async fn cue_admission_ends_a_missing_reply_without_waiting_for_the_ordinary_slot() {
        let (mut r, q) = delayed_cue(Duration::from_millis(250)).await;
        check_unseen_cue(&mut r).await;
        acknowledge_cue(&r, &q, json!({"pending":true}));
        assert!(r.app.quiet().await.iter().all(|v| !is_confirm(v)));
        let log = r.log.lock().unwrap();
        let mut after = log.iter().skip_while(|(m, _)| m != "driver/cue").skip(1);
        assert!(after.next().is_some_and(|(m,p)| m == "driver/fence" && p["open"] == false));
        assert_eq!(after.filter(|(m,p)| m == "driver/cue" && p["pending"] == false
            && p["action_id"] == q["params"]["action_id"]).count(), 1);
    }

    #[tokio::test]
    async fn cue_admission_speech_during_startup_retires_without_display() {
        let (mut r, q) = delayed_cue(Duration::from_secs(2)).await;
        r.app.send("onset", json!({"epoch":1,"utterance":1})).await;
        let mut seen = r.app.until(|v| v["phase"] == "listening").await;
        acknowledge_cue(&r, &q, json!({"pending":true}));
        seen.extend(r.app.quiet().await);
        assert!(!seen.iter().any(|v| is_confirm(v) || v["event"] == "confirm_cleared"));
        assert_eq!(r.count("driver/act"), 0);
        assert_eq!(r.count("driver/cue"), 2);
    }

    /// A cue that times out on the host must switch the helper's ⌘↵/Esc tap off.
    #[tokio::test]
    async fn an_expired_cue_switches_the_helpers_key_tap_off() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |p| {
            p.core.lock().unwrap().cue_window = Duration::from_millis(300);
        }).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let seen = r.app.until(|v| v["event"] == "confirm_cleared").await;
        assert_eq!(seen.last().unwrap()["outcome"], "expired");
        sleep(Duration::from_millis(100)).await;
        let off = r.log.lock().unwrap().iter().filter(|(m, p)| m == "driver/cue" && p["pending"] == false).count();
        assert_eq!(off, 1, "the helper was never told the cue is over");
    }

    /// The 600 s limit is one-shot: `ended{timeout}` is delivered and the session task returns.
    #[tokio::test]
    async fn the_session_deadline_ends_the_session_once() {
        let (server, app) = UnixStream::pair().unwrap();
        let (control, peer) = UnixStream::pair().unwrap();
        let (_log, _raw, _inject) = helper(peer, default());
        let mut preview = Preview::new().unwrap();
        preview.total = Duration::from_millis(200);
        let task = tokio::spawn(run(BufReader::new(server), BufReader::new(control), preview));
        let mut app = BufReader::new(app);
        let first = read_from::<serde_json::Value, _>(&mut app).await.unwrap();
        assert_eq!(first["state"], "reserved");
        let ended = timeout(Duration::from_secs(3), async {
            loop {
                let v = read_from::<serde_json::Value, _>(&mut app).await?;
                if v["event"] == "ended" { return Some(v); }
            }
        }).await.expect("the deadline never delivered ended (spin)").expect("closed before ended");
        assert_eq!(ended["reason"], "timeout");
        assert!(timeout(Duration::from_secs(3), task).await.expect("task never returned").unwrap().is_some());
    }

    /// Voice routes need their protected capability at consent; a refused route runs with voice off.
    #[tokio::test]
    async fn consent_refuses_a_voice_route_whose_capability_is_off() {
        // voice_local is off in the rig's capabilities.
        let r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, "local", false).await;
        assert_eq!(r.consent_reply["refused"], "voice_unavailable");
        assert_eq!(r.core.lock().unwrap().voice, "off");
        let r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, "local", true).await;
        assert!(r.consent_reply.get("refused").is_none());
        assert_eq!(r.core.lock().unwrap().voice, "local");
        let r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, "off", false).await;
        assert!(r.consent_reply.get("refused").is_none());
    }

    /// A credential is minted only for a session that consented to the cloud route.
    #[tokio::test]
    async fn live_token_needs_separate_screen_consent() {
        for (voice, allowed) in [("cloud",false), ("live",true)] {
            let mut r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, voice, false).await;
            r.app.send("voice_token", json!({"route":"gemini_live"})).await;
            let v = r.app.next().await;
            assert_eq!(v.get("token").is_some(), allowed);
        }
    }

    #[tokio::test]
    async fn a_voice_token_is_minted_only_for_a_cloud_consent() {
        let mut r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, "local", true).await;
        r.app.send("voice_token", json!({"route":"openai"})).await;
        let v = r.app.next().await;
        assert_eq!((v["state"].clone(), v["refused"].clone()), (json!("ready"), json!("unavailable")));
        assert!(v.get("token").is_none());
        let mut r = rig_voice(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}, "cloud", false).await;
        r.app.send("voice_token", json!({"route":"openai"})).await;
        assert_eq!(r.app.next().await["token"], "ek_test_token");
    }

    /// Turning supervised off while a cue is pending voids the approval: no fence, no act.
    #[tokio::test]
    async fn a_capability_pulled_during_a_cue_voids_the_approval() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.supervised.store(false, std::sync::atomic::Ordering::SeqCst);
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.goal_over().await;
        sleep(Duration::from_millis(100)).await;
        assert_eq!(r.count("driver/act"), 0);
        assert!(!r.log.lock().unwrap().iter().any(|(m, p)| m == "driver/fence" && p["open"] == true));
    }

    /// Autopilot: no cue, no confirm, no wait; the fence opens flagged and the act is still bound.
    #[tokio::test]
    async fn autopilot_acts_without_a_cue_and_flags_the_fence() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        r.autopilot.store(true, std::sync::atomic::Ordering::SeqCst);
        goal(&mut r.app, "press the blue adapter").await;
        r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        assert_eq!(r.count("driver/cue"), 0);
        assert_eq!(r.count("driver/act"), 1);
        let log = r.log.lock().unwrap();
        let open = log.iter().find(|(m, p)| m == "driver/fence" && p["open"] == true).unwrap().1.clone();
        assert_eq!(open["autopilot"], true);
        let act = log.iter().find(|(m, _)| m == "driver/act").unwrap().1.clone();
        assert_eq!(open["planning_generation"], act["binding"]["planning_generation"]);
        assert_eq!(open["intent_revision"], act["binding"]["intent_revision"]);
        assert_eq!(act["binding"]["owner"]["session"], r.app.session);
        drop(log);
        assert_eq!(r.core.lock().unwrap().effects, 1);
    }

    /// Without autopilot the fence never carries the flag.
    #[tokio::test]
    async fn supervised_fence_is_not_flagged_autopilot() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        let log = r.log.lock().unwrap();
        assert!(log.iter().filter(|(m, p)| m == "driver/fence" && p["open"] == true).all(|(_, p)| p.get("autopilot").is_none()));
    }

    /// A dial waiting on a slow helper must not stop the loop from fencing at onset.
    #[tokio::test]
    async fn a_pending_dial_does_not_block_the_onset_fence() {
        let reply: Arc<Reply> = Arc::new(|m, p| if m == "driver/dial" { None } else { default_reply(m, p) });
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, reply, |_| {}).await;
        r.app.send("dial", json!({"view":1,"ref":"e1","dial_op":"begin"})).await;
        sleep(Duration::from_millis(100)).await;
        r.app.send("onset", json!({"epoch":1,"utterance":1})).await;
        let seen = timeout(Duration::from_millis(1500), r.app.until(|v| v["phase"] == "listening")).await;
        assert!(seen.is_ok(), "the loop was blocked behind the dial");
    }

    // ── By Feel: `inspect` on a slider makes the word draggable ─────────────────────────────
    /// A window with one slider `e3`; `driver/dial` answers via `probe_reply`.
    fn slider_helper(label: &'static str, probe_reply: impl Fn() -> Option<serde_json::Value> + Send + Sync + 'static) -> Arc<Reply> {
        Arc::new(move |m, p| match m {
            "driver/observe" => {
                let mut o = observation(p["view"].as_u64().unwrap());
                o["elements"].as_array_mut().unwrap().push(json!({"ref":"e3","role":"AXSlider","label":label,
                    "enabled":true,"frame":[1,20,50,8],"value":null,"actions":[]}));
                Some(o)
            }
            "driver/dial" => probe_reply(),
            _ => default_reply(m, p),
        })
    }
    fn inspect_then_finish(target: &'static str) -> impl Fn(usize, &DecisionRequest) -> Result<Proposal, DecisionError> {
        move |n, r| Ok(if n == 0 { inspect(view_of(r), target) } else { finish(view_of(r)) })
    }
    fn adjust_span(lines: &[serde_json::Value]) -> Option<serde_json::Value> {
        lines.iter().find_map(|v| v["message"]["spans"].as_array()?.iter().find(|s| s.get("adjust").is_some()).cloned())
    }

    /// An `inspect` of a slider asks the helper for a read-only probe, then hands the word to the person:
    /// one shelf event with the dial position, the session back to `ready`, and no second model call.
    #[tokio::test]
    async fn inspecting_a_slider_makes_a_draggable_word_and_ends_the_goal() {
        let reply = slider_helper("Warmth", || Some(json!({"value":0.4,"min":0,"max":1})));
        let d = decider(inspect_then_finish("e3"), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "make it a little warmer").await;
        let seen = r.app.goal_over().await;
        let shelf = seen.iter().find(|v| v["event"] == "shelf").expect("a shelf event");
        assert_eq!(shelf["message"], json!({"kind":"status","cue":null,"spans":[
            {"text":"Warmth","adjust":{"ref":"e3","view":1,"value":0.4,"min":0.0,"max":1.0}},
            {"text":" · drag to adjust"}]}));
        // Negron: `ready` must come before the word, or the app's `ready` clears it on arrival.
        assert!(seen.iter().position(|v| v["phase"] == "ready") < seen.iter().position(|v| v["event"] == "shelf"));
        {
            let log = r.log.lock().unwrap();
            let probes: Vec<_> = log.iter().filter(|(m, _)| m == "driver/dial").collect();
            assert_eq!(probes.len(), 1);
            assert_eq!(probes[0].1["op"], "probe");
            assert_eq!((probes[0].1["ref"].clone(), probes[0].1["view"].clone()), (json!("e3"), json!(1)));
            assert!(probes[0].1.get("value").is_none(), "a probe carries no value to write");
        }
        // The model is not asked again, and nothing was cued, fenced open or acted.
        sleep(Duration::from_millis(250)).await;
        assert_eq!(d.calls.load(Ordering::SeqCst), 1);
        assert_eq!((r.count("driver/observe"), r.count("driver/cue"), r.count("driver/act")), (1, 0, 0));
        assert!(!r.log.lock().unwrap().iter().any(|(m, p)| m == "driver/fence" && p["open"] == true));
        assert!(r.app.quiet().await.iter().all(|v| v["phase"] != "thinking"));
        // The drag itself is the person's own `dial`, which still reaches the helper as before.
        r.app.send("dial", json!({"view":1,"ref":"e3","dial_op":"begin"})).await;
        assert_eq!(r.app.next().await["value"], 0.4);
    }

    /// A preview-only session (or supervised switched off) can still read the control, but must not
    /// show a word whose drag the host would refuse: it says so in plain words and ends the goal.
    #[tokio::test]
    async fn without_supervised_an_adjustable_control_is_named_not_draggable() {
        for (level, supervised) in [(Level::Preview, false), (Level::Supervised, false)] {
            let reply = slider_helper("Warmth", || Some(json!({"value":0.4,"min":0,"max":1})));
            let mut r = rig(decider(inspect_then_finish("e3"), false), level, supervised, reply, |_| {}).await;
            goal(&mut r.app, "a little warmer").await;
            let seen = r.app.goal_over().await;
            assert!(adjust_span(&seen).is_none(), "{level:?}");
            assert!(seen.iter().any(|v| v["message"]["spans"][0]["text"].as_str().is_some_and(|t| t.contains("needs supervised"))), "{level:?}: {seen:?}");
            assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
        }
    }

    /// No plain label (digits, quotes, too long, empty) ⇒ "this setting"; never the raw label.
    #[tokio::test]
    async fn an_unplain_slider_label_reads_as_this_setting() {
        for label in ["Size 12", "", "Volume “loud”"] {
            let reply = slider_helper(label, || Some(json!({"value":3,"min":0,"max":10})));
            let mut r = rig(decider(inspect_then_finish("e3"), false), Level::Supervised, true, reply, |_| {}).await;
            goal(&mut r.app, "a bit bigger").await;
            let seen = r.app.goal_over().await;
            let span = adjust_span(&seen).expect("an adjust span");
            assert_eq!(span["text"], "this setting", "label {label:?}");
            assert!(!seen.iter().any(|v| v.to_string().contains("Size")), "the raw label must not reach the app");
        }
    }

    /// A refused (or malformed) probe is today's behaviour exactly: the loop carries on to the next decision.
    #[tokio::test]
    async fn a_refused_or_malformed_probe_changes_nothing_and_the_loop_continues() {
        let refused: fn() -> Option<serde_json::Value> = || Some(json!({"__error":"not_allowed"}));
        let backwards: fn() -> Option<serde_json::Value> = || Some(json!({"value":5,"min":1,"max":0}));
        let outside: fn() -> Option<serde_json::Value> = || Some(json!({"value":9,"min":0,"max":1}));
        let missing: fn() -> Option<serde_json::Value> = || Some(json!({"value":0.5}));
        for (name, probe) in [("refused", refused), ("backwards", backwards), ("outside", outside), ("missing", missing)] {
            let d = decider(inspect_then_finish("e3"), false);
            let mut r = rig(d.clone(), Level::Supervised, true, slider_helper("Warmth", probe), |_| {}).await;
            goal(&mut r.app, "a little warmer").await;
            let seen = r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
            assert!(adjust_span(&seen).is_none(), "{name}");
            assert_eq!(d.calls.load(Ordering::SeqCst), 2, "{name}: the model is asked again");
            assert_eq!((r.count("driver/dial"), r.count("driver/observe")), (1, 2), "{name}");
        }
    }

    /// A ref the observation does not contain never reaches the helper.
    #[tokio::test]
    async fn inspecting_a_ref_that_is_not_on_screen_does_not_probe() {
        let reply = slider_helper("Warmth", || Some(json!({"value":0.4,"min":0,"max":1})));
        let d = decider(inspect_then_finish("e9"), false);
        let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "a little warmer").await;
        r.app.until(|v| v["message"]["spans"][0]["text"] == "All done").await;
        assert_eq!((r.count("driver/dial"), d.calls.load(Ordering::SeqCst)), (0, 2));
    }

    /// A helper that never answers the probe must not hold Stop up: the session still ends at once.
    #[tokio::test]
    async fn stop_during_an_unanswered_probe_ends_promptly() {
        let reply = slider_helper("Warmth", || None);
        let mut r = rig(decider(inspect_then_finish("e3"), false), Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "a little warmer").await;
        timeout(Duration::from_secs(2), async { while r.count("driver/dial") == 0 { sleep(Duration::from_millis(10)).await } }).await.unwrap();
        let started = std::time::Instant::now();
        let seq = r.app.send("stop", json!({})).await;
        let ended = r.app.until(|v| v["state"] == "ended").await.pop().unwrap();
        assert_eq!(ended["seq"], seq);
        assert!(started.elapsed() < Duration::from_millis(1500), "Stop waited on the probe");
        let methods = r.methods();
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
        assert!(methods.iter().any(|m| m == "driver/stop"));
        assert!(!methods.iter().any(|m| m == "driver/act"));
    }

    /// Vision comes from the qualification record alone: old records have none, and the profiles
    /// reply and the resolved profile both say so.
    #[test]
    fn a_profiles_vision_is_the_records_vision() {
        use crate::apex_driver::decision::{profile_id, profiles_from_records, resolve_profile, QualRecord};
        let rec = |model: &str, vision: bool| QualRecord { provider_id: "KEY".into(), origin: "https://a.example".into(), route: "responses".into(),
            model: model.into(), level: "supervised".into(), base_url: "https://a.example/v1".into(), adapter_version: ADAPTER_VERSION,
            schema_version: SCHEMA_VERSION, verified_at: 0, vision };
        let records = [rec("sees", true), rec("text", false)];
        let id = |m: &str| profile_id("KEY", "https://a.example", "responses", m);
        assert!(resolve_profile(&records, &id("sees")).is_some_and(|(_, _, v)| v));
        assert!(resolve_profile(&records, &id("text")).is_some_and(|(_, _, v)| !v));
        let list = profiles_from_records(&records);
        assert_eq!((list[0]["vision"].clone(), list[1]["vision"].clone()), (json!(true), json!(false)));
        // A record written before vision existed reads as no vision.
        let old: QualRecord = serde_json::from_value(json!({"provider_id":"KEY","origin":"https://a.example","route":"responses","model":"m",
            "adapter_version":ADAPTER_VERSION,"schema_version":SCHEMA_VERSION,"level":"supervised","base_url":"https://a.example/v1","verified_at":0})).unwrap();
        assert!(!old.vision);
    }

    #[test]
    fn the_profiles_reply_carries_the_protected_flags() {
        let caps = Capabilities { decide: true, supervised: true, autopilot: false, voice_local: false, voice_cloud: true };
        let reply = crate::apex_driver::decision::profiles_reply(vec![json!({"id":"a","name":"m","level":"preview"})], &caps);
        assert_eq!(reply["state"], "profiles");
        assert_eq!(reply["capabilities"], json!({"decide":true,"supervised":true,"autopilot":false,"voice_local":false,"voice_cloud":true}));
        assert_eq!(reply["profiles"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn profiles_resolve_only_when_recorded_as_preview_or_supervised() {
        use crate::apex_driver::decision::{profile_id, resolve_profile, QualRecord};
        let rec = |level: &str| QualRecord { provider_id: "KEY".into(), origin: "https://a.example".into(), route: "responses".into(), model: "m".into(), level: level.into(), base_url: "https://a.example/v1".into(), adapter_version: ADAPTER_VERSION, schema_version: SCHEMA_VERSION, verified_at: 0, vision: false };
        let id = profile_id("KEY", "https://a.example", "responses", "m");
        assert_eq!(id.len(), 32);
        assert!(resolve_profile(&[rec("supervised")], &id).is_some_and(|(c, l, _)| l == Level::Supervised && c.key_name.as_deref() == Some("KEY")));
        assert!(resolve_profile(&[rec("preview")], &id).is_some());
        assert!(resolve_profile(&[rec("none")], &id).is_none());
        assert!(resolve_profile(&[rec("preview")], &"0".repeat(32)).is_none());
        assert!(resolve_profile(&[], &id).is_none());
        // Qualified against another prompt/schema version ⇒ not qualified now.
        let mut old = rec("supervised");
        old.adapter_version += 1;
        assert!(resolve_profile(&[old], &id).is_none());
        // Saving a new qualification leaves older versions first in the file.
        let stale_adapter = QualRecord { adapter_version: ADAPTER_VERSION - 1, ..rec("preview") };
        let stale_schema = QualRecord { schema_version: SCHEMA_VERSION - 1, ..rec("none") };
        assert!(matches!(
            resolve_profile(&[stale_adapter, stale_schema, rec("supervised")], &id),
            Some((_, Level::Supervised, _))
        ));
        let stale_pass = QualRecord { adapter_version: ADAPTER_VERSION - 1, ..rec("supervised") };
        assert!(resolve_profile(&[stale_pass, rec("none")], &id).is_none());
        // base_url must belong to the recorded origin that the id covers.
        let mut moved = rec("supervised");
        moved.base_url = "https://elsewhere.example/v1".into();
        assert!(resolve_profile(&[moved], &id).is_none());
    }

    /// The helper refuses a disabled control only after ⌘↵, so the person would approve an action
    /// that can never happen. Whether the model or a typed command picks it: a plain sentence, no cue.
    #[tokio::test]
    async fn a_disabled_target_is_named_before_any_cue() {
        use crate::apex_driver::decision::Direction;
        let scroll = |v: u64| prop(v, Verb::Scroll { target: "e1".into(), direction: Direction::Down, steps: 3 });
        let note = |v: u64| replace_field(v, "e2", "v1");
        let cases: [(&str, fn(u64) -> Proposal, usize, usize, &str); 4] = [
            ("click Archive", |v| click(v, "e1"), 0, 1, "“Archive” is disabled, so I didn't click it"),
            ("scroll Archive", scroll, 0, 1, "“Archive” is disabled, so I didn't scroll it"),
            ("Fill the note with \"words\"", note, 1, 1, "“Note” is disabled, so I didn't type into it"),
            // The typed command binds the field itself and refuses before asking the model.
            ("Type \"words\" into the note", note, 1, 0, "“Note” is disabled, so I didn't type into it"),
        ];
        for (text, make, disabled, calls, sentence) in cases {
            let reply = Arc::new(move |method: &str, p: &serde_json::Value| {
                let mut response = default_reply(method, p)?;
                if method == "driver/observe" {
                    response["elements"][0]["label"] = json!("Archive");
                    response["elements"][disabled]["enabled"] = json!(false);
                }
                Some(response)
            });
            let d = decider(move |_, r| Ok(make(view_of(r))), false);
            let mut r = rig(d.clone(), Level::Supervised, true, reply, |_| {}).await;
            goal(&mut r.app, text).await;
            let said = r.app.until(|v| is_confirm(v) || v["event"] == "shelf").await;
            let last = said.last().unwrap();
            assert_eq!(last["message"]["spans"][0]["text"], sentence, "{said:?}");
            assert_eq!(last["message"]["kind"], "steer");
            assert_eq!(d.calls.load(Ordering::SeqCst), calls, "{text}");
            assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0), "{text}");
        }
    }

    /// "Scroll down?" can't say which of two lists would move. Name it, as a click cue does.
    #[tokio::test]
    async fn the_scroll_cue_names_the_list() {
        use crate::apex_driver::decision::Direction;
        let reply = Arc::new(|method: &str, p: &serde_json::Value| {
            let mut response = default_reply(method, p)?;
            if method == "driver/observe" {
                response["elements"][0]["role"] = json!("AXScrollArea");
                response["elements"][0]["label"] = json!("Items");
            }
            Some(response)
        });
        let d = decider(|_, r| Ok(prop(view_of(r), Verb::Scroll { target: "e1".into(), direction: Direction::Down, steps: 3 })), false);
        let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
        goal(&mut r.app, "scroll Items down").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Scroll “Items” down?");
    }

    /// A reply the adapter can't decode changes nothing. Say it was the model's answer, not the
    /// person's, and that nothing happened.
    #[tokio::test]
    async fn an_unusable_model_answer_says_nothing_changed() {
        use apex_core::computer_live::ProposalError;
        let d = decider(|_, _| Err(DecisionError::Proposal(ProposalError::BadValue)), false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "click Archive").await;
        let said = r.app.until(|v| v["event"] == "shelf").await;
        assert_eq!(
            said.last().unwrap()["message"]["spans"][0]["text"],
            "The model gave an answer I can't use, so nothing changed — try again"
        );
        assert_eq!((r.count("driver/cue"), r.count("driver/act")), (0, 0));
    }

    /// After an approved act, "nothing changed" would be false: the click happened. An unusable
    /// next answer stops the goal without saying the earlier step didn't count.
    #[tokio::test]
    async fn an_unusable_answer_after_an_act_does_not_say_nothing_changed() {
        use apex_core::computer_live::ProposalError;
        let d = decider(
            |n, r| if n == 0 { Ok(click(view_of(r), "e1")) } else { Err(DecisionError::Proposal(ProposalError::BadValue)) },
            false,
        );
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "press the blue adapter").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        let said = r.app.until(|v| v["event"] == "shelf" && v["message"]["kind"] == "warn").await;
        assert_eq!(said.last().unwrap()["message"]["spans"][0]["text"], "I couldn't use the model's next answer, so I stopped");
        assert_eq!((r.count("driver/act"), r.decider.calls.load(Ordering::SeqCst)), (1, 2));
    }

    // Review of c83f2a78 (Asstra): a condition or a quoted name hid sending ("Only send it after I confirm", "Do not
    // click “Send”"); "Click Send" was the model's to plan; a click's name ran into the next clause ("Click Save and
    // Send"), lost its symbols ("$10" was "€10") or was a quote's handle ("V1"); a scroll went before a named click;
    // unquoted text held instructions; and a named edit went before a click that could not be done.
    #[tokio::test]
    async fn words_that_send_are_read_whole_and_only_the_steps_they_name_go() {
        use crate::apex_driver::decision::Direction;
        // Request, the model's proposals, the two buttons' names (e1, e3; e2 is Note), the acts sent, the last words.
        let cases: &[(&str, &str, &str, &str, &[&str], &str)] = &[
            ("Only send it after I confirm", "return return", "Send", "Other", &[], "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message"),
            ("Do not click “Send”", "click click", "Send", "Other", &[], "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message"),
            ("Do not send—wait for me", "click", "Send", "Cancel", &[], "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message"),
            ("Type hello into Note and please ask before sending", "replace return", "Send", "Other", &[], "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message"),
            ("Type hello into Note and click Send only after I approve", "replace click", "Send", "Delete", &[], "You said not to send, so I didn't do anything. To type without sending, say just type “hi” into Message"),
            ("Type hello into Note and click Send twice", "replace click click", "Send", "Other", &[], "I couldn't find exactly the one control you named after typing, so I didn't do anything"),
            ("Click Send", "exact return", "Send", "Delete", &[], "I couldn't find exactly the one control you named, so I didn't click it"),
            ("Click “Send”", "exact return", "Send", "Delete", &[], "I couldn't find exactly the one control you named, so I didn't click it"),
            ("Click Save and Send", "click return", "Save", "Save and Send", &[], UNCLEAR),
            ("Click “Save and Send”", "click return", "Save", "Save and Send", &[], "I couldn't find exactly the one control you named, so I didn't click it"),
            // A Return straight after a click: refused before anything goes (primitive review of 9c8bb0f3).
            ("Click “$10” and press Enter", "click return", "$10", "Other", &[], CLICK_RETURN),
            ("Click “C++” then press Enter", "click return", "C++", "Other", &[], CLICK_RETURN),
            ("Type hello into Note and click Send and press Enter", "replace click return", "Send", "Other", &[], CLICK_RETURN),
            ("Press Enter then click “$10”", "return click", "€10", "Other", &["return"], "I couldn't find exactly the one control you named, so I didn't click it"),
            ("Press Enter then click “C++”", "return click", "C#", "Other", &["return"], "I couldn't find exactly the one control you named, so I didn't click it"),
            ("Press Enter then click “Pay +”", "return click", "Pay", "Other", &["return"], "I couldn't find exactly the one control you named, so I didn't click it"),
            ("Click V1 then press Enter then type “Delete”", "exact return type", "Delete", "V1", &[], "Try Type “your text” into Field Name"),
            ("Click Pay then press Enter", "scroll scroll click return", "Pay", "Cancel", &[], CLICK_RETURN),
            ("Click Play then press Enter", "scroll scroll click return", "Play", "Cancel", &[], CLICK_RETURN),
            ("Type hello but do not submit and press Enter", "type return", "Send", "Delete", &[], "Try Type “your text” into Field Name"),
            ("Type hello and send it only after I approve", "type return", "Send", "Delete", &[], "Try Type “your text” into Field Name"),
            // What still goes: exactly the steps named, then nothing.
            ("Click Send", "click click return", "Send", "Delete", &["e1"], "All done"),
            ("Press Enter then click “$10”", "return click", "$10", "Other", &["return", "e1"], "All done"),
            ("Press Enter then click “C++”", "return click", "C++", "Other", &["return", "e1"], "All done"),
            ("Press Enter then click “Save and Send”", "return exact", "Save", "Save and Send", &["return", "e3"], "All done"),
            ("Type “Only send it after I confirm” and press Enter", "type return", "Send", "Other", &["type_text", "return"], "Pressed Return"),
            ("Type hello into Note and click Send", "replace click click", "Send", "Other", &["e2", "e1"], "All done"),
        ];
        for &(said, steps, first, second, want, says) in cases {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = default_reply(m, p)?;
                if m == "driver/observe" {
                    a["elements"][0]["label"] = json!(first);
                    let mut row = a["elements"][0].clone();
                    row["label"] = json!(second);
                    row["ref"] = json!("e3");
                    row["frame"] = json!([1, 17, 5, 5]);
                    a["elements"].as_array_mut().unwrap().push(row);
                    if p["view"] != 1 { a["elements"][1]["value"] = json!("hello"); }
                }
                Some(a)
            });
            let d = decider(move |n, r| {
                let v = view_of(r);
                Ok(match steps.split_whitespace().nth(n) {
                    Some("scroll") => prop(v, Verb::Scroll { target: "e2".into(), direction: Direction::Up, steps: 4 }),
                    Some("click") => click(v, "e1"),
                    Some("exact") => click(v, "e3"),
                    Some("type") => type_text(v, None, "v1"),
                    Some("replace") => replace_field(v, "e2", "v1"),
                    Some(k) => press_key(v, k),
                    None => finish(v),
                })
            }, false);
            let mut r = rig(d, Level::Supervised, true, reply, |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, said).await;
            let (seen, cards) = paid(&mut r).await;
            // A price is a price whoever names it: the one step here that shows the card.
            assert_eq!(cards, usize::from(first == "$10" && want.len() == 2), "{said}");
            let sent: Vec<String> = r.raw.lock().unwrap().iter().filter(|v| v["method"] == "driver/act").map(|v| {
                let p = &v["params"]["proposal"];
                p["keys"].as_str().or(p["ref"].as_str()).or(p["verb"].as_str()).unwrap_or("?").to_string()
            }).collect();
            assert_eq!(sent, want, "{said}");
            assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], says, "{said}");
        }
    }
}
