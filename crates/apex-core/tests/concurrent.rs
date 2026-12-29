use apex_core::testing::ScriptedParticipant;
use apex_core::{
    ConcurrentRoom, DeltaSink, Participant, ParticipantConfig, ParticipantError, ParticipantId,
    Reply, Room, RoomEvent, RoomOptions, Speaker, TurnRequest,
};
use async_trait::async_trait;
use futures::{channel::oneshot, executor::block_on};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[test]
fn delegated_hops_cannot_enlist_a_teammate_outside_this_turn() {
    block_on(async {
        for restricted in [true, false] {
            let first = Arc::new(ScriptedParticipant::new("first", &["@second check this"]));
            let second = Arc::new(ScriptedParticipant::new("second", &["checked"]));
            let room = ConcurrentRoom::new(Room::new(vec![first.clone(), second.clone()], RoomOptions::default()));
            let batch = room.begin_post("@first start", None, &|_| {}).await.unwrap();
            let batch = if restricted { batch.limit_hops_to_recipients() } else { batch };
            room.run(batch, &|_| {}).await;
            assert_eq!(first.requests().len(), 1);
            assert_eq!(second.requests().len(), if restricted { 0 } else { 1 });
        }
    });
}

#[test]
fn committed_post_failure_rolls_back_message_and_routing_without_publication() {
    block_on(async {
        let runtime = ConcurrentRoom::new(Room::new(vec![
            Arc::new(ScriptedParticipant::new("jigga", &[])),
            Arc::new(ScriptedParticipant::new("null", &[])),
        ], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat));
        let before = runtime.room().lock().await.snapshot();
        let events = Mutex::new(Vec::new());
        let result = runtime.begin_post_with_commit(Speaker::Human, "@null hello", None,
            &|_| Err("save failed".into()), &|event| events.lock().unwrap().push(event)).await;
        assert!(matches!(result, Err(error) if error == "save failed"));
        assert!(events.lock().unwrap().is_empty());
        assert!(!runtime.busy());
        let after = runtime.room().lock().await.snapshot();
        assert_eq!(serde_json::to_value(after).unwrap(), serde_json::to_value(before).unwrap());
    });
}

struct Held {
    config: ParticipantConfig,
    release: Mutex<Option<oneshot::Receiver<()>>>,
    started: Option<Arc<std::sync::atomic::AtomicUsize>>,
    cleanup_error: bool,
}
#[async_trait]
impl Participant for Held {
    fn config(&self) -> &ParticipantConfig {
        &self.config
    }
    async fn respond(
        &self,
        request: TurnRequest,
        delta: DeltaSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        if self.config.access != apex_core::Access::Read {
            assert_eq!(request.access, Some(self.config.access), "checkout contention must not silently downgrade writer access");
        }
        if let Some(started) = &self.started { started.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
        delta("unfinished");
        let release = self.release.lock().unwrap().take();
        if let Some(release) = release {
            let _ = release.await;
        }
        Ok(Reply::text("slow finished"))
    }
    async fn cancel_active_turn(&self) -> Result<bool, String> {
        if self.cleanup_error { Err("worker cleanup failed".into()) } else { Ok(false) }
    }
}
fn setup() -> (ConcurrentRoom, oneshot::Sender<()>) {
    let (tx, rx) = oneshot::channel();
    let slow = Arc::new(Held {
        config: ScriptedParticipant::new("null", &[]).config().clone(),
        release: Mutex::new(Some(rx)),
        started: None,
        cleanup_error: false,
    });
    let fast = Arc::new(ScriptedParticipant::new("jigga", &["fast finished"]));
    (
        ConcurrentRoom::new(Room::new(vec![slow, fast], RoomOptions::default())),
        tx,
    )
}

#[test]
fn second_writer_is_told_why_it_is_read_only() {
    struct HoldFirstUntilSecondStarts {
        tx: Mutex<Option<oneshot::Sender<()>>>,
        rx: Mutex<Option<oneshot::Receiver<()>>>,
    }
    impl apex_core::TurnStartHook for HoldFirstUntilSecondStarts {
        fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {
                if id.as_str() == "A" {
                    let rx = self.rx.lock().unwrap().take();
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                } else if id.as_str() == "B" {
                    let tx = self.tx.lock().unwrap().take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                }
            })
        }
    }

    block_on(async {
        let (tx, rx) = oneshot::channel();
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let bot_a = make_writer("A");
        let bot_b = make_writer("B");

        let room = Room::new(
            vec![bot_a.clone(), bot_b.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let concurrent = ConcurrentRoom::new(room).with_turn_start(Arc::new(HoldFirstUntilSecondStarts {
            tx: Mutex::new(Some(tx)),
            rx: Mutex::new(Some(rx)),
        }));

        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);

        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;

        let requests_b = bot_b.requests();
        assert_eq!(requests_b.len(), 1);
        let req = &requests_b[0];
        assert_eq!(req.access, Some(apex_core::Access::Read));
        let expected_line = apex_core::read_only_line("B", "A", "no copy available");
        assert!(
            req.system.contains(&expected_line),
            "expected system prompt to contain '{}', got:\n{}",
            expected_line,
            req.system
        );
        assert!(!req.system.contains("unknown is editing"));

        let read_only_events: Vec<_> = events.lock().unwrap().iter().filter_map(|e| match e {
            RoomEvent::ReadOnlyTurn { id, editor, reason, .. } => Some((id.clone(), editor.clone(), reason.clone())),
            _ => None,
        }).collect();
        assert_eq!(read_only_events, vec![(
            ParticipantId::new("B"),
            ParticipantId::new("A"),
            "no copy available".to_string(),
        )]);
        assert_ne!(read_only_events[0].1.as_str(), "unknown");
    });
}

#[test]
fn read_only_turn_keeps_journal_lookup_or_unavailability_guidance() {
    struct HoldWriter {
        tx: Mutex<Option<oneshot::Sender<()>>>,
        rx: Mutex<Option<oneshot::Receiver<()>>>,
    }
    impl apex_core::TurnStartHook for HoldWriter {
        fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {
                if id.as_str() == "A" {
                    let rx = self.rx.lock().unwrap().take();
                    if let Some(rx) = rx { let _ = rx.await; }
                } else if let Some(tx) = self.tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
            })
        }
    }
    for path in [Some("/attachments/deck-journals/r/chat.md"), None] {
        block_on(async {
            let make_writer = |id: &str| {
                let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
                config.access = apex_core::Access::Full;
                Arc::new(ScriptedParticipant::from_config(config))
            };
            let a = make_writer("A");
            let b = make_writer("B");
            let mut snapshot = Room::new(vec![a.clone(), b.clone()], RoomOptions {
                policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0),
                ..Default::default()
            }).snapshot();
            snapshot.transcript = (0..30).map(|seq| serde_json::from_value(serde_json::json!({
                "seq":seq, "speaker":{"kind":"human"}, "text":format!("message {seq}"),
            })).unwrap()).collect();
            snapshot.curations = vec![apex_core::Curation {
                by: ParticipantId::new("A"), at: 30, hidden: vec![[2, 5]],
                reason: "finished".into(), when: 1, undone: None,
            }];
            let mut room = Room::restore(vec![a.clone(), b.clone()], snapshot);
            room.set_journal_path(path.map(str::to_owned));
            let (tx, rx) = oneshot::channel();
            let concurrent = ConcurrentRoom::new(room).with_turn_start(Arc::new(HoldWriter {
                tx: Mutex::new(Some(tx)), rx: Mutex::new(Some(rx)),
            }));
            let batch = concurrent.begin_post("hello", None, &|_| {}).await.unwrap();
            concurrent.run(batch, &|_| {}).await;
            assert_eq!(b.requests()[0].access, Some(apex_core::Access::Read));
            for bot in [a, b] {
                let requests = bot.requests();
                let req = &requests[0];
                assert!(req.turns.iter().any(|t| t.content.contains("[#2–#5 hidden, 4 messages]")));
                assert!(req.system.contains("never guess what a hidden message said"), "{}", req.system);
                match path {
                    Some(path) => assert!(req.system.contains(path)),
                    None => assert!(req.system.contains("can't be read right now")),
                }
            }
        });
    }
}

#[test]
fn second_writer_gets_copy_and_keeps_write_access() {
    struct FakeProvider {
        copy_path: PathBuf,
        finished: Arc<Mutex<Vec<(ParticipantId, bool)>>>,
    }
    impl apex_core::CopyProvider for FakeProvider {
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            Box::pin(async move { Ok(self.copy_path.clone()) })
        }
        fn turn_finished<'a>(&'a self, id: &'a ParticipantId, cancelled: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            self.finished.lock().unwrap().push((id.clone(), cancelled));
            Box::pin(async move {})
        }
    }
    struct HoldFirstUntilSecondStarts {
        tx: Mutex<Option<oneshot::Sender<()>>>,
        rx: Mutex<Option<oneshot::Receiver<()>>>,
    }
    impl apex_core::TurnStartHook for HoldFirstUntilSecondStarts {
        fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {
                if id.as_str() == "A" {
                    let rx = self.rx.lock().unwrap().take();
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                } else if id.as_str() == "B" {
                    let tx = self.tx.lock().unwrap().take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                }
            })
        }
    }

    block_on(async {
        let (tx, rx) = oneshot::channel();
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let bot_a = make_writer("A");
        let bot_b = make_writer("B");

        let room = Room::new(
            vec![bot_a.clone(), bot_b.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let finished = Arc::new(Mutex::new(Vec::new()));
        let copy_path = PathBuf::from("/tmp/fake-copy-b");
        let provider = Arc::new(FakeProvider {
            copy_path: copy_path.clone(),
            finished: finished.clone(),
        });
        let concurrent = ConcurrentRoom::new(room)
            .with_turn_start(Arc::new(HoldFirstUntilSecondStarts {
                tx: Mutex::new(Some(tx)),
                rx: Mutex::new(Some(rx)),
            }))
            .with_copies(provider);

        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);

        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;

        let requests_b = bot_b.requests();
        assert_eq!(requests_b.len(), 1);
        let req = &requests_b[0];
        assert_eq!(req.access, Some(apex_core::Access::Full));
        assert_eq!(req.cwd, Some(copy_path.clone()));
        let expected_line = apex_core::copy_turn_line(&copy_path, false);
        assert!(req.system.contains(&expected_line));

        // With two agents in the thread, the first gets its own copy too.
        assert_eq!(bot_a.requests()[0].cwd, Some(copy_path.clone()));
        let mut finished_calls = finished.lock().unwrap().clone();
        finished_calls.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        assert_eq!(finished_calls, vec![(ParticipantId::new("A"), false), (ParticipantId::new("B"), false)]);
    });
}

#[test]
fn mentioned_copy_writers_run_together_behind_the_checkout_gate() {
    struct Copies {
        path: PathBuf,
    }
    impl apex_core::CopyProvider for Copies {
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            Box::pin(async move { Ok(self.path.clone()) })
        }
        fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {})
        }
    }
    struct StartBoth {
        started: AtomicUsize,
        senders: Mutex<Vec<oneshot::Sender<()>>>,
        receivers: Mutex<std::collections::HashMap<String, oneshot::Receiver<()>>>,
    }
    impl apex_core::TurnStartHook for StartBoth {
        fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {
                if id.as_str() == "B" || id.as_str() == "C" {
                    if self.started.fetch_add(1, Ordering::SeqCst) + 1 == 2 {
                        for sender in self.senders.lock().unwrap().drain(..) { let _ = sender.send(()); }
                    }
                    let receiver = self.receivers.lock().unwrap().remove(id.as_str()).unwrap();
                    let _ = receiver.await;
                }
            })
        }
    }

    block_on(async {
        let make_writer = |id: &str, answer: &str| {
            let mut config = ScriptedParticipant::new(id, &[answer]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let orchestrator = make_writer("orchestrator", "@B @C split the work");
        let bot_b = make_writer("B", "B done");
        let bot_c = make_writer("C", "C done");
        let room = Room::new(vec![orchestrator, bot_b.clone(), bot_c.clone()], RoomOptions {
            policy: apex_core::TurnPolicy::Everyone,
            max_bot_hops: Some(1),
            ..Default::default()
        });
        let mut senders = Vec::new();
        let mut receivers = std::collections::HashMap::new();
        for id in ["B", "C"] {
            let (sender, receiver) = oneshot::channel();
            senders.push(sender);
            receivers.insert(id.to_string(), receiver);
        }
        let runtime = ConcurrentRoom::new(room)
            .with_copies(Arc::new(Copies { path: PathBuf::from("/tmp/parallel-copy") }))
            .with_write_gate(apex_core::CheckoutWriteGate::new(), None)
            .with_turn_start(Arc::new(StartBoth { started: AtomicUsize::new(0), senders: Mutex::new(senders), receivers: Mutex::new(receivers) }));
        let batch = runtime.begin_post("@orchestrator delegate", None, &|_| {}).await.unwrap();
        runtime.run(batch, &|_| {}).await;
        assert_eq!(bot_b.requests().len(), 1);
        assert_eq!(bot_c.requests().len(), 1);
    });
}

#[test]
fn provider_error_keeps_all_shared_folder_writers_full_access_sequentially() {
    struct FailProvider;
    impl apex_core::CopyProvider for FailProvider {
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            Box::pin(async move { Err("disk full".into()) })
        }
        fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {})
        }
    }

    block_on(async {
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let bot_a = make_writer("A");
        let bot_b = make_writer("B");

        let room = Room::new(
            vec![bot_a.clone(), bot_b.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let concurrent = ConcurrentRoom::new(room).with_copies(Arc::new(FailProvider));

        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);

        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;

        assert_eq!(bot_a.requests().len(), 1);
        assert_eq!(bot_b.requests().len(), 1);
        assert_eq!(bot_a.requests()[0].access, Some(apex_core::Access::Full));
        assert_eq!(bot_b.requests()[0].access, Some(apex_core::Access::Full));

        // A fell back to the shared folder; the thread is told, not left
        // guessing, by a real message: numbered after the human's line and
        // kept in the transcript, so it is saved and survives a reload.
        let line = apex_core::shared_folder_line("A", "disk full");
        let added: Vec<apex_core::Message> = events.lock().unwrap().iter().filter_map(|e| match e {
            RoomEvent::MessageAdded { message } => Some(message.clone()),
            _ => None,
        }).collect();
        let note = added.iter().find(|m| m.text == line).unwrap_or_else(|| panic!("no shared-folder note in {added:?}"));
        assert_eq!(note.speaker, apex_core::Speaker::Bot(ParticipantId::new("deck")));
        assert_eq!(note.seq, 1, "right after the human's line, before any reply");
        let transcript = concurrent.room().lock().await.transcript().to_vec();
        assert_eq!(transcript.get(1), Some(note), "the note is part of the thread's history");
        assert_eq!(added, transcript, "every announced message is in the transcript, in order");
    });
}

#[test]
fn plan_turn_never_asks_for_copy() {
    struct RecordingProvider(Arc<AtomicUsize>);
    impl apex_core::CopyProvider for RecordingProvider {
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { Ok(PathBuf::from("/tmp/should-not-be-called")) })
        }
        fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {})
        }
    }
    struct HoldFirstUntilSecondStarts {
        tx: Mutex<Option<oneshot::Sender<()>>>,
        rx: Mutex<Option<oneshot::Receiver<()>>>,
    }
    impl apex_core::TurnStartHook for HoldFirstUntilSecondStarts {
        fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {
                if id.as_str() == "A" {
                    let rx = self.rx.lock().unwrap().take();
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                } else if id.as_str() == "B" {
                    let tx = self.tx.lock().unwrap().take();
                    if let Some(tx) = tx {
                        let _ = tx.send(());
                    }
                }
            })
        }
    }

    block_on(async {
        let (tx, rx) = oneshot::channel();
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let bot_a = make_writer("A");
        let bot_b = make_writer("B");

        let room = Room::new(
            vec![bot_a.clone(), bot_b.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let plan_flag = room.plan_handle();
        plan_flag.store(true, Ordering::SeqCst);

        let calls = Arc::new(AtomicUsize::new(0));
        let concurrent = ConcurrentRoom::new(room)
            .with_turn_start(Arc::new(HoldFirstUntilSecondStarts {
                tx: Mutex::new(Some(tx)),
                rx: Mutex::new(Some(rx)),
            }))
            .with_copies(Arc::new(RecordingProvider(calls.clone())));

        let sink = |_| {};
        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;

        assert_eq!(calls.load(Ordering::SeqCst), 0, "copy_for was called on a plan turn");
        let requests_b = bot_b.requests();
        assert_eq!(requests_b.len(), 1);
        assert_eq!(requests_b[0].access, Some(apex_core::Access::Read));
    });
}

#[test]
fn reconcile_turn_uses_copy_when_main_is_free() {
    struct ReconcilingProvider {
        copy_path: PathBuf,
        finished: Arc<Mutex<Vec<(ParticipantId, bool)>>>,
    }
    impl apex_core::CopyProvider for ReconcilingProvider {
        fn active_copy<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, Option<apex_core::CopyGrant>> {
            let grant = (id.as_str() == "B").then(|| apex_core::CopyGrant { path: self.copy_path.clone(), task_branch: None });
            Box::pin(async move { grant })
        }
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            Box::pin(async move { Ok(self.copy_path.clone()) })
        }
        fn turn_finished<'a>(&'a self, id: &'a ParticipantId, cancelled: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            self.finished.lock().unwrap().push((id.clone(), cancelled));
            Box::pin(async move {})
        }
    }

    block_on(async {
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let bot_b = make_writer("B");

        // Only Bot B runs, so main folder is completely free (no one holds editor)
        let room = Room::new(
            vec![bot_b.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let finished = Arc::new(Mutex::new(Vec::new()));
        let copy_path = PathBuf::from("/tmp/fake-reconcile-copy-b");
        let provider = Arc::new(ReconcilingProvider {
            copy_path: copy_path.clone(),
            finished: finished.clone(),
        });

        let concurrent = ConcurrentRoom::new(room).with_copies(provider);

        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);

        let batch = concurrent.begin_post("reconcile turn", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;

        let requests_b = bot_b.requests();
        assert_eq!(requests_b.len(), 1);
        let req = &requests_b[0];
        assert_eq!(req.access, Some(apex_core::Access::Full));
        assert_eq!(req.cwd, Some(copy_path.clone()), "bot with active copy must use its copy even when main is free");
        let expected_line = apex_core::copy_turn_line(&copy_path, false);
        assert!(req.system.contains(&expected_line));

        let finished_calls = finished.lock().unwrap().clone();
        assert_eq!(finished_calls, vec![(ParticipantId::new("B"), false)]);
    });
}

#[test]
fn full_access_asks_only_the_persons_decisions() {
    use apex_core::Access;

    block_on(async {
        for (access, plan, expects_full_prompt) in [
            (Access::Full, false, true),
            (Access::Ask, false, false),
            (Access::Full, true, false),
        ] {
            let mut config = ScriptedParticipant::new("bot", &["done"]).config().clone();
            config.access = access;
            let bot = Arc::new(ScriptedParticipant::from_config(config));
            let room = Room::new(vec![bot.clone()], RoomOptions::default());
            room.plan_handle().store(plan, Ordering::SeqCst);
            let runtime = ConcurrentRoom::new(room);
            let batch = runtime.begin_post("continue", None, &|_| {}).await.unwrap()
                .with_reply_decisions(true);
            runtime.run(batch, &|_| {}).await;
            let requests = bot.requests();
            let system = &requests[0].system;
            assert_eq!(system.contains("a decision that belongs to them"), expects_full_prompt);
            assert_eq!(system.contains("Add diagnostic logging"), !expects_full_prompt);
            // Either text keeps a label off Deck's own Git actions and sits above any receipt.
            assert!(system.contains("Git/Host actions such as push, merge, ship, pull request or cancel"), "{system}");
            assert!(system.contains("immediately before any Deck built, Deck ship or Deck review passed receipt"), "{system}");
        }
    });
}

#[test]
fn telemetry_layer_follows_the_persona_once_and_off_changes_nothing() {
    use apex_core::telemetry_layer::{TelemetryLayerMode, FULL_TELEMETRY_PROMPT, MINIMAL_TELEMETRY_PROMPT};

    fn system_for(mode: Option<TelemetryLayerMode>, persona: &str) -> String {
        block_on(async {
            let mut config = ScriptedParticipant::new("bot", &["done"]).config().clone();
            config.persona = persona.to_string();
            let bot = Arc::new(ScriptedParticipant::from_config(config));
            let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
            let mut batch = runtime.begin_post("continue", None, &|_| {}).await.unwrap();
            if let Some(mode) = mode { batch = batch.with_telemetry_layer(mode); }
            runtime.run(batch, &|_| {}).await;
            bot.requests()[0].system.clone()
        })
    }

    // A persona just under 2,000 characters: the layer never counts against it.
    let persona = format!("PERSONA-START {} PERSONA-END", "p".repeat(1995 - 26));
    assert_eq!(persona.chars().count(), 1995);
    let baseline = system_for(None, &persona);
    assert_eq!(system_for(Some(TelemetryLayerMode::Off), &persona), baseline, "Off must be byte-for-byte unchanged");
    assert!(!baseline.contains("APEX DECK NATIVE LAYER"));

    for (mode, layer) in [(TelemetryLayerMode::Minimal, MINIMAL_TELEMETRY_PROMPT), (TelemetryLayerMode::Full, FULL_TELEMETRY_PROMPT)] {
        let system = system_for(Some(mode), &persona);
        assert_eq!(system.matches("[APEX DECK NATIVE LAYER").count(), 1, "{mode:?} must appear once");
        let layer_at = system.find(layer).expect("verbatim layer");
        assert!(system.find("PERSONA-END").unwrap() < layer_at, "{mode:?} must follow the persona");
        assert!(system.contains(&persona), "the persona is kept whole");
        assert!(!system.contains("Do not add emojis to status updates"), "{mode:?} must not be told both to use and to avoid emojis");
    }
}

#[test]
fn answer_guidance_is_captured_when_a_batch_is_accepted() {
    block_on(async {
        let bot = Arc::new(ScriptedParticipant::new("bot", &["first", "second"]));
        let room = Room::new(vec![bot.clone()], RoomOptions::default());
        let answers = room.answers_handle();
        let runtime = ConcurrentRoom::new(room);
        let first = runtime.begin_post("first request", None, &|_| {}).await.unwrap();
        answers.store(false, std::sync::atomic::Ordering::SeqCst);
        let second = runtime.begin_post("second request", None, &|_| {}).await.unwrap();
        runtime.run(first, &|_| {}).await;
        runtime.run(second, &|_| {}).await;
        let requests = bot.requests();
        assert!(requests[0].system.contains("kind\":\"comparison"), "a later client's preference must not alter the accepted turn");
        assert!(!requests[1].system.contains("apex-ui"));
    });
}

#[test]
fn generated_guidance_stays_with_its_queued_chain_and_bot_hops() {
    block_on(async {
        let first = Arc::new(ScriptedParticipant::new("first", &["@second continue", "plain answer"]));
        let second = Arc::new(ScriptedParticipant::new("second", &["done"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![first.clone(), second.clone()], RoomOptions::default()));
        let generated = runtime.begin_post("@first calculator", None, &|_| {}).await.unwrap()
            .with_answer_guidance(None, apex_core::GeneratedUiCapability::Verified);
        let phone = runtime.begin_post("@first phone follow-up", None, &|_| {}).await.unwrap();
        runtime.run(generated, &|_| {}).await;
        runtime.run(phone, &|_| {}).await;
        assert!(first.requests()[0].system.contains("kind\":\"generated"));
        assert!(second.requests()[0].system.contains("kind\":\"generated"), "a bot hop retains the initiating client's capability");
        assert!(first.requests()[1].system.contains("kind\":\"comparison"));
        assert!(!first.requests()[1].system.contains("kind\":\"generated"));
        assert!(!serde_json::to_string(&runtime.room().lock().await.snapshot()).unwrap().contains("generated_ui"), "capability is never persisted in the transcript snapshot");
    });
}

#[test]
fn comparison_fixtures_remain_available_in_verified_generated_guidance() {
    block_on(async {
        let bot = Arc::new(ScriptedParticipant::new("bot", &["done"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
        let batch = runtime.begin_turn(vec![ParticipantId::new("bot")], Some(0)).await.unwrap()
            .with_answer_guidance(None, apex_core::GeneratedUiCapability::Verified);
        runtime.run(batch, &|_| {}).await;
        assert!(bot.requests()[0].system.contains("kind\":\"comparison"), "verified clients must still receive the complete comparison wire schema");
        assert!(bot.requests()[0].system.contains("kind\":\"generated"));
        assert!(!bot.requests()[0].system.contains("never put code, HTML or instructions in one."), "the comparison-only universal code ban must not forbid generated cards");
    });
}

#[test]
fn checkout_gate_serializes_two_rooms_while_read_turns_continue() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let started = Arc::new(AtomicUsize::new(0));
        let make_writer = |id: &str| {
            let (tx, rx) = oneshot::channel();
            let mut config = ScriptedParticipant::new(id, &[]).config().clone();
            config.access = apex_core::Access::Edits;
            let participant = Arc::new(Held { config, release: Mutex::new(Some(rx)), started: Some(started.clone()), cleanup_error: false });
            let runtime = ConcurrentRoom::new(Room::new(vec![participant], RoomOptions::default())).with_write_gate(gate.clone(), None);
            (runtime, tx)
        };
        let (first, release_first) = make_writer("first");
        let (second, release_second) = make_writer("second");
        let first_batch = first.begin_post("@first edit", None, &|_| {}).await.unwrap();
        let second_batch = second.begin_post("@second edit", None, &|_| {}).await.unwrap();
        let read_only = ConcurrentRoom::new(Room::new(vec![Arc::new(ScriptedParticipant::new("reader", &["read done"]))], RoomOptions::default())).with_write_gate(gate.clone(), None);
        let read_batch = read_only.begin_post("@reader inspect", None, &|_| {}).await.unwrap();
        let control = async {
            futures_timer::Delay::new(std::time::Duration::from_millis(30)).await;
            assert_eq!(started.load(Ordering::SeqCst), 1, "only one checkout writer may start");
            assert_eq!(gate.queued(), 1, "the second room must be queued");
            read_only.run(read_batch, &|_| {}).await;
            assert!(read_only.room().lock().await.transcript().iter().any(|m| m.text == "read done"));
            let _ = release_first.send(());
            let _ = release_second.send(());
        };
        futures::join!(first.run(first_batch, &|_| {}), second.run(second_batch, &|_| {}), control);
        assert_eq!(started.load(Ordering::SeqCst), 2);
    });
}

#[test]
fn a_plan_batch_retains_its_stable_task_owner_after_the_read_only_turn() {
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let mut config = ScriptedParticipant::new("planner", &["plan ready"]).config().clone();
        config.access = apex_core::Access::Edits;
        let participant = Arc::new(ScriptedParticipant::from_config(config));
        let runtime = ConcurrentRoom::new(Room::new(vec![participant], RoomOptions::default())).with_write_gate(gate.clone(), Some("task-42".into()));
        runtime.room().lock().await.plan_handle().store(true, std::sync::atomic::Ordering::SeqCst);
        let batch = runtime.begin_post("@planner plan", None, &|_| {}).await.unwrap();
        runtime.run(batch, &|_| {}).await;
        assert_eq!(gate.owner().as_deref(), Some("task-42"), "Plan ownership must survive batch completion");
        assert!(gate.restore_hold("other-task").is_err(), "another writer cannot promote through the Plan hold");
        gate.release("task-42");

        let read_only = Arc::new(ScriptedParticipant::new("reader", &["plan ready"]));
        let read_runtime = ConcurrentRoom::new(Room::new(vec![read_only], RoomOptions::default())).with_write_gate(gate.clone(), Some("read-task".into()));
        read_runtime.room().lock().await.plan_handle().store(true, std::sync::atomic::Ordering::SeqCst);
        let read_batch = read_runtime.begin_post("@reader plan", None, &|_| {}).await.unwrap();
        read_runtime.run(read_batch, &|_| {}).await;
        assert_eq!(gate.owner(), None, "a purely Read profile can plan without acquiring the checkout gate");
    });
}

#[test]
fn incomplete_worker_cleanup_keeps_manual_checkout_ownership_blocked() {
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let (release, rx) = oneshot::channel();
        let mut config = ScriptedParticipant::new("worker", &[]).config().clone();
        config.access = apex_core::Access::Edits;
        let participant = Arc::new(Held { config, release: Mutex::new(Some(rx)), started: None, cleanup_error: true });
        let runtime = ConcurrentRoom::new(Room::new(vec![participant], RoomOptions::default())).with_write_gate(gate.clone(), None);
        let batch = runtime.begin_post("@worker edit", None, &|_| {}).await.unwrap();
        let sink = |event| {
            if matches!(event, RoomEvent::TurnStarted { .. }) { runtime.stop(None); }
        };
        runtime.run(batch, &sink).await;
        let held = gate.owner().expect("failed cleanup must preserve checkout ownership");
        assert!(held.starts_with("manual-"));
        assert!(runtime.release_cleanup_hold(&ParticipantId::new("worker")));
        assert_eq!(gate.owner(), None, "verified recovery releases the transient manual owner");
        let _ = release.send(());
    });
}

#[test]
fn cleanup_recovery_never_releases_a_durable_task_owner() {
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let (_release, rx) = oneshot::channel();
        let mut config = ScriptedParticipant::new("worker", &[]).config().clone();
        config.access = apex_core::Access::Edits;
        let participant = Arc::new(Held { config, release: Mutex::new(Some(rx)), started: None, cleanup_error: true });
        let runtime = ConcurrentRoom::new(Room::new(vec![participant], RoomOptions::default())).with_write_gate(gate.clone(), Some("task-42".into()));
        let batch = runtime.begin_post("@worker edit", None, &|_| {}).await.unwrap();
        let sink = |event| { if matches!(event, RoomEvent::TurnStarted { .. }) { runtime.stop(None); } };
        runtime.run(batch, &sink).await;
        assert_eq!(gate.owner().as_deref(), Some("task-42"));
        assert!(runtime.release_cleanup_hold(&ParticipantId::new("worker")));
        assert_eq!(gate.owner().as_deref(), Some("task-42"), "the host task lifecycle owns durable reservation release");
        gate.release("task-42");
    });
}

#[test]
fn a_manual_write_batch_keeps_its_gate_across_bot_hops() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let (release_second, rx_second) = oneshot::channel();
        let second_started = Arc::new(AtomicUsize::new(0));
        let mut first_config = ScriptedParticipant::new("first", &["@second continue"]).config().clone();
        first_config.access = apex_core::Access::Edits;
        let first = Arc::new(ScriptedParticipant::from_config(first_config));
        let mut second_config = ScriptedParticipant::new("second", &[]).config().clone();
        second_config.access = apex_core::Access::Edits;
        let second = Arc::new(Held { config: second_config, release: Mutex::new(Some(rx_second)), started: Some(second_started.clone()), cleanup_error: false });
        let runtime = ConcurrentRoom::new(Room::new(vec![first, second], RoomOptions::default())).with_write_gate(gate.clone(), None);
        let (release_other, rx_other) = oneshot::channel();
        let other_started = Arc::new(AtomicUsize::new(0));
        let mut other_config = ScriptedParticipant::new("other", &[]).config().clone();
        other_config.access = apex_core::Access::Edits;
        let other_participant = Arc::new(Held { config: other_config, release: Mutex::new(Some(rx_other)), started: Some(other_started.clone()), cleanup_error: false });
        let other = ConcurrentRoom::new(Room::new(vec![other_participant], RoomOptions::default())).with_write_gate(gate.clone(), None);
        let batch = runtime.begin_post("@first start", None, &|_| {}).await.unwrap();
        let other_batch = other.begin_post("@other start", None, &|_| {}).await.unwrap();
        let control = async {
            futures_timer::Delay::new(std::time::Duration::from_millis(30)).await;
            assert_eq!(second_started.load(Ordering::SeqCst), 1, "the next bot hop must start");
            assert_eq!(other_started.load(Ordering::SeqCst), 0, "another manual batch stays queued between hops");
            assert_eq!(gate.queued(), 1);
            let _ = release_second.send(());
            futures_timer::Delay::new(std::time::Duration::from_millis(30)).await;
            assert_eq!(other_started.load(Ordering::SeqCst), 1);
            let _ = release_other.send(());
        };
        futures::join!(runtime.run(batch, &|_| {}), other.run(other_batch, &|_| {}), control);
    });
}

#[test]
fn idle_model_finishes_before_another_models_turn_is_released() {
    block_on(async {
        let (runtime, release) = setup();
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let slow = runtime
            .begin_post("@null build", None, &sink)
            .await
            .unwrap();
        let fast = runtime
            .begin_post("@jigga plan", None, &sink)
            .await
            .unwrap();
        let control = async {
            runtime.run(fast, &sink).await;
            assert!(events.lock().unwrap().iter().any(|e| matches!(e, RoomEvent::MessageAdded { message } if message.speaker == Speaker::Bot(ParticipantId::new("jigga")))));
            assert!(!events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, RoomEvent::Idle)));
            release.send(()).unwrap();
        };
        futures::join!(runtime.run(slow, &sink), control);
        let room = runtime.room();
        let room = room.lock().await;
        assert_eq!(room.transcript().len(), 4);
        for (index, message) in room.transcript().iter().enumerate() {
            assert_eq!(message.seq, index);
        }
    });
}
#[test]
fn stopping_null_preserves_jiggas_turn_and_partial_null_reply() {
    block_on(async {
        let (runtime, _release) = setup();
        let events = Mutex::new(Vec::new());
        let sink = |event| {
            if matches!(&event, RoomEvent::TurnStarted { id } if id == &ParticipantId::new("null"))
            {
                runtime.stop(Some(&ParticipantId::new("null")));
            }
            events.lock().unwrap().push(event);
        };
        let batch = runtime
            .begin_post("@everyone work", None, &sink)
            .await
            .unwrap();
        runtime.run(batch, &sink).await;
        let events = events.lock().unwrap();
        assert!(events.iter().any(
            |e| matches!(e, RoomEvent::MessageAdded { message } if message.text == "fast finished")
        ));
        assert!(events.iter().any(
            |e| matches!(e, RoomEvent::ParticipantIdle { id } if id == &ParticipantId::new("null"))
        ));
    });
}
#[test]
fn target_preview_does_not_change_sticky_recipient() {
    block_on(async {
        let (runtime, _) = setup();
        assert_eq!(
            runtime.targets("@jigga next").await,
            vec![ParticipantId::new("jigga")]
        );
        assert_eq!(
            runtime.targets("keep working").await,
            vec![ParticipantId::new("null")]
        );
    });
}

#[test]
fn stop_all_prevents_a_reply_from_launching_a_new_bot_hop() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new("null", &["should not start"]));
        let jigga = Arc::new(ScriptedParticipant::new("jigga", &["@null next"]));
        let runtime =
            ConcurrentRoom::new(Room::new(vec![null.clone(), jigga], RoomOptions::default()));
        let sink = |event| {
            if matches!(event, RoomEvent::MessageAdded { message } if message.speaker == Speaker::Bot(ParticipantId::new("jigga")))
            {
                runtime.stop(None);
            }
        };
        let batch = runtime
            .begin_post("@jigga work", None, &sink)
            .await
            .unwrap();
        runtime.run(batch, &sink).await;
        assert!(
            null.requests().is_empty(),
            "stopped chain must not restart in a later hop"
        );
    });
}

#[test]
fn busy_participant_runs_again_after_release_without_reposting_human_text() {
    block_on(async {
        let (runtime, release) = setup();
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let first = runtime
            .begin_post("@null first", None, &sink)
            .await
            .unwrap();
        let second = runtime
            .begin_post("@null second", None, &sink)
            .await
            .unwrap();
        let control = async {
            futures_timer::Delay::new(std::time::Duration::from_millis(5)).await;
            assert_eq!(
                events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| matches!(e, RoomEvent::TurnStarted { .. }))
                    .count(),
                1
            );
            release.send(()).unwrap();
        };
        futures::join!(
            runtime.run(first, &sink),
            runtime.run(second, &sink),
            control
        );
        let events = events.lock().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, RoomEvent::TurnStarted { .. }))
                .count(),
            2
        );
        assert_eq!(events.iter().filter(|e| matches!(e, RoomEvent::MessageAdded { message } if message.speaker == Speaker::Human)).count(), 2);
    });
}

#[test]
fn targeted_stop_keeps_streamed_text_and_does_not_poison_the_next_turn() {
    block_on(async {
        let (runtime, _release) = setup();
        let events = Mutex::new(Vec::new());
        let sink = |event| {
            if matches!(&event, RoomEvent::Delta { id, .. } if id == &ParticipantId::new("null")) {
                runtime.stop(Some(&ParticipantId::new("null")));
            }
            events.lock().unwrap().push(event);
        };
        let batch = runtime
            .begin_post("@null first", None, &sink)
            .await
            .unwrap();
        runtime.run(batch, &sink).await;
        assert!(events.lock().unwrap().iter().any(|e| matches!(e, RoomEvent::MessageAdded { message } if message.text == "unfinished\n\n[Interrupted]")));
        let next = runtime
            .begin_turn(vec![ParticipantId::new("jigga")], None)
            .await
            .unwrap();
        runtime.run(next, &sink).await;
        assert!(events.lock().unwrap().iter().any(
            |e| matches!(e, RoomEvent::MessageAdded { message } if message.text == "fast finished")
        ));
    });
}

#[test]
fn a_bot_restarted_right_after_its_stop_runs_again_and_is_told_why() {
    block_on(async {
        let (runtime, _release) = setup();
        let null = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let stopped = std::sync::atomic::AtomicBool::new(false);
        let sink = |event: RoomEvent| {
            if matches!(&event, RoomEvent::Delta { id, .. } if id == &null) && !stopped.swap(true, std::sync::atomic::Ordering::SeqCst) {
                runtime.stop(Some(&null));
            }
            events.lock().unwrap().push(event);
        };
        let first = runtime.begin_post("@null first", None, &sink).await.unwrap();
        let restart = async {
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) { futures_timer::Delay::new(std::time::Duration::from_millis(1)).await; }
            let next = runtime.begin_turn(vec![null.clone()], None).await.unwrap().with_runner_context("Your access changed.".into(), false);
            runtime.run(next, &sink).await;
        };
        futures::join!(runtime.run(first, &sink), restart);
        let seen = events.lock().unwrap();
        let starts = seen.iter().filter(|e| matches!(e, RoomEvent::TurnStarted { id } if id == &null)).count();
        assert_eq!(starts, 2, "the restart must not be swallowed by the stop: {seen:?}");
    });
}

#[test]
fn targeted_approval_rejection_leaves_the_other_participant_waiting() {
    let desk = apex_core::ApprovalDesk::default();
    let (_, null) = desk.open_for(ParticipantId::new("null"));
    let (jigga_id, jigga) = desk.open_for(ParticipantId::new("jigga"));
    assert_eq!(desk.reject_for(&ParticipantId::new("null")), 1);
    assert_eq!(block_on(null).unwrap(), apex_core::Decision::Reject);
    assert_eq!(desk.waiting(), 1);
    desk.resolve(&jigga_id, apex_core::Decision::Approve);
    assert_eq!(block_on(jigga).unwrap(), apex_core::Decision::Approve);
}

#[test]
fn parallel_wave_requests_do_not_see_each_others_replies() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new("null", &["first answer"]));
        let jigga = Arc::new(ScriptedParticipant::new("jigga", &["second answer"]));
        let runtime = ConcurrentRoom::new(Room::new(
            vec![null.clone(), jigga.clone()],
            RoomOptions::default(),
        ));
        let batch = runtime
            .begin_post("@everyone work", None, &|_| {})
            .await
            .unwrap();
        runtime.run(batch, &|_| {}).await;
        assert_eq!(null.requests()[0].turns.len(), 1);
        assert!(!jigga.requests()[0]
            .turns
            .iter()
            .any(|t| t.content.contains("first answer")));
    });
}

#[test]
fn round_robin_requests_see_the_prior_reply_and_hops_keep_their_limit() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new(
            "null",
            &["@jigga next", "@jigga again"],
        ));
        let jigga = Arc::new(ScriptedParticipant::new(
            "jigga",
            &["@null next", "@null again"],
        ));
        let runtime = ConcurrentRoom::new(Room::new(
            vec![null.clone(), jigga.clone()],
            RoomOptions {
                policy: apex_core::TurnPolicy::RoundRobin,
                max_bot_hops: Some(1),
                ..Default::default()
            },
        ));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = runtime.begin_post("work", None, &sink).await.unwrap();
        runtime.run(batch, &sink).await;
        assert!(jigga.requests()[0]
            .turns
            .iter()
            .any(|t| t.content.contains("@jigga next")));
        assert!(events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, RoomEvent::HopLimitReached { limit: 1, next } if next == &vec![ParticipantId::new("null"), ParticipantId::new("jigga")])));
        assert_eq!(null.requests().len(), 2);
        assert_eq!(jigga.requests().len(), 2);
    });
}

#[test]
fn accepted_turns_keep_fifo_order_even_when_tasks_are_polled_in_reverse() {
    block_on(async {
        let (runtime, release) = setup();
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let first = runtime
            .begin_post("@null first", None, &sink)
            .await
            .unwrap();
        let second = runtime
            .begin_post("@null second", None, &sink)
            .await
            .unwrap();
        let control = async {
            futures_timer::Delay::new(std::time::Duration::from_millis(5)).await;
            assert!(
                !events
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|e| matches!(e, RoomEvent::TurnStarted { .. })),
                "second task must wait for the first accepted turn"
            );
            let unblock = async {
                futures_timer::Delay::new(std::time::Duration::from_millis(5)).await;
                release.send(()).unwrap();
            };
            futures::join!(runtime.run(first, &sink), unblock);
        };
        futures::join!(runtime.run(second, &sink), control);
    });
}

#[test]
fn second_writer_is_read_only_until_editor_finishes() {
    block_on(async {
        let (tx, rx) = oneshot::channel();
        let mut config = ScriptedParticipant::new("null", &[]).config().clone();
        config.access = apex_core::Access::Full;
        let slow = Arc::new(Held { config, release: Mutex::new(Some(rx)), started: None, cleanup_error: false });
        let mut config = ScriptedParticipant::new("jigga", &["done", "done"]).config().clone();
        config.access = apex_core::Access::Full;
        let fast = Arc::new(ScriptedParticipant::from_config(config));
        let runtime = ConcurrentRoom::new(Room::new(vec![slow, fast.clone()], RoomOptions::default()));
        let first = runtime.begin_post("@null build", None, &|_| {}).await.unwrap();
        let second = runtime.begin_post("@jigga plan", None, &|_| {}).await.unwrap();
        let control = async {
            runtime.run(second, &|_| {}).await;
            assert!(fast.requests()[0].system.contains("must not change any files"));
            tx.send(()).unwrap();
        };
        futures::join!(runtime.run(first, &|_| {}), control);
        let next = runtime.begin_turn(vec![ParticipantId::new("jigga")], None).await.unwrap();
        runtime.run(next, &|_| {}).await;
        assert!(fast.requests()[1].system.contains("may edit files and run commands"));
    });
}

#[test]
fn explicit_queued_recipients_survive_a_later_sticky_mention() {
    block_on(async {
        let (runtime, _) = setup();
        let initial = runtime.begin_post("@null first", None, &|_| {}).await.unwrap();
        let recipients = runtime.targets("keep building").await;
        let other = runtime.begin_post("@jigga plan", None, &|_| {}).await.unwrap();
        assert!(runtime.begin_post("keep building", Some(recipients), &|_| {}).await.is_ok());
        drop(initial); drop(other);
    });
}

#[test]
fn a_turn_with_a_zero_budget_buys_exactly_one_reply() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new("null", &["@jigga over to you"]));
        let jigga = Arc::new(ScriptedParticipant::new("jigga", &["never said"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![null.clone(), jigga.clone()], RoomOptions::default()));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = runtime.begin_turn(vec![ParticipantId::new("null")], Some(0)).await.unwrap();
        runtime.run(batch, &sink).await;
        assert_eq!(null.requests().len(), 1);
        assert!(jigga.requests().is_empty(), "a budget of 0 buys one reply, even though the room allows 3 rounds");
        let events = events.lock().unwrap();
        assert!(events.contains(&RoomEvent::HopLimitReached { limit: 0, next: vec![ParticipantId::new("jigga")] }));
        assert!(!events.iter().any(|e| matches!(e, RoomEvent::MessageAdded { message } if message.speaker == Speaker::Human)), "nothing is posted");
    });
}

#[test]
fn bots_let_answer_together_go_one_after_another() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new("null", &["first"]));
        let jigga = Arc::new(ScriptedParticipant::new("jigga", &["second"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![null.clone(), jigga.clone()], RoomOptions::default()));
        let batch = runtime.begin_turn(vec![ParticipantId::new("null"), ParticipantId::new("jigga")], Some(0)).await.unwrap();
        runtime.run(batch, &|_| {}).await;
        assert!(jigga.requests()[0].turns.iter().any(|t| t.content.contains("first")), "Jigga saw Null's reply");
    });
}

#[test]
fn a_turn_for_someone_who_left_is_refused() {
    block_on(async {
        let (runtime, _) = setup();
        let refused = runtime.begin_turn(vec![ParticipantId::new("ghost")], None).await;
        assert_eq!(refused.err(), Some("that participant is no longer in this room".to_string()));
    });
}

#[test]
fn without_a_budget_a_turn_keeps_the_rooms_round_limit() {
    block_on(async {
        let null = Arc::new(ScriptedParticipant::new("null", &["@jigga one"]));
        let jigga = Arc::new(ScriptedParticipant::new("jigga", &["@null two"]));
        let runtime = ConcurrentRoom::new(Room::new(
            vec![null.clone(), jigga.clone()],
            RoomOptions { policy: apex_core::TurnPolicy::Mention, max_bot_hops: Some(1), ..Default::default() },
        ));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = runtime.begin_turn(vec![ParticipantId::new("null")], None).await.unwrap();
        runtime.run(batch, &sink).await;
        assert_eq!(jigga.requests().len(), 1);
        assert!(events.lock().unwrap().contains(&RoomEvent::HopLimitReached { limit: 1, next: vec![ParticipantId::new("null")] }));
    });
}

#[test]
fn turn_settings_change_during_reply_preserves_current_turn_and_next_context() {
    block_on(async {
        let (release, rx) = oneshot::channel();
        let mut config = ScriptedParticipant::new("null", &[]).config().clone();
        config.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: Some("old-model".into()) };
        config.effort = Some("low".into());
        let original = config.clone();
        let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(ReasoningHeld { config, release: Mutex::new(Some(rx)) })], RoomOptions::default()));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = runtime.begin_post("@null remember this", None, &sink).await.unwrap();
        let control = async {
            let next = runtime.begin_post("@null next", None, &sink).await.unwrap();
            let mut next_run = Box::pin(runtime.run(next, &sink));
            assert!(futures::poll!(&mut next_run).is_pending(), "the second runner is waiting behind the active reply");
            let mut config = original.clone();
            config.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: Some("new-model".into()) };
            config.effort = Some("high".into());
            config.access = apex_core::Access::Full;
            let replacement = Arc::new(SettingsReply { config });
            let room = runtime.room();
            {
                let mut room = room.lock().await;
                assert!(room.replace_turn_settings(replacement));
                assert_eq!(room.transcript()[0].text, "@null remember this");
                assert_eq!(room.configs()[0].effort.as_deref(), Some("high"));
                assert_eq!(room.configs()[0].access, apex_core::Access::Full);
            }
            release.send(()).unwrap();
            next_run.await;
        };
        futures::join!(runtime.run(batch, &sink), control);
        let room = runtime.room();
        let room = room.lock().await;
        assert_eq!(room.transcript()[2].text, "slow finished");
        assert_eq!(room.transcript()[3].text, "new settings replied");
    });
}

struct ReasoningHeld {
    config: ParticipantConfig,
    release: Mutex<Option<oneshot::Receiver<()>>>,
}
#[async_trait]
impl Participant for ReasoningHeld {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, request: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        assert_eq!(request.effort_override.as_deref().or(self.config.effort.as_deref()), Some("low"), "the active turn keeps its original effective reasoning setting");
        let release = self.release.lock().unwrap().take();
        if let Some(release) = release { let _ = release.await; }
        assert_eq!(request.effort_override.as_deref().or(self.config.effort.as_deref()), Some("low"), "changing saved settings must not affect the active turn");
        Ok(Reply::text("slow finished"))
    }
}

struct SettingsReply { config: ParticipantConfig }
#[async_trait]
impl Participant for SettingsReply {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, request: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        assert!(format!("{request:?}").contains("remember this"));
        assert_eq!(request.effort_override.as_deref().or(self.config.effort.as_deref()), Some("high"), "the queued turn receives the updated effective reasoning setting");
        assert!(matches!(&self.config.backend, apex_core::Backend::Agent { model: Some(model), .. } if model == "new-model"));
        Ok(Reply::text("new settings replied"))
    }
}

type Log = Arc<Mutex<Vec<String>>>;
struct AccessWorker {
    config: ParticipantConfig,
    log: Log,
    release: Mutex<Option<oneshot::Receiver<()>>>,
    refuse_stop: bool,
}
#[async_trait]
impl Participant for AccessWorker {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        let level = format!("{:?}", self.config.access);
        self.log.lock().unwrap().push(format!("reply at {level}"));
        let release = self.release.lock().unwrap().take();
        if let Some(release) = release { let _ = release.await; }
        self.log.lock().unwrap().push(format!("finished at {level}"));
        Ok(Reply::text(format!("replied at {level}")))
    }
    async fn cancel_active_turn(&self) -> Result<bool, String> {
        self.log.lock().unwrap().push(format!("stopped {:?} worker", self.config.access));
        if self.refuse_stop { Err("process refused to exit".into()) } else { Ok(true) }
    }
}

/// Lower Access while a reply runs and a second prompt is already queued:
/// the reply finishes at Full, the Full worker is stopped, and only then does
/// the queued prompt run, at Read.
fn lower_access_with_a_queued_prompt(refuse_stop: bool) -> (Vec<String>, Vec<RoomEvent>, Vec<String>, bool) {
    block_on(async {
        let log: Log = Arc::default();
        let (release, rx) = oneshot::channel();
        let mut config = ScriptedParticipant::new("null", &[]).config().clone();
        config.access = apex_core::Access::Full;
        let full = Arc::new(AccessWorker { config: config.clone(), log: log.clone(), release: Mutex::new(Some(rx)), refuse_stop });
        let runtime = ConcurrentRoom::new(Room::new(vec![full.clone()], RoomOptions::default()));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let id = ParticipantId::new("null");
        let first = runtime.begin_post("@null first", None, &sink).await.unwrap();
        let control = async {
            let queued = runtime.begin_post("@null second", None, &sink).await.unwrap();
            let mut queued_run = Box::pin(runtime.run(queued, &sink));
            assert!(futures::poll!(&mut queued_run).is_pending(), "the second prompt waits behind the active reply");
            // What the host does for an Access change during a reply.
            let mut lowered = config.clone();
            lowered.access = apex_core::Access::Read;
            assert!(runtime.retire_after_turn(&id, full.clone()), "a reserved turn defers the retirement");
            assert!(runtime.room().lock().await.replace_turn_settings(Arc::new(AccessWorker { config: lowered, log: log.clone(), release: Mutex::new(None), refuse_stop: false })));
            assert!(!log.lock().unwrap().iter().any(|line| line.starts_with("stopped")), "nothing is stopped mid-reply");
            release.send(()).unwrap();
            queued_run.await;
        };
        futures::join!(runtime.run(first, &sink), control);
        let transcript = runtime.room().lock().await.transcript().iter().map(|m| m.text.clone()).collect();
        let pending = runtime.retirement_pending(&id);
        let log = log.lock().unwrap().clone();
        (log, events.into_inner().unwrap(), transcript, pending)
    })
}

#[test]
fn lowered_access_stops_the_old_worker_between_the_reply_and_the_queued_prompt() {
    let (log, _, transcript, pending) = lower_access_with_a_queued_prompt(false);
    assert_eq!(log, ["reply at Full", "finished at Full", "stopped Full worker", "reply at Read", "finished at Read"]);
    assert!(transcript.contains(&"replied at Full".to_string()), "the active reply is kept");
    assert!(transcript.contains(&"replied at Read".to_string()), "the queued prompt runs at the new level");
    assert!(!pending);
}

#[test]
fn a_queued_prompt_does_not_run_when_the_old_worker_will_not_stop() {
    let (log, events, transcript, pending) = lower_access_with_a_queued_prompt(true);
    assert_eq!(log, ["reply at Full", "finished at Full", "stopped Full worker"]);
    assert!(!transcript.iter().any(|text| text.contains("at Read")));
    assert!(events.iter().any(|event| matches!(event, RoomEvent::Failed { error, .. } if error.contains("process refused to exit"))));
    assert!(pending, "the next turn tries again before it runs");
}

fn access_worker(config: &ParticipantConfig, access: apex_core::Access, log: &Log, release: Option<oneshot::Receiver<()>>) -> Arc<AccessWorker> {
    let mut config = config.clone();
    config.access = access;
    Arc::new(AccessWorker { config, log: log.clone(), release: Mutex::new(release), refuse_stop: false })
}

/// A prompt waiting for the shared-folder write gate was prepared at Full.
/// Access is lowered to Read before it gets the gate: it must run at Read,
/// after the Full worker is stopped.
#[test]
fn a_prompt_waiting_for_the_write_gate_runs_at_the_lowered_access() {
    block_on(async {
        let log: Log = Arc::default();
        let config = ScriptedParticipant::new("null", &[]).config().clone();
        let full = access_worker(&config, apex_core::Access::Full, &log, None);
        let gate = apex_core::CheckoutWriteGate::new();
        let held = gate.acquire("another task", Arc::default()).await.unwrap();
        let runtime = ConcurrentRoom::new(Room::new(vec![full.clone()], RoomOptions::default()))
            .with_write_gate(gate.clone(), None);
        let sink = |_| {};
        let id = ParticipantId::new("null");
        let batch = runtime.begin_post("@null go", None, &sink).await.unwrap();
        let mut run = Box::pin(runtime.run(batch, &sink));
        assert!(futures::poll!(&mut run).is_pending(), "the prompt waits for the write gate");
        assert!(log.lock().unwrap().is_empty());
        assert!(runtime.retire_after_turn(&id, full.clone()), "the waiting prompt holds the turn");
        assert!(runtime.room().lock().await.replace_turn_settings(access_worker(&config, apex_core::Access::Read, &log, None)));
        drop(held);
        run.await;
        assert_eq!(*log.lock().unwrap(), ["stopped Full worker", "reply at Read", "finished at Read"]);
        assert!(!runtime.retirement_pending(&id));
    });
}

/// The background cleanup for one Access change owns a turn boundary. A
/// prompt queued after it cannot start first, and a second change made before
/// that prompt starts is applied to it, never stopping a reply mid-turn.
#[test]
fn background_cleanup_never_stops_a_later_reply() {
    block_on(async {
        let log: Log = Arc::default();
        let (release_first, first_rx) = oneshot::channel();
        let (release_edits, edits_rx) = oneshot::channel();
        let config = ScriptedParticipant::new("null", &[]).config().clone();
        let full = access_worker(&config, apex_core::Access::Full, &log, Some(first_rx));
        let runtime = ConcurrentRoom::new(Room::new(vec![full.clone()], RoomOptions::default()));
        let sink = |_| {};
        let id = ParticipantId::new("null");

        let first = runtime.begin_post("@null first", None, &sink).await.unwrap();
        let mut first_run = Box::pin(runtime.run(first, &sink));
        assert!(futures::poll!(&mut first_run).is_pending());
        // First change, mid-reply: Full -> Edits, with its background cleanup.
        let edits = access_worker(&config, apex_core::Access::Edits, &log, Some(edits_rx));
        assert!(runtime.retire_after_turn(&id, full.clone()));
        assert!(runtime.room().lock().await.replace_turn_settings(edits.clone()));
        let mut cleanup = Box::pin(runtime.retire_when_idle(&id));
        assert!(futures::poll!(&mut cleanup).is_pending());

        let second = runtime.begin_post("@null second", None, &sink).await.unwrap();
        let mut second_run = Box::pin(runtime.run(second, &sink));
        assert!(futures::poll!(&mut second_run).is_pending());
        release_first.send(()).unwrap();
        first_run.await;
        assert!(futures::poll!(&mut second_run).is_pending());
        assert!(!log.lock().unwrap().iter().any(|line| line == "reply at Edits"), "the queued prompt waits for the cleanup");

        // Second change before that prompt starts: Edits -> Read.
        assert!(runtime.retire_after_turn(&id, edits.clone()));
        assert!(runtime.room().lock().await.replace_turn_settings(access_worker(&config, apex_core::Access::Read, &log, None)));
        cleanup.await.unwrap();
        let _ = release_edits.send(());
        second_run.await;
        assert_eq!(*log.lock().unwrap(), [
            "reply at Full", "finished at Full", "stopped Full worker", "stopped Edits worker", "reply at Read", "finished at Read",
        ]);
        assert!(!runtime.retirement_pending(&id));
    });
}

/// The queued turn has drained retirements and is waiting for the room lock
/// when the host, holding that lock, queues the Full worker and swaps in Read.
/// The turn must stop the Full worker before it starts at Read.
#[test]
fn an_access_change_made_under_the_room_lock_at_turn_start_is_retired_first() {
    block_on(async {
        let log: Log = Arc::default();
        let (release_first, first_rx) = oneshot::channel();
        let config = ScriptedParticipant::new("null", &[]).config().clone();
        let full = access_worker(&config, apex_core::Access::Full, &log, Some(first_rx));
        let runtime = ConcurrentRoom::new(Room::new(vec![full.clone()], RoomOptions::default()));
        let sink = |_| {};
        let id = ParticipantId::new("null");
        let first = runtime.begin_post("@null first", None, &sink).await.unwrap();
        let mut first_run = Box::pin(runtime.run(first, &sink));
        assert!(futures::poll!(&mut first_run).is_pending());
        let second = runtime.begin_post("@null second", None, &sink).await.unwrap();
        let mut second_run = Box::pin(runtime.run(second, &sink));
        assert!(futures::poll!(&mut second_run).is_pending());
        release_first.send(()).unwrap();
        first_run.await;

        let room = runtime.room();
        let mut held = room.lock().await;
        assert!(futures::poll!(&mut second_run).is_pending(), "the next turn waits for the room lock");
        assert!(runtime.retire_after_turn(&id, full.clone()));
        assert!(held.replace_turn_settings(access_worker(&config, apex_core::Access::Read, &log, None)));
        drop(held);
        second_run.await;
        assert_eq!(*log.lock().unwrap(), ["reply at Full", "finished at Full", "stopped Full worker", "reply at Read", "finished at Read"]);
        assert!(!runtime.retirement_pending(&id));
    });
}

/// An old worker whose stop waits for the test, holding the reader at the
/// start of its turn so its access can be changed there.
struct SlowStop {
    config: ParticipantConfig,
    log: Log,
    release: Mutex<Option<oneshot::Receiver<()>>>,
}
#[async_trait]
impl Participant for SlowStop {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        unreachable!("a retired worker never replies")
    }
    async fn cancel_active_turn(&self) -> Result<bool, String> {
        let release = self.release.lock().unwrap().take();
        if let Some(release) = release { let _ = release.await; }
        self.log.lock().unwrap().push("stopped slow worker".into());
        Ok(true)
    }
}

/// A Read reader in a batch whose writer is waiting for the write gate is
/// raised to Full at the start of its turn, then lowered back to Read while it
/// waits to write. It must not deadlock against its own batch's writer, and
/// it must run at Read with both old workers stopped first.
#[test]
fn a_reader_raised_then_lowered_while_its_batch_waits_to_write_runs_at_read() {
    block_on(async {
        let (writer_log, reader_log): (Log, Log) = (Arc::default(), Arc::default());
        let writer_config = ScriptedParticipant::new("writer", &[]).config().clone();
        let reader_config = ScriptedParticipant::new("reader", &[]).config().clone();
        let writer = access_worker(&writer_config, apex_core::Access::Full, &writer_log, None);
        let reader = access_worker(&reader_config, apex_core::Access::Read, &reader_log, None);
        let gate = apex_core::CheckoutWriteGate::new();
        let held = gate.acquire("another task", Arc::default()).await.unwrap();
        let room = Room::new(vec![writer, reader.clone()], RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
        let runtime = ConcurrentRoom::new(room).with_write_gate(gate.clone(), None);
        let sink = |_| {};
        let id = ParticipantId::new("reader");
        let batch = runtime.begin_post("hello", None, &sink).await.unwrap();
        let (release_slow, slow_rx) = oneshot::channel();
        let slow = Arc::new(SlowStop { config: reader_config.clone(), log: reader_log.clone(), release: Mutex::new(Some(slow_rx)) });
        assert!(runtime.retire_after_turn(&id, slow));
        let mut run = Box::pin(runtime.run(batch, &sink));
        assert!(futures::poll!(&mut run).is_pending(), "the writer waits for the gate; the reader is stopping an old worker");
        assert!(reader_log.lock().unwrap().is_empty());

        // Raised to Full at the start of the reader's turn.
        assert!(runtime.retire_after_turn(&id, reader.clone()));
        let full = access_worker(&reader_config, apex_core::Access::Full, &reader_log, None);
        assert!(runtime.room().lock().await.replace_turn_settings(full.clone()));
        release_slow.send(()).unwrap();
        assert!(futures::poll!(&mut run).is_pending(), "the raised reader now waits to write");
        assert_eq!(*reader_log.lock().unwrap(), ["stopped slow worker", "stopped Read worker"]);

        // Lowered back to Read during that wait.
        assert!(runtime.retire_after_turn(&id, full));
        assert!(runtime.room().lock().await.replace_turn_settings(access_worker(&reader_config, apex_core::Access::Read, &reader_log, None)));
        drop(held);
        run.await;
        assert_eq!(*writer_log.lock().unwrap(), ["reply at Full", "finished at Full"]);
        assert_eq!(*reader_log.lock().unwrap(), [
            "stopped slow worker", "stopped Read worker", "stopped Full worker", "reply at Read", "finished at Read",
        ]);
        assert!(!runtime.retirement_pending(&id));
    });
}

#[test]
fn an_idle_agent_is_retired_by_its_caller() {
    let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(ScriptedParticipant::new("null", &[]))], RoomOptions::default()));
    let old: Arc<dyn Participant> = Arc::new(ScriptedParticipant::new("null", &[]));
    assert!(!runtime.retire_after_turn(&ParticipantId::new("null"), old));
    assert!(!runtime.retirement_pending(&ParticipantId::new("null")));
}

#[test]
fn active_settings_cannot_change_persona_or_provider() {
    block_on(async {
        let mut config = ScriptedParticipant::new("null", &[]).config().clone();
        config.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: Some("old-model".into()) };
        let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(SettingsReply { config: config.clone() })], RoomOptions::default()));
        let room = runtime.room();
        let mut room = room.lock().await;
        let mut changed = config.clone();
        changed.display_name = "Renamed".into();
        changed.persona = "Be someone else.".into();
        assert!(!room.replace_turn_settings(Arc::new(SettingsReply { config: changed })));
        let mut changed = config.clone();
        changed.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: Some("new-model".into()) };
        assert!(!room.replace_turn_settings(Arc::new(SettingsReply { config: changed })));
        assert_eq!(room.configs()[0], config);
    });
}

/// An Agents-tab rename reaches chats whose bots are busy replying.
#[test]
fn a_rename_can_land_while_bots_are_replying() {
    block_on(async {
        let mut config = ScriptedParticipant::new("jigga", &[]).config().clone();
        config.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: Some("old-model".into()) };
        let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(SettingsReply { config: config.clone() })], RoomOptions::default()));
        let room = runtime.room();
        let mut room = room.lock().await;
        let mut renamed = config.clone();
        renamed.display_name = "Atlas".into();
        assert!(room.replace_turn_settings(Arc::new(SettingsReply { config: renamed.clone() })));
        assert_eq!(room.configs()[0], renamed);
        assert_eq!(room.resolve_targets("@atlas go"), vec![ParticipantId::new("jigga")]);
    });
}

/// A host's start work that takes a while, as a snapshot of a large folder does.
struct HeldStart {
    release: Mutex<Option<oneshot::Receiver<()>>>,
}
impl apex_core::TurnStartHook for HeldStart {
    fn before_turn<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            let release = self.release.lock().unwrap().take();
            if let Some(release) = release { let _ = release.await; }
        })
    }
}

#[test]
fn the_turn_awaits_the_hosts_start_work_before_the_bot_starts() {
    use futures::FutureExt;
    block_on(async {
        let bot = Arc::new(ScriptedParticipant::new("null", &["done"]));
        let (release, ready) = oneshot::channel();
        let room = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()))
            .with_turn_start(Arc::new(HeldStart { release: Mutex::new(Some(ready)) }));
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = room.begin_post("@null go", None, &sink).await.unwrap();
        let mut run = Box::pin(room.run(batch, &sink));
        assert!(run.as_mut().now_or_never().is_none(), "the turn waits for the start work");
        assert!(bot.requests().is_empty(), "the bot has not started");
        assert!(!events.lock().unwrap().iter().any(|e| matches!(e, RoomEvent::TurnStarted { .. })));
        release.send(()).unwrap();
        run.await;
        assert_eq!(bot.requests().len(), 1);
        assert!(events.lock().unwrap().contains(&RoomEvent::TurnStarted { id: ParticipantId::new("null") }));
    });
}

#[test]
fn stop_during_the_hosts_start_work_never_starts_the_reply() {
    use futures::FutureExt;
    block_on(async {
        let mut config = ScriptedParticipant::new("null", &["must not run"]).config().clone();
        config.access = apex_core::Access::Full;
        let bot = Arc::new(ScriptedParticipant::from_config(config));
        let (release, ready) = oneshot::channel();
        let room = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()))
            .with_turn_start(Arc::new(HeldStart { release: Mutex::new(Some(ready)) }));
        let batch = room.begin_post("@null work", None, &|_| {}).await.unwrap();
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let mut run = Box::pin(room.run(batch, &sink));
        assert!(run.as_mut().now_or_never().is_none());
        room.stop(None);
        release.send(()).unwrap();
        run.await;
        assert!(bot.requests().is_empty());
        assert!(!room.busy());
        // The editor's place is given up before idle, as at the end of a turn.
        assert_eq!(events.lock().unwrap().as_slice(), &[
            RoomEvent::EditorChanged { id: Some(ParticipantId::new("null")) },
            RoomEvent::EditorChanged { id: None },
            RoomEvent::ParticipantIdle { id: ParticipantId::new("null") },
            RoomEvent::Idle,
        ]);
    });
}

#[test]
fn a_task_room_runs_readers_while_its_writers_wait_for_the_checkout() {
    use futures::FutureExt;
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        let participant = |id: &str, access| {
            let mut config = ScriptedParticipant::new(id, &["finished"]).config().clone();
            config.access = access;
            Arc::new(ScriptedParticipant::from_config(config)) as Arc<dyn Participant>
        };
        let roster = vec![
            participant("writer", apex_core::Access::Edits),
            participant("reader", apex_core::Access::Read),
            participant("writer2", apex_core::Access::Full),
        ];
        let options = RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() };
        let runtime = ConcurrentRoom::new(Room::new(roster, options)).with_write_gate(gate.clone(), Some("task-42".into()));
        gate.restore_hold("other-task").unwrap();
        let events = Mutex::new(Vec::new());
        let sink = |event| events.lock().unwrap().push(event);
        let batch = runtime.begin_post("work", None, &sink).await.unwrap();
        let run = runtime.run(batch, &sink);
        futures::pin_mut!(run);
        assert!(run.as_mut().now_or_never().is_none(), "task writers must wait for another task's hold");
        assert_eq!(gate.queued(), 1);
        let started: Vec<_> = events.lock().unwrap().iter().filter_map(|event| match event {
            RoomEvent::TurnStarted { id } => Some(id.as_str().to_owned()),
            _ => None,
        }).collect();
        assert_eq!(started, vec!["reader"], "the reader finishes while writers wait, even behind a writer in the roster");
        assert!(runtime.room().lock().await.transcript().iter().any(|m| m.speaker == Speaker::Bot(ParticipantId::new("reader"))));
        assert!(gate.release("other-task"));
        run.await;
        let editors: Vec<_> = events.lock().unwrap().iter().filter_map(|event| match event {
            RoomEvent::EditorChanged { id: Some(id) } => Some(id.as_str().to_owned()),
            _ => None,
        }).collect();
        assert_eq!(editors, vec!["writer", "writer2"], "both writers keep edit access and run in roster order");
        assert_eq!(gate.owner().as_deref(), Some("task-42"), "the task keeps the checkout after its batch");
    });
}

#[test]
fn a_turn_cancelled_before_running_releases_its_recipient_before_room_idle() {
    block_on(async {
        let bot = Arc::new(ScriptedParticipant::new("auto", &["must not run"]));
        let room = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
        let batch = room.begin_post("@auto work", None, &|_| {}).await.unwrap();
        room.stop(None);
        let events = Mutex::new(Vec::new());
        let sink = |event| {
            // A sink can stop again; terminal notification must not hold slots.
            if matches!(&event, RoomEvent::ParticipantIdle { .. }) { room.stop(None); }
            events.lock().unwrap().push(event);
        };
        room.run(batch, &sink).await;
        assert!(bot.requests().is_empty());
        assert_eq!(events.lock().unwrap().as_slice(), &[
            RoomEvent::ParticipantIdle { id: ParticipantId::new("auto") },
            RoomEvent::Idle,
        ]);
    });
}

#[test]
fn a_removed_recipient_releases_its_reservation_before_room_idle() {
    block_on(async {
        let bot = Arc::new(ScriptedParticipant::new("auto", &["must not run"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
        let batch = runtime.begin_post("@auto work", None, &|_| {}).await.unwrap();
        runtime.room().lock().await.remove_participant(&ParticipantId::new("auto"));
        let events = Mutex::new(Vec::new());
        runtime.run(batch, &|event| events.lock().unwrap().push(event)).await;
        assert!(bot.requests().is_empty());
        assert_eq!(events.lock().unwrap().as_slice(), &[
            RoomEvent::ParticipantIdle { id: ParticipantId::new("auto") },
            RoomEvent::Idle,
        ]);
    });
}

#[test]
fn voice_request_is_correlated_idempotent_and_does_not_hop() {
 block_on(async {
  let first=Arc::new(ScriptedParticipant::new("first", &["@second continue"]));
  let second=Arc::new(ScriptedParticipant::new("second", &["unexpected"]));
  let runtime=ConcurrentRoom::new(Room::new(vec![first.clone(),second.clone()],RoomOptions::default()));
  let events=Mutex::new(Vec::new());let sink=|e|events.lock().unwrap().push(e);
  let batch=runtime.begin_voice_post("hello",ParticipantId::new("first"),"v1".into(),&sink).await.unwrap().unwrap();
  assert!(runtime.begin_voice_post("hello",ParticipantId::new("first"),"v1".into(),&sink).await.unwrap().is_none());
  assert!(runtime.begin_voice_post("different",ParticipantId::new("first"),"v1".into(),&sink).await.is_err());
  runtime.run(batch,&sink).await;
  assert_eq!(first.requests().len(),1);assert_eq!(second.requests().len(),0);
  assert!(events.lock().unwrap().iter().any(|e|matches!(e,RoomEvent::VoiceEvent{client_turn_id,event,..} if client_turn_id=="v1"&&matches!(**event,RoomEvent::Delta{..}))));
  assert_eq!(runtime.stop_request(&ParticipantId::new("first"),"v1"),"already-ended");
  let typed=runtime.begin_post("@first new unrelated",None,&sink).await.unwrap();
  assert_eq!(runtime.stop_request(&ParticipantId::new("first"),"v1"),"already-ended");
  runtime.run(typed,&sink).await;
 });
}
#[test]
fn voice_cancel_only_its_ticket_and_keeps_terminal_canceled() {
 block_on(async {
  let (runtime,_release)=setup();let sink=|_|{};
  let batch=runtime.begin_voice_post("go",ParticipantId::new("null"),"v2".into(),&sink).await.unwrap().unwrap();
  assert_eq!(runtime.stop_request(&ParticipantId::new("jigga"),"v2"),"mismatch");
  assert_eq!(runtime.stop_request(&ParticipantId::new("null"),"v2"),"stopped");
  runtime.run(batch,&sink).await;
  assert!(runtime.begin_voice_post("go",ParticipantId::new("null"),"v2".into(),&sink).await.unwrap().is_none());
 });
}

#[test]
fn queued_reader_upgraded_to_full_waits_for_other_rooms_checkout_lease() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    block_on(async {
        let gate = apex_core::CheckoutWriteGate::new();
        gate.restore_hold("other-room").unwrap();
        let started = Arc::new(AtomicUsize::new(0));
        let (release, rx) = oneshot::channel();
        let config = ScriptedParticipant::new("reader", &[]).config().clone();
        let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(Held { config: config.clone(), release: Mutex::new(Some(rx)), started: None, cleanup_error: false })], RoomOptions::default())).with_write_gate(gate.clone(), None);
        let active = runtime.begin_post("@reader inspect", None, &|_| {}).await.unwrap();
        let queued = runtime.begin_post("@reader next", None, &|_| {}).await.unwrap();
        let active_run = runtime.run(active, &|_| {});
        let queued_run = runtime.run(queued, &|_| {});
        futures::pin_mut!(active_run, queued_run);
        assert!(futures::poll!(&mut active_run).is_pending());
        assert!(futures::poll!(&mut queued_run).is_pending());
        let mut next = config;
        next.access = apex_core::Access::Full;
        assert!(runtime.room().lock().await.replace_turn_settings(Arc::new(Held { config: next, release: Mutex::new(None), started: Some(started.clone()), cleanup_error: false })));
        release.send(()).unwrap();
        active_run.await;
        assert!(futures::poll!(&mut queued_run).is_pending(), "the upgraded writer must wait for checkout admission");
        assert_eq!(started.load(Ordering::SeqCst), 0, "Full cannot execute under another room's lease");
        assert_eq!(gate.queued(), 1);
        gate.release("other-room");
        queued_run.await;
        assert_eq!(started.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn a_reply_keeps_the_model_it_ran_on_when_settings_change_mid_turn() {
    block_on(async {
        let on = |model: &str| {
            let mut config = ScriptedParticipant::new("writer", &[]).config().clone();
            config.backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::ClaudeCode, model: Some(model.into()) };
            config
        };
        let (release, rx) = oneshot::channel();
        let runtime = ConcurrentRoom::new(Room::new(vec![Arc::new(Held { config: on("opus"), release: Mutex::new(Some(rx)), started: None, cleanup_error: false })], RoomOptions::default()));
        let first = runtime.begin_post("@writer go", None, &|_| {}).await.unwrap();
        let run = runtime.run(first, &|_| {});
        futures::pin_mut!(run);
        assert!(futures::poll!(&mut run).is_pending());
        assert!(runtime.room().lock().await.replace_turn_settings(Arc::new(Held { config: on("sonnet"), release: Mutex::new(None), started: None, cleanup_error: false })));
        release.send(()).unwrap();
        run.await;
        let second = runtime.begin_post("@writer again", None, &|_| {}).await.unwrap();
        runtime.run(second, &|_| {}).await;
        let shared = runtime.room();
        let room = shared.lock().await;
        let models: Vec<_> = room.transcript().iter().map(|m| m.model.as_deref()).collect();
        assert_eq!(models, [None, Some("opus"), None, Some("sonnet")], "yours name no model; each reply names its own");
    });
}

#[test]
fn read_only_line_never_doubles_the_full_stop() {
    assert_eq!(
        apex_core::read_only_line("Beta", "Alpha", "The folder is not a Git repository."),
        "Beta is read-only this turn: Alpha is editing and Deck couldn't make a separate copy (The folder is not a Git repository)."
    );
}

#[derive(Clone)]
struct LifecycleProbe {
    starts: Arc<Mutex<Vec<apex_core::Access>>>,
    finishes: Arc<AtomicUsize>,
}
struct LifecycleLease(Arc<AtomicUsize>);
impl Drop for LifecycleLease { fn drop(&mut self) {self.0.fetch_add(1,Ordering::SeqCst);} }
impl apex_core::TurnLifecycleHook for LifecycleProbe {
    fn start<'a>(&'a self,_:&'a ParticipantId,_:&'a mut TurnRequest,access:apex_core::Access)->futures::future::BoxFuture<'a,Option<Box<dyn Send>>> {
        Box::pin(async move {self.starts.lock().unwrap().push(access);Some(Box::new(LifecycleLease(self.finishes.clone())) as Box<dyn Send>)})
    }
}
#[test]
fn lifecycle_lease_finishes_on_success_failure_stop_and_dropped_future() {
    use futures::FutureExt;
    struct Failing(ParticipantConfig);
    #[async_trait]
    impl Participant for Failing {
        fn config(&self)->&ParticipantConfig {&self.0}
        async fn respond(&self,_:TurnRequest,_:DeltaSink<'_>)->Result<Reply,ParticipantError>{Err(ParticipantError::Failed("fixture".into()))}
    }
    block_on(async {
        let probe=LifecycleProbe {starts:Arc::default(),finishes:Arc::default()};
        for mode in 0..4 {
            let (sender,release)=oneshot::channel();
            let config=ScriptedParticipant::new("null",&[]).config().clone();
            let bot:Arc<dyn Participant>=match mode {
                0=>Arc::new(ScriptedParticipant::new("null",&["done"])),
                1=>Arc::new(Failing(config)),
                _=>Arc::new(Held {config,release:Mutex::new(Some(release)),started:None,cleanup_error:false})
            };
            let runtime=ConcurrentRoom::new(Room::new(vec![bot],RoomOptions::default())).with_turn_lifecycle(Arc::new(probe.clone()));
            let batch=runtime.begin_post("@null go",None,&|_|{}).await.unwrap();
            let mut run=Box::pin(runtime.run(batch,&|_|{}));
            if mode<2 {run.await;} else {
                assert!(run.as_mut().now_or_never().is_none());
                if mode==2 {runtime.stop(None);run.await;} else {drop(run);}
                drop(sender);
            }
            assert_eq!(probe.finishes.load(Ordering::SeqCst),mode+1);
        }
        assert_eq!(probe.starts.lock().unwrap().len(),4);
    });
}

#[test]
fn lifecycle_receives_read_scope_for_planning_turns_without_a_workspace() {
    block_on(async {
        let probe=LifecycleProbe {starts:Arc::default(),finishes:Arc::default()};
        let mut config=ScriptedParticipant::new("null",&["plan"]).config().clone();config.access=apex_core::Access::Full;
        let room=Room::new(vec![Arc::new(ScriptedParticipant::from_config(config))],RoomOptions::default());
        room.plan_handle().store(true,Ordering::SeqCst);
        let runtime=ConcurrentRoom::new(room).with_turn_lifecycle(Arc::new(probe.clone()));
        let batch=runtime.begin_post("@null plan",None,&|_|{}).await.unwrap();runtime.run(batch,&|_|{}).await;
        assert_eq!(*probe.starts.lock().unwrap(),vec![apex_core::Access::Read]);
        assert_eq!(probe.finishes.load(Ordering::SeqCst),1);
    });
}

#[test]
fn deferred_retirement_revokes_and_clears_between_turns_and_not_again_when_already_drained() {
    struct OrderedLifecycle {
        log: Log,
    }
    struct Lease(Log);
    impl Drop for Lease {
        fn drop(&mut self) {
            self.0.lock().unwrap().push("lease dropped".into());
        }
    }
    impl apex_core::TurnLifecycleHook for OrderedLifecycle {
        fn revoke(&self, id: Option<&ParticipantId>) {
            self.log
                .lock()
                .unwrap()
                .push(format!("revoke {}", id.map_or("all", ParticipantId::as_str)));
        }
        fn on_retired(&self, id: &ParticipantId) {
            self.log
                .lock()
                .unwrap()
                .push(format!("on_retired {}", id.as_str()));
        }
        fn start<'a>(
            &'a self,
            id: &'a ParticipantId,
            _: &'a mut TurnRequest,
            access: apex_core::Access,
        ) -> futures::future::BoxFuture<'a, Option<Box<dyn Send>>> {
            let log = self.log.clone();
            let who = id.as_str().to_owned();
            Box::pin(async move {
                log.lock().unwrap().push(format!("start {who} at {access:?}"));
                Some(Box::new(Lease(log)) as Box<dyn Send>)
            })
        }
    }

    block_on(async {
        let log: Log = Arc::default();
        let (release_first, first_rx) = oneshot::channel();
        let config = ScriptedParticipant::new("null", &[]).config().clone();
        let full = access_worker(&config, apex_core::Access::Full, &log, Some(first_rx));
        let runtime = ConcurrentRoom::new(Room::new(vec![full.clone()], RoomOptions::default()))
            .with_turn_lifecycle(Arc::new(OrderedLifecycle { log: log.clone() }));
        let sink = |_| {};
        let id = ParticipantId::new("null");

        let first = runtime.begin_post("@null first", None, &sink).await.unwrap();
        let mut first_run = Box::pin(runtime.run(first, &sink));
        assert!(futures::poll!(&mut first_run).is_pending());

        let second = runtime.begin_post("@null second", None, &sink).await.unwrap();
        let mut second_run = Box::pin(runtime.run(second, &sink));
        assert!(futures::poll!(&mut second_run).is_pending());

        // Lower Access mid-reply: Turn 1 keeps running with its lease; retirement waits.
        assert!(runtime.retire_after_turn(&id, full.clone()));
        assert!(runtime
            .room()
            .lock()
            .await
            .replace_turn_settings(access_worker(&config, apex_core::Access::Read, &log, None)));
        assert!(
            !log.lock().unwrap().iter().any(|entry| entry.starts_with("revoke")),
            "changing Access mid-reply must not revoke Turn 1's active lease"
        );

        release_first.send(()).unwrap();
        first_run.await;
        second_run.await;

        // Background cleanup after Turn 2 already drained retirement must be a no-op.
        assert_eq!(runtime.retire_when_idle(&id).await.unwrap(), false);
        assert_eq!(
            *log.lock().unwrap(),
            [
                "start null at Full",
                "reply at Full",
                "finished at Full",
                "lease dropped",
                "revoke null",
                "stopped Full worker",
                "on_retired null",
                "start null at Read",
                "reply at Read",
                "finished at Read",
                "lease dropped",
            ]
        );
    });
}

#[test]
fn shared_folder_notice_is_said_once_per_agent_in_a_thread() {
    struct NotGit;
    impl apex_core::CopyProvider for NotGit {
        fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
            Box::pin(async move { Err("The folder is not a Git repository.".into()) })
        }
        fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
            Box::pin(async move {})
        }
    }

    block_on(async {
        let make_writer = |id: &str| {
            let mut config = ScriptedParticipant::new(id, &["done", "done"]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let room = Room::new(
            vec![make_writer("A"), make_writer("B")],
            RoomOptions { policy: apex_core::TurnPolicy::Mention, max_bot_hops: Some(0), ..Default::default() },
        );
        let concurrent = ConcurrentRoom::new(room).with_copies(Arc::new(NotGit));

        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);

        // Two turns for A in the same folder: the reason has not changed, so
        // the thread is told once, not once per turn.
        for text in ["@A hi", "@A again"] {
            let batch = concurrent.begin_post(text, None, &sink).await.unwrap();
            concurrent.run(batch, &sink).await;
        }
        let deck = apex_core::Speaker::Bot(ParticipantId::new("deck"));
        let transcript = concurrent.room().lock().await.transcript().to_vec();
        let notices: Vec<_> = transcript.iter().filter(|m| m.speaker == deck).collect();
        assert_eq!(notices.len(), 1, "one notice for A, not one per turn: {transcript:?}");
        assert_eq!(notices[0].text, apex_core::shared_folder_line("A", "The folder is not a Git repository."));

        // B's first turn is B's own news: the earlier line named A.
        let batch = concurrent.begin_post("@B hi", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;
        let transcript = concurrent.room().lock().await.transcript().to_vec();
        let notices: Vec<_> = transcript.iter().filter(|m| m.speaker == deck).map(|m| m.text.clone()).collect();
        assert_eq!(notices, vec![
            apex_core::shared_folder_line("A", "The folder is not a Git repository."),
            apex_core::shared_folder_line("B", "The folder is not a Git repository."),
        ]);

        // Still one unbroken sequence, and every announced message is in it.
        let seqs: Vec<usize> = transcript.iter().map(|m| m.seq).collect();
        assert_eq!(seqs, (0..transcript.len()).collect::<Vec<_>>());
        let added: Vec<apex_core::Message> = events.lock().unwrap().iter().filter_map(|e| match e {
            RoomEvent::MessageAdded { message } => Some(message.clone()),
            _ => None,
        }).collect();
        assert_eq!(added, transcript);
    });
}

/// Hands B a task folder and every other agent a copy, and records which
/// agents' turns were sent to the fold.
struct TaskFolderProvider {
    folder: PathBuf,
    copy: PathBuf,
    copies_made: Arc<AtomicUsize>,
    finished: Arc<Mutex<Vec<ParticipantId>>>,
}
impl apex_core::CopyProvider for TaskFolderProvider {
    fn active_copy<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, Option<apex_core::CopyGrant>> {
        let grant = (id.as_str() == "B").then(|| apex_core::CopyGrant { path: self.folder.clone(), task_branch: Some("fix/paste-images".into()) });
        Box::pin(async move { grant })
    }
    fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> futures::future::BoxFuture<'a, Result<PathBuf, String>> {
        self.copies_made.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Ok(self.copy.clone()) })
    }
    fn turn_finished<'a>(&'a self, id: &'a ParticipantId, _: bool, _stop: Arc<std::sync::atomic::AtomicBool>) -> futures::future::BoxFuture<'a, ()> {
        self.finished.lock().unwrap().push(id.clone());
        Box::pin(async move {})
    }
}
fn task_folder_provider() -> Arc<TaskFolderProvider> {
    Arc::new(TaskFolderProvider {
        folder: PathBuf::from("/tmp/apex-deck-worktrees/fix-paste-images"),
        copy: PathBuf::from("/tmp/apex-deck-worktrees/agent-a-thread"),
        copies_made: Arc::default(),
        finished: Arc::default(),
    })
}
fn full_writer(id: &str) -> Arc<ScriptedParticipant> {
    let mut config = ScriptedParticipant::new(id, &["done"]).config().clone();
    config.access = apex_core::Access::Full;
    Arc::new(ScriptedParticipant::from_config(config))
}
fn editors_taken(events: &[RoomEvent]) -> Vec<ParticipantId> {
    events.iter().filter_map(|e| match e { RoomEvent::EditorChanged { id: Some(id) } => Some(id.clone()), _ => None }).collect()
}

#[test]
fn a_turn_in_a_task_folder_folds_nothing_back() {
    block_on(async {
        let (a, b) = (full_writer("A"), full_writer("B"));
        let room = Room::new(vec![a.clone(), b.clone()], RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
        let provider = task_folder_provider();
        let concurrent = ConcurrentRoom::new(room).with_copies(provider.clone());
        let batch = concurrent.begin_post("hello", None, &|_| {}).await.unwrap();
        concurrent.run(batch, &|_| {}).await;
        let req = &b.requests()[0];
        assert_eq!(req.cwd, Some(provider.folder.clone()));
        assert_eq!(req.access, Some(apex_core::Access::Full));
        // The Git setting is off by default, so nothing here says to open a pull request.
        assert!(req.system.contains(&apex_core::task_turn_line(&provider.folder, "fix/paste-images", false)), "{}", req.system);
        assert!(!req.system.contains("push and open the pull request"), "{}", req.system);
        assert!(apex_core::task_turn_line(&provider.folder, "fix/paste-images", true).contains("Commit, push and open the pull request from here."));
        assert!(!req.system.contains("Deck folds your file changes back"), "a task folder is not a copy: {}", req.system);
        // A still works in a copy that folds back; B's turn is never sent to the fold.
        assert_eq!(a.requests()[0].cwd, Some(provider.copy.clone()));
        assert_eq!(provider.copies_made.load(Ordering::SeqCst), 1);
        assert_eq!(*provider.finished.lock().unwrap(), vec![ParticipantId::new("A")]);
    });
}

#[test]
fn a_lone_agent_turn_runs_in_its_task_folder() {
    block_on(async {
        let b = full_writer("B");
        let room = Room::new(vec![b.clone()], RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
        let provider = task_folder_provider();
        let concurrent = ConcurrentRoom::new(room).with_copies(provider.clone());
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);
        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;
        assert_eq!(b.requests()[0].cwd, Some(provider.folder.clone()));
        assert!(editors_taken(&events.lock().unwrap()).is_empty(), "a task folder turn takes no editor slot");
        assert!(provider.finished.lock().unwrap().is_empty());
        assert_eq!(provider.copies_made.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn a_lone_agent_without_a_task_folder_works_in_the_shared_folder_as_today() {
    block_on(async {
        let a = full_writer("A");
        let room = Room::new(vec![a.clone()], RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
        let provider = task_folder_provider();
        let concurrent = ConcurrentRoom::new(room).with_copies(provider.clone());
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = move |event| sink_events.lock().unwrap().push(event);
        let batch = concurrent.begin_post("hello", None, &sink).await.unwrap();
        concurrent.run(batch, &sink).await;
        let req = &a.requests()[0];
        assert_eq!(req.cwd, None, "the shared folder");
        assert!(!req.system.contains("You are working on task branch") && !req.system.contains("your own copy"), "{}", req.system);
        assert_eq!(editors_taken(&events.lock().unwrap()), vec![ParticipantId::new("A")]);
        assert_eq!(provider.copies_made.load(Ordering::SeqCst), 0, "a lone agent gets no copy");
        assert!(provider.finished.lock().unwrap().is_empty());
    });
}

#[test]
fn only_agents_with_the_deck_cli_at_full_are_told_about_task_start_in_their_copy() {
    block_on(async {
        let agent = |id: &str, tool: apex_core::AgentTool, access: apex_core::Access| {
            let mut config = ScriptedParticipant::new(id, &[]).config().clone();
            config.backend = apex_core::Backend::Agent { tool, model: None };
            config.access = access;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let claude = agent("claude", apex_core::AgentTool::ClaudeCode, apex_core::Access::Full);
        let gemini = agent("gemini", apex_core::AgentTool::Gemini, apex_core::Access::Full);
        let codex = agent("codex", apex_core::AgentTool::Codex, apex_core::Access::Edits);
        // A scripted bot at Full has no shell, so it is never told.
        let scripted = {
            let mut config = ScriptedParticipant::new("scripted", &[]).config().clone();
            config.access = apex_core::Access::Full;
            Arc::new(ScriptedParticipant::from_config(config))
        };
        let room = Room::new(vec![claude.clone(), gemini.clone(), codex.clone(), scripted.clone()], RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
        let provider = task_folder_provider();
        let concurrent = ConcurrentRoom::new(room).with_copies(provider.clone());
        let batch = concurrent.begin_post("hello", None, &|_| {}).await.unwrap();
        concurrent.run(batch, &|_| {}).await;
        let told = apex_core::copy_turn_line(&provider.copy, true);
        let today = apex_core::copy_turn_line(&provider.copy, false);
        assert!(told.contains("task start <type>/<name>") && told.contains("your changes go with you"), "{told}");
        assert_eq!(today, format!("You are working in your own copy of the project at {}. Deck folds your file changes back into the main folder when your turn ends. Don't commit, push, switch branches, or build installers here.", provider.copy.display()));
        for full in [&claude, &gemini] {
            assert!(full.requests()[0].system.contains(&told), "{}", full.requests()[0].system);
        }
        for other in [&codex, &scripted] {
            let system = &other.requests()[0].system;
            assert!(system.contains(&today) && !system.contains("task start"), "{system}");
        }
    });
}

#[test]
fn signed_print_waits_without_debit_and_excludes_a_revoked_prompt() {
    use futures::{FutureExt, poll};
    use std::task::Poll;
    block_on(async {
        let writer = Arc::new(ScriptedParticipant::new("writer", &["done"]));
        let mut profile = writer.config().clone();
        profile.access = apex_core::Access::Edits;
        let gate = apex_core::CheckoutWriteGate::new();
        let room = ConcurrentRoom::new(Room::new(vec![writer.clone(), Arc::new(ScriptedParticipant::new("other", &[]))], RoomOptions::default()))
            .with_write_gate(gate.clone(), None);
        let folder = std::env::temp_dir().canonicalize().unwrap();
        let scope = apex_core::PrintScope::parse(&["edit:src/*.rs".into()]).unwrap().in_folder(folder.clone());
        let calls = AtomicUsize::new(0);
        let writes = Mutex::new(Vec::new());
        let save = |snapshot: &apex_core::RoomSnapshot| {
            writes.lock().unwrap().push(snapshot.transcript.last().map(|m| m.text.clone()));
            Ok(())
        };
        let denied = || { calls.fetch_add(1, Ordering::SeqCst); Err("print_exit:10:revoked".into()) };
        let held = gate.acquire("previous writer", Default::default()).await.unwrap();
        let mut attempt = Box::pin(room.begin_granted_print_post("forbidden prompt", profile.id.clone(), "revoked".into(), scope.clone(), &profile, &denied, &save, &|_| {}));
        assert!(matches!(poll!(&mut attempt), Poll::Pending));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(writes.lock().unwrap().is_empty());
        // A dropped client while waiting never persists or spends a use.
        {
            let mut cancelled = Box::pin(room.begin_granted_print_post("cancelled", profile.id.clone(), "cancel".into(), scope.clone(), &profile, &denied, &save, &|_| {}));
            assert!(matches!(poll!(&mut cancelled), Poll::Pending));
        }
        assert!(room.room().try_lock().is_some(), "a waiting print must not lock the room");
        drop(held);
        assert!(matches!(attempt.await, Err(ref e) if e == "print_exit:10:revoked"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(writer.requests().is_empty());
        assert!(writes.lock().unwrap().iter().all(|text| text.as_deref() != Some("forbidden prompt")));
        assert!(room.room().lock().await.transcript().is_empty());
        let success = || { calls.fetch_add(1, Ordering::SeqCst); Ok(()) };
        let batch = room.begin_granted_print_post("current prompt", profile.id.clone(), "run-1".into(), scope.clone(), &profile, &success, &save, &|_| {}).await.unwrap();
        room.run(batch, &|_| {}).await;
        room.finish_print_request("run-1");
        let req = writer.requests().pop().unwrap();
        assert_eq!(req.access, Some(apex_core::Access::Ask));
        assert_eq!(req.cwd.as_deref(), Some(folder.as_path()));
        assert_eq!(req.turns.len(), 1);
        assert_eq!(req.turns[0].content, "current prompt");
        assert!(!req.room_reply);
        let reused = room.begin_granted_print_post("duplicate", profile.id.clone(), "run-1".into(), scope, &profile, &success, &save, &|_| {}).now_or_never().unwrap();
        assert!(matches!(reused, Err(ref e) if e.contains("reused")));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let interactive = room.begin_post("new interactive request", Some(vec![profile.id.clone()]), &|_| {}).await.unwrap();
        room.run(interactive, &|_| {}).await;
        let req = writer.requests().pop().unwrap();
        assert!(!req.turns.iter().any(|turn| turn.content.contains("current prompt")));
        assert!(!req.unseen.iter().any(|m| m.from_print_run()));
        assert_eq!(room.room().lock().await.configs()[0].access, apex_core::Access::Read);
    });
}

#[test]
fn signed_print_with_a_lost_debit_reply_cannot_spend_again_after_restart() {
    block_on(async {
        let writer = Arc::new(ScriptedParticipant::new("writer", &[]));
        let mut profile = writer.config().clone();
        profile.access = apex_core::Access::Edits;
        let scope = apex_core::PrintScope::parse(&["edit:src/*.rs".into()]).unwrap()
            .in_folder(std::env::temp_dir().canonicalize().unwrap());
        let room = ConcurrentRoom::new(Room::new(vec![writer.clone()], RoomOptions::default()));
        let debits = AtomicUsize::new(0);
        let persisted = Mutex::new(None);
        let commit = |snapshot: &apex_core::RoomSnapshot| {
            *persisted.lock().unwrap() = Some(snapshot.clone());
            Ok(())
        };
        let lose_reply = || {
            debits.fetch_add(1, Ordering::SeqCst);
            Err("Broker acknowledgement lost".into())
        };
        let submit = async |runtime: &ConcurrentRoom| {
            let result = runtime.begin_granted_print_post(
                "unaccepted prompt", profile.id.clone(), "lost-reply".into(), scope.clone(),
                &profile, &lose_reply, &commit, &|_| {},
            ).await;
            assert!(runtime.room().lock().await.transcript().is_empty());
            result.err().unwrap()
        };
        let first = submit(&room).await;
        assert_eq!(first, "Broker acknowledgement lost");
        let retry = submit(&room).await;
        assert!(retry.contains("reused"));
        let snapshot = persisted.lock().unwrap().clone().unwrap();
        assert!(snapshot.transcript.is_empty());
        let restored = ConcurrentRoom::new(Room::restore(vec![writer.clone()], snapshot));
        let after_restart = submit(&restored).await;
        assert!(after_restart.contains("reused"));
        assert_eq!(debits.load(Ordering::SeqCst), 1);
        assert!(writer.requests().is_empty());
    });
}

#[test]
fn signed_print_with_a_failed_prompt_save_keeps_only_the_spent_reservation() {
    block_on(async {
        let writer = Arc::new(ScriptedParticipant::new("writer", &["unused"]));
        let mut profile = writer.config().clone();
        profile.access = apex_core::Access::Edits;
        let scope = apex_core::PrintScope::parse(&["edit:src/*.rs".into()]).unwrap()
            .in_folder(std::env::temp_dir().canonicalize().unwrap());
        let room = ConcurrentRoom::new(Room::new(vec![writer.clone()], RoomOptions::default()));
        let debits = AtomicUsize::new(0);
        let consume = || { debits.fetch_add(1, Ordering::SeqCst); Ok(()) };
        let persisted = Mutex::new(None);
        let commit = |snapshot: &apex_core::RoomSnapshot| {
            if !snapshot.transcript.is_empty() { return Err("Cannot save prompt".into()); }
            *persisted.lock().unwrap() = Some(snapshot.clone());
            Ok(())
        };
        let submit = async |runtime: &ConcurrentRoom| {
            runtime.begin_granted_print_post(
                "never dispatched", profile.id.clone(), "failed-save".into(), scope.clone(),
                &profile, &consume, &commit, &|_| panic!("unsaved prompt was emitted"),
            ).await.err().unwrap()
        };
        assert_eq!(submit(&room).await, "Cannot save prompt");
        let saved = persisted.lock().unwrap().clone().unwrap();
        let live = room.room().lock().await.snapshot();
        assert!(live.transcript.is_empty());
        assert_eq!(live.next_origin_seq, saved.next_origin_seq);
        assert_eq!(live.client_messages, saved.client_messages);
        let record = &saved.client_messages["apex-print:failed-save"];
        assert_eq!(record.human_seq, None);
        assert_eq!(record.state, apex_core::ClientMessageState::Interrupted);
        assert!(submit(&room).await.contains("reused"));
        let restored = ConcurrentRoom::new(Room::restore(vec![writer.clone()], saved));
        assert!(submit(&restored).await.contains("reused"));
        assert_eq!(debits.load(Ordering::SeqCst), 1);
        assert!(writer.requests().is_empty());
    });
}

#[test]
fn an_agent_added_mid_turn_can_be_reached_by_a_bot_hop() {
    block_on(async {
        let first = Arc::new(ScriptedParticipant::new("first", &["@second continue"]));
        let second = Arc::new(ScriptedParticipant::new("second", &["done"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![first.clone()], RoomOptions::default()));
        let batch = runtime.begin_post("@first go", None, &|_| {}).await.unwrap();
        assert!(runtime.room().lock().await.add_participant(second.clone()));
        runtime.run(batch, &|_| {}).await;
        assert_eq!(second.requests().len(), 1, "the agent that joined mid-turn answers the hop");
    });
}

#[test]
fn a_room_wide_stop_keeps_an_agent_added_mid_turn_from_a_later_hop() {
    block_on(async {
        let first = Arc::new(ScriptedParticipant::new("first", &["@second continue"]));
        let second = Arc::new(ScriptedParticipant::new("second", &["done"]));
        let runtime = ConcurrentRoom::new(Room::new(vec![first.clone()], RoomOptions::default()));
        let batch = runtime.begin_post("@first go", None, &|_| {}).await.unwrap();
        assert!(runtime.room().lock().await.add_participant(second.clone()));
        // Stop everything once first's reply is in, before its hop is scheduled.
        runtime.run(batch, &|event| {
            if matches!(&event, RoomEvent::MessageAdded { message } if matches!(&message.speaker, Speaker::Bot(id) if id.as_str() == "first")) {
                runtime.stop(None);
            }
        }).await;
        assert!(second.requests().is_empty(), "Stop covers agents that joined after the chain began");
    });
}
