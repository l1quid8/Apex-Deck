use super::{now, Host, ParticipantConfig, PersonalAssistant, ReasonOut, TurnRequest, WorkerTools};
use schemars::JsonSchema;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

pub(super) const MAX_IDLE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PersonalWorkerStatus {
    Starting,
    Ready,
    Stale,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PersonalProviderStatus {
    Unconfigured,
    Unverified,
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PersonalBlock {
    WorkerUnavailable,
    WorkerStarting,
    WorkerStale,
    Paused,
    Archived,
    ProviderMissing,
    ProviderPolicyBlocked,
    ProviderFailed,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PersonalWorkerHealth {
    pub worker: PersonalWorkerStatus,
    pub last_tick_at: Option<u64>,
    pub provider: PersonalProviderStatus,
    pub blocked_reason: Option<PersonalBlock>,
}

struct ProviderObservation {
    started: Instant,
    profile: [u8; 32],
    outcome: PersonalProviderStatus,
}

pub(crate) struct Monitor {
    started: Instant,
    last_progress: Instant,
    last_tick_at: Option<u64>,
    failed: bool,
    providers: HashMap<String, ProviderObservation>,
}

impl Default for Monitor {
    fn default() -> Self {
        let started = Instant::now();
        Self {
            started,
            last_progress: started,
            last_tick_at: None,
            failed: false,
            providers: HashMap::new(),
        }
    }
}

fn profile_key(profile: &ParticipantConfig) -> Option<[u8; 32]> {
    serde_json::to_vec(profile)
        .ok()
        .map(|bytes| Sha256::digest(bytes).into())
}

impl Monitor {
    pub(super) fn tick(&mut self, succeeded: bool) {
        self.failed = !succeeded;
        if succeeded {
            self.last_progress = Instant::now();
            self.last_tick_at = Some(now());
        }
    }

    fn record(&mut self, assistant: &str, call: ProviderObservation) {
        if call.started < self.started
            || self
                .providers
                .get(assistant)
                .is_some_and(|newer| newer.started > call.started)
        {
            return;
        }
        self.providers.insert(assistant.to_owned(), call);
    }

    fn status(&self, running: bool, at: Instant) -> PersonalWorkerStatus {
        if !running {
            PersonalWorkerStatus::Unavailable
        } else if self.failed || at.duration_since(self.last_progress) >= MAX_IDLE * 2 {
            PersonalWorkerStatus::Stale
        } else if self.last_tick_at.is_none() {
            PersonalWorkerStatus::Starting
        } else {
            PersonalWorkerStatus::Ready
        }
    }

    fn snapshot(&self, running: bool, assistant: &PersonalAssistant) -> PersonalWorkerHealth {
        let worker = self.status(running, Instant::now());
        let provider = match &assistant.profile {
            None => PersonalProviderStatus::Unconfigured,
            Some(profile) => self
                .providers
                .get(&assistant.id)
                .filter(|call| profile_key(profile) == Some(call.profile))
                .map_or(PersonalProviderStatus::Unverified, |call| call.outcome),
        };
        let policy_blocked = assistant
            .profile
            .as_ref()
            .is_some_and(|profile| super::endpoint_refusal(assistant, profile).is_some());
        let blocked_reason = match worker {
            PersonalWorkerStatus::Unavailable => Some(PersonalBlock::WorkerUnavailable),
            PersonalWorkerStatus::Starting => Some(PersonalBlock::WorkerStarting),
            PersonalWorkerStatus::Stale => Some(PersonalBlock::WorkerStale),
            PersonalWorkerStatus::Ready if assistant.archived_at.is_some() => {
                Some(PersonalBlock::Archived)
            }
            PersonalWorkerStatus::Ready if assistant.paused => Some(PersonalBlock::Paused),
            PersonalWorkerStatus::Ready => match provider {
                PersonalProviderStatus::Unconfigured => Some(PersonalBlock::ProviderMissing),
                _ if policy_blocked => Some(PersonalBlock::ProviderPolicyBlocked),
                PersonalProviderStatus::Failed => Some(PersonalBlock::ProviderFailed),
                _ => None,
            },
        };
        PersonalWorkerHealth {
            worker,
            last_tick_at: self.last_tick_at,
            provider,
            blocked_reason,
        }
    }
}

impl Host {
    pub fn personal_worker_health(
        &self,
        assistant_id: &str,
    ) -> Result<PersonalWorkerHealth, String> {
        let assistant = self.personal_get(assistant_id)?;
        let worker = self.personal_worker.lock().unwrap();
        let running = worker.as_ref().is_some_and(|task| !task.is_finished());
        Ok(self
            .personal_health
            .lock()
            .unwrap()
            .snapshot(running, &assistant))
    }

    pub(super) async fn personal_reason(
        &self,
        tools: &WorkerTools,
        assistant_id: &str,
        profile: &ParticipantConfig,
        request: TurnRequest,
        roots: Vec<PathBuf>,
    ) -> Result<ReasonOut, String> {
        self.personal_reason_checked(tools, assistant_id, profile, request, roots, |_| Ok(())).await
    }

    pub(crate) async fn personal_reason_checked(
        &self,
        tools: &WorkerTools,
        assistant_id: &str,
        profile: &ParticipantConfig,
        request: TurnRequest,
        roots: Vec<PathBuf>,
        check: impl FnOnce(&PersonalAssistant) -> Result<(), String>,
    ) -> Result<ReasonOut, String> {
        // This also fences admin follow-ups, briefs and status reports which
        // may have been prepared before the handoff was saved.
        {
            let _held = crate::personal::authority_guard(self.store().folder());
            let current = self.store().personal()?.ok_or("Missing personal assistant")?;
            let owner = current.assistants.iter().find(|a| a.id == assistant_id).ok_or("Missing personal assistant")?;
            if crate::one_alfred::handoff::quiet(owner) {
                return Err("Alfred is moving to his home".into());
            }
            crate::one_alfred::handoff::check_privacy(owner)?;
            if crate::one_alfred::handoff::has_history(owner) {
                if let Some(why) = super::endpoint_refusal(owner, profile) {
                    return Err(why);
                }
            }
            check(owner)?;
        }
        let started = Instant::now();
        let result = (tools.reason)(profile.clone(), request, roots).await;
        if let Some(key) = profile_key(profile) {
            let outcome = if result.is_ok() {
                PersonalProviderStatus::Succeeded
            } else {
                PersonalProviderStatus::Failed
            };
            self.personal_health.lock().unwrap().record(
                assistant_id,
                ProviderObservation {
                    started,
                    profile: key,
                    outcome,
                },
            );
        }
        result
    }
}

#[test]
fn worker_health_requires_recent_successful_claims_and_ticks() {
    use PersonalWorkerStatus::*;
    let mut monitor = Monitor::default();
    assert_eq!(monitor.status(true, Instant::now()), Starting);
    assert_eq!(
        monitor.status(true, monitor.last_progress + MAX_IDLE * 2),
        Stale
    );
    monitor.tick(true);
    assert_eq!(
        monitor.status(true, monitor.last_progress + MAX_IDLE),
        Ready
    );
    assert_eq!(
        monitor.status(true, monitor.last_progress + MAX_IDLE * 2),
        Stale
    );
    let last = monitor.last_tick_at.unwrap();
    monitor.tick(false);
    assert_eq!(monitor.status(true, Instant::now()), Stale);
    assert_eq!(monitor.last_tick_at, Some(last));
    monitor.tick(true);
    assert_eq!(monitor.status(true, Instant::now()), Ready);
    assert_eq!(monitor.status(false, Instant::now()), Unavailable);
}

#[test]
fn worker_health_ignores_late_reports_from_old_calls_and_previous_workers() {
    let mut monitor = Monitor::default();
    let first = monitor.started;
    let second = first + Duration::from_millis(2);
    let observation = |started, outcome| ProviderObservation {
        started,
        profile: [0; 32],
        outcome,
    };
    monitor.record(
        "one",
        observation(second, PersonalProviderStatus::Succeeded),
    );
    monitor.record("one", observation(first, PersonalProviderStatus::Failed));
    assert_eq!(
        monitor.providers["one"].outcome,
        PersonalProviderStatus::Succeeded
    );
    monitor.started = second;
    monitor.record("two", observation(first, PersonalProviderStatus::Succeeded));
    assert!(!monitor.providers.contains_key("two"));
}
