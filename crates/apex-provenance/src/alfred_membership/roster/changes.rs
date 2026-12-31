use super::*;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub(super) device: Computer,
    pub(super) attempt: Attempt,
    pub(super) decisions: Box<[Signed; 2]>,
}

impl Join {
    pub(super) fn verify_decisions(&self, pins: &Pins) -> Result<(), String> {
        self.attempt.binding(pins)?;
        // The native clients verified the two reveals. Other replicas verify
        // both signatures over the exact same transcript and different buttons.
        let [phone, service] = self.decisions.as_ref();
        if phone.payload.len() > 4096 || phone.signature.len() > 128 {
            return Err("Oversized Alfred decision".into());
        }
        let choice = verify(&pins.phone, phone)?;
        let transcript: Key = serde_json::from_value(choice["match"].clone())
            .map_err(|_| "Missing number comparison")?;
        let digits = choice["selected"].as_str().ok_or("Missing Alfred number")?;
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid Alfred number".into());
        }
        let agreement = |action: &str| {
            json!({"domain": DOMAIN, "kind": "alfred.agree.v1",
            "action": action, "attempt": self.attempt, "match": transcript, "selected": digits})
        };
        if choice != agreement("select-number") {
            return Err("Wrong phone decision for this Alfred join".into());
        }
        check(
            &pins.service,
            service,
            &agreement("confirm-share-chat-and-work"),
        )
    }
}

/// A removal names the agreement, never a mutable label or reusable endpoint.
/// Losing the main phone or home stops this root until a new enrollment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Phone,
    Home,
    Computer(Id),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removal {
    seen: Head,
    by: Key,
    target: Target,
    proof: Signed,
}

impl Removal {
    fn document(seen: Head, by: Key, target: Target) -> Value {
        json!({"domain": DOMAIN, "kind":"alfred.leave.v1", "seen":seen, "by":by, "target":target})
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Change {
    Join(Join),
    Remove(Removal),
    Withdraw(Withdrawal),
}

/// Off won the race before the phone saw a join. Consume its proposed slot
/// without ever adding the machine, even if the original decision expired.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Withdrawal {
    pub(super) original: Join,
    proof: Signed,
}

impl Withdrawal {
    fn verify(&self, view: &View, roots: Roots) -> Result<(), String> {
        let join = &self.original;
        join.verify_decisions(&view.pins(roots, join.device)?)?;
        check(&join.device.service, &self.proof, &join.attempt.removal())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub(super) previous: Head,
    issued: u64,
    change: Change,
    seal: Signed,
}

impl Commit {
    fn document(previous: Head, issued: u64, change: &Change) -> Result<Value, String> {
        Ok(
            json!({"domain": DOMAIN, "kind":"alfred.commit.v1", "previous":previous,
            "issued":issued, "change":digest(change)?}),
        )
    }

    fn verify(&self, phone: Key) -> Result<(), String> {
        check(
            &phone,
            &self.seal,
            &Self::document(self.previous, self.issued, &self.change)?,
        )
    }

    pub(super) fn removed(&self) -> Option<Target> {
        match &self.change {
            Change::Remove(r) => Some(r.target),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    Changed,
    Duplicate,
    /// Persist this result too. Two different successors signed by the phone
    /// cannot safely be resolved by picking the longest history.
    Conflict,
}

impl View {
    fn contains(&self, target: Target) -> bool {
        !self.stopped
            && match target {
                Target::Home | Target::Phone => true,
                Target::Computer(id) => self.members.values().any(|m| m.attempt.id == id),
            }
    }
}

impl Replica<'_> {
    pub fn target(&self, service: Key) -> Option<Target> {
        self.view()
            .members
            .get(&service)
            .map(|m| Target::Computer(m.attempt.id))
    }

    /// Direct enrollment reconciles this computer's own Off. Wider
    /// removal rights belong to the separate membership protocol.
    pub(super) fn check_departure(&self, device: Computer, notice: &Removal) -> Result<(), String> {
        self.check_notice(notice)?;
        let member = self
            .at(notice.seen)?
            .members
            .get(&device.service)
            .ok_or("No such Alfred computer at that revision")?;
        if notice.by != device.service
            || member.device != device
            || notice.target != Target::Computer(member.attempt.id)
        {
            return Err("Expected this computer's own removal".into());
        }
        Ok(())
    }

    pub(super) fn check_notice(&self, notice: &Removal) -> Result<(), String> {
        let prior = self.at(notice.seen)?;
        let by = notice.by;
        if !prior.contains(notice.target) {
            return Err("No such Alfred agreement at that revision".into());
        }
        if by != self.roots.phone
            && !(by == self.roots.home && notice.target == Target::Home)
            && !prior.members.contains_key(&by)
        {
            return Err("Unknown removing computer".into());
        }
        check(
            &by,
            &notice.proof,
            &Removal::document(notice.seen, by, notice.target),
        )
    }

    // A previously observed suspension must still be readable after its
    // signer leaves. Only *new* decisions require current signing authority.
    fn current_remover(&self, notice: &Removal) -> Result<(), String> {
        if let Some(signer) = self.at(notice.seen)?.members.get(&notice.by) {
            if !self.view().contains(Target::Computer(signer.attempt.id)) {
                return Err("Removing computer has since left".into());
            }
        }
        Ok(())
    }

    pub(super) fn next(&self, entry: &Commit) -> Result<View, String> {
        if self.head() != entry.previous || self.view().stopped {
            return Err("Expected the next Alfred list revision".into());
        }
        entry.verify(self.roots.phone)?;
        let mut next = self.view().clone();
        match &entry.change {
            Change::Withdraw(w) => {
                w.verify(&next, self.roots)?;
                next.retired_links.insert(w.original.device.link);
                next.joined += 1;
            }
            Change::Join(join) => {
                let pins = next.pins(self.roots, join.device)?;
                if !join.attempt.live(entry.issued) {
                    return Err("Expired Alfred join".into());
                }
                join.verify_decisions(&pins)?;
                if self
                    .history
                    .iter()
                    .any(|v| v.contains(Target::Computer(join.attempt.id)))
                {
                    return Err("Alfred agreement already used".into());
                }
                next.members.insert(
                    join.device.service,
                    Member {
                        device: join.device,
                        attempt: join.attempt.clone(),
                    },
                );
                next.joined += 1;
            }
            Change::Remove(notice) => {
                self.check_notice(notice)?;
                self.current_remover(notice)?;
                if !next.contains(notice.target) {
                    return Err("Alfred agreement is already gone".into());
                }
                match notice.target {
                    Target::Computer(id) => {
                        let member = next
                            .members
                            .values()
                            .find(|m| m.attempt.id == id)
                            .ok_or("Missing removed computer")?;
                        next.retired_links.insert(member.device.link);
                        next.members.retain(|_, m| m.attempt.id != id);
                    }
                    Target::Phone | Target::Home => next.stopped = true,
                }
            }
        }
        next.head = Head {
            revision: entry.previous.revision + 1,
            digest: digest(&(
                DOMAIN,
                "alfred.list.v1",
                entry.previous,
                entry.issued,
                &entry.change,
            ))?,
        };
        Ok(next)
    }

    /// Only this replica's phone serializes successors. Persist before delivery.
    fn commit(
        &mut self,
        change: Change,
        phone: &Ed25519KeyPair,
        now: u64,
    ) -> Result<Commit, String> {
        if self.site != Site::Phone || self.state.conflict.is_some() {
            return Err("Only the main phone can commit this list".into());
        }
        ensure_key(self.roots.phone, phone)?;
        let previous = self.head();
        let seal = sign(phone, &Commit::document(previous, now, &change)?)?;
        let entry = Commit {
            previous,
            issued: now,
            change,
            seal,
        };
        self.apply(entry.clone(), now)?;
        Ok(entry)
    }

    pub fn accept_join(
        &mut self,
        join: Join,
        phone: &Ed25519KeyPair,
        now: u64,
    ) -> Result<Commit, String> {
        self.ready()?;
        if let Some(entry) = self
            .state
            .log
            .iter()
            .find(|e| matches!(&e.change, Change::Join(old) if old.attempt == join.attempt))
        {
            if digest(&entry.change)? == digest(&Change::Join(join))? {
                return Ok(entry.clone());
            }
            return Err("Conflicting Alfred agreement".into());
        }
        // A native cancellation wins over a delayed, otherwise valid join.
        // Historical duplicates above only return an already signed revision.
        if let Some(check) = &self.state.enrollment {
            check.authorize_join(&join, now)?;
        }
        self.commit(Change::Join(join), phone, now)
    }

    pub fn accept_removal(
        &mut self,
        notice: Removal,
        phone: &Ed25519KeyPair,
        now: u64,
    ) -> Result<Commit, String> {
        if let Some(entry) = self
            .state
            .log
            .iter()
            .find(|e| e.removed() == Some(notice.target))
        {
            return Ok(entry.clone());
        }
        self.commit(Change::Remove(notice), phone, now)
    }

    pub fn withdrawal(&self, key: &Ed25519KeyPair) -> Result<Withdrawal, String> {
        let (
            Site::Computer(device),
            Record::Removed {
                attempt,
                acknowledged: false,
                link: Some(link),
                decisions: Some(decisions),
            },
        ) = (self.site, &self.local.record)
        else {
            return Err("No pending withdrawal".into());
        };
        ensure_key(device.service, key)?;
        let device = Computer {
            link: *link,
            ..device
        };
        attempt.binding(&self.view().pins(self.roots, device)?)?;
        Ok(Withdrawal {
            original: Join {
                device,
                attempt: attempt.clone(),
                decisions: decisions.clone(),
            },
            proof: sign(key, &attempt.removal())?,
        })
    }

    /// If a commit won the race, return it for catch-up. A committed join
    /// keeps the local Off pending, so it can be removed by its exact ID.
    pub fn accept_withdrawal(
        &mut self,
        w: Withdrawal,
        phone: &Ed25519KeyPair,
        now: u64,
    ) -> Result<Commit, String> {
        let slot = w
            .original
            .attempt
            .list_revision
            .checked_sub(1)
            .ok_or("Invalid withdrawal")?;
        if let Some(entry) = self
            .state
            .log
            .get(usize::try_from(slot).map_err(|_| "Invalid revision")?)
        {
            w.verify(self.at(entry.previous)?, self.roots)?;
            return Ok(entry.clone());
        }
        self.commit(Change::Withdraw(w), phone, now)
    }

    /// One entry per transaction. Verify an old successor before treating it as
    /// either a harmless retry or a signed conflict. Gaps require catch-up.
    pub fn apply(&mut self, entry: Commit, now: u64) -> Result<Applied, String> {
        self.at(entry.previous)?;
        if entry.issued > now {
            return Err("Alfred list update is in the future".into());
        }
        if let Some(old) = self.state.log.get(entry.previous.revision as usize) {
            entry.verify(self.roots.phone)?;
            if digest(old)? == digest(&entry)? {
                return Ok(Applied::Duplicate);
            }
            if self.state.conflict.is_none() {
                let mut state = self.state.clone();
                self.local.clear_checkpoints()?;
                state.conflict = Some(Box::new(entry));
                state.renewal = None;
                self.save(state)?;
            }
            return Ok(Applied::Conflict);
        }
        if self.state.conflict.is_some() {
            return Err("Conflicting signed Alfred lists".into());
        }
        let next = self.next(&entry)?;
        let mut state = self.state.clone();
        state.renewal = None;
        state.clock_floor = state.clock_floor.max(entry.issued);
        state.observed_ms = state.observed_ms.max(now);
        state.pending.retain(|r| next.contains(r.target));
        if let Some(check) = &mut state.enrollment {
            check.retire();
        }
        state.log.push(entry);
        if next.stopped {
            self.local.clear_checkpoints()?;
        }
        self.sync_local(&next)?;
        self.save(state)?;
        self.history.push(next);
        Ok(Applied::Changed)
    }

    fn sync_local(&mut self, next: &View) -> Result<(), String> {
        let Site::Computer(d) = self.site else {
            return Ok(());
        };
        let attempt = match &self.local.record {
            Record::Pending { attempt }
            | Record::Matched { attempt, .. }
            | Record::Removed {
                attempt,
                acknowledged: false,
                ..
            } => attempt.clone(),
            _ => return Ok(()),
        };
        if next.stopped
            || (self.target(d.service) == Some(Target::Computer(attempt.id))
                && !next.contains(Target::Computer(attempt.id)))
        {
            // This exact departure has the phone's signed list commitment.
            self.local.save(Record::Removed {
                attempt,
                acknowledged: true,
                link: None,
                decisions: None,
            })?;
        } else if next.head.revision == attempt.list_revision
            && !next.contains(Target::Computer(attempt.id))
        {
            // Another proposal won the slot. An old confirmation can no longer
            // be published. Never cancel an unaffected, older match.
            self.local.save(Record::Cancelled {
                min_revision: next.head.revision + 1,
            })?;
        }
        Ok(())
    }

    /// This write needs neither signing material nor a reachable phone.
    /// After recovery, sign and deliver the notice for the original attempt.
    pub fn off(&mut self) -> Result<(), String> {
        if !matches!(self.site, Site::Computer(_)) {
            return Err("Expected a computer".into());
        }
        self.local.off()
    }

    pub fn removal_request(
        &mut self,
        target: Target,
        key: &Ed25519KeyPair,
    ) -> Result<Removal, String> {
        let by = self.identity();
        ensure_key(by, key)?;
        if let Site::Computer(d) = self.site {
            let own = self
                .target(d.service)
                .ok_or("Waiting for the signed join revision")?;
            if target != own {
                self.participating()?;
            }
        }
        let seen = self.head();
        let proof = sign(key, &Removal::document(seen, by, target))?;
        let notice = Removal {
            seen,
            by,
            target,
            proof,
        };
        self.observe(notice.clone())?;
        Ok(notice)
    }

    /// Process the signed notice directly, even with the home or phone down.
    /// An unrelated join at the next revision must not erase this suspension.
    pub fn observe(&mut self, notice: Removal) -> Result<(), String> {
        self.check_notice(&notice)?;
        if !self.view().contains(notice.target) {
            return Ok(());
        }
        self.current_remover(&notice)?;
        if let Some(previous) = self
            .state
            .pending
            .iter()
            .find(|n| n.target == notice.target)
        {
            if self.current_remover(previous).is_ok() {
                return Ok(());
            }
        }
        if matches!(notice.target, Target::Home | Target::Phone) {
            self.local.clear_checkpoints()?;
        }
        if self.target(self.identity()) == Some(notice.target) {
            self.local.off()?;
        }
        let mut state = self.state.clone();
        state.pending.retain(|n| n.target != notice.target);
        state.pending.push(notice);
        state.renewal = None;
        self.save(state)
    }
}
