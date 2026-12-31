//! Native read gates. No production endpoint advertises this ALPN.
//! Hold the authoritative journal's lock for each call, including the final
//! synchronous handoff. Persist a retired renewal even on refusal. Never hold
//! that lock while waiting for a proof, writable transport or another item.
use crate::devices::now_ms;
use apex_provenance::alfred_membership::roster::{
    access::{Connection as Evidence, PendingRead, Read, ReadChallenge, ReadResponse, ReadSession},
    Replica,
};
use iroh::endpoint::Connection;
use sha2::{Digest, Sha256};

mod delivery;
mod reader;
pub use delivery::Home;
pub use reader::{CatchupCursor, Reader};

pub const ALPN: &[u8] = b"apex-deck/alfred-read/1";
const LABEL: &[u8] = b"EXPORTER-apex-deck-alfred-read-v1";
const MAX_PROOF_BYTES: usize = 8 * 1024;

// A regular page or single exchange must never replace a full checkpoint,
// even if it happens to contain well-formed pairs or no rows at all.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CatchupHeader {
    assistant: [u8; 32],
    rows: usize,
}

fn assistant_key(id: &str) -> [u8; 32] {
    Sha256::digest(id.as_bytes()).into()
}

/// Both native peers derive this independently. No identity or binding
/// claimed in a request can substitute for the authenticated connection.
pub fn evidence(connection: &Connection) -> Result<Evidence, String> {
    if connection.alpn() != ALPN || connection.close_reason().is_some() {
        return Err("Expected a live Alfred read connection".into());
    }
    let mut binding = [0; 32];
    connection
        .export_keying_material(&mut binding, LABEL, b"")
        .map_err(|_| "Could not bind the Alfred read connection")?;
    Evidence::from_transport(Some(*connection.remote_id().as_bytes()), binding)
}

pub struct Pending {
    connection: Connection,
    proof: PendingRead,
}

impl Pending {
    pub fn start(connection: Connection, roster: &mut Replica<'_>) -> Result<Self, String> {
        let proof = roster.start_read(evidence(&connection)?, now_ms())?;
        Ok(Self { connection, proof })
    }

    pub fn challenge(&self) -> &ReadChallenge {
        self.proof.challenge()
    }

    /// The only inbound input is one bounded, signed challenge response.
    /// A malformed answer consumes the pending exchange too.
    pub fn finish(self, roster: &mut Replica<'_>, bytes: &[u8]) -> Result<Gate, String> {
        if bytes.len() > MAX_PROOF_BYTES {
            return Err("Oversized Alfred read proof".into());
        }
        let answer: ReadResponse =
            serde_json::from_slice(bytes).map_err(|_| "Invalid Alfred read proof")?;
        let channel = evidence(&self.connection)?;
        let session = roster.finish_read(self.proof, channel, answer, now_ms())?;
        Ok(Gate {
            connection: self.connection,
            session: Some(session),
        })
    }
}

/// Selected locally, never decoded from a peer. An alert is an in-app
/// request on this connection only. A push address needs its own authority.
#[derive(Clone, Copy)]
pub enum Item<'a> {
    Chat(&'a str),
    Memory(&'a str),
    LiveText(&'a str),
    RequestAlert { request_id: &'a str },
}

pub struct Gate {
    connection: Connection,
    session: Option<ReadSession>,
}

impl Gate {
    /// Invoke only at the final dispatch point, once per item, including each
    /// streamed chunk. The sink must write immediately to this connection.
    /// No reusable permission escapes and any failure ends the session.
    pub fn dispatch<'a>(
        &mut self,
        roster: &mut Replica<'_>,
        item: Item<'a>,
        send: impl FnOnce(&Connection, Item<'a>) -> Result<(), String>,
    ) -> Result<(), String> {
        let read = match item {
            Item::Chat(_) => Read::Chat,
            Item::Memory(_) => Read::Memory,
            Item::LiveText(_) => Read::LiveText,
            Item::RequestAlert { .. } => Read::Request,
        };
        self.checked(roster, read, |connection| send(connection, item))
    }

    fn checked(
        &mut self,
        roster: &mut Replica<'_>,
        read: Read,
        send: impl FnOnce(&Connection) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut session = self.session.take().ok_or("Closed Alfred read gate")?;
        // check_read revalidates the original agreement, current revision,
        // outstanding removals, local Off and the original renewal deadline.
        roster.check_read(&mut session, evidence(&self.connection)?, read, now_ms())?;
        send(&self.connection)?;
        self.session = Some(session);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
