//! One home-initiated page. Nothing reaches the caller until a clean FIN,
//! validation of the entire page, and a final check in the reader's journal.
use super::{
    assistant_key, evidence, now_ms, CatchupHeader, Connection, Evidence, ReadChallenge, Replica,
    MAX_PROOF_BYTES,
};
use crate::alfred_link::WAIT;
use apex_host::one_alfred::handoff::{History, MAX_CATCHUP_EXCHANGES};
use apex_provenance::{
    alfred_membership::roster::{
        enrollment::{Installation, Store},
        signing_identity, Head, Site,
    },
    Journal,
};
use iroh::endpoint::RecvStream;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, future::poll_fn, pin::Pin, task::Poll};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    sync::Mutex,
    time::{timeout, timeout_at, Instant},
};

// Host pages each class separately. Allow the 8 MiB archive plus the 1 MiB
// inbox and room for converting inbox entries to their quoted wire form.
// A catch-up page fits too, even with all 64 signed notes at 16 KiB each
// and every byte of every 20 KiB answer escaped to six JSON bytes.
const PER_CLASS: usize = 100;
const PAGE_BYTES: usize = 10 * 1024 * 1024;
const INVALID: &str = "Invalid Alfred history page";
const BAD_CURSOR: &str = "Invalid or mismatched Alfred catch-up cursor";

/// Supplied by the protected phone or computer installation. Neither the
/// signing identity nor the home pin comes from a stream or a Deck request.
pub struct Reader<'a, F> {
    pub local: Installation<'a>,
    pub store: &'a Mutex<Store<F>>,
}

/// Reader-local presentation state. Only stable signed-message IDs and an
/// installation and assistant binding survive a restart. This stays local.
pub struct CatchupCursor {
    scope: [u8; 32],
    assistant: [u8; 32],
    presented: BTreeSet<String>,
}

fn message_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl CatchupCursor {
    fn scope(local: Installation<'_>, assistant: [u8; 32]) -> Result<[u8; 32], String> {
        let identity = (
            "apex.alfred.catchup.v2",
            assistant,
            local.uid,
            local.folder,
            local.roots,
            local.site,
            signing_identity(local.signer),
        );
        Ok(Sha256::digest(serde_json::to_vec(&identity).map_err(|_| BAD_CURSOR)?).into())
    }

    /// Keep one protected checkpoint per assistant on this installation.
    /// An unrelated membership revision does not change its identity.
    pub fn open(local: Installation<'_>, id: &str, saved: Option<&[u8]>) -> Result<Self, String> {
        if id.trim().is_empty() {
            return Err(BAD_CURSOR.into());
        }
        let assistant = assistant_key(id);
        let scope = Self::scope(local, assistant)?;
        let presented = match saved {
            None => BTreeSet::new(),
            Some(bytes) => {
                if bytes.len() > 8 * 1024 {
                    return Err(BAD_CURSOR.into());
                }
                let (owner, ids): ([u8; 32], BTreeSet<String>) =
                    serde_json::from_slice(bytes).map_err(|_| BAD_CURSOR)?;
                if owner != scope
                    || ids.len() > MAX_CATCHUP_EXCHANGES
                    || !ids.iter().all(|id| message_id(id))
                {
                    return Err(BAD_CURSOR.into());
                }
                ids
            }
        };
        Ok(Self {
            scope,
            assistant,
            presented,
        })
    }

    pub fn checkpoint(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&(self.scope, &self.presented)).map_err(|_| BAD_CURSOR.into())
    }

    // The home sorts by time, so distinct questions and answers may
    // interleave. Validate *all* pairs, including those already presented.
    fn select(&self, rows: &mut Vec<History>) -> Result<BTreeSet<String>, String> {
        if rows.len() > 2 * MAX_CATCHUP_EXCHANGES {
            return Err(INVALID.into());
        }
        let mut questions = BTreeSet::new();
        let mut replies = BTreeSet::new();
        let mut last = 0;
        for row in std::mem::take(rows) {
            let History::Quote { id, role, text, at } = &row else {
                return Err(INVALID.into());
            };
            let (key, part) = id
                .strip_prefix("chat/")
                .and_then(|s| s.split_once('-'))
                .ok_or(INVALID)?;
            if !message_id(key) || *at == 0 || *at < last || text.trim().is_empty() {
                return Err(INVALID.into());
            }
            last = *at;
            match (role.as_str(), part) {
                ("human", "1") if questions.insert(key.to_owned()) => (),
                ("assistant" | "system", "2")
                    if questions.contains(key) && replies.insert(key.to_owned()) =>
                {
                    ()
                }
                _ => return Err(INVALID.into()),
            }
            if !self.presented.contains(key) {
                rows.push(row);
            }
        }
        if questions != replies {
            return Err(INVALID.into());
        }
        // This stream represents the entire terminal set. A home restored
        // from backup can replace a row even when both snapshots are full.
        // Keep exactly the IDs on this snapshot after successful display.
        Ok(replies)
    }
}

struct Session {
    connection: Connection,
    channel: Evidence,
    head: Head,
    deadline: u64,
    last_ms: u64,
}

impl Session {
    // A newer list or a later renewal cannot extend the original proof.
    fn check(&mut self, roster: &mut Replica<'_>) -> Result<u64, String> {
        let now = now_ms();
        if roster.current_until(now)?.is_none()
            || now == 0
            || now < self.last_ms
            || now >= self.deadline
            || roster.head() != self.head
            || evidence(&self.connection)? != self.channel
        {
            return Err("Alfred reader is no longer current".into());
        }
        self.last_ms = now;
        Ok(now)
    }
}

impl<F: FnMut(&mut Journal) -> Result<(), String>> Reader<'_, F> {
    fn access<T>(
        &self,
        check: impl FnOnce(&mut Replica<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let local = self.local;
        self.store
            .try_lock()
            .map_err(|_| "Alfred membership is busy")?
            .with_replica(local.uid, local.folder, local.roots, local.site, check)
    }

    async fn prove(&self, connection: Connection) -> Result<(Session, RecvStream), String> {
        // answer_read also permits a joined machine serving its own data.
        // Only the independently pinned home can serve this shared archive.
        if self.local.site == Site::Home
            || connection.remote_id().as_bytes() != &self.local.roots.home
        {
            return Err("Expected a reader connected to its Alfred home".into());
        }
        let channel = evidence(&connection)?;
        let (mut output, mut input) = connection
            .accept_bi()
            .await
            .map_err(|_| "Alfred read connection ended")?;
        let mut header = [0; 4];
        input
            .read_exact(&mut header)
            .await
            .map_err(|_| "Missing Alfred challenge")?;
        let size = u32::from_be_bytes(header) as usize;
        if !(1..=MAX_PROOF_BYTES).contains(&size) {
            return Err("Invalid Alfred challenge length".into());
        }
        let mut bytes = vec![0; size];
        input
            .read_exact(&mut bytes)
            .await
            .map_err(|_| "Incomplete Alfred challenge")?;
        let challenge: ReadChallenge =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid Alfred challenge")?;
        let (mut session, answer) = self.access(|roster| {
            let now = now_ms();
            let deadline = roster
                .current_until(now)?
                .ok_or("Alfred reader is not current")?;
            let answer =
                roster.answer_read(evidence(&connection)?, &challenge, self.local.signer, now)?;
            Ok((
                Session {
                    connection,
                    channel,
                    head: roster.head(),
                    deadline,
                    last_ms: now,
                },
                answer,
            ))
        })?;
        let proof = serde_json::to_vec(&answer).map_err(|_| "Invalid Alfred read proof")?;
        if proof.len() > MAX_PROOF_BYTES {
            return Err("Oversized Alfred read proof".into());
        }
        // Release the journal between polls, even on a short proof write.
        // Finish the complete proof in the same check as its final byte.
        let mut remaining = proof.as_slice();
        while !remaining.is_empty() {
            let n = poll_fn(|cx| {
                let progress = self.access(|roster| {
                    session.check(roster)?;
                    match Pin::new(&mut output).poll_write(cx, remaining) {
                        Poll::Pending => Ok(Poll::Pending),
                        Poll::Ready(Err(_) | Ok(0)) => Err("Alfred read proof failed".into()),
                        Poll::Ready(Ok(n)) => {
                            if n == remaining.len() {
                                output.finish().map_err(|_| "Alfred read proof closed")?;
                            }
                            Ok(Poll::Ready(n))
                        }
                    }
                })?;
                progress.map(Ok::<_, String>)
            })
            .await?;
            remaining = &remaining[n..];
        }
        Ok((session, input))
    }

    /// Present borrowed, inert history exactly once, synchronously under the
    /// local membership lock. The sink must not re-enter the store, enqueue
    /// work or retain a copy. No page, bytes or reusable grant are returned.
    pub async fn receive(
        &self,
        connection: Connection,
        present: impl FnOnce(&[History]) -> Result<(), String>,
    ) -> Result<usize, String> {
        self.receive_page(connection, None, |rows| validate(rows), present)
            .await
    }

    /// The same synchronous, guarded sink as receive. Accept a whole batch
    /// or return an error. Upsert by stable quote ID on recovery if display
    /// succeeded before the caller could save the updated checkpoint.
    pub async fn receive_catchup(
        &self,
        connection: Connection,
        cursor: &mut CatchupCursor,
        present: impl FnOnce(&[History]) -> Result<(), String>,
    ) -> Result<usize, String> {
        if cursor.scope != CatchupCursor::scope(self.local, cursor.assistant)? {
            return Err(BAD_CURSOR.into());
        }
        let mut next = BTreeSet::new();
        let count = self
            .receive_page(
                connection,
                Some(cursor.assistant),
                |rows| {
                    next = cursor.select(rows)?;
                    Ok(None)
                },
                |rows| {
                    if rows.is_empty() {
                        Ok(())
                    } else {
                        present(rows)
                    }
                },
            )
            .await?;
        cursor.presented = next;
        Ok(count)
    }

    async fn receive_page(
        &self,
        connection: Connection,
        assistant: Option<[u8; 32]>,
        prepare: impl FnOnce(&mut Vec<History>) -> Result<Option<u64>, String>,
        present: impl FnOnce(&[History]) -> Result<(), String>,
    ) -> Result<usize, String> {
        let (mut session, input) = timeout(WAIT, self.prove(connection))
            .await
            .map_err(|_| "Alfred read proof timed out")??;
        let deadline = Instant::now() + WAIT;
        let mut rows = timeout_at(
            deadline,
            read_page(input, assistant, || {
                self.access(|roster| session.check(roster))
            }),
        )
        .await
        .map_err(|_| "Alfred history read timed out")??;
        let expires = prepare(&mut rows)?;
        self.access(|roster| {
            let now = session.check(roster)?;
            if Instant::now() >= deadline || expires.is_some_and(|end| now >= end) {
                return Err("Expired Alfred history page".into());
            }
            present(&rows)?;
            Ok(rows.len())
        })
    }
}

async fn read_page(
    input: impl tokio::io::AsyncRead + Unpin,
    mut expected: Option<[u8; 32]>,
    mut check: impl FnMut() -> Result<u64, String>,
) -> Result<Vec<History>, String> {
    // Read one byte beyond the budget so exhaustion cannot simulate FIN.
    let mut input = BufReader::new(input.take(PAGE_BYTES as u64 + 1));
    let mut remaining = PAGE_BYTES;
    let mut declared = None;
    let mut rows = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = input
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "Incomplete Alfred history")?;
        if n == 0 {
            if expected.is_some() || declared.is_some_and(|total| rows.len() != total) {
                return Err(INVALID.into());
            }
            return Ok(rows);
        }
        remaining = remaining.checked_sub(n).ok_or(INVALID)?;
        if line.pop() != Some(b'\n') || rows.len() >= 2 * PER_CLASS {
            return Err(INVALID.into());
        }
        let now = check()?;
        if let Some(assistant) = expected.take() {
            let header: CatchupHeader = serde_json::from_slice(&line).map_err(|_| INVALID)?;
            if header.assistant != assistant
                || header.rows > MAX_CATCHUP_EXCHANGES * 2
                || header.rows % 2 != 0
            {
                return Err(INVALID.into());
            }
            declared = Some(header.rows);
            continue;
        }
        if declared == Some(rows.len()) {
            return Err(INVALID.into());
        }
        let row = serde_json::from_slice(&line).map_err(|_| INVALID)?;
        if matches!(&row, History::Memory { expires: Some(end), .. } if now >= *end) {
            return Err("Expired Alfred memory".into());
        }
        rows.push(row);
    }
}

// Mirror the Host's page shape. Chat is oldest first, followed by unique
// memories newest first. Pending work and interrupted events stay off wire.
fn validate(rows: &[History]) -> Result<Option<u64>, String> {
    let mut ids = BTreeSet::new();
    let mut memories = BTreeSet::new();
    let mut last_chat = 0;
    let mut last_memory = u64::MAX;
    let mut earliest = None;
    for (index, row) in rows.iter().enumerate() {
        let (id, text) = match row {
            History::Quote { role, .. }
                if !matches!(role.as_str(), "human" | "assistant" | "system") =>
            {
                return Err(INVALID.into())
            }
            History::Quote { id, at, text, .. } | History::SavedReply { id, at, text } => {
                if index >= PER_CLASS || !memories.is_empty() || *at < last_chat {
                    return Err(INVALID.into());
                }
                last_chat = *at;
                (id, text)
            }
            History::Memory {
                id,
                at,
                text,
                expires,
            } => {
                if memories.len() >= PER_CLASS || !memories.insert(text) || *at > last_memory {
                    return Err(INVALID.into());
                }
                last_memory = *at;
                if let Some(end) = expires {
                    if end <= at {
                        return Err(INVALID.into());
                    }
                    earliest = Some(earliest.unwrap_or(*end).min(*end));
                }
                (id, text)
            }
            _ => return Err(INVALID.into()),
        };
        if id.trim().is_empty() || !ids.insert(id) || text.trim().is_empty() {
            return Err(INVALID.into());
        }
    }
    Ok(earliest)
}

#[cfg(test)]
mod tests;
