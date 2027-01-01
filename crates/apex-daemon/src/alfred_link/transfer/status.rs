//! Native signed work routing. A status exchange uses a separate
//! protocol and exporter, never the ordinary pairing or transfer listener.
use super::*;
#[cfg(test)]
use apex_host::one_alfred::status::Offer;
pub use apex_host::one_alfred::status::Resolution;
use apex_host::one_alfred::status::{
    Admission, Channel as WorkChannel, Home as Queue, Pending, ResultStep, Schedule, Search,
    Ticket, Worker, MAX_FRAME,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    Idle,
    Deferred,
    Running,
    WaitingForComputer,
    Searched(Resolution),
    Advanced,
    /// The step budget was exhausted. Resume the same scan next pass.
    Yielded,
}

#[derive(Default)]
struct Rotation {
    last_ticket: Option<Ticket>,
    last_search: Option<Key>,
    prefer_work: bool,
    scan: Scan,
}

#[derive(Default)]
struct Scan {
    skipped: BTreeMap<Key, Resolution>,
    // A fresh Stop gets a turn even if we already polled the running
    // job in this scan. The ledger bounds the size of this list.
    polled: Vec<(Ticket, bool)>,
    failed: Vec<(Ticket, bool)>,
    search_failed: bool,
    error: Option<String>,
}

// Session owners supply connections oldest first. Prefer a replacement
// even when the transport has not detected that its predecessor is gone.
fn connected(connections: &[Connection], peer: &Key) -> Option<Connection> {
    connections
        .iter()
        .rev()
        .find(|c| {
            c.remote_id().as_bytes() == peer && c.alpn() == ALPN && c.close_reason().is_none()
        })
        .cloned()
}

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
    queue: Arc<Queue<'a>>,
    rotation: BTreeMap<String, Rotation>,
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
        Self::open_with(
            host,
            store,
            uid,
            folder,
            roots,
            key,
            first,
            Admission::Signed,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_with(
        host: &'a Host,
        store: &'a Mutex<Store<F>>,
        uid: u32,
        folder: &'a str,
        roots: Roots,
        key: &'a SecretKey,
        first: bool,
        admission: Admission,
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
                admission,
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
            queue: Arc::new(queue),
            rotation: Default::default(),
        })
    }

    #[cfg(test)]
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

    pub fn cancel(&self, assistant: &str, ticket: Ticket) -> Result<(), String> {
        self.queue.cancel(assistant, ticket)
    }

    pub(super) fn stops(&self) -> Arc<Queue<'a>> {
        Arc::clone(&self.queue)
    }

    /// Run a bounded pass from durable signed chat through acknowledgement.
    /// Supply connections oldest first. Probe each request once per pass
    /// so an unmatched one cannot block a later request or acknowledgement.
    /// A full pass yields to the other services before starting another.
    pub async fn run_ready(
        &mut self,
        assistant: &str,
        connections: &[Connection],
    ) -> Result<Progress, String> {
        let mut scan = self
            .rotation
            .get_mut(assistant)
            .map(|r| std::mem::take(&mut r.scan))
            .unwrap_or_default();
        for _ in 0..DRAIN_LIMIT {
            // A refused peer must not stop the polling timer for a sibling.
            // Skip only the failed exchange for this scan. Fail immediately
            // on a local scheduling/authority error.
            let before = scan.failed.len() + usize::from(scan.search_failed);
            let step = self.step_once(assistant, connections, &mut scan).await;
            let progress = match step {
                Err(why) if scan.failed.len() + usize::from(scan.search_failed) > before => {
                    scan.error = Some(why);
                    continue;
                }
                other => other?,
            };
            match progress {
                Progress::Advanced | Progress::Searched(_) | Progress::Running => (),
                Progress::WaitingForComputer if !scan.polled.is_empty() => {
                    return Ok(Progress::Running)
                }
                _ if scan.error.is_some() => return Err(scan.error.unwrap()),
                Progress::Idle if scan.skipped.values().any(|r| *r == Resolution::Ambiguous) => {
                    return Ok(Progress::Searched(Resolution::Ambiguous))
                }
                Progress::Idle if !scan.skipped.is_empty() => {
                    return Ok(Progress::Searched(Resolution::NoMatch))
                }
                other => return Ok(other),
            }
        }
        self.rotation.entry(assistant.to_owned()).or_default().scan = scan;
        Ok(Progress::Yielded)
    }

    /// One native scheduling step. Reconcile even when offline. Alternate
    /// discovery with bound work, so a failing search cannot starve a stop.
    /// Supply live transports oldest first, never a thread or a target.
    pub async fn step(
        &mut self,
        assistant: &str,
        connections: &[Connection],
    ) -> Result<Progress, String> {
        if let Some(cursor) = self.rotation.get_mut(assistant) {
            cursor.scan = Scan::default();
        }
        self.step_once(assistant, connections, &mut Scan::default())
            .await
    }

    async fn step_once(
        &mut self,
        assistant: &str,
        connections: &[Connection],
        scan: &mut Scan,
    ) -> Result<Progress, String> {
        let last = self.rotation.get(assistant).and_then(|r| r.last_search);
        let Schedule {
            mut waiting,
            search,
            deferred,
        } = self.local.access(|roster| {
            self.queue
                .schedule(roster, assistant, last, &mut scan.skipped)
        })?;
        if waiting.is_empty() && search.is_none() {
            self.rotation.remove(assistant);
            return Ok(if deferred {
                Progress::Deferred
            } else {
                Progress::Idle
            });
        }
        let cursor = self.rotation.entry(assistant.to_owned()).or_default();
        waiting.retain(|p| {
            let key = (p.ticket, p.stopping);
            !scan.polled.contains(&key) && !scan.failed.contains(&key)
        });
        let urgent = waiting
            .iter()
            .any(|p| p.stopping && connected(connections, &p.peer).is_some());
        if let Some(search) = search.filter(|_| !urgent && !scan.search_failed) {
            let peers = search
                .endpoints()
                .map(|peer| connected(connections, peer))
                .collect::<Option<Vec<_>>>();
            let has_work = waiting
                .iter()
                .any(|p| connected(connections, &p.peer).is_some());
            if let Some(peers) = peers.filter(|_| !cursor.prefer_work || !has_work) {
                let id = search.request();
                cursor.last_search = Some(id);
                cursor.prefer_work = true;
                // The roster bounds fanout. Never select from partial,
                // duplicate or stale responses, even if a peer times out.
                let results = futures::future::try_join_all(peers.into_iter().map(|peer| async {
                    match self.round_trip(peer, None, Some(&search)).await? {
                        ResultStep::Located(result) => Ok(result),
                        _ => Err(String::from("Expected an Alfred search response")),
                    }
                }))
                .await
                .inspect_err(|_| scan.search_failed = true)?;
                let result = self
                    .local
                    .access(|roster| self.queue.finish_search(roster, search, results))?;
                if result != Resolution::Assigned {
                    scan.skipped.insert(id, result);
                }
                return Ok(Progress::Searched(result));
            }
        }
        self.advance(assistant, waiting, connections, scan).await
    }

    async fn advance(
        &mut self,
        assistant: &str,
        mut waiting: Vec<Pending>,
        connections: &[Connection],
        scan: &mut Scan,
    ) -> Result<Progress, String> {
        let (ticket, stopping, connection) = {
            let cursor = self.rotation.entry(assistant.to_owned()).or_default();
            if let Some(index) = waiting
                .iter()
                .position(|p| Some(p.ticket) == cursor.last_ticket)
            {
                waiting.rotate_left(index + 1);
            }
            waiting.sort_by_key(|p| !p.stopping);
            let Some(next) = waiting
                .iter()
                .find_map(|p| connected(connections, &p.peer).map(|c| (p.ticket, p.stopping, c)))
            else {
                return Ok(Progress::WaitingForComputer);
            };
            cursor.last_ticket = Some(next.0);
            cursor.prefer_work = false;
            next
        };
        let step = self.round_trip(connection, Some(ticket), None).await;
        if matches!(step, Ok(ResultStep::Running)) {
            scan.polled.push((ticket, stopping));
            return Ok(Progress::Running);
        }
        if !matches!(step, Ok(ResultStep::Pending)) {
            self.local.access(|roster| {
                self.queue
                    .schedule(roster, assistant, None, &mut BTreeMap::new())
                    .map(|_| ())
            })?;
        }
        step.inspect_err(|_| scan.failed.push((ticket, stopping)))?;
        Ok(Progress::Advanced)
    }

    #[cfg(test)]
    pub(super) async fn exchange(
        &self,
        connection: Connection,
        ticket: Option<Ticket>,
    ) -> Result<ResultStep, String> {
        self.round_trip(connection, ticket, None).await
    }

    async fn round_trip(
        &self,
        connection: Connection,
        ticket: Option<Ticket>,
        search: Option<&Search>,
    ) -> Result<ResultStep, String> {
        timeout(WAIT, async {
            let (mut wire, link) = self.local.challenge_for(connection, Mode::Status).await?;
            let request = self
                .local
                .status(&mut wire, &link, |_, channel| match search {
                    Some(search) => self.queue.prepare_search(channel, search),
                    None => self.queue.prepare_dispatch(channel, ticket),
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
    host: &'a Arc<Host>,
    assistant: &'a str,
    service: Installation<'a>,
    key: Installation<'a>,
    first: bool,
    worker: Option<Worker<'a>>,
    admission: Admission,
}

impl<'a, F: FnMut(&mut Journal) -> Result<(), String>> Computer<'a, F> {
    /// Only the local installation can select first-join initialization.
    /// The worker and its boot identity survive every stream and reconnect.
    pub fn new(
        host: &'a Arc<Host>,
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
            admission: Admission::Signed,
        }
    }

    #[cfg(test)]
    pub(super) fn unsigned_fixture(mut self) -> Self {
        self.admission = Admission::UnsignedFixture;
        self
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

    /// Serve one authenticated connection for the lifetime of a native
    /// session. A refused or interrupted stream ends this pass. Keep the
    /// same worker for the next connection to preserve its boot identity.
    pub async fn serve_connection(&mut self, connection: Connection) -> Result<(), String> {
        loop {
            // The session owns idle time. Start the exchange deadline as
            // soon as a stream arrives, before reading any proof bytes.
            let wire = self
                .local
                .accept_for(connection.clone(), self.service, self.key, Mode::Status)
                .await?;
            timeout(WAIT, self.serve_on(wire, None))
                .await
                .map_err(|_| "Alfred status service timed out")??;
        }
    }

    pub async fn handle(&mut self, connection: Connection) -> Result<(), String> {
        self.serve(connection, None).await
    }

    pub(super) async fn serve(
        &mut self,
        connection: Connection,
        offer: Option<&str>,
    ) -> Result<(), String> {
        timeout(WAIT, async {
            let wire = self
                .local
                .accept_for(connection, self.service, self.key, Mode::Status)
                .await?;
            self.serve_on(wire, offer).await
        })
        .await
        .map_err(|_| "Alfred status service timed out")?
    }

    async fn serve_on(&mut self, wire: Wire, offer: Option<&str>) -> Result<(), String> {
        let _maintenance = self.host.maintenance.enter()?;
        let local = &self.local;
        let (mut wire, link) = local.answer_on(wire, self.service, self.key).await?;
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
                    self.admission,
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
    }
}
