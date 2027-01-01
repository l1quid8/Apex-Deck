use apex_core::testing::ScriptedParticipant;
use apex_core::{
    Access, AgentTool, Backend, CheckoutWriteGate, ConcurrentRoom, CopyProvider, DeltaSink, Participant,
    ParticipantConfig, ParticipantError, ParticipantId, Reply, Room, RoomOptions, RoomSnapshot, Speaker,
    TurnBatch, TurnPolicy, TurnRequest,
};
use async_trait::async_trait;
use futures::{
    channel::oneshot,
    executor::LocalPool,
    future::{select, BoxFuture, Either},
    task::LocalSpawnExt,
    FutureExt,
};
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::Duration,
};

struct HeldAgent {
    config: ParticipantConfig,
    started: Mutex<Option<oneshot::Sender<TurnRequest>>>,
    request: Mutex<oneshot::Receiver<TurnRequest>>,
    reply: Mutex<Option<oneshot::Receiver<String>>>,
}

impl HeldAgent {
    fn new(id: &str) -> (Arc<Self>, oneshot::Sender<String>) {
        let mut config = ScriptedParticipant::new(id, &[]).config().clone();
        config.access = Access::Full;
        config.backend = Backend::Agent { tool: AgentTool::Codex, model: None };
        Self::with_config(config)
    }

    fn with_config(config: ParticipantConfig) -> (Arc<Self>, oneshot::Sender<String>) {
        let (release, reply) = oneshot::channel();
        let (started, request) = oneshot::channel();
        (
            Arc::new(Self {
                config,
                started: Mutex::new(Some(started)),
                request: Mutex::new(request),
                reply: Mutex::new(Some(reply)),
            }),
            release,
        )
    }

    fn started_request(&self, pool: &mut LocalPool) -> TurnRequest {
        let deadline = futures_timer::Delay::new(Duration::from_secs(2));
        match pool.run_until(select(&mut *self.request.lock().unwrap(), deadline)) {
            Either::Left((request, _)) => request.unwrap(),
            Either::Right(_) => panic!("{} has not entered its provider call", self.config.id),
        }
    }
}

#[async_trait]
impl Participant for HeldAgent {
    fn config(&self) -> &ParticipantConfig {
        &self.config
    }

    async fn respond(&self, request: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        let started = self.started.lock().unwrap().take().expect("participant ran more than once");
        assert!(started.send(request).is_ok());
        let reply = self.reply.lock().unwrap().take().unwrap();
        Ok(Reply::text(reply.await.unwrap()))
    }
}

#[derive(Default)]
struct SeparateCopies {
    unavailable: &'static [&'static str],
}

impl SeparateCopies {
    fn path(id: &ParticipantId) -> PathBuf {
        std::env::temp_dir().join("delegation-test-copies").join(id.as_str())
    }
}

impl CopyProvider for SeparateCopies {
    fn copy_for<'a>(&'a self, id: &'a ParticipantId) -> BoxFuture<'a, Result<PathBuf, String>> {
        Box::pin(async move {
            if self.unavailable.contains(&id.as_str()) {
                Err("Copy unavailable".into())
            } else {
                Ok(Self::path(id))
            }
        })
    }

    fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _: Arc<AtomicBool>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

fn room(roster: Vec<Arc<dyn Participant>>, policy: TurnPolicy, gate: &CheckoutWriteGate) -> ConcurrentRoom {
    ConcurrentRoom::new(Room::new(roster, RoomOptions { policy, max_bot_hops: Some(1), ..Default::default() }))
        .with_write_gate(gate.clone(), None)
        .with_copies(Arc::new(SeparateCopies::default()))
}

// Stop at pending I/O instead of waiting for a turn that may be deadlocked.
fn start(pool: &mut LocalPool, runtime: &ConcurrentRoom, batch: TurnBatch) {
    let runtime = runtime.clone();
    pool.spawner().spawn_local(async move { runtime.run(batch, &|_| {}).await }).unwrap();
    pool.run_until_stalled();
}

fn start_lead(pool: &mut LocalPool, runtime: &ConcurrentRoom) {
    let batch = runtime.begin_post("@lead split the work", None, &|_| {}).now_or_never().unwrap().unwrap();
    start(pool, runtime, batch);
}

fn delegate(
    runtime: &ConcurrentRoom,
    lead: &HeldAgent,
    turn: &str,
    target: &str,
    assignment: &str,
    commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
) -> Result<Option<TurnBatch>, String> {
    runtime
        .begin_delegation(&lead.config.id, turn, target, assignment, commit, &|_| {})
        .now_or_never()
        .expect("admission waited for an active provider call")
}

fn check_assignment(pool: &mut LocalPool, worker: &HeldAgent, assigned: &str, sibling: &str) {
    let request = worker.started_request(pool);
    let full: Vec<_> = request.turns.iter().map(|turn| turn.content.as_str()).collect();
    let resumed: Vec<_> = request.unseen.iter().map(|message| message.text.as_str()).collect();
    for view in [full, resumed] {
        assert!(view.iter().any(|text| text.contains(assigned)), "missing assignment in {view:?}");
        assert!(view.iter().all(|text| !text.contains(sibling)), "sibling assignment in {view:?}");
    }
    assert_eq!(request.access, Some(Access::Full));
    assert_eq!(request.cwd, Some(SeparateCopies::path(&worker.config.id)));
    assert!(request.delegation_turn.is_none(), "a worker cannot start another delegation wave");
}

#[test]
fn distinct_assignments_start_both_workers_before_the_orchestrator_returns() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (builder, release_builder) = HeldAgent::new("builder");
    let (reviewer, release_reviewer) = HeldAgent::new("reviewer");
    let gate = CheckoutWriteGate::new();
    let runtime = room(vec![lead.clone(), builder.clone(), reviewer.clone()], TurnPolicy::Mention, &gate);
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let request = lead.started_request(&mut pool);
    assert_eq!(request.cwd, Some(SeparateCopies::path(&lead.config.id)));
    let turn = request.delegation_turn.unwrap();
    let build = "Compile the parser fixture";
    let review = "Review the color settings";
    let notes = Mutex::new(Vec::new());
    let save = |snapshot: &RoomSnapshot| {
        notes.lock().unwrap().push(snapshot.transcript.last().unwrap().clone());
        Ok(())
    };
    let first = delegate(&runtime, &lead, &turn, "@builder", build, &save).unwrap().unwrap();
    let second = delegate(&runtime, &lead, &turn, "@reviewer", review, &save).unwrap().unwrap();
    assert!(delegate(&runtime, &lead, &turn, "@builder", build, &save).unwrap().is_none());
    {
        let notes = notes.lock().unwrap();
        assert_eq!(notes.len(), 2);
        for (note, target, assignment) in [(&notes[0], "@builder", build), (&notes[1], "@reviewer", review)] {
            assert_eq!(note.speaker, Speaker::Bot(ParticipantId::new("deck")));
            assert!(
                note.text.contains("lead") && note.text.contains(target) && note.text.contains(assignment)
            );
        }
    }
    start(&mut pool, &runtime, first);
    start(&mut pool, &runtime, second);
    check_assignment(&mut pool, &builder, build, review);
    check_assignment(&mut pool, &reviewer, review, build);
    assert!(runtime.participant_slot_busy(&lead.config.id));

    let mut outside = Box::pin(gate.acquire("another room", Default::default()));
    assert!(outside.as_mut().now_or_never().is_none());
    // Echoes in the final reply must not launch either assignment again.
    release_lead.send("I assigned the work to @builder and @reviewer.".into()).unwrap();
    pool.run_until_stalled();
    assert!(delegate(&runtime, &lead, &turn, "@builder", build, &save).is_err());
    assert!(outside.as_mut().now_or_never().is_none(), "workers still own the checkout");
    release_builder.send("The parser fixture compiled, @reviewer.".into()).unwrap();
    pool.run_until_stalled();
    assert!(outside.as_mut().now_or_never().is_none(), "the reviewer still owns the checkout");
    release_reviewer.send("The color settings passed review.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
    assert_eq!(outside.now_or_never().unwrap().unwrap().owner(), "another room");
}

#[test]
fn a_receipted_post_keeps_its_workers_replies_and_finishes_with_the_last_worker() {
    check_receipted_post(Ok(()));
}

#[test]
fn a_failed_delegated_checkpoint_reaches_the_original_post() {
    check_receipted_post(Err("reviewer checkpoint failed".into()));
}

fn check_receipted_post(reviewer_checkpoint: Result<(), String>) {
    const RECEIPT: &str = "mobile-work-1";
    let (lead, release_lead) = HeldAgent::new("lead");
    let (builder, release_builder) = HeldAgent::new("builder");
    let (reviewer, release_reviewer) = HeldAgent::new("reviewer");
    let other = Arc::new(ScriptedParticipant::new("other", &[]));
    let runtime =
        room(vec![lead.clone(), builder, reviewer, other], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    let (root, record) = pool
        .run_until(runtime.begin_client_post(
            "@lead split the work",
            None,
            RECEIPT.into(),
            false,
            None,
            &|_| Ok(()),
            &|_| {},
        ))
        .unwrap();
    assert_eq!(record.state, apex_core::ClientMessageState::Running);
    let unrelated = pool.run_until(runtime.begin_turn(vec![ParticipantId::new("other")], Some(0))).unwrap();
    let (finish, mut finished) = oneshot::channel();
    let room = runtime.clone();
    pool.spawner()
        .spawn_local(async move {
            let outcome = room.run_with_delegations(root.unwrap(), &|_| {}).await;
            finish.send(outcome).unwrap();
        })
        .unwrap();
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let mut start_child = |target, assignment| {
        let mut child = delegate(&runtime, &lead, &turn, target, assignment, &|_| Ok(())).unwrap().unwrap();
        assert_eq!(child.client_message_id(), None, "only the root batch may finalize the receipt");
        let checkpoint = child.take_delegation_completion().unwrap();
        start(&mut pool, &runtime, child);
        checkpoint
    };
    let builder_saved = start_child("@builder", "Compile the parser");
    let reviewer_saved = start_child("@reviewer", "Review the settings");
    release_lead.send("Work assigned.".into()).unwrap();
    pool.run_until_stalled();
    assert!(finished.try_recv().unwrap().is_none(), "both workers are still running");
    release_builder.send("Parser compiled.".into()).unwrap();
    pool.run_until_stalled();
    builder_saved.send(Ok(())).unwrap();
    pool.run_until_stalled();
    assert!(finished.try_recv().unwrap().is_none(), "the reviewer is still running");
    release_reviewer.send("Settings reviewed.".into()).unwrap();
    pool.run_until_stalled();
    assert!(finished.try_recv().unwrap().is_none(), "the reviewer's checkpoint is still pending");
    reviewer_saved.send(reviewer_checkpoint.clone()).unwrap();
    pool.run_until_stalled();
    let result = finished.try_recv().unwrap().expect("an unrelated turn cannot hold the receipt");
    assert_eq!(result, reviewer_checkpoint);
    drop(unrelated);

    let snapshot = runtime.room().try_lock().unwrap().snapshot();
    let record = &snapshot.client_messages[RECEIPT];
    for (speaker, text) in
        [("lead", "Work assigned."), ("builder", "Parser compiled."), ("reviewer", "Settings reviewed.")]
    {
        let reply = snapshot
            .transcript
            .iter()
            .find(|m| m.speaker == Speaker::Bot(ParticipantId::new(speaker)) && m.text == text)
            .unwrap();
        assert_eq!(reply.reply_to_client_message_id.as_deref(), Some(RECEIPT));
        assert!(record.reply_seqs.contains(&reply.seq), "{speaker}'s reply is missing from the receipt");
    }
}

#[test]
fn rejected_delegations_do_not_persist_or_reserve_a_recipient() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, release_worker) = HeldAgent::new("worker");
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::Everyone, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let never_save = |_: &RoomSnapshot| panic!("invalid assignment must fail before commit");
    for (sender, nonce, target) in [
        (&*worker, turn.as_str(), "@lead"),
        (&*lead, "an expired turn", "@worker"),
        (&*lead, turn.as_str(), "@lead"),
        (&*lead, turn.as_str(), "@missing"),
    ] {
        assert!(delegate(&runtime, sender, nonce, target, "Check the logs", &never_save).is_err());
    }
    let failed =
        delegate(&runtime, &lead, &turn, "@worker", "Check the logs", &|_| Err("save failed".into()));
    assert!(matches!(failed, Err(message) if message.contains("save failed")));
    assert_eq!(runtime.room().try_lock().unwrap().transcript().len(), 1);
    assert!(!runtime.participant_slot_busy(&worker.config.id));
    let batch = delegate(&runtime, &lead, &turn, "@worker", "Check the logs", &|_| Ok(())).unwrap().unwrap();
    start(&mut pool, &runtime, batch);
    assert!(delegate(&runtime, &lead, &turn, "@worker", "Overwrite the logs", &never_save).is_err());
    runtime.stop(Some(&lead.config.id));
    assert!(delegate(&runtime, &lead, &turn, "@worker", "Check the logs", &never_save).is_err());
    release_worker.send("The logs are clean.".into()).unwrap();
    release_lead.send("Done.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
}

/// A Read worker keeps its parent's checkout reservation. If its Access is
/// raised before it starts, it writes under that reservation rather than
/// queueing for a gate its own parent holds.
#[test]
fn a_read_worker_keeps_its_parents_checkout_reservation() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let mut reader_config = ScriptedParticipant::new("reader", &[]).config().clone();
    reader_config.access = Access::Read;
    reader_config.backend = Backend::Agent { tool: AgentTool::Codex, model: None };
    let (reader, release_reader) = HeldAgent::with_config(reader_config);
    let gate = CheckoutWriteGate::new();
    let runtime = room(vec![lead.clone(), reader.clone()], TurnPolicy::Mention, &gate);
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let batch = delegate(&runtime, &lead, &turn, "@reader", "Read the parser", &|_| Ok(())).unwrap().unwrap();
    start(&mut pool, &runtime, batch);
    let request = reader.started_request(&mut pool);
    assert_eq!(request.access, Some(Access::Read));
    let mut outside = Box::pin(gate.acquire("another room", Default::default()));
    release_lead.send("The reader has its assignment.".into()).unwrap();
    pool.run_until_stalled();
    assert!(outside.as_mut().now_or_never().is_none(), "the reader still holds its parent's reservation");
    release_reader.send("The parser reads fine.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
    assert_eq!(outside.now_or_never().unwrap().unwrap().owner(), "another room");
}

#[test]
fn delegated_writers_without_copies_take_turns_in_the_shared_checkout() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, release_worker) = HeldAgent::new("worker");
    let (peer, release_peer) = HeldAgent::new("peer");
    let gate = CheckoutWriteGate::new();
    let runtime = room(vec![lead.clone(), worker.clone(), peer.clone()], TurnPolicy::Mention, &gate)
        .with_copies(Arc::new(SeparateCopies { unavailable: &["worker", "peer"] }));
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let batch =
        delegate(&runtime, &lead, &turn, "@worker", "Inspect the parser", &|_| Ok(())).unwrap().unwrap();
    let peer_batch =
        delegate(&runtime, &lead, &turn, "@peer", "Inspect the tests", &|_| Ok(())).unwrap().unwrap();
    start(&mut pool, &runtime, batch);
    assert!(worker.started.lock().unwrap().is_some(), "the shared checkout is still reserved");
    release_lead.send("The assignment is ready.".into()).unwrap();
    pool.run_until_stalled();
    let request = worker.started_request(&mut pool);
    assert_eq!(request.access, Some(Access::Full));
    assert_eq!(request.cwd, None, "the provider uses the room's shared folder");
    assert_eq!(runtime.editor_handle().lock().unwrap().as_ref(), Some(&worker.config.id));
    assert!(gate.owner().is_some());
    start(&mut pool, &runtime, peer_batch);
    assert!(peer.started.lock().unwrap().is_some(), "the first worker still owns the shared folder");
    release_worker.send("The parser passed.".into()).unwrap();
    let peer_request = peer.started_request(&mut pool);
    assert_eq!(peer_request.access, Some(Access::Full));
    assert_eq!(runtime.editor_handle().lock().unwrap().as_ref(), Some(&peer.config.id));
    release_peer.send("The tests passed.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
    assert_eq!(gate.owner(), None);
}

#[test]
fn round_robin_preserves_its_sequential_turns() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, release_worker) = HeldAgent::new("worker");
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::RoundRobin, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    assert!(lead.started_request(&mut pool).delegation_turn.is_none());
    let rejected = delegate(&runtime, &lead, "unissued turn", "@worker", "Start early", &|_| {
        panic!("RoundRobin cannot commit a mid-turn assignment")
    });
    assert!(rejected.is_err());
    assert!(!runtime.participant_slot_busy(&worker.config.id));
    release_lead.send("@worker check the result".into()).unwrap();
    pool.run_until_stalled();
    let request = worker.started_request(&mut pool);
    assert!(request.turns.iter().any(|turn| turn.content.contains("check the result")));
    release_worker.send("The result passed.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
}

type Copies = Mutex<Vec<(Arc<HeldAgent>, oneshot::Sender<String>)>>;

fn delegate_copying(
    runtime: &ConcurrentRoom,
    lead: &HeldAgent,
    turn: &str,
    target: &str,
    assignment: &str,
    made: &Copies,
    save: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
) -> Result<Option<TurnBatch>, String> {
    let make = |config: ParticipantConfig| -> Result<Arc<dyn Participant>, String> {
        let (agent, release) = HeldAgent::with_config(config);
        made.lock().unwrap().push((agent.clone(), release));
        Ok(agent)
    };
    runtime
        .begin_delegation_with_copies(&lead.config.id, turn, target, assignment, save, &|_| {}, Some((&make, apex_core::agent_copies::DEFAULT_COPIES_PER_AGENT)))
        .now_or_never()
        .expect("admission waited for an active provider call")
}

#[test]
fn delegation_resolves_uncreated_numbered_copies_and_preserves_guards() {
    let (lead, _release_lead) = HeldAgent::new("lead");
    let (worker, _release_worker) = HeldAgent::new("worker");
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let made = Copies::default();
    let ok = |_: &RoomSnapshot| Ok(());
    let assign = |target, job| delegate_copying(&runtime, &lead, &turn, target, job, &made, &ok);

    assert!(matches!(assign("@worker-4", "too early"), Err(error) if error.contains("next copy of worker is @worker-2")));
    assert!(matches!(
        delegate(&runtime, &lead, &turn, "@worker-2", "disabled", &ok),
        Err(error) if error == "Agent copies are off on this machine. Turn them on in Settings."
    ));
    assert!(matches!(assign("@lead-2", "self"), Err(error) if error.contains("Choose a different participant")));

    let idle_copy = assign("@worker-2", "first copy").unwrap().unwrap();
    assert!(!runtime.participant_slot_busy(&worker.config.id));
    let original = assign("@worker", "original").unwrap().unwrap();
    assert!(runtime.participant_slot_busy(&worker.config.id));
    assert!(assign("@worker-3", "original").unwrap().is_none());
    assert!(assign("@worker-2", "original").unwrap().is_none());
    assert_eq!(made.lock().unwrap().len(), 1);
    let busy_copy = assign("@worker-3", "second copy").unwrap().unwrap();
    assert!(assign("@worker-2", "second copy").unwrap().is_none());
    assert!(matches!(
        assign("@worker-2", "another job for existing copy"),
        Err(error) if error == "This participant already has a different assignment from this turn."
    ));
    assert!(assign("@worker-2-2", "nested copy").is_err());

    runtime.room().try_lock().unwrap().update_participant_holds(|holds| {
        holds.pause(worker.config.id.clone(), "pause".into());
        Ok(())
    }, &ok).unwrap();
    assert!(matches!(assign("@worker-4", "paused"), Err(error) if error == "This participant is paused."));
    let copies = made.lock().unwrap();
    assert_eq!(copies.len(), 2);
    assert_eq!(copies[0].0.config.display_name, "worker 2");
    assert_eq!(copies[1].0.config.display_name, "worker 3");
    assert_eq!(idle_copy.recipients(), vec![copies[0].0.config.id.clone()]);
    assert_eq!(busy_copy.recipients(), vec![copies[1].0.config.id.clone()]);
    assert_eq!(original.recipients(), vec![worker.config.id.clone()]);
}

#[test]
fn three_jobs_for_one_agent_run_at_once_on_copies() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, release_worker) = HeldAgent::new("worker");
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let made = Copies::default();
    let notes = Mutex::new(Vec::new());
    let save = |snapshot: &RoomSnapshot| {
        notes.lock().unwrap().push(snapshot.transcript.last().unwrap().text.clone());
        Ok(())
    };
    let jobs = ["Build phase one", "Build phase two", "Build phase three"];
    let batches: Vec<_> = jobs
        .iter()
        .map(|job| delegate_copying(&runtime, &lead, &turn, "@worker", job, &made, &save).unwrap().unwrap())
        .collect();
    // The same job again, to the original or a copy, is a no-op.
    assert!(delegate_copying(&runtime, &lead, &turn, "@worker", jobs[1], &made, &save).unwrap().is_none());
    assert!(delegate_copying(&runtime, &lead, &turn, "@worker-2", jobs[1], &made, &save).unwrap().is_none());
    assert_eq!(made.lock().unwrap().len(), 2);
    {
        let notes = notes.lock().unwrap();
        assert_eq!(notes.len(), 3);
        assert!(notes[0].starts_with("lead assigned @worker:"), "{}", notes[0]);
        assert!(notes[1].starts_with("lead assigned @worker-2 (a copy of worker):"), "{}", notes[1]);
        assert!(notes[2].starts_with("lead assigned @worker-3 (a copy of worker):"), "{}", notes[2]);
    }
    {
        let shared = runtime.room();
        let room = shared.try_lock().unwrap();
        for (copy, _) in made.lock().unwrap().iter() {
            assert_eq!(room.copy_of(&copy.config.id), Some(&worker.config.id));
            assert_eq!(copy.config.access, Access::Full);
        }
        let saved = room.snapshot();
        assert_eq!(saved.agent_copies.len(), 2);
    }
    for batch in batches {
        start(&mut pool, &runtime, batch);
    }
    release_lead.send("Assigned.".into()).unwrap();
    pool.run_until_stalled();
    // All three are in their provider calls at once, each in its own folder.
    check_assignment(&mut pool, &worker, jobs[0], jobs[1]);
    let copies: Vec<_> = std::mem::take(&mut *made.lock().unwrap());
    check_assignment(&mut pool, &copies[0].0, jobs[1], jobs[2]);
    check_assignment(&mut pool, &copies[1].0, jobs[2], jobs[0]);

    // Stop on one copy leaves the original and the other copy running.
    runtime.stop(Some(&copies[0].0.config.id));
    let mut copies = copies.into_iter();
    let (stopped, first_release) = copies.next().unwrap();
    let _ = first_release.send("Stopped work.".into());
    pool.run_until_stalled();
    assert!(!runtime.participant_slot_busy(&stopped.config.id));
    assert!(runtime.participant_slot_busy(&worker.config.id));
    let (other, second_release) = copies.next().unwrap();
    assert!(runtime.participant_slot_busy(&other.config.id));
    release_worker.send("Phase one done.".into()).unwrap();
    second_release.send("Phase three done.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
}

#[test]
fn copies_are_capped_cannot_delegate_and_vanish_when_saving_fails() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, _release_worker) = HeldAgent::new("worker");
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    let made = Copies::default();
    let ok = |_: &RoomSnapshot| Ok(());
    let first = delegate_copying(&runtime, &lead, &turn, "@worker", "job 0", &made, &ok).unwrap().unwrap();
    // A failed save leaves no copy behind.
    let failed = delegate_copying(&runtime, &lead, &turn, "@worker", "job x", &made, &|_| Err("save failed".into()));
    assert!(matches!(failed, Err(message) if message.contains("save failed")));
    assert!(runtime.room().try_lock().unwrap().agent_copies().is_empty());
    let mut batches = vec![first];
    for n in 1..=4 {
        batches.push(delegate_copying(&runtime, &lead, &turn, "@worker", &format!("job {n}"), &made, &ok).unwrap().unwrap());
    }
    let Err(over) = delegate_copying(&runtime, &lead, &turn, "@worker", "job 5", &made, &ok) else { panic!("over the cap") };
    assert!(over.contains("already has 4 copies"), "{over}");
    // Without a copy maker, the old refusal stands.
    assert!(delegate(&runtime, &lead, &turn, "@worker", "job 6", &ok).is_err());
    // A copy is a leaf: it can't use anyone's turn to assign work.
    let copy = made.lock().unwrap()[0].0.config.clone();
    let as_copy = runtime
        .begin_delegation(&copy.id, &turn, "@lead", "Do it", &ok, &|_| {})
        .now_or_never()
        .unwrap();
    assert!(as_copy.is_err());
    drop(batches);
    release_lead.send("Done.".into()).unwrap();
    runtime.stop(None);
    pool.run_until_stalled();
}

#[test]
fn a_single_agent_turn_can_hand_deck_a_command_until_the_turn_ends() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let runtime = room(vec![lead.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let request = lead.started_request(&mut pool);
    assert!(request.delegation_turn.is_none(), "one agent has nobody to delegate to");
    let turn = request.command_turn.expect("a Full coding agent gets a command token");
    let admit = |token: &str| runtime.admit_command_turn(&lead.config.id, token).now_or_never().unwrap();
    assert_eq!(admit(&turn), Ok(()));
    assert!(admit("not-the-token").is_err());
    assert!(runtime.admit_command_turn(&ParticipantId::new("someone"), &turn).now_or_never().unwrap().is_err());
    release_lead.send("Started the build.".into()).unwrap();
    pool.run_until_stalled();
    assert!(admit(&turn).is_err(), "the token expires with the turn");
}

#[test]
fn a_scoped_post_cannot_detach_work_or_confirm_a_failed_cleanup() {
    use apex_core::concurrent::PostOutcome;

    struct Stuck(Arc<HeldAgent>);
    #[async_trait]
    impl Participant for Stuck {
        fn config(&self) -> &ParticipantConfig { self.0.config() }
        async fn respond(&self, request: TurnRequest, sink: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
            self.0.respond(request, sink).await
        }
        async fn cancel_active_turn(&self) -> Result<bool, String> {
            Err("Still running".into())
        }
    }
    let (lead, _release) = HeldAgent::new("lead");
    let (other, _other_release) = HeldAgent::new("other");
    let runtime = room(vec![Arc::new(Stuck(lead.clone())), other], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    let mut batch = runtime.begin_post("@lead check", None, &|_| {}).now_or_never().unwrap().unwrap();
    let stops = batch.bind_post_stops(std::slice::from_ref(&lead.config)).unwrap();
    start(&mut pool, &runtime, batch);
    let request = lead.started_request(&mut pool);
    assert!(request.command_turn.is_none());
    assert!(request.delegation_turn.is_none());
    runtime.stop(Some(&lead.config.id));
    pool.run_until(async {
        for _ in 0..80 {
            if stops[0].outcome().is_some() { break; }
            futures_timer::Delay::new(Duration::from_millis(25)).await;
        }
    });
    assert_eq!(stops[0].outcome(), Some(PostOutcome::CleanupIncomplete));
}

#[test]
fn stop_revokes_the_command_token() {
    let (lead, _release_lead) = HeldAgent::new("lead");
    let runtime = room(vec![lead.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    let turn = lead.started_request(&mut pool).command_turn.unwrap();
    runtime.stop(Some(&lead.config.id));
    assert!(runtime.admit_command_turn(&lead.config.id, &turn).now_or_never().unwrap().is_err());
}

#[test]
fn agents_below_full_access_get_no_command_token() {
    let (scripted, _) = HeldAgent::new("lead");
    let mut config = scripted.config.clone();
    config.access = Access::Edits;
    let (started, request) = oneshot::channel();
    let (_release, reply) = oneshot::channel();
    let agent = Arc::new(HeldAgent { config, started: Mutex::new(Some(started)), request: Mutex::new(request), reply: Mutex::new(Some(reply)) });
    let runtime = room(vec![agent.clone()], TurnPolicy::Mention, &CheckoutWriteGate::new());
    let mut pool = LocalPool::new();
    start_lead(&mut pool, &runtime);
    assert!(agent.started_request(&mut pool).command_turn.is_none());
}

#[test]
fn goal_runner_turn_can_delegate_while_plain_runner_turn_cannot() {
    let (lead, release_lead) = HeldAgent::new("lead");
    let (worker, release_worker) = HeldAgent::new("worker");
    let gate = CheckoutWriteGate::new();
    let runtime = room(vec![lead.clone(), worker.clone()], TurnPolicy::Mention, &gate);
    let mut pool = LocalPool::new();

    // A plain runner turn (loop, checker, review) never gets a delegation token.
    let plain = runtime
        .begin_turn(vec![lead.config.id.clone()], Some(0))
        .now_or_never()
        .unwrap()
        .unwrap()
        .with_runner_context("Loop run".into(), false);
    start(&mut pool, &runtime, plain);
    let first_req = lead.started_request(&mut pool);
    assert!(
        first_req.delegation_turn.is_none(),
        "plain runner context must not grant delegation"
    );
    release_lead.send("Loop done.".into()).unwrap();
    pool.run_until_stalled();

    // A goal runner turn with `.with_runner_delegation()` gets a token and can delegate.
    let (lead2, release_lead2) = HeldAgent::new("lead");
    let (worker2, release_worker2) = HeldAgent::new("worker");
    let (bystander, release_bystander) = HeldAgent::new("bystander");
    let runtime2 = ConcurrentRoom::new(Room::new(
        vec![lead2.clone(), worker2.clone(), bystander.clone()],
        RoomOptions {
            policy: TurnPolicy::Mention,
            max_bot_hops: Some(1),
            ..Default::default()
        },
    ))
    .with_copies(Arc::new(SeparateCopies::default()));
    let goal_batch = runtime2
        .begin_turn(vec![lead2.config.id.clone()], Some(0))
        .now_or_never()
        .unwrap()
        .unwrap()
        .with_runner_context("Goal objective".into(), false)
        .with_runner_delegation();
    let assigned = goal_batch.assigned_workers_handle();
    start(&mut pool, &runtime2, goal_batch);
    let goal_req = lead2.started_request(&mut pool);
    let turn = goal_req
        .delegation_turn
        .expect("goal runner with runner_delegation must receive a delegation token");

    let ok = |_: &RoomSnapshot| Ok(());
    let child = delegate(&runtime2, &lead2, &turn, "@worker", "Inspect edge cases", &ok)
        .unwrap()
        .unwrap();
    start(&mut pool, &runtime2, child);
    let _worker_req = worker2.started_request(&mut pool);

    // Start an unrelated bystander turn concurrently.
    let other_batch = runtime2
        .begin_turn(vec![bystander.config.id.clone()], Some(0))
        .now_or_never()
        .unwrap()
        .unwrap();
    start(&mut pool, &runtime2, other_batch);
    let _bystander_req = bystander.started_request(&mut pool);

    // Stopping assigned children stops only the goal's delegated worker, not the bystander.
    runtime2.stop_assigned(&assigned);
    let _ = release_worker2.send("stopped".into());
    release_lead2.send("Goal paused.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime2.participant_slot_busy(&worker2.config.id));
    assert!(
        runtime2.participant_slot_busy(&bystander.config.id),
        "stop_assigned must leave unrelated agents untouched"
    );
    release_bystander.send("Bystander finished.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime2.busy());
    drop(release_worker);
}

#[test]
fn batch_cancel_cancels_queued_helper_without_interrupting_active_user_turn() {
    let (helper, release_user_turn) = HeldAgent::new("helper");
    let runtime = ConcurrentRoom::new(Room::new(vec![helper.clone()], RoomOptions::default()));
    let mut pool = LocalPool::new();

    // User starts a turn on `helper`.
    let user_events: Arc<Mutex<Vec<apex_core::RoomEvent>>> = Arc::default();
    let user_events_cb = user_events.clone();
    let user_batch = runtime
        .begin_post("@helper work on user task", None, &|_| {})
        .now_or_never()
        .unwrap()
        .unwrap();
    let rt_user = runtime.clone();
    pool.spawner()
        .spawn_local(async move {
            rt_user
                .run(user_batch, &|e| user_events_cb.lock().unwrap().push(e))
                .await;
        })
        .unwrap();
    pool.run_until_stalled();
    let _user_req = helper.started_request(&mut pool);
    assert!(runtime.participant_slot_busy(&helper.config.id));

    // A goal queues a helper batch behind the user turn.
    let helper_batch = runtime
        .begin_turn(vec![helper.config.id.clone()], Some(0))
        .now_or_never()
        .unwrap()
        .unwrap();
    let cancel = helper_batch.cancel_handle();
    let helper_events: Arc<Mutex<Vec<apex_core::RoomEvent>>> = Arc::default();
    let helper_events_cb = helper_events.clone();
    let done = Arc::new(AtomicBool::new(false));
    let done_flag = done.clone();
    let rt = runtime.clone();
    pool.spawner()
        .spawn_local(async move {
            rt.run(helper_batch, &|e| helper_events_cb.lock().unwrap().push(e))
                .await;
            done_flag.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .unwrap();
    pool.run_until_stalled();
    assert!(!done.load(std::sync::atomic::Ordering::SeqCst));

    // Cancelling the helper batch drops it promptly without touching the active user turn
    // and without emitting a false ParticipantIdle or Idle event while the user turn runs.
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..5 {
        pool.run_until(futures_timer::Delay::new(Duration::from_millis(30)));
        if done.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
    }
    assert!(
        done.load(std::sync::atomic::Ordering::SeqCst),
        "cancelled queued helper batch should exit without waiting for predecessor"
    );
    assert!(
        runtime.participant_slot_busy(&helper.config.id),
        "user turn must still be running uninterrupted"
    );
    let emitted = helper_events.lock().unwrap().clone();
    assert!(
        !emitted.iter().any(|e| matches!(
            e,
            apex_core::RoomEvent::ParticipantIdle { .. } | apex_core::RoomEvent::Idle
        )),
        "cancelling a queued helper must not emit ParticipantIdle or Idle while predecessor runs: {emitted:?}"
    );

    release_user_turn.send("User task finished.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
    assert!(
        user_events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, apex_core::RoomEvent::ParticipantIdle { id } if id == &helper.config.id)),
        "user turn must emit ParticipantIdle once it finishes"
    );
    let transcript = runtime.room().try_lock().unwrap().transcript().to_vec();
    assert!(
        transcript.iter().any(|m| m.text == "User task finished."),
        "user reply must be committed cleanly: {transcript:?}"
    );
}

#[test]
fn stop_assigned_does_not_interrupt_new_user_turn_after_delegated_child_finishes() {
    struct MultiTurnAgent {
        config: ParticipantConfig,
        starts: Mutex<std::collections::VecDeque<oneshot::Sender<TurnRequest>>>,
        replies: Mutex<std::collections::VecDeque<oneshot::Receiver<String>>>,
    }
    #[async_trait]
    impl Participant for MultiTurnAgent {
        fn config(&self) -> &ParticipantConfig {
            &self.config
        }
        async fn respond(
            &self,
            request: TurnRequest,
            _: DeltaSink<'_>,
        ) -> Result<Reply, ParticipantError> {
            if let Some(tx) = self.starts.lock().unwrap().pop_front() {
                let _ = tx.send(request);
            }
            let rx = self.replies.lock().unwrap().pop_front().unwrap();
            Ok(Reply::text(rx.await.unwrap()))
        }
    }

    let (lead, release_lead) = HeldAgent::new("lead");
    let (active_child, _never_release_child) = HeldAgent::new("active");
    let mut worker_cfg = ScriptedParticipant::new("worker", &[]).config().clone();
    worker_cfg.access = Access::Full;
    worker_cfg.backend = Backend::Agent { tool: AgentTool::Codex, model: None };
    let (s1_tx, s1_rx) = oneshot::channel();
    let (s2_tx, s2_rx) = oneshot::channel();
    let (r1_tx, r1_rx) = oneshot::channel();
    let (r2_tx, r2_rx) = oneshot::channel();
    let worker = Arc::new(MultiTurnAgent {
        config: worker_cfg,
        starts: Mutex::new(std::collections::VecDeque::from([s1_tx, s2_tx])),
        replies: Mutex::new(std::collections::VecDeque::from([r1_rx, r2_rx])),
    });
    let runtime = ConcurrentRoom::new(Room::new(
        vec![lead.clone(), worker.clone(), active_child.clone()],
        RoomOptions {
            policy: TurnPolicy::Mention,
            max_bot_hops: Some(1),
            ..Default::default()
        },
    ))
    .with_copies(Arc::new(SeparateCopies::default()));
    let mut pool = LocalPool::new();

    let goal_batch = runtime
        .begin_turn(vec![lead.config.id.clone()], Some(0))
        .now_or_never()
        .unwrap()
        .unwrap()
        .with_runner_context("Goal objective".into(), false)
        .with_runner_delegation();
    let assigned = goal_batch.assigned_workers_handle();
    start(&mut pool, &runtime, goal_batch);
    let turn = lead.started_request(&mut pool).delegation_turn.unwrap();
    assert!(runtime.is_runner_delegation(&lead.config.id, &turn));

    let ok = |_: &RoomSnapshot| Ok(());
    // Delegate to `worker` (which finishes quickly) and `active_child` (which stays running).
    let child1 = delegate(&runtime, &lead, &turn, "@worker", "Quick check", &ok)
        .unwrap()
        .unwrap();
    let child2 = delegate(&runtime, &lead, &turn, "@active", "Long check", &ok)
        .unwrap()
        .unwrap();
    start(&mut pool, &runtime, child1);
    start(&mut pool, &runtime, child2);
    let _ = pool.run_until(s1_rx).unwrap();
    let _ = active_child.started_request(&mut pool);

    // `worker` finishes its delegated job cleanly.
    r1_tx.send("Delegated check done.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.participant_slot_busy(&worker.config.id));

    // User immediately starts a brand-new turn on `worker` while the goal is still in flight.
    let user_batch = runtime
        .begin_post("@worker answer my question", None, &|_| {})
        .now_or_never()
        .unwrap()
        .unwrap();
    start(&mut pool, &runtime, user_batch);
    let _ = pool.run_until(s2_rx).unwrap();
    assert!(runtime.participant_slot_busy(&worker.config.id));

    // Cancelling the goal's assigned workers stops `active_child` via its per-batch cancel
    // flag without touching `worker`'s brand-new user turn.
    runtime.stop_assigned(&assigned);
    for _ in 0..5 {
        pool.run_until(futures_timer::Delay::new(Duration::from_millis(30)));
        if !runtime.participant_slot_busy(&active_child.config.id) {
            break;
        }
    }
    assert!(
        !runtime.participant_slot_busy(&active_child.config.id),
        "still-running delegated child must be cancelled by stop_assigned"
    );
    assert!(
        runtime.participant_slot_busy(&worker.config.id),
        "stop_assigned must never interrupt a new user turn started after the delegated child finished"
    );

    // Finish both the user turn and the parent turn cleanly.
    r2_tx.send("User answer ready.".into()).unwrap();
    release_lead.send("Goal paused.".into()).unwrap();
    pool.run_until_stalled();
    assert!(!runtime.busy());
    let transcript = runtime.room().try_lock().unwrap().transcript().to_vec();
    assert!(
        transcript.iter().any(|m| m.text == "User answer ready."),
        "new user turn on worker must complete uninterrupted: {transcript:?}"
    );
}
