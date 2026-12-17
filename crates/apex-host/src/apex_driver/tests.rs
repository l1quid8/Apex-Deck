use super::*;

fn command(preview: &Preview, op: &str) -> Command {
    Command {
        version: 1,
        op: op.into(),
        seq: preview.next,
        session: preview.session.clone(),
        text: (op == "text").then(|| "A little warmer".into()),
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
            [root.join("computer-enabled.json"), driver.settings.clone()]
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
