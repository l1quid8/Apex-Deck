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
    use super::*;
    use crate::apex_driver::decision::{
        BoxFut, Capabilities, Decider, Decision, DecisionConfig, DecisionError, DecisionRequest,
        Level, Proposal, Route, Target, Verb, ADAPTER_VERSION, SCHEMA_VERSION,
    };
    use std::collections::VecDeque;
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

    fn default_reply(method: &str, p: &serde_json::Value) -> Option<serde_json::Value> {
        Some(match method {
            "driver/target" => json!({"app":"Calculator","window_title":"Calculator","bound":true}),
            "driver/observe" => observation(p["view"].as_u64().unwrap()),
            "driver/fence" => json!({"open":p["open"],"planning_generation":p["planning_generation"]}),
            "driver/cue" => json!({"pending":p["pending"]}),
            "driver/act" => json!({"action_id":p["binding"]["action_id"],"view":p["binding"]["view"],
                "status":"verified","effects":1,"detail":"selection_changed","next_view":null}),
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
    }
    impl Decider for FakeDecider {
        fn decide<'a>(&'a self, _c: &'a DecisionConfig, request: DecisionRequest, mut cancel: watch::Receiver<bool>)
            -> BoxFut<'a, Result<Decision, DecisionError>> {
            Box::pin(async move {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                self.goals.lock().unwrap().push(request.goal.clone());
                if self.block {
                    let _ = cancel.wait_for(|c| *c).await;
                    self.cancelled.store(true, Ordering::SeqCst);
                    return Err(DecisionError::Cancelled);
                }
                (self.script)(n, &request).map(|proposal| Decision { proposal, usage: Default::default() })
            })
        }
    }
    fn view_of(r: &DecisionRequest) -> u64 {
        r.observation.view
    }
    fn decider(script: impl Fn(usize, &DecisionRequest) -> Result<Proposal, DecisionError> + Send + Sync + 'static, block: bool) -> Arc<FakeDecider> {
        Arc::new(FakeDecider { script: Box::new(script), calls: 0.into(), goals: Default::default(), cancelled: Default::default(), block })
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

    async fn rig(decider: Arc<FakeDecider>, level: Level, supervised: bool, reply: Arc<Reply>, prep: impl FnOnce(&Preview)) -> Rig {
        rig_voice(decider, level, supervised, reply, prep, "off", false).await
    }
    async fn rig_voice(decider: Arc<FakeDecider>, level: Level, supervised: bool, reply: Arc<Reply>, prep: impl FnOnce(&Preview), voice: &str, voice_local: bool) -> Rig {
        rig_caps(decider, level, supervised, true, reply, prep, voice, voice_local).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn rig_caps(decider: Arc<FakeDecider>, level: Level, supervised: bool, decide: bool, reply: Arc<Reply>, prep: impl FnOnce(&Preview), voice: &str, voice_local: bool) -> Rig {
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
            profile: Arc::new(move |_| Some((DecisionConfig { base_url: "http://x".into(), route: Route::ChatCompletions, model: "m".into(), key_name: None }, level))),
            mint: Arc::new(|route| Box::pin(async move {
                if route == "openai" || route == "gemini" {
                    Ok(crate::apex_driver::voice_token::Minted { token: "ek_test_token".into(), expires_at: 1_800_000_000, model: "gpt-4o-transcribe".into() })
                } else { Err("unavailable") }
            })),
            saved_agents: Arc::new(Vec::new),
            activity: crate::apex_driver::activity::Activity::off(),
        };
        prep(&preview);
        let core = preview.core.clone();
        let task = tokio::spawn(run(BufReader::new(server), BufReader::new(control), preview));
        let mut app = App { r: BufReader::new(app), session: String::new(), seq: 1, seen: VecDeque::new(), lines: Vec::new() };
        let first = app.next().await;
        assert_eq!(first["state"], "reserved");
        assert!(first.get("seq").is_none());
        app.session = first["session"].as_str().unwrap().to_string();
        app.send("consent", json!({"profile":"p","voice":voice})).await;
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

    /// Each goal binds the app the person was in at Option+Space: the hint rides `driver/target`, and
    /// a second goal asks again instead of reusing the first goal's window.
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
                json!({"app":"Calculator","window_title":"Calculator","bound":true,"bundle_id":"com.apple.calculator","pid":10})
            } else {
                json!({"app":"TextEdit","window_title":"Untitled","bound":true,"bundle_id":launched,"pid":11})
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
        let reply = launch_reply(json!({"__error":"app_not_found"}), "com.apple.calculator");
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
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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

    #[tokio::test]
    async fn takeover_holds_and_continue_observes_afresh() {
        let always_click = |_: usize, r: &DecisionRequest| Ok(click(view_of(r), "e1"));
        let mut r = rig(decider(always_click, false), Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "press it").await;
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
            goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
        let seen = r.app.until(|v| v["event"] == "ended").await;
        assert_eq!(seen.last().unwrap()["reason"], "finished");
        assert_eq!(r.count("driver/cue"), 0);
        assert!(timeout(Duration::from_secs(2), r.task).await.unwrap().unwrap().is_some());
    }

    #[tokio::test]
    async fn preview_level_only_points_and_never_cues() {
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { click(v, "e1") } else { point(v, "e1") }) }, false);
        let mut r = rig(d, Level::Preview, true, default(), |_| {}).await;
        goal(&mut r.app, "press it").await;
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
                                else if mode == "old" || p["view"] == 2 { json!("Old") } else { json!("New song") };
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
            if m == "driver/act" && p["binding"]["view"] == 2 && matches!(mode, "not_checked" | "uncertain" | "no_visible_change") {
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
        for mode in ["stuck", "alternate", "press", "click", "up", "oversize", "ok"] {
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut result = conversation_reply(m, p)?;
                if m == "driver/act" && mode == "stuck" { result["status"] = json!("no_visible_change"); }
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
            assert_eq!(r.count("driver/act"), match mode { "ok" => 1, "stuck" => 2, "alternate" => 4, _ => 0 }, "{mode}");
            assert_eq!(last_text(&done) == "All done", mode == "ok");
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
    async fn media_uses_one_local_title_and_nearby_credit_without_exposing_the_handle() {
        for mode in ["ok", "metadata", "other", "far", "aside", "disabled", "ref", "duplicate", "partial", "unrelated", "wrong"] {
            let d = decider(move |_, r| Ok(click(view_of(r), if mode == "wrong" { "e2" } else { "e1" })), false);
            let mut r = rig(d.clone(), Level::Supervised, true, selection_reply(mode), |_| {}).await;
            r.autopilot.store(true, Ordering::SeqCst);
            goal(&mut r.app, "Play “Deep Blue” by Ocean Quartet").await;
            let done = r.app.goal_over().await;
            let ok = matches!(mode, "ok" | "metadata");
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
            assert_eq!(submit["proposal"], json!({"verb":"click","ref":"e8","view":2}));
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
            let init = search_reply("ok");
            let reply = Arc::new(move |m: &str, p: &serde_json::Value| {
                let mut a = init(m, p)?;
                if m != "driver/observe" { return Some(a); }
                if mode == "old" && p["view"] == 2 {
                    a["elements"].as_array_mut().unwrap().push(json!({"ref":"e6","role":"AXLink",
                        "label":"  RED  2:00 ","enabled":true,"frame":[10,30,70,10],"actions":["press"]}));
                }
                if p["view"].as_u64()? >= 3 {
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
                Some(a)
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
                if m == "driver/observe" && p["view"].as_u64()? >= 3 {
                    if mode == "moved" && p["view"] == 4 {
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
        assert_eq!(seen.last().unwrap()["message"]["spans"][0]["text"], "All done", "{seen:?}");
        assert_eq!(*d.goals.lock().unwrap(), ["Type v1 into Message the room", "press enter", "press enter"]);
        let log = r.log.lock().unwrap();
        let acts: Vec<_> = log.iter().filter(|(m, _)| m == "driver/act").map(|(_, p)| p.clone()).collect();
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0]["value"], "hello");
        assert_eq!(acts[1]["proposal"]["verb"], "press_key");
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
        goal(&mut r.app, "Write “hello there” in the document").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(d.goals.lock().unwrap()[0], "Write v1 in the document");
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
    async fn multi_line_text_is_allowed_for_type_text_only() {
        // Same literal, two verbs: only type_text may carry the newline and tab.
        let d = decider(|n, r| { let v = view_of(r); Ok(if n == 0 { type_text(v, None, "v1") } else { finish(v) }) }, false);
        let mut r = rig(d, Level::Supervised, true, default(), |_| {}).await;
        goal(&mut r.app, "Write “line one\n\tline two” in the document").await;
        let confirm = r.app.until(is_confirm).await.pop().unwrap();
        assert_eq!(confirm["message"]["spans"][0]["text"], "Type “line one  line two”?");
        r.helper_says(json!({"jsonrpc":"2.0","method":"driver/confirmed","params":{"session":r.app.session,"action_id":confirm["action_id"],"approved":true}}));
        r.app.goal_over().await;
        let log = r.log.lock().unwrap();
        let act = &log.iter().find(|(m, _)| m == "driver/act").unwrap().1;
        assert_eq!(act["value"], "line one\n\tline two");
        drop(log);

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
        assert!(ok("a\nb\tc"));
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
        goal(&mut r.app, "open a new tab").await;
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
        goal(&mut r.app, "press it").await;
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
                        if k == "action_id" { *x = json!("b".repeat(32)); } else { normalise(x, session); }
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
        goal(&mut r.app, "press it").await;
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
        let reply: Arc<Reply> = Arc::new(|m, p| if m == "driver/dial" { Some(json!({"value":0.4,"min":0,"max":1})) } else { default_reply(m, p) });
        let (lines, _) = c2_flow(reply, None).await;
        let produced: String = lines.iter().map(|v| format!("{v}\n")).collect();
        if std::env::var_os("APEX_WRITE_FIXTURES").is_some() {
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/apexdriver/fixtures/c2-host-requests.jsonl"), &produced).unwrap();
        }
        assert_eq!(FIXTURE, produced, "C2 requests drifted: regenerate with APEX_WRITE_FIXTURES=1");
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
        assert_eq!(sent.len(), 15);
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

    /// A cue that times out on the host must switch the helper's ⌘↵/Esc tap off.
    #[tokio::test]
    async fn an_expired_cue_switches_the_helpers_key_tap_off() {
        let mut r = rig(decider(click_then_finish, false), Level::Supervised, true, default(), |p| {
            p.core.lock().unwrap().cue_window = Duration::from_millis(300);
        }).await;
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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
        goal(&mut r.app, "press it").await;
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
        let rec = |level: &str| QualRecord { provider_id: "KEY".into(), origin: "https://a.example".into(), route: "responses".into(), model: "m".into(), level: level.into(), base_url: "https://a.example/v1".into(), adapter_version: ADAPTER_VERSION, schema_version: SCHEMA_VERSION, verified_at: 0 };
        let id = profile_id("KEY", "https://a.example", "responses", "m");
        assert_eq!(id.len(), 32);
        assert!(resolve_profile(&[rec("supervised")], &id).is_some_and(|(c, l)| l == Level::Supervised && c.key_name.as_deref() == Some("KEY")));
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
            Some((_, Level::Supervised))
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
}
