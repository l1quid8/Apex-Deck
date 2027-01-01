//! Staged native handoff. Each end selects its own Host, route and protected
//! installation. No production listener, Deck request or generic signing API.
use super::WAIT;
use crate::devices::now_ms;
use apex_host::{
    one_alfred::handoff::{Channel, Handoff, MAX_PACKET, MAX_PROOF},
    Host,
};
use apex_provenance::{
    alfred_membership::roster::{
        enrollment::{Installation, Store},
        Link, Replica, Roots, Site,
    },
    sign, Journal, Signed,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use iroh::{endpoint::Connection, SecretKey};
use tokio::{sync::Mutex, time::timeout};

pub mod service;
pub mod status;
mod wire;
use wire::{frame, write, Mode, Wire};

pub const ALPN: &[u8] = b"apex-deck/alfred-transfer/1";
const READY: &[u8; 1] = b"1";
type Key = [u8; 32];

pub struct Transfer<'a, F> {
    pub store: &'a Mutex<Store<F>>,
    pub host: &'a Host,
    pub path: &'a Handoff,
}

pub enum Request {
    Next { call_active: bool },
    Reconcile,
}

/// Both peers stop after this many transfers, even if more arrive meanwhile.
pub const DRAIN_LIMIT: usize = 8;

async fn batch<F: std::future::Future<Output = Result<bool, String>>>(
    mut next: impl FnMut() -> F,
) -> Result<usize, String> {
    for count in 0..DRAIN_LIMIT {
        if !next().await? {
            return Ok(count);
        }
    }
    Ok(DRAIN_LIMIT)
}

struct Local<'a, F> {
    store: &'a Mutex<Store<F>>,
    uid: u32,
    folder: &'a str,
    roots: Roots,
    site: Site,
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Local<'_, F> {
    fn access<T>(
        &self,
        check: impl FnOnce(&mut Replica<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.store
            .try_lock()
            .map_err(|_| "Alfred membership is busy")?
            .with_replica(self.uid, self.folder, self.roots, self.site, check)
    }

    fn linked<T>(
        &self,
        wire: &mut Wire,
        link: &Link,
        action: impl FnOnce(&mut Wire, &mut Channel<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.access(|roster| {
            let (peer, binding) = wire.evidence()?;
            roster.check_link(link, peer, binding, now_ms())?;
            let channel = Channel::linked(roster, link, peer, binding);
            let mut channel = if wire.queued() {
                channel.queued()
            } else {
                channel
            };
            action(wire, &mut channel)
        })
    }

    #[cfg(test)]
    async fn challenge(&self, connection: Connection) -> Result<(Wire, Link), String> {
        self.challenge_for(connection, Mode::Transfer).await
    }

    async fn challenge_for(
        &self,
        connection: Connection,
        mode: Mode,
    ) -> Result<(Wire, Link), String> {
        let mut wire = Wire::open(connection, true, mode).await?;
        let (peer, binding) = wire.evidence()?;
        let (pending, head) =
            self.access(|roster| Ok((roster.start_link(peer, binding, now_ms())?, roster.head())))?;
        let challenge = frame(pending.challenge())?;
        write(|cx, offset| {
            self.access(|roster| {
                if roster.current_until(now_ms())?.is_none()
                    || roster.head() != head
                    || wire.evidence()? != (peer, binding)
                {
                    return Err("Alfred membership changed during the challenge".into());
                }
                wire.poll(cx, offset, &challenge, false)
            })
        })
        .await?;
        let answer = wire.proof().await?;
        let link = self.access(|roster| roster.finish_link(pending, answer, now_ms()))?;
        write(|cx, offset| {
            self.linked(&mut wire, &link, |wire, _| {
                wire.poll(cx, offset, READY, false)
            })
        })
        .await?;
        Ok((wire, link))
    }

    async fn answer(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
    ) -> Result<(Wire, Link), String> {
        let wire = self
            .accept_for(connection, service, key, Mode::Transfer)
            .await?;
        self.answer_on(wire, service, key).await
    }

    async fn accept_for(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
        mode: Mode,
    ) -> Result<Wire, String> {
        if !matches!(service.site, Site::Computer(_))
            || connection.remote_id().as_bytes() != &service.roots.home
            || key.uid != service.uid
            || key.folder != service.folder
            || key.site != service.site
            || key.roots.alfred != service.roots.alfred
            || key.roots.home != service.roots.home
            || key.roots.phone != service.roots.phone
            || key.roots.phone_endpoint != service.roots.phone_endpoint
        {
            return Err("Expected one Alfred installation and its pinned home".into());
        }
        Wire::open(connection, false, mode).await
    }

    async fn answer_on(
        &self,
        mut wire: Wire,
        service: Installation<'_>,
        key: Installation<'_>,
    ) -> Result<(Wire, Link), String> {
        let challenge = wire.proof().await?;
        let (answer, link) = self.access(|roster| {
            let (peer, binding) = wire.evidence()?;
            roster.answer_link(
                peer,
                binding,
                &challenge,
                service.signer,
                key.signer,
                now_ms(),
            )
        })?;
        let answer = frame(&answer)?;
        write(|cx, offset| {
            self.linked(&mut wire, &link, |wire, _| {
                wire.poll(cx, offset, &answer, false)
            })
        })
        .await?;
        let mut accepted = [0; 1];
        wire.input
            .read_exact(&mut accepted)
            .await
            .map_err(|_| "Alfred link refused")?;
        if &accepted != READY {
            return Err("Expected Alfred link confirmation".into());
        }
        Ok((wire, link))
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Transfer<'_, F> {
    /// Retryable cleanup after an earlier, committed Off. Remains usable
    /// offline after the installation's private link key has been retired.
    pub fn retire_outbox(
        &self,
        uid: u32,
        folder: &str,
        roots: Roots,
        site: Site,
    ) -> Result<usize, String> {
        Local {
            store: self.store,
            uid,
            folder,
            roots,
            site,
        }
        .access(|computer| self.path.retire_outbox(self.host, computer))
    }

    /// Like Next, the first stream can start the handoff.
    /// Each subsequent stream proves both peers again and asks the Host for
    /// the next move. Never manufacture a Send or retry a failed stream here.
    pub async fn drain(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
        call_active: bool,
    ) -> Result<usize, String> {
        batch(|| {
            self.send_one(
                connection.clone(),
                service,
                key,
                Request::Next { call_active },
                true,
            )
        })
        .await
    }

    /// One final copy, queued quote or recovery check. A successful recovery
    /// can retire a stale copy. Only the Host decides when ownership moved.
    pub async fn send(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
        request: Request,
    ) -> Result<(), String> {
        self.send_one(connection, service, key, request, false)
            .await
            .map(|_| ())
    }

    async fn send_one(
        &self,
        connection: Connection,
        service: Installation<'_>,
        key: Installation<'_>,
        request: Request,
        allow_idle: bool,
    ) -> Result<bool, String> {
        let local = Local {
            store: self.store,
            uid: service.uid,
            folder: service.folder,
            roots: service.roots,
            site: service.site,
        };
        let (wire, link) = timeout(WAIT, local.answer(connection, service, key))
            .await
            .map_err(|_| "Alfred transfer proof timed out")??;
        self.send_on(&local, wire, link, service, request, allow_idle)
            .await
    }

    async fn send_on(
        &self,
        local: &Local<'_, F>,
        mut wire: Wire,
        link: Link,
        service: Installation<'_>,
        request: Request,
        allow_idle: bool,
    ) -> Result<bool, String> {
        let prepared = local.linked(&mut wire, &link, |_, channel| {
            let certify = |doc: &_| sign(service.signer, doc);
            match request {
                Request::Next { call_active } => {
                    self.path
                        .prepare_next(self.host, call_active, channel, certify)
                }
                Request::Reconcile => self
                    .path
                    .prepare_reconcile(self.host, channel, certify)
                    .map(Some),
            }
        })?;
        if prepared.is_none() && !allow_idle {
            return Err("No pending Alfred transfer".into());
        }
        // In batch mode only, an empty FIN in both directions ends the
        // pass. It cannot confirm a packet or advance a Host cursor.
        timeout(
            WAIT,
            write(|cx, offset| {
                local.linked(&mut wire, &link, |wire, channel| {
                    let Some(prepared) = &prepared else {
                        return wire.poll(cx, offset, &[], true);
                    };
                    prepared.with_current(self.host, channel, |bytes| {
                        wire.poll(cx, offset, bytes, true)
                    })
                })
            }),
        )
        .await
        .map_err(|_| "Alfred transfer timed out")??;
        let receipt = timeout(WAIT, wire.input.read_to_end(MAX_PROOF))
            .await
            .map_err(|_| "Alfred receipt timed out")?
            .map_err(|_| "Incomplete Alfred receipt")?;
        local.linked(&mut wire, &link, |_, channel| match &prepared {
            Some(item) => item.confirm(self.path, self.host, &receipt, channel),
            None if receipt.is_empty() => Ok(()),
            None => Err("Unexpected receipt for an idle Alfred transfer".into()),
        })?;
        wire.complete = true;
        Ok(prepared.is_some())
    }

    /// Pair with drain on the same connection. The count includes only
    /// committed transfers. An idle stream never enters the Host.
    pub async fn receive_batch(
        &self,
        connection: Connection,
        uid: u32,
        folder: &str,
        roots: Roots,
        key: &SecretKey,
    ) -> Result<usize, String> {
        batch(|| self.receive_one(connection.clone(), uid, folder, roots, key, Receive::Batch))
            .await
    }

    /// Require FIN before decoding the copy. Host commits the exact signed
    /// content before invoking the home key on its closed receipt document.
    pub async fn receive(
        &self,
        connection: Connection,
        uid: u32,
        folder: &str,
        roots: Roots,
        key: &SecretKey,
    ) -> Result<(), String> {
        self.receive_one(connection, uid, folder, roots, key, Receive::Single)
            .await
            .map(|_| ())
    }

    async fn receive_one(
        &self,
        connection: Connection,
        uid: u32,
        folder: &str,
        roots: Roots,
        key: &SecretKey,
        mode: Receive,
    ) -> Result<bool, String> {
        if key.public().as_bytes() != &roots.home {
            return Err("Changed Alfred home identity".into());
        }
        let local = Local {
            store: self.store,
            uid,
            folder,
            roots,
            site: Site::Home,
        };
        let protocol = match mode {
            Receive::Queue => Mode::Queue,
            Receive::Single | Receive::Batch => Mode::Transfer,
        };
        let (mut wire, link) = timeout(WAIT, local.challenge_for(connection, protocol))
            .await
            .map_err(|_| "Alfred transfer proof timed out")??;
        let bytes = timeout(WAIT, wire.input.read_to_end(MAX_PACKET))
            .await
            .map_err(|_| "Alfred transfer timed out")?
            .map_err(|_| "Incomplete Alfred transfer")?;
        let idle = !matches!(mode, Receive::Single) && bytes.is_empty();
        let receipt = local.linked(&mut wire, &link, |_, channel| {
            if idle {
                return Ok(Vec::new());
            }
            self.path.receive(self.host, &bytes, channel, |doc| {
                let payload = serde_json::to_string(doc).map_err(|_| "Invalid Alfred receipt")?;
                let signature = STANDARD.encode(key.sign(payload.as_bytes()).to_bytes());
                Ok(Signed { payload, signature })
            })
        })?;
        timeout(
            WAIT,
            write(|cx, offset| {
                local.linked(&mut wire, &link, |wire, _| {
                    wire.poll(cx, offset, &receipt, true)
                })
            }),
        )
        .await
        .map_err(|_| "Alfred receipt timed out")??;
        if timeout(WAIT, wire.output.stopped())
            .await
            .map_err(|_| "Alfred receipt acknowledgement timed out")?
            .map_err(|_| "Alfred receipt disconnected")?
            .is_some()
        {
            return Err("Alfred receipt stopped by source".into());
        }
        wire.complete = true;
        Ok(!idle)
    }
}

enum Receive {
    Single,
    Batch,
    Queue,
}

#[cfg(test)]
pub(in crate::alfred_link) mod tests;
