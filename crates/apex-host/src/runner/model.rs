use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;
pub const MIN_INTERVAL_S: u64 = 10;
pub const MAX_INTERVAL_S: u64 = 24 * 3600;
pub const DEFAULT_MAX_TURNS: u32 = 30;
pub const DEFAULT_MAX_INVOCATIONS: u32 = 120;
pub const DEFAULT_LIFETIME_MS: u64 = 2 * 3600 * 1000;
pub const MIN_LIFETIME_MS: u64 = 60_000;
/// A loop is an appointment, so its check-in window is a week rather than
/// the two hours a goal gets before it reports back.
pub const DEFAULT_LOOP_LIFETIME_MS: u64 = 7 * 24 * 3600 * 1000;
pub const MAX_LIFETIME_MS: u64 = 30 * 24 * 3600 * 1000;
/// A goal is expected to report back inside a day; only a loop may run a month.
pub const MAX_GOAL_LIFETIME_MS: u64 = 24 * 3600 * 1000;
pub const DEFAULT_MAX_COST_MICROS: Option<u64> = Some(5_000_000);

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunnerKind {
    #[serde(rename = "goal")]
    Goal,
    #[serde(rename = "loop")]
    Loop,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunnerPhase {
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "scheduled")]
    Scheduled,
    #[serde(rename = "waiting")]
    Waiting,
    #[serde(rename = "paused")]
    Paused,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "ended")]
    Ended,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunnerReason {
    #[serde(rename = "human")]
    Human,
    #[serde(rename = "approval")]
    Approval,
    #[serde(rename = "question")]
    Question,
    #[serde(rename = "blocked")]
    Blocked,
    #[serde(rename = "stuck")]
    Stuck,
    #[serde(rename = "limit")]
    Limit,
    #[serde(rename = "provider_usage")]
    ProviderUsage,
    #[serde(rename = "provider_error")]
    ProviderError,
    #[serde(rename = "recovery")]
    Recovery,
    #[serde(rename = "configuration")]
    Configuration,
    #[serde(rename = "storage")]
    Storage,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "none")]
    None,
}

/// Which guard stopped a run. `check_in` is soft: resume extends the window.
/// `cost` and `invocations` are walls: the number has to change first.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunnerLimitKind {
    #[serde(rename = "check_in")]
    CheckIn,
    #[serde(rename = "cost")]
    Cost,
    #[serde(rename = "invocations")]
    Invocations,
}

impl RunnerLimitKind {
    pub fn is_hard(self) -> bool {
        matches!(self, RunnerLimitKind::Cost | RunnerLimitKind::Invocations)
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerLimits {
    pub schema_version: u32,
    #[serde(default)]
    pub max_turns: Option<u32>,
    #[serde(default)]
    pub max_invocations: Option<u32>,
    pub lifetime_ms: u64,
    #[serde(default)]
    pub max_cost_micros: Option<u64>,
}

impl RunnerLimits {
    pub fn default_limits() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            max_turns: Some(DEFAULT_MAX_TURNS),
            max_invocations: Some(DEFAULT_MAX_INVOCATIONS),
            lifetime_ms: DEFAULT_LIFETIME_MS,
            max_cost_micros: DEFAULT_MAX_COST_MICROS,
        }
    }
    /// Defaults for a loop: a week-long check-in window instead of the two hours
    /// a goal gets, and no turn or call cap because a loop is meant to keep
    /// going. The spend cap stays, since it is real money.
    pub fn default_loop_limits() -> Self {
        Self {
            lifetime_ms: DEFAULT_LOOP_LIFETIME_MS,
            max_turns: None,
            max_invocations: None,
            ..Self::default_limits()
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        self.validate_for_kind(&RunnerKind::Loop)
    }
    pub fn validate_for_kind(&self, kind: &RunnerKind) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!("unsupported schemaVersion {}", self.schema_version));
        }
        if let Some(v) = self.max_turns {
            if v < 1 || v > 1000 {
                return Err("maxTurns must be 1..1000".into());
            }
        }
        if let Some(v) = self.max_invocations {
            if v < 1 || v > 1000 {
                return Err("maxInvocations must be 1..1000".into());
            }
        }
        let max_lifetime = if *kind == RunnerKind::Goal {
            MAX_GOAL_LIFETIME_MS
        } else {
            MAX_LIFETIME_MS
        };
        if self.lifetime_ms < MIN_LIFETIME_MS || self.lifetime_ms > max_lifetime {
            return Err(if *kind == RunnerKind::Goal {
                "lifetime 1m..24h for a goal".into()
            } else {
                "lifetime 1m..30d for a loop".into()
            });
        }
        if let Some(c) = self.max_cost_micros {
            if c < 10_000 || c > 1_000_000_000 {
                return Err("cost $0.01..$1000".into());
            }
        }
        Ok(())
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerUsage {
    pub turns: u32,
    pub invocations: u32,
    #[serde(default)]
    pub cost_micros: Option<u64>,
    #[serde(default)]
    pub unknown_cost_turns: u32,
    pub elapsed_ms: u64,
}

impl Default for RunnerUsage {
    fn default() -> Self {
        Self {
            turns: 0,
            invocations: 0,
            cost_micros: None,
            unknown_cost_turns: 0,
            elapsed_ms: 0,
        }
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerCriteria {
    pub id: String,
    pub status: String, // pending|done|failed
    pub evidence: Vec<String>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerCheckpoint {
    pub done: String,
    pub next: String,
    #[serde(default)]
    pub blocker: Option<String>,
    #[serde(default)]
    pub criteria: Vec<RunnerCriteria>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerCheckResult {
    pub id: String,
    pub attempt_id: String,
    pub passed: bool,
    pub output: String,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerSnapshot {
    pub schema_version: u32,
    pub id: String,
    pub room_id: String,
    pub revision: u64,
    pub generation: u64,
    pub kind: RunnerKind,
    pub phase: RunnerPhase,
    pub reason: RunnerReason,
    /// Which guard the pause was, so a soft check-in and a hard wall read
    /// differently. Cleared on resume.
    #[serde(default)]
    pub limit_kind: Option<RunnerLimitKind>,
    #[serde(default)]
    pub objective: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub interval_seconds: Option<u64>,
    #[serde(default)]
    pub workers: Vec<String>,
    #[serde(default)]
    pub checker: Option<String>,
    #[serde(default)]
    pub checkpoint: Option<RunnerCheckpoint>,
    pub limits: RunnerLimits,
    pub usage: RunnerUsage,
    pub started_at: u64,
    /// Start of the current check-in window. `usage` stays cumulative while this
    /// moves forward on every soft resume, so a long run keeps its totals and
    /// still gets a fresh window instead of re-pausing on the same numbers.
    #[serde(default)]
    pub window_started_at: u64,
    /// Turns or runs spent inside the current window.
    #[serde(default)]
    pub window_turns: u32,
    /// Automatic check-ins so far, so each thread line reads differently.
    #[serde(default)]
    pub check_in_count: u32,
    pub deadline_at: u64,
    #[serde(default)]
    pub next_run_at: Option<u64>,
    #[serde(default)]
    pub pending_request_id: Option<String>,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub consecutive_unchanged: u32,
    #[serde(default)]
    pub in_flight: Option<String>,
    #[serde(default)]
    pub worker_index: usize,
    #[serde(default)]
    pub reply_seqs: Vec<usize>,
    #[serde(default)]
    pub checks: Vec<super::checks::ConfiguredCheck>,
    #[serde(default)]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub accounted: Vec<String>,
    #[serde(default)]
    pub check_results: Vec<RunnerCheckResult>,
    #[serde(default)]
    pub made_change: bool,
}

impl RunnerSnapshot {
    pub fn is_terminal(&self) -> bool {
        matches!(self.phase, RunnerPhase::Completed | RunnerPhase::Ended)
    }
    pub fn is_active(&self) -> bool {
        !self.is_terminal()
    }
    /// Measurable spend guard. Unlike a turn or time check-in, resume must not
    /// raise this by itself: the user has to say how much more to spend.
    pub fn spend_cap_reached(&self) -> bool {
        self.limits
            .max_cost_micros
            .zip(self.usage.cost_micros)
            .is_some_and(|(cap, used)| used >= cap)
    }
    /// Invocation guard: also hard, because it bounds calls rather than turns.
    pub fn invocation_cap_reached(&self) -> bool {
        self.limits
            .max_invocations
            .is_some_and(|cap| self.usage.invocations >= cap)
    }
    /// Soft turn/time check-in. Resume may extend the window and carry on.
    pub fn check_in_due(&self, now_ms: u64) -> bool {
        let window = self.window_started_at.max(self.started_at);
        now_ms >= self.deadline_at
            || now_ms.saturating_sub(window) >= self.limits.lifetime_ms
            || (self.kind == RunnerKind::Goal || self.worker_index == 0)
                && self
                    .limits
                    .max_turns
                    .is_some_and(|cap| self.window_turns >= cap)
    }
    /// Extend the check-in window so a soft pause can be resumed cleanly.
    /// Totals in `usage` are untouched; only the window moves.
    /// Which guard is exhausted right now, if any. Hard walls win, because they
    /// cannot be cleared by waiting.
    pub fn reached_limit_kind(&self, now_ms: u64) -> Option<RunnerLimitKind> {
        if self.spend_cap_reached() {
            return Some(RunnerLimitKind::Cost);
        }
        if self.invocation_cap_reached() {
            return Some(RunnerLimitKind::Invocations);
        }
        if self.check_in_due(now_ms) {
            return Some(RunnerLimitKind::CheckIn);
        }
        None
    }
    pub fn extend_check_in(&mut self, now_ms: u64) {
        // The configured cap stays as configured; only the window moves on, so a
        // resumed run gets a fresh window instead of a quietly raised limit.
        self.limit_kind = None;
        self.window_started_at = now_ms;
        self.window_turns = 0;
        // Renew the deadline from the new window even when the old one had not
        // run out yet, so a resume one minute before expiry is not due again a
        // minute later.
        self.deadline_at = now_ms.saturating_add(self.limits.lifetime_ms);
    }
}

#[derive(Debug, Clone)]
pub enum RunnerEvent {
    Pause {
        reason: RunnerReason,
    },
    Resume,
    End {
        reason: RunnerReason,
    },
    Waiting {
        request_id: String,
        reason: RunnerReason,
    },
    Resolved,
    TurnCompleted {
        checkpoint: RunnerCheckpoint,
        cost_micros: Option<u64>,
        attempt_id: String,
        generation: u64,
    },
    LoopRunCompleted {
        cost_micros: Option<u64>,
        attempt_id: String,
        generation: u64,
    },
    LimitHit {
        reason: RunnerReason,
    },
    Completed,
    Failed {
        reason: RunnerReason,
    },
    ConfigChanged,
    Recovery,
    HumanMessage,
}

#[derive(Debug, Clone)]
pub struct RunnerTransition {
    pub snapshot: RunnerSnapshot,
    pub dispatch: bool,
}

#[derive(Debug)]
pub enum RunnerError {
    StaleGeneration { expected: u64, got: u64 },
    TerminalReject,
    Invalid(String),
}

pub fn parse_interval_seconds(raw: &str) -> Result<u64, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Interval required, e.g. 10m".into());
    }
    if !raw.is_ascii() {
        return Err("Interval must use a number and s, m or h".into());
    }
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return Err("Invalid interval".into());
    }
    let unit = bytes[bytes.len() - 1] as char;
    let num_str = &raw[..raw.len() - 1];
    if !matches!(unit, 's' | 'm' | 'h' | 'S' | 'M' | 'H') {
        return Err(format!(
            "Invalid interval \"{raw}\": expected <number><s|m|h>, e.g. 10m"
        ));
    }
    // Reject fractional, non-digit
    if num_str.is_empty() || !num_str.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!(
            "Invalid interval \"{raw}\": must be positive integer"
        ));
    }
    let n: u64 = num_str
        .parse()
        .map_err(|_| format!("Invalid interval \"{raw}\""))?;
    if n == 0 {
        return Err(format!("Invalid interval \"{raw}\": must be >0"));
    }
    let seconds = match unit.to_ascii_lowercase() {
        's' => n,
        'm' => n.checked_mul(60).ok_or("interval overflow")?,
        'h' => n.checked_mul(3600).ok_or("interval overflow")?,
        _ => unreachable!(),
    };
    if seconds < MIN_INTERVAL_S {
        return Err(format!("Interval \"{raw}\" too short: minimum 10s"));
    }
    if seconds > MAX_INTERVAL_S {
        return Err(format!("Interval \"{raw}\" too long: maximum 24h"));
    }
    Ok(seconds)
}

pub fn reduce(
    mut snapshot: RunnerSnapshot,
    event: RunnerEvent,
    now_ms: u64,
) -> Result<RunnerTransition, RunnerError> {
    if snapshot.schema_version != SCHEMA_VERSION {
        return Err(RunnerError::Invalid(format!(
            "unsupported schemaVersion {}",
            snapshot.schema_version
        )));
    }
    // Terminal guard for attempt completions
    match &event {
        RunnerEvent::TurnCompleted {
            generation,
            attempt_id: _,
            ..
        }
        | RunnerEvent::LoopRunCompleted {
            generation,
            attempt_id: _,
            ..
        } => {
            if *generation != snapshot.generation {
                return Err(RunnerError::StaleGeneration {
                    expected: snapshot.generation,
                    got: *generation,
                });
            }
            if snapshot.is_terminal() {
                return Err(RunnerError::TerminalReject);
            }
        }
        _ => {}
    }

    let mut dispatch = false;

    match event {
        RunnerEvent::Pause { reason } => {
            if snapshot.is_terminal() {
                return Err(RunnerError::TerminalReject);
            }
            snapshot.phase = RunnerPhase::Paused;
            snapshot.reason = reason;
            // pending_request_id survives
        }
        RunnerEvent::Resume => {
            if snapshot.is_terminal() {
                return Err(RunnerError::TerminalReject);
            }
            // If there is a pending request, go to waiting, not running
            if snapshot.pending_request_id.is_some() {
                snapshot.phase = RunnerPhase::Waiting;
                if matches!(snapshot.reason, RunnerReason::None | RunnerReason::Human) {
                    snapshot.reason = RunnerReason::Approval;
                }
            } else {
                if snapshot.kind == RunnerKind::Loop && snapshot.phase == RunnerPhase::Paused {
                    snapshot.phase = RunnerPhase::Scheduled;
                    // schedule fresh interval on resume handled by caller
                } else {
                    snapshot.phase = RunnerPhase::Running;
                }
                snapshot.reason = RunnerReason::None;
                dispatch = true;
            }
            snapshot.limit_kind = None;
        }
        RunnerEvent::End { reason } => {
            snapshot.phase = RunnerPhase::Ended;
            snapshot.reason = reason;
            snapshot.generation += 1;
            snapshot.pending_request_id = None;
            snapshot.next_run_at = None;
            snapshot.limit_kind = None;
        }
        RunnerEvent::Waiting { request_id, reason } => {
            if snapshot.is_terminal() {
                return Err(RunnerError::TerminalReject);
            }
            snapshot.phase = RunnerPhase::Waiting;
            snapshot.reason = reason;
            snapshot.pending_request_id = Some(request_id);
        }
        RunnerEvent::Resolved => {
            if snapshot.is_terminal() {
                return Err(RunnerError::TerminalReject);
            }
            snapshot.pending_request_id = None;
            if snapshot.phase == RunnerPhase::Waiting {
                snapshot.phase = RunnerPhase::Paused;
                snapshot.reason = RunnerReason::None;
            }
        }
        RunnerEvent::TurnCompleted {
            checkpoint,
            cost_micros,
            ..
        } => {
            // Check for unchanged checkpoint for stuck detection (goal only)
            let is_same = if let Some(prev) = &snapshot.checkpoint {
                prev.done == checkpoint.done
                    && prev.next == checkpoint.next
                    && prev.blocker == checkpoint.blocker
                    && prev.criteria.len() == checkpoint.criteria.len()
                    && prev
                        .criteria
                        .iter()
                        .zip(&checkpoint.criteria)
                        .all(|(a, b)| a.id == b.id && a.status == b.status)
            } else {
                false
            };

            snapshot.checkpoint = Some(checkpoint);
            snapshot.usage.turns += 1;
            snapshot.usage.invocations += 1; // simplified: per turn 1 invocation; include checker later via usage accounting
            if let Some(c) = cost_micros {
                if let Some(existing) = snapshot.usage.cost_micros {
                    snapshot.usage.cost_micros = Some(existing + c);
                } else if snapshot.usage.cost_micros.is_none()
                    && snapshot.usage.unknown_cost_turns == 0
                {
                    snapshot.usage.cost_micros = Some(c);
                } else {
                    if snapshot.usage.cost_micros.is_some() {
                        snapshot.usage.cost_micros = Some(snapshot.usage.cost_micros.unwrap() + c);
                    } else {
                        snapshot.usage.cost_micros = Some(c);
                    }
                }
            } else {
                snapshot.usage.unknown_cost_turns += 1;
            }
            snapshot.usage.elapsed_ms = now_ms.saturating_sub(snapshot.started_at);
            snapshot.revision += 1;

            // Stuck detection: after two consecutive unchanged goal turns with same checkpoint and no new evidence
            if is_same && snapshot.kind == RunnerKind::Goal {
                snapshot.consecutive_unchanged += 1;
                if snapshot.consecutive_unchanged >= 2 {
                    snapshot.phase = RunnerPhase::Paused;
                    snapshot.reason = RunnerReason::Stuck;
                    dispatch = false;
                } else {
                    dispatch = true;
                }
            } else {
                snapshot.consecutive_unchanged = if is_same {
                    snapshot.consecutive_unchanged
                } else {
                    0
                };
                dispatch = true;
            }
        }
        RunnerEvent::LoopRunCompleted { cost_micros, .. } => {
            snapshot.usage.turns += 1;
            snapshot.usage.invocations += snapshot.workers.len() as u32; // per run = workers
            if snapshot.checker.is_some() {
                snapshot.usage.invocations += 1;
            }
            if let Some(c) = cost_micros {
                snapshot.usage.cost_micros = Some(snapshot.usage.cost_micros.unwrap_or(0) + c);
            } else {
                snapshot.usage.unknown_cost_turns += 1;
            }
            snapshot.usage.elapsed_ms = now_ms.saturating_sub(snapshot.started_at);
            snapshot.revision += 1;
        }
        RunnerEvent::LimitHit { reason } => {
            snapshot.phase = RunnerPhase::Paused;
            snapshot.reason = reason;
        }
        RunnerEvent::Completed => {
            snapshot.phase = RunnerPhase::Completed;
            snapshot.reason = RunnerReason::Completed;
            snapshot.generation += 1;
            snapshot.next_run_at = None;
        }
        RunnerEvent::Failed { reason } => {
            snapshot.phase = RunnerPhase::Paused;
            snapshot.reason = reason;
        }
        RunnerEvent::ConfigChanged => {
            snapshot.phase = RunnerPhase::Paused;
            snapshot.reason = RunnerReason::Configuration;
        }
        RunnerEvent::Recovery => {
            snapshot.phase = RunnerPhase::Paused;
            snapshot.reason = RunnerReason::Recovery;
        }
        RunnerEvent::HumanMessage => {
            // pause or keep paused, preserve pending
            if !snapshot.is_terminal() && snapshot.phase != RunnerPhase::Paused {
                snapshot.phase = RunnerPhase::Paused;
                snapshot.reason = RunnerReason::Human;
            }
        }
    }

    Ok(RunnerTransition { snapshot, dispatch })
}

// Helpers for validation of start
pub fn can_start_new(existing: Option<&RunnerSnapshot>) -> bool {
    match existing {
        None => true,
        Some(s) => s.is_terminal() || s.dismissed,
    }
}

pub fn validate_start(snapshot: &RunnerSnapshot) -> Result<(), String> {
    snapshot.limits.validate_for_kind(&snapshot.kind)?;
    if snapshot.workers.is_empty() {
        return Err("at least one worker required".into());
    }
    let unique: std::collections::HashSet<_> = snapshot.workers.iter().collect();
    if unique.len() != snapshot.workers.len() {
        return Err("duplicate worker".into());
    }
    if snapshot
        .checker
        .as_ref()
        .is_some_and(|c| unique.contains(c))
    {
        return Err("checker must differ from workers".into());
    }
    if snapshot.kind == RunnerKind::Loop
        && !snapshot
            .interval_seconds
            .is_some_and(|s| (10..=86400).contains(&s))
    {
        return Err("interval must be 10s..24h".into());
    }
    if snapshot.checks.len() > 10 {
        return Err("At most 10 configured checks".into());
    }
    for check in &snapshot.checks {
        check.validate()?;
    }
    let total_needed = snapshot.workers.len() + if snapshot.checker.is_some() { 1 } else { 0 };
    if total_needed == 0 {
        return Err("at least one worker required".into());
    }
    if let Some(max_inv) = snapshot.limits.max_invocations {
        if (total_needed as u32) > max_inv {
            return Err(format!(
                "workers ({}) + checker exceed maxInvocations {}",
                total_needed, max_inv
            ));
        }
    }
    if snapshot.kind == RunnerKind::Goal {
        if snapshot
            .objective
            .as_ref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
        {
            return Err("objective required".into());
        }
    } else {
        if snapshot.interval_seconds.is_none() {
            return Err("interval required".into());
        }
        if snapshot
            .prompt
            .as_ref()
            .map(|s| s.trim().is_empty())
            .unwrap_or(true)
        {
            return Err("prompt required".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_snapshot(kind: RunnerKind) -> RunnerSnapshot {
        let is_loop = kind == RunnerKind::Loop;
        RunnerSnapshot {
            schema_version: SCHEMA_VERSION,
            id: "r1".into(),
            room_id: "room1".into(),
            revision: 1,
            generation: 1,
            kind,
            phase: RunnerPhase::Running,
            reason: RunnerReason::None,
            limit_kind: None,
            objective: Some("fix bug".into()),
            prompt: if is_loop { Some("check".into()) } else { None },
            interval_seconds: if is_loop { Some(600) } else { None },
            workers: vec!["w1".into()],
            checker: None,
            checkpoint: None,
            limits: RunnerLimits::default_limits(),
            usage: RunnerUsage::default(),
            started_at: 1000,
            window_started_at: 1000,
            window_turns: 0,
            check_in_count: 0,
            deadline_at: 1000 + DEFAULT_LIFETIME_MS,
            next_run_at: None,
            pending_request_id: None,
            dismissed: false,
            consecutive_unchanged: 0,
            in_flight: None,
            worker_index: 0,
            reply_seqs: vec![],
            checks: vec![],
            changed_paths: vec![],
            accounted: vec![],
            check_results: vec![],
            made_change: false,
        }
    }

    #[test]
    fn pending_need_survives_pause_resume() {
        let mut snap = base_snapshot(RunnerKind::Goal);
        snap.pending_request_id = Some("req-1".into());
        snap.phase = RunnerPhase::Waiting;
        snap.reason = RunnerReason::Approval;

        let paused = reduce(
            snap.clone(),
            RunnerEvent::Pause {
                reason: RunnerReason::Approval,
            },
            2000,
        )
        .unwrap()
        .snapshot;
        assert_eq!(
            paused.pending_request_id,
            Some("req-1".into()),
            "pending should survive pause"
        );
        assert_eq!(paused.phase, RunnerPhase::Paused);

        let resumed = reduce(paused, RunnerEvent::Resume, 3000).unwrap().snapshot;
        assert_eq!(
            resumed.pending_request_id,
            Some("req-1".into()),
            "pending should survive resume to waiting"
        );
        assert_eq!(resumed.phase, RunnerPhase::Waiting);
    }

    #[test]
    fn terminal_rejects_old_attempt() {
        let mut snap = base_snapshot(RunnerKind::Goal);
        snap.phase = RunnerPhase::Completed;
        snap.generation = 2;

        let res = reduce(
            snap.clone(),
            RunnerEvent::TurnCompleted {
                checkpoint: RunnerCheckpoint {
                    done: "d".into(),
                    next: "n".into(),
                    blocker: None,
                    criteria: vec![],
                },
                cost_micros: Some(100),
                attempt_id: "a1".into(),
                generation: 1,
            },
            4000,
        );
        assert!(matches!(
            res,
            Err(RunnerError::StaleGeneration { .. }) | Err(RunnerError::TerminalReject)
        ));
        // also generation mismatch on active should be stale
        let mut active = base_snapshot(RunnerKind::Goal);
        active.generation = 2;
        let res2 = reduce(
            active,
            RunnerEvent::TurnCompleted {
                checkpoint: RunnerCheckpoint {
                    done: "d".into(),
                    next: "n".into(),
                    blocker: None,
                    criteria: vec![],
                },
                cost_micros: None,
                attempt_id: "a2".into(),
                generation: 1,
            },
            5000,
        );
        assert!(matches!(res2, Err(RunnerError::StaleGeneration { .. })));
    }

    #[test]
    fn unknown_cost_remains_null() {
        let snap = base_snapshot(RunnerKind::Goal);
        let after = reduce(
            snap,
            RunnerEvent::TurnCompleted {
                checkpoint: RunnerCheckpoint {
                    done: "d".into(),
                    next: "n".into(),
                    blocker: None,
                    criteria: vec![],
                },
                cost_micros: None,
                attempt_id: "a".into(),
                generation: 1,
            },
            2000,
        )
        .unwrap()
        .snapshot;
        assert_eq!(after.usage.cost_micros, None);
        assert_eq!(after.usage.unknown_cost_turns, 1);
    }

    #[test]
    fn limits_include_checker() {
        let mut snap = base_snapshot(RunnerKind::Goal);
        snap.workers = vec!["w1".into(), "w2".into()];
        snap.checker = Some("c1".into());
        snap.limits.max_invocations = Some(2); // needs 3
        let err = validate_start(&snap);
        assert!(
            err.is_err(),
            "should fail when workers+checker > maxInvocations"
        );
        snap.limits.max_invocations = Some(3);
        assert!(validate_start(&snap).is_ok());
    }

    #[test]
    fn finished_history_permits_new_start() {
        let completed = RunnerSnapshot {
            phase: RunnerPhase::Completed,
            ..base_snapshot(RunnerKind::Goal)
        };
        assert!(can_start_new(Some(&completed)));
        let running = base_snapshot(RunnerKind::Goal);
        assert!(!can_start_new(Some(&running)));
        assert!(can_start_new(None));
    }

    #[test]
    fn versioned_golden_case() {
        let json = r#"{"schemaVersion":1,"id":"r1","roomId":"room1","revision":1,"generation":1,"kind":"goal","phase":"running","reason":"none","objective":"fix","workers":["w1"],"limits":{"schemaVersion":1,"maxTurns":30,"maxInvocations":120,"lifetimeMs":7200000,"maxCostMicros":5000000},"usage":{"turns":0,"invocations":0,"costMicros":null,"unknownCostTurns":0,"elapsedMs":0},"startedAt":1000,"deadlineAt":7201000}"#;
        let snap: RunnerSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snap.schema_version, 1);
    }

    #[test]
    fn unknown_version_rejected() {
        let json = r#"{"schemaVersion":99,"id":"r1","roomId":"room1","revision":1,"generation":1,"kind":"goal","phase":"running","reason":"none","workers":["w1"],"limits":{"schemaVersion":99,"maxTurns":30,"maxInvocations":120,"lifetimeMs":7200000},"usage":{"turns":0,"invocations":0,"elapsedMs":0},"startedAt":1000,"deadlineAt":7201000}"#;
        let snap: Result<RunnerSnapshot, _> = serde_json::from_str(json);
        // serde will parse unknown version but validate should reject
        if let Ok(s) = snap {
            assert!(s.limits.validate().is_err());
            let res = reduce(
                s,
                RunnerEvent::Pause {
                    reason: RunnerReason::Human,
                },
                2000,
            );
            assert!(res.is_err());
        }
    }

    #[test]
    fn interval_parsing() {
        assert_eq!(parse_interval_seconds("10s").unwrap(), 10);
        assert_eq!(parse_interval_seconds("24h").unwrap(), 24 * 3600);
        assert!(parse_interval_seconds("9s").is_err());
        assert!(parse_interval_seconds("0m").is_err());
        assert!(parse_interval_seconds("1.5m").is_err());
        assert!(parse_interval_seconds("25h").is_err());
    }
}
