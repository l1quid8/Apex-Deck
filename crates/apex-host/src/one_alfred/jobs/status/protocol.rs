//! Disposable native status trial. One request and one response per proved
//! stream. No network input selects a signer, an installation or a policy.
pub use super::super::{Outcome, Ticket};
use super::*;
pub use super::{queue::Home, Offer, Worker};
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
    // The computer chooses the local resource. Only its hash leaves it.
    Inventory,
    Work { status: Status, action: Action },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Answer {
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
    Offered(Offer),
    Pending,
    Finished(Outcome),
}

pub struct Dispatch {
    request: Request,
    scope: Scope,
    bytes: Vec<u8>,
}

impl Home<'_> {
    pub fn prepare_dispatch(
        &self,
        channel: &mut Channel<'_, '_>,
        ticket: Option<Ticket>,
    ) -> Result<Dispatch, String> {
        let scope = channel.home()?;
        if channel.roster.read_home()? != self.owner {
            return Err("Wrong Alfred work queue".into());
        }
        let question = if let Some(ticket) = ticket {
            let (status, action) = self.prepare(channel.roster, scope, ticket, now())?;
            Question::Work { status, action }
        } else {
            Question::Inventory
        };
        let request = Request {
            binding: channel.binding,
            question,
        };
        Ok(Dispatch {
            bytes: encode(&request)?,
            request,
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
    bytes: Vec<u8>,
}

impl<'a> Worker<'a> {
    pub fn status_reads(&self) -> usize {
        self.target.status_reads
    }

    /// Keep one owner across streams. Reopening the ledger is a restart,
    /// which holds accepted work and fences out all earlier owners.
    pub fn open_linked(
        host: &'a Host,
        assistant: &'a str,
        service: &'a Ed25519KeyPair,
        channel: &mut Channel<'_, '_>,
        first: bool,
    ) -> Result<Self, String> {
        Self::open_local(host, assistant, service, channel, first, now())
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
        let (thread, operation, answer) = match (request.question, offer) {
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
                if let Some(note) = status.verify_request()? {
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
                let operation = (!matches!(action, Action::Ack(_))).then_some(status.job.operation);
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
            if self.operation.is_some() && Some(local.operation(now())?) != self.operation {
                return Err("Changed Alfred status operation".into());
            }
            current()?;
            send(&self.bytes)
        })
    }
}
