//! One Alfred membership traffic on a separate authenticated iroh connection.
//! Not advertised by the ordinary remote listener. No ordinary Deck frames,
//! user messages, approvals or work are legal on this channel.
use apex_provenance::alfred_membership::roster::{
    Challenge, Commit, Head, Link, PendingLink, Receipt, Removal, Renewal, Replica, Response,
};
use futures::{SinkExt, StreamExt};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};

pub const ALPN: &[u8] = b"apex-deck/alfred-membership/1";
const LABEL: &[u8] = b"EXPORTER-apex-deck-alfred-membership-v1";
const FRAME_BYTES: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "body",
    deny_unknown_fields,
    rename_all = "camelCase"
)]
pub enum Frame {
    After(Head),
    Update(Box<Commit>),
    Suspend(Box<Removal>),
    Applied(Receipt),
    Renew(Renewal),
    Challenge(Box<Challenge>),
    Response(Response),
}

pub struct Channel {
    connection: Connection,
    binding: [u8; 32],
    input: FramedRead<RecvStream, LinesCodec>,
    output: FramedWrite<SendStream, LinesCodec>,
}

impl Channel {
    /// Both expected endpoints come from the local installation's pins.
    /// The computer opens the stream and sends its last accepted head first.
    pub async fn connect(connection: Connection, expected_home: [u8; 32]) -> Result<Self, String> {
        Self::open(connection, expected_home, true).await
    }

    pub async fn accept(
        connection: Connection,
        expected_computer: [u8; 32],
    ) -> Result<Self, String> {
        Self::open(connection, expected_computer, false).await
    }

    async fn open(
        connection: Connection,
        expected: [u8; 32],
        outbound: bool,
    ) -> Result<Self, String> {
        if connection.alpn() != ALPN || connection.remote_id().as_bytes() != &expected {
            return Err("Unexpected Alfred peer or protocol".into());
        }
        let mut binding = [0; 32];
        connection
            .export_keying_material(&mut binding, LABEL, b"")
            .map_err(|_| "Could not bind this Alfred connection")?;
        let (send, recv) = timeout(WAIT, async {
            if outbound {
                connection.open_bi().await
            } else {
                connection.accept_bi().await
            }
        })
        .await
        .map_err(|_| "Timed out opening the Alfred stream")?
        .map_err(|_| "Alfred connection ended")?;
        let (input, output) = crate::protocol::lines_up_to(recv, send, FRAME_BYTES);
        Ok(Self {
            connection,
            binding,
            input,
            output,
        })
    }

    pub fn peer(&self) -> [u8; 32] {
        *self.connection.remote_id().as_bytes()
    }

    /// Local input to the signing service. Never copy a binding from a frame.
    pub fn binding(&self) -> [u8; 32] {
        self.binding
    }

    pub fn challenge(&self, replica: &mut Replica<'_>, now: u64) -> Result<PendingLink, String> {
        replica.start_link(self.peer(), self.binding, now)
    }

    pub fn check(&self, replica: &mut Replica<'_>, link: &Link, now: u64) -> Result<(), String> {
        if self.connection.close_reason().is_some() {
            return Err("Alfred connection closed".into());
        }
        replica.check_link(link, self.peer(), self.binding, now)
    }

    /// A failed read/write ends the exchange. Resume with After on a fresh
    /// connection. Replicas validate signatures and persist before replying.
    pub async fn send(&mut self, frame: Frame) -> Result<(), String> {
        let text = serde_json::to_string(&frame).map_err(|_| "Invalid Alfred update")?;
        if text.len() > FRAME_BYTES {
            return Err("Alfred update is too large".into());
        }
        timeout(WAIT, self.output.send(text))
            .await
            .map_err(|_| "Alfred write timed out")?
            .map_err(|_| "Alfred write failed".into())
    }

    pub async fn receive(&mut self) -> Result<Frame, String> {
        let line = timeout(WAIT, self.input.next())
            .await
            .map_err(|_| "Alfred read timed out")?
            .ok_or("Alfred connection ended")?
            .map_err(|_| "Invalid Alfred frame")?;
        serde_json::from_str(&line).map_err(|_| "Unexpected Alfred update".into())
    }
}

pub mod enrollment;
pub mod home;
pub mod reads;
pub mod transfer;

#[cfg(test)]
mod tests;
