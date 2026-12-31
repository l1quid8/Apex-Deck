//! Staged signed thread work. The two native endpoints retain their own live
//! connection evidence and journal locks. Only the selected target gets the signed task.
use super::*;
use crate::{
    alfred::projects,
    authority_file,
    one_alfred::handoff::{
        joined_route,
        status_request::{self, Intent, Verified},
        Route as Joined,
    },
    personal::{ActionMode, OperationSpec, PersonalAssistant, ToolClass},
    personal_worker::{gateway, rooms},
    Host,
};
use apex_provenance::alfred_membership::roster::{Head, Link};
use apex_provenance::{
    alfred_membership::roster::{signing_identity, Replica},
    sign,
};
use ring::signature::Ed25519KeyPair;

mod discovery;
mod launch;
pub(crate) use launch::TurnOwner;
pub mod protocol;
mod queue;

const RECEIPTS: &str = "alfred-jobs-v1.json";
type Writer = Box<dyn FnMut(&[u8]) -> Result<(), String> + Send>;

trait Current {
    fn sample(&self, at: u64) -> u64;
    fn current(&mut self, now: u64) -> Result<Scope, String>;
}

#[cfg(test)]
struct Session<'a, 'j> {
    home: &'a mut Replica<'j>,
    computer: &'a mut Replica<'j>,
    home_link: &'a Link,
    computer_link: &'a Link,
    home_peer: Key,
    computer_peer: Key,
    binding: Key,
}

#[cfg(test)]
impl Current for Session<'_, '_> {
    fn sample(&self, at: u64) -> u64 {
        at
    }
    fn current(&mut self, now: u64) -> Result<Scope, String> {
        let h =
            self.home
                .check_work_link(self.home_link, self.home_peer, self.binding, true, now)?;
        let c = self.computer.check_work_link(
            self.computer_link,
            self.computer_peer,
            self.binding,
            false,
            now,
        )?;
        if h != c || self.home.head() != self.computer.head() {
            return Err("Different Alfred work agreements".into());
        }
        Ok(c)
    }
}

#[derive(Clone)]
pub struct Offer {
    machine: Machine,
    scope: Scope,
    operation: Key,
    assistant: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    thread: String,
    job: Job,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request: Option<Intent>,
}

/// Admission is chosen locally when opening a ledger, never decoded from
/// a frame. Even a test build uses signed admission unless a fixture opts in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Signed,
    #[cfg(any(test, feature = "test-support"))]
    UnsignedFixture,
}

impl Status {
    fn verify_request(&self, admission: Admission) -> Result<Option<Verified>, String> {
        let Some(intent) = &self.request else {
            return if admission != Admission::Signed && self.job.intent.is_none() {
                Ok(None)
            } else {
                Err("Missing signed Alfred status request".into())
            };
        };
        let note = intent.verify()?;
        if self.job.intent != Some(note.digest)
            || self.job.asked != note.issued
            || self.thread != note.thread
            || self.job.id != note.digest[..16]
            || self.job.authorization != note.digest[16..]
            || self.job.scope.alfred != note.origin.alfred
            || self.job.scope.home != note.origin.home
            || note.start.as_ref().is_some_and(|(target, _)| {
                target.scope != self.job.scope || target.selection != self.job.operation
            })
        {
            return Err("Changed signed Alfred status request".into());
        }
        Ok(Some(note))
    }
}

enum Plan {
    Ask,
    Wait(Status),
    Send(Status),
}

fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    }
}

fn resource(thread: &str) -> Resource {
    let mut id = [0; 16];
    id.copy_from_slice(&Sha256::digest(thread.as_bytes())[..16]);
    Resource::Thread(id)
}

/// Inventory is a hint. Discard hints for departed or re-enrolled machines.
fn plan(
    home: &mut Replica<'_>,
    offers: &[Offer],
    thread: &str,
    asked: u64,
    now: u64,
) -> Result<Plan, String> {
    let (owner, members) = home.work_routes(now)?;
    let machines: Vec<_> = offers
        .iter()
        .filter(|o| members.get(&o.machine.id) == Some(&o.scope))
        .map(|o| o.machine.clone())
        .collect();
    let needs = Needs {
        resource: Some(resource(thread)),
        ..Needs::default()
    };
    let selected = route(&machines, owner, &needs, asked, now);
    Ok(match selected {
        Route::Ask => Plan::Ask,
        Route::Wait(id) | Route::Send(id) => {
            let offer = offers
                .iter()
                .find(|o| {
                    o.machine.id == id
                        && o.scope == members[&id]
                        && o.machine.resources.contains_key(&resource(thread))
                })
                .ok_or("Missing Alfred route")?;
            let status = Status {
                thread: thread.to_owned(),
                job: Job::new(offer.scope, asked, offer.operation, random_id()?)?,
                request: None,
            };
            if offer.machine.awake {
                Plan::Send(status)
            } else {
                Plan::Wait(status)
            }
        }
    })
}

struct Local<'a> {
    host: &'a Host,
    assistant: &'a PersonalAssistant,
    scope: Scope,
    route: Joined,
    thread: &'a str,
}

fn joined(a: &PersonalAssistant, scope: Scope) -> Result<Joined, String> {
    let pins = joined_route(a)?;
    if pins.alfred != scope.alfred
        || pins.home != scope.home
        || pins.source != scope.machine
        || pins.agreement != scope.agreement
    {
        return Err("This Alfred job belongs to another agreement".into());
    }
    Ok(pins)
}

impl Local<'_> {
    fn available(&self, now: u64) -> bool {
        let a = self.assistant;
        !a.paused
            && a.budget
                .daily_limit_micros
                .is_none_or(|limit| self.host.effective_personal_spent_today(a, now) < limit)
    }

    fn operation(&self, now: u64) -> Result<Key, String> {
        if !self.available(now) {
            return Err("Alfred is unavailable for this status check".into());
        }
        self.candidate(self.thread)?
            .ok_or_else(|| "Alfred cannot automatically check this thread".into())
    }

    fn candidate(&self, thread: &str) -> Result<Option<Key>, String> {
        let a = self.assistant;
        let Some(room) = self.host.personal_status_candidate(a, thread)? else {
            return Ok(None);
        };
        let Some(project) = room.bound_project() else {
            return Ok(None);
        };
        if projects::require_folder_grant(a, project).is_err() {
            return Ok(None);
        }
        let op = OperationSpec {
            tool: rooms::STATUS.into(),
            host: project.host_id.clone(),
            cwd: project.cwd.clone(),
            argv: vec![thread.to_owned()],
            plan: None,
        };
        // No user words, even if an old event happens to have matching text.
        if gateway::operation_mode(a, &op, ToolClass::Read) != ActionMode::Auto
            || !rooms::can_auto_read_context(a, &room, rooms::STATUS, "")
        {
            return Ok(None);
        }
        let bytes = serde_json::to_vec(&(
            DOMAIN,
            "alfred.thread-status.v1",
            &self.route,
            project,
            thread,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Some(Sha256::digest(bytes).into()))
    }
}

impl LocalPolicy for Local<'_> {
    fn current(&self, scope: Scope, _: u64) -> Result<(), String> {
        if self.scope != scope {
            return Err("Changed Alfred work agreement".into());
        }
        Ok(())
    }

    fn authorize(&self, job: &Job, now: u64) -> Result<(), String> {
        if self.operation(now)? != job.operation {
            return Err("Changed Alfred thread or project".into());
        }
        Ok(())
    }
}

pub struct Worker<'a> {
    host: &'a Host,
    assistant: &'a str,
    service: &'a Ed25519KeyPair,
    target: Target<Writer>,
    runner: launch::Runner<'a>,
    admission: Admission,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    result: Outcome,
    proof: Signed,
}

impl Report {
    fn document(ticket: Ticket, result: &Outcome) -> Value {
        json!({"domain":DOMAIN,"kind":"alfred.thread-status-result.v1","job":ticket,"result":result})
    }

    fn verify(&self, status: &Status) -> Result<(), String> {
        let ticket = status.job.ticket()?;
        let start = match &status.request {
            Some(intent) => intent.verify()?.start.is_some(),
            None => false,
        };
        match &self.result {
            Outcome::Done(text) if !start && matches!(text.as_str(), "working" | "idle") => {}
            Outcome::Done(text) if start && text == "finished" => {}
            Outcome::Failed(text) if start && text == "unavailable" => {}
            Outcome::Unknown | Outcome::Stopped => {}
            _ => return Err("Unexpected Alfred status result".into()),
        }
        if verify(&ticket.scope.machine, &self.proof)? != Self::document(ticket, &self.result) {
            return Err("Wrong Alfred status result".into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Action {
    Accept,
    Dispatch,
    Resume(Id, Signed),
    Stop,
    Ack(Signed),
}

enum Step<'a> {
    Accept,
    Recall,
    Dispatch,
    Stop,
    Resume(&'a Signed),
    Poll,
    Acknowledge(&'a Signed),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Reply {
    Saved,
    Running,
    Held(Id),
    Pending(Option<Report>),
}

impl<'a> Worker<'a> {
    #[cfg(test)]
    fn open(
        host: &'a Host,
        assistant: &'a str,
        service: &'a Ed25519KeyPair,
        session: &mut Session<'_, '_>,
        first: bool,
        now: u64,
    ) -> Result<Self, String> {
        Self::open_local(
            host,
            assistant,
            service,
            session,
            first,
            now,
            Admission::UnsignedFixture,
        )
    }

    /// Only a first join can initialize storage. A lost ledger on recovery
    /// must not turn a duplicate into a fresh attempt.
    fn open_local(
        host: &'a Host,
        assistant: &'a str,
        service: &'a Ed25519KeyPair,
        session: &mut impl Current,
        first: bool,
        now: u64,
        admission: Admission,
    ) -> Result<Self, String> {
        host.change_assistant(assistant, |a| {
            let scope = session.current(now)?;
            if signing_identity(service) != scope.machine {
                return Err("Wrong Alfred job signer".into());
            }
            joined(a, scope)?;
            let path = host.store().root().join(RECEIPTS);
            let saved = match authority_file::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(e) if first && e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.to_string()),
            };
            let save: Writer = Box::new(move |bytes| {
                authority_file::write(&path, bytes).map_err(|e| e.to_string())
            });
            // Reopening can persist a new boot before returning. Interrupt
            // any previous owner's turns first, even if it is still alive.
            TurnOwner::retire(host.store().folder(), scope);
            let mut target = Target::load(scope, saved.as_deref(), save, first)?;
            if target.book.off {
                return Err("Retired Alfred job agreement".into());
            }
            target.persist()?; // fence out any previous owner, even with no held jobs
            Ok(Self {
                host,
                assistant,
                service,
                target,
                runner: host.alfred_turns.claim(host.store().folder(), scope),
                admission,
            })
        })
    }

    fn check_owner(&self) -> Result<(), String> {
        let bytes = authority_file::read(&self.host.store().root().join(RECEIPTS))
            .map_err(|e| e.to_string())?;
        if self.target.uncertain
            || bytes.len() > MAX_BYTES
            || serde_json::from_slice::<Book>(&bytes).ok().as_ref() != Some(&self.target.book)
        {
            return Err("Reopen the Alfred job ledger".into());
        }
        Ok(())
    }

    /// The durable roster Off blocks delivery immediately. Erase the book
    /// even when disconnected, including on retry after interrupted cleanup.
    pub fn retire(host: &Host, computer: &Replica<'_>, first: bool) -> Result<(), String> {
        let _lock = crate::personal::authority_guard(host.store().folder());
        let scope = computer
            .retired_work()
            .ok_or("Expected a retired local agreement")?;
        TurnOwner::retire(host.store().folder(), scope);
        let path = host.store().root().join(RECEIPTS);
        let saved = match authority_file::read(&path) {
            Ok(bytes) => Some(bytes),
            // A fresh join may leave before its first job stream opens.
            Err(e) if first && e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        let mut target = Target::load(
            scope,
            saved.as_deref(),
            |bytes| authority_file::write(&path, bytes).map_err(|e| e.to_string()),
            first,
        )?;
        target.off()
    }

    fn locked<T>(
        &mut self,
        session: &mut impl Current,
        thread: &str,
        now: u64,
        run: impl FnOnce(
            &mut Target<Writer>,
            &Local<'_>,
            &mut dyn FnMut() -> Result<u64, String>,
        ) -> Result<T, String>,
    ) -> Result<T, String> {
        self.host.change_assistant(self.assistant, |assistant| {
            self.check_owner()?;
            let scope = session.current(now)?;
            if self.target.book.scope != scope || self.target.book.off {
                return Err("Unavailable Alfred job agreement".into());
            }
            let route = joined(assistant, scope)?;
            run(
                &mut self.target,
                &Local {
                    host: self.host,
                    assistant,
                    scope,
                    route,
                    thread,
                },
                &mut || {
                    if session.current(now)? != scope {
                        return Err("Changed Alfred work agreement".into());
                    }
                    Ok(session.sample(now))
                },
            )
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    fn offer(
        &mut self,
        session: &mut impl Current,
        thread: &str,
        now: u64,
    ) -> Result<Offer, String> {
        self.locked(session, thread, now, |_, local, current| {
            let now = current()?;
            Ok(Offer {
                scope: local.scope,
                operation: local.operation(now)?,
                assistant: Sha256::digest(local.route.home_id.as_bytes()).into(),
                machine: Machine {
                    id: local.scope.machine,
                    awake: true,
                    platform: platform(),
                    resources: BTreeMap::from([(resource(thread), now)]),
                    capabilities: BTreeSet::new(),
                    accounts: BTreeSet::new(),
                },
            })
        })
    }

    /// One request after a verified FIN. Recover the existing phase before
    /// considering a dispatch. A lost result must never cause another read.
    fn execute(
        &mut self,
        session: &mut impl Current,
        req: &Status,
        action: &Action,
        now: u64,
    ) -> Result<Reply, String> {
        if let Some(note) = req.verify_request(self.admission)? {
            if note.start.is_some() {
                return self.thread_action(session, req, action, note, now);
            }
        }
        match action {
            Action::Stop => self.status(session, req, Step::Stop, now),
            Action::Ack(proof) => self.status(session, req, Step::Acknowledge(proof), now),
            Action::Accept => self.status(session, req, Step::Accept, now),
            Action::Resume(boot, proof) => match self.status(session, req, Step::Recall, now)? {
                Reply::Held(current) if current == *boot => {
                    self.status(session, req, Step::Resume(proof), now)
                }
                other => Ok(other),
            },
            Action::Dispatch => match self.status(session, req, Step::Recall, now)? {
                Reply::Saved => {
                    self.status(session, req, Step::Dispatch, now)?;
                    self.status(session, req, Step::Poll, now)
                }
                other => Ok(other),
            },
        }
    }

    fn status(
        &mut self,
        session: &mut impl Current,
        request: &Status,
        step: Step<'_>,
        now: u64,
    ) -> Result<Reply, String> {
        let job = &request.job;
        let service = self.service;
        let admission = self.admission;
        self.locked(session, &request.thread, now, |target, local, current| {
            let now = current()?;
            let ticket = job.ticket()?;
            if request
                .verify_request(admission)?
                .is_some_and(|note| note.home_id != local.route.home_id)
            {
                return Err("Wrong Alfred status conversation".into());
            }
            local.current(job.scope, now)?;
            let report = |result| -> Result<Report, String> {
                let proof = sign(service, &Report::document(ticket, &result))?;
                Ok(Report { result, proof })
            };
            match step {
                Step::Stop => {
                    // Stop first even if access to the thread changed. A
                    // restored home may have missed an already acknowledged
                    // completion, so return the actual saved outcome.
                    target.stop(ticket)?;
                    local.authorize(job, now)?;
                    let row = &target.book.rows[target.index(ticket)?];
                    return Ok(Reply::Pending(match &row.phase {
                        Phase::Finished(result) => Some(report(result.clone())?),
                        _ => None,
                    }));
                }
                Step::Accept | Step::Recall => {
                    local.authorize(job, now)?;
                    // A dispatch or fresh confirmation refers to an acceptance
                    // the home already observed. Missing evidence after a
                    // target restore must never turn into a fresh acceptance.
                    let phase = if matches!(step, Step::Recall) {
                        target.book.rows[target.index(ticket)?].phase.clone()
                    } else {
                        target.accept(job, local, now)?
                    };
                    match phase {
                        Phase::Held => return Ok(Reply::Held(target.book.boot)),
                        Phase::Finished(result) => {
                            return Ok(Reply::Pending(Some(report(result)?)))
                        }
                        Phase::Attempted | Phase::Stopping => return Ok(Reply::Pending(None)),
                        Phase::Accepted => {}
                    }
                }
                Step::Resume(proof) => {
                    target.check(job, local, now)?;
                    target.resume(ticket, proof)?;
                }
                Step::Dispatch => {
                    target.start(job, local, now)?;
                    // Saving the attempt can straddle expiry. Recheck both
                    // the live link and the job deadline at the actual read.
                    let admitted = current().and_then(|at| {
                        if !at.checked_sub(job.asked).is_some_and(|age| age < DAY) {
                            return Err("Ask again before starting this Alfred job".into());
                        }
                        local.authorize(job, at)
                    });
                    if let Err(reason) = admitted {
                        target.finish(ticket, Outcome::Stopped)?;
                        return Err(reason);
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    {
                        target.status_reads += 1;
                    }
                    let busy = local.host.room_is_busy(&request.thread);
                    let state = if busy { "working" } else { "idle" };
                    target.finish(ticket, Outcome::Done(state.into()))?;
                }
                Step::Poll => {
                    local.authorize(job, now)?;
                    let result = target.pending(ticket, local, now)?;
                    return Ok(Reply::Pending(result.map(report).transpose()?));
                }
                Step::Acknowledge(proof) => target.acknowledge(ticket, proof)?,
            }
            Ok(Reply::Saved)
        })
    }
}

#[cfg(test)]
mod tests;
