//! Host-owned continuation. Clients never drive timers or provider dispatch.
use super::*;
use crate::runner::{model::*, scheduler::RunnerWake, service::*};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Host {
    pub(crate) async fn runner_note(
        &self,
        room: &str,
        handle: &RoomHandle,
        note: &str,
    ) -> Result<(), String> {
        if handle
            .room
            .lock()
            .await
            .transcript()
            .iter()
            .any(|m| m.text == note)
        {
            return Ok(());
        }
        let error = Mutex::new(None);
        handle
            .room
            .lock()
            .await
            .append_assistant_note(note.to_string(), &self.turn_sink(room, handle, &error));
        self.checkpoint_room(handle, room).await?;
        if let Some(error) = error.into_inner().unwrap() {
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn invalidate_room_runner(&self, room: &str) -> Result<(), String> {
        self.invalidate_runner(room, true)
    }

    /// Pause the runner for a configuration change but let an in-flight
    /// attempt finish. Its stale generation keeps it from being verified or
    /// followed by another attempt.
    pub(crate) fn invalidate_room_runner_keeping_turn(&self, room: &str) -> Result<(), String> {
        self.invalidate_runner(room, false)
    }

    fn invalidate_runner(&self, room: &str, stop_turn: bool) -> Result<(), String> {
        let service = self.runner_service.lock().unwrap();
        if !service.is_available() {
            return Ok(());
        }
        let current = service.state(room)?;
        let running = current
            .as_ref()
            .is_some_and(|s| !s.is_terminal() && s.in_flight.is_some());
        service.invalidate(room, now())?;
        if running && stop_turn {
            if let Ok(handle) = self.handle(room) {
                handle.runtime.stop(None);
                handle.approvals.reject_all();
            }
        }
        drop(service);
        self.runner_changed(room);
        Ok(())
    }

    /// Runner attempts stay in flight during verification, even when the
    /// room runtime has no active turn.
    pub(crate) fn runner_attempt_in_flight(&self, room: &str) -> Result<bool, String> {
        let service = self.runner_service.lock().unwrap();
        if !service.is_available() {
            return Ok(false);
        }
        Ok(service
            .state(room)?
            .is_some_and(|s| !s.is_terminal() && s.in_flight.is_some()))
    }

    /// True when an unfinished runner lists this agent as a worker or as
    /// its checker: removing either would break the run mid-attempt.
    pub(crate) fn runner_uses_worker(&self, room: &str, participant: &str) -> Result<bool, String> {
        let service = self.runner_service.lock().unwrap();
        if !service.is_available() {
            return Ok(false);
        }
        Ok(service.state(room)?.is_some_and(|s| {
            !s.is_terminal()
                && (s.workers.iter().any(|w| w == participant)
                    || s.checker.as_deref() == Some(participant))
        }))
    }

    pub(crate) fn runner_gate(&self, room: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.runner_gates
            .lock()
            .unwrap()
            .entry(room.into())
            .or_default()
            .clone()
    }

    pub(crate) fn runner_changed(&self, room: &str) {
        if let Ok(snapshot) = self.runner_service.lock().unwrap().state(room) {
            self.events
                .emit(crate::events::HostEvent::RoomRunnerChanged {
                    room: room.into(),
                    snapshot,
                });
        }
    }

    pub(crate) fn ensure_runner(self: &Arc<Self>, room: String) {
        if !self.runner_workers.lock().unwrap().insert(room.clone()) {
            return;
        }
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            let anchor = (now(), Instant::now());
            tokio::time::sleep(Duration::from_millis(100)).await;
            loop {
                let Some(host) = weak.upgrade() else {
                    break;
                };
                // Monotonic elapsed time prevents a backwards clock from extending
                // this process's original deadline. Forward wall jumps expire it.
                let time = now().max(
                    anchor
                        .0
                        .saturating_add(anchor.1.elapsed().as_millis() as u64),
                );
                match host.runner_tick(&room, time).await {
                    Ok(true) => {}
                    Ok(false) => {
                        host.runner_workers.lock().unwrap().remove(&room);
                        let replacement = host
                            .runner_service
                            .lock()
                            .unwrap()
                            .state(&room)
                            .ok()
                            .flatten()
                            .is_some_and(|s| !s.is_terminal());
                        if replacement {
                            host.ensure_runner(room.clone());
                        }
                        break;
                    }
                    Err(error) => {
                        let _ = host.runner_service.lock().unwrap().pause_reason(
                            &room,
                            RunnerReason::Storage,
                            time,
                        );
                        host.room_event(
                            &room,
                            RoomEvent::Failed {
                                id: ParticipantId::new("runner"),
                                error,
                            },
                        );
                        host.runner_changed(&room);
                    }
                }
                drop(host);
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
    }

    pub(crate) async fn runner_tick(&self, room: &str, time: u64) -> Result<bool, String> {
        // Sleeping workers retry after maintenance; admitted ticks retain their
        // permit through provider work, state writes and cancellation cleanup.
        let Ok(_maintenance) = self.maintenance.enter() else {
            return Ok(true);
        };
        let gate = self.runner_gate(room);
        let guard = gate.lock().await;
        let Some(mut snapshot) = self.runner_service.lock().unwrap().state(room)? else {
            return Ok(false);
        };
        if snapshot.is_terminal() {
            return Ok(false);
        }
        // An archive in progress may yet fail: leave the runner as it is.
        if self.is_archiving(room) {
            return Ok(true);
        }
        // A start that raced an archive can save a runner after archive removed
        // them; it must never dispatch once the chat is opened to be read.
        if self.refuse_archived_task_thread(room).is_err() {
            self.runner_service.lock().unwrap().remove(room)?;
            self.runner_changed(room);
            return Ok(false);
        }
        // A paused runner with nothing in flight is parked on the human. Do not
        // evaluate limits or touch the room's runtime/approvals while it sits
        // paused, or an expired deadline could interrupt unrelated chat.
        if snapshot.phase == RunnerPhase::Paused && snapshot.in_flight.is_none() {
            return Ok(true);
        }
        if limit_reached(&snapshot, time) {
            // Spend and call caps are walls. Turns and elapsed time are only a
            // check-in, so resume can extend the window and carry on.
            let kind = snapshot
                .reached_limit_kind(time)
                .unwrap_or(RunnerLimitKind::CheckIn);
            if snapshot.reason != RunnerReason::Limit || snapshot.limit_kind != Some(kind) {
                let was_in_flight = snapshot.in_flight.is_some();
                self.runner_service
                    .lock()
                    .unwrap()
                    .pause_limit(room, time)?;
                if was_in_flight {
                    if let Ok(handle) = self.handle(room) {
                        handle.runtime.stop(None);
                        handle.approvals.reject_all();
                    }
                }
                // One line per automatic pause, and only on the tick that caused
                // it: the guard below stops a parked run posting again every
                // 200ms. Read the snapshot into a plain value first, so the
                // service mutex is not held across the note write.
                let paused = self
                    .runner_service
                    .lock()
                    .unwrap()
                    .state(room)
                    .ok()
                    .flatten();
                if let Some(s) = paused {
                    if let Ok(handle) = self.handle(room) {
                        self.runner_note(room, &handle, &check_in_note(&s)).await?;
                    }
                }
                self.runner_changed(room);
            }
            return Ok(true);
        }
        if snapshot.phase == RunnerPhase::Waiting && snapshot.in_flight.is_none() {
            let handle = self.handle(room)?;
            if !handle.has_pending_human_waits() {
                self.runner_service.lock().unwrap().reissue_pending(room)?;
                snapshot = self
                    .runner_service
                    .lock()
                    .unwrap()
                    .state(room)?
                    .ok_or("runner removed")?;
            }
        }
        if !matches!(
            snapshot.phase,
            RunnerPhase::Running | RunnerPhase::Scheduled
        ) || snapshot.in_flight.is_some()
        {
            return Ok(true);
        }
        let handle = self.handle(room)?;
        if handle.deleted.load(Ordering::SeqCst) {
            return Ok(false);
        }
        if handle.busy() || handle.has_pending_human_waits() {
            return Ok(true);
        }
        let configs = handle.room.lock().await.configs();
        if snapshot
            .workers
            .iter()
            .chain(snapshot.checker.iter())
            .any(|id| !configs.iter().any(|p| p.id.as_str() == id))
        {
            self.runner_service.lock().unwrap().pause_reason(
                room,
                RunnerReason::Configuration,
                time,
            )?;
            self.runner_changed(room);
            return Ok(true);
        }
        let dispatch = self.runner_service.lock().unwrap().reconcile(
            room,
            if snapshot.phase == RunnerPhase::Running {
                RunnerWake::Manual {
                    room_id: room.into(),
                }
            } else {
                RunnerWake::Timer
            },
            time,
        )?;
        let Some(mut dispatch) = dispatch else {
            return Ok(true);
        };
        dispatch.key.attempt_id = format!(
            "{}-{}-{}",
            snapshot.id, snapshot.generation, snapshot.revision
        );
        let reserved = self
            .runner_service
            .lock()
            .unwrap()
            .reserve_dispatch(&dispatch, time)?;
        let worker = &reserved.workers[reserved.worker_index % reserved.workers.len()];
        let context = runner_context(&reserved);
        let batch = handle
            .runtime
            .begin_turn(vec![ParticipantId::new(worker)], Some(0))
            .await?
            .with_runner_context(context, false);
        // Again, now the turn holds the room: see `mark_archiving`.
        if self.refuse_archived_task_thread(room).is_err() {
            drop(batch);
            self.runner_service
                .lock()
                .unwrap()
                .pause_reason(room, RunnerReason::Human, time)?;
            return Ok(true);
        }
        let current = self.runner_service.lock().unwrap().state(room)?;
        if !current.is_some_and(|s| {
            s.id == dispatch.key.runner_id
                && s.generation == dispatch.key.generation
                && s.in_flight.as_deref() == Some(dispatch.key.attempt_id.as_str())
        }) {
            drop(batch);
            return Ok(true);
        }
        handle.observation_revision.fetch_add(1, Ordering::SeqCst);
        let before = handle.room.lock().await.transcript().len();
        self.runner_changed(room);
        // Reservation and batch acceptance are atomic against human send. Release
        // the gate before any provider work, approvals or cancellation waits.
        drop(guard);
        let events = Mutex::new((None, None));
        let error = Mutex::new(None);
        let sink = self.turn_sink(room, &handle, &error);
        let key = dispatch.key.clone();
        let observed = |event: RoomEvent| {
            match &event {
                RoomEvent::Changed { change, .. } => {
                    if let Err(why) =
                        self.runner_service
                            .lock()
                            .unwrap()
                            .note_change(room, &key, &change.path)
                    {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(None);
                    }
                }
                RoomEvent::Usage {
                    id, cost_micros, ..
                } => {
                    events.lock().unwrap().0 = *cost_micros;
                    if let Err(why) = self.runner_service.lock().unwrap().record_usage(
                        room,
                        &key,
                        id.as_str(),
                        *cost_micros,
                    ) {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(None);
                    }
                }
                RoomEvent::Failed { error, .. } => events.lock().unwrap().1 = Some(error.clone()),
                RoomEvent::ApprovalRequested { request, .. } => {
                    if let Err(why) = self.runner_service.lock().unwrap().waiting(
                        room,
                        &key,
                        Some((request.clone(), RunnerReason::Approval)),
                    ) {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(None);
                    }
                    self.runner_changed(room);
                }
                RoomEvent::QuestionRequested { request, .. } => {
                    if let Err(why) = self.runner_service.lock().unwrap().waiting(
                        room,
                        &key,
                        Some((request.clone(), RunnerReason::Question)),
                    ) {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(None);
                    }
                    self.runner_changed(room);
                }
                RoomEvent::ApprovalResolved { .. } | RoomEvent::QuestionResolved { .. } => {
                    if let Err(why) = self
                        .runner_service
                        .lock()
                        .unwrap()
                        .waiting(room, &key, None)
                    {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(None);
                    }
                    self.runner_changed(room);
                }
                _ => {}
            }
            sink(event);
        };
        let run = handle.runtime.run(batch, &observed);
        tokio::pin!(run);
        tokio::select! {
            _ = &mut run => {},
            cancelled_at = self.runner_cancelled(room,&key) => {
                // Invalidators already canceled their own work before accepting
                // a human/replacement batch. Never stop that newer batch here.
                self.expire_runner_attempt(room, &handle, &key, worker, cancelled_at)
                    .await?;
                run.await;
            }
        }
        self.checkpoint_room(&handle, room).await?;
        if let Some(error) = error.lock().unwrap().clone() {
            return Err(error);
        }
        let reply = {
            let current = handle.room.lock().await;
            current
                .transcript()
                .iter()
                .skip(before)
                .rev()
                .find(
                    |m| matches!(&m.speaker, apex_core::Speaker::Bot(id) if id.as_str() == worker),
                )
                .map(|m| (m.seq, m.text.clone()))
        };
        let cost = events.lock().unwrap().0;
        let provider_error = events.lock().unwrap().1.clone();
        let (seq, mut text) = reply
            .map(|(seq, text)| (Some(seq), text))
            .unwrap_or((None, String::new()));
        if let Some(error) = provider_error {
            text = error;
        }
        if (reserved.kind == RunnerKind::Goal
            || reserved.worker_index + 1 == reserved.workers.len())
            && crate::runner::report::parse_report(&text).is_ok_and(|r| r.disposition == "done")
        {
            text = self
                .verify_runner_candidate(room, &handle, &reserved, &key, text, &observed)
                .await?;
        }
        let accepted = self.runner_service.lock().unwrap().finish_attempt(
            room,
            &key,
            &text,
            seq,
            cost,
            now(),
        )?;
        if accepted {
            let current = self.runner_service.lock().unwrap().state(room)?;
            if let Some(s) = current.clone().filter(|s| s.is_terminal()) {
                let summary=format!("{} finished · {} {} · {} calls · {}.\n{}\n{}",if s.kind==RunnerKind::Goal{"Goal"}else{"Loop"},s.usage.turns,if s.kind==RunnerKind::Goal{"turns"}else{"runs"},s.usage.invocations,if s.usage.unknown_cost_turns>0{"Cost unavailable".into()}else{s.usage.cost_micros.map(|c|format!("${:.2}",c as f64/1e6)).unwrap_or("Cost unavailable".into())},s.checkpoint.as_ref().map(|c|c.done.as_str()).unwrap_or(""),format!("Completion is reported evidence unless configured checks or a checker confirmed it. Review runner changes for attributable files. [Runner {} completed]",s.id));
                self.runner_note(room, &handle, &summary).await?;
            } else if let Some(s) = current
                .filter(|s| s.phase == RunnerPhase::Paused && s.reason == RunnerReason::Limit)
            {
                // The scheduler paused this run instead of finishing it. Say which
                // guard it was so the reply is a question, not a dead end.
                let note = check_in_note(&s);
                self.runner_note(room, &handle, &note).await?;
            }
            self.runner_changed(room);
        }
        self.room_event(room, RoomEvent::Idle);
        Ok(true)
    }
    async fn verify_runner_candidate(
        &self,
        room: &str,
        handle: &RoomHandle,
        snapshot: &RunnerSnapshot,
        key: &crate::runner::scheduler::RunnerAttemptKey,
        text: String,
        sink: &(dyn Fn(RoomEvent) + Send + Sync),
    ) -> Result<String, String> {
        use crate::runner::{
            checks::{prepare_check, VerificationResult},
            report::parse_report,
        };
        let mut report = parse_report(&text).map_err(|_| "Invalid candidate report")?;
        let worker =
            ParticipantId::new(&snapshot.workers[snapshot.worker_index % snapshot.workers.len()]);
        let access = handle
            .room
            .lock()
            .await
            .configs()
            .into_iter()
            .find(|p| p.id == worker)
            .ok_or("Worker removed")?
            .access;
        if !self.runner_current(room, key) {
            return Ok(text);
        }
        for check in &snapshot.checks {
            let action = apex_core::ProposedAction {
                kind: apex_core::ActionKind::Command,
                title: format!("Run goal check: {}", check.id),
                detail: serde_json::to_string(&check.argv).map_err(|e| e.to_string())?,
                expires_at: None,
                risky: false,
                every_time: false,
            };
            let allowed = match access {
                apex_core::Access::Full => true,
                apex_core::Access::Read => false,
                _ => {
                    tokio::select! {
                        decision=apex_core::decide_room_action(&handle.approvals,&worker,sink,action)=>decision.approved(),
                        _=self.runner_cancelled(room,key)=>false,
                    }
                }
            };
            let result = if !allowed {
                "Check requires command permission".into()
            } else {
                let cwd = handle
                    .context
                    .cwd
                    .as_deref()
                    .ok_or("Checks require a room folder")?;
                crate::project_process::prepare(&self.paths.data).await?;
                check.validate()?;
                let program = crate::agents::CheckProgram::find(&check.argv[0]).await?;
                let gate = self.runner_gate(room);
                let guard = gate.lock().await;
                let prepared = {
                    // Synchronous launch and Stop's state invalidation share this
                    // lock; after Stop is accepted no stale command can spawn.
                    let service = self.runner_service.lock().unwrap();
                    if !service.state(room)?.is_some_and(|s| {
                        s.id == key.runner_id
                            && s.generation == key.generation
                            && s.in_flight.as_deref() == Some(key.attempt_id.as_str())
                            && !s.is_terminal()
                            && now() < s.deadline_at
                    }) {
                        return Ok(text);
                    }
                    prepare_check(
                        &self.paths.data,
                        check,
                        &program,
                        cwd,
                        &self.paths.data.join("runner-processes"),
                    )?
                };
                drop(guard);
                match prepared
                    .finish(async {
                        self.runner_cancelled(room, key).await;
                    })
                    .await?
                {
                    VerificationResult::Passed { output } => {
                        self.runner_service.lock().unwrap().record_check(
                            room,
                            key,
                            &check.id,
                            true,
                            &format!("Exit 0. {}", output),
                        )?;
                        continue;
                    }
                    VerificationResult::Failed { exit, output } => {
                        format!("Check {} failed (exit {}): {}", check.id, exit, output)
                    }
                    _ => format!("Check {} timed out or was cancelled", check.id),
                }
            };
            self.runner_service
                .lock()
                .unwrap()
                .record_check(room, key, &check.id, false, &result)?;
            report.disposition = "blocked".into();
            report.blocker = Some(result.chars().take(2000).collect());
            break;
        }
        if report.disposition == "done" {
            if let Some(checker) = &snapshot.checker {
                let eligible =
                    self.runner_service
                        .lock()
                        .unwrap()
                        .reserve_checker(room, key, now())?;
                if !eligible {
                    report.disposition = "blocked".into();
                    report.blocker = Some("Checker invocation limit reached".into());
                } else {
                    crate::project_process::prepare(&self.paths.data).await?;
                    let gate = self.runner_gate(room);
                    let guard = gate.lock().await;
                    if !self.runner_current(room, key) {
                        return Ok(text);
                    }
                    let batch = match handle
                        .runtime
                        .begin_turn(vec![ParticipantId::new(checker)], Some(0))
                        .await
                    {
                        Ok(batch) => batch,
                        Err(_) => {
                            if self.runner_current(room, key) {
                                self.runner_service.lock().unwrap().pause_reason(
                                    room,
                                    RunnerReason::Configuration,
                                    now(),
                                )?;
                                self.runner_changed(room);
                            }
                            return Ok(text);
                        }
                    };
                    let batch=batch.with_runner_context(format!("{}\nYou are the read-only checker. Evaluate the previous worker's claim against the objective and criteria. Return done only with evidence that all criteria are met; otherwise blocked. You cannot change files or run write actions.",runner_context(snapshot)),true);
                    if !self.runner_current(room, key) {
                        drop(batch);
                        return Ok(text);
                    }
                    drop(guard);
                    let before = handle.room.lock().await.transcript().len();
                    let run = handle.runtime.run(batch, sink);
                    tokio::pin!(run);
                    tokio::select! {_= &mut run=>{},cancelled_at=self.runner_cancelled(room,key)=>{self.expire_runner_attempt(room,handle,key,checker,cancelled_at).await?;run.await;}}
                    let reply = {
                        let r = handle.room.lock().await;
                        r.transcript().iter().skip(before).rev().find(|m|matches!(&m.speaker,apex_core::Speaker::Bot(id) if id.as_str()==checker)).map(|m|m.text.clone()).unwrap_or_default()
                    };
                    if !parse_report(&reply).is_ok_and(|r| {
                        r.disposition == "done"
                            && !r.criteria.is_empty()
                            && r.criteria
                                .iter()
                                .all(|c| c.status == "done" && !c.evidence.is_empty())
                    }) {
                        report.disposition = "blocked".into();
                        report.blocker = Some(
                            "The checker did not confirm completion. Review its reply.".into(),
                        );
                    }
                }
            }
        }
        Ok(format!(
            "{}\n```apex-runner\n{}\n```",
            text.split("```apex-runner").next().unwrap_or(""),
            serde_json::to_string(&report).map_err(|e| e.to_string())?
        ))
    }

    async fn expire_runner_attempt(
        &self,
        room: &str,
        handle: &RoomHandle,
        key: &crate::runner::scheduler::RunnerAttemptKey,
        worker: &str,
        time: u64,
    ) -> Result<(), String> {
        let paused = {
            let service = self.runner_service.lock().unwrap();
            let current = service.state(room)?;
            if current.as_ref().is_some_and(|s| {
                s.id == key.runner_id
                    && s.generation == key.generation
                    && s.in_flight.as_deref() == Some(key.attempt_id.as_str())
                    && !s.is_terminal()
                    && time >= s.deadline_at
            }) {
                // A run that outlived its check-in window is a soft pause, not a
                // failed run: resume extends the window.
                service.pause_limit(room, time)?;
                handle.runtime.stop(Some(&ParticipantId::new(worker)));
                handle.approvals.reject_for(&ParticipantId::new(worker));
                service.state(room)?
            } else {
                None
            }
        };
        if let Some(snapshot) = paused {
            self.runner_note(room, handle, &check_in_note(&snapshot))
                .await?;
            self.runner_changed(room);
        }
        Ok(())
    }

    fn runner_current(&self, room: &str, key: &crate::runner::scheduler::RunnerAttemptKey) -> bool {
        self.runner_service
            .lock()
            .unwrap()
            .state(room)
            .ok()
            .flatten()
            .is_some_and(|s| {
                s.id == key.runner_id
                    && s.generation == key.generation
                    && s.in_flight.as_deref() == Some(key.attempt_id.as_str())
                    && !s.is_terminal()
                    && now() < s.deadline_at
            })
    }

    async fn runner_cancelled(
        &self,
        room: &str,
        key: &crate::runner::scheduler::RunnerAttemptKey,
    ) -> u64 {
        let anchor = (now(), Instant::now());
        loop {
            let time = now().max(
                anchor
                    .0
                    .saturating_add(anchor.1.elapsed().as_millis() as u64),
            );
            let valid = self
                .runner_service
                .lock()
                .unwrap()
                .state(room)
                .ok()
                .flatten()
                .is_some_and(|s| {
                    s.id == key.runner_id
                        && s.generation == key.generation
                        && s.in_flight.as_deref() == Some(key.attempt_id.as_str())
                        && !s.is_terminal()
                        && time < s.deadline_at
                });
            if !valid {
                return time;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }
}

/// `10m`, `2h`, `45s`: the interval as it is spoken, not as it is stored.
pub(crate) fn human_interval(seconds: u64) -> String {
    if seconds % 3600 == 0 {
        format!("{}h", seconds / 3600)
    } else if seconds % 60 == 0 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}s", seconds)
    }
}

/// The quiet line a soft check-in leaves in the thread. Hard caps name the
/// number to raise so the reply is actionable.
pub(crate) fn check_in_note(s: &RunnerSnapshot) -> String {
    let what = if s.kind == RunnerKind::Goal {
        "goal"
    } else {
        "loop"
    };
    if s.limit_kind.is_some_and(|k| k.is_hard()) {
        let cap = if s.limit_kind == Some(RunnerLimitKind::Cost) {
            s.limits
                .max_cost_micros
                .map(|c| format!("${:.2}", c as f64 / 1e6))
                .unwrap_or_default()
        } else {
            format!("{} calls", s.limits.max_invocations.unwrap_or(0))
        };
        return format!(
            "Paused at the {cap} guard after {} {}. Resume needs a higher cap. [Runner {} paused]",
            s.usage.turns,
            if s.kind == RunnerKind::Goal {
                "turns"
            } else {
                "runs"
            },
            s.id
        );
    }
    let why = if s.limits.max_turns.is_some_and(|cap| s.window_turns >= cap) {
        format!(
            "{} {} in",
            s.window_turns,
            if s.kind == RunnerKind::Goal {
                "turns"
            } else {
                "runs"
            }
        )
    } else {
        format!("{} minutes in", s.limits.lifetime_ms / 60_000)
    };
    let again = if s.check_in_count > 1 {
        format!(" (check-in {})", s.check_in_count)
    } else {
        String::new()
    };
    format!("Still working on the {what} after {why}{again}. Keep going, or end it and I'll summarize. [Runner {} checked in]", s.id)
}

fn runner_context(s: &RunnerSnapshot) -> String {
    format!("You are working on a bounded {} owned by Deck. Objective: {}\nLatest checkpoint: {}\nWork on the next concrete step. Do not start another autonomous runner or prompt other bots. Respect the room's permissions and the user's instructions. End your final reply with exactly one top-level fenced apex-runner JSON report, version 1. Required fields: version (1), disposition (working|done|blocked), done (string), next (string), blocker (string or null), criteria (array of {{id, status (pending|done|failed), evidence (string array)}}). Use real evidence; completion without independent checks is reported completion only. Example:\n```apex-runner\n{{\"version\":1,\"disposition\":\"working\",\"done\":\"one concrete result\",\"next\":\"next step\",\"blocker\":null,\"criteria\":[{{\"id\":\"objective\",\"status\":\"pending\",\"evidence\":[]}}]}}\n```", if s.kind == RunnerKind::Goal { "goal" } else { "loop run" }, s.objective.as_deref().or(s.prompt.as_deref()).unwrap_or(""), serde_json::to_string(&s.checkpoint).unwrap_or_default())
}

#[cfg(test)]
mod maintenance_tests {
    use super::*;

    #[tokio::test]
    async fn maintenance_defers_runner_ticks_and_detects_sleeping_workers() {
        let data = std::env::temp_dir().join(format!(
            "apex-runner-maintenance-{}-{}",
            std::process::id(),
            now()
        ));
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        let stamp = crate::maintenance::now_ms();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if host
                    .maintenance
                    .try_begin("test-lease".into(), stamp + 60_000, stamp, || Ok(()))
                    .is_ok()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("maintenance should acquire once startup finishes");
        // A missing room would return false normally. A sealed tick must defer
        // before reading or changing any runner state.
        assert!(host.runner_tick("missing", now()).await.unwrap());
        host.maintenance.cancel("test-lease").unwrap();
        assert!(!host.runner_tick("missing", now()).await.unwrap());
        host.runner_workers
            .lock()
            .unwrap()
            .insert("sleeping-loop".into());
        assert!(host
            .maintenance_blockers()
            .unwrap_err()
            .contains("goal or loop"));
        host.runner_workers.lock().unwrap().clear();
        assert!(host.maintenance_blockers().is_ok());
        host.shutdown();
        drop(host);
        std::fs::remove_dir_all(data).unwrap();
    }
}

#[cfg(test)]
mod checker_tests {
    use super::*;
    use crate::runner::scheduler::RunnerWake;

    /// #162: a checker that left the room before verification is a
    /// configuration change, not a storage failure.
    #[tokio::test]
    async fn a_checker_missing_at_verify_time_pauses_the_run_for_configuration() {
        use apex_core::Participant;
        let data = std::env::temp_dir().join(format!(
            "apex-runner-missing-checker-{}-{}",
            std::process::id(),
            now()
        ));
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        let worker = apex_core::testing::ScriptedParticipant::new("w", &[])
            .config()
            .clone();
        // The checker "c" is not in the room, as after an idle-time removal
        // race or a saved-state edit.
        host.room_create("r".into(), vec![worker], RoomOptions::default(), None)
            .unwrap();
        let started = now();
        let (reserved, key) = {
            let service = host.runner_service.lock().unwrap();
            service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Goal,
                            objective: Some("Check the result".into()),
                            prompt: None,
                            interval_seconds: None,
                            workers: vec!["w".into()],
                            checker: Some("c".into()),
                            limits: RunnerLimits::default_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap();
            let dispatch = service
                .reconcile("r", RunnerWake::Timer, started)
                .unwrap()
                .unwrap();
            (
                service.reserve_dispatch(&dispatch, started).unwrap(),
                dispatch.key,
            )
        };
        let handle = host.handle("r").unwrap();
        let text = "Finished.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"all of it\",\"next\":\"nothing\",\"blocker\":null,\"criteria\":[{\"id\":\"objective\",\"status\":\"done\",\"evidence\":[\"tested\"]}]}\n```".to_string();
        assert!(crate::runner::report::parse_report(&text).is_ok_and(|r| r.disposition == "done"));
        let sink = |_: RoomEvent| {};
        let verified = host
            .verify_runner_candidate("r", &handle, &reserved, &key, text.clone(), &sink)
            .await;
        assert!(
            verified.is_ok(),
            "a missing checker must not surface as a runner (Storage) failure: {verified:?}"
        );
        let state = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(state.phase, RunnerPhase::Paused);
        assert_eq!(state.reason, RunnerReason::Configuration);
        assert!(state.in_flight.is_none());
        // The unverified "done" can no longer complete the run.
        assert!(!host
            .runner_service
            .lock()
            .unwrap()
            .finish_attempt("r", &key, &verified.unwrap(), None, None, now())
            .unwrap());
        assert_eq!(
            host.runner_service
                .lock()
                .unwrap()
                .state("r")
                .unwrap()
                .unwrap()
                .phase,
            RunnerPhase::Paused
        );
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::runner::scheduler::RunnerWake;
    use apex_core::Participant;

    fn test_host(name: &str) -> (std::path::PathBuf, Arc<Host>, u64) {
        let started = now();
        let data = std::env::temp_dir().join(format!(
            "apex-runner-review-{name}-{}-{}",
            std::process::id(),
            started
        ));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        let worker = apex_core::testing::ScriptedParticipant::new("w", &[])
            .config()
            .clone();
        host.room_create("r".into(), vec![worker], RoomOptions::default(), None)
            .unwrap();
        (data, host, started)
    }

    #[tokio::test]
    async fn paused_runner_past_deadline_does_not_reject_unrelated_approvals_or_note() {
        let (data, host, started) = test_host("paused-deadline");
        let start = {
            let service = host.runner_service.lock().unwrap();
            match service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Goal,
                            objective: Some("Check".into()),
                            prompt: None,
                            interval_seconds: None,
                            workers: vec!["w".into()],
                            checker: None,
                            limits: RunnerLimits::default_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap()
            {
                RunnerMutation::Applied(s) => s,
                other => panic!("start failed: {other:?}"),
            }
        };
        let paused = match host
            .runner_service
            .lock()
            .unwrap()
            .action(
                RunnerActionInput {
                    id: "r".into(),
                    runner_id: start.id.clone(),
                    expected_revision: start.revision,
                    request_id: "pause".into(),
                    action: RunnerActionPayload {
                        action: "pause".into(),
                        interval_seconds: None,
                        limits: None,
                    },
                },
                started + 100,
            )
            .unwrap()
        {
            RunnerMutation::Applied(s) => s,
            other => panic!("pause failed: {other:?}"),
        };
        assert_eq!(paused.phase, RunnerPhase::Paused);
        assert_eq!(paused.reason, RunnerReason::Human);

        let handle = host.handle("r").unwrap();
        let (req_id, rx) = handle.approvals.open_for(ParticipantId::new("w"));
        // Tick well past the runner's deadline while it is paused.
        let keep_going = host
            .runner_tick("r", paused.deadline_at + 60_000)
            .await
            .unwrap();
        assert!(keep_going);
        let after = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(after.phase, RunnerPhase::Paused);
        assert_eq!(after.reason, RunnerReason::Human);
        assert_eq!(after.limit_kind, None);
        assert_eq!(
            handle.approvals.waiting(),
            1,
            "unrelated pending approval must remain open"
        );
        assert!(
            handle
                .room
                .lock()
                .await
                .transcript()
                .iter()
                .all(|m| !m.text.contains("checked in") && !m.text.contains("guard")),
            "paused runner must not post a check-in note"
        );
        assert!(handle
            .approvals
            .resolve(&req_id, apex_core::Decision::Approve));
        let _ = rx.await;
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn expire_runner_attempt_posts_one_check_in_note() {
        let (data, host, started) = test_host("expire-note");
        let (reserved, key) = {
            let service = host.runner_service.lock().unwrap();
            service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Goal,
                            objective: Some("Check".into()),
                            prompt: None,
                            interval_seconds: None,
                            workers: vec!["w".into()],
                            checker: None,
                            limits: RunnerLimits::default_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap();
            let dispatch = service
                .reconcile("r", RunnerWake::Timer, started)
                .unwrap()
                .unwrap();
            (
                service.reserve_dispatch(&dispatch, started).unwrap(),
                dispatch.key,
            )
        };
        let handle = host.handle("r").unwrap();
        let past = reserved.deadline_at + 1_000;
        host.expire_runner_attempt("r", &handle, &key, "w", past)
            .await
            .unwrap();
        // Calling again must be a no-op and must not duplicate the note.
        host.expire_runner_attempt("r", &handle, &key, "w", past + 1_000)
            .await
            .unwrap();
        let state = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(state.phase, RunnerPhase::Paused);
        assert_eq!(state.reason, RunnerReason::Limit);
        let notes: Vec<_> = handle
            .room
            .lock()
            .await
            .transcript()
            .iter()
            .filter(|m| m.text.contains("checked in"))
            .map(|m| m.text.clone())
            .collect();
        assert_eq!(notes.len(), 1, "expected exactly one check-in note: {notes:?}");
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn update_interval_on_limit_paused_loop_does_not_duplicate_note() {
        let (data, host, started) = test_host("interval-no-dup");
        let start = {
            let service = host.runner_service.lock().unwrap();
            match service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Loop,
                            objective: None,
                            prompt: Some("Watch CI".into()),
                            interval_seconds: Some(600),
                            workers: vec!["w".into()],
                            checker: None,
                            limits: RunnerLimits::default_loop_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap()
            {
                RunnerMutation::Applied(s) => s,
                other => panic!("start failed: {other:?}"),
            }
        };
        // Trigger a limit pause via runner_tick past the loop deadline.
        host.runner_tick("r", start.deadline_at + 1_000)
            .await
            .unwrap();
        let paused = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(paused.phase, RunnerPhase::Paused);
        assert_eq!(paused.reason, RunnerReason::Limit);

        // Editing the interval while limit-paused must not post a second note.
        host.room_runner_action(RunnerActionInput {
            id: "r".into(),
            runner_id: paused.id.clone(),
            expected_revision: paused.revision,
            request_id: "edit-interval".into(),
            action: RunnerActionPayload {
                action: "update_interval".into(),
                interval_seconds: Some(120),
                limits: None,
            },
        })
        .await
        .unwrap();

        let handle = host.handle("r").unwrap();
        let notes: Vec<_> = handle
            .room
            .lock()
            .await
            .transcript()
            .iter()
            .filter(|m| m.text.contains("checked in"))
            .map(|m| m.text.clone())
            .collect();
        assert_eq!(
            notes.len(),
            1,
            "update_interval must not duplicate the check-in note: {notes:?}"
        );
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn ending_paused_runner_preserves_unrelated_approval() {
        let (data, host, started) = test_host("end-paused-approval");
        let start = {
            let service = host.runner_service.lock().unwrap();
            match service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Goal,
                            objective: Some("Finish work".into()),
                            prompt: None,
                            interval_seconds: None,
                            workers: vec!["w".into()],
                            checker: None,
                            limits: RunnerLimits::default_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap()
            {
                RunnerMutation::Applied(s) => s,
                other => panic!("start failed: {other:?}"),
            }
        };
        let paused = match host
            .runner_service
            .lock()
            .unwrap()
            .action(
                RunnerActionInput {
                    id: "r".into(),
                    runner_id: start.id.clone(),
                    expected_revision: start.revision,
                    request_id: "pause".into(),
                    action: RunnerActionPayload {
                        action: "pause".into(),
                        interval_seconds: None,
                        limits: None,
                    },
                },
                started + 100,
            )
            .unwrap()
        {
            RunnerMutation::Applied(s) => s,
            other => panic!("pause failed: {other:?}"),
        };
        assert_eq!(paused.phase, RunnerPhase::Paused);
        assert!(paused.in_flight.is_none());

        let handle = host.handle("r").unwrap();
        let (req_id, rx) = handle.approvals.open_for(ParticipantId::new("w"));

        host.room_runner_action(RunnerActionInput {
            id: "r".into(),
            runner_id: paused.id.clone(),
            expected_revision: paused.revision,
            request_id: "end".into(),
            action: RunnerActionPayload {
                action: "end".into(),
                interval_seconds: None,
                limits: None,
            },
        })
        .await
        .unwrap();

        let after = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(after.phase, RunnerPhase::Ended);
        assert_eq!(
            handle.approvals.waiting(),
            1,
            "ending a paused runner must not reject an unrelated pending approval"
        );
        assert!(handle
            .approvals
            .resolve(&req_id, apex_core::Decision::Approve));
        let _ = rx.await;
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn ending_runner_after_yield_to_human_preserves_unrelated_approval() {
        let (data, host, started) = test_host("end-after-yield-approval");
        let start = {
            let service = host.runner_service.lock().unwrap();
            match service
                .start(
                    RunnerStartInput {
                        id: "r".into(),
                        request_id: "start".into(),
                        expected_room_revision: None,
                        runner: RunnerStartPayload {
                            schema_version: 1,
                            kind: RunnerKind::Goal,
                            objective: Some("Finish work".into()),
                            prompt: None,
                            interval_seconds: None,
                            workers: vec!["w".into()],
                            checker: None,
                            limits: RunnerLimits::default_limits(),
                            checks: vec![],
                        },
                    },
                    started,
                )
                .unwrap()
            {
                RunnerMutation::Applied(s) => s,
                other => panic!("start failed: {other:?}"),
            }
        };
        let dispatched = {
            let service = host.runner_service.lock().unwrap();
            let dispatch = service
                .reconcile("r", RunnerWake::Timer, started)
                .unwrap()
                .unwrap();
            service.reserve_dispatch(&dispatch, started).unwrap()
        };
        assert!(dispatched.in_flight.is_some());

        let outcome = host
            .runner_service
            .lock()
            .unwrap()
            .yield_to_human("r")
            .unwrap();
        assert!(outcome.interrupted);
        assert!(outcome.awaiting.is_none());

        let after_yield = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(after_yield.phase, RunnerPhase::Running);
        assert!(after_yield.in_flight.is_none());

        let handle = host.handle("r").unwrap();
        let (req_id, rx) = handle.approvals.open_for(ParticipantId::new("w"));

        host.room_runner_action(RunnerActionInput {
            id: "r".into(),
            runner_id: start.id.clone(),
            expected_revision: after_yield.revision,
            request_id: "end".into(),
            action: RunnerActionPayload {
                action: "end".into(),
                interval_seconds: None,
                limits: None,
            },
        })
        .await
        .unwrap();

        let after = host
            .runner_service
            .lock()
            .unwrap()
            .state("r")
            .unwrap()
            .unwrap();
        assert_eq!(after.phase, RunnerPhase::Ended);
        assert_eq!(
            handle.approvals.waiting(),
            1,
            "ending a runner after yield_to_human must not reject an unrelated pending approval"
        );
        assert!(handle
            .approvals
            .resolve(&req_id, apex_core::Decision::Approve));
        let _ = rx.await;
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}
