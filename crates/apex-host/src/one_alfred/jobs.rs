//! Staged One Alfred routing, home queue and target receipts. Only the native
//! adapter can admit signed thread actions. No production listener.
use apex_provenance::alfred_membership::roster::work::Scope;
use apex_provenance::{verify, Signed, DOMAIN};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub(super) mod status;

type Id = [u8; 16];
type Key = [u8; 32];
const DAY: u64 = 86_400_000;
// Reserve room for the worst-case JSON escaping of all accepted results.
const MAX_JOBS: usize = 256;
const MAX_REPORT: usize = 4096;
const MAX_BYTES: usize = 8 * 1024 * 1024;

fn random_id() -> Result<Id, String> {
    let mut id = [0; 16];
    SystemRandom::new()
        .fill(&mut id)
        .map_err(|_| "Cannot create Alfred job ID")?;
    Ok(id)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Resource {
    Thread(Id),
    Project(Id),
    File(Id),
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Platform {
    Mac,
    Windows,
    Linux,
}

/// Only current members are candidates. An index hit is a routing hint and
/// conveys no permission to use the named resource.
#[derive(Clone)]
pub(super) struct Machine {
    pub id: Key,
    pub awake: bool,
    pub platform: Platform,
    pub resources: BTreeMap<Resource, u64>,
    pub capabilities: BTreeSet<Id>,
    pub accounts: BTreeSet<Id>,
}

#[derive(Default)]
pub(super) struct Needs {
    pub resource: Option<Resource>,
    pub platform: Option<Platform>,
    pub capability: Option<Id>,
    pub account: Option<Id>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
    Ask,
    Wait(Key),
    Send(Key),
}

pub(super) fn route(machines: &[Machine], home: Key, needs: &Needs, asked: u64, now: u64) -> Route {
    if !now.checked_sub(asked).is_some_and(|age| age < DAY) {
        return Route::Ask;
    }
    let anywhere = needs.resource.is_none()
        && needs.platform.is_none()
        && needs.capability.is_none()
        && needs.account.is_none();
    let candidates: Vec<_> = machines
        .iter()
        .filter(|m| {
            (!anywhere || m.id == home)
                && needs.resource.is_none_or(|r| m.resources.contains_key(&r))
                && needs.platform.is_none_or(|p| m.platform == p)
                && needs.capability.is_none_or(|k| m.capabilities.contains(&k))
                && needs.account.is_none_or(|k| m.accounts.contains(&k))
        })
        .collect();
    let chosen = match (candidates.as_slice(), needs.resource) {
        ([only], _) => *only,
        (_, Some(project @ Resource::Project(_))) => {
            let Some(latest) = candidates.iter().map(|m| m.resources[&project]).max() else {
                return Route::Ask;
            };
            let mut recent = candidates
                .into_iter()
                .filter(|m| m.resources[&project] == latest);
            let Some(first) = recent.next() else {
                return Route::Ask;
            };
            if recent.next().is_some() {
                return Route::Ask;
            }
            first
        }
        _ => return Route::Ask,
    };
    if chosen.awake {
        Route::Send(chosen.id)
    } else {
        Route::Wait(chosen.id)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    id: Id,
    pub scope: Scope,
    pub asked: u64,
    /// Fingerprint of the exact action including all parameters.
    pub operation: Key,
    /// Single-use ID. It never substitutes for the target's own authorization.
    pub authorization: Id,
    // Only a separate signed status action may set this. Older local
    // trial tickets serialize exactly as they did before signed requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    intent: Option<Key>,
}

impl Job {
    pub fn new(
        scope: Scope,
        asked: u64,
        operation: Key,
        authorization: Id,
    ) -> Result<Self, String> {
        Ok(Self {
            id: random_id()?,
            scope,
            asked,
            operation,
            authorization,
            intent: None,
        })
    }

    pub fn ticket(&self) -> Result<Ticket, String> {
        let body =
            serde_json::to_vec(&(DOMAIN, "alfred.job.v1", self)).map_err(|e| e.to_string())?;
        Ok(Ticket {
            scope: self.scope,
            id: self.id,
            content: Sha256::digest(body).into(),
        })
    }
}

/// Consult the target's live, verified state on every call while holding its
/// admission lock. A link alone cannot satisfy either check. Authorization
/// covers the exact signed request, current folders, limits and ask rules.
pub(super) trait LocalPolicy {
    fn current(&self, scope: Scope, now: u64) -> Result<(), String>;
    fn authorize(&self, job: &Job, now: u64) -> Result<(), String>;
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    scope: Scope,
    id: Id,
    content: Key,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Done(String),
    Failed(String),
    Stopped,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Phase {
    Accepted,
    Held,
    Attempted,
    Stopping,
    Finished(Outcome),
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    ticket: Ticket,
    phase: Phase,
    used: Option<Id>,
    acknowledged: bool,
}

impl Row {
    fn consistent(&self) -> bool {
        match &self.phase {
            Phase::Accepted | Phase::Held => !self.acknowledged && self.used.is_none(),
            Phase::Attempted | Phase::Stopping => !self.acknowledged && self.used.is_some(),
            // A stop may precede the job or follow an actual attempt.
            Phase::Finished(Outcome::Stopped) => true,
            Phase::Finished(Outcome::Unknown) => self.used.is_some(),
            Phase::Finished(Outcome::Done(text) | Outcome::Failed(text)) => {
                self.used.is_some() && text.len() <= MAX_REPORT
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    version: u8,
    scope: Scope,
    // Off erases work, but the same service must never reopen a retired join.
    #[serde(default)]
    retired: BTreeSet<Id>,
    #[serde(default)]
    boot: Id,
    off: bool,
    rows: Vec<Row>,
}

/// One serialized owner per target. A failed save may already have reached
/// disk, so it permanently disables this instance, including result delivery.
struct Target<F> {
    book: Book,
    save: F,
    uncertain: bool,
    #[cfg(any(test, feature = "test-support"))]
    status_reads: usize,
}

impl<F: FnMut(&[u8]) -> Result<(), String>> Target<F> {
    /// None means a genuinely new agreement, never a failed read.
    pub fn open(scope: Scope, saved: Option<&[u8]>, save: F) -> Result<Self, String> {
        Self::load(scope, saved, save, false)
    }

    /// Only Worker may request rotation, after checking both live links and
    /// the new, committed handoff. Never replace a ledger containing work.
    fn load(scope: Scope, saved: Option<&[u8]>, save: F, first: bool) -> Result<Self, String> {
        let mut book = match saved {
            Some(bytes) if bytes.len() <= MAX_BYTES => {
                serde_json::from_slice(bytes).map_err(|_| "Unreadable Alfred job receipts")?
            }
            Some(_) => return Err("Alfred job receipts exceed capacity".into()),
            None => Book {
                version: 1,
                scope,
                retired: BTreeSet::new(),
                boot: [0; 16],
                off: false,
                rows: vec![],
            },
        };
        if book.version != 1
            || book.retired.len() >= MAX_JOBS
            || book.retired.contains(&book.scope.agreement)
            || book.retired.contains(&scope.agreement)
            || book.rows.len() > MAX_JOBS
            || (book.off && !book.rows.is_empty())
        {
            return Err("Invalid Alfred job scope".into());
        }
        if book.scope != scope {
            if !first
                || !book.off
                || book.scope.alfred != scope.alfred
                || book.scope.home != scope.home
                || book.scope.machine != scope.machine
                || book.retired.len() + 1 >= MAX_JOBS
            {
                return Err("Changed Alfred job agreement".into());
            }
            book.retired.insert(book.scope.agreement);
            book.scope = scope;
            book.off = false;
        }
        let mut ids = BTreeSet::new();
        let mut consumed = BTreeSet::new();
        let mut changed = false;
        for row in &mut book.rows {
            if row.ticket.scope != scope
                || !ids.insert(row.ticket.id)
                || row.used.is_some_and(|id| !consumed.insert(id))
                || !row.consistent()
            {
                return Err("Invalid Alfred job receipt".into());
            }
            row.phase = match row.phase {
                Phase::Accepted => Phase::Held,
                Phase::Attempted | Phase::Stopping => Phase::Finished(Outcome::Unknown),
                _ => continue,
            };
            changed = true;
        }
        book.boot = random_id()?;
        let mut target = Self {
            book,
            save,
            uncertain: false,
            #[cfg(any(test, feature = "test-support"))]
            status_reads: 0,
        };
        if changed {
            target.persist()?;
        }
        Ok(target)
    }

    fn persist(&mut self) -> Result<(), String> {
        self.uncertain = true;
        let bytes = serde_json::to_vec(&self.book).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Alfred job receipts exceed capacity".into());
        }
        (self.save)(&bytes)?;
        self.uncertain = false;
        Ok(())
    }

    fn find(&self, ticket: Ticket) -> Result<Option<usize>, String> {
        if self.uncertain || self.book.off || ticket.scope != self.book.scope {
            return Err("Unavailable Alfred job target".into());
        }
        let found = self.book.rows.iter().position(|r| r.ticket.id == ticket.id);
        if found.is_some_and(|i| self.book.rows[i].ticket != ticket) {
            return Err("Changed Alfred job content".into());
        }
        Ok(found)
    }

    fn index(&self, ticket: Ticket) -> Result<usize, String> {
        self.find(ticket)?.ok_or("Unknown Alfred job".into())
    }

    fn insert(&mut self, ticket: Ticket, phase: Phase) -> Result<(), String> {
        if self.book.rows.len() >= MAX_JOBS {
            return Err("Alfred job capacity reached".into());
        }
        self.book.rows.push(Row {
            ticket,
            phase,
            used: None,
            acknowledged: false,
        });
        self.persist()
    }

    pub fn accept(
        &mut self,
        job: &Job,
        policy: &impl LocalPolicy,
        now: u64,
    ) -> Result<Phase, String> {
        let ticket = job.ticket()?;
        let existing = self.find(ticket)?;
        policy.current(job.scope, now)?;
        if let Some(i) = existing {
            return Ok(self.book.rows[i].phase.clone());
        }
        self.check(job, policy, now)?;
        self.insert(ticket, Phase::Accepted)?;
        Ok(Phase::Accepted)
    }

    fn check(&self, job: &Job, policy: &impl LocalPolicy, now: u64) -> Result<(), String> {
        if !now.checked_sub(job.asked).is_some_and(|age| age < DAY) {
            return Err("Ask again before starting this Alfred job".into());
        }
        if self
            .book
            .rows
            .iter()
            .any(|row| row.used == Some(job.authorization))
        {
            return Err("Alfred authorization already used".into());
        }
        policy.authorize(job, now)
    }

    /// Only the authenticated home may confirm it still wants this exact job
    /// after recovery. An old sync or duplicate proposal cannot release a hold.
    pub fn sync_request(&self, ticket: Ticket) -> Result<Value, String> {
        if self.book.rows[self.index(ticket)?].phase != Phase::Held {
            return Err("Alfred job is not held".into());
        }
        Ok(sync_document(ticket, self.book.boot))
    }

    pub fn resume(&mut self, ticket: Ticket, proof: &Signed) -> Result<(), String> {
        let request = self.sync_request(ticket)?;
        if verify(&self.book.scope.home, proof)? != request {
            return Err("Expected fresh Alfred job confirmation".into());
        }
        let i = self.index(ticket)?;
        self.book.rows[i].phase = Phase::Accepted;
        self.persist()
    }

    /// A successful return records an attempt exactly once. The caller must
    /// keep the target lock through the handoff. No action executes here.
    pub fn start(&mut self, job: &Job, policy: &impl LocalPolicy, now: u64) -> Result<(), String> {
        let i = self.index(job.ticket()?)?;
        if self.book.rows[i].phase != Phase::Accepted {
            return Err("Alfred job is not ready to start".into());
        }
        policy.current(job.scope, now)?;
        self.check(job, policy, now)?;
        self.book.rows[i].used = Some(job.authorization);
        self.book.rows[i].phase = Phase::Attempted;
        self.persist()
    }

    /// A verified stop is durable even when the original job is still in
    /// transit. Never claim that an in-progress action has already stopped.
    pub fn stop(&mut self, ticket: Ticket) -> Result<(), String> {
        let Some(i) = self.find(ticket)? else {
            return self.insert(ticket, Phase::Finished(Outcome::Stopped));
        };
        self.book.rows[i].phase = match self.book.rows[i].phase {
            Phase::Held | Phase::Accepted => Phase::Finished(Outcome::Stopped),
            Phase::Attempted => Phase::Stopping,
            Phase::Stopping | Phase::Finished(_) => return Ok(()),
        };
        self.persist()
    }

    pub fn finish(&mut self, ticket: Ticket, outcome: Outcome) -> Result<(), String> {
        let i = self.index(ticket)?;
        if matches!(&outcome, Outcome::Done(text) | Outcome::Failed(text) if text.len() > MAX_REPORT)
        {
            return Err("Alfred result exceeds capacity".into());
        }
        match &self.book.rows[i].phase {
            Phase::Attempted | Phase::Stopping => {}
            Phase::Finished(saved) if *saved == outcome => return Ok(()),
            _ => return Err("Unexpected Alfred result".into()),
        }
        self.book.rows[i].phase = Phase::Finished(outcome);
        self.persist()
    }

    /// Discover work from this target after a reboot, even if the home has
    /// lost its own copy of the queue. Recheck delivery for each result.
    pub fn outstanding(&self, policy: &impl LocalPolicy, now: u64) -> Result<Vec<Ticket>, String> {
        if self.uncertain || self.book.off {
            return Err("Unavailable Alfred job target".into());
        }
        policy.current(self.book.scope, now)?;
        Ok(self
            .book
            .rows
            .iter()
            .filter(|r| matches!(r.phase, Phase::Held | Phase::Finished(_)) && !r.acknowledged)
            .map(|r| r.ticket)
            .collect())
    }

    /// Retry the same result until its own durable receipt arrives. No other
    /// job, machine revision or activity on the link acknowledges it.
    pub fn pending(
        &self,
        ticket: Ticket,
        policy: &impl LocalPolicy,
        now: u64,
    ) -> Result<Option<Outcome>, String> {
        let row = &self.book.rows[self.index(ticket)?];
        policy.current(ticket.scope, now)?;
        Ok(match &row.phase {
            Phase::Finished(result) if !row.acknowledged => Some(result.clone()),
            _ => None,
        })
    }

    pub fn acknowledge(&mut self, ticket: Ticket, receipt: &Signed) -> Result<(), String> {
        let i = self.index(ticket)?;
        let row = &self.book.rows[i];
        let Phase::Finished(result) = &row.phase else {
            return Err("No Alfred result".into());
        };
        if verify(&self.book.scope.home, receipt)? != receipt_document(ticket, result) {
            return Err("Wrong Alfred result receipt".into());
        }
        if row.acknowledged {
            return Ok(());
        }
        self.book.rows[i].acknowledged = true;
        self.persist()
    }

    pub fn off(&mut self) -> Result<(), String> {
        if self.uncertain {
            return Err("Reopen Alfred job storage".into());
        }
        self.book.off = true;
        self.book.rows.clear();
        self.persist()
    }
}

fn sync_document(ticket: Ticket, boot: Id) -> Value {
    json!({"domain":DOMAIN,"kind":"alfred.still-wanted.v1","boot":boot,"job":ticket})
}

pub(super) fn receipt_document(ticket: Ticket, result: &Outcome) -> Value {
    json!({"domain":DOMAIN,"kind":"alfred.job-received.v1","job":ticket,"result":result})
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_provenance::{new_key, sign};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::{cell::RefCell, rc::Rc};

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn routing_honors_location_and_requirements_without_an_order_tiebreaker() {
        let project = Resource::Project([2; 16]);
        let file = Resource::File([3; 16]);
        let thread = Resource::Thread([4; 16]);
        let account = [5; 16];
        let capability = [6; 16];
        let home = [1; 32];
        let mac = [2; 32];
        let pc = [3; 32];
        let mut machines = [
            Machine {
                id: home,
                awake: true,
                platform: Platform::Linux,
                resources: BTreeMap::new(),
                capabilities: BTreeSet::new(),
                accounts: BTreeSet::new(),
            },
            Machine {
                id: mac,
                awake: true,
                platform: Platform::Mac,
                resources: BTreeMap::from([(project, 1), (file, 1)]),
                capabilities: BTreeSet::new(),
                accounts: BTreeSet::from([account]),
            },
            Machine {
                id: pc,
                awake: true,
                platform: Platform::Windows,
                resources: BTreeMap::from([(project, 2), (thread, 1)]),
                capabilities: BTreeSet::from([capability]),
                accounts: BTreeSet::new(),
            },
        ];
        let need = |resource| Needs {
            resource: Some(resource),
            ..Needs::default()
        };
        for _ in 0..2 {
            let choose = |req| route(&machines, home, &req, NOW, NOW);
            assert_eq!(choose(Needs::default()), Route::Send(home));
            assert_eq!(choose(need(project)), Route::Send(pc));
            assert_eq!(choose(need(thread)), Route::Send(pc));
            assert_eq!(choose(need(file)), Route::Send(mac));
            assert_eq!(
                choose(Needs {
                    capability: Some(capability),
                    ..Needs::default()
                }),
                Route::Send(pc)
            );
            assert_eq!(
                choose(Needs {
                    account: Some(account),
                    ..need(project)
                }),
                Route::Send(mac)
            );
            assert_eq!(
                choose(Needs {
                    platform: Some(Platform::Windows),
                    ..need(file)
                }),
                Route::Ask
            );
            machines.reverse();
        }
        machines[2].awake = false;
        assert_eq!(
            route(&machines, home, &need(thread), NOW, NOW),
            Route::Wait(pc)
        );
        assert_eq!(
            route(&machines, home, &need(thread), NOW, NOW + DAY),
            Route::Ask
        );
        machines[1].resources.insert(project, 2);
        assert_eq!(route(&machines, home, &need(project), NOW, NOW), Route::Ask);
    }

    #[derive(Default)]
    struct Policy {
        removed: bool,
        folder_closed: bool,
        limit_reached: bool,
    }

    impl LocalPolicy for Policy {
        fn current(&self, _: Scope, _: u64) -> Result<(), String> {
            if self.removed {
                Err("Removed".into())
            } else {
                Ok(())
            }
        }
        fn authorize(&self, job: &Job, now: u64) -> Result<(), String> {
            if self.folder_closed || self.limit_reached || now >= job.asked + 600_000 {
                return Err("No longer authorized".into());
            }
            Ok(())
        }
    }

    fn setup() -> (Job, Ed25519KeyPair, Policy) {
        let home = new_key().unwrap();
        let scope = Scope {
            alfred: [1; 16],
            home: home.public_key().as_ref().try_into().unwrap(),
            machine: [2; 32],
            agreement: [3; 16],
        };
        (
            Job::new(scope, NOW, [4; 32], [5; 16]).unwrap(),
            home,
            Policy::default(),
        )
    }

    #[derive(Default)]
    struct Disk(Rc<RefCell<Option<Vec<u8>>>>);

    impl Disk {
        fn open(&self, scope: Scope) -> Target<impl FnMut(&[u8]) -> Result<(), String>> {
            let bytes = self.0.borrow().clone();
            let output = self.0.clone();
            Target::open(scope, bytes.as_deref(), move |next| {
                output.replace(Some(next.to_vec()));
                Ok(())
            })
            .unwrap()
        }
    }

    #[test]
    fn stop_before_arrival_survives_restart_and_cannot_be_replaced() {
        let (job, _, policy) = setup();
        let disk = Disk::default();
        let ticket = job.ticket().unwrap();
        disk.open(job.scope).stop(ticket).unwrap();
        let mut target = disk.open(job.scope);
        target.stop(ticket).unwrap();
        assert_eq!(
            target.accept(&job, &policy, NOW).unwrap(),
            Phase::Finished(Outcome::Stopped)
        );
        assert!(target.start(&job, &policy, NOW).is_err());
        let changed = Job {
            operation: [7; 32],
            ..job
        };
        assert!(target.accept(&changed, &policy, NOW).is_err());
        assert!(target
            .accept(
                &Job {
                    scope: Scope {
                        machine: [9; 32],
                        ..job.scope
                    },
                    ..job
                },
                &policy,
                NOW
            )
            .is_err());
    }

    #[test]
    fn rechecks_membership_folder_budget_and_approval_before_consuming_once() {
        let (job, _, policy) = setup();
        let mut target = Disk::default().open(job.scope);
        let blocked = [
            Policy {
                removed: true,
                ..Policy::default()
            },
            Policy {
                folder_closed: true,
                ..Policy::default()
            },
            Policy {
                limit_reached: true,
                ..Policy::default()
            },
        ];
        for p in &blocked {
            assert!(target.accept(&job, p, NOW).is_err());
        }
        assert!(target.accept(&job, &policy, NOW + DAY).is_err());
        for _ in 0..5 {
            assert_eq!(target.accept(&job, &policy, NOW).unwrap(), Phase::Accepted);
        }
        let replay = Job::new(job.scope, NOW, job.operation, job.authorization).unwrap();
        target.accept(&replay, &policy, NOW).unwrap();
        for p in &blocked {
            assert!(target.start(&job, p, NOW).is_err());
        }
        assert!(target.start(&job, &policy, NOW + 600_000).is_err());
        target.start(&job, &policy, NOW).unwrap();
        assert!(target.start(&job, &policy, NOW).is_err());
        assert!(target.start(&replay, &policy, NOW).is_err());
    }

    #[test]
    fn accepted_needs_fresh_sync_attempted_becomes_unknown_and_never_restarts() {
        let (job, home, policy) = setup();
        let ticket = job.ticket().unwrap();
        let disk = Disk::default();
        disk.open(job.scope).accept(&job, &policy, NOW).unwrap();
        let stale = disk.open(job.scope).sync_request(ticket).unwrap();
        let mut target = disk.open(job.scope);
        assert!(target.outstanding(&policy, NOW).unwrap() == [ticket]);
        assert_eq!(target.accept(&job, &policy, NOW).unwrap(), Phase::Held);
        assert!(target.start(&job, &policy, NOW).is_err());
        assert!(target
            .resume(ticket, &sign(&home, &stale).unwrap())
            .is_err());
        let current = target.sync_request(ticket).unwrap();
        assert!(target
            .resume(ticket, &sign(&new_key().unwrap(), &current).unwrap())
            .is_err());
        target
            .resume(ticket, &sign(&home, &current).unwrap())
            .unwrap();
        target.start(&job, &policy, NOW).unwrap();
        drop(target);
        let mut target = disk.open(job.scope);
        assert_eq!(
            target.pending(ticket, &policy, NOW).unwrap(),
            Some(Outcome::Unknown)
        );
        assert!(target.start(&job, &policy, NOW).is_err());
        assert!(target.finish(ticket, Outcome::Done("late".into())).is_err());
    }

    #[test]
    fn results_wait_for_their_own_receipt_and_off_ends_all_delivery() {
        let (job, home, policy) = setup();
        let disk = Disk::default();
        let mut target = disk.open(job.scope);
        let other = Job::new(job.scope, NOW, [6; 32], [7; 16]).unwrap();
        let result = Outcome::Done("synthetic".into());
        for proposal in [&job, &other] {
            target.accept(proposal, &policy, NOW).unwrap();
            target.start(proposal, &policy, NOW).unwrap();
            target
                .finish(proposal.ticket().unwrap(), result.clone())
                .unwrap();
        }
        let ticket = job.ticket().unwrap();
        let second = other.ticket().unwrap();
        assert_eq!(
            target.pending(ticket, &policy, NOW).unwrap(),
            Some(result.clone())
        );
        drop(target);
        let mut target = disk.open(job.scope);
        assert_eq!(
            target.pending(ticket, &policy, NOW).unwrap(),
            Some(result.clone())
        );
        let receipt = sign(&home, &receipt_document(ticket, &result)).unwrap();
        assert!(target.acknowledge(second, &receipt).is_err());
        target.acknowledge(ticket, &receipt).unwrap();
        drop(target);
        let mut target = disk.open(job.scope);
        assert!(target.outstanding(&policy, NOW).unwrap() == [second]);
        assert_eq!(target.pending(ticket, &policy, NOW).unwrap(), None);
        assert_eq!(target.pending(second, &policy, NOW).unwrap(), Some(result));
        let running = Job::new(job.scope, NOW, [8; 32], [9; 16]).unwrap();
        target.accept(&running, &policy, NOW).unwrap();
        target.start(&running, &policy, NOW).unwrap();
        target.off().unwrap();
        assert!(target
            .finish(running.ticket().unwrap(), Outcome::Stopped)
            .is_err());
        assert!(disk.open(job.scope).pending(second, &policy, NOW).is_err());
    }

    #[test]
    fn damaged_receipt_cannot_lose_the_consumed_authorization_on_reopen() {
        let (job, _, policy) = setup();
        let disk = Disk::default();
        let mut target = disk.open(job.scope);
        target.accept(&job, &policy, NOW).unwrap();
        target.start(&job, &policy, NOW).unwrap();
        drop(target);
        let mut data: Value = serde_json::from_slice(disk.0.borrow().as_deref().unwrap()).unwrap();
        data["rows"][0]["used"] = Value::Null;
        let bytes = serde_json::to_vec(&data).unwrap();
        assert!(Target::open(job.scope, Some(&bytes), |_| panic!()).is_err());
    }

    #[test]
    fn ambiguous_save_suppresses_start_and_all_further_delivery() {
        let (job, _, policy) = setup();
        let mut saves = 0;
        let mut bytes = vec![];
        let mut target = Target::open(job.scope, None, |change| {
            bytes = change.to_vec();
            saves += 1;
            if saves == 2 {
                return Err("Lost save acknowledgement".into());
            }
            Ok(())
        })
        .unwrap();
        target.accept(&job, &policy, NOW).unwrap();
        assert!(target.start(&job, &policy, NOW).is_err());
        assert!(target.pending(job.ticket().unwrap(), &policy, NOW).is_err());
        drop(target);
        let target = Target::open(job.scope, Some(&bytes), |_| Ok(())).unwrap();
        assert_eq!(
            target.pending(job.ticket().unwrap(), &policy, NOW).unwrap(),
            Some(Outcome::Unknown)
        );
    }
}
