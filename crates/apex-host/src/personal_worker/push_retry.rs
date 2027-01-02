//! Phone alerts that failed for a passing reason, waiting to be sent again.
//!
//! Only which phone missed which notice is kept, in memory. Each retry reads
//! the saved data again (see `push.rs`), so a restart loses the queue but never
//! sends something out of date. Nothing here holds the host or the maintenance
//! gate while waiting, so updates and shutdown go ahead.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ring::rand::SecureRandom;
use tokio::sync::Notify;

use crate::personal::now;
use crate::Host;

/// The wait before each retry. A notice is given up on after the last one.
const WAITS: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
];
/// The longest wait the push service can ask for.
const MAX_ASKED: Duration = Duration::from_secs(10 * 60);
/// Look at the wall clock this often: timers stand still while a laptop sleeps.
const MAX_SLEEP: Duration = Duration::from_secs(30);
/// How long to stand aside while an update is being prepared.
const BUSY_SLEEP: Duration = Duration::from_secs(1);

/// The route the failed alert took.
#[derive(Clone, Debug)]
pub(crate) enum Via {
    Apple,
    /// The gateway's base URL.
    Gateway(String),
}

/// One alert one phone didn't get.
#[derive(Clone, Debug)]
pub(crate) struct Missed {
    pub assistant: String,
    pub token: String,
    pub notices: Vec<String>,
    pub via: Via,
    /// Retries scheduled so far.
    pub retries: u32,
    pub due: u64,
}

#[derive(Default)]
pub(crate) struct Queue {
    waiting: Mutex<Vec<Missed>>,
    wake: Arc<Notify>,
    stopped: AtomicBool,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The direct Apple route's sign-in, reused until it is old.
    pub(super) apns_token: Mutex<Option<super::push::ApnsToken>>,
    #[cfg(test)]
    pub(super) test_apns_base: Mutex<Option<String>>,
    #[cfg(test)]
    pub(super) test_timeout: Mutex<Option<Duration>>,
}

impl Drop for Queue {
    fn drop(&mut self) {
        // Lets the retry task see that the host is gone.
        self.wake.notify_one();
    }
}

/// The wait before retry number `retries + 1`, varied by up to a tenth so
/// phones and hosts don't all come back at once. `None` when out of retries.
fn wait(retries: u32, asked: Option<Duration>) -> Option<Duration> {
    let base = *WAITS.get(retries as usize)?;
    let mut random = [0u8; 2];
    let _ = ring::rand::SystemRandom::new().fill(&mut random);
    let varied = base + base.mul_f64(f64::from(u16::from_le_bytes(random)) / f64::from(u16::MAX) / 10.0);
    Some(asked.map_or(varied, |asked| varied.max(asked.min(MAX_ASKED))))
}

impl Queue {
    /// Schedule another try after a passing failure, if any are left.
    pub(super) fn missed(&self, mut missed: Missed, asked: Option<Duration>) {
        let Some(wait) = wait(missed.retries, asked) else {
            eprintln!("Personal assistant push: giving up on an alert after {} retries", missed.retries);
            return;
        };
        missed.retries += 1;
        missed.due = now().saturating_add(wait.as_millis() as u64);
        self.put(missed);
    }

    /// Wait until `until` without using up a retry.
    pub(super) fn hold(&self, mut missed: Missed, until: u64) {
        missed.due = until;
        self.put(missed);
    }

    fn put(&self, missed: Missed) {
        let mut waiting = self.waiting.lock().unwrap();
        // Checked under the lock, so nothing slips in behind `stop`.
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        waiting.push(missed);
        drop(waiting);
        self.wake.notify_one();
    }

    /// Take what is due, grouped by phone so each one can be sent to on its own.
    pub(super) fn take_due(&self, at: u64) -> Vec<Vec<Missed>> {
        let mut waiting = self.waiting.lock().unwrap();
        let (due, later): (Vec<_>, Vec<_>) = waiting.drain(..).partition(|missed| missed.due <= at);
        *waiting = later;
        let mut phones: BTreeMap<(String, String), Vec<Missed>> = BTreeMap::new();
        for missed in due {
            phones.entry((missed.assistant.clone(), missed.token.clone())).or_default().push(missed);
        }
        phones.into_values().collect()
    }

    fn next_due(&self) -> Option<u64> {
        self.waiting.lock().unwrap().iter().map(|missed| missed.due).min()
    }

    /// Drop everything waiting and end the retry task. Called on the way out.
    pub(crate) fn stop(&self) {
        let mut waiting = self.waiting.lock().unwrap();
        self.stopped.store(true, Ordering::SeqCst);
        waiting.clear();
        drop(waiting);
        self.wake.notify_one();
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> Vec<Missed> {
        self.waiting.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub(super) fn finished(&self) -> bool {
        self.task.lock().unwrap().as_ref().is_some_and(|task| task.is_finished())
    }
}

impl Host {
    /// Start the one task that sends waiting alerts, unless it is running.
    pub(crate) fn start_push_retries(self: &Arc<Self>) {
        let mut task = self.push_retries.task.lock().unwrap();
        if task.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let owner = Arc::downgrade(self);
        let wake = self.push_retries.wake.clone();
        *task = Some(self.runtime().spawn(async move {
            loop {
                let Some(host) = owner.upgrade() else { break };
                if host.push_retries.stopped.load(Ordering::SeqCst) {
                    break;
                }
                let mut busy = false;
                let at = now();
                for phone in host.push_retries.take_due(at) {
                    match host.maintenance.enter() {
                        Ok(permit) => {
                            let host = host.clone();
                            tokio::spawn(async move { let _maintenance = permit; host.retry_pushes(phone, at).await });
                        }
                        Err(_) => {
                            busy = true;
                            for missed in phone {
                                let due = missed.due;
                                host.push_retries.hold(missed, due);
                            }
                        }
                    }
                }
                let sleep = if busy {
                    BUSY_SLEEP
                } else {
                    host.push_retries.next_due()
                        .map_or(MAX_SLEEP, |due| Duration::from_millis(due.saturating_sub(now())).min(MAX_SLEEP))
                };
                drop(host);
                if busy {
                    // Putting alerts back woke us; sleep anyway rather than spin.
                    tokio::time::sleep(sleep).await;
                } else {
                    tokio::select! {
                        _ = wake.notified() => {},
                        _ = tokio::time::sleep(sleep) => {},
                    }
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_vary_a_little_obey_the_service_and_run_out() {
        for (retries, seconds) in [5u64, 30, 120, 600].into_iter().enumerate() {
            let base = Duration::from_secs(seconds);
            let got = wait(retries as u32, None).unwrap();
            assert!(got >= base && got <= base + base / 10, "{got:?}");
        }
        assert_eq!(wait(4, None), None);
        assert_eq!(wait(0, Some(Duration::from_secs(90))), Some(Duration::from_secs(90)));
        assert_eq!(wait(0, Some(Duration::from_secs(3_600))), Some(MAX_ASKED));
        assert!(wait(2, Some(Duration::from_secs(1))).unwrap() >= Duration::from_secs(120));
    }
}
