use super::*;

impl Enrollment<'_> {
    pub(super) fn start_document(
        &self,
        pins: &Pins,
        sequence: u64,
        issued: u64,
    ) -> Result<Value, String> {
        Ok(
            json!({"domain":DOMAIN, "kind":"alfred.start.v1", "sequence":sequence,
            "issued":issued, "proposal":pins.digest()?, "connection":self.binding}),
        )
    }

    fn offer_document(&self, attempt: &Attempt, commitment: &Commitment, sequence: u64) -> Value {
        json!({"domain":DOMAIN, "kind":"alfred.offer.v1","sequence":sequence,
            "attempt":attempt,"commitment":commitment,"connection":self.binding})
    }

    // Cancellations can be delivered on a fresh connection, but never for
    // another proposal, role, or attempt.
    fn cancellation(&self, id: Id) -> Value {
        json!({"domain":DOMAIN, "kind":"alfred.cancel.v1", "attempt":id,
            "device":self.device,"roots":self.local.roots})
    }

    pub(super) fn cancel_frame(&self, id: Id) -> Result<Frame, String> {
        Ok(Frame::Cancel {
            id,
            proof: sign(self.local.signer, &self.cancellation(id))?,
        })
    }

    fn offer(
        &mut self,
        r: &mut Replica<'_>,
        sequence: u64,
        issued: u64,
        proof: Signed,
        now: u64,
    ) -> Result<Frame, String> {
        if self.phone()
            || !matches!(self.stage, Stage::Idle)
            || sequence == 0
            || !now.checked_sub(issued).is_some_and(|age| age < CHECK_MS)
            || r.state
                .enrollment
                .as_ref()
                .is_some_and(|c| sequence <= c.sequence || issued < c.issued)
        {
            return Err("Expected a fresh start from the main phone".into());
        }
        let pins = r.pins_for(self.device)?;
        check(
            &pins.phone,
            &proof,
            &self.start_document(&pins, sequence, issued)?,
        )?;
        // The two random values are never journaled. Only a fresher signed
        // start can supersede a check interrupted before confirmation.
        if let Record::Pending { attempt } = &r.local.record {
            r.local.cancel(attempt.id)?;
        }
        let (attempt, pins) = r.begin(now)?;
        let pending = PendingMatch::begin(Side::Computer, attempt.binding(&pins)?)?;
        let commitment = pending.commitment();
        let proof = sign(
            self.local.signer,
            &self.offer_document(&attempt, &commitment, sequence),
        )?;
        self.record_start(r, sequence, issued)?;
        self.sequence = sequence;
        self.attempt = Some(attempt.clone());
        self.stage = Stage::Offered(pending);
        Ok(Frame::Offer {
            attempt,
            commitment,
            proof,
        })
    }

    fn cancel(
        &mut self,
        r: &mut Replica<'_>,
        id: Id,
        proof: Signed,
    ) -> Result<Option<Frame>, String> {
        let signer = if self.phone() {
            self.device.service
        } else {
            self.local.roots.phone
        };
        check(&signer, &proof, &self.cancellation(id))?;
        let c = r
            .state
            .enrollment
            .as_ref()
            .filter(|c| c.device == self.device)
            .ok_or("Missing Alfred check")?;
        if matches!(c.phase, Phase::Cancelled(old) if old == id) {
            return Ok(None);
        }
        if self.phone() {
            match &c.phase {
                Phase::Selected { attempt, .. } if attempt.id == id => {}
                Phase::Checking
                    if c.sequence == self.sequence
                        && self.attempt.as_ref().is_some_and(|a| a.id == id) => {}
                _ => return Err("No such phone selection".into()),
            }
        } else {
            match &r.local.record {
                Record::Pending { attempt } if attempt.id == id => r.local.cancel(id)?,
                Record::Matched { attempt, .. }
                    if attempt.id == id && r.target(self.device.service).is_none() =>
                {
                    // Yes and Cancel crossed in flight. Retire the unused
                    // proposal with a signed withdrawal, including on retry.
                    r.off()?;
                    self.stage = Stage::Ended;
                    return Ok(Some(Frame::Withdraw(Box::new(
                        r.withdrawal(self.local.signer)?,
                    ))));
                }
                _ => return Err("No such pending computer check".into()),
            }
        }
        Self::set_phase(r, Phase::Cancelled(id))?;
        self.stage = Stage::Ended;
        Ok(None)
    }

    fn answer_join(&mut self, r: &mut Replica<'_>, join: Join, now: u64) -> Result<Frame, String> {
        let checkpoint = r.state.enrollment.as_ref().ok_or("No native phone check")?;
        let slot = join
            .attempt
            .list_revision
            .checked_sub(1)
            .ok_or("Missing join revision")?;
        // A previous answer was lost or a competing change consumed the
        // proposal. Send that exact signed successor for reconciliation.
        if let Some(entry) = r
            .state
            .log
            .get(usize::try_from(slot).map_err(|_| "Invalid join revision")?)
        {
            join.verify_decisions(&r.at(entry.previous)?.pins(r.roots, self.device)?)?;
            return Ok(Frame::Update(Box::new(entry.clone())));
        }
        if checkpoint.authorize_join(&join, now).is_err() || !join.attempt.live(now) {
            // The computer may already have saved Yes while its phone
            // cancelled or timed out. A mere rejection strands it in Matched.
            // Validate both decisions before signing the targeted cancellation.
            join.verify_decisions(&r.pins_for(self.device)?)?;
            let id = join.attempt.id;
            if matches!(&checkpoint.phase, Phase::Selected { attempt, .. } if attempt.id == id) {
                Self::set_phase(r, Phase::Cancelled(id))?;
            }
            return self.cancel_frame(id);
        }
        let update = r.accept_join(join, self.local.signer, now)?;
        self.stage = Stage::Ended;
        Ok(Frame::Update(Box::new(update)))
    }

    /// Process a direct channel frame. All inputs except the frame come
    /// from local native state. A failed exchange must be dropped.
    pub fn receive<F>(
        &mut self,
        store: &mut Store<F>,
        frame: Frame,
        now: u64,
    ) -> Result<Option<Frame>, String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        let mut conflict = false;
        let output = store.transaction(|journal| {
            let mut r = self.local.open(journal)?;
            match frame {
                Frame::Start {
                    sequence,
                    issued,
                    proof,
                } => self.offer(&mut r, sequence, issued, proof, now).map(Some),
                Frame::Cancel { id, proof } => self.cancel(&mut r, id, proof),
                Frame::Join(join) if self.phone() && join.device == self.device => {
                    self.answer_join(&mut r, *join, now).map(Some)
                }
                Frame::Withdraw(w) if self.phone() && w.original.device == self.device => {
                    let update = r.accept_withdrawal(*w, self.local.signer, now)?;
                    Ok(Some(Frame::Update(Box::new(update))))
                }
                Frame::Remove(n) if self.phone() => {
                    r.check_departure(self.device, &n)?;
                    let update = r.accept_removal(*n, self.local.signer, now)?;
                    Ok(Some(Frame::Update(Box::new(update))))
                }
                Frame::Applied(receipt) if self.phone() && receipt.by == self.device.service => {
                    r.record_receipt(receipt)?;
                    Ok(None)
                }
                Frame::Update(update) if !self.phone() => {
                    let removed = update.removed();
                    let revision = update
                        .previous
                        .revision
                        .checked_add(1)
                        .ok_or("Invalid Alfred revision")?;
                    let applied = r.apply(*update, now)?;
                    conflict = applied == Applied::Conflict;
                    if !conflict && removed.is_some() {
                        let head = r.head_at(revision).ok_or("Missing removal revision")?;
                        if r.recipients(head)?.contains(&self.device.service) {
                            return Ok(Some(Frame::Applied(r.receipt(head, self.local.signer)?)));
                        }
                    }
                    Ok(None)
                }
                other => self.compare(&r, other, now),
            }
        })?;
        // Conflict is a durable result even though the exchange must fail.
        if conflict {
            return Err("Conflicting signed Alfred lists".into());
        }
        Ok(output)
    }

    fn compare(
        &mut self,
        r: &Replica<'_>,
        frame: Frame,
        now: u64,
    ) -> Result<Option<Frame>, String> {
        self.current(r, now)?;
        let pins = r.pins_for(self.device)?;
        let stage = std::mem::replace(&mut self.stage, Stage::Ended);
        match (stage, frame) {
            (
                Stage::Started,
                Frame::Offer {
                    attempt,
                    commitment,
                    proof,
                },
            ) if self.phone() => {
                if !attempt.live(now) {
                    return Err("Expired Alfred offer".into());
                }
                check(
                    &pins.service,
                    &proof,
                    &self.offer_document(&attempt, &commitment, self.sequence),
                )?;
                let pending = PendingMatch::begin(Side::Phone, attempt.binding(&pins)?)?;
                let own = pending.commitment();
                self.stage = Stage::Locked(pending.lock(commitment)?);
                self.attempt = Some(attempt);
                Ok(Some(Frame::Lock(own)))
            }
            (Stage::Offered(pending), Frame::Lock(peer)) => {
                let locked = pending.lock(peer)?;
                let reveal = locked.reveal();
                self.stage = Stage::Locked(locked);
                Ok(Some(Frame::Reveal(reveal)))
            }
            (Stage::Locked(locked), Frame::Reveal(peer)) => {
                let reply = self.phone().then(|| Frame::Reveal(locked.reveal()));
                self.stage = Stage::Compare(locked.finish(peer)?);
                Ok(reply)
            }
            (Stage::Compare(code), Frame::Selection(choice)) if !self.phone() => {
                let attempt = self.attempt.as_ref().ok_or("Missing Alfred attempt")?;
                attempt.confirmation(&pins, &code, &choice, now)?;
                self.stage = Stage::Confirm(code, choice);
                Ok(None)
            }
            _ => Err("Unexpected Alfred enrollment frame".into()),
        }
    }

    /// Recover delivery from durable evidence only. Never reconstruct or
    /// reissue a number comparison. Reconnect with the original public link
    /// identity, even if Off has already discarded its private key.
    pub fn recover<F>(&mut self, store: &mut Store<F>, now: u64) -> Result<Option<Frame>, String>
    where
        F: FnMut(&mut Journal) -> Result<(), String>,
    {
        if !matches!(self.stage, Stage::Idle) {
            return Err("Expected a fresh connection".into());
        }
        store.transaction(|journal| {
            let mut r = self.local.open(journal)?;
            if !self.phone() {
                // Off can cancel the local match without a signing key.
                // The protected offer keeps the ID needed to release the
                // waiting phone even when both devices have since restarted.
                if let Some(Phase::Offered(id)) = r
                    .state
                    .enrollment
                    .as_ref()
                    .filter(|c| c.device == self.device)
                    .map(|c| &c.phase)
                {
                    let id = *id;
                    match r.local.record {
                        Record::Pending { .. } => r.local.cancel(id)?,
                        Record::Cancelled { .. } => {}
                        _ => return Err("Inconsistent pending Alfred check".into()),
                    }
                    Self::set_phase(&mut r, Phase::Cancelled(id))?;
                    return self.cancel_frame(id).map(Some);
                }
                if let Some(target) = r.awaiting_off() {
                    return if r.target(self.device.service) == Some(target) {
                        Ok(Some(Frame::Remove(Box::new(
                            r.removal_request(target, self.local.signer)?,
                        ))))
                    } else {
                        Ok(Some(Frame::Withdraw(Box::new(
                            r.withdrawal(self.local.signer)?,
                        ))))
                    };
                }
                if matches!(r.local.record, Record::Matched { .. })
                    && r.target(self.device.service).is_none()
                {
                    return Ok(Some(Frame::Join(Box::new(r.join_request()?))));
                }
            }
            if let Some(c) = r
                .state
                .enrollment
                .as_ref()
                .filter(|c| c.device == self.device)
            {
                match &c.phase {
                    Phase::Selected { attempt, .. }
                        if self.phone() && c.live(now) && attempt.live(now) =>
                    {
                        r.ready()?;
                        self.sequence = c.sequence;
                        self.attempt = Some(attempt.clone());
                        self.stage = Stage::Waiting;
                    }
                    Phase::Cancelled(id) => return self.cancel_frame(*id).map(Some),
                    _ => {}
                }
            }
            Ok(None)
        })
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Store<F> {
    /// The computer can turn Alfred off with no channel, phone, or key.
    pub fn off(&mut self, uid: u32, folder: &str) -> Result<(), String> {
        self.transaction(|journal| journal.alfred_membership(uid, folder)?.off())
    }
}
