//! The home owns routing. A retry uses its protected copy of the exact job,
//! even if today's inventory would pick a different computer. No background
//! task runs this trial. A live, authenticated pair advances one step at a time.
use super::*;
use crate::personal::authority_guard;

pub(super) const QUEUE: &str = "alfred-home-jobs-v1.json";
const MAX_THREAD: usize = 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum State {
    Queued,
    Sent,
    Accepted,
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

pub(super) struct Home<'a> {
    host: &'a Host,
    owner: (Id, Key),
    signer: &'a Ed25519KeyPair,
    #[cfg(test)]
    pub(super) fail_after_publish: std::cell::Cell<bool>,
}

impl<'a> Home<'a> {
    pub(super) fn open(
        host: &'a Host,
        home: &Replica<'_>,
        signer: &'a Ed25519KeyPair,
        first: bool,
    ) -> Result<Self, String> {
        let owner = home.read_home()?;
        if signing_identity(signer) != owner.1 {
            return Err("Wrong Alfred queue signer".into());
        }
        let queue = Self {
            host,
            owner,
            signer,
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
                report.verify(e.ticket)?;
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
                    State::Queued | State::Sent | State::Accepted => State::Expiring,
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

    pub(super) fn enqueue(
        &self,
        home: &mut Replica<'_>,
        request: Id,
        offers: &[Offer],
        thread: &str,
        asked: u64,
        now: u64,
    ) -> Result<Option<Ticket>, String> {
        let _guard = authority_guard(self.host.store().folder());
        let (mut ledger, members) = self.refresh(home, now)?;
        if let Some(e) = ledger.entries.iter().find(|e| e.request == request) {
            let job = &e.status.job;
            if job.asked != asked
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
    pub(super) fn pending(&self, home: &mut Replica<'_>, now: u64) -> Result<Vec<Ticket>, String> {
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
                        State::Finished {
                            acknowledged: true,
                            ..
                        }
                    )
            })
            .map(|e| e.ticket)
            .collect())
    }

    /// A stop can be recorded offline. Even a queued copy needs the target's
    /// signed answer before the home can say whether the job stopped.
    pub(super) fn cancel(&self, ticket: Ticket) -> Result<(), String> {
        let _guard = authority_guard(self.host.store().folder());
        let mut ledger = self.load(false)?;
        let i = ledger.index(ticket)?;
        let e = &mut ledger.entries[i];
        if matches!(e.state, State::Queued | State::Sent | State::Accepted) {
            e.state = State::Stopping;
        }
        // Preserve an existing expiry or signed outcome. Retry the sync even
        // when a previous cancellation has already become visible.
        self.save(&ledger)
    }

    /// Hold the home lock through the in-process handoff so cancellation
    /// cannot race a stale send. The target owns a different folder and lock.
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
        let _guard = authority_guard(self.host.store().folder());
        let (mut ledger, _) = self.refresh(session.home, now)?;
        let i = ledger.index(ticket)?;
        if session.current(now)? != ticket.scope {
            return Err("Changed Alfred work link".into());
        }
        // An earlier rename may be readable even though syncing its directory
        // failed. Confirm the send intent or result is durable before handing
        // a request or a signed receipt to the worker.
        if matches!(
            ledger.entries[i].state,
            State::Sent
                | State::Finished {
                    acknowledged: false,
                    ..
                }
        ) {
            self.save(&ledger)?;
        }
        let e = &mut ledger.entries[i];
        match &mut e.state {
            State::Finished {
                report,
                acknowledged,
                expired,
            } => {
                let result = report.result.clone();
                let ask_again = *expired && result == Outcome::Stopped;
                if !*acknowledged {
                    let proof = sign(self.signer, &receipt_document(ticket, &result))?;
                    worker.status(session, &e.status, Step::Acknowledge(&proof), now)?;
                    *acknowledged = true;
                    self.save(&ledger)?;
                }
                if ask_again {
                    return Err("Ask again before starting this Alfred job".into());
                }
                return Ok(Some(result));
            }
            State::Queued => {
                e.state = State::Sent;
                self.save(&ledger)?;
            }
            _ => {}
        }

        let e = &mut ledger.entries[i];
        let reply = if matches!(e.state, State::Stopping | State::Expiring) {
            worker.status(session, &e.status, Step::Stop, now)?
        } else {
            match worker.status(session, &e.status, Step::Accept, now)? {
                Reply::Held(boot) => {
                    // Construct the only document we may sign locally. Never
                    // forward arbitrary bytes from a computer to the home key.
                    let proof = sign(self.signer, &sync_document(ticket, boot))?;
                    worker.status(session, &e.status, Step::Resume(&proof), now)?
                }
                Reply::Saved if matches!(e.state, State::Accepted) => {
                    worker.status(session, &e.status, Step::Dispatch, now)?;
                    worker.status(session, &e.status, Step::Poll, now)?
                }
                reply => reply,
            }
        };
        e.state = match reply {
            Reply::Saved => State::Accepted,
            Reply::Pending(Some(report)) => {
                report.verify(ticket)?;
                State::Finished {
                    report,
                    acknowledged: false,
                    expired: matches!(e.state, State::Expiring),
                }
            }
            Reply::Pending(None) => return Ok(None),
            Reply::Held(_) => return Err("Unexpected Alfred job hold".into()),
        };
        self.save(&ledger)?;
        Ok(None)
    }
}
