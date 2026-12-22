//! Asking for a plan again after the provider refused.
//!
//! Claude's usage endpoint often answers "rate limited" for a minute or more,
//! and a turn's end reads the plan only once. Without a second try the meters
//! kept their old figure until something else asked, such as a change to the
//! agent's reasoning. One retry per chat and plan waits its turn here.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apex_core::AgentTool;

/// Tries after the first refusal. The waits double, so the last comes about
/// half an hour later; by then a new turn or a look at the chat reads anyway.
const MAX_RETRIES: u32 = 5;
pub(crate) const FIRST_WAIT: Duration = Duration::from_secs(60);
/// Past the provider's own wait, so the read isn't turned away by the cache.
const MARGIN: Duration = Duration::from_secs(1);

type Key = (String, String);

/// The retries waiting now, so a chat that asks every minute keeps one.
#[derive(Default)]
pub(crate) struct PlanRetries(Arc<Mutex<HashSet<Key>>>);

/// One waiting retry. Dropping it lets the next refusal start another.
pub(crate) struct Claim {
    waiting: Arc<Mutex<HashSet<Key>>>,
    key: Key,
}

impl PlanRetries {
    pub(crate) fn claim(&self, room: &str, tool: AgentTool, model: Option<&str>) -> Option<Claim> {
        let key = (room.to_string(), format!("{tool:?}:{}", model.unwrap_or_default().to_lowercase()));
        let mut waiting = self.0.lock().unwrap_or_else(|e| e.into_inner());
        waiting.insert(key.clone()).then(|| Claim { waiting: Arc::clone(&self.0), key })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
    }
}

/// Never sooner than the provider asked, and longer after each refusal.
fn wait(attempt: u32, asked: Duration) -> Duration {
    asked.max(FIRST_WAIT * 2u32.pow(attempt)) + MARGIN
}

/// `pause` for `asked`, call `read`, and go on for as long as it gives another
/// wait. `None` from `read` ends it: the plan arrived, or the chat is gone.
pub(crate) async fn until_answered<P, F>(mut asked: Duration, pause: impl Fn(Duration) -> P, mut read: impl FnMut() -> F)
where
    P: Future<Output = ()>,
    F: Future<Output = Option<Duration>>,
{
    for attempt in 0..MAX_RETRIES {
        pause(wait(attempt, asked)).await;
        match read().await {
            Some(again) => asked = again,
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn a_retry_waits_at_least_as_long_as_the_provider_asked() {
        assert_eq!(wait(0, Duration::from_secs(10)), Duration::from_secs(61));
        assert_eq!(wait(0, Duration::from_secs(300)), Duration::from_secs(301));
        assert_eq!(wait(3, Duration::from_secs(60)), Duration::from_secs(481));
    }

    #[test]
    fn one_retry_waits_per_chat_and_plan() {
        let retries = PlanRetries::default();
        let first = retries.claim("a", AgentTool::ClaudeCode, None);
        assert!(first.is_some());
        assert!(retries.claim("a", AgentTool::ClaudeCode, None).is_none());
        assert!(retries.claim("b", AgentTool::ClaudeCode, None).is_some());
        assert!(retries.claim("a", AgentTool::Gemini, Some("argon")).is_some());
        drop(first);
        assert!(retries.claim("a", AgentTool::ClaudeCode, None).is_some());
    }

    /// Runs the retries with `refusals` refused reads; gives the waits and how many reads were made.
    async fn run(refusals: u32) -> (Vec<u64>, u32) {
        let (waits, reads) = (Mutex::new(Vec::new()), AtomicU32::new(0));
        until_answered(
            Duration::from_secs(60),
            |wait| {
                waits.lock().unwrap().push(wait.as_secs());
                std::future::ready(())
            },
            || async { (reads.fetch_add(1, Ordering::SeqCst) < refusals).then_some(Duration::from_secs(60)) },
        )
        .await;
        (waits.into_inner().unwrap(), reads.into_inner())
    }

    #[tokio::test]
    async fn a_refused_read_is_asked_again_until_it_answers() {
        assert_eq!(run(2).await, (vec![61, 121, 241], 3));
    }

    #[tokio::test]
    async fn a_plan_that_never_answers_is_given_up_on() {
        assert_eq!(run(u32::MAX).await.1, MAX_RETRIES);
    }
}
