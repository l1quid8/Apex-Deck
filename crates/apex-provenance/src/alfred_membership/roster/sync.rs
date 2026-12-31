use super::*;

/// Signatures are over one head and issuance time. Never renew from delivery
/// time, or count the home, the link itself, or another replica's cache.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renewal {
    pub issued: u64,
    pub signatures: Vec<(Key, Signed)>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    head: Head,
    pub(super) by: Key,
    proof: Signed,
}

impl Replica<'_> {
    /// Find a common ancestor after a gap or fork, including the pinned root.
    pub fn head_at(&self, revision: u64) -> Option<Head> {
        self.history
            .get(usize::try_from(revision).ok()?)
            .map(|v| v.head)
    }

    /// On reconnect, fetch one successor at a time. Unknown parents require
    /// replay from a common ancestor, never installation of an opaque snapshot.
    pub fn successor(&self, after: Head) -> Result<Option<&Commit>, String> {
        self.at(after)?;
        Ok(self.state.log.get(after.revision as usize))
    }

    pub fn removals(&self) -> &[Removal] {
        &self.state.pending
    }

    /// Regenerate a lost receipt after restart, even after another revision
    /// has arrived. Only return departures from the verified history.
    pub fn removal_history(&self) -> impl Iterator<Item = (Head, Target)> + '_ {
        self.state
            .log
            .iter()
            .zip(self.history.iter().skip(1))
            .filter_map(|(entry, view)| entry.removed().map(|target| (view.head, target)))
    }

    /// Unpublished local Off survives even if it raced a signed join.
    pub fn awaiting_off(&self) -> Option<Target> {
        match &self.local.record {
            Record::Removed {
                attempt,
                acknowledged: false,
                ..
            } => Some(Target::Computer(attempt.id)),
            _ => None,
        }
    }

    pub(super) fn recipients(&self, head: Head) -> Result<BTreeSet<Key>, String> {
        self.at(head)?;
        let index = (head.revision as usize)
            .checked_sub(1)
            .ok_or("No removal at root")?;
        self.state.log[index]
            .removed()
            .ok_or("Expected a removal revision")?;
        // Include the removed machine, exclude future members. The phone's
        // signed commit is already its own receipt.
        let mut recipients = BTreeSet::from([self.roots.home]);
        recipients.extend(self.history[index].members.keys().copied());
        Ok(recipients)
    }

    fn receipt_document(head: Head, by: Key) -> Value {
        json!({"domain": DOMAIN, "kind": "alfred.applied.v1", "head":head, "by":by})
    }

    pub fn receipt(&self, head: Head, key: &Ed25519KeyPair) -> Result<Receipt, String> {
        let by = self.identity();
        ensure_key(by, key)?;
        if !self.recipients(head)?.contains(&by) {
            return Err("This installation was not a recipient".into());
        }
        let proof = sign(key, &Self::receipt_document(head, by))?;
        Ok(Receipt { head, by, proof })
    }

    pub(super) fn check_receipt(&self, receipt: &Receipt) -> Result<(), String> {
        let Receipt { head, by, proof } = receipt;
        if !self.recipients(*head)?.contains(by) {
            return Err("Unexpected Alfred receipt".into());
        }
        check(by, proof, &Self::receipt_document(*head, *by))
    }

    pub fn record_receipt(&mut self, receipt: Receipt) -> Result<(), String> {
        self.check_receipt(&receipt)?;
        if self
            .state
            .receipts
            .iter()
            .any(|r| r.by == receipt.by && r.head == receipt.head)
        {
            return Ok(());
        }
        let mut state = self.state.clone();
        state.receipts.push(receipt);
        self.save(state)
    }

    pub fn awaiting(&self, head: Head) -> Result<BTreeSet<Key>, String> {
        let mut waiting = self.recipients(head)?;
        for r in &self.state.receipts {
            if r.head == head {
                waiting.remove(&r.by);
            }
        }
        Ok(waiting)
    }

    fn word(&self, issued: u64) -> Value {
        json!({"domain": DOMAIN, "kind":"alfred.list.current.v1", "head":self.head(), "issued":issued})
    }

    /// Native code supplies its own time. Only the main phone initiates while
    /// unlocked. A relay never gets to pick a future issue time.
    pub fn attest(
        &self,
        issued: u64,
        key: &Ed25519KeyPair,
        now: u64,
    ) -> Result<(Key, Signed), String> {
        self.participating()?;
        let by = self.identity();
        ensure_key(by, key)?;
        if self.site == Site::Home
            || now < self.state.observed_ms
            || issued < self.state.clock_floor
            || issued > now
            || now - issued >= FRESH_MS
        {
            return Err("Cannot confirm this Alfred list".into());
        }
        Ok((by, sign(key, &self.word(issued))?))
    }

    pub(super) fn check_renewal(&self, renewal: &Renewal) -> Result<(), String> {
        self.ready()?;
        let mut required = BTreeSet::from([self.roots.phone]);
        required.extend(self.view().members.keys().copied());
        if required.len() != renewal.signatures.len() {
            return Err("Missing Alfred list confirmations".into());
        }
        let word = self.word(renewal.issued);
        for (by, proof) in &renewal.signatures {
            if !required.remove(by) {
                return Err("Unknown or repeated Alfred signer".into());
            }
            check(by, proof, &word)?;
        }
        Ok(())
    }

    pub fn renew(&mut self, renewal: Renewal, now: u64) -> Result<(), String> {
        self.participating()?;
        let issued = renewal.issued;
        if now < self.state.observed_ms
            || issued < self.state.clock_floor
            || issued > now
            || now - issued >= FRESH_MS
        {
            return Err("Stale Alfred renewal".into());
        }
        self.check_renewal(&renewal)?;
        if self
            .state
            .renewal
            .as_ref()
            .is_some_and(|last| last.issued == issued)
        {
            return Ok(());
        }
        let mut state = self.state.clone();
        state.clock_floor = issued;
        state.observed_ms = now;
        state.renewal = Some(renewal);
        self.save(state)
    }

    /// Return a deadline only for a verified local member. Retire an observed
    /// expiration or backwards clock across reopen, without writing per frame.
    pub fn current_until(&mut self, now: u64) -> Result<Option<u64>, String> {
        if self.participating().is_err() {
            return Ok(None);
        }
        let Some(renewal) = &self.state.renewal else {
            return Ok(None);
        };
        let until = renewal
            .issued
            .checked_add(FRESH_MS)
            .ok_or("Invalid Alfred renewal time")?;
        if now < self.state.observed_ms || now < self.state.clock_floor || now >= until {
            let mut state = self.state.clone();
            state.renewal = None;
            state.clock_floor = renewal.issued + 1;
            state.observed_ms = state.observed_ms.max(now);
            self.save(state)?;
            return Ok(None);
        }
        Ok(Some(until))
    }
}
