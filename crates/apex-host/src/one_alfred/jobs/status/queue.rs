//! The home owns routing. A retry uses its protected copy of the exact job,
//! even if today's inventory would pick a different computer. No background
//! task runs this trial. A live, authenticated pair advances one step at a time.
use super::*;
use crate::personal::authority_guard;

mod chat;

pub(super) const QUEUE: &str = "alfred-home-jobs-v1.json";
pub(super) const MAX_THREAD: usize = 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum State {
    // Chat reset, a missing route commitment or a departed sender. Retain
    // the ticket to fence replays, without keeping an undeliverable report.
    Retired,
    Queued,
    Sent,
    Accepted,
    Resuming {
        boot: Id,
    },
    // Earlier queues could record these decisions without a target report.
    #[serde(alias = "Cancelled")]
    Stopping,
    #[serde(alias = "Expired")]
    Expiring,
    Finished {
        report: Report,
        acknowledged: bool,
        #[serde(default)]
        expired: bool,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    // Stable native request ID. Neither a job ID nor an authorization.
    request: Id,
    status: Status,
    ticket: Ticket,
    state: State,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    version: u8,
    owner: (Id, Key),
    entries: Vec<Entry>,
}

impl Ledger {
    fn index(&self, ticket: Ticket) -> Result<usize, String> {
        self.entries
            .iter()
            .position(|e| e.ticket == ticket)
            .ok_or_else(|| "Unknown Alfred status ticket".into())
    }
}

type Signer<'a> = Box<dyn Fn(&Value) -> Result<Signed, String> + Send + Sync + 'a>;

pub struct Home<'a> {
    pub(super) host: &'a Host,
    pub(super) admission: Admission,
    pub(super) owner: (Id, Key),
    signer: Signer<'a>,
    #[cfg(test)]
    pub(super) fail_after_publish: std::cell::Cell<bool>,
}

impl<'a> Home<'a> {
    #[cfg(test)]
    pub(super) fn open(
        host: &'a Host,
        home: &Replica<'_>,
        signer: &'a Ed25519KeyPair,
        first: bool,
    ) -> Result<Self, String> {
        Self::open_signed(
            host,
            home,
            signing_identity(signer),
            first,
            Admission::UnsignedFixture,
            move |doc| sign(signer, doc),
        )
    }

    /// Use the installed home identity only for the two closed confirmations.
    /// No packet from a computer can supply a document to sign.
    /// A first handoff must create a fresh queue. Only a restart or reconnect
    /// can open a previously committed ledger.
    pub fn open_signed(
        host: &'a Host,
        home: &Replica<'_>,
        identity: Key,
        first: bool,
        admission: Admission,
        sign: impl Fn(&Value) -> Result<Signed, String> + Send + Sync + 'a,
    ) -> Result<Self, String> {
        let owner = home.read_home()?;
        if identity != owner.1 {
            return Err("Wrong Alfred queue signer".into());
        }
        let queue = Self {
            host,
            owner,
            admission,
            signer: Box::new(sign),
            #[cfg(test)]
            fail_after_publish: Default::default(),
        };
        let _guard = authority_guard(host.store().folder());
        queue.load(first)?;
        Ok(queue)
    }

    // Always reload under the folder lock. Even a save whose response was
    // lost cannot leave a stale in-memory owner free to send work or receipts.
    fn load(&self, first: bool) -> Result<Ledger, String> {
        let path = self.host.store().root().join(QUEUE);
        let ledger: Ledger = match authority_file::read(&path) {
            Ok(_) if first => return Err("Alfred home queue already exists".into()),
            Ok(bytes) if bytes.len() <= MAX_BYTES => {
                serde_json::from_slice(&bytes).map_err(|_| "Unreadable Alfred home queue")?
            }
            Ok(_) => return Err("Alfred home queue exceeds capacity".into()),
            Err(e) if first && e.kind() == std::io::ErrorKind::NotFound => {
                let ledger = Ledger {
                    version: 1,
                    owner: self.owner,
                    entries: Vec::new(),
                };
                self.save(&ledger)?;
                return Ok(ledger);
            }
            Err(e) => return Err(e.to_string()),
        };
        if ledger.version != 1 || ledger.owner != self.owner || ledger.entries.len() > MAX_JOBS {
            return Err("Invalid Alfred home queue".into());
        }
        let (mut requests, mut jobs, mut approvals) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for e in &ledger.entries {
            let job = &e.status.job;
            if e.status.verify_request(self.admission)?.is_some() && job.id != e.request {
                return Err("Changed Alfred chat ticket".into());
            }
            if (job.scope.alfred, job.scope.home) != self.owner
                || !requests.insert(e.request)
                || !jobs.insert(job.id)
                || !approvals.insert(job.authorization)
                || job.ticket()? != e.ticket
                || !(1..=MAX_THREAD).contains(&e.status.thread.len())
            {
                return Err("Invalid queued Alfred job".into());
            }
            if let State::Finished { report, .. } = &e.state {
                report.verify(&e.status)?;
            }
        }
        Ok(ledger)
    }

    fn save(&self, ledger: &Ledger) -> Result<(), String> {
        let next = serde_json::to_vec(ledger).map_err(|e| e.to_string())?;
        if next.len() > MAX_BYTES {
            return Err("Alfred home queue exceeds capacity".into());
        }
        authority_file::write(&self.host.store().root().join(QUEUE), &next)
            .map_err(|e| e.to_string())?;
        #[cfg(test)]
        if self.fail_after_publish.get() {
            return Err("Simulated failure syncing the queue directory".into());
        }
        Ok(())
    }

    // A backup may predate the first send even after the worker finished.
    // Persist the stop before reconnecting, including across clock rollback.
    fn refresh(
        &self,
        home: &mut Replica<'_>,
        now: u64,
    ) -> Result<(Ledger, BTreeMap<Key, Scope>), String> {
        if home.read_home()? != self.owner {
            return Err("Changed Alfred queue owner".into());
        }
        let (_, members) = home.work_routes(now)?;
        let mut ledger = self.load(false)?;
        let mut changed = false;
        for e in &mut ledger.entries {
            if now.saturating_sub(e.status.job.asked) >= DAY {
                e.state = match e.state {
                    State::Queued | State::Sent | State::Accepted | State::Resuming { .. } => {
                        State::Expiring
                    }
                    _ => continue,
                };
                changed = true;
            }
        }
        if changed {
            self.save(&ledger)?;
        }
        Ok((ledger, members))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue(
        &self,
        home: &mut Replica<'_>,
        request: Id,
        offers: &[Offer],
        thread: &str,
        asked: u64,
        now: u64,
    ) -> Result<Option<Ticket>, String> {
        if self.admission != Admission::UnsignedFixture {
            return Err("Alfred requires a signed status request".into());
        }
        let _guard = authority_guard(self.host.store().folder());
        let (mut ledger, members) = self.refresh(home, now)?;
        if let Some(e) = ledger.entries.iter().find(|e| e.request == request) {
            let job = &e.status.job;
            if job.intent.is_some()
                || job.asked != asked
                || e.status.thread != thread
                || members.get(&job.scope.machine) != Some(&job.scope)
            {
                return Err("Changed Alfred request or agreement".into());
            }
            // A caller retrying an uncertain enqueue must not receive a
            // ticket merely because a failed rename is currently visible.
            self.save(&ledger)?;
            return Ok(Some(e.ticket));
        }
        if ledger.entries.len() >= MAX_JOBS || !(1..=MAX_THREAD).contains(&thread.len()) {
            return Err("Alfred queue limit reached".into());
        }
        let status = match plan(home, offers, thread, asked, now)? {
            Plan::Ask => return Ok(None),
            Plan::Wait(status) | Plan::Send(status) => status,
        };
        let ticket = status.job.ticket()?;
        ledger.entries.push(Entry {
            request,
            status,
            ticket,
            state: State::Queued,
        });
        self.save(&ledger)?;
        Ok(Some(ticket))
    }

    /// Recover in insertion order. Inventory changes, including a rejoin
    /// under the same service key, can never redirect a saved ticket.
    pub fn pending(&self, home: &mut Replica<'_>, now: u64) -> Result<Vec<Ticket>, String> {
        let _guard = authority_guard(self.host.store().folder());
        let (ledger, members) = self.refresh(home, now)?;
        Ok(ledger
            .entries
            .iter()
            .filter(|e| {
                let scope = e.ticket.scope;
                members.get(&scope.machine) == Some(&scope)
                    && !matches!(
                        e.state,
                        State::Retired
                            | State::Finished {
                                acknowledged: true,
                                ..
                            }
                    )
                    && self.check_chat(home, e).is_ok()
            })
            .map(|e| e.ticket)
            .collect())
    }

    /// A final save can become visible before the caller hears back. Keep
    /// those tickets discoverable after restart, separately from the work
    /// queue. Retrieving an outcome still requires a live exchange.
    pub fn completed(&self, home: &mut Replica<'_>, now: u64) -> Result<Vec<(Id, Ticket)>, String> {
        let _guard = authority_guard(self.host.store().folder());
        let (ledger, members) = self.refresh(home, now)?;
        Ok(ledger
            .entries
            .iter()
            .filter_map(|e| {
                let scope = e.ticket.scope;
                (members.get(&scope.machine) == Some(&scope)
                    && matches!(
                        e.state,
                        State::Finished {
                            acknowledged: true,
                            ..
                        }
                    ))
                .then_some((e.request, e.ticket))
            })
            .collect())
    }

    /// A stop can be recorded offline. Even a queued copy needs the target's
    /// signed answer before the home can say whether the job stopped.
    pub fn cancel(&self, assistant: &str, ticket: Ticket) -> Result<(), String> {
        let _guard = authority_guard(self.host.store().folder());
        let mut ledger = self.load(false)?;
        let i = ledger.index(ticket)?;
        let e = &mut ledger.entries[i];
        // The ledger covers all assistants on this installation. Only the
        // original signed action establishes which one can stop the ticket.
        if e.status
            .verify_request(self.admission)?
            .is_some_and(|note| note.home_id != assistant)
        {
            return Err("Unknown Alfred status ticket".into());
        }
        if matches!(
            e.state,
            State::Queued | State::Sent | State::Accepted | State::Resuming { .. }
        ) {
            e.state = State::Stopping;
        }
        // Preserve an existing expiry or signed outcome. Retry the sync even
        // when a previous cancellation has already become visible.
        self.save(&ledger)
    }

    fn certify(&self, value: Value) -> Result<Signed, String> {
        let proof = (self.signer)(&value)?;
        if verify(&self.owner.1, &proof)? != value {
            return Err("Wrong Alfred home confirmation".into());
        }
        Ok(proof)
    }

    /// Publish the intent before any bytes are offered to a transport. Even
    /// if a previous rename is visible, its directory sync may have failed.
    pub(super) fn prepare(
        &self,
        home: &mut Replica<'_>,
        scope: Scope,
        ticket: Ticket,
        now: u64,
    ) -> Result<(Status, Action), String> {
        let _guard = authority_guard(self.host.store().folder());
        let (mut ledger, _) = self.refresh(home, now)?;
        let i = ledger.index(ticket)?;
        if scope != ticket.scope {
            return Err("Changed Alfred work link".into());
        }
        self.check_chat(home, &ledger.entries[i])?;
        if matches!(ledger.entries[i].state, State::Queued) {
            ledger.entries[i].state = State::Sent;
        }
        self.save(&ledger)?;
        let e = ledger.entries.swap_remove(i);
        let action = match e.state {
            State::Retired => return Err("Retired Alfred status request".into()),
            State::Sent => Action::Accept,
            State::Accepted => Action::Dispatch,
            State::Stopping | State::Expiring => Action::Stop,
            State::Resuming { boot } => {
                Action::Resume(boot, self.certify(sync_document(ticket, boot))?)
            }
            State::Finished { report, .. } => {
                Action::Ack(self.certify(receipt_document(ticket, &report.result))?)
            }
            State::Queued => return Err("Unpublished Alfred intent".into()),
        };
        Ok((e.status, action))
    }

    /// A poll can block between any two bytes, or before FIN. Check the
    /// durable decision again under the same lock used for cancellation.
    pub(super) fn with_current<T>(
        &self,
        home: &mut Replica<'_>,
        status: &Status,
        action: &Action,
        check: impl FnOnce(&mut Replica<'_>) -> Result<u64, String>,
        send: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = authority_guard(self.host.store().folder());
        let mut ledger = self.load(false)?;
        let i = ledger.index(status.job.ticket()?)?;
        if !ledger.entries[i].matches(status, action)? || home.read_home()? != self.owner {
            return Err("Changed Alfred job before dispatch".into());
        }
        self.check_chat(home, &ledger.entries[i])?;
        // Ownership locks and checking the entire ledger can take time.
        // Sample membership and the job clock after all blocking work.
        let at = check(home)?;
        if matches!(
            action,
            Action::Accept | Action::Resume(..) | Action::Dispatch
        ) && !at
            .checked_sub(status.job.asked)
            .is_some_and(|age| age < DAY)
        {
            if at >= status.job.asked {
                ledger.entries[i].state = State::Expiring;
                self.save(&ledger)?;
            }
            return Err("Expired or future Alfred job".into());
        }
        send()
    }

    /// Re-open after the asynchronous exchange. A delayed acceptance or
    /// restart challenge cannot undo a newer cancellation or expiry. A
    /// signed terminal result still describes what actually happened.
    pub(super) fn apply(
        &self,
        home: &mut Replica<'_>,
        status: &Status,
        action: &Action,
        reply: Reply,
        now: u64,
    ) -> Result<Option<Outcome>, String> {
        let _guard = authority_guard(self.host.store().folder());
        let (mut ledger, _) = self.refresh(home, now)?;
        let ticket = status.job.ticket()?;
        let i = ledger.index(ticket)?;
        let e = &mut ledger.entries[i];
        if e.status.thread != status.thread {
            return Err("Changed Alfred status target".into());
        }
        self.check_chat(home, e)?;
        let current = e.matches(status, action)?;
        match reply {
            Reply::Pending(Some(report)) if !matches!(action, Action::Ack(_)) => {
                report.verify(status)?;
                if let State::Finished { report: saved, .. } = &e.state {
                    if saved.result != report.result {
                        return Err("Conflicting Alfred status results".into());
                    }
                } else {
                    e.state = State::Finished {
                        report,
                        acknowledged: false,
                        expired: matches!(e.state, State::Expiring),
                    };
                }
            }
            _ if !current => return Ok(None),
            Reply::Saved if matches!(action, Action::Ack(_)) => {
                let State::Finished {
                    report,
                    acknowledged,
                    expired,
                } = &mut e.state
                else {
                    return Err("Expected a saved Alfred report".into());
                };
                let result = report.result.clone();
                let ask_again = *expired && result == Outcome::Stopped;
                *acknowledged = true;
                self.save(&ledger)?;
                if ask_again {
                    return Err("Ask again before starting this Alfred job".into());
                }
                return Ok(Some(result));
            }
            Reply::Saved if matches!(action, Action::Accept | Action::Resume(..)) => {
                e.state = State::Accepted;
            }
            Reply::Held(boot)
                if matches!(
                    action,
                    Action::Accept | Action::Dispatch | Action::Resume(..)
                ) =>
            {
                e.state = State::Resuming { boot };
            }
            Reply::Pending(None) => return Ok(None),
            _ => return Err("Unexpected Alfred status response".into()),
        }
        self.save(&ledger)?;
        Ok(None)
    }

    // Original two-replica harness, exercising the same transitions as the
    // transport. A held job needs a second, fresh, signed round trip.
    #[cfg(test)]
    pub(super) fn advance(
        &self,
        ticket: Ticket,
        worker: &mut Worker<'_>,
        session: &mut Session<'_, '_>,
        now: u64,
    ) -> Result<Option<Outcome>, String> {
        let folder = |host: &Host| {
            host.store()
                .folder()
                .canonicalize()
                .map_err(|e| e.to_string())
        };
        if folder(self.host)? == folder(worker.host)? {
            return Err("Expected separate Alfred job endpoints".into());
        }
        for _ in 0..2 {
            let scope = session.current(now)?;
            let (status, action) = self.prepare(session.home, scope, ticket, now)?;
            self.with_current(session.home, &status, &action, |_| Ok(now), || Ok(()))?;
            let reply = worker.execute(session, &status, &action, now)?;
            let held = matches!(reply, Reply::Held(_));
            let result = self.apply(session.home, &status, &action, reply, now)?;
            if !held {
                return Ok(result);
            }
        }
        Ok(None)
    }
}

impl Entry {
    fn stopping(&self) -> bool {
        matches!(self.state, State::Stopping | State::Expiring)
    }

    fn settling(&self) -> bool {
        // A restored ledger may predate a dispatch the target already saw.
        // Only a Stop or receipt can drain outside the original conversation.
        self.stopping() || matches!(self.state, State::Finished { .. })
    }

    fn matches(&self, status: &Status, action: &Action) -> Result<bool, String> {
        if self.status.thread != status.thread || self.ticket != status.job.ticket()? {
            return Ok(false);
        }
        Ok(match (&self.state, action) {
            (State::Sent, Action::Accept)
            | (State::Accepted, Action::Dispatch)
            | (State::Stopping | State::Expiring, Action::Stop) => true,
            (State::Resuming { boot }, Action::Resume(id, _)) => boot == id,
            (State::Finished { report, .. }, Action::Ack(proof)) => {
                verify(&self.ticket.scope.home, proof)?
                    == receipt_document(self.ticket, &report.result)
            }
            _ => false,
        })
    }
}
