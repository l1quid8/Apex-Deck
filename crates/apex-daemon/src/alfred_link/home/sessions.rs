//! Native home lifetime after SSH adoption and a committed handoff.
//! Only the owner of the running daemon can supply the pinned installation,
//! protected journal, selected assistant and initial ledger decision.
//! A client cannot start this service, select a route or trigger migration.
use super::{recover, router::Registration, Key, Roots};
use crate::{
    alfred_link::{
        reads,
        transfer::{service, status},
        WAIT,
    },
    devices::now_ms,
    protocol::Daemon,
    remote::close,
};
use apex_host::{
    lock::DataLock,
    one_alfred::handoff::{Handoff, HomeChat, ReplyProvider},
};
use apex_provenance::{
    alfred_membership::roster::{enrollment::Store, Head, Site},
    Journal,
};
use futures::{future::BoxFuture, stream::FuturesUnordered, FutureExt, StreamExt};
use iroh::{endpoint::Connection, Endpoint};
use std::{collections::BTreeSet, time::Duration};
use tokio::{
    sync::{broadcast, watch, Mutex},
    time::{interval, timeout, MissedTickBehavior},
};

const ENDED: &str = "The verified Alfred home session ended";
mod changes;
pub use changes::notify_home;

type LiveGrant<'a> = &'a dyn Fn(&Endpoint, &apex_provenance::Signed) -> Result<(), String>;

/// Installation inputs only. No serialized form, command, environment
/// override or endpoint fallback. The caller owns the store across restarts.
pub struct Joined<'a, F> {
    pub daemon: &'a Daemon,
    pub owner: &'a DataLock,
    pub store: &'a Mutex<Store<F>>,
    pub uid: u32,
    pub roots: Roots,
    pub pinned_ssh: Key,
    pub assistant: &'a str,
    pub(in crate::alfred_link) grant: LiveGrant<'a>,
}

#[derive(PartialEq, Eq)]
struct Membership {
    head: Head,
    sources: BTreeSet<Key>,
}

impl Membership {
    fn allows(&self, link: &Connection, phone: Key) -> bool {
        let peer = link.remote_id();
        let source = self.sources.contains(peer.as_bytes());
        link.close_reason().is_none()
            && match link.alpn() {
                service::ALPN | status::ALPN => source,
                reads::ALPN => source || peer.as_bytes() == &phone,
                _ => false,
            }
    }

    // A missing queue could be holding a memory withdrawal. Status and
    // catch-up can continue, but never release a prompt on a partial pull.
    fn synchronized(&self, links: &[Connection]) -> bool {
        self.sources.iter().all(|peer| {
            links.iter().any(|link| {
                link.alpn() == service::ALPN
                    && link.remote_id().as_bytes() == peer
                    && link.close_reason().is_none()
            })
        })
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Joined<'_, F> {
    pub(super) fn check(&self, endpoint: &Endpoint) -> Result<(), String> {
        if endpoint.is_closed()
            || !self.owner.covers(&self.daemon.data)
            || !self.daemon.uses_linux_device_policy()
        {
            return Err(ENDED.into());
        }
        // The historical receipt is not authority. Check both signatures
        // against the independent pins and today's paired phone revision.
        let receipt = recover(
            &self.daemon.devices,
            endpoint.secret_key(),
            self.roots,
            self.pinned_ssh,
        )?;
        (self.grant)(endpoint, &receipt)
    }

    fn membership(&self, folder: &str) -> Result<Membership, String> {
        let _permit = self.daemon.host.maintenance.enter()?;
        self.store
            .try_lock()
            .map_err(|_| "Alfred journal busy")?
            .with_replica(self.uid, folder, self.roots, Site::Home, |r| {
                if r.current_until(now_ms())?.is_none() {
                    return Err(ENDED.into());
                }
                let sources = Handoff::joined_sources(&self.daemon.host, self.assistant, r)?;
                if sources.is_empty() {
                    return Err("No committed Alfred handoff".into());
                }
                Ok(Membership {
                    head: r.head(),
                    sources: sources.into_keys().collect(),
                })
            })
    }

    /// The local owner sends a wake after policy or membership changes and
    /// drops the sender to stop. Only initial provisioning can set first.
    pub async fn run(
        &self,
        first: bool,
        updates: watch::Receiver<()>,
        report: impl Fn(service::Event),
    ) -> Result<(), String> {
        self.serve(first, updates, report, ReplyProvider::Direct)
            .await
    }

    pub(in crate::alfred_link) async fn serve(
        &self,
        first: bool,
        mut updates: watch::Receiver<()>,
        report: impl Fn(service::Event),
        provider: ReplyProvider,
    ) -> Result<(), String> {
        let daemon = self.daemon;
        let folder = daemon.data.to_str().ok_or(ENDED)?;
        let mut revoked = daemon.devices.subscribe();
        daemon.require_confinement().await?;
        updates.has_changed().map_err(|_| ENDED)?;
        let endpoint = daemon
            .remote
            .with_alfred(|endpoint, _| {
                self.check(endpoint)?;
                self.membership(folder)?;
                Ok::<_, String>(endpoint.clone())
            })
            .await
            .ok_or(ENDED)??;
        let chat = HomeChat {
            home: &daemon.host,
            store: self.store,
            uid: self.uid,
            folder,
            roots: self.roots,
        };
        let mut service = service::Home::open(chat, self.assistant, endpoint.secret_key(), first)?;
        // Never advertise the data protocols until the existing work ledger
        // has opened. The endpoint can be replaced even under the same ID.
        let (membership, mut registration) = daemon
            .remote
            .with_alfred(|current, router| {
                updates.has_changed().map_err(|_| ENDED)?;
                if !std::ptr::eq(current.secret_key(), endpoint.secret_key()) {
                    return Err(ENDED.into());
                }
                self.check(current)?;
                let members = self.membership(folder)?;
                Ok::<_, String>((members, router.register(current, true)?))
            })
            .await
            .ok_or(ENDED)??;
        let (queues, queue_feed) = watch::channel(Vec::new());
        let (workers, worker_feed) = watch::channel(Vec::new());
        let (readers, reader_feed) = watch::channel(Vec::new());
        let sessions = service::Sessions {
            queues: queue_feed,
            workers: Some(worker_feed),
            readers: Some(reader_feed),
        };
        let publish = [
            (service::ALPN, queues),
            (status::ALPN, workers),
            (reads::ALPN, readers),
        ];
        let mut links = Links::default();
        let lease = updates.clone();
        let live = || {
            lease.has_changed().map_err(|_| ENDED)?;
            self.check(&endpoint)
        };
        let mut runner = Box::pin(service.run_with(sessions, provider, report, live, |links| {
            membership.synchronized(links)
        }));
        let result = tokio::select! {
            biased;
            ended = self.listen(&endpoint, &membership, &mut registration, &mut links,
                &mut revoked, &mut updates, &publish) => ended,
            result = &mut runner => return result,
        };
        // An empty connection list is still a wake. Close admission instead
        // and allow the service to retire a dispatched claim exactly once.
        drop(registration);
        drop(links);
        drop(publish);
        runner.await?;
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn listen(
        &self,
        endpoint: &Endpoint,
        membership: &Membership,
        registration: &mut Registration,
        links: &mut Links,
        revoked: &mut broadcast::Receiver<String>,
        updates: &mut watch::Receiver<()>,
        publish: &[(&[u8], watch::Sender<Vec<Connection>>)],
    ) -> Result<(), String> {
        let phone = self.roots.phone_endpoint;
        let phone_id = phone.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let folder = self.daemon.data.to_str().ok_or(ENDED)?;
        let mut changes = changes::Inbox::default();
        let mut audit = interval(Duration::from_secs(2));
        audit.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let wake = tokio::select! {
                biased;
                _ = endpoint.closed() => return Err(ENDED.into()),
                notice = revoked.recv() => match notice {
                    Ok(id) if id != phone_id => continue,
                    _ => return Err(ENDED.into()),
                },
                changed = updates.changed() => {
                    if changed.is_err() { return Ok(()); }
                    Some(service::ALPN)
                },
                _ = audit.tick() => None,
                Some(change) = changes.next(), if !changes.is_empty() => {
                    self.check(endpoint)?;
                    self.apply_change(change, folder)?;
                    None
                },
                Some(event) = links.events.next(), if !links.events.is_empty() => {
                    let Some(protocol) = links.handle(event) else { continue; };
                    Some(protocol)
                },
                incoming = registration.pending.recv() => {
                    let link = incoming.ok_or(ENDED)?;
                    if link.alpn() == crate::alfred_link::ALPN {
                        let peer = *link.remote_id().as_bytes();
                        if peer == phone || membership.sources.contains(&peer) {
                            changes.accept(link);
                        } else {
                            link.close(close::NOT_PAIRED.into(), b"");
                        }
                        continue;
                    }
                    if !membership.allows(&link, phone) {
                        link.close(close::NOT_PAIRED.into(), b"");
                        continue;
                    }
                    let protocol = protocol(&link);
                    links.insert(link);
                    Some(protocol)
                },
            };
            self.check(endpoint)?;
            if self.membership(folder)? != *membership {
                return Err(ENDED.into());
            }
            if let Some(protocol) = wake {
                if let Some((_, sender)) = publish.iter().find(|(p, _)| *p == protocol) {
                    sender.send_replace(
                        links
                            .active
                            .iter()
                            .filter(|l| l.alpn() == protocol)
                            .cloned()
                            .collect(),
                    );
                }
            }
        }
    }
}

// Called only for links admitted by Membership::allows.
fn protocol(link: &Connection) -> &'static [u8] {
    match link.alpn() {
        status::ALPN => status::ALPN,
        reads::ALPN => reads::ALPN,
        _ => service::ALPN,
    }
}

#[derive(Default)]
struct Links {
    active: Vec<Connection>,
    events: FuturesUnordered<BoxFuture<'static, (usize, bool)>>,
}

impl Links {
    fn watch(&self, link: Connection) {
        self.events.push(async move {
            let wake = if link.alpn() == service::ALPN {
                match link.accept_uni().await {
                    Ok(mut signal) => matches!(
                        timeout(WAIT, signal.read_to_end(0)).await, Ok(Ok(bytes)) if bytes.is_empty()
                    ),
                    Err(_) => false,
                }
            } else {
                link.closed().await;
                false
            };
            (link.stable_id(), wake)
        }.boxed());
    }

    fn insert(&mut self, link: Connection) {
        self.active.retain(|old| {
            if old.remote_id() == link.remote_id() && old.alpn() == link.alpn() {
                old.close(close::BYE.into(), b"replaced");
                false
            } else {
                true
            }
        });
        self.watch(link.clone());
        self.active.push(link);
    }

    fn handle(&mut self, (id, wake): (usize, bool)) -> Option<&'static [u8]> {
        let index = self.active.iter().position(|link| link.stable_id() == id)?;
        let protocol = protocol(&self.active[index]);
        if wake && self.active[index].close_reason().is_none() {
            self.watch(self.active[index].clone());
        } else {
            self.active.remove(index).close(close::BYE.into(), b"");
        }
        Some(protocol)
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        for link in &self.active {
            link.close(close::REVOKED.into(), b"");
        }
    }
}
