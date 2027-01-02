use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use apex_core::testing::ScriptedParticipant;
use apex_core::{
    Access, ActionKind, AgentTool, Approver, Backend, ContextUse, CutOff, Decision, DeltaSink, FileChange, Participant, ParticipantConfig,
    ParticipantError, ParticipantId, PlanUsage, PlanWindow, Progress, ProgressSink, ProposedAction, Reply, Role, Room, RoomEvent,
    RoomOptions, Speaker, TokenTotals, TurnPolicy, TurnRequest,
};
use futures::executor::block_on;

fn bot(id: &str, lines: &[&str]) -> Arc<ScriptedParticipant> {
    Arc::new(ScriptedParticipant::new(id, lines))
}

fn room(bots: &[&Arc<ScriptedParticipant>], policy: TurnPolicy, max_bot_hops: impl Into<Option<usize>>) -> Room {
    let roster: Vec<Arc<dyn Participant>> =
        bots.iter().map(|b| Arc::clone(*b) as Arc<dyn Participant>).collect();
    Room::new(roster, RoomOptions { policy, max_bot_hops: max_bot_hops.into(), ..Default::default() })
}

fn say(room: &mut Room, text: &str) -> Vec<RoomEvent> {
    let events = Mutex::new(Vec::new());
    block_on(room.post_human(text, &|e| events.lock().unwrap().push(e)));
    events.into_inner().unwrap()
}

/// The transcript as "speaker: text" lines.
fn lines(room: &Room) -> Vec<String> {
    room.transcript()
        .iter()
        .map(|m| match &m.speaker {
            Speaker::Human => format!("human: {}", m.text),
            Speaker::Bot(id) => format!("{id}: {}", m.text),
        })
        .collect()
}

#[test]
fn restart_keeps_history_and_last_addressed_participant_without_running_a_turn() {
    let first = bot("first", &["wrong bot"]);
    let second = bot("second", &["original reply"]);
    let mut original = room(&[&first, &second], TurnPolicy::Mention, 2);
    say(&mut original, "@second remember this");

    let new_first = bot("first", &["wrong after restart"]);
    let new_second = bot("second", &["continued reply"]);
    let saved = serde_json::to_string(&original.snapshot()).unwrap();
    let snapshot = serde_json::from_str(&saved).unwrap();
    let mut restored = Room::restore(vec![new_first.clone(), new_second.clone()], snapshot);
    assert_eq!(lines(&restored), ["human: @second remember this", "second: original reply"]);
    assert!(new_first.requests().is_empty());
    assert!(new_second.requests().is_empty());
    say(&mut restored, "continue");
    assert_eq!(lines(&restored), ["human: @second remember this", "second: original reply", "human: continue", "second: continued reply"]);
    assert_eq!(new_second.requests()[0].turns.len(), 3);
    assert_eq!(restored.transcript()[3].seq, 3);
}

#[test]
fn a_mention_routes_to_only_that_bot() {
    let opus = bot("opus", &["opus answer"]);
    let grok = bot("grok", &["grok answer"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    say(&mut room, "@grok what do you think?");

    assert_eq!(lines(&room), ["human: @grok what do you think?", "grok: grok answer"]);
    assert!(opus.requests().is_empty());
}

#[test]
fn without_a_mention_the_first_bot_answers_and_then_it_sticks() {
    let opus = bot("opus", &["one", "four"]);
    let grok = bot("grok", &["two", "three"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    say(&mut room, "hello");
    say(&mut room, "@grok your turn");
    say(&mut room, "and again");

    assert_eq!(
        lines(&room),
        [
            "human: hello",
            "opus: one",
            "human: @grok your turn",
            "grok: two",
            "human: and again",
            "grok: three",
        ]
    );
}

#[test]
fn everyone_policy_answers_in_parallel_without_seeing_each_other() {
    let opus = bot("opus", &["opus answer"]);
    let grok = bot("grok", &["grok answer"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Everyone, 3);

    say(&mut room, "compare notes");

    assert_eq!(lines(&room), ["human: compare notes", "opus: opus answer", "grok: grok answer"]);
    let grok_saw = &grok.requests()[0].turns;
    assert_eq!(grok_saw.len(), 1);
    assert_eq!(grok_saw[0].content, "[User]: compare notes");
}

#[test]
fn round_robin_lets_each_bot_see_the_answers_before_it() {
    let opus = bot("opus", &["opus answer"]);
    let grok = bot("grok", &["grok answer"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::RoundRobin, 3);

    say(&mut room, "debate");

    let grok_saw = &grok.requests()[0].turns;
    assert_eq!(grok_saw.len(), 1);
    assert_eq!(grok_saw[0].role, Role::User);
    assert_eq!(grok_saw[0].content, "[User]: debate\n\n[opus]: opus answer");
}

#[test]
fn at_all_overrides_the_mention_policy() {
    let opus = bot("opus", &["a"]);
    let grok = bot("grok", &["b"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    say(&mut room, "@all sound off");

    assert_eq!(lines(&room), ["human: @all sound off", "opus: a", "grok: b"]);
}

#[test]
fn a_bot_can_bring_another_bot_in() {
    let opus = bot("opus", &["@grok can you check this?"]);
    let grok = bot("grok", &["looks right"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    say(&mut room, "@opus review the plan");

    assert_eq!(
        lines(&room),
        [
            "human: @opus review the plan",
            "opus: @grok can you check this?",
            "grok: looks right",
        ]
    );
}

#[test]
fn bots_that_keep_pinging_each_other_are_cut_off() {
    let opus = bot("opus", &["@grok 1", "@grok 3", "@grok 5", "@grok 7"]);
    let grok = bot("grok", &["@opus 2", "@opus 4", "@opus 6", "@opus 8"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 2);

    let events = say(&mut room, "@opus go");

    // One answer to the user, then two rounds of bots answering bots.
    assert_eq!(lines(&room), ["human: @opus go", "opus: @grok 1", "grok: @opus 2", "opus: @grok 3"]);
    assert!(events.contains(&RoomEvent::HopLimitReached { limit: 2, next: vec![ParticipantId::new("grok")] }));
    assert_eq!(events.last(), Some(&RoomEvent::Idle));
}

#[test]
fn unlimited_hops_let_bots_keep_answering_until_no_one_is_addressed() {
    let opus = bot("opus", &["@grok 1", "@grok 3", "@grok 5", "done"]);
    let grok = bot("grok", &["@opus 2", "@opus 4", "@opus 6"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, None);

    let events = say(&mut room, "@opus go");

    // Past the old cap of 10 with no cut-off: the chain ends because the
    // last reply addresses nobody, not because a limit was reached.
    assert_eq!(
        lines(&room),
        [
            "human: @opus go",
            "opus: @grok 1",
            "grok: @opus 2",
            "opus: @grok 3",
            "grok: @opus 4",
            "opus: @grok 5",
            "grok: @opus 6",
            "opus: done",
        ]
    );
    assert!(!events.iter().any(|e| matches!(e, RoomEvent::HopLimitReached { .. })));
    assert_eq!(events.last(), Some(&RoomEvent::Idle));
}

#[test]
fn zero_hops_means_bots_never_trigger_each_other() {
    let opus = bot("opus", &["@grok over to you"]);
    let grok = bot("grok", &["never said"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 0);

    let events = say(&mut room, "@opus go");

    assert_eq!(lines(&room), ["human: @opus go", "opus: @grok over to you"]);
    assert!(events.contains(&RoomEvent::HopLimitReached { limit: 0, next: vec![ParticipantId::new("grok")] }));
    assert!(grok.requests().is_empty());
}

#[test]
fn a_bot_mentioning_itself_does_not_trigger_itself() {
    let opus = bot("opus", &["as @opus I agree", "should not be said"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);

    say(&mut room, "thoughts?");

    assert_eq!(lines(&room), ["human: thoughts?", "opus: as @opus I agree"]);
}

#[test]
fn a_pass_is_reported_but_not_added_to_the_transcript() {
    let opus = bot("opus", &["[pass]"]);
    let grok = bot("grok", &["I have something"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Everyone, 3);

    let events = say(&mut room, "anything to add?");

    assert_eq!(lines(&room), ["human: anything to add?", "grok: I have something"]);
    assert!(events.contains(&RoomEvent::Passed { id: ParticipantId::new("opus") }));
}

#[test]
fn a_failing_bot_is_reported_and_the_others_still_answer() {
    let opus = bot("opus", &["!fail rate limited"]);
    let grok = bot("grok", &["still here"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Everyone, 3);

    let events = say(&mut room, "hello");

    assert_eq!(lines(&room), ["human: hello", "grok: still here"]);
    assert!(events.contains(&RoomEvent::Failed {
        id: ParticipantId::new("opus"),
        error: "rate limited".into()
    }));
}

#[test]
fn replies_are_streamed_as_deltas_that_add_up_to_the_message() {
    let opus = bot("opus", &["three word reply"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);

    let events = say(&mut room, "hi");

    let streamed: String = events
        .iter()
        .filter_map(|e| match e {
            RoomEvent::Delta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, "three word reply");
    assert_eq!(events[1], RoomEvent::TurnStarted { id: ParticipantId::new("opus") });
}

#[test]
fn unseen_holds_only_what_others_said_since_the_bots_last_turn() {
    let opus = bot("opus", &["first", "second"]);
    let grok = bot("grok", &["grok speaks"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    say(&mut room, "@opus start");
    say(&mut room, "@grok your go");
    say(&mut room, "@opus back to you");

    let requests = opus.requests();
    let unseen: Vec<&str> = requests[1].unseen.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(unseen, ["@grok your go", "grok speaks", "@opus back to you"]);
    let first: Vec<&str> = requests[0].unseen.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(first, ["@opus start"]);
}

#[test]
fn stopping_ends_the_round_and_discards_the_reply_in_flight() {
    let opus = bot("opus", &["opus answer"]);
    let grok = bot("grok", &["never added"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::RoundRobin, 3);
    let stop = room.stop_handle();

    let events = Mutex::new(Vec::new());
    block_on(room.post_human("go", &|e| {
        // Press stop as soon as the second bot starts writing.
        if e == (RoomEvent::TurnStarted { id: ParticipantId::new("grok") }) {
            stop.store(true, Ordering::SeqCst);
        }
        events.lock().unwrap().push(e);
    }));
    let events = events.into_inner().unwrap();

    assert_eq!(lines(&room), ["human: go", "opus: opus answer"]);
    assert!(events.contains(&RoomEvent::Stopped));
}

#[test]
fn a_removed_bot_can_no_longer_be_addressed() {
    let opus = bot("opus", &["opus answer"]);
    let grok = bot("grok", &["never said"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);

    assert!(room.remove_participant(&ParticipantId::new("grok")));
    say(&mut room, "@grok are you there?");

    // The mention matches nobody, so the policy picks the first bot.
    assert_eq!(lines(&room), ["human: @grok are you there?", "opus: opus answer"]);
}

#[test]
fn the_same_id_cannot_join_twice() {
    let opus = bot("opus", &[]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    let twin = bot("opus", &[]);
    assert!(!room.add_participant(twin as Arc<dyn Participant>));
    assert_eq!(room.configs().len(), 1);
}

#[test]
fn replacing_a_participant_keeps_its_place_and_uses_the_new_version() {
    let opus = bot("opus", &["old opus"]);
    let grok = bot("grok", &["grok"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Everyone, 0);

    let newer = bot("opus", &["new opus"]);
    assert!(room.replace_participant(Arc::clone(&newer) as Arc<dyn Participant>));
    let stranger = bot("nobody", &[]);
    assert!(!room.replace_participant(stranger as Arc<dyn Participant>));

    say(&mut room, "hello");

    assert_eq!(lines(&room), ["human: hello", "opus: new opus", "grok: grok"]);
    assert!(opus.requests().is_empty());
    assert_eq!(room.configs().len(), 2);
}

/// A participant that reports what it is doing and what the turn used,
/// the way a coding agent in its event mode does.
struct WorkingBot(ParticipantConfig);

#[async_trait::async_trait]
impl Participant for WorkingBot {
    fn config(&self) -> &ParticipantConfig {
        &self.0
    }

    async fn respond(&self, _: TurnRequest, on_delta: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        on_delta("plain");
        Ok(Reply::text("plain"))
    }

    async fn respond_with_progress(
        &self,
        _: TurnRequest,
        on_progress: ProgressSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        on_progress(Progress::Activity("Reading notes.txt"));
        on_progress(Progress::Text("Done."));
        on_progress(Progress::Context(ContextUse { estimated: false, used_tokens: 36_000, window_tokens: 200_000 }));
        on_progress(Progress::Plan(&PlanUsage {
            provider: AgentTool::Codex,
            windows: vec![PlanWindow { name: "primary".into(), used_percent: 15, window_minutes: Some(10_080), resets_at: None }],
            partial: true,
            reset_credits: None,
        }));
        Ok(Reply { text: "Done.".into(), input_tokens: Some(120), output_tokens: Some(7), cost_micros: None, cost_estimated: false, cached_input_tokens: None, cut_off: None })
    }
}

#[test]
fn activity_and_token_use_are_reported_alongside_the_reply() {
    let id = ParticipantId::new("worker");
    let config = ParticipantConfig {
        can_read_images: false,
        id: id.clone(),
        display_name: "worker".into(),
        backend: Backend::Scripted { lines: vec![] },
        persona: String::new(),
        access: Access::Read,
        effort: None,
        speed: None,
        voice: None,
        appearance: None, media: None
    };
    let quiet = bot("quiet", &["hello"]);
    let roster: Vec<Arc<dyn Participant>> = vec![Arc::new(WorkingBot(config)), quiet.clone()];
    let mut room = Room::new(roster, RoomOptions { policy: TurnPolicy::RoundRobin, max_bot_hops: Some(0), ..Default::default() });
    let events = say(&mut room, "go");

    let about_worker: Vec<&RoomEvent> = events
        .iter()
        .filter(|e| match e {
            RoomEvent::TurnStarted { id: who }
            | RoomEvent::Activity { id: who, .. }
            | RoomEvent::Delta { id: who, .. }
            | RoomEvent::ContextUsage { id: who, .. }
            | RoomEvent::Usage { id: who, .. } => who == &id,
            RoomEvent::PlanUsage { .. } => true,
            RoomEvent::MessageAdded { message } => message.speaker == Speaker::Bot(id.clone()),
            _ => false,
        })
        .collect();
    // Every message is stamped with when it was added; the stamp is checked here, not compared.
    let about_worker: Vec<RoomEvent> = about_worker.into_iter().cloned().map(|mut e| {
        if let RoomEvent::MessageAdded { message } = &mut e { assert!(message.at.take().is_some_and(|at| at > 1_700_000_000_000)); }
        e
    }).collect();
    let about_worker: Vec<&RoomEvent> = about_worker.iter().collect();
    assert_eq!(
        about_worker,
        [
            &RoomEvent::TurnStarted { id: id.clone() },
            &RoomEvent::Activity { id: id.clone(), text: "Reading notes.txt".into() },
            &RoomEvent::Delta { id: id.clone(), text: "Done.".into() },
            &RoomEvent::ContextUsage { id: id.clone(), used_tokens: 36_000, window_tokens: 200_000, estimated: false },
            // The plan is the provider's, so it is not tied to the bot.
            &RoomEvent::PlanUsage {
                provider: AgentTool::Codex,
                windows: vec![PlanWindow { name: "primary".into(), used_percent: 15, window_minutes: Some(10_080), resets_at: None }],
                partial: true,
                model: None,
                reset_credits: None,
            },
            &RoomEvent::Usage { id: id.clone(), input_tokens: Some(120), output_tokens: Some(7), cost_micros: None, cost_estimated: false, cached_input_tokens: None },
            &RoomEvent::MessageAdded {
                message: apex_core::Message { origin_seq: Some(1), origin: None, client_message_id: None, reply_to_client_message_id: None, late_reply_from: None, model: None, servers: vec![], skills: vec![], dropped_skills: vec![], seq: 1, speaker: Speaker::Bot(id.clone()), text: "Done.".into(), at: None }
            },
        ]
    );
    // A participant that reports no token counts produces no usage event.
    assert!(!events.iter().any(|e| matches!(e, RoomEvent::Usage { id: who, .. } if who.as_str() == "quiet")));
    assert_eq!(lines(&room), ["human: go", "worker: Done.", "quiet: hello"]);
}

#[test]
fn clearing_forgets_the_conversation_but_keeps_the_participants() {
    let opus = bot("opus", &["one", "two"]);
    let grok = bot("grok", &["grok answer"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);
    say(&mut room, "@grok remember the password is swordfish");

    room.clear();
    assert!(room.transcript().is_empty());
    assert_eq!(room.configs().len(), 2);

    // Who was addressed last is forgotten too, so the first bot answers.
    say(&mut room, "what is the password?");
    assert_eq!(lines(&room), ["human: what is the password?", "opus: one"]);
    assert_eq!(room.transcript()[0].seq, 0);
    assert_eq!(opus.requests()[0].turns.len(), 1);
    assert_eq!(opus.requests()[0].unseen.len(), 1);
}

fn compact(room: &mut Room, summarizer: &ScriptedParticipant) -> (Result<(), String>, Vec<RoomEvent>) {
    let events = Mutex::new(Vec::new());
    let result = block_on(room.compact(summarizer, &|e| events.lock().unwrap().push(e)));
    (result, events.into_inner().unwrap())
}

#[test]
fn compacting_shows_the_models_a_summary_instead_of_the_older_messages() {
    let opus = bot("opus", &["sqlite it is", "noted"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    say(&mut room, "which database?");

    let writer = ScriptedParticipant::new("opus", &["Chose sqlite."]);
    let (result, events) = compact(&mut room, &writer);
    assert_eq!(result, Ok(()));
    assert!(events.contains(&RoomEvent::Compacted { id: ParticipantId::new("opus"), summary: "Chose sqlite.".into(), upto: 2 }));
    // The summarizer is shown every message, labelled, and then the ask.
    let asked = &writer.requests()[0];
    assert!(!asked.room_reply);
    assert!(asked.turns[0].content.contains("[User]: which database?"));
    assert!(asked.turns[0].content.contains("[opus]: sqlite it is"));
    assert!(asked.turns.last().unwrap().content.contains("summary"));

    // The person keeps the whole transcript; the models get the summary.
    say(&mut room, "thanks");
    assert_eq!(lines(&room).len(), 4);
    let seen = &opus.requests()[1];
    assert_eq!(seen.turns.len(), 1);
    assert!(seen.turns[0].content.contains("Chose sqlite."));
    assert!(seen.turns[0].content.ends_with("[User]: thanks"));
    assert!(!seen.turns[0].content.contains("which database?"));
    assert_eq!(seen.unseen.len(), 1);

    // The summary is saved, and clearing drops it.
    let snapshot = room.snapshot();
    assert_eq!(snapshot.compaction.as_ref().map(|c| c.upto), Some(2));
    room.clear();
    assert!(room.snapshot().compaction.is_none());
}

#[test]
fn compacting_always_says_the_summarizer_is_done() {
    // TurnStarted marks the summarizer busy; without a matching end, every
    // client shows it working forever and Stop has nothing to stop.
    let opus = bot("opus", &["sqlite it is"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    say(&mut room, "which database?");
    let idle = RoomEvent::ParticipantIdle { id: ParticipantId::new("opus") };

    let (result, events) = compact(&mut room, &ScriptedParticipant::new("opus", &["Chose sqlite."]));
    assert_eq!(result, Ok(()));
    assert_eq!(events.first(), Some(&RoomEvent::TurnStarted { id: ParticipantId::new("opus") }));
    assert_eq!(events.last(), Some(&idle));

    say(&mut room, "and the cache?");
    let (result, events) = compact(&mut room, &ScriptedParticipant::new("opus", &["   "]));
    assert!(result.is_err());
    assert_eq!(events.last(), Some(&idle));
}

#[test]
fn compacting_again_folds_the_last_summary_into_the_new_one() {
    let opus = bot("opus", &["a", "b"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    say(&mut room, "one");
    compact(&mut room, &ScriptedParticipant::new("opus", &["first summary"])).0.unwrap();

    // Nothing new since the last summary.
    assert!(compact(&mut room, &ScriptedParticipant::new("opus", &["x"])).0.is_err());

    say(&mut room, "two");
    let writer = ScriptedParticipant::new("opus", &["second summary"]);
    compact(&mut room, &writer).0.unwrap();
    let shown = &writer.requests()[0].turns[0].content;
    assert!(shown.contains("first summary") && shown.contains("[User]: two") && !shown.contains("[User]: one"));
}

#[test]
fn a_summarizer_that_passes_or_fails_leaves_the_chat_as_it_was() {
    let opus = bot("opus", &["a"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    say(&mut room, "hi");
    assert!(compact(&mut room, &ScriptedParticipant::new("opus", &[])).0.is_err());
    assert!(compact(&mut room, &ScriptedParticipant::new("opus", &["!fail offline"])).0.is_err());
    assert!(room.snapshot().compaction.is_none());
}

#[test]
fn the_last_addressed_bot_writes_the_summary() {
    let opus = bot("opus", &[]);
    let grok = bot("grok", &["hey"]);
    let mut room = room(&[&opus, &grok], TurnPolicy::Mention, 3);
    assert_eq!(room.summarizer().unwrap().id, ParticipantId::new("opus"));
    say(&mut room, "@grok hi");
    assert_eq!(room.summarizer().unwrap().id, ParticipantId::new("grok"));
}

/// A participant that proposes one edit and reports what it was told.
struct AskingBot(ParticipantConfig);

#[async_trait::async_trait]
impl Participant for AskingBot {
    fn config(&self) -> &ParticipantConfig {
        &self.0
    }

    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        Ok(Reply::text("did not ask"))
    }

    async fn respond_with_approvals(
        &self,
        _: TurnRequest,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        let action = ProposedAction { kind: ActionKind::Edit, title: "Edit a.txt".into(), detail: "-a\n+b\n".into(), expires_at: None, risky: false, every_time: false };
        match approver.decide(action).await {
            Decision::Approve | Decision::ApproveAlways => {
                on_progress(Progress::Change(&FileChange::new("a.txt", "-a\n+b\n")));
                Ok(Reply::text("Edited."))
            }
            Decision::Reject => Ok(Reply::text("Left it alone.")),
        }
    }
}

fn asking_room() -> (Room, ParticipantId) {
    let id = ParticipantId::new("asker");
    let config = ParticipantConfig {
        can_read_images: false,
        id: id.clone(),
        display_name: "asker".into(),
        backend: Backend::Scripted { lines: vec![] },
        persona: String::new(),
        access: Access::Ask,
        effort: None,
        speed: None,
        voice: None,
        appearance: None, media: None
    };
    let roster: Vec<Arc<dyn Participant>> = vec![Arc::new(AskingBot(config))];
    (Room::new(roster, RoomOptions { policy: TurnPolicy::Mention, max_bot_hops: Some(0), ..Default::default() }), id)
}

/// Run a round, answering every proposal with `approve` from another
/// thread, the way the desktop shell does while the room is busy.
fn say_and_answer(room: &mut Room, approve: Option<bool>) -> Vec<RoomEvent> {
    let desk = room.approvals_handle();
    let events = Mutex::new(Vec::new());
    let answer = |event: &RoomEvent| {
        if let RoomEvent::ApprovalRequested { request, .. } = event {
            let desk = Arc::clone(&desk);
            let request = request.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                match approve {
                    Some(yes) => assert!(desk.resolve(&request, if yes { Decision::Approve } else { Decision::Reject })),
                    // Pressing stop refuses whatever is waiting.
                    None => assert_eq!(desk.reject_all(), 1),
                }
            });
        }
    };
    block_on(room.post_human("go", &|event| {
        answer(&event);
        events.lock().unwrap().push(event);
    }));
    events.into_inner().unwrap()
}

/// The id of the first card shown.
fn asked(events: &[RoomEvent]) -> String {
    events.iter().find_map(|e| match e { RoomEvent::ApprovalRequested { request, .. } => Some(request.clone()), _ => None }).expect("a card")
}

#[test]
fn a_proposed_action_is_shown_and_the_turn_waits_for_the_answer() {
    let (mut room, id) = asking_room();
    let events = say_and_answer(&mut room, Some(true));
    let action = ProposedAction { kind: ActionKind::Edit, title: "Edit a.txt".into(), detail: "-a\n+b\n".into(), expires_at: None, risky: false, every_time: false };
    let about: Vec<&RoomEvent> = events
        .iter()
        .filter(|e| matches!(e, RoomEvent::ApprovalRequested { .. } | RoomEvent::ApprovalResolved { .. } | RoomEvent::Changed { .. }))
        .collect();
    let request = asked(&events);
    assert_eq!(
        about,
        [
            &RoomEvent::ApprovalRequested { id: id.clone(), request: request.clone(), action },
            &RoomEvent::ApprovalResolved { id: id.clone(), request, approved: true },
            &RoomEvent::Changed { id: id.clone(), change: FileChange { path: "a.txt".into(), diff: "-a\n+b\n".into(), added: 1, removed: 1 } },
        ]
    );
    assert_eq!(lines(&room), ["human: go", "asker: Edited."]);
    assert_eq!(room.approvals_handle().waiting(), 0);
}

#[test]
fn a_rejected_or_abandoned_proposal_changes_nothing() {
    for answer in [Some(false), None] {
        let (mut room, id) = asking_room();
        let events = say_and_answer(&mut room, answer);
        assert!(events.contains(&RoomEvent::ApprovalResolved { id: id.clone(), request: asked(&events), approved: false }));
        assert!(!events.iter().any(|e| matches!(e, RoomEvent::Changed { .. })));
        assert_eq!(lines(&room), ["human: go", "asker: Left it alone."]);
    }
}

struct StreamingUntilStopped { config: ParticipantConfig }
#[async_trait::async_trait]
impl Participant for StreamingUntilStopped {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, _: TurnRequest, on_delta: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        on_delta("unfinished thought");
        futures::future::pending().await
    }
}
#[test]
fn stop_cancels_an_active_response_and_keeps_partial_text_for_the_next_model() {
    let config = bot("first", &[]).config().clone();
    let next = bot("next", &["taking over"]);
    let mut room = Room::new(vec![Arc::new(StreamingUntilStopped { config }), next.clone()], RoomOptions::default());
    let stop = room.stop_handle();
    let thread = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(40)); stop.store(true, Ordering::SeqCst); });
    let started = std::time::Instant::now();
    let events = say(&mut room, "@first begin");
    thread.join().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(events.contains(&RoomEvent::Stopped));
    assert!(lines(&room)[1].contains("unfinished thought"));
    assert!(lines(&room)[1].contains("[Interrupted]"));
    say(&mut room, "@next take over");
    assert!(next.requests()[0].turns.iter().any(|t| t.content.contains("unfinished thought")));
}

#[test]
fn pins_reach_every_model_and_survive_clear_and_compact() {
    let a = bot("a", &["one", "two", "three"]);
    let mut room = room(&[&a], TurnPolicy::Everyone, 0);
    room.pin("We are on Tauri 2").unwrap();
    say(&mut room, "hi");
    assert!(a.requests()[0].system.contains("- We are on Tauri 2"));

    let writer = ScriptedParticipant::new("a", &["summary"]);
    compact(&mut room, &writer).0.unwrap();
    say(&mut room, "again");
    assert!(a.requests().last().unwrap().system.contains("- We are on Tauri 2"));

    room.clear();
    say(&mut room, "fresh");
    assert!(a.requests().last().unwrap().system.contains("- We are on Tauri 2"));
    assert_eq!(room.snapshot().pins, vec!["We are on Tauri 2".to_string()]);
}

#[test]
fn pins_reject_empty_duplicate_and_oversized_facts_and_unpin_by_index() {
    let mut room = room(&[], TurnPolicy::Mention, 0);
    assert!(room.pin("   ").is_err());
    room.pin("first").unwrap();
    room.pin("second").unwrap();
    assert!(room.pin(" first ").is_err());
    assert!(room.pin(&"x".repeat(501)).is_err());
    room.unpin(0).unwrap();
    assert_eq!(room.pins(), ["second".to_string()]);
    assert!(room.unpin(5).is_err());
}

#[test]
fn no_pins_leave_the_system_prompt_unchanged() {
    let a = bot("a", &["ok"]);
    let mut room = room(&[&a], TurnPolicy::Everyone, 0);
    say(&mut room, "hi");
    assert!(!a.requests()[0].system.contains("pinned"));
}

struct Editor { config: ParticipantConfig, path: &'static str }
#[async_trait::async_trait]
impl Participant for Editor {
    fn config(&self) -> &ParticipantConfig { &self.config }
    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> { Ok(Reply::text("edited")) }
    async fn respond_with_approvals(&self, _: TurnRequest, progress: ProgressSink<'_>, _: &dyn Approver) -> Result<Reply, ParticipantError> {
        progress(Progress::Change(&FileChange::new(self.path, "-a\n+b\n")));
        Ok(Reply::text("edited"))
    }
}
fn editor(id: &str, path: &'static str) -> Arc<dyn Participant> {
    Arc::new(Editor { config: ScriptedParticipant::new(id, &[]).config().clone(), path })
}
#[test]
fn changes_and_baseline_survive_restore_and_reset_on_clear() {
    let mut room = Room::new(vec![editor("a", "x.rs"), editor("b", "y.rs")], RoomOptions { policy: TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
    say(&mut room, "go");
    let changes = room.snapshot().changes;
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().any(|c| c.by.as_str() == "a" && c.path == "x.rs" && c.added == 1 && c.removed == 1 && c.seq == 1));
    assert!(changes.iter().any(|c| c.by.as_str() == "b" && c.path == "y.rs" && c.seq == 1));
    room.set_baseline("tree123".into());
    let snapshot = serde_json::from_str(&serde_json::to_string(&room.snapshot()).unwrap()).unwrap();
    let mut restored = Room::restore(vec![], snapshot);
    assert_eq!(restored.snapshot().changes, changes);
    assert_eq!(restored.baseline(), Some("tree123"));
    restored.clear();
    assert!(restored.snapshot().changes.is_empty());
    assert_eq!(restored.baseline(), None);
}
#[test]
fn edits_are_recorded_when_stopped_in_parallel_or_sequential_turns() {
    for policy in [TurnPolicy::Everyone, TurnPolicy::RoundRobin] {
        let mut room = Room::new(vec![editor("a", "x.rs")], RoomOptions { policy, max_bot_hops: Some(0), ..Default::default() });
        let stop = room.stop_handle();
        block_on(room.post_human("go", &|event| {
            if matches!(event, RoomEvent::Changed { .. }) { stop.store(true, Ordering::SeqCst); }
        }));
        let changes = room.snapshot().changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].seq, 1);
        assert_eq!(changes[0].path, "x.rs");
    }
}

#[test]
fn fork_retains_pins_and_baseline_but_drops_future_summary() {
    let a = bot("a", &["one", "two"]);
    let mut r = room(&[&a], TurnPolicy::Everyone, 0);
    r.pin("keep me").unwrap();
    say(&mut r, "first");
    say(&mut r, "second");
    let writer = ScriptedParticipant::new("a", &["summary"]);
    compact(&mut r, &writer).0.unwrap();
    r.set_baseline("tree".into());
    let saved = r.snapshot();
    let whole = saved.fork(usize::MAX);
    assert_eq!(whole.transcript, saved.transcript);
    assert_eq!(whole.compaction, saved.compaction);
    assert_eq!(whole.last_targets, saved.last_targets);
    let early = saved.fork(2);
    assert_eq!(early.transcript.len(), 2);
    assert_eq!(early.compaction, None);
    assert!(early.last_targets.is_empty());
    assert!(early.cursors.values().all(|&c| c <= 2));
    assert_eq!(early.pins, ["keep me"]);
    assert_eq!(early.baseline.as_deref(), Some("tree"));
}

#[test]
fn fork_excludes_edits_after_its_message_cutoff() {
    let mut r = Room::new(vec![editor("a", "x.rs")], RoomOptions { policy: TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() });
    say(&mut r, "one");
    say(&mut r, "two");
    let saved = r.snapshot();
    assert_eq!(saved.fork(2).changes.len(), 1);
    assert_eq!(saved.fork(1).changes.len(), 0);
    assert_eq!(saved.fork(99).transcript.len(), 4);
}

#[test]
fn server_requests_reach_prompt_and_survive_fork_and_restore() {
    let null = bot("null", &["ok", "ok"]);
    let mut chat = room(&[&null], TurnPolicy::Mention, 0);
    say(&mut chat, "@null !x-mcp read posts");
    assert!(null.requests()[0].room_reply);
    assert!(null.requests()[0].notes.contains("x-mcp"));
    assert!(!null.requests()[0].system.contains("The user asked"));
    assert!(null.requests()[0].system_with_notes().contains("The user asked you to use these MCP servers, apps, or installed plugins: x-mcp."));
    assert_eq!(chat.transcript()[0].servers, vec!["x-mcp"]);
    let snapshot = chat.snapshot().fork(1);
    let json = serde_json::to_string(&snapshot).unwrap();
    let restored = Room::restore(vec![null.clone()], serde_json::from_str(&json).unwrap());
    assert_eq!(restored.transcript()[0].servers, vec!["x-mcp"]);
    say(&mut chat, "wow! good work");
    assert!(!null.requests()[1].system_with_notes().contains("The user asked you to use these MCP servers, apps, or installed plugins:"));
}

#[test]
fn token_totals_add_up_per_bot_survive_a_restart_and_clear_but_not_a_fork() {
    let id = ParticipantId::new("worker");
    let config = ParticipantConfig {
        can_read_images: false,
        id: id.clone(),
        display_name: "worker".into(),
        backend: Backend::Scripted { lines: vec![] },
        persona: String::new(),
        access: Access::Read,
        effort: None,
        speed: None,
        voice: None,
        appearance: None, media: None
    };
    let quiet = bot("quiet", &["hello", "again"]);
    let roster: Vec<Arc<dyn Participant>> = vec![Arc::new(WorkingBot(config.clone())), quiet.clone()];
    let mut room = Room::new(roster, RoomOptions { policy: TurnPolicy::RoundRobin, max_bot_hops: Some(0), ..Default::default() });
    say(&mut room, "go");
    say(&mut room, "again");
    assert_eq!(room.usage().get(&id), Some(&TokenTotals { input_reported_turns: Some(2), output_reported_turns: Some(2), input: 240, output: 14, turns: 2, cost_micros: 0, unknown_cost_turns: 2, ..Default::default() }));
    assert!(room.usage().get(&ParticipantId::new("quiet")).is_none(), "a bot that reports nothing has no totals");

    let snapshot = room.snapshot();
    let saved = serde_json::to_value(&snapshot).unwrap();
    let reopened = Room::restore(vec![Arc::new(WorkingBot(config))], serde_json::from_value(saved).unwrap());
    assert_eq!(reopened.usage(), room.usage(), "totals survive a restart");

    room.clear();
    assert_eq!(room.usage().get(&id).map(|t| t.turns), Some(2), "/clear keeps what the thread has spent");
    assert!(snapshot.fork(1).usage.is_empty(), "a fork starts at zero");
}

#[test]
fn rewind_drops_the_message_and_everything_after_but_keeps_pins() {
    let mut room = Room::new(vec![], RoomOptions::default());
    for text in ["one", "two", "three"] { block_on(room.post_human(text, &|_| {})); }
    room.pin("keep me").unwrap();
    room.rewind(1);
    let snapshot = room.snapshot();
    assert_eq!(snapshot.transcript.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["one"]);
    assert_eq!(snapshot.pins, ["keep me"]);
    room.rewind(5);
    assert_eq!(room.snapshot().transcript.len(), 1);
}

#[test]
fn response_pins_keep_their_text_after_clear_without_reusing_the_source() {
    let a = bot("a", &["fresh"]);
    let mut r = room(&[&a], TurnPolicy::Everyone, 0);
    r.pin("[Pinned response #0]\nRemember this response").unwrap();
    r.clear();
    assert_eq!(r.pins(), ["Remember this response"]);
    let mut restored = Room::restore(vec![a.clone()], r.snapshot());
    say(&mut restored, "hello");
}

#[test]
fn full_response_pins_accept_more_than_the_old_fact_limit() {
    let mut r = room(&[], TurnPolicy::Mention, 0);
    assert!(r.pin(&format!("[Pinned response #1]\n{}", "x".repeat(2000))).is_ok());
}

const SEED_LINE: &str = "[Sub-thread started from \"Auth refactor\" (room parent) · reply seq:1]";
const PARENT_COMMAND: &str = "\"$APEX_DECK_BIN\" thread parent";

fn seed() -> apex_core::SubThreadSeed {
    let mut parent = room(&[&bot("opus", &["Use origin_seq."])], TurnPolicy::Everyone, 0);
    say(&mut parent, "seq or origin_seq?");
    let saved = parent.snapshot();
    apex_core::SubThreadSeed::new("parent".into(), "Auth refactor".into(), 7, &saved.transcript, &saved.participants, Some(1))
}

#[test]
fn a_sub_thread_opens_every_turn_with_its_parent_through_reload_and_compact() {
    let opus = bot("opus", &["one", "two", "three"]);
    let started_from = seed();
    let child = room(&[&opus], TurnPolicy::Everyone, 0).with_sub_thread_seed(Some(started_from.clone()));
    let json = serde_json::to_string(&child.snapshot()).unwrap();
    let mut child = Room::restore(vec![opus.clone()], serde_json::from_str(&json).unwrap());
    assert_eq!(child.snapshot().sub_thread_seed, Some(started_from), "the seed survives a save and a load");

    say(&mut child, "first");
    say(&mut child, "second");
    let opening = |turn: usize| opus.requests()[turn].turns[0].content.clone();
    assert!(opening(0).starts_with(SEED_LINE) && opening(0).contains("User: seq or origin_seq?\nopus: Use origin_seq."), "{}", opening(0));
    assert_eq!(opening(0), opening(1), "the start of the view never changes, or live sessions restart");

    let writer = ScriptedParticipant::new("opus", &["They said hello."]);
    compact(&mut child, &writer).0.unwrap();
    assert!(writer.requests()[0].turns.iter().all(|t| !t.content.contains("Sub-thread started from")), "never summarized");
    say(&mut child, "third");
    let after = opening(2);
    assert_eq!(after.matches(SEED_LINE).count(), 1);
    assert!(after.find(SEED_LINE).unwrap() < after.find("They said hello.").unwrap(), "{after}");
    assert!(opus.requests()[2].turns.windows(2).all(|pair| pair[0].role != pair[1].role), "one opening turn");

    let (_, next) = child.next_steps_request(&ParticipantId::new("opus")).unwrap();
    assert!(next.turns[0].content.starts_with(SEED_LINE), "suggestions know where the thread came from");
    assert_eq!(child.snapshot().fork(usize::MAX).sub_thread_seed, None, "a fork is not a sub-thread");
}

#[test]
fn only_a_full_agent_with_decks_command_line_is_told_about_thread_parent() {
    let told = |backend: serde_json::Value, access: Access, plan: bool| {
        let mut config = ParticipantConfig { access, ..ScriptedParticipant::new("a", &[]).config().clone() };
        config.backend = serde_json::from_value(backend).unwrap();
        let child = Room::new(vec![Arc::new(ScriptedParticipant::from_config(config)) as Arc<dyn Participant>], RoomOptions::default())
            .with_sub_thread_seed(Some(seed()));
        child.plan_handle().store(plan, Ordering::SeqCst);
        let mut child = child;
        block_on(child.post_human("hi", &|_| {}));
        let snapshot = child.snapshot();
        assert!(snapshot.sub_thread_seed.is_some());
        let (_, request) = child.next_steps_request(&ParticipantId::new("a")).unwrap();
        request.turns[0].content.contains(PARENT_COMMAND)
    };
    let agent = serde_json::json!({ "kind": "agent", "tool": "codex" });
    assert!(told(agent.clone(), Access::Full, false));
    assert!(!told(agent.clone(), Access::Edits, false));
    assert!(!told(agent, Access::Full, true), "a planning turn is read-only");
    assert!(!told(serde_json::json!({ "kind": "scripted", "lines": [] }), Access::Full, false));
}

/// A bot whose provider ends every reply early.
struct CutBot(ParticipantConfig, &'static str);

#[async_trait::async_trait]
impl Participant for CutBot {
    fn config(&self) -> &ParticipantConfig {
        &self.0
    }

    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        Ok(Reply { cut_off: Some(CutOff::Length), ..Reply::text(self.1) })
    }
}

fn cut_bot(text: &'static str) -> CutBot {
    CutBot(ScriptedParticipant::new("opus", &[]).config().clone(), text)
}

#[test]
fn a_cut_off_reply_is_saved_with_a_note_and_wakes_nobody() {
    for (text, saved) in [
        ("@grok run this:\n```sh\nls", format!("@grok run this:\n```sh\nls\n```\n\n{}", CutOff::Length.note())),
        ("", CutOff::Length.note().to_string()),
    ] {
        let grok = bot("grok", &["on it"]);
        let mut room = Room::new(vec![Arc::new(cut_bot(text)), grok.clone()], RoomOptions::default());
        say(&mut room, "@opus go");
        assert_eq!(lines(&room), ["human: @opus go".to_string(), format!("opus: {saved}")]);
        assert!(grok.requests().is_empty());
    }
}

#[test]
fn a_cut_off_summary_is_refused() {
    let opus = bot("opus", &["sqlite it is"]);
    let mut room = room(&[&opus], TurnPolicy::Mention, 3);
    say(&mut room, "which database?");
    let events = Mutex::new(Vec::new());
    let result = block_on(room.compact(&cut_bot("Chose sq"), &|e| events.lock().unwrap().push(e)));
    assert_eq!(result, Err(CutOff::Length.error().to_string()));
    assert!(room.snapshot().compaction.is_none());
}
