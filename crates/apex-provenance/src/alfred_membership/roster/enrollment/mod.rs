//! Native, two-ended controller for an existing computer. Neither endpoint
//! accepts a signer, a role, a pin, a button press or a clock from the wire.
//! The caller owns one controller per authenticated connection. Drop it on
//! disconnect. Only a saved selection, completed agreement or Off can resume.
use super::*;
use challenge::{Commitment, LockedMatch, PendingMatch, Reveal};

mod display;
mod exchange;
mod store;
pub use display::{Action, Prompt};
pub use store::Store;

/// Only the pinned phone and computer speak this protocol. Transport bounds
/// each frame before decoding. A new connection needs a new signed start.
/// Signed decisions can be delivered again without redoing a human action.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "body",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Frame {
    Start {
        sequence: u64,
        issued: u64,
        proof: Signed,
    },
    Offer {
        attempt: Attempt,
        commitment: Commitment,
        proof: Signed,
    },
    Lock(Commitment),
    Reveal(Reveal),
    Selection(Signed),
    Cancel {
        id: Id,
        proof: Signed,
    },
    Join(Box<Join>),
    Withdraw(Box<Withdrawal>),
    Remove(Box<Removal>),
    Update(Box<Commit>),
    Applied(Receipt),
}

/// Part of the protected list. The counter survives cancellation, restart
/// and list updates. One outstanding number comparison per native scope.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    sequence: u64,
    issued: u64,
    device: Computer,
    phase: Phase,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Phase {
    Checking,
    Offered(Id),
    Selected { attempt: Attempt, choice: Signed },
    Cancelled(Id),
    Closed,
}

impl Checkpoint {
    pub(super) fn retire(&mut self) {
        self.phase = Phase::Closed;
    }

    pub(super) fn validate(&self, replica: &Replica<'_>) -> Result<(), String> {
        if self.sequence == 0 || replica.site == Site::Home {
            return Err("Invalid Alfred check owner".into());
        }
        if let Phase::Selected { attempt, choice } = &self.phase {
            if replica.site != Site::Phone {
                return Err("Only the main phone can hold a number selection".into());
            }
            let pins = replica.view().pins(replica.roots, self.device)?;
            attempt.binding(&pins)?;
            if choice.payload.len() > 4096 || choice.signature.len() > 128 {
                return Err("Oversized saved Alfred choice".into());
            }
            let selected = verify(&pins.phone, choice)?;
            if selected["kind"] != "alfred.agree.v1"
                || selected["domain"] != DOMAIN
                || selected["action"] != "select-number"
                || selected["attempt"] != json!(attempt)
            {
                return Err("Invalid saved Alfred selection".into());
            }
        }
        Ok(())
    }

    fn live(&self, now: u64) -> bool {
        now.checked_sub(self.issued)
            .is_some_and(|age| age < CHECK_MS)
    }

    pub(super) fn authorize_join(&self, join: &Join, now: u64) -> Result<(), String> {
        if let Phase::Selected { attempt, choice } = &self.phase {
            if self.device == join.device
                && self.live(now)
                && attempt == &join.attempt
                && choice.payload == join.decisions[0].payload
                && choice.signature == join.decisions[0].signature
            {
                return Ok(());
            }
        }
        Err("This Alfred selection is no longer pending".into())
    }
}

/// Obtained locally from the protected installation. Do not implement
/// Deserialize here. The phone's signing key is separate from its endpoint.
#[derive(Clone, Copy)]
pub struct Installation<'a> {
    pub uid: u32,
    pub folder: &'a str,
    pub roots: Roots,
    pub site: Site,
    pub signer: &'a Ed25519KeyPair,
}

impl Installation<'_> {
    fn open<'j>(&self, journal: &'j mut Journal) -> Result<Replica<'j>, String> {
        journal.alfred_replica(self.uid, self.folder, self.roots, self.site)
    }
}

/// Volatile secrets are discarded on disconnect. They never enter the
/// journal, UI projection, or any general-purpose IPC request.
enum Stage {
    Idle,
    Started,
    Offered(PendingMatch),
    Locked(LockedMatch),
    Compare(MatchedCode),
    Confirm(MatchedCode, Signed),
    Waiting,
    Ended,
}

pub struct Enrollment<'a> {
    local: Installation<'a>,
    device: Computer,
    binding: Key,
    sequence: u64,
    attempt: Option<Attempt>,
    stage: Stage,
}

impl<'a> Enrollment<'a> {
    /// Both the candidate computer and local identity come from independent
    /// native pins. The last two inputs come from the direct channel itself.
    pub fn connect(
        local: Installation<'a>,
        device: Computer,
        peer: Key,
        binding: Key,
    ) -> Result<Self, String> {
        let (expected, signer) = match local.site {
            Site::Phone => (device.endpoint, local.roots.phone),
            Site::Computer(d) if d == device => (local.roots.phone_endpoint, d.service),
            _ => return Err("Expected a pinned phone or computer".into()),
        };
        if peer != expected || binding == [0; 32] || peer == [0; 32] {
            return Err("Wrong Alfred enrollment connection".into());
        }
        ensure_key(signer, local.signer)?;
        Ok(Self {
            local,
            device,
            binding,
            sequence: 0,
            attempt: None,
            stage: Stage::Idle,
        })
    }

    fn phone(&self) -> bool {
        self.local.site == Site::Phone
    }

    fn current<'r>(&self, r: &'r Replica<'_>, now: u64) -> Result<&'r Checkpoint, String> {
        r.ready()?;
        let check = r
            .state
            .enrollment
            .as_ref()
            .filter(|c| c.sequence == self.sequence && c.device == self.device && c.live(now))
            .ok_or("Expired or replaced Alfred check")?;
        match (&check.phase, &self.stage) {
            (Phase::Selected { attempt, .. }, Stage::Waiting)
                if self.attempt.as_ref() == Some(attempt) => {}
            (Phase::Checking, _) if self.phone() => {}
            (Phase::Offered(id), _)
                if !self.phone() && self.attempt.as_ref().is_some_and(|a| a.id == *id) => {}
            _ => return Err("Alfred check has already ended".into()),
        }
        if let Some(attempt) = &self.attempt {
            attempt.binding(&r.pins_for(self.device)?)?;
            if !attempt.live(now)
                || !self.phone()
                    && !matches!(
                        &r.local.record, Record::Pending { attempt: active } if active == attempt
                    )
            {
                return Err("Expired or cancelled Alfred attempt".into());
            }
        }
        Ok(check)
    }

    /// The trusted phone initiates once. An interrupted, unselected attempt
    /// can be replaced by an explicit restart, never by an incoming packet.
    pub fn start<F>(&mut self, store: &mut Store<F>, now: u64) -> Result<Frame, String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        if !self.phone() || !matches!(self.stage, Stage::Idle) {
            return Err("Expected a fresh native phone check".into());
        }
        let (sequence, proof) = store.transaction(|journal| {
            let mut r = self.local.open(journal)?;
            let pins = r.pins_for(self.device)?;
            let previous = r.state.enrollment.as_ref();
            if previous.is_some_and(|old| {
                now < old.issued || matches!(old.phase, Phase::Selected { .. }) && old.live(now)
            }) {
                return Err("Resolve the current Alfred check first".into());
            }
            let sequence = previous
                .map_or(0, |c| c.sequence)
                .checked_add(1)
                .ok_or("Alfred check counter exhausted")?;
            let proof = sign(
                self.local.signer,
                &self.start_document(&pins, sequence, now)?,
            )?;
            self.record_start(&mut r, sequence, now)?;
            Ok((sequence, proof))
        })?;
        self.sequence = sequence;
        self.stage = Stage::Started;
        Ok(Frame::Start {
            sequence,
            issued: now,
            proof,
        })
    }

    fn record_start(&self, r: &mut Replica<'_>, sequence: u64, issued: u64) -> Result<(), String> {
        let mut state = r.state.clone();
        state.enrollment = Some(Checkpoint {
            sequence,
            issued,
            device: self.device,
            phase: match (&r.local.record, self.local.site) {
                (_, Site::Phone) => Phase::Checking,
                (Record::Pending { attempt }, Site::Computer(_)) => Phase::Offered(attempt.id),
                _ => return Err("Expected a local pending Alfred check".into()),
            },
        });
        r.save(state)
    }

    fn set_phase(r: &mut Replica<'_>, phase: Phase) -> Result<(), String> {
        let mut state = r.state.clone();
        state
            .enrollment
            .as_mut()
            .ok_or("Missing Alfred check")?
            .phase = phase;
        r.save(state)
    }

    /// Projection for DeviceMatch. The phone gets three stable choices and
    /// never receives a field identifying the correct answer.
    pub fn prompt<F>(&self, store: &mut Store<F>, now: u64) -> Result<Option<Prompt>, String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        store.transaction(|journal| self.display(&self.local.open(journal)?, now))
    }

    fn display(&self, r: &Replica<'_>, now: u64) -> Result<Option<Prompt>, String> {
        let Some(attempt) = &self.attempt else {
            return Ok(None);
        };
        let attempt_id = attempt.id;
        let prompt = match &self.stage {
            Stage::Compare(code) if self.phone() => Prompt::Choose {
                attempt_id,
                challenges: code.choices()?,
            },
            Stage::Compare(code) => Prompt::ShowNumber {
                attempt_id,
                code: code.digits(),
            },
            Stage::Confirm(code, _) => Prompt::Confirm {
                attempt_id,
                code: code.digits(),
            },
            Stage::Waiting => Prompt::Waiting { attempt_id },
            _ => return Ok(None),
        };
        self.current(r, now)?;
        Ok(Some(prompt))
    }

    /// Derive the native desktop question from this live controller while
    /// holding the same store lock as Off. No app or daemon can post a view.
    pub fn present_desktop<F>(
        &self,
        store: &mut Store<F>,
        desktop: &installed::Desktop,
        authority: Key,
        send: impl FnOnce(Action) -> Result<(), String> + Send + 'static,
    ) -> Result<(Prompt, installed::Presentation), String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        store.transaction(|journal| {
            let now = crate::now_ms();
            let r = self.local.open(journal)?;
            let prompt = self.display(&r, now)?.ok_or("Missing Alfred prompt")?;
            let attempt = self.attempt.as_ref().ok_or("Missing local attempt")?;
            let installed = r
                .local
                .installation
                .as_ref()
                .ok_or("No installed Alfred identity")?;
            installed.allow_start(&r.pins_for(self.device)?)?;
            let check = self.current(&r, now)?;
            let lease = desktop.present(
                authority,
                self.local,
                attempt,
                check.issued,
                (r.key.clone(), r.revision),
                prompt.clone(),
                send,
            )?;
            Ok((prompt, lease))
        })
    }

    /// A local trusted gesture on the exact displayed prompt. No wire
    /// message or generic renderer command maps to this method.
    pub fn decide<F>(
        &mut self,
        store: &mut Store<F>,
        id: Id,
        action: Action,
        now: u64,
    ) -> Result<Frame, String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        let frame = store.transaction(|journal| {
            let mut r = self.local.open(journal)?;
            let prompt = self.display(&r, now)?.ok_or("No active Alfred prompt")?;
            if prompt.attempt_id() != id || !prompt.allows(&action) {
                return Err("Wrong action for this Alfred prompt".into());
            }
            let attempt = self.attempt.clone().ok_or("Missing Alfred attempt")?;
            let stage = std::mem::replace(&mut self.stage, Stage::Ended);
            let pins = r.pins_for(self.device)?;
            match (stage, action) {
                (Stage::Compare(code), Action::Choose(digits)) if digits == code.digits() => {
                    let choice =
                        sign(self.local.signer, &attempt.selection(&pins, code, &digits)?)?;
                    Self::set_phase(
                        &mut r,
                        Phase::Selected {
                            attempt,
                            choice: choice.clone(),
                        },
                    )?;
                    Ok(Frame::Selection(choice))
                }
                (Stage::Confirm(code, choice), Action::Yes) => {
                    let document = attempt.confirmation(&pins, &code, &choice, now)?;
                    let proof = sign(self.local.signer, &document)?;
                    let join = r.confirm(&code, &choice, &proof, now)?;
                    Self::set_phase(&mut r, Phase::Closed)?;
                    Ok(Frame::Join(Box::new(join)))
                }
                _ => {
                    // A wrong number consumes the attempt just like None.
                    if !self.phone() {
                        r.local.cancel(id)?;
                    }
                    Self::set_phase(&mut r, Phase::Cancelled(id))?;
                    self.cancel_frame(id)
                }
            }
        })?;
        if matches!(frame, Frame::Selection(_)) {
            self.stage = Stage::Waiting;
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests;
