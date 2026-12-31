//! Gated service. No renderer command. The native
//! owner supplies a fresh snapshot of its connections on reconnect, local
//! policy changes or a queue wake. A wake conveys no authority or payload.
use super::*;
use crate::alfred_link::reads;
use apex_host::one_alfred::handoff::{HomeChat, ReplyProvider, ReplyStep, MAX_CATCHUP_EXCHANGES};
use futures::future::join_all;
use std::{
    future::{poll_fn, Future},
    sync::Arc,
};
use tokio::sync::{watch, Notify};

/// Distinct from explicit migration. A background wake must never start a
/// handoff, send a sealed copy or install one, even after a restore.
pub const ALPN: &[u8] = b"apex-deck/alfred-queue/1";

/// A durable outbox change can wake the existing home connection. The empty
/// unidirectional stream conveys no content or authority. On failure the
/// source retains its signed note and the next connection drains it.
pub async fn wake_home(connection: &Connection, home: [u8; 32]) -> Result<(), String> {
    if connection.alpn() != ALPN || connection.remote_id().as_bytes() != &home {
        return Err("Expected the pinned Alfred queue".into());
    }
    timeout(WAIT, async {
        let mut signal = connection
            .open_uni()
            .await
            .map_err(|_| "Alfred queue closed")?;
        signal.finish().map_err(|_| "Alfred wake failed")?;
        match signal.stopped().await {
            Ok(None) => Ok(()),
            _ => Err("Alfred wake interrupted".into()),
        }
    })
    .await
    .map_err(|_| "Alfred wake timed out")?
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Transfer<'_, F> {
    /// Wait without a deadline while idle. Bound every proof and exchange.
    /// A refusal ends this connection's service. Reconnect under a new proof.
    pub async fn serve_queue(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
    ) -> Result<(), String> {
        let local = Local {
            store: self.store,
            uid: service.uid,
            folder: service.folder,
            roots: service.roots,
            site: service.site,
        };
        loop {
            let wire = local
                .accept_for(connection.clone(), service, key, Mode::Queue)
                .await?;
            let _maintenance = self.host.maintenance.enter()?;
            let (wire, link) = timeout(WAIT, local.answer_on(wire, service, key))
                .await
                .map_err(|_| "Alfred queue proof timed out")??;
            self.send_on(
                &local,
                wire,
                link,
                service,
                Request::Next { call_active: false },
                true,
            )
            .await?;
        }
    }
}

/// Local diagnostics only. Never send these to a connection or treat a
/// transport acknowledgement as proof of display.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Received(usize),
    Routing(status::Progress),
    Answered,
    Unconfirmed,
    Deferred,
    Delivered { readers: usize, rows: usize },
    TransferFailed,
    RoutingFailed,
    DeliveryFailed,
}

/// One immutable installation, home assistant and signed queue for the
/// service lifetime. No remote input supplies any of these fields.
pub struct Home<'a, F> {
    owner: HomeChat<'a, F>,
    id: &'a str,
    key: &'a SecretKey,
    queue: status::Home<'a, F>,
    stopped: Arc<Notify>,
}

/// Local-only handle. A stop commits through the existing signed-work
/// ledger even while the service is waiting on the computer or provider.
pub struct Stops<'a> {
    host: &'a Host,
    id: &'a str,
    queue: Arc<apex_host::one_alfred::status::Home<'a>>,
    stopped: Arc<Notify>,
}

impl Stops<'_> {
    pub fn cancel(&self, ticket: apex_host::one_alfred::status::Ticket) -> Result<(), String> {
        let _maintenance = self.host.maintenance.enter()?;
        self.queue.cancel(self.id, ticket)?;
        self.stopped.notify_one();
        Ok(())
    }
}

#[derive(Clone)]
struct Ready {
    links: Vec<Connection>,
    admit: bool,
    version: watch::Receiver<Vec<Connection>>,
}

type Feed = watch::Receiver<Vec<Connection>>;

/// Only a source queue or policy change invalidates a completed pull.
/// A native listener can refresh the other two protocols independently.
pub(in crate::alfred_link) struct Sessions {
    pub queues: Feed,
    pub workers: Option<Feed>,
    pub readers: Option<Feed>,
}

impl From<Feed> for Sessions {
    fn from(queues: Feed) -> Self {
        Self {
            queues,
            workers: None,
            readers: None,
        }
    }
}

async fn refresh(feed: &mut Option<Feed>) -> Result<(), watch::error::RecvError> {
    match feed {
        Some(feed) => feed.changed().await,
        None => std::future::pending().await,
    }
}

// A valid remote proof may arrive after the local installation lost trust.
// Recheck on every resume, including after waiting for stream credit. A
// refusal drops the in-flight wire, which resets any unfinished output.
async fn guarded<T>(
    live: &impl Fn() -> Result<(), String>,
    operation: impl Future<Output = T>,
) -> Result<T, String> {
    tokio::pin!(operation);
    poll_fn(|cx| {
        live()?;
        operation.as_mut().poll(cx).map(Ok)
    })
    .await
}

impl Ready {
    fn current(&self) -> bool {
        !self.version.has_changed().unwrap_or(true)
    }

    fn latest(&self, feed: &mut Option<Feed>) -> Vec<Connection> {
        match feed {
            Some(feed) => feed.borrow_and_update().clone(),
            None => self.links.clone(),
        }
    }
}

fn newest(links: &[Connection], alpn: &[u8], endpoint: Key) -> Option<Connection> {
    links
        .iter()
        .rev()
        .find(|c| {
            c.alpn() == alpn && c.remote_id().as_bytes() == &endpoint && c.close_reason().is_none()
        })
        .cloned()
}

impl<'a, F: FnMut(&mut Journal) -> Result<(), String>> Home<'a, F> {
    /// Only the installation owner supplies first on initial setup. Never
    /// infer first from an absent ledger, restart or reconnect.
    pub fn open(
        owner: HomeChat<'a, F>,
        id: &'a str,
        key: &'a SecretKey,
        first: bool,
    ) -> Result<Self, String> {
        let _maintenance = owner.home.maintenance.enter()?;
        let queue = status::Home::open(
            owner.home,
            owner.store,
            owner.uid,
            owner.folder,
            owner.roots,
            key,
            first,
        )?;
        Ok(Self {
            owner,
            id,
            key,
            queue,
            stopped: Arc::new(Notify::new()),
        })
    }

    pub fn stops(&self) -> Stops<'a> {
        Stops {
            host: self.owner.home,
            id: self.id,
            queue: self.queue.stops(),
            stopped: Arc::clone(&self.stopped),
        }
    }

    /// Start from the durable stores, including on an empty first snapshot.
    /// Hold no watch borrow or journal guard across a wait. Repeated wakes
    /// coalesce. Dropping the sender stops the service and retires only
    /// the abandoned claim, without dispatching another question.
    pub async fn run(
        &mut self,
        sessions: watch::Receiver<Vec<Connection>>,
        report: impl Fn(Event),
    ) -> Result<(), String> {
        self.run_with(
            sessions.into(),
            ReplyProvider::Direct,
            report,
            || Ok(()),
            |_| true,
        )
        .await
    }

    #[cfg(test)]
    pub(super) async fn run_fixture(
        &mut self,
        sessions: watch::Receiver<Vec<Connection>>,
        tools: &apex_host::personal_worker::WorkerTools,
        report: impl Fn(Event),
    ) -> Result<(), String> {
        self.run_with(
            sessions.into(),
            ReplyProvider::fixture(tools),
            report,
            || Ok(()),
            |_| true,
        )
        .await
    }

    pub(in crate::alfred_link) async fn run_with(
        &mut self,
        feeds: Sessions,
        provider: ReplyProvider,
        report: impl Fn(Event),
        live: impl Fn() -> Result<(), String>,
        synchronized: impl Fn(&[Connection]) -> bool,
    ) -> Result<(), String> {
        let Sessions {
            queues: mut sessions,
            mut workers,
            mut readers,
        } = feeds;
        let owner = &self.owner;
        let id = self.id;
        let key = self.key;
        let stopped = &self.stopped;
        let queue = &mut self.queue;
        owner.recover_interrupted(id)?;
        let (received, mut incoming) = watch::channel(None::<Ready>);
        let settled = incoming.clone();
        let mut work = incoming.clone();
        // Keep one pending publication across simultaneous pull, route and
        // reply changes. A second Notify permit can start a duplicate stream
        // before a newer wake or removal is processed.
        let (dirty, mut updates) = watch::channel(());
        // A later wake invalidates admission immediately, even if a slow
        // peer is still completing its previous exchange.
        let mut stop = sessions.clone();
        let result = {
            let ingress = async {
                loop {
                    let links = sessions.borrow_and_update().clone();
                    let admit = match guarded(&live, pull(owner, id, key, &links)).await? {
                        Ok(count) => {
                            report(Event::Received(count));
                            true
                        }
                        Err(_) => {
                            report(Event::TransferFailed);
                            false
                        }
                    };
                    // Loss of the local grant stops all services. Missing
                    // queues only block the release of model context.
                    live()?;
                    if !sessions.has_changed().unwrap_or(true) {
                        let admit = admit && synchronized(&links);
                        received.send_replace(Some(Ready {
                            links,
                            admit,
                            version: sessions.clone(),
                        }));
                        // Status proofs may be waiting on an offline peer.
                        // Readers and ordinary questions need only the pull.
                        dirty.send_replace(());
                    }
                    if sessions.changed().await.is_err() {
                        return Ok(());
                    }
                }
            };
            let routing = async {
                let mut running = false;
                loop {
                    tokio::select! {
                        result = incoming.changed() => if result.is_err() { return Ok(()); },
                        result = refresh(&mut workers) => if result.is_err() { return Ok(()); },
                        _ = stopped.notified() => (),
                        _ = tokio::time::sleep(std::time::Duration::from_secs(1)), if running => (),
                    }
                    running = false;
                    let Some(ready) = incoming.borrow_and_update().clone() else {
                        continue;
                    };
                    while ready.current() {
                        let Ok(_maintenance) = owner.home.maintenance.enter() else {
                            report(Event::RoutingFailed);
                            break;
                        };
                        let links = ready.latest(&mut workers);
                        let result = guarded(&live, queue.run_ready(id, &links)).await?;
                        live()?;
                        drop(_maintenance);
                        // Poll live turns again after one second. A new session
                        // or a local Stop can wake the same loop immediately.
                        running = matches!(result, Ok(status::Progress::Running));
                        let more = matches!(result, Ok(status::Progress::Yielded));
                        report(result.map(Event::Routing).unwrap_or(Event::RoutingFailed));
                        // A partial pass can already have committed answers.
                        if ready.current() {
                            dirty.send_replace(());
                        }
                        if !more || incoming.has_changed().unwrap_or(true) {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                }
            };
            let answering = async {
                while work.changed().await.is_ok() {
                    let Some(ready) = work.borrow_and_update().clone() else {
                        continue;
                    };
                    if ready.admit {
                        for n in 0..MAX_CATCHUP_EXCHANGES {
                            if !ready.current() {
                                break;
                            }
                            live()?;
                            let may_reply = || {
                                settled.borrow().as_ref().is_some_and(|r| {
                                    r.admit
                                        && r.current()
                                        && synchronized(&r.links)
                                        && live().is_ok()
                                })
                            };
                            let step = owner.advance(id, &provider, may_reply).await;
                            live()?;
                            match step {
                                Ok(ReplyStep::Published(_)) => report(Event::Answered),
                                Ok(ReplyStep::Unconfirmed) => report(Event::Unconfirmed),
                                Ok(ReplyStep::ProviderFailed) => {
                                    report(Event::Unconfirmed);
                                    dirty.send_replace(());
                                    break;
                                }
                                Ok(ReplyStep::Idle) => break,
                                Err(_) => {
                                    report(Event::Deferred);
                                    break;
                                }
                            }
                            dirty.send_replace(());
                            if (n + 1) % DRAIN_LIMIT == 0 {
                                tokio::task::yield_now().await;
                            }
                        }
                    }
                }
                Ok(())
            };
            // One publisher per home. A slow model must never delay the
            // initial catch-up or a durable result from another computer.
            let delivery = async {
                loop {
                    tokio::select! {
                        result = updates.changed() => if result.is_err() { return Ok(()); },
                        result = refresh(&mut readers) => if result.is_err() { return Ok(()); },
                    }
                    updates.borrow_and_update();
                    let ready = settled.borrow().clone();
                    if let Some(ready) = ready.filter(Ready::current) {
                        let links = ready.latest(&mut readers);
                        guarded(&live, publish(owner, id, &links, &report)).await?;
                        live()?;
                    }
                }
            };
            tokio::select! {
                biased;
                _ = async { while stop.changed().await.is_ok() {} } => Ok(()),
                result = ingress => result,
                result = routing => result,
                result = answering => result,
                result = delivery => result,
            }
        };
        owner.recover_interrupted(id)?;
        result
    }
}

fn local<'a, F>(owner: &'a HomeChat<'_, F>) -> Local<'a, F> {
    Local {
        store: owner.store,
        uid: owner.uid,
        folder: owner.folder,
        roots: owner.roots,
        site: Site::Home,
    }
}

async fn pull<F: FnMut(&mut Journal) -> Result<(), String>>(
    owner: &HomeChat<'_, F>,
    id: &str,
    key: &SecretKey,
    links: &[Connection],
) -> Result<usize, String> {
    let _maintenance = owner.home.maintenance.enter()?;
    let paths = local(owner).access(|r| Handoff::joined_sources(owner.home, id, r))?;
    let peers = paths.iter().filter_map(|(endpoint, path)| {
        let connection = newest(links, ALPN, *endpoint)?;
        Some(async move {
            let transfer = Transfer {
                store: owner.store,
                host: owner.home,
                path,
            };
            let mut total = 0;
            // Even a full signed outbox needs one more stream to prove idle.
            // Bound replay traffic from a peer that never supplies idle FIN.
            while total <= MAX_CATCHUP_EXCHANGES {
                let n = batch(|| {
                    transfer.receive_one(
                        connection.clone(),
                        owner.uid,
                        owner.folder,
                        owner.roots,
                        key,
                        Receive::Queue,
                    )
                })
                .await?;
                total += n;
                if n < DRAIN_LIMIT {
                    return Ok::<_, String>(total);
                }
                tokio::task::yield_now().await;
            }
            Err("Alfred queue needs a later wake".into())
        })
    });
    // Never cancel a sibling's memory withdrawal on an unrelated refusal.
    join_all(peers).await.into_iter().sum()
}

async fn publish<F: FnMut(&mut Journal) -> Result<(), String>>(
    owner: &HomeChat<'_, F>,
    id: &str,
    links: &[Connection],
    report: &impl Fn(Event),
) {
    let Ok(_maintenance) = owner.home.maintenance.enter() else {
        report(Event::DeliveryFailed);
        return;
    };
    let hub = reads::Home {
        store: owner.store,
        uid: owner.uid,
        folder: owner.folder,
        roots: owner.roots,
    };
    let peers = local(owner).access(|r| Handoff::joined_sources(owner.home, id, r));
    let Ok(peers) = peers else {
        report(Event::DeliveryFailed);
        return;
    };
    let deliveries = peers
        .keys()
        .copied()
        .chain([owner.roots.phone_endpoint])
        .filter_map(|endpoint| newest(links, reads::ALPN, endpoint))
        .map(|connection| hub.deliver_catchup(connection, owner.home, id));
    let mut readers = 0;
    let mut rows = 0;
    for result in join_all(deliveries).await {
        match result {
            Ok(n) => {
                readers += 1;
                rows += n;
            }
            Err(_) => report(Event::DeliveryFailed),
        }
    }
    report(Event::Delivered { readers, rows });
}
