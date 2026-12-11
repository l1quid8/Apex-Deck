//! Best-effort read receipts and typing indicators for Sendblue (iMessage).
//!
//! Neither endpoint is allowed to fail inbound delivery, block outbound replies,
//! or taint `State.last_error`: network glitches and non-2xx responses are
//! absorbed silently, and no call ever leaves the machine while the assistant is
//! paused, archived, non-local, or in `privacy.local_only` mode.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;

use crate::personal::{EventState, PersonalAssistant, TaskStatus};
use crate::personal_sendblue::{Configure, Keys};

const PRESENCE_TIMEOUT: Duration = Duration::from_secs(5);
const TYPING_MAX_DURATION_MS: u64 = 60_000;
/// Refresh `state: "start"` at most once every 45 seconds so long tool runs
/// keep the `…` bubble alive without spamming Sendblue.
pub(crate) const TYPING_REFRESH_MS: u64 = 45_000;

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

fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(PRESENCE_TIMEOUT)
        .user_agent("apex-deck-assistant")
        .build()
        .ok()
}

/// Best-effort `POST /api/mark-read`.
pub(crate) async fn mark_read(base: &str, keys: &Keys, cfg: &Configure) -> bool {
    let Some(http) = client() else {
        return false;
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
        return false;
    };
    response.status().is_success()
}

/// Best-effort `POST /api/send-typing-indicator`.
pub(crate) async fn send_typing_indicator(
    base: &str,
    keys: &Keys,
    cfg: &Configure,
    state: TypingState,
) -> bool {
    let Some(http) = client() else {
        return false;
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
        return false;
    };
    response.status().is_success()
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
}

impl Session {
    fn matches(&self, cfg: &Configure) -> bool {
        self.sendblue_number == cfg.sendblue_number && self.owner_number == cfg.owner_number
    }
}

/// In-memory per-assistant typing-indicator state. Lives on `Schedule` inside
/// `Host` so it needs no disk writes and resets cleanly on restart/disconnect.
#[derive(Default)]
pub(crate) struct PresenceTracker {
    sessions: Mutex<HashMap<String, Session>>,
}

impl PresenceTracker {
    pub(crate) fn record_started(&self, assistant_id: &str, cfg: &Configure, at: u64) {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        sessions.insert(
            assistant_id.to_owned(),
            Session {
                sendblue_number: cfg.sendblue_number.clone(),
                owner_number: cfg.owner_number.clone(),
                active: true,
                last_started_at: at,
            },
        );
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
            Some(session) if session.active && session.matches(cfg) => {
                at.saturating_sub(session.last_started_at) >= TYPING_REFRESH_MS
            }
            _ => adopt_without_session,
        }
    }

    pub(crate) fn take_active_for_stop(&self, assistant_id: &str, cfg: &Configure) -> bool {
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(session) = sessions.get_mut(assistant_id) else {
            return false;
        };
        if session.active && session.matches(cfg) {
            session.active = false;
            true
        } else {
            session.active = false;
            false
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
    fn tracker_throttles_refresh_to_45s_and_invalidates_on_number_change() {
        let tracker = PresenceTracker::default();
        let cfg = sample_cfg();

        assert!(!tracker.take_active_for_stop("a", &cfg));
        tracker.record_started("a", &cfg, 1_000);
        assert!(tracker.is_active("a"));
        assert!(!tracker.should_refresh("a", &cfg, 45_999, true, false));
        assert!(tracker.should_refresh("a", &cfg, 46_000, true, false));
        assert!(!tracker.should_refresh("a", &cfg, 50_000, false, false));

        // Changing numbers never sends `stop` to the new recipient for the old session.
        let rotated = Configure {
            owner_number: "+15550001111".into(),
            ..cfg.clone()
        };
        assert!(!tracker.take_active_for_stop("a", &rotated));
        assert!(!tracker.is_active("a"));
    }
}
