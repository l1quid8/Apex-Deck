//! One text-only provider for a signed shared question. The configured
//! profile, spending rules and credentials all belong to the home.
use super::*;
use apex_adapters::shared_response;
use personal_worker::ReasonOut;

pub enum ReplyProvider {
    Direct,
    #[cfg(feature = "test-support")]
    Loopback(u16),
    #[cfg(any(test, feature = "test-support"))]
    Fixture {
        tools: WorkerTools,
        before_body: Option<std::sync::Arc<tokio::sync::Notify>>,
    },
}

// Only a definite setup failure can put the same question back in the
// queue. A refusal at either policy check and any released body are final.
pub(super) enum Failure {
    Unavailable(String),
    Unconfirmed,
}

impl ReplyProvider {
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture(tools: &WorkerTools) -> Self {
        Self::Fixture {
            tools: tools.clone(),
            before_body: None,
        }
    }

    // A CLI and an API can have the same host label. Never convert the
    // former to a billed request, or infer price reporting from its ledger.
    pub(super) fn check(
        &self,
        a: &PersonalAssistant,
        profile: &ParticipantConfig,
    ) -> Result<(), String> {
        #[cfg(any(test, feature = "test-support"))]
        if matches!(self, Self::Fixture { .. }) {
            return Ok(());
        }
        shared_response::key_name(profile)?;
        if a.budget.daily_limit_micros.is_some() && !a.budget.unknown_cost_ok {
            return Err("The shared provider cannot guarantee a reported price".into());
        }
        Ok(())
    }

    // Keychain access may wait. Hold neither lock and never move any
    // conversation data to the blocking thread.
    pub(super) async fn prepare(
        &self,
        claim: &Claim,
    ) -> Result<Option<shared_response::Prepared>, String> {
        let system = &claim.request.system;
        let question = &claim.request.turns[0].content;
        match self {
            Self::Direct => {
                let name = shared_response::key_name(&claim.profile)?.to_owned();
                let key = tokio::task::spawn_blocking(move || apex_adapters::keys::lookup(&name))
                    .await
                    .map_err(|_| "Cannot load the Alfred provider")?
                    .ok_or("The shared provider is unavailable on this home")?;
                shared_response::prepare(&claim.profile, system, question, &key).map(Some)
            }
            #[cfg(feature = "test-support")]
            Self::Loopback(port) => {
                shared_response::prepare_loopback(&claim.profile, system, question, *port).map(Some)
            }
            #[cfg(any(test, feature = "test-support"))]
            Self::Fixture { .. } => Ok(None),
        }
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> HomeChat<'_, F> {
    /// The page reader acquires personal authority itself. Refresh it first
    /// and then check its revision under the same lock as the release.
    pub(super) async fn admit<T>(
        &self,
        provider: &ReplyProvider,
        id: &str,
        claim: &Claim,
        synchronized: &impl Fn() -> bool,
        release: impl FnOnce(&mut dyn FnMut() -> Result<(), String>) -> T,
    ) -> Result<T, String> {
        let mut journal = self.store.lock().await;
        let history = self.access(&mut journal, |roster| self.context(id, roster))?;
        let _held = crate::personal::authority_guard(self.home.store().folder());
        let current = self
            .home
            .store()
            .personal()?
            .ok_or("Missing personal assistant")?;
        let owner = current
            .assistants
            .iter()
            .find(|a| a.id == id)
            .ok_or("Missing Alfred home")?;
        if local_work_inflight(owner) {
            return Err("Alfred is busy".into());
        }
        self.access(&mut journal, |roster| {
            self.validate(owner, claim, &history, roster)
        })?;
        provider.check(owner, &claim.profile)?;
        if !synchronized() {
            return Err("Alfred synchronization changed before dispatch".into());
        }
        // Reserve only at the last body handoff. The external membership
        // journal survives restoring an older copy of the conversation.
        // A save can block, so validate again before releasing any text.
        Ok(release(&mut || {
            self.access(&mut journal, |r| r.reserve_reply(id, claim.key, now()))?;
            self.access(&mut journal, |r| self.validate(owner, claim, &history, r))?;
            provider.check(owner, &claim.profile)?;
            if !synchronized() {
                return Err("Alfred synchronization changed during dispatch".into());
            }
            Ok(())
        }))
    }

    pub(super) async fn respond(
        &self,
        provider: &ReplyProvider,
        claim: &Claim,
        pending: &mut Pending<'_>,
        synchronized: &impl Fn() -> bool,
    ) -> Result<ReasonOut, Failure> {
        let id = pending.id;
        let prepared = provider
            .prepare(claim)
            .await
            .map_err(Failure::Unavailable)?;
        match (provider, prepared) {
            (_, Some(prepared)) => {
                // Request headers can leave during connection setup. The
                // payload stays local until the transport requests it.
                self.admit(provider, id, claim, synchronized, |_| ())
                    .await
                    .map_err(|_| Failure::Unconfirmed)?;
                // The transport can fail while awaiting the journal or
                // during release. A refusal or the start of a reservation
                // makes the question terminal.
                let mut refused = false;
                let denied = &mut refused;
                let sent = &mut pending.dispatched;
                let result = prepared
                    .send(|body| async move {
                        self.admit(provider, id, claim, synchronized, |reserve| {
                            body.release_after(|| {
                                // From here on, even a lost save acknowledgement
                                // or transport timeout cannot cause an auto-retry.
                                *denied = true;
                                reserve()
                            })?;
                            *sent = true;
                            Ok(())
                        })
                        .await
                        .inspect_err(|_| *denied = true)?
                    })
                    .await
                    .map_err(|reason| {
                        if refused || pending.dispatched {
                            Failure::Unconfirmed
                        } else {
                            Failure::Unavailable(reason)
                        }
                    })?;
                Ok(ReasonOut {
                    text: result.text,
                    cost_micros: result.cost_micros,
                    input_tokens: result.input_tokens,
                    output_tokens: result.output_tokens,
                    ..ReasonOut::default()
                })
            }
            #[cfg(any(test, feature = "test-support"))]
            (ReplyProvider::Fixture { tools, before_body }, None) => {
                if let Some(ready) = before_body {
                    self.admit(provider, id, claim, synchronized, |_| ())
                        .await
                        .map_err(|_| Failure::Unconfirmed)?;
                    ready.notified().await;
                }
                self.admit(provider, id, claim, synchronized, |reserve| {
                    reserve()?;
                    pending.dispatched = true;
                    Ok::<_, String>(())
                })
                .await
                .and_then(|result| result)
                .map_err(|_| Failure::Unconfirmed)?;
                (tools.reason)(claim.profile.clone(), claim.request.clone(), vec![])
                    .await
                    .map_err(|_| Failure::Unconfirmed)
            }
            (_, None) => Err(Failure::Unconfirmed),
        }
    }
}
