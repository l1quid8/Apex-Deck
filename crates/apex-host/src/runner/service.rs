use crate::runner::model::*;
use crate::runner::store::{CommitResult, RunnerStore};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerStartInput {
    pub id: String, // room id
    pub request_id: String,
    pub expected_room_revision: Option<u64>,
    pub runner: RunnerStartPayload,
}

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerStartPayload {
    pub schema_version: u32,
    pub kind: RunnerKind,
    pub objective: Option<String>,
    pub prompt: Option<String>,
    pub interval_seconds: Option<u64>,
    pub workers: Vec<String>,
    pub checker: Option<String>,
    pub limits: RunnerLimits,
    #[serde(default)]
    pub checks: Vec<super::checks::ConfiguredCheck>,
}

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerActionInput {
    pub id: String, // room id
    pub runner_id: String,
    pub expected_revision: u64,
    pub request_id: String,
    pub action: RunnerActionPayload,
}

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerActionPayload {
    pub action: String, // pause|resume|end|update_limits|update_interval|dismiss
    #[serde(default)]
    pub limits: Option<RunnerLimits>,
    /// Only read by `update_interval`: the new loop cadence in seconds.
    #[serde(default)]
    pub interval_seconds: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunnerMutation {
    #[serde(rename = "applied")]
    Applied(RunnerSnapshot),
    #[serde(rename = "conflict")]
    Conflict(Option<RunnerSnapshot>),
}

/// What an ordinary human message did to the runner. Chat never answers a
/// pending need, so the caller has to take the stale card down itself.
pub struct YieldOutcome {
    /// A turn was in flight and has been released.
    pub interrupted: bool,
    /// The request the interrupted attempt was waiting on, still unanswered.
    pub awaiting: Option<String>,
    /// All unanswered requests for the interrupted attempt (including helpers).
    pub awaiting_all: Vec<String>,
}

impl YieldOutcome {
    /// Nothing to release and nothing to take down.
    pub fn quiet() -> Self {
        Self {
            interrupted: false,
            awaiting: None,
            awaiting_all: Vec::new(),
        }
    }
}

pub struct RunnerService {
    store: RunnerStore,
    /// Open approval/question waits for each room's active attempt so multiple
    /// concurrent helpers cannot clear each other's pending prompt tracking.
    active_waits: std::sync::Mutex<
        std::collections::HashMap<
            String,
            (
                crate::runner::scheduler::RunnerAttemptKey,
                Vec<(String, RunnerReason)>,
            ),
        >,
    >,
}

impl RunnerService {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            store: RunnerStore::new(data_dir),
            active_waits: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub fn disable(&mut self, reason: String) {
        self.store.disable(reason);
    }

    pub fn is_available(&self) -> bool {
        self.store.is_available()
    }

    pub fn state(&self, room_id: &str) -> Result<Option<RunnerSnapshot>, String> {
        self.store.load(room_id)
    }

    pub fn replay(&self, request: &str, room: &str) -> Result<Option<RunnerSnapshot>, String> {
        let receipt = self.store.receipt(request)?;
        if receipt.as_ref().is_some_and(|s| s.room_id != room) {
            return Err("request ID belongs to another room".into());
        }
        Ok(receipt)
    }

    pub fn start(&self, input: RunnerStartInput, now_ms: u64) -> Result<RunnerMutation, String> {
        if input.runner.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported schemaVersion {}",
                input.runner.schema_version
            ));
        }
        input.runner.limits.validate_for_kind(&input.runner.kind)?;
        // No substitution here: the caller picks the defaults for its kind, so a
        // supplied limit is never quietly replaced. `RunnerLimits::default_loop_limits`
        // is what a loop start should send.
        let input = input;

        // Idempotency first
        if let Some(receipt) = self.store.receipt(&input.request_id)? {
            if receipt.room_id == input.id {
                return Ok(RunnerMutation::Applied(receipt));
            }
        }

        // Check existing runner active
        let existing = self.store.load(&input.id)?;
        if let Some(ref ex) = existing {
            if ex.is_active() && !ex.dismissed {
                return Ok(RunnerMutation::Conflict(Some(ex.clone())));
            }
        }

        let expected = existing.as_ref().map(|s| s.revision).unwrap_or(0);

        let id = format!("runner-{}-{}-{}", input.id, now_ms, expected + 1);
        let deadline = now_ms + input.runner.limits.lifetime_ms;
        let is_loop = input.runner.kind == RunnerKind::Loop;
        let next_run = if is_loop {
            Some(now_ms) // immediate first run
        } else {
            None
        };

        let snapshot = RunnerSnapshot {
            schema_version: SCHEMA_VERSION,
            id,
            room_id: input.id.clone(),
            revision: expected + 1,
            generation: existing.map(|e| e.generation + 1).unwrap_or(1),
            kind: input.runner.kind.clone(),
            phase: if is_loop {
                RunnerPhase::Scheduled
            } else {
                RunnerPhase::Running
            },
            reason: RunnerReason::None,
            objective: input.runner.objective,
            prompt: input.runner.prompt,
            interval_seconds: input.runner.interval_seconds,
            workers: input.runner.workers.clone(),
            checker: input.runner.checker,
            checkpoint: None,
            limits: input.runner.limits.clone(),
            usage: RunnerUsage {
                turns: 0,
                invocations: 0,
                cost_micros: None,
                unknown_cost_turns: 0,
                elapsed_ms: 0,
            },
            limit_kind: None,
            started_at: now_ms,
            window_started_at: now_ms,
            window_turns: 0,
            check_in_count: 0,
            deadline_at: deadline,
            next_run_at: next_run,
            pending_request_id: None,
            dismissed: false,
            consecutive_unchanged: 0,
            in_flight: None,
            worker_index: 0,
            reply_seqs: vec![],
            checks: input.runner.checks,
            changed_paths: vec![],
            accounted: vec![],
            check_results: vec![],
            made_change: false,
        };

        validate_start(&snapshot).map_err(|e| e)?;

        match self
            .store
            .commit(snapshot.clone(), Some(expected), Some(input.request_id))?
        {
            CommitResult::Applied(s) => {
                self.active_waits.lock().unwrap().remove(&input.id);
                Ok(RunnerMutation::Applied(s))
            }
            CommitResult::Conflict(cur) => Ok(RunnerMutation::Conflict(Some(cur))),
            CommitResult::ConflictMissing => Ok(RunnerMutation::Conflict(None)),
        }
    }

    pub fn action(&self, input: RunnerActionInput, now_ms: u64) -> Result<RunnerMutation, String> {
        if let Some(receipt) = self.store.receipt(&input.request_id)? {
            if receipt.room_id == input.id {
                return Ok(RunnerMutation::Applied(receipt));
            }
            return Err("request ID belongs to another room".into());
        }
        let existing = self.store.load(&input.id)?.ok_or("no runner".to_string())?;
        if existing.id != input.runner_id {
            return Ok(RunnerMutation::Conflict(Some(existing)));
        }
        if existing.revision != input.expected_revision {
            return Ok(RunnerMutation::Conflict(Some(existing)));
        }

        // check request id idempotency
        if let Some(receipt) = self.store.receipt(&input.request_id)? {
            if receipt.room_id == input.id {
                return Ok(RunnerMutation::Applied(receipt));
            }
        }

        let event = match input.action.action.as_str() {
            "pause" => RunnerEvent::Pause {
                reason: RunnerReason::Human,
            },
            "resume" => RunnerEvent::Resume,
            "end" => RunnerEvent::End {
                reason: RunnerReason::Human,
            },
            "dismiss" => {
                if !existing.is_terminal() {
                    return Err("End the runner before dismissing".into());
                }
                let mut snap = existing.clone();
                snap.dismissed = true;
                snap.revision += 1;
                match self.store.commit(
                    snap.clone(),
                    Some(input.expected_revision),
                    Some(input.request_id),
                )? {
                    CommitResult::Applied(s) => return Ok(RunnerMutation::Applied(s)),
                    CommitResult::Conflict(cur) => return Ok(RunnerMutation::Conflict(Some(cur))),
                    CommitResult::ConflictMissing => return Ok(RunnerMutation::Conflict(None)),
                }
            }
            "update_interval" => {
                if existing.is_terminal() {
                    return Err(
                        "The runner has finished; start a new loop to change its schedule".into(),
                    );
                }
                if existing.kind != RunnerKind::Loop {
                    return Err("Only a loop has an interval".into());
                }
                let seconds = input
                    .action
                    .interval_seconds
                    .ok_or("intervalSeconds required")?;
                if !(MIN_INTERVAL_S..=MAX_INTERVAL_S).contains(&seconds) {
                    return Err(format!(
                        "interval must be {}s..{}s",
                        MIN_INTERVAL_S, MAX_INTERVAL_S
                    ));
                }
                let mut snap = existing.clone();
                // Schedule edits are in place: usage, reply_seqs, generation and
                // history survive, and only a waiting countdown is recomputed.
                snap.interval_seconds = Some(seconds);
                if snap.phase == RunnerPhase::Scheduled {
                    snap.next_run_at = Some(now_ms.saturating_add(seconds.saturating_mul(1000)));
                }
                snap.revision += 1;
                match self.store.commit(
                    snap.clone(),
                    Some(input.expected_revision),
                    Some(input.request_id),
                )? {
                    CommitResult::Applied(s) => return Ok(RunnerMutation::Applied(s)),
                    CommitResult::Conflict(cur) => return Ok(RunnerMutation::Conflict(Some(cur))),
                    CommitResult::ConflictMissing => return Ok(RunnerMutation::Conflict(None)),
                }
            }
            "update_limits" => {
                let new_limits = input.action.limits.ok_or("limits required")?;
                new_limits.validate_for_kind(&existing.kind)?;
                let mut snap = existing.clone();
                snap.limits = new_limits;
                // A changed window starts now, so the renewed deadline and turn
                // window both count from this edit rather than the original start.
                snap.deadline_at = now_ms.saturating_add(snap.limits.lifetime_ms);
                snap.window_started_at = now_ms;
                snap.window_turns = 0;
                snap.revision += 1;
                if let Some(kind) = snap.reached_limit_kind(now_ms) {
                    snap.phase = RunnerPhase::Paused;
                    snap.reason = RunnerReason::Limit;
                    snap.limit_kind = Some(kind);
                    snap.generation += 1;
                    snap.in_flight = None;
                    snap.next_run_at = None;
                } else {
                    snap.limit_kind = None;
                    if snap.phase == RunnerPhase::Paused && snap.reason == RunnerReason::Limit {
                        snap.reason = RunnerReason::Human;
                    }
                }
                match self.store.commit(
                    snap.clone(),
                    Some(input.expected_revision),
                    Some(input.request_id),
                )? {
                    CommitResult::Applied(s) => return Ok(RunnerMutation::Applied(s)),
                    CommitResult::Conflict(cur) => return Ok(RunnerMutation::Conflict(Some(cur))),
                    CommitResult::ConflictMissing => return Ok(RunnerMutation::Conflict(None)),
                }
            }
            _ => return Err(format!("unknown action {}", input.action.action)),
        };

        let mut base = existing.clone();
        if input.action.action == "resume" {
            // A spend or invocation cap is hard: the user must raise it. A turn or
            // time check-in is soft: resume extends the window and carries on, so
            // the check-in reads as a question rather than a wall.
            if base.spend_cap_reached() {
                return Err("Raise the spend cap before resuming".into());
            }
            if base.invocation_cap_reached() {
                return Err("Raise the call cap before resuming".into());
            }
            if base.check_in_due(now_ms) {
                base.extend_check_in(now_ms);
            }
        }
        let mut transition = reduce(base.clone(), event, now_ms).map_err(|e| format!("{:?}", e))?;
        transition.snapshot.revision = existing.revision + 1;
        if matches!(input.action.action.as_str(), "pause" | "end") {
            transition.snapshot.generation = existing.generation + 1;
            transition.snapshot.in_flight = None;
        }
        if input.action.action == "resume" && transition.snapshot.phase == RunnerPhase::Scheduled {
            transition.snapshot.next_run_at =
                Some(now_ms.saturating_add(base.interval_seconds.unwrap_or(600) * 1000));
        }
        match self.store.commit(
            transition.snapshot,
            Some(input.expected_revision),
            Some(input.request_id),
        )? {
            CommitResult::Applied(s) => {
                if input.action.action == "end" {
                    self.active_waits.lock().unwrap().remove(&input.id);
                }
                Ok(RunnerMutation::Applied(s))
            }
            CommitResult::Conflict(cur) => Ok(RunnerMutation::Conflict(Some(cur))),
            CommitResult::ConflictMissing => Ok(RunnerMutation::Conflict(None)),
        }
    }

    pub fn recover_paused(&self, now_ms: u64) -> Result<Vec<RunnerSnapshot>, String> {
        self.store.recover_paused(now_ms)
    }

    pub fn load_all(&self) -> Result<std::collections::HashMap<String, RunnerSnapshot>, String> {
        self.store.load_all()
    }

    /// Host-owned reconciliation: consumes wake cause, returns optional dispatch.
    /// Persists state transitions before dispatch reservation.
    pub fn reconcile(
        &self,
        room_id: &str,
        cause: crate::runner::scheduler::RunnerWake,
        now_ms: u64,
    ) -> Result<Option<crate::runner::scheduler::Dispatch>, String> {
        // Load current snapshot
        let Some(snapshot) = self.store.load(room_id)? else {
            return Ok(None);
        };
        // Evaluate
        let eval = crate::runner::scheduler::eval_dispatch(&snapshot, &cause, now_ms)?;
        // Persist snapshot if changed
        if eval.snapshot.revision != snapshot.revision
            || eval.snapshot.phase != snapshot.phase
            || eval.snapshot.reason != snapshot.reason
            || eval.snapshot.next_run_at != snapshot.next_run_at
            || eval.snapshot.pending_request_id != snapshot.pending_request_id
        {
            // Commit with expected revision = previous
            match self
                .store
                .commit(eval.snapshot.clone(), Some(snapshot.revision), None)?
            {
                CommitResult::Applied(_s) => {
                    // Return dispatch based on new snapshot, but need to ensure we use updated snapshot for dispatch eligibility
                    // If eval already produced dispatch, we keep it; else re-eval with new snapshot? For simplicity, return eval dispatch
                    return Ok(eval.dispatch);
                }
                CommitResult::Conflict(cur) => {
                    // Conflict: retry once with current
                    let retry_eval = crate::runner::scheduler::eval_dispatch(&cur, &cause, now_ms)?;
                    if retry_eval.snapshot.revision != cur.revision {
                        self.store
                            .commit(retry_eval.snapshot.clone(), Some(cur.revision), None)?;
                    }
                    return Ok(retry_eval.dispatch);
                }
                CommitResult::ConflictMissing => return Ok(None),
            }
        }
        Ok(eval.dispatch)
    }

    /// Reservation before dispatch: increments invocation count and persists.
    /// Called just before provider call, with lock held only for file write (no await).
    pub fn reserve_dispatch(
        &self,
        dispatch: &crate::runner::scheduler::Dispatch,
        now_ms: u64,
    ) -> Result<RunnerSnapshot, String> {
        let mut next = self.store.load(&dispatch.room_id)?.ok_or("no runner")?;
        if next.generation != dispatch.key.generation
            || next.id != dispatch.key.runner_id
            || next.is_terminal()
            || !matches!(next.phase, RunnerPhase::Running | RunnerPhase::Scheduled)
            || next.in_flight.is_some()
        {
            return Err("stale or ineligible dispatch".into());
        }
        if limit_reached(&next, now_ms) {
            self.pause_limit(&dispatch.room_id, now_ms)?;
            return Err("runner limit reached".into());
        }
        let previous = next.revision;
        next.in_flight = Some(dispatch.key.attempt_id.clone());
        next.made_change = false;
        next.phase = RunnerPhase::Running;
        next.next_run_at = None;
        next.usage.invocations += 1;
        next.usage.unknown_cost_turns += 1;
        if next.kind == RunnerKind::Goal || next.worker_index == 0 {
            next.usage.turns += 1;
            next.window_turns += 1;
        }
        next.usage.elapsed_ms = now_ms
            .saturating_sub(next.started_at)
            .max(next.usage.elapsed_ms);
        next.revision += 1;
        self.save(next, previous)
    }

    fn save(&self, snapshot: RunnerSnapshot, expected: u64) -> Result<RunnerSnapshot, String> {
        match self.store.commit(snapshot, Some(expected), None)? {
            CommitResult::Applied(s) => Ok(s),
            _ => Err("runner revision changed".into()),
        }
    }

    pub fn record_check(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        id: &str,
        passed: bool,
        output: &str,
    ) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
        {
            return Ok(());
        }
        let previous = s.revision;
        s.check_results.push(RunnerCheckResult {
            id: id.into(),
            attempt_id: key.attempt_id.clone(),
            passed,
            output: output.chars().take(4000).collect(),
        });
        if s.check_results.len() > 50 {
            s.check_results.drain(..s.check_results.len() - 50);
        }
        s.revision += 1;
        self.save(s, previous)?;
        Ok(())
    }

    pub fn record_usage(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        worker: &str,
        cost: Option<u64>,
    ) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        let id = format!("{}:{}", key.attempt_id, worker);
        if s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
            || s.accounted.contains(&id)
        {
            return Ok(());
        }
        let previous = s.revision;
        if let Some(cost) = cost {
            s.usage.cost_micros = Some(s.usage.cost_micros.unwrap_or(0).saturating_add(cost));
            s.usage.unknown_cost_turns = s.usage.unknown_cost_turns.saturating_sub(1);
        }
        s.accounted.push(id);
        s.revision += 1;
        self.save(s, previous)?;
        Ok(())
    }

    pub fn reissue_pending(&self, room: &str) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.phase != RunnerPhase::Waiting || s.in_flight.is_some() {
            return Ok(());
        }
        let previous = s.revision;
        s.phase = RunnerPhase::Running;
        s.reason = RunnerReason::None;
        s.pending_request_id = None;
        s.revision += 1;
        let cp = s.checkpoint.get_or_insert(RunnerCheckpoint {
            done: String::new(),
            next: String::new(),
            blocker: None,
            criteria: vec![],
        });
        cp.next="The previous approval or question was cancelled by Pause. It was NOT approved or answered. Re-present any unresolved need before taking the dependent action.".into();
        self.save(s, previous)?;
        self.active_waits.lock().unwrap().remove(room);
        Ok(())
    }

    pub fn note_change(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        path: &str,
    ) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
        {
            return Ok(());
        }
        let previous = s.revision;
        if !s.changed_paths.iter().any(|p| p == path) {
            s.changed_paths.push(path.into());
        }
        s.made_change = true;
        s.revision += 1;
        self.save(s, previous)?;
        Ok(())
    }

    pub fn reserve_checker(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        time: u64,
    ) -> Result<bool, String> {
        self.reserve_helper(room, key, time, true)
    }

    /// Reserve `count` invocations for teammates assisting an in-flight attempt
    /// (checker, mentioned helpers, or delegated child). Enforces spend, call,
    /// and deadline limits atomically without counting as extra runner turns.
    /// Returns the new runner revision when reserved, or `None` when stale or
    /// capped.
    pub fn reserve_helpers(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        time: u64,
        count: u32,
        count_unknown_cost: bool,
    ) -> Result<Option<u64>, String> {
        if count == 0 {
            return Ok(None);
        }
        let Some(mut s) = self.store.load(room)? else {
            return Ok(None);
        };
        let fits_invocations = s
            .limits
            .max_invocations
            .is_none_or(|cap| s.usage.invocations.saturating_add(count) <= cap);
        if s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
            || s.is_terminal()
            || time >= s.deadline_at
            || s.spend_cap_reached()
            || !fits_invocations
        {
            return Ok(None);
        }
        let previous = s.revision;
        s.usage.invocations = s.usage.invocations.saturating_add(count);
        if count_unknown_cost {
            s.usage.unknown_cost_turns = s.usage.unknown_cost_turns.saturating_add(count);
        }
        s.revision += 1;
        let saved = self.save(s, previous)?;
        Ok(Some(saved.revision))
    }

    /// Reserve one invocation for a teammate assisting an in-flight attempt.
    pub fn reserve_helper(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        time: u64,
        count_unknown_cost: bool,
    ) -> Result<bool, String> {
        Ok(self
            .reserve_helpers(room, key, time, 1, count_unknown_cost)?
            .is_some())
    }

    /// Roll back unused helper reservations when starting a helper turn or
    /// delegation fails before any provider call runs.
    pub fn release_helper(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        count: u32,
        count_unknown_cost: bool,
    ) -> Result<(), String> {
        if count == 0 {
            return Ok(());
        }
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.id != key.runner_id || s.is_terminal() {
            return Ok(());
        }
        let previous = s.revision;
        s.usage.invocations = s.usage.invocations.saturating_sub(count);
        if count_unknown_cost {
            s.usage.unknown_cost_turns = s.usage.unknown_cost_turns.saturating_sub(count);
        }
        s.revision += 1;
        self.save(s, previous)?;
        Ok(())
    }

    /// All currently tracked pending approval/question request IDs for `room`'s
    /// active runner (combining persisted `pending_request_id` and any
    /// concurrent helper waits).
    pub fn pending_wait_ids(&self, room: &str) -> Vec<String> {
        let Ok(Some(s)) = self.store.load(room) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        if let Some(id) = s.pending_request_id {
            ids.push(id);
        }
        if let Some((stored_key, waits)) = self.active_waits.lock().unwrap().get(room) {
            if stored_key.runner_id == s.id {
                for (id, _) in waits {
                    if !ids.contains(id) {
                        ids.push(id.clone());
                    }
                }
            }
        }
        ids
    }

    pub fn remove(&self, room: &str) -> Result<(), String> {
        self.active_waits.lock().unwrap().remove(room);
        self.store.remove(room)
    }

    pub fn pause_reason(
        &self,
        room: &str,
        reason: RunnerReason,
        now_ms: u64,
    ) -> Result<(), String> {
        if let Some(mut s) = self.store.load(room)? {
            if s.is_terminal() {
                return Ok(());
            }
            let previous = s.revision;
            s.phase = RunnerPhase::Paused;
            s.reason = reason;
            s.limit_kind = None;
            s.generation += 1;
            s.in_flight = None;
            s.next_run_at = None;
            s.usage.elapsed_ms = now_ms.saturating_sub(s.started_at).max(s.usage.elapsed_ms);
            s.revision += 1;
            self.save(s, previous)?;
        }
        Ok(())
    }

    /// Pause on an exhausted guard and record which one it was, so a soft
    /// check-in and a hard wall stay distinguishable.
    pub fn pause_limit(&self, room: &str, now_ms: u64) -> Result<(), String> {
        let kind = match self.state(room)? {
            Some(s) => s
                .reached_limit_kind(now_ms)
                .unwrap_or(RunnerLimitKind::CheckIn),
            None => return Ok(()),
        };
        self.pause_reason(room, RunnerReason::Limit, now_ms)?;
        if let Some(mut s) = self.store.load(room)? {
            if s.is_terminal() {
                return Ok(());
            }
            let previous = s.revision;
            s.limit_kind = Some(kind);
            s.check_in_count += 1;
            s.revision += 1;
            self.save(s, previous)?;
        }
        Ok(())
    }

    /// Yield without a manual pause. Busy room reservations keep automation out
    /// until the user's accepted chain finishes.
    pub fn yield_to_human(&self, room: &str) -> Result<YieldOutcome, String> {
        if !self.is_available() {
            return Ok(YieldOutcome::quiet());
        }
        let Some(mut s) = self.store.load(room)? else {
            return Ok(YieldOutcome::quiet());
        };
        if !matches!(
            s.phase,
            RunnerPhase::Running | RunnerPhase::Scheduled | RunnerPhase::Waiting
        ) {
            return Ok(YieldOutcome::quiet());
        }
        let previous = s.revision;
        let interrupted = s.in_flight.take().is_some();
        let mut awaiting_all = Vec::new();
        if let Some(id) = s.pending_request_id.clone() {
            awaiting_all.push(id);
        }
        if let Some((stored_key, waits)) = self.active_waits.lock().unwrap().get(room) {
            if stored_key.runner_id == s.id {
                for (id, _) in waits {
                    if !awaiting_all.contains(id) {
                        awaiting_all.push(id.clone());
                    }
                }
            }
        }
        let awaiting = s
            .pending_request_id
            .clone()
            .or_else(|| awaiting_all.first().cloned());
        if s.pending_request_id.is_none() {
            s.pending_request_id = awaiting.clone();
        }
        s.generation += 1;
        s.revision += 1;
        if awaiting.is_some() {
            // Chat interrupted the attempt but answered nothing: keep the pending
            // need and hold the run paused, so it neither loses the request nor
            // carries on by itself.
            s.phase = RunnerPhase::Paused;
            if matches!(s.reason, RunnerReason::None | RunnerReason::Human) {
                s.reason = RunnerReason::Approval;
            }
            s.limit_kind = None;
            s.next_run_at = None;
        } else if interrupted {
            s.worker_index = 0;
            s.phase = RunnerPhase::Running;
            s.reason = RunnerReason::None;
            s.limit_kind = None;
        }
        self.save(s, previous)?;
        Ok(YieldOutcome {
            interrupted,
            awaiting,
            awaiting_all,
        })
    }

    /// Take a pending proposal or question down without answering it. Used when
    /// chat interrupts the turn that asked, so a stale card cannot be clicked
    /// after the attempt is gone. The snapshot keeps its request id until the
    /// run resumes, which then re-presents the need.
    pub fn withdraw_pending(&self, desk: &apex_core::ApprovalDesk, request: &str) -> bool {
        desk.withdraw(request)
    }

    pub fn waiting(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        request: Option<(String, RunnerReason)>,
    ) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.is_terminal()
            || s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
        {
            return Ok(());
        }
        let previous = s.revision;
        if let Some((id, reason)) = request {
            let next_list = {
                let map = self.active_waits.lock().unwrap();
                let mut list = match map.get(room) {
                    Some((stored_key, existing)) if stored_key == key => existing.clone(),
                    _ => Vec::new(),
                };
                if !list.iter().any(|(existing, _)| existing == &id) {
                    list.push((id, reason));
                }
                list
            };
            let (head_id, head_reason) = next_list[0].clone();
            let snapshot_changed = s.pending_request_id.as_deref() != Some(head_id.as_str())
                || (s.phase != RunnerPhase::Paused
                    && (s.phase != RunnerPhase::Waiting || s.reason != head_reason));
            if snapshot_changed {
                s.pending_request_id = Some(head_id);
                if s.phase != RunnerPhase::Paused {
                    s.phase = RunnerPhase::Waiting;
                    s.reason = head_reason;
                }
                s.revision += 1;
                self.save(s, previous)?;
            }
            self.active_waits
                .lock()
                .unwrap()
                .insert(room.to_string(), (key.clone(), next_list));
        } else {
            s.pending_request_id = None;
            if s.phase == RunnerPhase::Waiting {
                s.phase = RunnerPhase::Running;
                s.reason = RunnerReason::None;
            }
            s.revision += 1;
            self.save(s, previous)?;
            self.active_waits.lock().unwrap().remove(room);
        }
        Ok(())
    }

    /// Clear one resolved approval/question request without clobbering other
    /// concurrently open waits belonging to the same runner attempt.
    pub fn resolve_waiting(
        &self,
        room: &str,
        key: &super::scheduler::RunnerAttemptKey,
        request_id: &str,
    ) -> Result<(), String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(());
        };
        if s.is_terminal()
            || s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
        {
            return Ok(());
        }
        let (remaining, found_in_active) = {
            let map = self.active_waits.lock().unwrap();
            match map.get(room) {
                Some((stored_key, list)) if stored_key == key => {
                    let before = list.len();
                    let next: Vec<_> = list
                        .iter()
                        .filter(|(id, _)| id != request_id)
                        .cloned()
                        .collect();
                    let found = next.len() != before;
                    (Some(next), found)
                }
                _ => (None, false),
            }
        };
        if let Some(next) = remaining {
            if !next.is_empty() {
                let (head_id, head_reason) = next[0].clone();
                let snapshot_changed = s.pending_request_id.as_deref() != Some(head_id.as_str())
                    || (s.phase != RunnerPhase::Paused
                        && (s.phase != RunnerPhase::Waiting || s.reason != head_reason));
                if snapshot_changed {
                    let previous = s.revision;
                    s.pending_request_id = Some(head_id);
                    if s.phase != RunnerPhase::Paused {
                        s.phase = RunnerPhase::Waiting;
                        s.reason = head_reason;
                    }
                    s.revision += 1;
                    self.save(s, previous)?;
                }
                self.active_waits
                    .lock()
                    .unwrap()
                    .insert(room.to_string(), (key.clone(), next));
                return Ok(());
            }
            if !found_in_active && s.pending_request_id.as_deref() != Some(request_id) {
                return Ok(());
            }
        } else if s.pending_request_id.as_deref() != Some(request_id) {
            return Ok(());
        }
        let previous = s.revision;
        s.pending_request_id = None;
        if s.phase == RunnerPhase::Waiting {
            s.phase = RunnerPhase::Running;
            s.reason = RunnerReason::None;
        }
        s.revision += 1;
        self.save(s, previous)?;
        self.active_waits.lock().unwrap().remove(room);
        Ok(())
    }

    pub fn finish_attempt(
        &self,
        room: &str,
        key: &crate::runner::scheduler::RunnerAttemptKey,
        reply: &str,
        seq: Option<usize>,
        cost: Option<u64>,
        now: u64,
    ) -> Result<bool, String> {
        let Some(mut s) = self.store.load(room)? else {
            return Ok(false);
        };
        if s.is_terminal()
            || s.id != key.runner_id
            || s.generation != key.generation
            || s.in_flight.as_deref() != Some(key.attempt_id.as_str())
        {
            return Ok(false);
        }
        let previous = s.revision;
        s.in_flight = None;
        s.pending_request_id = None;
        s.usage.elapsed_ms = now.saturating_sub(s.started_at).max(s.usage.elapsed_ms);
        let accounting_key = format!(
            "{}:{}",
            key.attempt_id,
            s.workers[s.worker_index % s.workers.len()]
        );
        if !s.accounted.contains(&accounting_key) {
            if let Some(c) = cost {
                s.usage.cost_micros = Some(s.usage.cost_micros.unwrap_or(0).saturating_add(c));
                s.usage.unknown_cost_turns = s.usage.unknown_cost_turns.saturating_sub(1);
            }
            s.accounted.push(accounting_key);
        }
        if let Some(seq) = seq {
            s.reply_seqs.push(seq);
        }
        match super::report::parse_report(reply) {
            Err(_) => {
                s.phase = RunnerPhase::Paused;
                let lower = reply.to_lowercase();
                s.reason = if lower.contains("usage limit")
                    || lower.contains("rate limit")
                    || lower.contains("quota")
                    || lower.contains("out of usage")
                {
                    RunnerReason::ProviderUsage
                } else {
                    RunnerReason::ProviderError
                };
                s.checkpoint
                    .get_or_insert(RunnerCheckpoint {
                        done: String::new(),
                        next: String::new(),
                        blocker: None,
                        criteria: vec![],
                    })
                    .blocker = Some(
                    format!("Provider error or invalid runner report: {}", reply)
                        .chars()
                        .take(2000)
                        .collect(),
                );
            }
            Ok(report) => {
                let cp = RunnerCheckpoint {
                    done: report.done,
                    next: report.next,
                    blocker: report.blocker,
                    criteria: report
                        .criteria
                        .into_iter()
                        .map(|c| RunnerCriteria {
                            id: c.id,
                            status: c.status,
                            evidence: c.evidence,
                        })
                        .collect(),
                };
                let same = s.checkpoint.as_ref() == Some(&cp) && !s.made_change;
                s.consecutive_unchanged = if same { s.consecutive_unchanged + 1 } else { 0 };
                let satisfied = !cp.criteria.is_empty()
                    && cp
                        .criteria
                        .iter()
                        .all(|c| c.status == "done" && !c.evidence.is_empty());
                s.checkpoint = Some(cp);
                if report.disposition == "blocked" {
                    s.phase = RunnerPhase::Paused;
                    s.reason = RunnerReason::Blocked;
                } else if report.disposition == "done" && !satisfied {
                    s.phase = RunnerPhase::Paused;
                    s.reason = RunnerReason::Blocked;
                } else if s.kind == RunnerKind::Goal && report.disposition == "done" {
                    // Checks and read-only checker run before this method receives
                    // an accepted candidate from the host.
                    s.phase = RunnerPhase::Completed;
                    s.reason = RunnerReason::Completed;
                    s.generation += 1;
                } else if s.kind == RunnerKind::Goal && s.consecutive_unchanged >= 2 {
                    s.phase = RunnerPhase::Paused;
                    s.reason = RunnerReason::Stuck;
                } else {
                    s.worker_index = (s.worker_index + 1) % s.workers.len();
                    if s.kind == RunnerKind::Loop && s.worker_index == 0 {
                        s.phase = RunnerPhase::Scheduled;
                        s.next_run_at =
                            Some(now.saturating_add(s.interval_seconds.unwrap_or(600) * 1000));
                    } else {
                        s.phase = RunnerPhase::Running;
                    }
                }
            }
        }
        s.revision += 1;
        self.save(s, previous)?;
        self.active_waits.lock().unwrap().remove(room);
        Ok(true)
    }

    pub fn notify_stop(&self, room_id: &str, now_ms: u64) -> Result<(), String> {
        let wake = crate::runner::scheduler::RunnerWake::Stop {
            room_id: room_id.to_string(),
        };
        self.reconcile(room_id, wake, now_ms)?;
        Ok(())
    }

    pub fn notify_waiting(
        &self,
        room_id: &str,
        request_id: String,
        reason: RunnerReason,
        now_ms: u64,
    ) -> Result<(), String> {
        let wake = crate::runner::scheduler::RunnerWake::Waiting {
            room_id: room_id.to_string(),
            request_id,
            reason,
        };
        self.reconcile(room_id, wake, now_ms)?;
        Ok(())
    }

    pub fn invalidate(&self, room_id: &str, now_ms: u64) -> Result<(), String> {
        let Some(existing) = self.store.load(room_id)? else {
            return Ok(());
        };
        if existing.is_terminal() {
            return Ok(());
        }
        let mut next = existing.clone();
        next.generation += 1;
        next.phase = RunnerPhase::Paused;
        next.reason = RunnerReason::Configuration;
        next.limit_kind = None;
        next.revision += 1;
        next.pending_request_id = None;
        next.in_flight = None;
        next.next_run_at = None;
        next.usage.elapsed_ms = now_ms.saturating_sub(next.started_at);
        let _ = self.store.commit(next, Some(existing.revision), None)?;
        self.active_waits.lock().unwrap().remove(room_id);
        Ok(())
    }
}

pub fn limit_reached(s: &RunnerSnapshot, now: u64) -> bool {
    s.reached_limit_kind(now).is_some()
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    #[test]
    fn runner_polling_uses_admitted_state_and_failed_writes_do_not_publish() {
        let root = std::env::temp_dir().join(format!("runner-polling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let service = RunnerService::new(root.clone());
        service
            .start(
                RunnerStartInput {
                    id: "r".into(),
                    request_id: "start".into(),
                    expected_room_revision: None,
                    runner: RunnerStartPayload {
                        schema_version: 1,
                        kind: RunnerKind::Loop,
                        objective: None,
                        prompt: Some("Check result".into()),
                        interval_seconds: Some(60),
                        workers: vec!["w".into()],
                        checker: None,
                        limits: RunnerLimits::default_limits(),
                        checks: vec![],
                    },
                },
                1000,
            )
            .unwrap();
        let original = service.state("r").unwrap().unwrap();
        let ledger = crate::authority_file::fixture_path(&root.join("room-runners-v1.json"));
        let saved = std::fs::read(&ledger).unwrap();
        // An unavailable broker must not be consulted by read-only countdown
        // polls. Mutations still have to persist before they become visible.
        std::fs::remove_file(&ledger).unwrap();
        std::fs::create_dir(&ledger).unwrap();
        for _ in 0..100 {
            assert_eq!(
                service.state("r").unwrap().unwrap().revision,
                original.revision
            );
        }
        assert!(service
            .pause_reason("r", RunnerReason::Human, 1100)
            .is_err());
        assert!(
            service.state("r").is_err(),
            "Uncertain writes must re-admit protected state before serving it"
        );
        std::fs::remove_dir(&ledger).unwrap();
        std::fs::write(&ledger, saved).unwrap();
        assert_eq!(
            service.state("r").unwrap().unwrap().phase,
            RunnerPhase::Scheduled
        );
        assert_eq!(
            service.state("r").unwrap().unwrap().revision,
            original.revision
        );
        service
            .pause_reason("r", RunnerReason::Human, 1200)
            .unwrap();
        let restarted = RunnerService::new(root.clone());
        restarted.recover_paused(1300).unwrap();
        let recovered = restarted.state("r").unwrap().unwrap();
        assert_eq!(recovered.phase, RunnerPhase::Paused);
        assert_eq!(recovered.reason, RunnerReason::Recovery);
        assert!(recovered.revision > original.revision);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalidating_a_reserved_attempt_releases_it_and_rejects_its_reply() {
        let root = std::env::temp_dir().join(format!("runner-invalidate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let service = RunnerService::new(root.clone());
        service
            .start(
                RunnerStartInput {
                    id: "r".into(),
                    request_id: "start".into(),
                    expected_room_revision: None,
                    runner: RunnerStartPayload {
                        schema_version: 1,
                        kind: RunnerKind::Goal,
                        objective: Some("result".into()),
                        prompt: None,
                        interval_seconds: None,
                        workers: vec!["w".into()],
                        checker: None,
                        limits: RunnerLimits::default_limits(),
                        checks: vec![],
                    },
                },
                1000,
            )
            .unwrap();
        let dispatch = service
            .reconcile("r", super::super::scheduler::RunnerWake::Timer, 1000)
            .unwrap()
            .unwrap();
        service.reserve_dispatch(&dispatch, 1000).unwrap();
        service.invalidate("r", 1100).unwrap();
        let s = service.state("r").unwrap().unwrap();
        assert!(
            s.in_flight.is_none(),
            "configuration pause must release retired reservation"
        );
        assert!(!service
            .finish_attempt("r", &dispatch.key, "old reply", None, None, 1200)
            .unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_waits_resolve_individually_and_release_helper_rolls_back() {
        let root = std::env::temp_dir().join(format!("runner-waits-rollback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let service = RunnerService::new(root.clone());
        service
            .start(
                RunnerStartInput {
                    id: "r".into(),
                    request_id: "start".into(),
                    expected_room_revision: None,
                    runner: RunnerStartPayload {
                        schema_version: 1,
                        kind: RunnerKind::Goal,
                        objective: Some("Collaborate".into()),
                        prompt: None,
                        interval_seconds: None,
                        workers: vec!["w".into()],
                        checker: None,
                        limits: RunnerLimits {
                            max_invocations: Some(3),
                            ..RunnerLimits::default_limits()
                        },
                        checks: vec![],
                    },
                },
                1000,
            )
            .unwrap();
        let dispatch = service
            .reconcile("r", super::super::scheduler::RunnerWake::Timer, 1000)
            .unwrap()
            .unwrap();
        service.reserve_dispatch(&dispatch, 1000).unwrap();

        // Two concurrent waits: resolving the first promotes the second, and resolving
        // an unrelated request ID never clears the tracked wait.
        service
            .waiting("r", &dispatch.key, Some(("req-a".into(), RunnerReason::Approval)))
            .unwrap();
        service
            .waiting("r", &dispatch.key, Some(("req-b".into(), RunnerReason::Question)))
            .unwrap();
        assert_eq!(service.pending_wait_ids("r"), vec!["req-a", "req-b"]);
        service
            .resolve_waiting("r", &dispatch.key, "unrelated")
            .unwrap();
        let after_unrelated = service.state("r").unwrap().unwrap();
        assert_eq!(after_unrelated.phase, RunnerPhase::Waiting);
        assert_eq!(after_unrelated.pending_request_id.as_deref(), Some("req-a"));

        service.resolve_waiting("r", &dispatch.key, "req-a").unwrap();
        let after_first = service.state("r").unwrap().unwrap();
        assert_eq!(after_first.phase, RunnerPhase::Waiting);
        assert_eq!(after_first.reason, RunnerReason::Question);
        assert_eq!(after_first.pending_request_id.as_deref(), Some("req-b"));
        assert_eq!(service.pending_wait_ids("r"), vec!["req-b"]);

        service.resolve_waiting("r", &dispatch.key, "req-b").unwrap();
        let after_second = service.state("r").unwrap().unwrap();
        assert_eq!(after_second.phase, RunnerPhase::Running);
        assert_eq!(after_second.pending_request_id, None);
        assert!(service.pending_wait_ids("r").is_empty());

        // Atomic multi-helper reservation rejects counts exceeding max_invocations,
        // and release_helper rolls back unused slots even after pause bumps generation.
        assert!(service
            .reserve_helpers("r", &dispatch.key, 1050, 3, true)
            .unwrap()
            .is_none());
        let before_reserve = service.state("r").unwrap().unwrap();
        assert_eq!(before_reserve.usage.invocations, 1);
        assert_eq!(before_reserve.usage.unknown_cost_turns, 1);

        assert!(service
            .reserve_helpers("r", &dispatch.key, 1050, 2, true)
            .unwrap()
            .is_some());
        let reserved = service.state("r").unwrap().unwrap();
        assert_eq!(reserved.usage.invocations, 3);
        assert_eq!(reserved.usage.unknown_cost_turns, 3);

        // Even if a stop pauses the runner right before rollback, release_helper restores counts.
        service.pause_reason("r", RunnerReason::Human, 1060).unwrap();
        service.release_helper("r", &dispatch.key, 2, true).unwrap();
        let rolled_back = service.state("r").unwrap().unwrap();
        assert_eq!(rolled_back.usage.invocations, 1);
        assert_eq!(rolled_back.usage.unknown_cost_turns, 1);

        std::fs::remove_dir_all(root).unwrap();
    }
}
