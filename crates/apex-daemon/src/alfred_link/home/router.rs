//! One registration per running endpoint. The ordinary accept loop owns
//! all handshakes. No Alfred connection enters the Deck command dispatcher.
use crate::alfred_link::{
    reads,
    transfer::{service, status},
};
use iroh::endpoint::Connection;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

const PROTOCOLS: [&[u8]; 4] = [
    crate::alfred_link::ALPN,
    service::ALPN,
    status::ALPN,
    reads::ALPN,
];
type Sender = mpsc::Sender<Connection>;

#[derive(Clone, Default)]
pub(crate) struct Router(Arc<Mutex<Option<Sender>>>);

impl Router {
    pub(crate) fn current(&self) -> Option<Sender> {
        self.0.lock().ok()?.clone()
    }

    #[cfg(unix)]
    pub(super) fn register(
        &self,
        endpoint: &iroh::Endpoint,
        joined: bool,
    ) -> Result<Registration, String> {
        let mut slot = self.0.lock().map_err(|_| "Alfred listener unavailable")?;
        if slot.is_some() || endpoint.is_closed() {
            return Err("Alfred listener busy or offline".into());
        }
        let (tx, pending) = mpsc::channel(128);
        *slot = Some(tx);
        let mut protocols = ordinary();
        if joined {
            protocols.extend(PROTOCOLS.map(<[u8]>::to_vec));
        } else {
            protocols.push(crate::alfred_link::ALPN.to_vec());
        }
        endpoint.set_alpns(protocols);
        Ok(Registration {
            router: self.clone(),
            endpoint: endpoint.clone(),
            pending,
        })
    }
}

pub(crate) fn route(sender: Option<Sender>, connection: Connection) {
    if PROTOCOLS.contains(&connection.alpn())
        && sender.is_some_and(|tx| tx.try_send(connection.clone()).is_ok())
    {
        return;
    }
    connection.close(crate::remote::close::NOT_PAIRED.into(), b"unavailable");
}

#[cfg(unix)]
fn ordinary() -> Vec<Vec<u8>> {
    vec![
        crate::remote::ALPN.to_vec(),
        crate::remote::PAIR_ALPN.to_vec(),
    ]
}

#[cfg(unix)]
pub(super) struct Registration {
    router: Router,
    endpoint: iroh::Endpoint,
    pub pending: mpsc::Receiver<Connection>,
}

#[cfg(unix)]
impl Drop for Registration {
    fn drop(&mut self) {
        self.pending.close();
        if let Ok(mut slot) = self.router.0.lock() {
            *slot = None;
            if !self.endpoint.is_closed() {
                self.endpoint.set_alpns(ordinary());
            }
        }
        while let Ok(link) = self.pending.try_recv() {
            link.close(crate::remote::close::REVOKED.into(), b"");
        }
    }
}
