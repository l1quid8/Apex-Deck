//! A locally selected archive page on one server-initiated stream. The reader
//! answers the length-prefixed challenge with exactly one JSON proof and FIN.
//! A catch-up stream prefixes its quotes with the complete page header.
//! A reset discards the page.
use super::{
    assistant_key, CatchupHeader, Connection, Gate, Pending, Read, Replica, MAX_PROOF_BYTES,
};
use crate::alfred_link::WAIT;
use apex_host::{
    one_alfred::handoff::{catchup_page, exchange_page, page, History, MessageRef},
    Host,
};
use apex_provenance::{
    alfred_membership::roster::{enrollment::Store, Roots, Site},
    Journal,
};
use iroh::endpoint::SendStream;
use std::{
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{sync::Mutex, time::timeout};

// The page was checked before opening the roster. Replaying the protected
// membership history can cross a memory's deadline, even on a short write.
fn check_expiry(row: &History, at: u64) -> Result<(), String> {
    if let History::Memory {
        expires: Some(end), ..
    } = row
    {
        if at == 0 || at >= *end {
            return Err("Alfred memory expired before delivery".into());
        }
    }
    Ok(())
}

#[test]
fn memory_expiring_during_roster_replay_stops_the_next_write() {
    let row = History::Memory {
        id: "m".into(),
        text: "fixture".into(),
        at: 1,
        expires: Some(100),
    };
    assert!(check_expiry(&row, 99).is_ok());
    assert!(check_expiry(&row, 100).is_err());
    assert!(check_expiry(&row, 0).is_err());
}

/// All four values come from the installed home, never the reader.
pub struct Home<'a, F> {
    pub store: &'a Mutex<Store<F>>,
    pub uid: u32,
    pub folder: &'a str,
    pub roots: Roots,
}

enum Selection {
    History { from: usize, size: usize },
    Exchange(MessageRef),
    Catchup,
}

enum Frame<'a> {
    Catchup(CatchupHeader),
    Quotes(&'a [History]),
    Memory(&'a History),
}

// Catch-up quotes share one page revision and have no individual expiry.
// Keep the same newline-delimited wire format, but don't reopen the Host
// document and replay the signed roster for every short line in a burst.
const CATCHUP_BATCH: usize = 16;
const CATCHUP_BYTES: usize = 32 * 1024;

impl Frame<'_> {
    fn encode(&self, bytes: &mut Vec<u8>) -> Result<(), String> {
        fn line(bytes: &mut Vec<u8>, row: &impl serde::Serialize) -> Result<(), String> {
            serde_json::to_writer(&mut *bytes, row).map_err(|_| "Invalid Alfred history")?;
            bytes.push(b'\n');
            Ok(())
        }
        bytes.clear();
        match self {
            Self::Catchup(header) => line(bytes, header),
            Self::Quotes(rows) => {
                for row in *rows {
                    if !matches!(row, History::Quote { .. } | History::SavedReply { .. }) {
                        return Err("Unexpected Alfred history row".into());
                    }
                    line(bytes, row)?;
                }
                Ok(())
            }
            Self::Memory(row @ History::Memory { .. }) => line(bytes, row),
            Self::Memory(_) => Err("Unexpected Alfred memory row".into()),
        }
    }

    // Every non-blocking poll holds both locks. A short write or Pending
    // ends the burst, so resuming always requires a fresh protected read.
    fn write_locked(
        &self,
        cx: &mut Context<'_>,
        stream: &mut SendStream,
        bytes: &[u8],
        gate: &mut Gate,
        roster: &mut Replica<'_>,
    ) -> Result<usize, String> {
        let mut write_line = |line: &[u8]| -> Result<usize, String> {
            let read = match self {
                Self::Catchup(_) | Self::Quotes(_) => Read::Chat,
                Self::Memory(_) => Read::Memory,
            };
            let mut written = 0;
            gate.checked(roster, read, |_| {
                if let Self::Memory(row) = self {
                    check_expiry(row, crate::devices::now_ms())?;
                }
                match Pin::new(&mut *stream).poll_write(cx, line) {
                    Poll::Ready(Err(_) | Ok(0)) => return Err("Alfred write failed".into()),
                    Poll::Ready(Ok(n)) => written = n,
                    Poll::Pending => (),
                }
                Ok(())
            })?;
            Ok(written)
        };
        if !matches!(self, Self::Quotes(rows) if rows.len() > 1) {
            return write_line(bytes);
        }
        // JSON escapes embedded newlines. Check each row's live authority
        // separately even when the whole batch fits the transport window.
        let chunk = &bytes[..bytes.len().min(CATCHUP_BYTES)];
        let mut count = 0;
        for part in chunk.split_inclusive(|b| *b == b'\n') {
            let n = write_line(part)?;
            count += n;
            if n < part.len() {
                break;
            }
        }
        Ok(count)
    }
}

// A plain SendStream implicitly finishes on drop, even after a partial
// write. Cancel the stream on timeout, revocation or task cancellation.
struct Output {
    stream: SendStream,
    acknowledged: bool,
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.acknowledged {
            let _ = self.stream.reset(1u32.into());
        }
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Home<'_, F> {
    // Never wait for the journal while holding Host's privacy guard. On a
    // concurrent edit fail closed and require a new exchange.
    fn access<T>(
        &self,
        check: impl FnOnce(&mut Replica<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.store
            .try_lock()
            .map_err(|_| "Alfred membership is busy")?
            .with_replica(self.uid, self.folder, self.roots, Site::Home, check)
    }

    async fn prove(&self, connection: Connection) -> Result<(Gate, Output), String> {
        let pending = self.access(|roster| Pending::start(connection, roster))?;
        let challenge = serde_json::to_vec(pending.challenge()).map_err(|_| "Invalid challenge")?;
        if challenge.len() > MAX_PROOF_BYTES {
            return Err("Oversized Alfred challenge".into());
        }
        let (stream, mut input) = pending
            .connection
            .open_bi()
            .await
            .map_err(|_| "Alfred read connection ended")?;
        let mut output = Output {
            stream,
            acknowledged: false,
        };
        let mut packet = (challenge.len() as u32).to_be_bytes().to_vec();
        packet.extend(challenge);
        output
            .stream
            .write_all(&packet)
            .await
            .map_err(|_| "Alfred challenge failed")?;
        let proof = input
            .read_to_end(MAX_PROOF_BYTES)
            .await
            .map_err(|_| "Invalid Alfred proof stream")?;
        let gate = self.access(|roster| pending.finish(roster, &proof))?;
        Ok((gate, output))
    }

    /// No remote request chooses an assistant, a page range or a data class.
    /// Success counts transport-acknowledged rows, not user interaction.
    pub async fn deliver(
        &self,
        connection: Connection,
        host: &Host,
        id: &str,
        from: usize,
        size: usize,
    ) -> Result<usize, String> {
        self.send(connection, host, id, Selection::History { from, size })
            .await
    }

    /// The installed home selects a completed exchange locally. Each reader
    /// must prove itself again, even for a retry of the same message.
    pub async fn deliver_exchange(
        &self,
        connection: Connection,
        host: &Host,
        id: &str,
        message: MessageRef,
    ) -> Result<usize, String> {
        self.send(connection, host, id, Selection::Exchange(message))
            .await
    }

    /// Rebuild the terminal exchanges on every authorized stream, including
    /// after a restart. Only the reader knows which ones it has presented.
    pub async fn deliver_catchup(
        &self,
        connection: Connection,
        host: &Host,
        id: &str,
    ) -> Result<usize, String> {
        self.send(connection, host, id, Selection::Catchup).await
    }

    async fn send(
        &self,
        connection: Connection,
        host: &Host,
        id: &str,
        selection: Selection,
    ) -> Result<usize, String> {
        let (mut gate, mut output) = timeout(WAIT, self.prove(connection))
            .await
            .map_err(|_| "Alfred read proof timed out")??;
        let (history, withdrawals) = self.access(|roster| {
            let owner = roster.read_home()?;
            let authorize = |alfred, home| {
                if owner != (alfred, home) {
                    return Err("Wrong Alfred history for this home".into());
                }
                Ok(())
            };
            let history = match selection {
                Selection::History { from, size } => page(host, id, from, size, roster)?,
                Selection::Exchange(message) => exchange_page(host, id, message, authorize)?,
                Selection::Catchup => catchup_page(host, id, authorize)?,
            };
            gate.checked(roster, Read::Chat, |_| Ok(()))?;
            gate.checked(roster, Read::Memory, |_| Ok(()))?;
            Ok((history, roster.withdrawn_count()))
        })?;

        let header = matches!(selection, Selection::Catchup).then(|| {
            Frame::Catchup(CatchupHeader {
                assistant: assistant_key(id),
                rows: history.quotes.len(),
            })
        });
        let batch = if header.is_some() { CATCHUP_BATCH } else { 1 };
        let quotes = history.quotes.chunks(batch).map(Frame::Quotes);
        let memories = history.memories.iter().map(Frame::Memory);
        let mut frame = Vec::new();
        for entry in header.into_iter().chain(quotes).chain(memories) {
            entry.encode(&mut frame)?;
            // Reader activity can wake this task while QUIC still has no
            // send credit. A zero-byte poll can register the waker cheaply.
            // Readiness is only a hint: even if the transport always returns
            // ready, both guards must cover every data poll.
            let mut write = |cx: &mut Context<'_>, bytes: &[u8]| {
                std::task::ready!(Pin::new(&mut output.stream).poll_write(cx, &[]))
                    .map_err(|_| "Alfred write failed")?;
                let written = history.with_current(host, id, || {
                    self.access(|roster| {
                        if !history.memories.is_empty() && withdrawals != roster.withdrawn_count() {
                            return Err("Alfred memory changed during delivery".into());
                        }
                        entry.write_locked(cx, &mut output.stream, bytes, &mut gate, roster)
                    })
                })?;
                match written {
                    0 => Poll::Pending,
                    n => Poll::Ready(Ok::<_, String>(n)),
                }
            };
            timeout(WAIT, async {
                let mut remaining = frame.as_slice();
                while !remaining.is_empty() {
                    let n = poll_fn(|cx| write(cx, remaining)).await?;
                    remaining = &remaining[n..];
                }
                Ok::<_, String>(())
            })
            .await
            .map_err(|_| "Alfred history write timed out")??;
        }
        // The reader presents only on a clean FIN. Treat that as a dispatch
        // too, even for an empty page or a pause after the final data byte.
        history.with_current(host, id, || {
            self.access(|roster| {
                if !history.memories.is_empty() && withdrawals != roster.withdrawn_count() {
                    return Err("Alfred memory changed during delivery".into());
                }
                gate.checked(roster, Read::Chat, |_| Ok(()))?;
                gate.checked(roster, Read::Memory, |_| {
                    let now = crate::devices::now_ms();
                    for row in &history.memories {
                        check_expiry(row, now)?;
                    }
                    output
                        .stream
                        .finish()
                        .map_err(|_| "Alfred history closed".into())
                })
            })
        })?;
        if timeout(WAIT, output.stream.stopped())
            .await
            .map_err(|_| "Alfred history acknowledgement timed out")?
            .map_err(|_| "Alfred history disconnected")?
            .is_some()
        {
            return Err("Alfred history stopped by reader".into());
        }
        output.acknowledged = true;
        Ok(history.quotes.len() + history.memories.len())
    }
}
