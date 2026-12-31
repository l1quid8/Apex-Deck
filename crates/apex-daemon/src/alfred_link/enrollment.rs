//! Short lived, pinned transport for pairing a phone with its computer.
//!
//! Enrollment runs on its own iroh ALPN and TLS exporter binding. It is not
//! advertised by the ordinary remote listener and does not carry membership
//! replication traffic.

use apex_provenance::alfred_membership::roster::enrollment::Frame;
use futures::{SinkExt, StreamExt};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec, LinesCodecError};

pub mod driver;

/// ALPN reserved for direct phone/computer enrollment.
pub const ALPN: &[u8] = b"apex-deck/alfred-enrollment/1";
const LABEL: &[u8] = b"EXPORTER-apex-deck-alfred-enrollment-v1";
const FRAME_BYTES: usize = 32 * 1024;
const WAIT: Duration = Duration::from_secs(10);

pub struct Channel {
    connection: Connection,
    binding: [u8; 32],
    input: FramedRead<RecvStream, LinesCodec>,
    output: FramedWrite<SendStream, LinesCodec>,
}

impl Channel {
    /// The phone connects to the pinned computer identity.
    pub async fn connect(
        connection: Connection,
        expected_computer: [u8; 32],
    ) -> Result<Self, String> {
        Self::open(connection, expected_computer, true).await
    }

    /// The computer accepts a connection from its pinned phone identity.
    pub async fn accept(connection: Connection, expected_phone: [u8; 32]) -> Result<Self, String> {
        Self::open(connection, expected_phone, false).await
    }

    async fn open(
        connection: Connection,
        expected_peer: [u8; 32],
        outbound: bool,
    ) -> Result<Self, String> {
        if connection.close_reason().is_some() {
            return Err("Alfred enrollment connection closed".into());
        }
        if connection.alpn() != ALPN || connection.remote_id().as_bytes() != &expected_peer {
            return Err("Unexpected Alfred enrollment peer or protocol".into());
        }

        let mut binding = [0; 32];
        connection
            .export_keying_material(&mut binding, LABEL, b"")
            .map_err(|_| "Could not bind this Alfred enrollment connection")?;

        let (send, recv) = timeout(WAIT, async {
            if outbound {
                connection.open_bi().await
            } else {
                connection.accept_bi().await
            }
        })
        .await
        .map_err(|_| "Timed out opening the Alfred enrollment stream")?
        .map_err(|_| "Alfred enrollment connection ended")?;

        let (input, output) = crate::protocol::lines_up_to(recv, send, FRAME_BYTES);
        Ok(Self {
            connection,
            binding,
            input,
            output,
        })
    }

    /// Return the TLS exporter binding while the enrolled connection is live.
    pub fn binding(&self) -> Result<[u8; 32], String> {
        self.ensure_open()?;
        Ok(self.binding)
    }

    /// The iroh identity authenticated for this connection.
    pub fn peer(&self) -> [u8; 32] {
        *self.connection.remote_id().as_bytes()
    }

    /// Send one strict enrollment frame.
    pub async fn send(&mut self, frame: Frame) -> Result<(), String> {
        self.ensure_open()?;
        let text = serde_json::to_string(&frame).map_err(|_| "Invalid Alfred enrollment frame")?;
        if text.len() > FRAME_BYTES {
            return Err("Alfred enrollment frame is too large".into());
        }
        timeout(WAIT, self.output.send(text))
            .await
            .map_err(|_| "Alfred enrollment write timed out")?
            .map_err(|_| "Alfred enrollment write failed")?;
        self.ensure_open()
    }

    /// Receive one strict enrollment frame.
    pub async fn receive(&mut self) -> Result<Frame, String> {
        self.ensure_open()?;
        let line = timeout(WAIT, self.input.next())
            .await
            .map_err(|_| "Alfred enrollment read timed out")?;
        self.decode(line)
    }

    fn decode(&self, line: Option<Result<String, LinesCodecError>>) -> Result<Frame, String> {
        let line = line
            .ok_or("Alfred enrollment connection ended")?
            .map_err(|_| "Invalid Alfred enrollment frame")?;
        self.ensure_open()?;
        serde_json::from_str(&line).map_err(|_| "Unexpected Alfred enrollment frame".into())
    }

    fn ensure_open(&self) -> Result<(), String> {
        if self.connection.close_reason().is_some() {
            Err("Alfred enrollment connection closed".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
