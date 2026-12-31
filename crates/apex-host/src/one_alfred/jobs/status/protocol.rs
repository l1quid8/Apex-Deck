//! Native signed work routing. One request and one response per proved
//! stream. No network input selects a signer, an installation or a policy.
pub use super::super::{Outcome, Ticket};
pub use super::launch::ThreadTarget;
#[cfg(any(test, feature = "test-support"))]
pub use super::Offer;
use super::*;
pub use super::{
    discovery::{Located, Pending, Resolution, Schedule, Search},
    queue::Home,
    Admission, Worker,
};
use crate::personal::now;

pub const MAX_FRAME: usize = 16 * 1024;

pub struct Channel<'a, 'j> {
    roster: &'a mut Replica<'j>,
    link: &'a Link,
    peer: Key,
    binding: Key,
}

impl<'a, 'j> Channel<'a, 'j> {
    /// Construct under the local journal lock from this stream's exporter.
    pub fn linked(roster: &'a mut Replica<'j>, link: &'a Link, peer: Key, binding: Key) -> Self {
        Self {
            roster,
            link,
            peer,
            binding,
        }
    }

    fn home(&mut self) -> Result<Scope, String> {
        self.roster
            .check_work_link(self.link, self.peer, self.binding, true, now())
    }
}

impl Current for Channel<'_, '_> {
    fn sample(&self, _: u64) -> u64 {
        now()
    }
    fn current(&mut self, _: u64) -> Result<Scope, String> {
        self.roster
            .check_work_link(self.link, self.peer, self.binding, false, now())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Question {
    Locate {
        token: Key,
    },
    #[cfg(any(test, feature = "test-support"))]
    Inventory,
    Work {
        status: Status,
        action: Action,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Answer {
    Located(Option<(Key, Platform)>),
    #[cfg(any(test, feature = "test-support"))]
    Hint {
        thread: Id,
        operation: Key,
        assistant: Key,
        platform: Platform,
    },
    Status(Reply),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    binding: Key,
    question: Question,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    // Includes the stream binding, status, ticket and exact requested step.
    request: Key,
    answer: Answer,
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "Invalid Alfred status packet")?;
    if bytes.len() > MAX_FRAME {
        return Err("Oversized Alfred status packet".into());
    }
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > MAX_FRAME {
        return Err("Oversized Alfred status packet".into());
    }
    serde_json::from_slice(bytes).map_err(|_| "Invalid Alfred status packet".into())
}

pub enum ResultStep {
    Located(Located),
    #[cfg(any(test, feature = "test-support"))]
    Offered(Offer),
    Pending,
    Running,
    Finished(Outcome),
}

pub struct Dispatch {
    request: Request,
    search: Option<Search>,
    scope: Scope,
    bytes: Vec<u8>,
}

impl Home<'_> {
    pub fn prepare_dispatch(
        &self,
        channel: &mut Channel<'_, '_>,
        ticket: Option<Ticket>,
    ) -> Result<Dispatch, String> {
        self.dispatch(channel, ticket, None)
    }

    pub fn prepare_search(
        &self,
        channel: &mut Channel<'_, '_>,
        search: &Search,
    ) -> Result<Dispatch, String> {
        self.dispatch(channel, None, Some(search.clone()))
    }

    fn dispatch(
        &self,
        channel: &mut Channel<'_, '_>,
        ticket: Option<Ticket>,
        search: Option<Search>,
    ) -> Result<Dispatch, String> {
        let scope = channel.home()?;
        if channel.roster.read_home()? != self.owner {
            return Err("Wrong Alfred work queue".into());
        }
        let question = if let Some(ticket) = ticket {
            let (status, action) = self.prepare(channel.roster, scope, ticket, now())?;
            Question::Work { status, action }
        } else if let Some(search) = &search {
            Question::Locate {
                token: discovery::token(channel.binding, &search.note.home_id, &search.note.thread),
            }
        } else {
            #[cfg(any(test, feature = "test-support"))]
            {
                Question::Inventory
            }
            #[cfg(not(any(test, feature = "test-support")))]
            return Err("Missing signed Alfred status request".into());
        };
        let request = Request {
            binding: channel.binding,
            question,
        };
        Ok(Dispatch {
            bytes: encode(&request)?,
            request,
            search,
            scope,
        })
    }
}

impl Dispatch {
    fn check(&self, home: &Home<'_>, channel: &mut Channel<'_, '_>) -> Result<(), String> {
        if channel.binding != self.request.binding
            || channel.home()? != self.scope
            || channel.roster.read_home()? != home.owner
        {
            return Err("Changed Alfred status stream".into());
        }
        Ok(())
    }

    pub fn with_current<T>(
        &self,
        home: &Home<'_>,
        channel: &mut Channel<'_, '_>,
        send: impl FnOnce(&[u8]) -> Result<T, String>,
    ) -> Result<T, String> {
        self.check(home, channel)?;
        match &self.request.question {
            Question::Locate { .. } => self
                .search
                .as_ref()
                .ok_or("Missing Alfred search")?
                .with_current(home, channel.roster, channel.peer, self.scope, || {
                    send(&self.bytes)
                }),
            #[cfg(any(test, feature = "test-support"))]
            Question::Inventory => send(&self.bytes),
            Question::Work { status, action } => {
                let (link, peer, binding) = (channel.link, channel.peer, channel.binding);
                home.with_current(
                    channel.roster,
                    status,
                    action,
                    |roster| {
                        if roster.check_work_link(link, peer, binding, true, now())? != self.scope {
                            return Err("Changed Alfred work link".into());
                        }
                        Ok(now())
                    },
                    || send(&self.bytes),
                )
            }
        }
    }

    pub fn complete(
        self,
        home: &Home<'_>,
        channel: &mut Channel<'_, '_>,
        bytes: &[u8],
    ) -> Result<ResultStep, String> {
        let response: Response = decode(bytes)?;
        self.check(home, channel)?;
        if response.request != Key::from(Sha256::digest(&self.bytes)) {
            return Err("Wrong Alfred status response".into());
        }
        match (self.request.question, response.answer) {
            (Question::Locate { .. }, Answer::Located(hint)) => {
                let search = self.search.ok_or("Missing Alfred search")?;
                search.with_current(home, channel.roster, channel.peer, self.scope, || {
                    Ok(ResultStep::Located(Located {
                        round: search.round,
                        scope: self.scope,
                        hint,
                    }))
                })
            }
            #[cfg(any(test, feature = "test-support"))]
            (
                Question::Inventory,
                Answer::Hint {
                    thread,
                    operation,
                    assistant,
                    platform,
                },
            ) => Ok(ResultStep::Offered(Offer {
                scope: self.scope,
                operation,
                assistant,
                machine: Machine {
                    id: self.scope.machine,
                    awake: true,
                    platform,
                    resources: BTreeMap::from([(Resource::Thread(thread), now())]),
                    capabilities: BTreeSet::new(),
                    accounts: BTreeSet::new(),
                },
            })),
            (Question::Work { status, action }, Answer::Status(Reply::Running))
                if matches!(
                    action,
                    Action::Dispatch | Action::Stop | Action::Accept | Action::Resume(..)
                ) && status
                    .verify_request(home.admission)?
                    .is_some_and(|note| note.start.is_some()) =>
            {
                Ok(ResultStep::Running)
            }
            (Question::Work { status, action }, Answer::Status(reply)) => Ok(
                match home.apply(channel.roster, &status, &action, reply, now())? {
                    None => ResultStep::Pending,
                    Some(result) => ResultStep::Finished(result),
                },
            ),
            _ => Err("Unexpected Alfred status response".into()),
        }
    }
}

pub struct PreparedReply {
    binding: Key,
    scope: Scope,
    boot: Id,
    thread: String,
    operation: Option<Key>,
    search: Option<Key>,
    start: Option<ThreadTarget>,
    bytes: Vec<u8>,
}

impl<'a> Worker<'a> {
    #[cfg(any(test, feature = "test-support"))]
    pub fn status_reads(&self) -> usize {
        self.target.status_reads
    }

    /// Keep one owner across streams. Reopening the ledger is a restart,
    /// which holds accepted work and fences out all earlier owners.
    pub fn open_linked(
        host: &'a std::sync::Arc<Host>,
        assistant: &'a str,
        service: &'a Ed25519KeyPair,
        channel: &mut Channel<'_, '_>,
        first: bool,
        admission: Admission,
    ) -> Result<Self, String> {
        let mut worker =
            Self::open_local(host, assistant, service, channel, first, now(), admission)?;
        worker.runner.host = Some(host);
        Ok(worker)
    }

    pub fn respond(
        &mut self,
        channel: &mut Channel<'_, '_>,
        bytes: &[u8],
        offer: Option<&str>,
    ) -> Result<PreparedReply, String> {
        let request: Request = decode(bytes)?;
        let scope = channel.current(now())?;
        if request.binding != channel.binding || scope != self.target.book.scope {
            return Err("Wrong Alfred status request stream".into());
        }
        let mut search = None;
        let mut start = None;
        let (thread, operation, answer) = match (request.question, offer) {
            (Question::Locate { token }, None) => {
                search = Some(token);
                let binding = channel.binding;
                let thread =
                    self.locked(channel, "", now(), |_, local, _| local.find(binding, token))?;
                if let Some((thread, operation)) = thread {
                    (
                        thread,
                        Some(operation),
                        Answer::Located(Some((operation, platform()))),
                    )
                } else {
                    (String::new(), None, Answer::Located(None))
                }
            }
            #[cfg(any(test, feature = "test-support"))]
            (Question::Inventory, Some(thread))
                if (1..=queue::MAX_THREAD).contains(&thread.len()) =>
            {
                let hint = self.offer(channel, thread, now())?;
                let Resource::Thread(id) = resource(thread) else {
                    unreachable!()
                };
                (
                    thread.to_owned(),
                    Some(hint.operation),
                    Answer::Hint {
                        thread: id,
                        operation: hint.operation,
                        assistant: hint.assistant,
                        platform: hint.machine.platform,
                    },
                )
            }
            (Question::Work { status, action }, None)
                if status.job.scope == scope
                    && (1..=queue::MAX_THREAD).contains(&status.thread.len()) =>
            {
                if let Some(note) = status.verify_request(self.admission)? {
                    start = note.start.map(|(target, _)| target);
                    channel.roster.check_forwarded_sender(
                        channel.link,
                        channel.peer,
                        channel.binding,
                        note.origin,
                        note.head,
                        now(),
                    )?;
                }
                let reply = self.execute(channel, &status, &action, now())?;
                // A receipt confirms a result the home already saved. Even
                // if the thread is gone, confirm the receipt without
                // exposing the result or reading the thread again.
                // Stop remains available after a local grant change. A late
                // Stop may instead find a saved work result. Revalidate that
                // result exactly as we would for an ordinary poll.
                let cancelling = start.is_some()
                    && matches!(action, Action::Stop)
                    && matches!(
                        &reply,
                        Reply::Running
                            | Reply::Pending(Some(Report {
                                result: Outcome::Stopped,
                                ..
                            }))
                    );
                let operation = if matches!(action, Action::Ack(_)) || cancelling {
                    None
                } else {
                    Some(status.job.operation)
                };
                (status.thread, operation, Answer::Status(reply))
            }
            _ => return Err("Unexpected Alfred status request".into()),
        };
        let bytes = encode(&Response {
            request: Sha256::digest(bytes).into(),
            answer,
        })?;
        Ok(PreparedReply {
            binding: channel.binding,
            scope,
            boot: self.target.book.boot,
            thread,
            operation,
            search,
            start,
            bytes,
        })
    }
}

impl PreparedReply {
    /// Recheck the target's current folder, limits, ledger and agreement on
    /// every poll, including the one that releases FIN.
    pub fn with_current<T>(
        &self,
        worker: &mut Worker<'_>,
        channel: &mut Channel<'_, '_>,
        send: impl FnOnce(&[u8]) -> Result<T, String>,
    ) -> Result<T, String> {
        if channel.binding != self.binding
            || self.scope != worker.target.book.scope
            || self.boot != worker.target.book.boot
        {
            return Err("Changed Alfred status sender".into());
        }
        worker.locked(channel, &self.thread, now(), |_, local, current| {
            if let Some(wanted) = self.search {
                let found = local.find(self.binding, wanted)?;
                if found != self.operation.map(|op| (self.thread.clone(), op)) {
                    return Err("Changed Alfred thread match".into());
                }
            } else if let Some(target) = &self.start {
                if self.operation.is_some() {
                    target.resolve(local, now())?;
                }
            } else if self.operation.is_some() && Some(local.operation(now())?) != self.operation {
                return Err("Changed Alfred status operation".into());
            }
            current()?;
            send(&self.bytes)
        })
    }
}
