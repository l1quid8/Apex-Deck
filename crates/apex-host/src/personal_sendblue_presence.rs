//! Best-effort read receipts and typing indicators for Sendblue (iMessage).
//!
//! Neither endpoint is allowed to fail inbound delivery, block outbound replies,
//! or taint `State.last_error`: network glitches and non-2xx responses are
//! absorbed silently, 4xx / 503 refusals (common on shared free lines or older
//! worker firmware) enter a 30-minute cooldown instead of retrying every pass,
//! and no call ever leaves the machine while the assistant is paused, archived,
//! non-local, or in `privacy.local_only` mode.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;

use crate::personal::{now, EventState, PersonalAssistant, TaskStatus};
use crate::personal_sendblue::{Configure, Keys};

const PRESENCE_TIMEOUT: Duration = Duration::from_secs(5);
const TYPING_MAX_DURATION_MS: u64 = 60_000;
/// Refresh `state: "start"` at most once every 45 seconds so long tool runs
/// keep the `…` bubble alive without spamming Sendblue.
pub(crate) const TYPING_REFRESH_MS: u64 = 45_000;
/// Cooldown after a 4xx (e.g. 403 unverified free-tier contact, 422 unsupported
/// line) or 503 (older line firmware) response so we stop hammering refused
/// presence endpoints.
pub(crate) const PRESENCE_REFUSAL_COOLDOWN_MS: u64 = 30 * 60_000;
const MAX_RETRY_AFTER_MS: u64 = 2 * 60 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TypingState {
    Start,
    Stop,
}

impl TypingState {
    fn as_str(self) -> &'static str {
        match self {
            TypingState::Start => "start",
            TypingState::Stop => "stop",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresenceOutcome {
    Ok,
    Refused { cooldown_ms: u64 },
    Transient,
}

fn classify_response(response: &reqwest::Response) -> PresenceOutcome {
    let code = response.status().as_u16();
    if (200..300).contains(&code) {
        return PresenceOutcome::Ok;
    }
    if (400..500).contains(&code) || code == 503 {
        let retry_after_ms = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|secs| (secs.saturating_mul(1_000)).min(MAX_RETRY_AFTER_MS))
            .unwrap_or(0);
        return PresenceOutcome::Refused {
            cooldown_ms: PRESENCE_REFUSAL_COOLDOWN_MS.max(retry_after_ms),
        };
    }
    PresenceOutcome::Transient
}

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(PRESENCE_TIMEOUT)
        .user_agent("apex-deck-assistant")
        .build()
        .ok()
}

/// Best-effort `POST /api/mark-read`.
pub(crate) async fn mark_read(base: &str, keys: &Keys, cfg: &Configure) -> PresenceOutcome {
    let Some(http) = client() else {
        return PresenceOutcome::Transient;
    };
    let Ok(response) = http
        .post(format!("{base}/api/mark-read"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .json(&json!({
            "number": cfg.owner_number,
            "from_number": cfg.sendblue_number,
        }))
        .send()
        .await
    else {
        return PresenceOutcome::Transient;
    };
    classify_response(&response)
}

/// Best-effort `POST /api/send-typing-indicator`.
pub(crate) async fn send_typing_indicator(
    base: &str,
    keys: &Keys,
    cfg: &Configure,
    state: TypingState,
) -> PresenceOutcome {
    let Some(http) = client() else {
        return PresenceOutcome::Transient;
    };
    let Ok(response) = http
        .post(format!("{base}/api/send-typing-indicator"))
        .header("sb-api-key-id", &keys.id)
        .header("sb-api-secret-key", &keys.secret)
        .json(&json!({
            "number": cfg.owner_number,
            "from_number": cfg.sendblue_number,
            "state": state.as_str(),
            "max_duration_ms": TYPING_MAX_DURATION_MS,
        }))
        .send()
        .await
    else {
        return PresenceOutcome::Transient;
    };
    classify_response(&response)
}

/// Whether any Sendblue-tracked event (`Received`/`Processing`) or child task
/// (`Queued`/`Running`) is still active for this assistant.
pub(crate) fn has_active_tracked_work(
    assistant: &PersonalAssistant,
    tracked: &HashSet<String>,
) -> bool {
    assistant.events.iter().any(|event| {
        tracked.contains(&event.id)
            && matches!(event.state, EventState::Received | EventState::Processing)
    }) || assistant.tasks.iter().any(|task| {
        task.deleted_at.is_none()
            && tracked.contains(&task.from_event)
            && matches!(task.status, TaskStatus::Queued | TaskStatus::Running)
    })
}

/// Whether a Sendblue-tracked event is actively `Processing` or has a child
/// task `Queued`/`Running` (used to adopt typing refresh after a process
/// restart without firing on synthetic idle `Received` fixtures that already
/// hold a reply).
pub(crate) fn has_in_flight_execution(
    assistant: &PersonalAssistant,
    tracked: &HashSet<String>,
) -> bool {
    assistant.events.iter().any(|event| {
        tracked.contains(&event.id) && event.state == EventState::Processing
    }) || assistant.tasks.iter().any(|task| {
        task.deleted_at.is_none()
            && tracked.contains(&task.from_event)
            && matches!(task.status, TaskStatus::Queued | TaskStatus::Running)
    })
}

#[derive(Clone, Debug)]
struct Session {
    sendblue_number: String,
    owner_number: String,
    active: bool,
    last_started_at: u64,
    mark_read_blocked_until: u64,
    typing_blocked_until: u64,
}

impl Session {
    fn new(cfg: &Configure) -> Self {
        Self {
            sendblue_number: cfg.sendblue_number.clone(),
            owner_number: cfg.owner_number.clone(),
            active: false,
            last_started_at: 0,
            mark_read_blocked_until: 0,
            typing_blocked_until: 0,
        }
    }

    fn matches(&self, cfg: &Configure) -> bool {
        self.sendblue_number == cfg.sendblue_number && self.owner_number == cfg.owner_number
    }
}

/// In-memory per-assistant presence state. Lives on `Schedule` inside `Host` so
/// it needs no disk writes and resets cleanly on restart, configure, or disconnect.
#[derive(Default)]
pub(crate) struct PresenceTracker {
    sessions: Mutex<HashMap<String, Session>>,
}

impl PresenceTracker {
    pub(crate) fn mark_read_allowed(&self, assistant_id: &str, cfg: &Configure, at: u64) -> bool {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match sessions.get(assistant_id) {
            Some(session) if session.matches(cfg) => at >= session.mark_read_blocked_until,
            _ => true,
        }
    }

    pub(crate) fn typing_allowed(&self, assistant_id: &str, cfg: &Configure, at: u64) -> bool {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match sessions.get(assistant_id) {
            Some(session) if session.matches(cfg) => at >= session.typing_blocked_until,
            _ => true,
        }
    }

    pub(crate) fn record_mark_read_outcome(
        &self,
        assistant_id: &str,
        cfg: &Configure,
        outcome: PresenceOutcome,
        at: u64,
    ) {
        let PresenceOutcome::Refused { cooldown_ms } = outcome else {
            return;
        };
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = sessions
            .entry(assistant_id.to_owned())
            .or_insert_with(|| Session::new(cfg));
        if !entry.matches(cfg) {
            *entry = Session::new(cfg);
        }
        entry.mark_read_blocked_until = at.saturating_add(cooldown_ms);
    }

    pub(crate) fn record_typing_start_outcome(
        &self,
        assistant_id: &str,
        cfg: &Configure,
        outcome: PresenceOutcome,
        at: u64,
    ) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = sessions
            .entry(assistant_id.to_owned())
            .or_insert_with(|| Session::new(cfg));
        if !entry.matches(cfg) {
            *entry = Session::new(cfg);
        }
        match outcome {
            PresenceOutcome::Ok => {
                entry.active = true;
                entry.last_started_at = at;
            }
            PresenceOutcome::Refused { cooldown_ms } => {
                entry.active = false;
                entry.typing_blocked_until = at.saturating_add(cooldown_ms);
            }
            PresenceOutcome::Transient => {
                // Keep any prior active state untouched, but advance `last_started_at`
                // so a transient 500 during refresh waits another 45s instead of 5s.
                entry.last_started_at = at;
            }
        }
    }

    pub(crate) fn should_refresh(
        &self,
        assistant_id: &str,
        cfg: &Configure,
        at: u64,
        active_work: bool,
        adopt_without_session: bool,
    ) -> bool {
        if !active_work {
            return false;
        }
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match sessions.get(assistant_id) {
            Some(session) if session.matches(cfg) => {
                if at < session.typing_blocked_until {
                    return false;
                }
                if session.active {
                    at.saturating_sub(session.last_started_at) >= TYPING_REFRESH_MS
                } else {
                    adopt_without_session
                        && (session.last_started_at == 0
                            || at.saturating_sub(session.last_started_at) >= TYPING_REFRESH_MS)
                }
            }
            _ => adopt_without_session,
        }
    }

    pub(crate) fn take_active_for_stop(&self, assistant_id: &str, cfg: &Configure, at: u64) -> bool {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(session) = sessions.get_mut(assistant_id) else {
            return false;
        };
        let was_active = session.active && session.matches(cfg) && at >= session.typing_blocked_until;
        session.active = false;
        was_active
    }

    /// Fire best-effort `mark-read` and `typing start` after accepting an
    /// inbound message, respecting any active 4xx/503 refusal cooldowns.
    pub(crate) async fn on_inbound_accepted(
        &self,
        assistant_id: &str,
        base: &str,
        keys: &Keys,
        cfg: &Configure,
    ) {
        let at = now();
        if self.mark_read_allowed(assistant_id, cfg, at) {
            let outcome = mark_read(base, keys, cfg).await;
            self.record_mark_read_outcome(assistant_id, cfg, outcome, now());
        }
        let at = now();
        if self.typing_allowed(assistant_id, cfg, at) {
            let outcome = send_typing_indicator(base, keys, cfg, TypingState::Start).await;
            self.record_typing_start_outcome(assistant_id, cfg, outcome, now());
        }
    }

    /// Refresh `typing start` every 45s while tracked work remains active, or
    /// send `typing stop` once all replies have gone out and work has settled.
    pub(crate) async fn sync_after_deliver(
        &self,
        assistant_id: &str,
        base: &str,
        keys: &Keys,
        cfg: &Configure,
        active_work: bool,
        more_pending: bool,
        adopt_without_session: bool,
    ) {
        let at = now();
        if active_work || more_pending {
            if self.should_refresh(assistant_id, cfg, at, active_work, adopt_without_session) {
                let outcome = send_typing_indicator(base, keys, cfg, TypingState::Start).await;
                self.record_typing_start_outcome(assistant_id, cfg, outcome, now());
            }
        } else if self.take_active_for_stop(assistant_id, cfg, at) {
            let outcome = send_typing_indicator(base, keys, cfg, TypingState::Stop).await;
            if let PresenceOutcome::Refused { cooldown_ms } = outcome {
                self.record_typing_start_outcome(
                    assistant_id,
                    cfg,
                    PresenceOutcome::Refused { cooldown_ms },
                    now(),
                );
            }
        }
    }

    pub(crate) fn clear(&self, assistant_id: &str) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        sessions.remove(assistant_id);
    }

    #[cfg(test)]
    pub(crate) fn is_active(&self, assistant_id: &str) -> bool {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        sessions
            .get(assistant_id)
            .is_some_and(|session| session.active)
    }

    #[cfg(test)]
    pub(crate) fn backdate_for_test(&self, assistant_id: &str, elapsed_ms: u64) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(session) = sessions.get_mut(assistant_id) {
            session.last_started_at = session.last_started_at.saturating_sub(elapsed_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cfg() -> Configure {
        Configure {
            sendblue_number: "+15551234567".into(),
            owner_number: "+15559876543".into(),
            enabled: true,
            ..Configure::default()
        }
    }

    #[test]
    fn tracker_throttles_refresh_to_45s_backs_off_on_refusal_and_invalidates_on_number_change() {
        let tracker = PresenceTracker::default();
        let cfg = sample_cfg();

        assert!(!tracker.take_active_for_stop("a", &cfg, 1_000));
        tracker.record_typing_start_outcome("a", &cfg, PresenceOutcome::Ok, 1_000);
        assert!(tracker.is_active("a"));
        assert!(!tracker.should_refresh("a", &cfg, 45_999, true, false));
        assert!(tracker.should_refresh("a", &cfg, 46_000, true, false));
        assert!(!tracker.should_refresh("a", &cfg, 50_000, false, false));

        // Free-line 403/422 on mark-read and 503 on typing suppress retries for 30 minutes.
        tracker.record_mark_read_outcome(
            "a",
            &cfg,
            PresenceOutcome::Refused {
                cooldown_ms: PRESENCE_REFUSAL_COOLDOWN_MS,
            },
            10_000,
        );
        assert!(!tracker.mark_read_allowed("a", &cfg, 10_000 + PRESENCE_REFUSAL_COOLDOWN_MS - 1));
        assert!(tracker.mark_read_allowed("a", &cfg, 10_000 + PRESENCE_REFUSAL_COOLDOWN_MS));

        tracker.record_typing_start_outcome(
            "a",
            &cfg,
            PresenceOutcome::Refused {
                cooldown_ms: PRESENCE_REFUSAL_COOLDOWN_MS,
            },
            10_000,
        );
        assert!(!tracker.is_active("a"));
        assert!(!tracker.typing_allowed("a", &cfg, 60_000));
        assert!(!tracker.should_refresh("a", &cfg, 60_000, true, true));
        assert!(!tracker.take_active_for_stop("a", &cfg, 60_000));

        // Changing numbers resets cooldowns and never sends `stop` to the new recipient.
        let rotated = Configure {
            owner_number: "+15550001111".into(),
            ..cfg
        };
        assert!(tracker.mark_read_allowed("a", &rotated, 60_000));
        assert!(tracker.typing_allowed("a", &rotated, 60_000));
        assert!(!tracker.take_active_for_stop("a", &rotated, 60_000));
    }
}
