//! The phone can deliver a signed successor or a complete renewal after
//! adoption. A joined computer can relay a signed suspension even after
//! destroying its local link key. No incoming field supplies trust roots.
use super::*;
use crate::alfred_link::{Channel, Frame, ALPN};
use apex_provenance::alfred_membership::roster::Applied;
use iroh::endpoint::ConnectionError;

// Transport completion only. A local Off remains pending until the phone's
// actual signed removal is received. No close code can stand in for it.
const SAVED: u32 = 41;

pub async fn notify_home(connection: Connection, home: Key, frame: Frame) -> Result<(), String> {
    if !matches!(
        frame,
        Frame::Update(_) | Frame::Suspend(_) | Frame::Renew(_)
    ) {
        return Err("Expected a signed Alfred list change".into());
    }
    let mut channel = Channel::connect(connection.clone(), home).await?;
    channel.send(frame).await?;
    match timeout(WAIT, connection.closed()).await {
        Ok(ConnectionError::ApplicationClosed(c))
            if c.error_code.into_inner() == u64::from(SAVED) =>
        {
            Ok(())
        }
        _ => Err("Alfred list delivery was not confirmed".into()),
    }
}

pub(super) struct Change {
    connection: Connection,
    frame: Option<Frame>,
}

impl Drop for Change {
    fn drop(&mut self) {
        if self.connection.close_reason().is_none() {
            self.connection.close(close::NOT_PAIRED.into(), b"");
        }
    }
}

// One ten-second read per pinned peer. Never wait for a frame in the loop
// that observes revocations or drives the data connections.
#[derive(Default)]
pub(super) struct Inbox {
    peers: BTreeSet<Key>,
    waiting: FuturesUnordered<BoxFuture<'static, Change>>,
}

impl Inbox {
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    fn admit(&mut self, link: Connection, phone: Key, computers: &BTreeSet<Key>) {
        let peer = *link.remote_id().as_bytes();
        if link.alpn() == ALPN && (peer == phone || computers.contains(&peer)) {
            self.accept(link);
        } else {
            link.close(close::NOT_PAIRED.into(), b"");
        }
    }

    pub(super) fn accept(&mut self, connection: Connection) {
        let peer = *connection.remote_id().as_bytes();
        if !self.peers.insert(peer) {
            connection.close(close::BYE.into(), b"busy");
            return;
        }
        let mut change = Change {
            connection,
            frame: None,
        };
        self.waiting.push(
            async move {
                change.frame = timeout(WAIT, async {
                    Channel::accept(change.connection.clone(), peer)
                        .await?
                        .receive()
                        .await
                })
                .await
                .ok()
                .and_then(Result::ok);
                change
            }
            .boxed(),
        );
    }

    pub(super) async fn next(&mut self) -> Option<Change> {
        let change = self.waiting.next().await?;
        self.peers.remove(change.connection.remote_id().as_bytes());
        Some(change)
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Joined<'_, F> {
    fn suspension_peers(&self, folder: &str) -> Result<BTreeSet<Key>, String> {
        let _permit = self.daemon.host.maintenance.enter()?;
        self.store
            .try_lock()
            .map_err(|_| "Alfred journal busy")?
            .with_replica(self.uid, folder, self.roots, Site::Home, |r| {
                Ok(r.suspension_peers())
            })
    }

    // Only a verified, durably saved renewal may end startup synchronization.
    pub(super) fn apply_change(
        &self,
        mut incoming: Change,
        folder: &str,
    ) -> Result<Option<u64>, String> {
        let Some(frame) = incoming.frame.take() else {
            return Ok(None);
        };
        let issued = match &frame {
            Frame::Renew(renewal) => Some(renewal.issued),
            _ => None,
        };
        let peer = *incoming.connection.remote_id().as_bytes();
        let from_phone = peer == self.roots.phone_endpoint;
        let _permit = self.daemon.host.maintenance.enter()?;
        // Preserve a signed conflict, even though that delivery must fail.
        // The outer result includes any persistence failure. An invalid or
        // stale frame cannot end an unrelated device's valid session.
        let accepted = self
            .store
            .try_lock()
            .map_err(|_| "Alfred journal busy")?
            .with_replica(self.uid, folder, self.roots, Site::Home, |r| {
                Ok(match frame {
                    Frame::Update(change) if from_phone => matches!(
                        r.apply(*change, now_ms()),
                        Ok(Applied::Changed | Applied::Duplicate)
                    ),
                    Frame::Renew(renewal) if from_phone => r.renew(renewal, now_ms()).is_ok(),
                    // The phone may have removed this relay during the read.
                    Frame::Suspend(notice)
                        if from_phone || r.suspension_peers().contains(&peer) =>
                    {
                        r.observe(*notice).is_ok()
                    }
                    _ => false,
                })
            })?;
        if accepted {
            incoming.connection.close(SAVED.into(), b"");
            return Ok(issued);
        }
        Ok(None)
    }

    /// An adopted home can receive its first signed list, or catch up after
    /// removal or expiry, before any data protocol or job ledger is opened.
    /// Only the pinned phone can update or renew. Listed computers can
    /// still deliver signed suspensions while data access is closed.
    pub async fn synchronize(&self, active: watch::Receiver<()>) -> Result<(), String> {
        self.synchronize_until(active, u64::MAX).await.map(|_| ())
    }

    pub(in crate::alfred_link::home) async fn synchronize_until(
        &self,
        mut active: watch::Receiver<()>,
        after: u64,
    ) -> Result<bool, String> {
        let daemon = self.daemon;
        let mut revoked = daemon.devices.subscribe();
        let folder = daemon.data.to_str().ok_or(ENDED)?;
        daemon.require_confinement().await?;
        active.has_changed().map_err(|_| ENDED)?;
        let (endpoint, router, mut registration) = daemon
            .remote
            .with_alfred(|endpoint, router| {
                self.check(endpoint)?;
                Ok::<_, String>((
                    endpoint.clone(),
                    router.clone(),
                    router.register(endpoint, false)?,
                ))
            })
            .await
            .ok_or(ENDED)??;
        let phone = self.roots.phone_endpoint;
        let mut computers = self.suspension_peers(folder)?;
        let mut renewed = false;
        let mut changes = Inbox::default();
        let mut audit = interval(Duration::from_secs(2));
        audit.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = endpoint.closed() => return Err(ENDED.into()),
                notice = revoked.recv() => {
                    if notice.is_err() { return Err(ENDED.into()); }
                    self.check(&endpoint)?;
                },
                changed = active.changed() => {
                    if changed.is_err() { return Ok(false); }
                    self.check(&endpoint)?;
                    computers = self.suspension_peers(folder)?;
                },
                _ = audit.tick() => self.check(&endpoint)?,
                Some(change) = changes.next(), if !changes.is_empty() => {
                    self.check(&endpoint)?;
                    let update = change.connection.remote_id().as_bytes() == &phone
                        && matches!(change.frame, Some(Frame::Update(_)));
                    renewed |= self.apply_change(change, folder)?.is_some_and(|issued| issued > after);
                    if update {
                        computers = self.suspension_peers(folder)?;
                    }
                    // A complete renewal can race an earlier Off whose bytes
                    // are still arriving. Finish every admitted read first.
                    if !renewed || !changes.is_empty() {
                        continue;
                    }
                    self.check(&endpoint)?;
                    if self.membership(folder).is_err() {
                        renewed = false;
                        continue;
                    }
                    // Seal the queue before leaving recovery. A connection
                    // already routed here must not be lost on registration drop.
                    registration.pending.close();
                    while let Some(link) = registration.pending.recv().await {
                        changes.admit(link, phone, &computers);
                    }
                    if changes.is_empty() {
                        return Ok(true);
                    }
                    drop(registration);
                    registration = router.register(&endpoint, false)?;
                },
                incoming = registration.pending.recv() => {
                    changes.admit(incoming.ok_or(ENDED)?, phone, &computers);
                },
            }
        }
    }
}
