//! Closed, in-process trial. The two native endpoints retain their own live
//! connection evidence and journal locks. No task string or model call crosses
//! the boundary. The only report is a thread's working/idle state.
use super::*;
use crate::{
    alfred::projects,
    authority_file,
    one_alfred::handoff::{joined_route, Route as Joined},
    personal::{ActionMode, OperationSpec, PersonalAssistant, ToolClass},
    personal_worker::{gateway, rooms},
    Host,
};
use apex_provenance::{
    alfred_membership::roster::{signing_identity, Link, Replica},
    sign,
};
use ring::signature::Ed25519KeyPair;

mod queue;

const RECEIPTS: &str = "alfred-jobs-v1.json";
type Writer = Box<dyn FnMut(&[u8]) -> Result<(), String>>;

struct Session<'a, 'j> {
    home: &'a mut Replica<'j>,
    computer: &'a mut Replica<'j>,
    home_link: &'a Link,
    computer_link: &'a Link,
    home_peer: Key,
    computer_peer: Key,
    binding: Key,
}

impl Session<'_, '_> {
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

struct Offer {
    machine: Machine,
    scope: Scope,
    operation: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    thread: String,
    job: Job,
}

enum Plan {
    Ask,
    Wait(Status),
    Send(Status),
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
    fn operation(&self, now: u64) -> Result<Key, String> {
        let a = self.assistant;
        if a.paused
            || a.budget
                .daily_limit_micros
                .is_some_and(|limit| self.host.effective_personal_spent_today(a, now) >= limit)
        {
            return Err("Alfred is unavailable for this status check".into());
        }
        let room = self
            .host
            .personal_room_operation_target(a, self.thread, rooms::STATUS)?;
        let project = room.bound_project().ok_or("Expected a project thread")?;
        projects::require_folder_grant(a, project)?;
        let op = OperationSpec {
            tool: rooms::STATUS.into(),
            host: project.host_id.clone(),
            cwd: project.cwd.clone(),
            argv: vec![self.thread.to_owned()],
            plan: None,
        };
        // No user words, even if an old event happens to have matching text.
        if gateway::operation_mode(a, &op, ToolClass::Read) != ActionMode::Auto
            || !rooms::can_auto_read_context(a, &room, rooms::STATUS, "")
        {
            return Err("Alfred cannot automatically check this thread".into());
        }
        let bytes = serde_json::to_vec(&(
            DOMAIN,
            "alfred.thread-status.v1",
            &self.route,
            project,
            self.thread,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Sha256::digest(bytes).into())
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

struct Worker<'a> {
    host: &'a Host,
    assistant: &'a str,
    service: &'a Ed25519KeyPair,
    target: Target<Writer>,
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

    fn verify(&self, ticket: Ticket) -> Result<(), String> {
        match &self.result {
            Outcome::Done(text) if matches!(text.as_str(), "working" | "idle") => {}
            Outcome::Unknown | Outcome::Stopped => {}
            _ => return Err("Unexpected Alfred status result".into()),
        }
        if verify(&ticket.scope.machine, &self.proof)? != Self::document(ticket, &self.result) {
            return Err("Wrong Alfred status result".into());
        }
        Ok(())
    }
}

enum Step<'a> {
    Accept,
    Dispatch,
    Stop,
    Resume(&'a Signed),
    Poll,
    Acknowledge(&'a Signed),
}

enum Reply {
    Saved,
    Held(Id),
    Pending(Option<Report>),
}

impl<'a> Worker<'a> {
    /// Only a first join can initialize storage. A lost ledger on recovery
    /// must not turn a duplicate into a fresh attempt.
    fn open(
        host: &'a Host,
        assistant: &'a str,
        service: &'a Ed25519KeyPair,
        session: &mut Session<'_, '_>,
        first: bool,
        now: u64,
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
    fn retire(host: &Host, computer: &Replica<'_>) -> Result<(), String> {
        let _lock = crate::personal::authority_guard(host.store().folder());
        let scope = computer
            .retired_work()
            .ok_or("Expected a retired local agreement")?;
        let path = host.store().root().join(RECEIPTS);
        let saved = authority_file::read(&path).map_err(|e| e.to_string())?;
        let mut target = Target::open(scope, Some(&saved), |bytes| {
            authority_file::write(&path, bytes).map_err(|e| e.to_string())
        })?;
        target.off()
    }

    fn locked<T>(
        &mut self,
        session: &mut Session<'_, '_>,
        thread: &str,
        now: u64,
        run: impl FnOnce(&mut Target<Writer>, &Local<'_>) -> Result<T, String>,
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
            )
        })
    }

    fn offer(
        &mut self,
        session: &mut Session<'_, '_>,
        thread: &str,
        now: u64,
    ) -> Result<Offer, String> {
        self.locked(session, thread, now, |_, local| {
            Ok(Offer {
                scope: local.scope,
                operation: local.operation(now)?,
                machine: Machine {
                    id: local.scope.machine,
                    awake: true,
                    platform: if cfg!(windows) {
                        Platform::Windows
                    } else if cfg!(target_os = "macos") {
                        Platform::Mac
                    } else {
                        Platform::Linux
                    },
                    resources: BTreeMap::from([(resource(thread), now)]),
                    capabilities: BTreeSet::new(),
                    accounts: BTreeSet::new(),
                },
            })
        })
    }

    fn status(
        &mut self,
        session: &mut Session<'_, '_>,
        request: &Status,
        step: Step<'_>,
        now: u64,
    ) -> Result<Reply, String> {
        let job = &request.job;
        let service = self.service;
        self.locked(session, &request.thread, now, |target, local| {
            let ticket = job.ticket()?;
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
                Step::Accept => {
                    local.authorize(job, now)?;
                    match target.accept(job, local, now)? {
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
