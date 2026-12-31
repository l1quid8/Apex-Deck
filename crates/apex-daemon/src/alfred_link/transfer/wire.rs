//! The home opens one bidirectional stream per exchange. Both proofs are
//! length-prefixed. Each direction then carries one Host packet through FIN.
use super::*;
use iroh::endpoint::{RecvStream, SendStream};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};

const LABEL: &[u8] = b"EXPORTER-apex-deck-alfred-transfer-v1";
const CLOSED: &str = "Alfred transfer stream closed";

// The caller chooses the protocol before reading any peer input.
#[derive(Clone, Copy)]
pub(super) enum Mode {
    Transfer,
    Queue,
    Status,
}

pub(super) struct Wire {
    connection: Connection,
    label: &'static [u8],
    pub input: RecvStream,
    pub output: SendStream,
    pub complete: bool,
}

// A bare SendStream silently finishes on drop. Refusal, timeout and task
// cancellation must never turn a partial packet into a completed transfer.
impl Drop for Wire {
    fn drop(&mut self) {
        if !self.complete {
            let _ = self.output.reset(1u32.into());
        }
    }
}

impl Wire {
    pub async fn open(connection: Connection, home: bool, mode: Mode) -> Result<Self, String> {
        let (alpn, label): (&[u8], &'static [u8]) = match mode {
            Mode::Transfer => (ALPN, LABEL),
            Mode::Queue => (service::ALPN, b"EXPORTER-apex-deck-alfred-queue-v1"),
            Mode::Status => (status::ALPN, b"EXPORTER-apex-deck-alfred-status-v1"),
        };
        if connection.alpn() != alpn || connection.close_reason().is_some() {
            return Err("Expected a live Alfred transfer connection".into());
        }
        let (output, input) = if home {
            connection.open_bi().await
        } else {
            connection.accept_bi().await
        }
        .map_err(|_| CLOSED)?;
        Ok(Self {
            connection,
            label,
            input,
            output,
            complete: false,
        })
    }

    pub fn queued(&self) -> bool {
        self.connection.alpn() == service::ALPN
    }

    pub fn evidence(&self) -> Result<(Key, Key), String> {
        if self.connection.close_reason().is_some() {
            return Err(CLOSED.into());
        }
        // Even the next stream on this same connection needs fresh proofs.
        let context = u64::from(self.output.id()).to_be_bytes();
        let mut binding = [0; 32];
        self.connection
            .export_keying_material(&mut binding, self.label, &context)
            .map_err(|_| "Could not bind the Alfred transfer")?;
        Ok((*self.connection.remote_id().as_bytes(), binding))
    }

    pub async fn proof<T: DeserializeOwned>(&mut self) -> Result<T, String> {
        let mut header = [0; 4];
        self.input
            .read_exact(&mut header)
            .await
            .map_err(|_| CLOSED)?;
        let size = u32::from_be_bytes(header) as usize;
        if !(1..=MAX_PROOF).contains(&size) {
            return Err("Invalid Alfred link proof length".into());
        }
        let mut bytes = vec![0; size];
        self.input
            .read_exact(&mut bytes)
            .await
            .map_err(|_| CLOSED)?;
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Alfred link proof".into())
    }

    pub fn poll(
        &mut self,
        cx: &mut Context<'_>,
        offset: usize,
        bytes: &[u8],
        fin: bool,
    ) -> Progress {
        if self.connection.close_reason().is_some() {
            return Err(CLOSED.into());
        }
        if offset == bytes.len() {
            if fin {
                self.output.finish().map_err(|_| CLOSED)?;
            }
            return Ok(Poll::Ready(None));
        }
        match Pin::new(&mut self.output).poll_write(cx, &bytes[offset..]) {
            Poll::Pending => Ok(Poll::Pending),
            Poll::Ready(Err(_) | Ok(0)) => Err(CLOSED.into()),
            Poll::Ready(Ok(n)) => Ok(Poll::Ready(Some(n))),
        }
    }
}

pub(super) fn frame(proof: &impl Serialize) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(proof).map_err(|_| "Invalid Alfred link proof")?;
    if bytes.len() > MAX_PROOF {
        return Err("Oversized Alfred link proof".into());
    }
    let mut frame = (bytes.len() as u32).to_be_bytes().to_vec();
    frame.extend(bytes);
    Ok(frame)
}

type Progress = Result<Poll<Option<usize>>, String>;

// No guard survives a wait. Re-enter the caller's checks after every wake,
// after every short write and once more to authorize FIN itself.
pub(super) async fn write(
    mut checked: impl FnMut(&mut Context<'_>, usize) -> Progress,
) -> Result<(), String> {
    let mut offset = 0;
    while let Some(n) = poll_fn(|cx| checked(cx, offset)?.map(Ok::<_, String>)).await? {
        offset += n;
    }
    Ok(())
}
