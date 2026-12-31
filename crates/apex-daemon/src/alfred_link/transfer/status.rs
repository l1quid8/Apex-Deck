//! Read-only trial under test-support. A status exchange uses a separate
//! protocol and exporter, never the ordinary pairing or transfer listener.
use super::*;
use apex_host::one_alfred::status::{
    Channel as WorkChannel, Home as Queue, Offer, ResultStep, Ticket, Worker, MAX_FRAME,
};
use std::collections::BTreeMap;

pub const ALPN: &[u8] = b"apex-deck/alfred-status/1";

impl<F: FnMut(&mut Journal) -> Result<(), String>> Local<'_, F> {
    fn status<T>(
        &self,
        wire: &mut Wire,
        link: &Link,
        action: impl FnOnce(&mut Wire, &mut WorkChannel<'_, '_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.access(|roster| {
            let (peer, binding) = wire.evidence()?;
            action(wire, &mut WorkChannel::linked(roster, link, peer, binding))
        })
    }
}

pub struct Home<'a, F> {
    local: Local<'a, F>,
    queue: Queue<'a>,
    last: std::sync::Mutex<BTreeMap<String, Ticket>>,
}

impl<'a, F: FnMut(&mut Journal) -> Result<(), String>> Home<'a, F> {
    pub fn open(
        host: &'a Host,
        store: &'a Mutex<Store<F>>,
        uid: u32,
        folder: &'a str,
        roots: Roots,
        key: &'a SecretKey,
        first: bool,
    ) -> Result<Self, String> {
        let local = Local {
            store,
            uid,
            folder,
            roots,
            site: Site::Home,
        };
        let queue = local.access(|roster| {
            Queue::open_signed(
                host,
                roster,
                *key.public().as_bytes(),
                first,
                move |document| {
                    let payload = serde_json::to_string(document)
                        .map_err(|_| "Invalid Alfred confirmation")?;
                    let signature = STANDARD.encode(key.sign(payload.as_bytes()).to_bytes());
                    Ok(Signed { payload, signature })
                },
            )
        })?;
        Ok(Self {
            local,
            queue,
            last: Default::default(),
        })
    }

    pub fn enqueue(
        &self,
        request: [u8; 16],
        offers: &[Offer],
        thread: &str,
        asked: u64,
    ) -> Result<Option<Ticket>, String> {
        self.local.access(|roster| {
            self.queue
                .enqueue(roster, request, offers, thread, asked, now_ms())
        })
    }

    pub fn pending(&self) -> Result<Vec<Ticket>, String> {
        self.local
            .access(|roster| self.queue.pending(roster, now_ms()))
    }

    pub fn completed(&self) -> Result<Vec<([u8; 16], Ticket)>, String> {
        self.local
            .access(|roster| self.queue.completed(roster, now_ms()))
    }

    pub fn cancel(&self, ticket: Ticket) -> Result<(), String> {
        self.queue.cancel(ticket)
    }

    /// One bounded scheduler step. Only the durable chat can introduce a
    /// request. An offer selects a target once, never a replacement for a
    /// sleeping or removed computer. No caller supplies the job or thread.
    pub async fn advance_chat(
        &self,
        assistant: &str,
        offers: &[Offer],
        connections: &[Connection],
    ) -> Result<Option<Ticket>, String> {
        let mut waiting = self
            .local
            .access(|roster| self.queue.reconcile_chat(roster, assistant, offers))?;
        // A connected computer can refuse one project while permitting
        // another. Give the next ticket its turn even after a timeout.
        let (ticket, connection) = {
            let mut last = self
                .last
                .lock()
                .map_err(|_| "Alfred scheduler is unavailable")?;
            let previous = last.get(assistant);
            if let Some(index) = waiting
                .iter()
                .position(|(ticket, _)| Some(ticket) == previous)
            {
                waiting.rotate_left(index + 1);
            }
            let Some(next) = waiting.iter().find_map(|(ticket, peer)| {
                connections
                    .iter()
                    .find(|c| {
                        c.remote_id().as_bytes() == peer
                            && c.alpn() == ALPN
                            && c.close_reason().is_none()
                    })
                    .map(|c| (*ticket, c.clone()))
            }) else {
                if waiting.is_empty() {
                    last.remove(assistant);
                }
                return Ok(None);
            };
            last.insert(assistant.to_owned(), next.0);
            next
        };
        // Whether the final receipt succeeded or failed after saving,
        // only a verified, acknowledged ledger entry can answer chat.
        let step = self.exchange(connection, Some(ticket)).await;
        if !matches!(step, Ok(ResultStep::Pending)) {
            self.local
                .access(|roster| self.queue.reconcile_chat(roster, assistant, &[]))?;
        }
        step?;
        Ok(Some(ticket))
    }

    /// No ticket requests an inventory hint. The computer independently
    /// selects which local thread it is offering. One proved stream per step.
    pub async fn exchange(
        &self,
        connection: Connection,
        ticket: Option<Ticket>,
    ) -> Result<ResultStep, String> {
        timeout(WAIT, async {
            let (mut wire, link) = self.local.challenge_for(connection, Mode::Status).await?;
            let request = self.local.status(&mut wire, &link, |_, channel| {
                self.queue.prepare_dispatch(channel, ticket)
            })?;
            write(|cx, offset| {
                self.local.status(&mut wire, &link, |wire, channel| {
                    request.with_current(&self.queue, channel, |bytes| {
                        wire.poll(cx, offset, bytes, true)
                    })
                })
            })
            .await?;
            let answer = wire
                .input
                .read_to_end(MAX_FRAME)
                .await
                .map_err(|_| "Incomplete Alfred status response")?;
            let step = self.local.status(&mut wire, &link, |_, channel| {
                request.complete(&self.queue, channel, &answer)
            })?;
            wire.complete = true;
            Ok(step)
        })
        .await
        .map_err(|_| "Alfred status exchange timed out")?
    }
}

pub struct Computer<'a, F> {
    local: Local<'a, F>,
    host: &'a Host,
    assistant: &'a str,
    service: Installation<'a>,
    key: Installation<'a>,
    first: bool,
    worker: Option<Worker<'a>>,
}

impl<'a, F: FnMut(&mut Journal) -> Result<(), String>> Computer<'a, F> {
    /// Only the local installation can select first-join initialization.
    /// The worker and its boot identity survive every stream and reconnect.
    pub fn new(
        host: &'a Host,
        store: &'a Mutex<Store<F>>,
        assistant: &'a str,
        service: Installation<'a>,
        key: Installation<'a>,
        first: bool,
    ) -> Self {
        let local = Local {
            store,
            uid: service.uid,
            folder: service.folder,
            roots: service.roots,
            site: service.site,
        };
        Self {
            local,
            host,
            assistant,
            service,
            key,
            first,
            worker: None,
        }
    }

    #[cfg(test)]
    pub(super) fn status_reads(&self) -> usize {
        self.worker.as_ref().map_or(0, Worker::status_reads)
    }

    pub fn retire(&mut self) -> Result<(), String> {
        self.local
            .access(|roster| Worker::retire(self.host, roster, self.first))?;
        self.worker = None;
        self.first = false;
        Ok(())
    }

    pub async fn serve(
        &mut self,
        connection: Connection,
        offer: Option<&str>,
    ) -> Result<(), String> {
        timeout(WAIT, async {
            let local = &self.local;
            let (mut wire, link) = local
                .answer_for(connection, self.service, self.key, Mode::Status)
                .await?;
            let request = wire
                .input
                .read_to_end(MAX_FRAME)
                .await
                .map_err(|_| "Incomplete Alfred status request")?;
            if self.worker.is_none() {
                let worker = local.status(&mut wire, &link, |_, channel| {
                    Worker::open_linked(
                        self.host,
                        self.assistant,
                        self.service.signer,
                        channel,
                        self.first,
                    )
                })?;
                self.first = false;
                self.worker = Some(worker);
            }
            let worker = self.worker.as_mut().ok_or("Missing Alfred worker")?;
            let reply = local.status(&mut wire, &link, |_, channel| {
                worker.respond(channel, &request, offer)
            })?;
            write(|cx, offset| {
                local.status(&mut wire, &link, |wire, channel| {
                    reply.with_current(worker, channel, |bytes| wire.poll(cx, offset, bytes, true))
                })
            })
            .await?;
            if wire
                .output
                .stopped()
                .await
                .map_err(|_| "Alfred status reader disconnected")?
                .is_some()
            {
                return Err("Alfred status response refused".into());
            }
            wire.complete = true;
            Ok(())
        })
        .await
        .map_err(|_| "Alfred status service timed out")?
    }
}
