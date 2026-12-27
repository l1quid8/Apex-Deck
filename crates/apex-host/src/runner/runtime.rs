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

    pub(crate) fn stop_runner_participants(
        &self,
        handle: &RoomHandle,
        snapshot: &RunnerSnapshot,
    ) {
        for worker in &snapshot.workers {
            handle.runtime.stop(Some(&ParticipantId::new(worker)));
        }
        if let Some(checker) = &snapshot.checker {
            handle.runtime.stop(Some(&ParticipantId::new(checker)));
        }
    }

    pub(crate) fn reject_runner_approvals(
        &self,
        handle: &RoomHandle,
        snapshot: &RunnerSnapshot,
        pending_request_ids: &[String],
    ) {
        if let Some(request) = &snapshot.pending_request_id {
            handle
                .approvals
                .resolve(request, apex_core::Decision::Reject);
            handle.approvals.withdraw(request);
        }
        for request in pending_request_ids {
            handle
                .approvals
                .resolve(request, apex_core::Decision::Reject);
            handle.approvals.withdraw(request);
        }
        for worker in &snapshot.workers {
            handle.approvals.reject_for(&ParticipantId::new(worker));
        }
        if let Some(checker) = &snapshot.checker {
            handle.approvals.reject_for(&ParticipantId::new(checker));
        }
    }

    /// Yield an active runner only when a human post actually targets one of
    /// its participants (workers or checker). Messaging another agent or a
    /// newly created copy leaves the runner running uninterrupted.
    pub(crate) fn yield_runner_for_targets(
        &self,
        room: &str,
        handle: &RoomHandle,
        recipients: &[ParticipantId],
    ) -> Result<(), String> {
        let active = {
            let service = self.runner_service.lock().unwrap();
            if !service.is_available() {
                return Ok(());
            }
            service.state(room)?
        };
        let Some(state) = active.filter(|s| {
            matches!(
                s.phase,
                RunnerPhase::Running | RunnerPhase::Scheduled | RunnerPhase::Waiting
            )
        }) else {
            return Ok(());
        };
        let targets_runner = recipients.is_empty()
            || recipients.iter().any(|target| {
                state.workers.iter().any(|w| w == target.as_str())
                    || state.checker.as_deref() == Some(target.as_str())
            });
        if !targets_runner {
            return Ok(());
        }
        let yielded = self.runner_service.lock().unwrap().yield_to_human(room)?;
        if yielded.interrupted {
            self.stop_runner_participants(handle, &state);
        }
        for request in &yielded.awaiting_all {
            handle.approvals.withdraw(request);
        }
        self.runner_changed(room);
        Ok(())
    }

    fn invalidate_runner(&self, room: &str, stop_turn: bool) -> Result<(), String> {
        let service = self.runner_service.lock().unwrap();
        if !service.is_available() {
            return Ok(());
        }
        let current = service.state(room)?;
        let pending_waits = service.pending_wait_ids(room);
        let running = current
            .as_ref()
            .filter(|s| !s.is_terminal() && s.in_flight.is_some());
        service.invalidate(room, now())?;
        if let (Some(snapshot), true) = (running, stop_turn) {
            if let Ok(handle) = self.handle(room) {
                self.stop_runner_participants(&handle, snapshot);
                self.reject_runner_approvals(&handle, snapshot, &pending_waits);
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
                let pending_waits = self.runner_service.lock().unwrap().pending_wait_ids(room);
                self.runner_service
                    .lock()
                    .unwrap()
                    .pause_limit(room, time)?;
                if was_in_flight {
                    if let Ok(handle) = self.handle(room) {
                        self.stop_runner_participants(&handle, &snapshot);
                        self.reject_runner_approvals(&handle, &snapshot, &pending_waits);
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
            let pending_waits = self.runner_service.lock().unwrap().pending_wait_ids(room);
            if !handle.has_pending_human_waits_for_runner(&snapshot, &pending_waits) {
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
        let next_worker = (!snapshot.workers.is_empty())
            .then(|| ParticipantId::new(&snapshot.workers[snapshot.worker_index % snapshot.workers.len()]));
        let pending_waits = self.runner_service.lock().unwrap().pending_wait_ids(room);
        if handle.checkout_action.try_write().is_err()
            || next_worker
                .as_ref()
                .is_some_and(|w| handle.runtime.participant_slot_busy(w))
            || handle.has_pending_human_waits_for_runner(&snapshot, &pending_waits)
        {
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
        let mut batch = handle
            .runtime
            .begin_turn(vec![ParticipantId::new(worker)], Some(0))
            .await?
            .with_runner_context(context, false);
        if reserved.kind == RunnerKind::Goal {
            batch = batch.with_runner_delegation();
        }
        let assigned_workers = batch.assigned_workers_handle();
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
        let mentioned: Mutex<Vec<ParticipantId>> = Mutex::new(Vec::new());
        let error = Mutex::new(None);
        let sink = self.turn_sink(room, &handle, &error);
        let key = dispatch.key.clone();
        let worker_id = ParticipantId::new(worker);
        let is_goal = reserved.kind == RunnerKind::Goal;
        let observed = |event: RoomEvent| {
            if is_goal {
                if let RoomEvent::HopLimitReached { next, .. } = &event {
                    let mut list = mentioned.lock().unwrap();
                    for id in next {
                        if !list.contains(id) {
                            list.push(id.clone());
                        }
                    }
                    return;
                }
            }
            match &event {
                RoomEvent::Changed { change, .. } => {
                    if let Err(why) =
                        self.runner_service
                            .lock()
                            .unwrap()
                            .note_change(room, &key, &change.path)
                    {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(Some(&worker_id));
                    }
                }
                RoomEvent::Usage {
                    id, cost_micros, ..
                } => {
                    if id == &worker_id {
                        events.lock().unwrap().0 = *cost_micros;
                    }
                    if let Err(why) = self.runner_service.lock().unwrap().record_usage(
                        room,
                        &key,
                        id.as_str(),
                        *cost_micros,
                    ) {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(Some(&worker_id));
                    }
                }
                RoomEvent::Failed { id, error } => {
                    if id == &worker_id {
                        events.lock().unwrap().1 = Some(error.clone());
                    }
                }
                RoomEvent::ApprovalRequested { request, .. } => {
                    if let Err(why) = self.runner_service.lock().unwrap().waiting(
                        room,
                        &key,
                        Some((request.clone(), RunnerReason::Approval)),
                    ) {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(Some(&worker_id));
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
                        handle.runtime.stop(Some(&worker_id));
                    }
                    self.runner_changed(room);
                }
                RoomEvent::ApprovalResolved { request, .. }
                | RoomEvent::QuestionResolved { request, .. } => {
                    if let Err(why) = self
                        .runner_service
                        .lock()
                        .unwrap()
                        .resolve_waiting(room, &key, request)
                    {
                        *error.lock().unwrap() = Some(why);
                        handle.runtime.stop(Some(&worker_id));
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
                handle.runtime.stop_assigned(&assigned_workers);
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
        } else if is_goal
            && crate::runner::report::parse_report(&text)
                .is_ok_and(|r| r.disposition == "working")
        {
            let candidates = std::mem::take(&mut *mentioned.lock().unwrap());
            if !candidates.is_empty() && !handle.plan.load(Ordering::SeqCst) {
                let gate = self.runner_gate(room);
                let helper_guard = gate.lock().await;
                let mut helpers = if self.runner_current(room, &key)
                    && !handle.plan.load(Ordering::SeqCst)
                {
                    let current = handle.room.lock().await;
                    if current.options().max_bot_hops == Some(0) {
                        Vec::new()
                    } else {
                        candidates
                            .into_iter()
                            .filter(|id| {
                                id != &worker_id
                                    && current.configs().iter().any(|p| &p.id == id)
                                    && current.participant_holds().get(id).is_none()
                            })
                            .collect()
                    }
                } else {
                    Vec::new()
                };
                let capacity = self
                    .runner_service
                    .lock()
                    .unwrap()
                    .state(room)?
                    .and_then(|s| {
                        let time = now();
                        if s.id != key.runner_id
                            || s.generation != key.generation
                            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
                            || s.is_terminal()
                            || time >= s.deadline_at
                            || s.spend_cap_reached()
                            || s.invocation_cap_reached()
                        {
                            return None;
                        }
                        Some(
                            s.limits
                                .max_invocations
                                .map(|cap| cap.saturating_sub(s.usage.invocations) as usize)
                                .unwrap_or(usize::MAX),
                        )
                    })
                    .unwrap_or(0);
                helpers.truncate(capacity);
                let started = if !helpers.is_empty() {
                    match handle.runtime.begin_turn(helpers.clone(), Some(0)).await {
                        Ok(helper_batch) => {
                            let reserved_rev = self
                                .runner_service
                                .lock()
                                .unwrap()
                                .reserve_helpers(
                                    room,
                                    &key,
                                    now(),
                                    helpers.len() as u32,
                                    true,
                                )?;
                            if let Some(reservation_rev) = reserved_rev {
                                self.runner_changed(room);
                                Some((helper_batch, reservation_rev))
                            } else {
                                drop(helper_batch);
                                None
                            }
                        }
                        Err(_) => None,
                    }
                } else {
                    None
                };
                drop(helper_guard);
                if let Some((helper_batch, reservation_rev)) = started {
                    let helper_cancel = helper_batch.cancel_handle();
                    let helper_error = Mutex::new(None);
                    let helper_sink = self.turn_sink(room, &handle, &helper_error);
                    let helper_observed = |event: RoomEvent| {
                        if matches!(event, RoomEvent::HopLimitReached { .. }) {
                            return;
                        }
                        match &event {
                            RoomEvent::Changed { change, .. } => {
                                if let Err(why) = self
                                    .runner_service
                                    .lock()
                                    .unwrap()
                                    .note_change(room, &key, &change.path)
                                {
                                    *helper_error.lock().unwrap() = Some(why);
                                    helper_cancel.store(true, Ordering::SeqCst);
                                }
                            }
                            RoomEvent::Usage {
                                id, cost_micros, ..
                            } if helpers.contains(id) => {
                                let label = format!("helper:{reservation_rev}:{}", id.as_str());
                                if let Err(why) = self
                                    .runner_service
                                    .lock()
                                    .unwrap()
                                    .record_usage(room, &key, &label, *cost_micros)
                                {
                                    *helper_error.lock().unwrap() = Some(why);
                                    helper_cancel.store(true, Ordering::SeqCst);
                                }
                            }
                            RoomEvent::ApprovalRequested { request, .. } => {
                                if let Err(why) = self.runner_service.lock().unwrap().waiting(
                                    room,
                                    &key,
                                    Some((request.clone(), RunnerReason::Approval)),
                                ) {
                                    *helper_error.lock().unwrap() = Some(why);
                                    helper_cancel.store(true, Ordering::SeqCst);
                                }
                                self.runner_changed(room);
                            }
                            RoomEvent::QuestionRequested { request, .. } => {
                                if let Err(why) = self.runner_service.lock().unwrap().waiting(
                                    room,
                                    &key,
                                    Some((request.clone(), RunnerReason::Question)),
                                ) {
                                    *helper_error.lock().unwrap() = Some(why);
                                    helper_cancel.store(true, Ordering::SeqCst);
                                }
                                self.runner_changed(room);
                            }
                            RoomEvent::ApprovalResolved { request, .. }
                            | RoomEvent::QuestionResolved { request, .. } => {
                                if let Err(why) = self
                                    .runner_service
                                    .lock()
                                    .unwrap()
                                    .resolve_waiting(room, &key, request)
                                {
                                    *helper_error.lock().unwrap() = Some(why);
                                    helper_cancel.store(true, Ordering::SeqCst);
                                }
                                self.runner_changed(room);
                            }
                            _ => {}
                        }
                        helper_sink(event);
                    };
                    let helper_run = handle.runtime.run(helper_batch, &helper_observed);
                    tokio::pin!(helper_run);
                    tokio::select! {
                        _ = &mut helper_run => {},
                        cancelled_at = self.runner_cancelled(room, &key) => {
                            self.expire_runner_attempt(room, &handle, &key, worker, cancelled_at)
                                .await?;
                            helper_cancel.store(true, Ordering::SeqCst);
                            helper_run.await;
                        }
                    }
                    self.checkpoint_room(&handle, room).await?;
                    let helper_err = helper_error.lock().unwrap().clone();
                    if let Some(error) = helper_err {
                        return Err(error);
                    }
                }
            }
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
        if !handle.runtime.busy() {
            self.room_event(room, RoomEvent::Idle);
        }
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
                    if let Err(err) = crate::project_process::prepare(&self.paths.data).await {
                        let _ = self
                            .runner_service
                            .lock()
                            .unwrap()
                            .release_helper(room, key, 1, true);
                        return Err(err);
                    }
                    let gate = self.runner_gate(room);
                    let guard = gate.lock().await;
                    if !self.runner_current(room, key) {
                        let _ = self
                            .runner_service
                            .lock()
                            .unwrap()
                            .release_helper(room, key, 1, true);
                        return Ok(text);
                    }
                    let batch = match handle
                        .runtime
                        .begin_turn(vec![ParticipantId::new(checker)], Some(0))
                        .await
                    {
                        Ok(batch) => batch,
                        Err(_) => {
                            let _ = self
                                .runner_service
                                .lock()
                                .unwrap()
                                .release_helper(room, key, 1, true);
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
                        let _ = self
                            .runner_service
                            .lock()
                            .unwrap()
                            .release_helper(room, key, 1, true);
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

    pub(crate) fn runner_current(
        &self,
        room: &str,
        key: &crate::runner::scheduler::RunnerAttemptKey,
    ) -> bool {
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
    let collab = if s.kind == RunnerKind::Goal {
        "Do not start another autonomous runner. You may collaborate with other agents in this thread to assist with the goal: use the turn's task delegate command (when available) to assign parallel work, or mention a teammate with @handle while disposition is \"working\" so they reply before your next turn."
    } else {
        "Do not start another autonomous runner or prompt other bots."
    };
    format!("You are working on a bounded {} owned by Deck. Objective: {}\nLatest checkpoint: {}\nWork on the next concrete step. {} Respect the room's permissions and the user's instructions. End your final reply with exactly one top-level fenced apex-runner JSON report, version 1. Required fields: version (1), disposition (working|done|blocked), done (string), next (string), blocker (string or null), criteria (array of {{id, status (pending|done|failed), evidence (string array)}}). Use real evidence; completion without independent checks is reported completion only. Example:\n```apex-runner\n{{\"version\":1,\"disposition\":\"working\",\"done\":\"one concrete result\",\"next\":\"next step\",\"blocker\":null,\"criteria\":[{{\"id\":\"objective\",\"status\":\"pending\",\"evidence\":[]}}]}}\n```", if s.kind == RunnerKind::Goal { "goal" } else { "loop run" }, s.objective.as_deref().or(s.prompt.as_deref()).unwrap_or(""), serde_json::to_string(&s.checkpoint).unwrap_or_default(), collab)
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

    struct DynamicParticipant {
        config: apex_core::ParticipantConfig,
        requests: Mutex<Vec<apex_core::TurnRequest>>,
        replies: Mutex<std::collections::VecDeque<String>>,
        on_start: Option<Arc<dyn Fn(&apex_core::TurnRequest) + Send + Sync>>,
        gate: Option<Arc<tokio::sync::Notify>>,
        cancelled: Arc<AtomicBool>,
    }

    #[async_trait::async_trait]
    impl apex_core::Participant for DynamicParticipant {
        fn config(&self) -> &apex_core::ParticipantConfig {
            &self.config
        }
        async fn respond(
            &self,
            request: apex_core::TurnRequest,
            _: apex_core::DeltaSink<'_>,
        ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
            if let Some(cb) = &self.on_start {
                cb(&request);
            }
            self.requests.lock().unwrap().push(request);
            if let Some(gate) = &self.gate {
                gate.notified().await;
            }
            let text = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| "ok".into());
            Ok(apex_core::Reply::text(text))
        }
        async fn cancel_active_turn(&self) -> Result<bool, String> {
            self.cancelled.store(true, Ordering::SeqCst);
            Ok(true)
        }
    }

    fn install_room(
        host: &Host,
        room_id: &str,
        participants: Vec<Arc<dyn apex_core::Participant>>,
    ) -> RoomHandle {
        let runtime = ConcurrentRoom::new(Room::new(participants, RoomOptions::default()));
        let room = runtime.room();
        let approvals = room.try_lock().unwrap().approvals_handle();
        let snapshot = room.try_lock().unwrap().snapshot();
        let saved = SavedRoom {
            snapshot,
            cwd: None,
            mounts: vec![],
        };
        let handle = RoomHandle {
            checkout_action: Arc::default(),
            recovery: Arc::default(),
            live: Arc::default(),
            observation_revision: Arc::default(),
            room,
            runtime,
            checkpoint: Arc::new(Mutex::new(saved)),
            legacy: None,
            deleted: Arc::new(AtomicBool::new(false)),
            journal: None,
            journal_hint: Arc::default(),
            stop: Arc::new(AtomicBool::new(false)),
            plan: Arc::new(AtomicBool::new(false)),
            plan_runs: Arc::default(),
            answers: Arc::new(AtomicBool::new(true)),
            approvals,
            context: BuildContext::default(),
            task_run_id: Arc::default(),
            task_error: Arc::default(),
        };
        host.rooms
            .lock()
            .unwrap()
            .insert(room_id.into(), handle.clone());
        handle
    }

    #[tokio::test]
    async fn goal_worker_can_use_other_agent_via_mention_and_continue_to_completion() {
        let (data, host, _) = test_host("goal-mention-helper");
        let turn1 = "Checking with @helper on auth.\n```apex-runner\n{\"version\":1,\"disposition\":\"working\",\"done\":\"Started review\",\"next\":\"Use @helper findings\",\"blocker\":null,\"criteria\":[{\"id\":\"auth\",\"status\":\"pending\",\"evidence\":[]}]}\n```";
        let turn2 = "Thanks @helper — all fixed.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"Verified auth with helper\",\"next\":\"\",\"blocker\":null,\"criteria\":[{\"id\":\"auth\",\"status\":\"done\",\"evidence\":[\"Helper confirmed auth.rs is clean\"]}]}\n```";
        let lead = Arc::new(apex_core::testing::ScriptedParticipant::new(
            "lead",
            &[turn1, turn2],
        ));
        let helper = Arc::new(apex_core::testing::ScriptedParticipant::new(
            "helper",
            &["auth.rs is clean and handles empty tokens."],
        ));
        let handle = install_room(&host, "goal-room", vec![lead.clone(), helper.clone()]);

        host.room_runner_start(RunnerStartInput {
            id: "goal-room".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Verify auth with teammate".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["lead".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-room")
                    .unwrap()
                    .is_some_and(|s| s.phase == RunnerPhase::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("goal should complete after helper replies");

        let lead_reqs = lead.requests();
        assert_eq!(lead_reqs.len(), 2);
        assert!(
            lead_reqs[0].system.contains("collaborate with other agents"),
            "goal prompt should allow collaborating with teammates: {}",
            lead_reqs[0].system
        );
        assert!(
            lead_reqs[1]
                .turns
                .iter()
                .any(|t| t.content.contains("auth.rs is clean")),
            "goal worker's second turn must see the helper's reply"
        );

        let helper_reqs = helper.requests();
        assert_eq!(
            helper_reqs.len(),
            1,
            "helper should run on working mention and NOT re-trigger on done mention"
        );
        assert!(
            !helper_reqs[0].system.contains("apex-runner"),
            "helper must not be given the goal's apex-runner instructions"
        );

        let state = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-room")
            .unwrap()
            .unwrap();
        assert_eq!(state.usage.turns, 2);
        assert_eq!(state.usage.invocations, 3);
        let transcript = handle.room.lock().await.transcript().to_vec();
        assert!(transcript
            .iter()
            .any(|m| m.text.contains("auth.rs is clean")));

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn goal_worker_can_delegate_mid_turn_via_task_delegate() {
        let (data, host, _) = test_host("goal-task-delegate");
        let turn1 = "Delegated edge-case audit.\n```apex-runner\n{\"version\":1,\"disposition\":\"working\",\"done\":\"Delegated audit\",\"next\":\"Review helper output\",\"blocker\":null,\"criteria\":[{\"id\":\"audit\",\"status\":\"pending\",\"evidence\":[]}]}\n```";
        let turn2 = "Incorporated audit.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"Completed audit\",\"next\":\"\",\"blocker\":null,\"criteria\":[{\"id\":\"audit\",\"status\":\"done\",\"evidence\":[\"Helper verified edge cases\"]}]}\n```";

        let mut lead_cfg = apex_core::testing::ScriptedParticipant::new("lead", &[])
            .config()
            .clone();
        lead_cfg.access = apex_core::Access::Full;
        lead_cfg.backend = apex_core::Backend::Agent {
            tool: apex_core::AgentTool::Codex,
            model: None,
        };
        let mut helper_cfg = apex_core::testing::ScriptedParticipant::new("helper", &[])
            .config()
            .clone();
        helper_cfg.access = apex_core::Access::Full;
        helper_cfg.backend = apex_core::Backend::Agent {
            tool: apex_core::AgentTool::Codex,
            model: None,
        };

        let token_tx: Arc<Mutex<Option<tokio::sync::oneshot::Sender<String>>>> =
            Arc::new(Mutex::new(None));
        let (tx, rx) = tokio::sync::oneshot::channel();
        *token_tx.lock().unwrap() = Some(tx);
        let release_lead = Arc::new(tokio::sync::Notify::new());
        let token_tx_cb = token_tx.clone();
        let lead = Arc::new(DynamicParticipant {
            config: lead_cfg,
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([
                turn1.to_string(),
                turn2.to_string(),
            ])),
            on_start: Some(Arc::new(move |req| {
                if let Some(tok) = req.delegation_turn.clone() {
                    if let Some(tx) = token_tx_cb.lock().unwrap().take() {
                        let _ = tx.send(tok);
                    }
                }
            })),
            gate: Some(release_lead.clone()),
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        let helper = Arc::new(DynamicParticipant {
            config: helper_cfg,
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([
                "Edge cases audited and safe.".to_string(),
            ])),
            on_start: None,
            gate: None,
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        install_room(&host, "goal-del", vec![lead.clone(), helper.clone()]);

        host.room_runner_start(RunnerStartInput {
            id: "goal-del".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Audit edge cases with helper".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["lead".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();

        let token = tokio::time::timeout(Duration::from_secs(4), rx)
            .await
            .expect("goal worker must receive a delegation_turn token")
            .unwrap();

        // Mid-turn task_delegate must succeed during an active goal!
        let ack = host
            .task_delegate(
                "goal-del".into(),
                "lead".into(),
                token,
                "@helper".into(),
                "Audit empty-input edge cases".into(),
            )
            .await
            .expect("goal worker must be allowed to call task_delegate");
        assert!(ack.contains("Assignment accepted"), "{ack}");

        // Release Turn 1 and Turn 2 of lead.
        release_lead.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if lead.requests.lock().unwrap().len() >= 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("lead should advance to turn 2 after helper finishes");
        release_lead.notify_one();

        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-del")
                    .unwrap()
                    .is_some_and(|s| s.phase == RunnerPhase::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("goal should complete after delegated helper finishes");

        let lead_reqs = lead.requests.lock().unwrap().clone();
        assert!(
            lead_reqs[1]
                .turns
                .iter()
                .any(|t| t.content.contains("Edge cases audited and safe.")),
            "turn 2 must include delegated helper's completed reply"
        );
        assert_eq!(helper.requests.lock().unwrap().len(), 1);
        let state = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-del")
            .unwrap()
            .unwrap();
        assert_eq!(state.usage.turns, 2);
        assert_eq!(state.usage.invocations, 3);

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn running_another_agent_while_goal_is_in_flight_does_not_interrupt_goal() {
        let (data, host, _) = test_host("concurrent-other-agent");
        let turn1 = "Step 1 done.\n```apex-runner\n{\"version\":1,\"disposition\":\"working\",\"done\":\"Step 1\",\"next\":\"Step 2\",\"blocker\":null,\"criteria\":[{\"id\":\"c1\",\"status\":\"pending\",\"evidence\":[]}]}\n```";
        let turn2 = "Step 2 done.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"Step 2\",\"next\":\"\",\"blocker\":null,\"criteria\":[{\"id\":\"c1\",\"status\":\"done\",\"evidence\":[\"Verified\"]}]}\n```";

        let worker_started = Arc::new(tokio::sync::Notify::new());
        let worker_release = Arc::new(tokio::sync::Notify::new());
        let worker_cancelled = Arc::new(AtomicBool::new(false));
        let ws = worker_started.clone();
        let worker = Arc::new(DynamicParticipant {
            config: apex_core::testing::ScriptedParticipant::new("worker", &[])
                .config()
                .clone(),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([
                turn1.to_string(),
                turn2.to_string(),
            ])),
            on_start: Some(Arc::new(move |_| ws.notify_one())),
            gate: Some(worker_release.clone()),
            cancelled: worker_cancelled.clone(),
        });

        let other_started = Arc::new(tokio::sync::Notify::new());
        let other_release = Arc::new(tokio::sync::Notify::new());
        let os = other_started.clone();
        let other = Arc::new(DynamicParticipant {
            config: apex_core::testing::ScriptedParticipant::new("other", &[])
                .config()
                .clone(),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([
                "Other reply 1".to_string(),
                "Other reply 2".to_string(),
                "Other reply 3".to_string(),
                "Other reply 4".to_string(),
            ])),
            on_start: Some(Arc::new(move |_| os.notify_one())),
            gate: Some(other_release.clone()),
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        let handle = install_room(&host, "coexist", vec![worker.clone(), other.clone()]);

        host.room_runner_start(RunnerStartInput {
            id: "coexist".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Work uninterrupted".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["worker".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();

        tokio::time::timeout(Duration::from_secs(4), worker_started.notified())
            .await
            .expect("worker must start goal turn 1");

        let before = host
            .runner_service
            .lock()
            .unwrap()
            .state("coexist")
            .unwrap()
            .unwrap();
        assert_eq!(before.phase, RunnerPhase::Running);
        assert!(before.in_flight.is_some());

        // 1. User runs `other` via room_post_to while `worker` is mid-goal.
        host.room_post_to(
            "coexist".into(),
            "@other check status".into(),
            vec![ParticipantId::new("other")],
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), other_started.notified())
            .await
            .expect("other must start concurrently with worker's goal");
        other_release.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            while !handle
                .room
                .lock()
                .await
                .transcript()
                .iter()
                .any(|m| m.text == "Other reply 1")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("other must finish its reply while goal is still in flight");

        // 2. User runs `other` via untargeted room_post with `@other` mention.
        let post_host = host.clone();
        let post_task = tokio::spawn(async move {
            post_host
                .room_post("coexist".into(), "@other second check".into())
                .await
        });
        tokio::time::timeout(Duration::from_secs(4), other_started.notified())
            .await
            .expect("other must start from room_post mention");
        other_release.notify_one();
        post_task.await.unwrap().unwrap();

        // 2b. User runs `other` via room_hold_post while `worker` is mid-goal.
        host.room_hold_post(
            "coexist".into(),
            ParticipantId::new("other"),
            apex_core::HeldMessage {
                id: "work-msg-other".into(),
                text: "third check via work post".into(),
                interactive_answers: None,
                keep_default: false,
                skills: vec![],
            },
            apex_core::GeneratedUiCapability::Unsupported,
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), other_started.notified())
            .await
            .expect("other must start from room_work_post");
        other_release.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            while !handle
                .room
                .lock()
                .await
                .transcript()
                .iter()
                .any(|m| m.text == "Other reply 3")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("other must finish work post while goal stays in flight");

        // 3. Stopping `other` specifically must NOT pause `worker`'s goal.
        host.room_post_to(
            "coexist".into(),
            "@other long task".into(),
            vec![ParticipantId::new("other")],
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), other_started.notified())
            .await
            .expect("other must start third task");
        host.room_stop("coexist".into(), Some(ParticipantId::new("other")));
        other_release.notify_one();

        let during = host
            .runner_service
            .lock()
            .unwrap()
            .state("coexist")
            .unwrap()
            .unwrap();
        assert_eq!(during.phase, RunnerPhase::Running);
        assert_eq!(
            during.generation, before.generation,
            "running or stopping another agent must not bump goal generation"
        );
        assert_eq!(
            during.in_flight, before.in_flight,
            "worker's in-flight goal attempt must stay intact"
        );
        assert!(
            !worker_cancelled.load(Ordering::SeqCst),
            "worker must not be cancelled when running or stopping another agent"
        );

        // Release worker turns 1 and 2; goal completes cleanly.
        worker_release.notify_one();
        tokio::time::timeout(Duration::from_secs(4), worker_started.notified())
            .await
            .expect("worker must advance to goal turn 2");
        worker_release.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("coexist")
                    .unwrap()
                    .is_some_and(|s| s.phase == RunnerPhase::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("goal should finish after both turns");

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn messaging_goal_worker_directly_yields_goal_without_stopping_other_agent() {
        let (data, host, _) = test_host("direct-yield-scoped");
        let worker_started = Arc::new(tokio::sync::Notify::new());
        let worker_release = Arc::new(tokio::sync::Notify::new());
        let worker_cancelled = Arc::new(AtomicBool::new(false));
        let ws = worker_started.clone();
        let worker = Arc::new(DynamicParticipant {
            config: apex_core::testing::ScriptedParticipant::new("worker", &[])
                .config()
                .clone(),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([
                "goal turn".to_string(),
                "direct answer".to_string(),
            ])),
            on_start: Some(Arc::new(move |_| ws.notify_one())),
            gate: Some(worker_release.clone()),
            cancelled: worker_cancelled.clone(),
        });

        let other_started = Arc::new(tokio::sync::Notify::new());
        let other_release = Arc::new(tokio::sync::Notify::new());
        let other_cancelled = Arc::new(AtomicBool::new(false));
        let os = other_started.clone();
        let other = Arc::new(DynamicParticipant {
            config: apex_core::testing::ScriptedParticipant::new("other", &[])
                .config()
                .clone(),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from(["other done".to_string()])),
            on_start: Some(Arc::new(move |_| os.notify_one())),
            gate: Some(other_release.clone()),
            cancelled: other_cancelled.clone(),
        });
        let handle = install_room(&host, "scoped", vec![worker.clone(), other.clone()]);

        host.room_runner_start(RunnerStartInput {
            id: "scoped".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Work".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["worker".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), worker_started.notified())
            .await
            .expect("worker must start goal turn");

        // Start a concurrent user turn on `other`.
        host.room_post_to(
            "scoped".into(),
            "@other work in parallel".into(),
            vec![ParticipantId::new("other")],
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), other_started.notified())
            .await
            .expect("other must start concurrently");

        let before = host
            .runner_service
            .lock()
            .unwrap()
            .state("scoped")
            .unwrap()
            .unwrap();

        // Now message `worker` directly: goal must yield, but `other` must NOT be stopped!
        host.room_post_to(
            "scoped".into(),
            "@worker stop and answer me".into(),
            vec![ParticipantId::new("worker")],
        )
        .await
        .unwrap();

        let after = host
            .runner_service
            .lock()
            .unwrap()
            .state("scoped")
            .unwrap()
            .unwrap();
        assert!(
            after.generation > before.generation,
            "messaging the goal worker directly must yield the goal"
        );
        assert!(after.in_flight.is_none());
        assert!(
            !other_cancelled.load(Ordering::SeqCst),
            "yielding worker's goal must NOT stop an unrelated running agent"
        );
        assert!(
            handle
                .runtime
                .participant_slot_busy(&ParticipantId::new("other")),
            "other agent's slot must remain active"
        );

        other_release.notify_one();
        worker_release.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            while !handle
                .room
                .lock()
                .await
                .transcript()
                .iter()
                .any(|m| m.text == "other done")
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("other agent must complete its reply cleanly");

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn delegated_goal_helper_tracks_cost_changes_waits_and_enforces_limits() {
        struct RichHelper {
            config: apex_core::ParticipantConfig,
            change_path: Option<String>,
            ask_approval: bool,
            cost_micros: Option<u64>,
            reply_text: String,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for RichHelper {
            fn config(&self) -> &apex_core::ParticipantConfig {
                &self.config
            }
            async fn respond(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                unreachable!("respond_with_approvals is overridden")
            }
            async fn respond_with_approvals(
                &self,
                _: apex_core::TurnRequest,
                progress: apex_core::ProgressSink<'_>,
                approver: &dyn apex_core::Approver,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                if let Some(path) = &self.change_path {
                    progress(apex_core::Progress::Change(&apex_core::FileChange::new(
                        path.clone(),
                        "+audited\n",
                    )));
                }
                if self.ask_approval {
                    let decision = approver
                        .decide(apex_core::ProposedAction {
                            kind: apex_core::ActionKind::Command,
                            title: "Run helper verification".into(),
                            detail: "cargo test".into(),
                            expires_at: None,
                            risky: false,
                            every_time: false,
                        })
                        .await;
                    assert!(decision.approved(), "helper approval must be approved");
                }
                let mut reply = apex_core::Reply::text(self.reply_text.clone());
                reply.cost_micros = self.cost_micros;
                Ok(reply)
            }
        }

        struct CostedLead {
            config: apex_core::ParticipantConfig,
            replies: Mutex<std::collections::VecDeque<(String, Option<u64>)>>,
            token_tx: Mutex<Option<tokio::sync::oneshot::Sender<String>>>,
            gate: Arc<tokio::sync::Notify>,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for CostedLead {
            fn config(&self) -> &apex_core::ParticipantConfig {
                &self.config
            }
            async fn respond(
                &self,
                request: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                if let Some(tok) = request.delegation_turn.clone() {
                    if let Some(tx) = self.token_tx.lock().unwrap().take() {
                        let _ = tx.send(tok);
                    }
                }
                self.gate.notified().await;
                let (text, cost) = self
                    .replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| ("done".into(), Some(10_000)));
                let mut reply = apex_core::Reply::text(text);
                reply.cost_micros = cost;
                Ok(reply)
            }
        }

        let (data, host, _) = test_host("goal-delegate-accounting");
        let done_turn = "All audited.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"Completed audit\",\"next\":\"\",\"blocker\":null,\"criteria\":[{\"id\":\"audit\",\"status\":\"done\",\"evidence\":[\"Helper verified\"]}]}\n```";
        let full_cfg = |id: &str| {
            let mut cfg = apex_core::testing::ScriptedParticipant::new(id, &[])
                .config()
                .clone();
            cfg.access = apex_core::Access::Full;
            cfg.backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            cfg
        };
        let read_helper_cfg = |id: &str| {
            let mut cfg = apex_core::testing::ScriptedParticipant::new(id, &[])
                .config()
                .clone();
            cfg.access = apex_core::Access::Read;
            cfg
        };
        let (tok_tx, tok_rx) = tokio::sync::oneshot::channel();
        let release_lead = Arc::new(tokio::sync::Notify::new());
        let lead = Arc::new(CostedLead {
            config: full_cfg("lead"),
            replies: Mutex::new(std::collections::VecDeque::from([(
                done_turn.to_string(),
                Some(50_000),
            )])),
            token_tx: Mutex::new(Some(tok_tx)),
            gate: release_lead.clone(),
        });
        let helper_costed = Arc::new(RichHelper {
            config: read_helper_cfg("helper"),
            change_path: Some("src/audited.rs".into()),
            ask_approval: true,
            cost_micros: Some(400_000),
            reply_text: "Costed helper finished.".into(),
        });
        let helper_unknown = Arc::new(RichHelper {
            config: read_helper_cfg("mystery"),
            change_path: None,
            ask_approval: false,
            cost_micros: None,
            reply_text: "Unknown-cost helper finished.".into(),
        });
        let helper_extra = Arc::new(RichHelper {
            config: read_helper_cfg("extra"),
            change_path: None,
            ask_approval: false,
            cost_micros: Some(100_000),
            reply_text: "Should be blocked by spend cap.".into(),
        });
        let handle = install_room(
            &host,
            "goal-acct",
            vec![
                lead.clone(),
                helper_costed.clone(),
                helper_unknown.clone(),
                helper_extra.clone(),
            ],
        );

        host.room_runner_start(RunnerStartInput {
            id: "goal-acct".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Audit with delegated helpers".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["lead".into()],
                checker: None,
                limits: RunnerLimits {
                    max_cost_micros: Some(400_000),
                    max_invocations: Some(10),
                    ..RunnerLimits::default_limits()
                },
                checks: vec![],
            },
        })
        .await
        .unwrap();

        let token = tokio::time::timeout(Duration::from_secs(4), tok_rx)
            .await
            .expect("lead must get delegation token")
            .unwrap();

        // Invalid delegation must fail AND roll back its reservation cleanly.
        assert!(host
            .task_delegate(
                "goal-acct".into(),
                "lead".into(),
                token.clone(),
                "@ghost".into(),
                "No such helper".into(),
            )
            .await
            .is_err());
        let after_bad = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-acct")
            .unwrap()
            .unwrap();
        assert_eq!(after_bad.usage.invocations, 1);
        assert_eq!(after_bad.usage.unknown_cost_turns, 1);

        // Delegate to `helper` (cost 400_000, edits src/audited.rs, requests approval)
        // and `mystery` (unknown cost) before spend cap is reached.
        host.task_delegate(
            "goal-acct".into(),
            "lead".into(),
            token.clone(),
            "@mystery".into(),
            "Check without reported cost".into(),
        )
        .await
        .unwrap();
        // Duplicate assignment must NOT double-count invocations or unknown_cost_turns.
        let dup = host
            .task_delegate(
                "goal-acct".into(),
                "lead".into(),
                token.clone(),
                "@mystery".into(),
                "Check without reported cost".into(),
            )
            .await
            .unwrap();
        assert!(dup.contains("already accepted"), "{dup}");
        let after_dup = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-acct")
            .unwrap()
            .unwrap();
        assert_eq!(after_dup.usage.invocations, 2);
        assert_eq!(after_dup.usage.unknown_cost_turns, 2);

        host.task_delegate(
            "goal-acct".into(),
            "lead".into(),
            token.clone(),
            "@helper".into(),
            "Audit src/audited.rs".into(),
        )
        .await
        .unwrap();

        // Wait until `helper` requests approval and verify the goal tracks it as Waiting.
        let req_id = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let s = host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-acct")
                    .unwrap()
                    .unwrap();
                if s.phase == RunnerPhase::Waiting {
                    if let Some(id) = s.pending_request_id {
                        return id;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("delegated helper approval must put goal in Waiting state");
        let snap_waiting = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-acct")
            .unwrap()
            .unwrap();
        let waits = host
            .runner_service
            .lock()
            .unwrap()
            .pending_wait_ids("goal-acct");
        assert!(
            handle.has_pending_human_waits_for_runner(&snap_waiting, &waits),
            "has_pending_human_waits_for_runner must see delegated helper approval"
        );
        host.room_decide("goal-acct".into(), req_id, true, None, None)
            .unwrap();

        // Wait for `helper`'s cost (400_000 == max_cost_micros) and file change to record.
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let s = host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-acct")
                    .unwrap()
                    .unwrap();
                if s.usage.cost_micros == Some(400_000)
                    && s.changed_paths.iter().any(|p| p == "src/audited.rs")
                    && s.phase == RunnerPhase::Running
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("delegated helper cost, file change, and resolved wait must record on goal");

        // Now that helper's spend reached max_cost_micros (400_000), another delegation must be refused!
        let capped = host
            .task_delegate(
                "goal-acct".into(),
                "lead".into(),
                token,
                "@extra".into(),
                "Should fail spend cap".into(),
            )
            .await;
        assert!(
            capped.is_err(),
            "delegation after delegated helper hits spend cap must be refused: {capped:?}"
        );

        // Let lead complete: total cost is 450_000, but `mystery` had unknown cost so
        // unknown_cost_turns == 1 and the completion summary must say "Cost unavailable".
        release_lead.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-acct")
                    .unwrap()
                    .is_some_and(|s| s.phase == RunnerPhase::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("goal should complete");

        let final_state = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-acct")
            .unwrap()
            .unwrap();
        assert_eq!(final_state.usage.invocations, 3);
        assert_eq!(final_state.usage.cost_micros, Some(450_000));
        assert_eq!(final_state.usage.unknown_cost_turns, 1);
        assert!(final_state.changed_paths.iter().any(|p| p == "src/audited.rs"));
        let transcript = handle.room.lock().await.transcript().to_vec();
        assert!(
            transcript
                .iter()
                .any(|m| m.text.contains("Goal finished") && m.text.contains("Cost unavailable")),
            "summary must report Cost unavailable when a delegated helper had unknown cost: {transcript:?}"
        );

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn concurrent_delegated_helper_waits_do_not_clobber_each_other() {
        struct ApprovalWaiter {
            config: apex_core::ParticipantConfig,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for ApprovalWaiter {
            fn config(&self) -> &apex_core::ParticipantConfig {
                &self.config
            }
            async fn respond(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                unreachable!()
            }
            async fn respond_with_approvals(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::ProgressSink<'_>,
                approver: &dyn apex_core::Approver,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                let d = approver
                    .decide(apex_core::ProposedAction {
                        kind: apex_core::ActionKind::Command,
                        title: "Approve helper A".into(),
                        detail: "echo a".into(),
                        expires_at: None,
                        risky: false,
                        every_time: false,
                    })
                    .await;
                assert!(d.approved());
                Ok(apex_core::Reply::text("Helper A done"))
            }
        }

        struct QuestionWaiter {
            config: apex_core::ParticipantConfig,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for QuestionWaiter {
            fn config(&self) -> &apex_core::ParticipantConfig {
                &self.config
            }
            async fn respond(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                unreachable!()
            }
            async fn respond_with_approvals(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::ProgressSink<'_>,
                approver: &dyn apex_core::Approver,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                let _ = approver
                    .ask(vec![apex_core::Question {
                        header: "Choice".into(),
                        question: "Which mode?".into(),
                        options: vec![],
                        multi_select: false,
                    }])
                    .await;
                Ok(apex_core::Reply::text("Helper B done"))
            }
        }

        let (data, host, _) = test_host("goal-concurrent-waits");
        let full_cfg = |id: &str| {
            let mut cfg = apex_core::testing::ScriptedParticipant::new(id, &[])
                .config()
                .clone();
            cfg.access = apex_core::Access::Full;
            cfg.backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            cfg
        };
        let done_turn = "Done.\n```apex-runner\n{\"version\":1,\"disposition\":\"done\",\"done\":\"Done\",\"next\":\"\",\"blocker\":null,\"criteria\":[{\"id\":\"c\",\"status\":\"done\",\"evidence\":[\"Both helpers answered\"]}]}\n```";
        let (tok_tx, tok_rx) = tokio::sync::oneshot::channel();
        let tok_tx = Arc::new(Mutex::new(Some(tok_tx)));
        let tok_tx_cb = tok_tx.clone();
        let release_lead = Arc::new(tokio::sync::Notify::new());
        let lead = Arc::new(DynamicParticipant {
            config: full_cfg("lead"),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from([done_turn.to_string()])),
            on_start: Some(Arc::new(move |req| {
                if let Some(tok) = req.delegation_turn.clone() {
                    if let Some(tx) = tok_tx_cb.lock().unwrap().take() {
                        let _ = tx.send(tok);
                    }
                }
            })),
            gate: Some(release_lead.clone()),
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        let read_cfg = |id: &str| {
            let mut cfg = apex_core::testing::ScriptedParticipant::new(id, &[])
                .config()
                .clone();
            cfg.access = apex_core::Access::Read;
            cfg
        };
        let helper_a = Arc::new(ApprovalWaiter {
            config: read_cfg("helper_a"),
        });
        let helper_b = Arc::new(QuestionWaiter {
            config: read_cfg("helper_b"),
        });
        let handle = install_room(
            &host,
            "goal-waits",
            vec![lead.clone(), helper_a.clone(), helper_b.clone()],
        );

        host.room_runner_start(RunnerStartInput {
            id: "goal-waits".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Wait on two helpers".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["lead".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();

        let token = tokio::time::timeout(Duration::from_secs(4), tok_rx)
            .await
            .unwrap()
            .unwrap();
        host.task_delegate(
            "goal-waits".into(),
            "lead".into(),
            token.clone(),
            "@helper_a".into(),
            "Ask approval".into(),
        )
        .await
        .unwrap();
        host.task_delegate(
            "goal-waits".into(),
            "lead".into(),
            token,
            "@helper_b".into(),
            "Ask question".into(),
        )
        .await
        .unwrap();

        // Wait until BOTH helper_a's approval and helper_b's question are open concurrently.
        let (approval_req, question_req) = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let (a, q) = {
                    let live = handle.live.lock().unwrap();
                    let a = live
                        .view
                        .approvals
                        .iter()
                        .find_map(|v| v["request"].as_str().map(str::to_owned));
                    let q = live
                        .view
                        .questions
                        .iter()
                        .find_map(|v| v["request"].as_str().map(str::to_owned));
                    (a, q)
                };
                let waits = host
                    .runner_service
                    .lock()
                    .unwrap()
                    .pending_wait_ids("goal-waits");
                if let (Some(a), Some(q)) = (a, q) {
                    if waits.contains(&a) && waits.contains(&q) {
                        return (a, q);
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("both helper waits must be tracked concurrently");

        // Resolve the approval first: the runner must stay Waiting on helper_b's question!
        host.room_decide("goal-waits".into(), approval_req, true, None, None)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let s = host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-waits")
                    .unwrap()
                    .unwrap();
                if s.pending_request_id.as_deref() == Some(question_req.as_str()) {
                    assert_eq!(s.phase, RunnerPhase::Waiting);
                    assert_eq!(s.reason, RunnerReason::Question);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("resolving first helper wait must promote second helper wait instead of clearing");
        let snap = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-waits")
            .unwrap()
            .unwrap();
        let waits = host
            .runner_service
            .lock()
            .unwrap()
            .pending_wait_ids("goal-waits");
        assert!(handle.has_pending_human_waits_for_runner(&snap, &waits));

        // Now answer helper_b's question: runner returns to Running and finishes cleanly.
        host.room_answer(
            "goal-waits".into(),
            question_req,
            Some(vec![vec!["fast".into()]]),
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let s = host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-waits")
                    .unwrap()
                    .unwrap();
                if s.phase == RunnerPhase::Running && s.pending_request_id.is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("resolving final helper wait must return goal to Running");

        release_lead.notify_one();
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if host
                    .runner_service
                    .lock()
                    .unwrap()
                    .state("goal-waits")
                    .unwrap()
                    .is_some_and(|s| s.phase == RunnerPhase::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("goal should complete cleanly");

        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }

    #[tokio::test]
    async fn stopped_goal_refuses_late_task_delegate() {
        let (data, host, _) = test_host("goal-stop-refuses-delegate");
        let full_cfg = |id: &str| {
            let mut cfg = apex_core::testing::ScriptedParticipant::new(id, &[])
                .config()
                .clone();
            cfg.access = apex_core::Access::Full;
            cfg.backend = apex_core::Backend::Agent {
                tool: apex_core::AgentTool::Codex,
                model: None,
            };
            cfg
        };
        let (tok_tx, tok_rx) = tokio::sync::oneshot::channel();
        let tok_tx = Arc::new(Mutex::new(Some(tok_tx)));
        let tok_tx_cb = tok_tx.clone();
        let release_lead = Arc::new(tokio::sync::Notify::new());
        let lead = Arc::new(DynamicParticipant {
            config: full_cfg("lead"),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from(["stopped".to_string()])),
            on_start: Some(Arc::new(move |req| {
                if let Some(tok) = req.delegation_turn.clone() {
                    if let Some(tx) = tok_tx_cb.lock().unwrap().take() {
                        let _ = tx.send(tok);
                    }
                }
            })),
            gate: Some(release_lead.clone()),
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        let helper = Arc::new(DynamicParticipant {
            config: full_cfg("helper"),
            requests: Mutex::new(Vec::new()),
            replies: Mutex::new(std::collections::VecDeque::from(["never".to_string()])),
            on_start: None,
            gate: None,
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        install_room(&host, "goal-stopped", vec![lead.clone(), helper.clone()]);

        host.room_runner_start(RunnerStartInput {
            id: "goal-stopped".into(),
            request_id: "start".into(),
            expected_room_revision: None,
            runner: RunnerStartPayload {
                schema_version: 1,
                kind: RunnerKind::Goal,
                objective: Some("Stop mid-turn".into()),
                prompt: None,
                interval_seconds: None,
                workers: vec!["lead".into()],
                checker: None,
                limits: RunnerLimits::default_limits(),
                checks: vec![],
            },
        })
        .await
        .unwrap();

        let token = tokio::time::timeout(Duration::from_secs(4), tok_rx)
            .await
            .unwrap()
            .unwrap();
        // Stop lead's goal; late delegation with its token must fail and never run helper.
        host.room_stop("goal-stopped".into(), Some(ParticipantId::new("lead")));
        let res = host
            .task_delegate(
                "goal-stopped".into(),
                "lead".into(),
                token,
                "@helper".into(),
                "Late work".into(),
            )
            .await;
        assert!(res.is_err(), "stopped goal must refuse task_delegate: {res:?}");
        assert!(helper.requests.lock().unwrap().is_empty());
        let state = host
            .runner_service
            .lock()
            .unwrap()
            .state("goal-stopped")
            .unwrap()
            .unwrap();
        assert_eq!(state.usage.invocations, 1);

        release_lead.notify_one();
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(data);
    }
}
