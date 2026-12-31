//! Root-owned submission authority. No shell execution and no general file API;
//! updates are one queued request file that launchd hands to the update job.
pub mod provisioner;
pub mod alfred_membership;
#[cfg(target_os="linux")]
pub mod linux_runtime;
#[cfg(target_os="linux")]
mod linux_release_history;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
mod signature_cache;
#[cfg(any(target_os = "macos", target_os = "linux", all(unix, test)))]
mod sealed_files;
#[cfg(target_os = "macos")]
pub mod macos_peer;
#[cfg(any(windows, test))]
mod trust_policy;
#[cfg(any(windows, test))]
pub mod broker;
#[cfg(unix)]
pub mod io;
#[cfg(unix)]
pub mod linux_install;
#[cfg(unix)]
pub mod linux_activation;
#[cfg(any(target_os="linux",all(unix,test)))]
pub mod linux_registration;
#[cfg(target_os = "linux")]
pub mod linux_enroll;
#[cfg(target_os = "linux")]
pub mod linux_fuses;
#[cfg(any(target_os="linux",all(unix,test)))]
pub mod linux_service;
#[cfg(any(target_os = "linux", all(unix, test)))]
pub mod linux;
#[cfg(unix)]
pub mod update;
#[cfg(windows)]
#[path="io_windows.rs"]
pub mod io;
#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
#[path="ownership_windows.rs"]
mod ownership;
mod claim_archive;
#[cfg(any(unix, windows))]
pub mod journal_head;
mod phone;
pub use phone::phone_command;
#[cfg(unix)]
mod ownership;
#[cfg(any(unix, windows))]
pub use ownership::{HostOwnership, HostOwnershipError, prepare_host_lock};
#[cfg(any(not(any(unix, windows)), test))]
mod unavailable;
#[cfg(not(any(unix, windows)))]
pub use unavailable::{io, prepare_host_lock, HostOwnership, HostOwnershipError};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub mod channel;
pub use channel::DOMAIN;
#[cfg(target_os = "linux")]
pub use channel::{LINUX_ROOT as ROOT, LINUX_SOCKET as SOCKET};
#[cfg(not(target_os = "linux"))]
pub use channel::{MAC_ROOT as ROOT, MAC_SOCKET as SOCKET};
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const JOURNAL_BYTES: usize = 128 * 1024 * 1024;
pub const COMPACT_AT: usize = 75_000;
// Signatures use the same bounded verifier as receipts. This conservative cap
// keeps a checkpoint below MAX_BYTES; capacity always fails closed, never evicts.
pub const MAX_CHECKPOINT_CLAIMS: usize = 200_000;
// Claims beyond that move to sealed archive segments of 16 bytes a claim, about
// 64 MiB of journal.json at this limit. Reaching it fails closed as well.
pub const MAX_ARCHIVED_CLAIMS: u64 = 3_000_000;
pub const ORPHAN_GRACE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const UNCLAIMED_TTL_MS: u64 = 24 * 60 * 60 * 1000;

// Appended changes since the last full snapshot. Past this size the broker
// rewrites journal.json once and starts a fresh log.
pub const LOG_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub uid: u32,
    pub data_dir: String,
    pub command: Value,
    pub key: String,
    // Absent on legacy receipts. Exact retries reuse the original token;
    // renewal after expiry cannot revive an older signed receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_epoch: Option<u64>,
}
#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub payload: String,
    pub signature: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    receipt: Receipt,
    claimed: bool,
    #[serde(default)]
    outcome: Option<Value>,
    #[serde(default)]
    issued_at: u64,
    #[serde(default)]
    claimed_at: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckpointPayload {
    pub domain: String,
    pub kind: String,
    pub generation: u64,
    pub claims: BTreeMap<String, u64>,
    pub folded: u64,
    pub resolved: u64,
    pub orphaned: u64,
    /// Retired without keeping a claim: never claimed in time, or a read.
    pub expired: u64,
    /// Seals of the journal's archive segments, whose claims count above. Absent
    /// until one is needed; a broker that does not know it refuses the journal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archive: Vec<claim_archive::Seal>,
}
impl CheckpointPayload {
    /// None if the counts cannot be right.
    fn archived(&self) -> Option<u64> {
        self.archive
            .iter()
            .try_fold(0u64, |sum, seal| sum.checked_add(seal.claims))
            .filter(|sum| *sum <= MAX_ARCHIVED_CLAIMS)
    }
}
// Deliberately no Deserialize on Journal: all persisted loads must pass open().
#[derive(Debug, Clone, Serialize)]
pub struct Journal {
    version: u32,
    entries: BTreeMap<String, Entry>,
    documents: BTreeMap<String, ProtectedDocument>,
    checkpoint: Option<Signed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    archive: Vec<claim_archive::Segment>,
    // Log lines from any other generation predate this snapshot.
    #[serde(rename = "logGeneration")]
    log_generation: u64,
    #[serde(skip)]
    claims: BTreeMap<String, u64>,
    #[serde(skip)]
    changed: Changed,
}
#[derive(Debug, Clone, Default)]
struct Changed {
    // Touched keys with their value before this transaction, for rollback.
    entries: BTreeMap<String, Option<Entry>>,
    documents: BTreeMap<String, Option<ProtectedDocument>>,
    // Compaction removes entries; only a full snapshot can record that.
    rewrite: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    Resolved,
    Orphaned,
    Expired,
    Read,
}
/// What the broker must persist for the mutations since the last commit.
pub enum Change {
    None,
    Append(Vec<u8>),
    Rewrite,
}
// One log line: absolute values for every key a transaction touched, so
// replaying a line twice is harmless.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta {
    g: u64,
    #[serde(default)]
    e: BTreeMap<String, Entry>,
    #[serde(default)]
    d: BTreeMap<String, ProtectedDocument>,
}
#[derive(Deserialize)]
struct StoredJournal {
    version: u32,
    entries: BTreeMap<String, Entry>,
    #[serde(default)]
    documents: BTreeMap<String, ProtectedDocument>,
    #[serde(default)]
    checkpoint: Option<Signed>,
    #[serde(default)]
    archive: Vec<String>,
    #[serde(default, rename = "logGeneration")]
    log_generation: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProtectedDocument {
    pub revision: u64,
    pub value: Value,
}
/// Only this refusal proves that the caller's write did not commit and is
/// safe to retry after reading and revalidating the new revision.
pub const DOCUMENT_CHANGED: &str = "Protected ledger changed; reload instead of overwriting";
impl Journal {
    /// Linux dispatcher entry point; installation epochs are independent of
    /// journal compaction generations. Mac/Windows keep the existing methods.
    pub fn issue_at_epoch(&mut self, uid:u32, data_dir:&str, command:Value, trusted:bool, epoch:u64) -> Result<Receipt,String> {
        if epoch==0 {return Err("Invalid Linux installation epoch".into());}
        let id=command_key(uid,data_dir,&command)?;
        if self.entries.get(&id).is_some_and(|entry|entry.receipt.installation_epoch!=Some(epoch)) {
            return Err("Submission belongs to another installation epoch; create a fresh UI intent".into());
        }
        let mut receipt=self.issue(uid,data_dir,command,trusted)?;
        if receipt.installation_epoch!=Some(epoch) {
            self.touch_entry(&id);
            receipt.installation_epoch=Some(epoch);
            self.entries.get_mut(&id).ok_or("Missing epoch issuance entry")?.receipt=receipt.clone();
        }
        Ok(receipt)
    }
    pub fn claim_at_epoch(&mut self,uid:u32,data_dir:&str,receipt:&Receipt,nonce:&str,epoch:u64)->Result<Value,String> {
        if epoch==0 || receipt.installation_epoch!=Some(epoch) {return Err("Receipt installation epoch is stale or absent".into());}
        self.claim(uid,data_dir,receipt,nonce)
    }
    pub fn new() -> Self {
        Self {
            version: 1,
            entries: BTreeMap::new(),
            documents: BTreeMap::new(),
            checkpoint: None,
            archive: Vec::new(),
            log_generation: 0,
            claims: BTreeMap::new(),
            changed: Changed::default(),
        }
    }
    pub fn open(bytes: &[u8], public_key: &[u8]) -> Result<Self, String> {
        Self::open_with_log(bytes, &[], public_key)
    }
    /// Replay newline-terminated log lines of this snapshot's generation. A
    /// line without its newline, or one that does not parse, was never
    /// acknowledged (the broker answers only after fsync), so it is skipped.
    pub fn open_with_log(bytes: &[u8], log: &[u8], public_key: &[u8]) -> Result<Self, String> {
        if bytes.len() > JOURNAL_BYTES || log.len() > LOG_BYTES {
            return Err("Protected journal exceeds size limit".into());
        }
        let stored: StoredJournal = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut journal = Self {
            version: stored.version,
            entries: stored.entries,
            documents: stored.documents,
            checkpoint: stored.checkpoint,
            archive: stored
                .archive
                .iter()
                .map(|text| claim_archive::Segment::open(text))
                .collect::<Result<_, _>>()?,
            log_generation: stored.log_generation,
            claims: BTreeMap::new(),
            changed: Changed::default(),
        };
        let complete = log.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        for line in log[..complete].split(|&b| b == b'\n') {
            let Ok(delta) = serde_json::from_slice::<Delta>(line) else {
                continue;
            };
            if delta.g != journal.log_generation {
                continue;
            }
            journal.entries.extend(delta.e);
            journal.documents.extend(delta.d);
        }
        journal.validate(public_key)?;
        Ok(journal)
    }
    /// The smallest durable record of every mutation since the last commit.
    pub fn change(&self) -> Result<Change, String> {
        let changed = &self.changed;
        if changed.rewrite {
            return Ok(Change::Rewrite);
        }
        if changed.entries.is_empty() && changed.documents.is_empty() {
            return Ok(Change::None);
        }
        let delta = Delta {
            g: self.log_generation,
            e: changed
                .entries
                .keys()
                .filter_map(|k| self.entries.get(k).map(|e| (k.clone(), e.clone())))
                .collect(),
            d: changed
                .documents
                .keys()
                .filter_map(|k| self.documents.get(k).map(|d| (k.clone(), d.clone())))
                .collect(),
        };
        let mut line = serde_json::to_vec(&delta).map_err(|e| e.to_string())?;
        line.push(b'\n');
        Ok(Change::Append(line))
    }
    /// Full snapshot under the next generation, which retires every older log
    /// line. Call adopt_generation only once these bytes are durable.
    pub fn snapshot(&mut self) -> Result<(Vec<u8>, u64), String> {
        let previous = self.log_generation;
        let next = previous.checked_add(1).ok_or("Journal generation exhausted")?;
        self.log_generation = next;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string());
        self.log_generation = previous;
        Ok((bytes?, next))
    }
    pub fn generation(&self) -> u64 {
        self.log_generation
    }
    pub fn adopt_generation(&mut self, generation: u64) {
        self.log_generation = generation;
    }
    pub fn compaction_due(&self, at: usize) -> bool {
        self.entries.len() >= at
    }
    /// Call once the change is durable.
    pub fn committed(&mut self) {
        self.changed = Changed::default();
    }
    /// Undo an uncommitted transaction. Not possible after compaction; the
    /// broker keeps a full copy for that rare case instead.
    pub fn rollback(&mut self) -> Result<(), String> {
        let changed = std::mem::take(&mut self.changed);
        if changed.rewrite {
            return Err("Compaction cannot be rolled back".into());
        }
        for (key, old) in changed.entries {
            match old {
                Some(entry) => self.entries.insert(key, entry),
                None => self.entries.remove(&key),
            };
        }
        for (key, old) in changed.documents {
            match old {
                Some(document) => self.documents.insert(key, document),
                None => self.documents.remove(&key),
            };
        }
        Ok(())
    }
    fn touch_entry(&mut self, key: &str) {
        if !self.changed.entries.contains_key(key) {
            let old = self.entries.get(key).cloned();
            self.changed.entries.insert(key.to_string(), old);
        }
    }

    fn checkpoint_payload(&self, public_key: &[u8]) -> Result<Option<CheckpointPayload>, String> {
        self.checkpoint
            .as_ref()
            .map(|signed| {
                let payload: CheckpointPayload =
                    serde_json::from_value(verify(public_key, signed)?)
                        .map_err(|e| e.to_string())?;
                if payload.domain != DOMAIN
                    || payload.kind != "checkpoint"
                    || payload.generation == 0
                    || payload.claims.len() > MAX_CHECKPOINT_CLAIMS
                    || payload.claims.keys().any(|k| {
                        k.len() != 64
                            || !k
                                .bytes()
                                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
                    || payload
                        .resolved
                        .checked_add(payload.orphaned)
                        .and_then(|n| n.checked_add(payload.expired))
                        != Some(payload.folded)
                    || payload.resolved.checked_add(payload.orphaned)
                        != payload
                            .archived()
                            .and_then(|n| n.checked_add(payload.claims.len() as u64))
                {
                    return Err("Invalid protected checkpoint".into());
                }
                Ok(payload)
            })
            .transpose()
    }

    /// Whether this submission was used, however long ago.
    fn consumed(&self, key: &str) -> bool {
        self.claims.contains_key(key) || self.archive.iter().any(|segment| segment.contains(key))
    }
    /// Why one live entry may leave the journal at the next compaction.
    fn fold(entry: &Entry, now: u64) -> Option<Fold> {
        let read = only_reads(&entry.receipt.command);
        if entry.claimed && entry.outcome.is_some() {
            Some(if read { Fold::Read } else { Fold::Resolved })
        } else if entry.claimed
            && entry.claimed_at != 0
            && now.saturating_sub(entry.claimed_at) > ORPHAN_GRACE_MS
        {
            Some(if read { Fold::Read } else { Fold::Orphaned })
        } else if !entry.claimed
            && entry.issued_at != 0
            && now.saturating_sub(entry.issued_at) > UNCLAIMED_TTL_MS
        {
            Some(Fold::Expired)
        } else {
            None
        }
    }
    /// Whether compaction at this threshold would retire at least one entry.
    /// A plain scan: at the threshold with nothing yet foldable, every write
    /// would otherwise repeat the full validation, checkpoint parse and journal
    /// copy (hundreds of milliseconds each) for a compaction that changes nothing.
    pub fn compaction_would_fold(&self, at: usize) -> bool {
        if self.entries.len() < at {
            return false;
        }
        let now = now_ms();
        self.entries.values().any(|entry| Self::fold(entry, now).is_some())
    }
    pub fn compact_if_due(&mut self, key: &Ed25519KeyPair, at: usize) -> Result<bool, String> {
        if !self.compaction_would_fold(at) {
            return Ok(false);
        }
        let before = self.entries.len();
        self.compact(key)?;
        Ok(self.entries.len() < before)
    }

    /// Only commit after the signature and size checks succeed. The broker
    /// persists the entire candidate journal atomically before acknowledging it.
    pub fn compact(&mut self, key: &Ed25519KeyPair) -> Result<(), String> {
        self.validate(key.public_key().as_ref())?;
        let previous = self.checkpoint_payload(key.public_key().as_ref())?;
        let mut payload = previous.unwrap_or(CheckpointPayload {
            domain: DOMAIN.into(),
            kind: "checkpoint".into(),
            generation: 0,
            claims: BTreeMap::new(),
            folded: 0,
            resolved: 0,
            orphaned: 0,
            expired: 0,
            archive: Vec::new(),
        });
        let now = now_ms();
        let mut removed = Vec::new();
        for (id, entry) in &self.entries {
            let counter = match Self::fold(entry, now) {
                Some(Fold::Resolved) => {
                    payload.claims.insert(id.clone(), entry.claimed_at);
                    &mut payload.resolved
                }
                Some(Fold::Orphaned) => {
                    payload.claims.insert(id.clone(), entry.claimed_at);
                    &mut payload.orphaned
                }
                Some(Fold::Expired | Fold::Read) => &mut payload.expired,
                None => continue,
            };
            *counter = counter
                .checked_add(1)
                .ok_or("Checkpoint counter exhausted")?;
            payload.folded = payload
                .folded
                .checked_add(1)
                .ok_or("Checkpoint counter exhausted")?;
            removed.push(id.clone());
        }
        if removed.is_empty() {
            return Ok(());
        }
        let mut archive = self.archive.clone();
        if payload.claims.len() > MAX_CHECKPOINT_CLAIMS {
            let segment = claim_archive::Segment::new(payload.claims.keys())?;
            // One that stays and shares a shortened key would keep the saved
            // journal from loading.
            if self.entries.keys().any(|id| !payload.claims.contains_key(id) && segment.contains(id)) {
                return Err("Claim archive conflicts with a live submission".into());
            }
            payload.archive.push(segment.seal());
            if payload.archived().is_none() {
                return Err("Protected checkpoint capacity reached; no claims were evicted".into());
            }
            payload.claims.clear();
            archive.push(segment);
        }
        payload.generation = payload
            .generation
            .checked_add(1)
            .ok_or("Checkpoint generation exhausted")?;
        let signed = sign(
            key,
            &serde_json::to_value(&payload).map_err(|e| e.to_string())?,
        )?;
        if signed.payload.len() > MAX_BYTES {
            return Err(
                "Protected checkpoint exceeds signature size limit; no claims were evicted".into(),
            );
        }
        for id in removed {
            self.entries.remove(&id);
        }
        self.changed.rewrite = true;
        self.claims = payload.claims;
        self.archive = archive;
        self.checkpoint = Some(signed);
        Ok(())
    }

    pub fn read_document(
        &self,
        uid: u32,
        data_dir: &str,
        name: &str,
        trusted: bool,
    ) -> Result<ProtectedDocument, String> {
        let key = broker_document_key(uid, data_dir, name, trusted)?;
        Ok(self
            .documents
            .get(&key)
            .cloned()
            .unwrap_or(ProtectedDocument {
                revision: 0,
                value: Value::Null,
            }))
    }
    pub fn write_document(
        &mut self,
        uid: u32,
        data_dir: &str,
        name: &str,
        expected: u64,
        value: Value,
        trusted: bool,
    ) -> Result<ProtectedDocument, String> {
        let key = broker_document_key(uid, data_dir, name, trusted)?;
        self.store_document(key, expected, value)
    }
    fn store_document(
        &mut self,
        key: String,
        expected: u64,
        value: Value,
    ) -> Result<ProtectedDocument, String> {
        if self.documents.get(&key).map_or(0, |d| d.revision) != expected {
            return Err(DOCUMENT_CHANGED.into());
        }
        if !value.is_object() {
            return Err("Protected ledger must be an object".into());
        }
        let document = ProtectedDocument {
            revision: expected.checked_add(1).ok_or("Ledger revision exhausted")?,
            value,
        };
        if !self.changed.documents.contains_key(&key) {
            let old = self.documents.get(&key).cloned();
            self.changed.documents.insert(key.clone(), old);
        }
        self.documents.insert(key, document.clone());
        Ok(document)
    }
    pub fn finish(
        &mut self,
        uid: u32,
        data_dir: &str,
        key: &str,
        outcome: Value,
        trusted: bool,
    ) -> Result<Value, String> {
        if !trusted {
            return Err("Only the pinned daemon may report execution outcomes".into());
        }
        if !matches!(outcome["status"].as_str(), Some("succeeded" | "rejected"))
            || outcome.to_string().len() > 16_000
        {
            return Err("Invalid execution outcome".into());
        }
        if self.consumed(key) {
            return Err(
                "Submission was archived after its execution window; outcome not recorded".into(),
            );
        }
        if !self.entries.contains_key(key) {
            return Err("Unknown submission".into());
        }
        self.touch_entry(key);
        let entry = self.entries.get_mut(key).ok_or("Unknown submission")?;
        if entry.receipt.uid != uid || entry.receipt.data_dir != data_dir || !entry.claimed {
            return Err("Submission was not claimed by this scope".into());
        }
        if let Some(old) = &entry.outcome {
            if old != &outcome {
                return Err("Execution outcome is already recorded".into());
            }
        }
        entry.outcome = Some(outcome.clone());
        Ok(outcome)
    }
    pub fn validate(&mut self, public_key: &[u8]) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported protected journal version".into());
        }
        let (claims, archive) = self
            .checkpoint_payload(public_key)?
            .map(|p| (p.claims, p.archive))
            .unwrap_or_default();
        if !self.archive.iter().map(claim_archive::Segment::seal).eq(archive) {
            return Err("Claim archive does not match its signed checkpoint".into());
        }
        self.claims = claims;
        for (key, entry) in &self.entries {
            if self.consumed(key) || (!entry.claimed && entry.outcome.is_some()) {
                return Err("Invalid live/checkpoint state".into());
            }
            if *key
                != stored_command_key(
                    entry.receipt.uid,
                    &entry.receipt.data_dir,
                    &entry.receipt.command,
                )?
                || *key != entry.receipt.key
            {
                return Err("Invalid protected journal entry".into());
            }
        }
        Ok(())
    }
    pub fn issue(
        &mut self,
        uid: u32,
        data_dir: &str,
        command: Value,
        trusted: bool,
    ) -> Result<Receipt, String> {
        if !trusted {
            return Err("Only the pinned installed UI may record a submission or decision.".into());
        }
        if self.version != 1 {
            return Err("Unsupported provenance journal version".into());
        }
        if !absolute_scope(data_dir) || data_dir.len() > 4096 || data_dir.contains('\0') {
            return Err("Invalid data directory".into());
        }
        // Old task-action receipts used one key for every action at a task
        // revision. Preserve those replay barriers while allowing a different
        // explicitly signed action to use its new action-qualified key.
        let phone_intent = phone::phone_key(uid, data_dir, &command).is_some();
        let content_preflight = content_bound_startup_preflight(&command);
        if !phone_intent && command["cmd"] == "assistant_task_action" && command.get("provenanceRequestId").is_some() {
            let mut legacy = command.clone();
            legacy.as_object_mut().unwrap().remove("provenanceRequestId");
            let legacy_key = command_key(uid, data_dir, &legacy)?;
            if self.consumed(&legacy_key) {
                return Err("Historical task submission was consumed and its action is unavailable; reconcile the task before resubmitting.".into());
            }
            if self.entries.get(&legacy_key).is_some_and(|entry| entry.receipt.command["args"]["action"] == command["args"]["action"] && (!content_preflight || entry.claimed)) {
                return Err("This task action already has a protected legacy submission; do not resubmit automatically.".into());
            }
            if content_preflight {
                let mut qualified = command.clone();
                qualified["provenanceRequestId"] = json!("task-action:revise_startup");
                let previous_key = command_key(uid, data_dir, &qualified)?;
                if self.consumed(&previous_key) || self.entries.get(&previous_key).is_some_and(|entry| entry.claimed) {
                    return Err("This startup check has a consumed protected submission; reconcile the task before checking another plan.".into());
                }
                // Only unclaimed startup checks may migrate to content-bound
                // keys. Retain their original receipts unchanged. Preflight
                // never dispatches a worker; its successful proposal mutation
                // advances the task revision by compare-and-swap, so competing
                // old/new receipts cannot both revise the same task revision.
            }
        }
        // A still-running older UI must not replay an action already issued
        // under the new qualified key either.
        if command["cmd"] == "assistant_task_action" && command.get("provenanceRequestId").is_none() {
            if let Some(action) = command["args"]["action"].as_str() {
                let mut qualified = command.clone();
                qualified["provenanceRequestId"] = json!(format!("task-action:{action}"));
                let qualified_key = command_key(uid, data_dir, &qualified)?;
                if self.consumed(&qualified_key) || self.entries.contains_key(&qualified_key) {
                    return Err("This task action already has a protected action-qualified submission; do not resubmit automatically.".into());
                }
            }
        }
        let key = command_key(uid, data_dir, &command)?;
        if self.consumed(&key) {
            return Err("Submission ID was already consumed; retry with a new request ID".into());
        }
        let now = now_ms();
        if let Some(old) = self.entries.get(&key) {
            if old.receipt.uid != uid
                || old.receipt.data_dir != data_dir
                || old.receipt.command != command
            {
                return Err("Submission ID conflicts with protected original content".into());
            }
            if old.claimed
                || old.issued_at == 0
                || now.saturating_sub(old.issued_at) <= UNCLAIMED_TTL_MS
            {
                return Ok(old.receipt.clone());
            }
        }
        if self.entries.len() >= 100_000 && !self.entries.contains_key(&key) {
            return Err("Protected journal capacity reached; no records were evicted".into());
        }
        let mut token = [0u8; 16];
        SystemRandom::new()
            .fill(&mut token)
            .map_err(|_| "Could not generate issuance token")?;
        let receipt = Receipt {
            uid,
            data_dir: data_dir.into(),
            command,
            key: key.clone(),
            issuance_id: Some(B64.encode(token)),
            installation_epoch: None,
        };
        self.touch_entry(&key);
        self.entries.insert(
            key,
            Entry {
                receipt: receipt.clone(),
                claimed: false,
                outcome: None,
                issued_at: now,
                claimed_at: 0,
            },
        );
        Ok(receipt)
    }
    pub fn claim(
        &mut self,
        uid: u32,
        data_dir: &str,
        receipt: &Receipt,
        nonce: &str,
    ) -> Result<Value, String> {
        if retired_device_command(&receipt.command) {
            return Err("Retired device command cannot be claimed".into());
        }
        if uid != receipt.uid || data_dir != receipt.data_dir {
            return Err("Receipt belongs to another user or data directory".into());
        }
        if nonce.len() != 32 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Invalid claim challenge".into());
        }
        if self.consumed(&receipt.key) {
            return Err("Submission already consumed; execution outcome may be uncertain. Do not retry automatically.".into());
        }
        if self.entries.contains_key(&receipt.key) {
            self.touch_entry(&receipt.key);
        }
        let entry = self
            .entries
            .get_mut(&receipt.key)
            .ok_or("No protected original submission exists")?;
        if &entry.receipt != receipt {
            return Err("Receipt does not match protected original content".into());
        }
        if entry.claimed {
            return Err("Submission already consumed; execution outcome may be uncertain. Do not retry automatically.".into());
        }
        if entry.issued_at != 0 && now_ms().saturating_sub(entry.issued_at) > UNCLAIMED_TTL_MS {
            return Err(
                "Submission expired before it was claimed; request a fresh issuance".into(),
            );
        }
        entry.claimed = true;
        entry.claimed_at = now_ms();
        Ok(json!({"domain":DOMAIN,"kind":"claim","nonce":nonce,"receipt":receipt}))
    }
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
fn absolute_scope(folder: &str) -> bool {
    // Service admission separately requires the exact canonical filesystem path.
    // Receipts also need to round-trip on other hosts for audit and verification.
    folder.starts_with('/') || (folder.as_bytes().get(0).is_some_and(u8::is_ascii_alphabetic)
        && folder.as_bytes().get(1)==Some(&b':') && folder.as_bytes().get(2)==Some(&b'/'))
}
fn broker_document_key(uid: u32, data_dir: &str, name: &str, trusted: bool) -> Result<String, String> {
    if !trusted {
        return Err("Protected ledgers require the pinned daemon".into());
    }
    // This ledger has typed transitions. Neither generic broker operation
    // may read it, replace a pending match, or rewind a local removal.
    if matches!(name, alfred_membership::LEDGER | alfred_membership::ROSTER | alfred_membership::CHECKPOINTS | alfred_membership::INSTALLATION) {
        return Err("Alfred membership requires a device check".into());
    }
    document_key(uid, data_dir, name)
}
fn document_key(uid: u32, data_dir: &str, name: &str) -> Result<String, String> {
    if !absolute_scope(data_dir)
        || !matches!(
            name,
            "personal-assistants.json"
                | "alfred-history-v1.json"
                | "alfred-jobs-v1.json"
                | "alfred-home-jobs-v1.json"
                | alfred_membership::LEDGER
                | alfred_membership::ROSTER
                | alfred_membership::CHECKPOINTS
                | alfred_membership::INSTALLATION
                | "computer-enabled.json"
                | "driver-preview-enabled.json"
                // ApexDriver's per-capability switches (decide, supervised, voice).
                | "driver-capabilities.json"
                | "assistant-tasks-v1.json"
                | "assistant-conversations-v1.json"
                | "room-authority-v1.json"
                | "personal-machine.json"
                | "project-memory-v1.json"
                | "room-runners-v1.json"
                | "thread-git-v1.json" | "triage-reviews-v1.json"
                | "pr-watch-v1.json"
                | "print-grants-v1.json"
                | "devices.json"
        )
    {
        return Err("Not a protected ledger name".into());
    }
    serde_json::to_string(&(uid, data_dir, name)).map_err(|e| e.to_string())
}
/// This is deliberately smaller than the host command API. New privileged verbs
/// fail closed here until their identity and replay key have been specified.
pub fn protected(name: &str) -> bool {
    matches!(
        name,
        "computer_setup" | "computer_set_enabled" | "computer_set_app_prompts" | "computer_set_action_labels"
            // Shared desktop/terminal intents use the same exact receipt and
            // replay boundary. Peer admission still validates app/CLI identity.
            | "agent_profile_save" | "provider_setup_begin" | "backend_stop"
            // The delivery id handles retries. The receipt signs the entire
            // create/revoke command, including both independently chosen limits.
            | "print_grant_create" | "print_grant_revoke"
            | "assistant_message"
            | "assistant_task_action"
            | "personal_send"
            | "personal_send_checked"
            | "personal_admin_trust_set"
            | "personal_admin_execute"
            | "personal_admin_undo"
            | "personal_ship"
            | "personal_decide"
            | "personal_chat_reply_checked"
            | "personal_decide_checked"
            | "personal_decide_always"
            | "room_post"
            | "room_post_to"
            | "room_turn"
            | "room_decide"
            | "room_answer"
            | "personal_create"
            | "personal_configure"
            | "personal_workspace_configure"
            | "personal_avatar_generate"
            | "personal_avatar_cancel"
            | "personal_handoff_select"
            | "personal_handoff_control"
            | "personal_project_delegate"
            | "personal_project_delegate_ui"
            | "personal_project_propose_ui"
            | "personal_rule_add"
            | "personal_permission_set"
            | "personal_rule_remove"
            | "personal_project_request"
            | "personal_project_bridge"
            | "personal_machine_link"
            | "personal_machine_service"
            | "personal_machine_copy"
            // The phone bridge changes what can reach the assistant, so the
            // installed UI is the only place it is turned on or tested.
            | "personal_sendblue_configure"
            | "personal_sendblue_test"
            | "personal_sendblue_disconnect"
            | "personal_machine_unlink"
            | "personal_machine_claim"
            | "personal_machine_allow"
            | "personal_pause"
            | "personal_cancel"
            | "personal_cancel_checked"
            | "personal_task_lifecycle"
            | "project_task_lifecycle"
            | "personal_todo"
            | "personal_transfer"
            | "personal_archive"
            | "personal_reply_cancel"
            | "personal_schedule_cancel"
            | "personal_watch_set"
            | "personal_proposal_decide"
            // Mints the session for the person's browser surface: one receipt, not one per frame.
            | "personal_browser_session"
            | "room_create"
            | "room_set_trashed"
            | "room_import"
            | "room_fork"
            | "sub_thread_create"
            | "linked_thread_query"
            | "chat_promote"
            | "room_update_participant"
            | "room_add_participant"
            | "room_remove_participant"
            | "room_set_options"
            | "room_forget_allowed"
            | "project_triage_feedback" | "project_triage_queue" | "project_triage_diff" | "project_triage_review"
            | "project_triage_reviewers" | "project_triage_dispatch_review" | "project_triage_merge" | "project_triage_ready" | "room_thread_git_action" | "room_runner_start" | "room_runner_action" | "room_set_plan"
            | "room_mount"
            | "personal_memory_add"
            | "personal_memory_correct"
            | "personal_memory_forget"
            | "project_memory_save"
            | "project_memory_forget"
            | "project_memory_stage"
            | "project_memory_promote"
            // Bound to the UI's delivery ID like room actions; the host also
            // refuses changed content under the same ledger import.
            | "legacy_import_apply"
            | "devices_add" | "pair_approve"
            // Marks one daemon connection as allowed to search. The receipt is
            // one-use and bound to a fresh delivery id; the host ties the
            // grant to the connection that executes it.
            | "search_open" | "refresh_tool_servers"
            | "deck_viewer_offer" | "alfred_selection"
            // Open on the Mac; on Linux the local window proves them with a
            // receipt because they can raise access (apex-host
            // `attested_on_linux`). Keyed by a fresh delivery id like rooms.
            | "session_save" | "settings_save" | "folder_accept"
            | "settings_code_mode_set" | "settings_agent_copies_set" | "settings_skills_set" | "skill_save" | "skill_delete" | "monitor_watch_save" | "provider_save"
    )
}
/// Commands that only read. Code Review sends the first one every 15 seconds to
/// 2 minutes for each project on screen, and doing one twice changes nothing. So
/// compaction keeps no claim for them. Their old receipts stay unusable: a claim
/// needs the live entry, and issuing the same ID again signs another receipt.
/// A phone's key names its connection and request but not the command, so its
/// reads do keep a claim: the same request could come back as another command.
fn only_reads(command: &Value) -> bool {
    matches!(
        command["cmd"].as_str(),
        Some("project_triage_queue" | "project_triage_diff" | "project_triage_reviewers")
    ) && !command["provenanceRequestId"].as_str().is_some_and(phone::is_phone_id)
}
fn content_bound_startup_preflight(command: &Value) -> bool {
    command["cmd"] == "assistant_task_action"
        && command["args"]["action"] == "revise_startup"
        && command["provenanceRequestId"] == "task-action:revise_startup:content-v1"
}
fn retired_device_command(command: &Value) -> bool {
    matches!(command["cmd"].as_str(), Some("devices_set_tier" | "devices_set_threads"))
}

fn command_key(uid: u32, data_dir: &str, command: &Value) -> Result<String, String> {
    let name = command["cmd"].as_str().ok_or("Missing command")?;
    if !protected(name) {
        return Err("Command cannot acquire submission authority".into());
    }
    stored_command_key(uid, data_dir, command)
}

// Historical entries retain their original binding after command retirement.
fn stored_command_key(uid: u32, data_dir: &str, command: &Value) -> Result<String, String> {
    let name = command["cmd"].as_str().ok_or("Missing command")?;
    if !protected(name) && !retired_device_command(command) {
        return Err("Command cannot acquire submission authority".into());
    }
    if command
        .as_object()
        .is_none_or(|o| o.len() != 2 && !(o.len() == 3 && o.contains_key("provenanceRequestId")))
        || !command["args"].is_object()
    {
        return Err("Expected exactly cmd and args".into());
    }
    if let Some(key) = phone::phone_key(uid, data_dir, command) { return key; }
    let args = &command["args"];
    // Atomic Always approvals retain their UI request ID across retries, just
    // like one-shot decisions; the journal binds the entire grant to that ID.
    let id = if name.starts_with("room_")
        || !matches!(
            name,
            "assistant_message" | "personal_send" | "personal_send_checked" | "personal_decide" | "personal_chat_reply_checked" | "personal_decide_checked" | "personal_decide_always" | "assistant_task_action" | "personal_handoff_select" | "personal_handoff_control"
        ) {
        json!(command["provenanceRequestId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 200)
            .ok_or("Missing room action submission ID")?)
    } else if name == "assistant_task_action" {
        let task = args["taskId"].as_str().filter(|s| !s.is_empty()).ok_or("Missing task ID")?;
        let revision = args["revision"].as_u64().ok_or("Missing task revision")?;
        if let Some(delivery) = command.get("provenanceRequestId") {
            let action = args["action"].as_str().filter(|s| !s.is_empty() && s.len() <= 200).ok_or("Missing task action")?;
            if content_bound_startup_preflight(command) {
                // The explicit version marker keeps every existing receipt's
                // key stable. The broker hashes all plan content itself; the
                // renderer cannot select a key or substitute unsigned fields.
                json!([task, revision, action, "content-v1", args])
            } else {
                if delivery.as_str() != Some(format!("task-action:{action}").as_str()) { return Err("Task action submission ID does not match its action".into()); }
                json!([task, revision, action])
            }
        } else {
            // Existing receipts must retain their original key across upgrades.
            json!([task, revision])
        }
    } else {
        json!(args["requestId"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 200)
            .ok_or("Missing request ID")?)
    };
    // Scope is explicit; identity/project fields remain bound in the exact receipt
    // too. Same request ID cannot be reissued with a different assistant or text.
    let binding =
        serde_json::to_vec(&(DOMAIN, uid, data_dir, name, id)).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", Sha256::digest(binding)))
}

pub fn new_key() -> Result<Ed25519KeyPair, String> {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| "Key generation failed")?;
    Ed25519KeyPair::from_pkcs8(document.as_ref()).map_err(|_| "Invalid key".into())
}
pub fn sign(key: &Ed25519KeyPair, value: &Value) -> Result<Signed, String> {
    let payload = serde_json::to_string(value).map_err(|e| e.to_string())?;
    Ok(Signed {
        signature: B64.encode(key.sign(payload.as_bytes()).as_ref()),
        payload,
    })
}
pub fn verify(key: &[u8], signed: &Signed) -> Result<Value, String> {
    if signed.payload.len() > MAX_BYTES {
        return Err("Receipt too large".into());
    }
    let signature = B64
        .decode(&signed.signature)
        .map_err(|_| "Invalid signature encoding")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(signed.payload.as_bytes(), &signature)
        .map_err(|_| "Invalid provenance signature")?;
    serde_json::from_str(&signed.payload).map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::KeyPair;
    use serde_json::json;

    fn command(text: &str) -> serde_json::Value {
        json!({"cmd":"assistant_message","args":{"requestId":"r1","workspaceId":"p1","hostId":"h1","conversationId":"c1","cwd":"/project","text":text}})
    }

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn retired_device_receipts_load_without_granting_authority() {
        let key = new_key().unwrap();
        for name in ["devices_set_tier", "devices_set_threads"] {
            let mut journal = Journal::new();
            let command = json!({"cmd":name,"args":{},"provenanceRequestId":"old-id"});
            let binding = serde_json::to_vec(&(DOMAIN, 501, "/data", name, "old-id")).unwrap();
            let id = format!("{:x}", Sha256::digest(binding));
            let receipt = Receipt { uid: 501, data_dir: "/data".into(), command: command.clone(),
                key: id.clone(), issuance_id: None, installation_epoch: None };
            journal.entries.insert(id, Entry { receipt: receipt.clone(), claimed: false,
                issued_at: now_ms(), claimed_at: 0, outcome: None });
            let mut reopened = Journal::open(&serde_json::to_vec(&journal).unwrap(), key.public_key().as_ref()).unwrap();
            assert!(reopened.issue(501, "/data", command, true).is_err());
            assert!(reopened.claim(501, "/data", &receipt, NONCE).is_err());
        }
    }

    fn claimed(journal: &mut Journal) -> Receipt {
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        receipt
    }

    fn snapshot(journal: &mut Journal) -> Vec<u8> {
        let (bytes, generation) = journal.snapshot().unwrap();
        journal.adopt_generation(generation);
        journal.committed();
        bytes
    }

    #[test]
    fn rollback_restores_every_touched_key() {
        let mut journal = Journal::new();
        let kept = claimed(&mut journal);
        journal
            .write_document(501, "/data", "devices.json", 0, json!({"version":1}), true)
            .unwrap();
        journal.committed();
        let before = serde_json::to_value(&journal).unwrap();
        journal
            .finish(501, "/data", &kept.key, json!({"status":"succeeded"}), true)
            .unwrap();
        journal
            .write_document(501, "/data", "devices.json", 1, json!({"version":2}), true)
            .unwrap();
        journal
            .write_document(501, "/data", "room-runners-v1.json", 0, json!({}), true)
            .unwrap();
        let mut other = command("other");
        other["args"]["requestId"] = json!("r9");
        let fresh = journal.issue(501, "/data", other, true).unwrap();
        journal.claim(501, "/data", &fresh, NONCE).unwrap();
        journal.rollback().unwrap();
        assert_eq!(serde_json::to_value(&journal).unwrap(), before);
        assert!(matches!(journal.change().unwrap(), Change::None));
    }

    fn append(log: &mut Vec<u8>, journal: &mut Journal) {
        match journal.change().unwrap() {
            Change::Append(line) => log.extend(line),
            Change::None => {}
            Change::Rewrite => panic!("expected an appendable change"),
        }
        journal.committed();
    }

    #[test]
    fn appended_changes_replay_onto_the_snapshot() {
        let key = new_key().unwrap();
        let public = key.public_key().as_ref().to_vec();
        let mut journal = Journal::new();
        let base = snapshot(&mut journal);
        let mut log = Vec::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        append(&mut log, &mut journal);
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        append(&mut log, &mut journal);
        journal
            .finish(501, "/data", &receipt.key, json!({"status":"succeeded"}), true)
            .unwrap();
        journal
            .write_document(501, "/data", "devices.json", 0, json!({"version":1}), true)
            .unwrap();
        append(&mut log, &mut journal);
        assert_eq!(log.iter().filter(|&&b| b == b'\n').count(), 3);
        // Reads are never recorded.
        journal.read_document(501, "/data", "devices.json", true).unwrap();
        assert!(matches!(journal.change().unwrap(), Change::None));

        let restored = Journal::open_with_log(&base, &log, &public).unwrap();
        assert_eq!(
            serde_json::to_value(&restored).unwrap(),
            serde_json::to_value(&journal).unwrap()
        );
        // Each line holds absolute values, so replaying it twice changes nothing.
        let doubled = [log.clone(), log.clone()].concat();
        let again = Journal::open_with_log(&base, &doubled, &public).unwrap();
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&journal).unwrap()
        );
        let mut again = again;
        assert!(again
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("already consumed"));
    }

    #[test]
    fn torn_log_tail_is_ignored() {
        let key = new_key().unwrap();
        let public = key.public_key().as_ref().to_vec();
        let mut journal = Journal::new();
        let base = snapshot(&mut journal);
        let mut log = Vec::new();
        let first = journal.issue(501, "/data", command("one"), true).unwrap();
        append(&mut log, &mut journal);
        let mut second = command("two");
        second["args"]["requestId"] = json!("r2");
        journal.issue(501, "/data", second, true).unwrap();
        let Change::Append(line) = journal.change().unwrap() else { panic!() };
        // Crash mid-write: half a line, no newline, never acknowledged.
        log.extend(&line[..line.len() / 2]);
        let restored = Journal::open_with_log(&base, &log, &public).unwrap();
        assert_eq!(restored.entries.len(), 1);
        assert!(restored.entries.contains_key(&first.key));
        // A garbled but terminated line is skipped the same way.
        log.extend(b"\n");
        assert_eq!(Journal::open_with_log(&base, &log, &public).unwrap().entries.len(), 1);
    }

    #[test]
    fn a_new_snapshot_retires_older_log_lines() {
        let key = new_key().unwrap();
        let public = key.public_key().as_ref().to_vec();
        let mut journal = Journal::new();
        snapshot(&mut journal);
        let mut log = Vec::new();
        let receipt = claimed(&mut journal);
        append(&mut log, &mut journal);
        journal
            .finish(501, "/data", &receipt.key, json!({"status":"succeeded"}), true)
            .unwrap();
        append(&mut log, &mut journal);
        journal.compact(&key).unwrap();
        assert!(matches!(journal.change().unwrap(), Change::Rewrite));
        let base = snapshot(&mut journal);
        // Crash after the snapshot but before the log was emptied: replaying
        // the old lines would resurrect a folded entry beside its checkpoint.
        let mut restored = Journal::open_with_log(&base, &log, &public).unwrap();
        assert!(restored.entries.is_empty());
        assert!(restored
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("already consumed"));
    }

    #[test]
    fn journals_without_a_generation_still_open() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        let mut old = serde_json::to_value(&journal).unwrap();
        old.as_object_mut().unwrap().remove("logGeneration");
        let restored = Journal::open(&serde_json::to_vec(&old).unwrap(), key.public_key().as_ref())
            .unwrap();
        assert!(restored.entries.contains_key(&receipt.key));
    }

    #[test]
    fn compaction_preserves_claim_set_and_rejects_replay() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        journal.compact(&key).unwrap();
        assert!(journal.entries.is_empty());
        let mut restored = Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            key.public_key().as_ref(),
        )
        .unwrap();
        assert!(restored
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("already consumed"));
        // Repeated compaction must retain previous claims too.
        restored.compact(&key).unwrap();
        assert!(restored.claim(501, "/data", &receipt, NONCE).is_err());
    }

    #[test]
    fn compaction_never_reissues_a_consumed_submission() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"rejected"}),
                true,
            )
            .unwrap();
        journal.compact(&key).unwrap();
        assert!(journal
            .issue(501, "/data", command("hello"), true)
            .unwrap_err()
            .contains("already consumed"));
        assert!(journal
            .issue(501, "/data", command("changed"), true)
            .is_err());
        let mut other = command("new");
        other["args"]["requestId"] = json!("r2");
        assert!(journal.issue(501, "/data", other, true).is_ok());
    }

    #[test]
    fn compaction_leaves_live_unclaimed_receipts_claimable() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        assert!(journal.entries[&receipt.key].issued_at > 0);
        journal.compact(&key).unwrap();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
    }

    #[test]
    fn compaction_does_not_fold_recent_unresolved_claims() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        assert!(journal.entries[&receipt.key].claimed_at > 0);
        journal.compact(&key).unwrap();
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        // Legacy unknown-age claims must also remain finishable.
        let mut legacy = Journal::new();
        let r = claimed(&mut legacy);
        legacy.entries.get_mut(&r.key).unwrap().claimed_at = 0;
        legacy.compact(&key).unwrap();
        legacy
            .finish(501, "/data", &r.key, json!({"status":"succeeded"}), true)
            .unwrap();
    }

    #[test]
    fn archived_submission_finish_is_reported_not_silently_dropped() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal.entries.get_mut(&receipt.key).unwrap().claimed_at = 1;
        journal.compact(&key).unwrap();
        assert!(journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true
            )
            .unwrap_err()
            .contains("archived"));
        assert!(journal
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("already consumed"));
    }

    #[test]
    fn checkpoint_signature_is_verified_on_load() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        journal.compact(&key).unwrap();
        let bytes = serde_json::to_vec(&journal).unwrap();
        assert!(Journal::open(&bytes, new_key().unwrap().public_key().as_ref()).is_err());
        let mut altered: Value = serde_json::from_slice(&bytes).unwrap();
        altered["checkpoint"]["payload"] = json!(altered["checkpoint"]["payload"]
            .as_str()
            .unwrap()
            .replace("checkpoint", "tampered"));
        assert!(Journal::open(
            &serde_json::to_vec(&altered).unwrap(),
            key.public_key().as_ref()
        )
        .is_err());
    }

    #[test]
    fn expired_unclaimed_receipt_fails_closed_and_can_be_reissued() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal.entries.get_mut(&receipt.key).unwrap().issued_at = 1;
        journal.compact(&key).unwrap();
        assert!(journal.claim(501, "/data", &receipt, NONCE).is_err());
        let fresh = journal.issue(501, "/data", command("hello"), true).unwrap();
        assert_ne!(fresh, receipt);
        assert!(journal.claim(501, "/data", &receipt, NONCE).is_err());
        journal.claim(501, "/data", &fresh, NONCE).unwrap();
    }

    #[test]
    fn compact_if_due_is_testable_with_a_low_threshold() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        assert!(!journal.compact_if_due(&key, 2).unwrap());
        assert!(journal.compact_if_due(&key, 1).unwrap());
        assert!(journal.entries.is_empty());
        assert!(journal.issue(501, "/data", command("hello"), true).is_err());
    }

    // Regression: at the threshold with only fresh, unresolved claims, every
    // write re-ran validation, checkpoint parsing and a full journal copy for a
    // compaction that retired nothing. The attempt is now skipped outright and
    // still runs as soon as one entry can fold.
    #[test]
    fn compaction_attempt_with_nothing_foldable_is_skipped_until_an_entry_can_fold() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let first = claimed(&mut journal);
        let mut second = command("second");
        second["args"]["requestId"] = json!("r2");
        let receipt = journal.issue(501, "/data", second, true).unwrap();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        journal.committed();
        assert!(journal.compaction_due(2));
        assert!(!journal.compaction_would_fold(2));
        assert!(!journal.compact_if_due(&key, 2).unwrap());
        assert!(matches!(journal.change().unwrap(), Change::None));
        assert!(journal.checkpoint.is_none());
        assert_eq!(journal.entries.len(), 2);
        journal
            .finish(501, "/data", &first.key, json!({"status":"succeeded"}), true)
            .unwrap();
        assert!(journal.compaction_would_fold(2));
        assert!(journal.compact_if_due(&key, 2).unwrap());
        assert!(matches!(journal.change().unwrap(), Change::Rewrite));
        assert_eq!(journal.entries.len(), 1);
        assert!(journal.claims.contains_key(&first.key));
    }

    #[test]
    fn legacy_journal_without_checkpoint_or_timestamps_remains_usable() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        let mut value = serde_json::to_value(&journal).unwrap();
        value.as_object_mut().unwrap().remove("checkpoint");
        let entry = value["entries"][&receipt.key].as_object_mut().unwrap();
        entry.remove("issued_at");
        entry.remove("claimed_at");
        entry
            .get_mut("receipt")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("issuanceId");
        let mut receipt = receipt;
        receipt.issuance_id = None;
        let mut restored = Journal::open(
            &serde_json::to_vec(&value).unwrap(),
            key.public_key().as_ref(),
        )
        .unwrap();
        restored.compact(&key).unwrap();
        restored
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
    }

    #[test]
    fn signed_malformed_checkpoint_and_live_overlap_are_rejected() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        let entry = journal.entries[&receipt.key].clone();
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        journal.compact(&key).unwrap();
        let original = journal.checkpoint.clone().unwrap();
        for field in ["domain", "kind", "generation", "resolved"] {
            let mut payload = verify(key.public_key().as_ref(), &original).unwrap();
            payload[field] = match field {
                "domain" | "kind" => json!("wrong"),
                _ => json!(0),
            };
            journal.checkpoint = Some(sign(&key, &payload).unwrap());
            assert!(Journal::open(
                &serde_json::to_vec(&journal).unwrap(),
                key.public_key().as_ref()
            )
            .is_err());
        }
        journal.checkpoint = Some(original);
        journal.entries.insert(receipt.key, entry);
        assert!(Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            key.public_key().as_ref()
        )
        .is_err());
    }

    #[test]
    fn compaction_relieves_the_live_entry_limit_without_forgetting_claims() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let first = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &first.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        for i in 1..100_000 {
            let mut c = command("hello");
            c["args"]["requestId"] = json!(format!("request-{i}"));
            journal.issue(501, "/data", c, true).unwrap();
        }
        let mut extra = command("extra");
        extra["args"]["requestId"] = json!("extra");
        assert!(journal.issue(501, "/data", extra.clone(), true).is_err());
        assert!(journal.compact_if_due(&key, COMPACT_AT).unwrap());
        journal.issue(501, "/data", extra, true).unwrap();
        assert!(journal
            .claim(501, "/data", &first, NONCE)
            .unwrap_err()
            .contains("already consumed"));
    }

    const FOLDER: &str = "C:/Users/test/AppData/Roaming/Apex Deck";
    fn post(id: &str) -> Value {
        json!({"cmd":"room_post","args":{"id":"room","text":"hi"},"provenanceRequestId":id})
    }
    /// A signed checkpoint of these claims, with `archive` as its segments.
    fn checkpoint(key: &Ed25519KeyPair, claims: BTreeMap<String, u64>, archive: &[claim_archive::Segment]) -> Signed {
        let archive: Vec<_> = archive.iter().map(claim_archive::Segment::seal).collect();
        let count = claims.len() as u64 + archive.iter().map(|seal| seal.claims).sum::<u64>();
        let payload = CheckpointPayload {
            domain: DOMAIN.into(), kind: "checkpoint".into(), generation: 1, claims,
            folded: count, resolved: count, orphaned: 0, expired: 0, archive,
        };
        sign(key, &serde_json::to_value(payload).unwrap()).unwrap()
    }

    // A long-used computer: every place in the checkpoint is taken, and there
    // are enough finished submissions to compact. Every write used to be refused
    // with "Protected checkpoint capacity reached", for good.
    #[test]
    fn a_full_checkpoint_takes_writes_again_and_forgets_no_claim() {
        let key = new_key().unwrap();
        let public = key.public_key().as_ref().to_vec();
        let mut journal = Journal::new();
        let old = journal.issue(0, FOLDER, post("old"), true).unwrap();
        let signed_old = sign(&key, &json!({"domain":DOMAIN,"kind":"submission","receipt":old})).unwrap();
        journal.entries.clear();
        let now = now_ms();
        let mut claims = BTreeMap::from([(old.key.clone(), now)]);
        for i in 1..MAX_CHECKPOINT_CLAIMS {
            claims.insert(format!("{:x}", Sha256::digest(i.to_le_bytes())), now);
        }
        journal.checkpoint = Some(checkpoint(&key, claims.clone(), &[]));
        for i in 0..COMPACT_AT {
            let command = post(&format!("live-{i}"));
            let id = command_key(0, FOLDER, &command).unwrap();
            journal.entries.insert(id.clone(), Entry {
                receipt: Receipt { uid: 0, data_dir: FOLDER.into(), command, key: id, issuance_id: Some("a".into()), installation_epoch: None },
                claimed: true, outcome: Some(json!({"status":"succeeded"})), issued_at: now, claimed_at: now,
            });
        }
        let mut every: Vec<_> = claims.into_keys().collect();
        every.extend(journal.entries.keys().cloned());
        // Some still wait: one to be claimed, one to be finished.
        let waiting = journal.issue(0, FOLDER, post("waiting"), true).unwrap();
        let signed_waiting = sign(&key, &json!({"domain":DOMAIN,"kind":"submission","receipt":waiting})).unwrap();
        let running = journal.issue(0, FOLDER, post("running"), true).unwrap();
        journal.claim(0, FOLDER, &running, NONCE).unwrap();
        let phone = "a".repeat(64);
        journal.write_document(0, FOLDER, "devices.json", 0, json!({"version":1,"devices":[{"endpointId":phone}],"revoked":[]}), true).unwrap();
        journal.committed();
        // What the update finds on disk, written by the version before it.
        let before = serde_json::to_vec(&journal).unwrap();
        let journal = Journal::open(&before, &public).unwrap();

        let send = |journal: &Journal, request: Value, ui: bool| broker::transaction(journal, &key, FOLDER, &request, ui, !ui);
        // Any kind of write can come first.
        for request in [
            json!({"op":"claim","submission":signed_waiting,"nonce":NONCE}),
            json!({"op":"finish","key":running.key,"nonce":NONCE,"outcome":{"status":"succeeded"}}),
            json!({"op":"write","name":"devices.json","expectedRevision":1,"value":{"version":1},"nonce":NONCE}),
            json!({"op":"phone_claim","endpoint":phone,"session":NONCE,"requestId":1,"assistantRoom":false,"nonce":NONCE,
                "command":{"cmd":"room_post","args":{"id":"room","text":"hi"}}}),
        ] {
            let (next, _) = send(&journal, request, false).unwrap();
            assert!(next.entries.len() < 4 && next.archive.len() == 1);
        }
        // Nothing above was saved, so this is also the retry of a failed save.
        let (journal, issued) = send(&journal, json!({"op":"issue","command":post("new")}), true).unwrap();
        assert_eq!((journal.entries.len(), journal.claims.len(), journal.archive.len()), (3, 0, 1));
        let after = serde_json::to_vec(&journal).unwrap();
        assert!(after.len() < before.len() / 4, "{} of {}", after.len(), before.len());

        // The same after a restart, and for every other kind of write.
        let journal = Journal::open(&after, &public).unwrap();
        let (journal, _) = send(&journal, json!({"op":"claim","submission":issued,"nonce":NONCE}), false).unwrap();
        let (journal, _) = send(&journal, json!({"op":"claim","submission":signed_waiting,"nonce":NONCE}), false).unwrap();
        let (journal, _) = send(&journal, json!({"op":"finish","key":running.key,"nonce":NONCE,"outcome":{"status":"succeeded"}}), false).unwrap();
        let id = command_key(0, FOLDER, &post("new")).unwrap();
        let (journal, _) = send(&journal, json!({"op":"finish","key":id,"nonce":NONCE,"outcome":{"status":"succeeded"}}), false).unwrap();
        let (journal, _) = send(&journal, json!({"op":"write","name":"devices.json","expectedRevision":1,"value":{"version":1,"devices":[]},"nonce":NONCE}), false).unwrap();
        assert_eq!(journal.read_document(0, FOLDER, "devices.json", true).unwrap().revision, 2);

        assert!(every.iter().all(|key| journal.consumed(key)));
        for (request, ui, refusal) in [
            (json!({"op":"claim","submission":signed_old,"nonce":NONCE}), false, "already consumed"),
            (json!({"op":"issue","command":post("old")}), true, "already consumed"),
            (json!({"op":"issue","command":post("live-7")}), true, "already consumed"),
            (json!({"op":"finish","key":old.key,"nonce":NONCE,"outcome":{"status":"succeeded"}}), false, "archived"),
        ] {
            let error = send(&journal, request, ui).unwrap_err();
            assert!(error.contains(refusal), "{error}");
        }
        // And in the compactions that follow.
        let mut journal = journal;
        journal.compact(&key).unwrap();
        assert_eq!((journal.entries.len(), journal.claims.len(), journal.archive.len()), (1, 2, 1));
        let journal = Journal::open(&serde_json::to_vec(&journal).unwrap(), &public).unwrap();
        assert!(every.iter().all(|key| journal.consumed(key)) && journal.consumed(&id));
    }

    // A phone's key does not name the command, so a forgotten read would let
    // the same request come back as something that acts.
    #[test]
    fn a_phone_request_used_for_a_read_cannot_be_used_again() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let phone = "a".repeat(64);
        journal.write_document(501, "/data", "devices.json", 0, json!({"version":1,"devices":[{"endpointId":phone}],"revoked":[]}), true).unwrap();
        let ask = |journal: &mut Journal, name: &str| {
            journal.claim_device_command(501, "/data", &phone, NONCE, 7, json!({"cmd":name,"args":{}}), false, NONCE, true)
        };
        let claimed = ask(&mut journal, "project_triage_queue").unwrap();
        let used = claimed["receipt"]["key"].as_str().unwrap().to_owned();
        journal.finish(501, "/data", &used, json!({"status":"succeeded"}), true).unwrap();
        journal.compact(&key).unwrap();
        let mut journal = Journal::open(&serde_json::to_vec(&journal).unwrap(), key.public_key().as_ref()).unwrap();
        assert!(journal.entries.is_empty() && journal.consumed(&used));
        for name in ["project_triage_merge", "project_triage_queue", "room_post"] {
            assert!(ask(&mut journal, name).unwrap_err().contains("already consumed"), "{name}");
        }
    }

    #[test]
    fn an_archive_that_could_not_be_loaded_again_is_not_saved() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let done = claimed(&mut journal);
        journal.finish(501, "/data", &done.key, json!({"status":"succeeded"}), true).unwrap();
        let mut other = command("other");
        other["args"]["requestId"] = json!("r2");
        let live = journal.issue(501, "/data", other, true).unwrap();
        // A used key that differs from the live one only past what the archive keeps.
        let last = if live.key.ends_with('0') { '1' } else { '0' };
        let near = format!("{}{last}", &live.key[..63]);
        let mut claims = BTreeMap::from([(near, 1)]);
        for i in 1..MAX_CHECKPOINT_CLAIMS {
            claims.insert(format!("{:x}", Sha256::digest(i.to_le_bytes())), 1);
        }
        journal.checkpoint = Some(checkpoint(&key, claims, &[]));
        let before = serde_json::to_vec(&journal).unwrap();
        assert!(journal.compact(&key).unwrap_err().contains("conflicts"));
        assert_eq!(serde_json::to_vec(&journal).unwrap(), before);
    }

    #[test]
    fn a_journal_whose_archive_was_changed_does_not_open() {
        let key = new_key().unwrap();
        let public = key.public_key().as_ref().to_vec();
        let segment = |from: u32| {
            let keys: Vec<_> = (from..from + 9).map(|i| format!("{:x}", Sha256::digest(i.to_le_bytes()))).collect();
            claim_archive::Segment::new(keys.iter()).unwrap()
        };
        let mut journal = Journal::new();
        journal.archive = vec![segment(0), segment(100)];
        journal.checkpoint = Some(checkpoint(&key, BTreeMap::new(), &journal.archive));
        let good = serde_json::to_value(&journal).unwrap();
        let open = |value: &Value| Journal::open(&serde_json::to_vec(value).unwrap(), &public);
        assert!(open(&good).is_ok());
        let texts = good["archive"].as_array().unwrap().clone();
        for archive in [
            json!([]),
            json!([texts[0]]),
            json!([texts[1], texts[0]]),
            json!([texts[0], texts[1], texts[1]]),
            json!([texts[0], segment(200)]),
        ] {
            let mut changed = good.clone();
            changed["archive"] = archive;
            assert!(open(&changed).is_err());
        }
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove("archive");
        assert!(open(&missing).is_err());
        let mut unsigned = good;
        unsigned["checkpoint"] = Value::Null;
        assert!(open(&unsigned).is_err());
    }

    #[test]
    fn the_archive_is_bounded_and_absent_until_it_is_needed() {
        let key = new_key().unwrap();
        let signed = checkpoint(&key, BTreeMap::new(), &[]);
        // Brokers from before the archive refuse a checkpoint that names one.
        assert!(!signed.payload.contains("archive"));
        let mut payload: CheckpointPayload = serde_json::from_str(&signed.payload).unwrap();
        let seal = |claims| claim_archive::Seal { claims, sha256: String::new() };
        payload.archive = vec![seal(MAX_ARCHIVED_CLAIMS - 1), seal(1)];
        assert_eq!(payload.archived(), Some(MAX_ARCHIVED_CLAIMS));
        for more in [1, u64::MAX] {
            let mut payload = payload.clone();
            payload.archive.push(seal(more));
            assert_eq!(payload.archived(), None);
        }
    }

    // Code Review asks for its list on a timer, and each time used one of the
    // checkpoint's places for good.
    #[test]
    fn reads_take_no_place_in_the_checkpoint_and_their_receipts_stay_used() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let mut receipts = Vec::new();
        for (i, name) in ["project_triage_queue", "project_triage_diff", "project_triage_reviewers", "project_triage_merge"].into_iter().enumerate() {
            let command = json!({"cmd":name,"args":{"root":"/project"},"provenanceRequestId":format!("t{i}")});
            let receipt = journal.issue(501, "/data", command, true).unwrap();
            journal.claim(501, "/data", &receipt, NONCE).unwrap();
            // Still finishable, so nothing folds yet.
            journal.compact(&key).unwrap();
            assert!(journal.entries.contains_key(&receipt.key));
            // One that never reported its end folds after the usual week.
            if i == 1 {
                journal.entries.get_mut(&receipt.key).unwrap().claimed_at = 1;
            } else {
                journal.finish(501, "/data", &receipt.key, json!({"status":"succeeded"}), true).unwrap();
            }
            journal.compact(&key).unwrap();
            assert!(journal.entries.is_empty());
            receipts.push(receipt);
        }
        let merge = receipts.pop().unwrap();
        assert_eq!(journal.claims.keys().collect::<Vec<_>>(), [&merge.key]);
        let bytes = serde_json::to_vec(&journal).unwrap();
        let mut journal = Journal::open(&bytes, key.public_key().as_ref()).unwrap();
        for old in receipts {
            assert!(journal.claim(501, "/data", &old, NONCE).is_err());
            let fresh = journal.issue(501, "/data", old.command.clone(), true).unwrap();
            assert!(journal.claim(501, "/data", &old, NONCE).is_err(), "revived by a new one");
            journal.claim(501, "/data", &fresh, NONCE).unwrap();
        }
        assert!(journal.issue(501, "/data", merge.command.clone(), true).unwrap_err().contains("already consumed"));
    }

    #[test]
    fn expiry_is_enforced_without_reaching_compaction_threshold() {
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal.entries.get_mut(&receipt.key).unwrap().issued_at = 1;
        assert!(journal
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("expired"));
        let renewed = journal.issue(501, "/data", command("hello"), true).unwrap();
        assert_ne!(renewed, receipt);
        assert!(journal.claim(501, "/data", &receipt, NONCE).is_err());
        journal.claim(501, "/data", &renewed, NONCE).unwrap();
    }

    #[test]
    fn failed_compaction_preserves_the_live_journal() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = claimed(&mut journal);
        journal
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true,
            )
            .unwrap();
        journal.checkpoint = Some(
            sign(
                &key,
                &json!({
                    "domain": DOMAIN, "kind":"checkpoint", "generation": u64::MAX,
                    "claims":{}, "folded":0, "resolved":0, "orphaned":0, "expired":0
                }),
            )
            .unwrap(),
        );
        let before = serde_json::to_vec(&journal).unwrap();
        assert!(journal.compact(&key).is_err());
        assert_eq!(serde_json::to_vec(&journal).unwrap(), before);
        assert!(journal
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("already consumed"));
    }

    #[test]
    fn stale_approval_rejection_is_durable_and_cannot_be_rewritten() {
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal
            .claim(501, "/data", &receipt, "0123456789abcdef0123456789abcdef")
            .unwrap();
        let outcome = json!({"status":"rejected","reason":"Stale revision"});
        assert!(journal
            .finish(501, "/data", &receipt.key, outcome.clone(), false)
            .is_err());
        journal
            .finish(501, "/data", &receipt.key, outcome.clone(), true)
            .unwrap();
        let mut restored: Journal = Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            new_key().unwrap().public_key().as_ref(),
        )
        .unwrap();
        assert_eq!(
            restored
                .finish(501, "/data", &receipt.key, outcome, true)
                .unwrap()["reason"],
            "Stale revision"
        );
        assert!(restored
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                true
            )
            .is_err());
    }
    #[test]
    fn journal_larger_than_old_frame_limit_remains_decodable() {
        let mut journal = Journal::new();
        for i in 0..32 {
            let mut cmd = command(&"x".repeat(40_000));
            cmd["args"]["requestId"] = json!(format!("r-{i}"));
            journal.issue(501, "/data", cmd, true).unwrap();
        }
        let bytes = serde_json::to_vec(&journal).unwrap();
        assert!(bytes.len() > 1024 * 1024 && bytes.len() < JOURNAL_BYTES);
        let restored = Journal::open(&bytes, new_key().unwrap().public_key().as_ref()).unwrap();
        assert_eq!(restored.entries.len(), 32);
    }

    #[test]
    fn protected_ledgers_reject_untrusted_writers_and_stale_versions() {
        let mut journal = Journal::new();
        assert!(journal
            .write_document(
                501,
                "/data",
                "assistant-conversations-v1.json",
                0,
                json!({"forged":true}),
                false
            )
            .is_err());
        let first = journal
            .write_document(
                501,
                "/data",
                "assistant-conversations-v1.json",
                0,
                json!({"text":"genuine"}),
                true,
            )
            .unwrap();
        assert_eq!(first.revision, 1);
        assert!(journal
            .write_document(
                501,
                "/data",
                "assistant-conversations-v1.json",
                0,
                json!({"text":"overwrite"}),
                true
            )
            .is_err());
        assert_eq!(
            journal
                .read_document(501, "/data", "assistant-conversations-v1.json", true)
                .unwrap()
                .value,
            json!({"text":"genuine"})
        );
        assert!(journal
            .read_document(502, "/data", "assistant-conversations-v1.json", true)
            .unwrap()
            .value
            .is_null());
        assert!(journal
            .read_document(501, "/data", "../../outside", true)
            .is_err());
    }
    #[test]
    fn protected_personal_approval_survives_reload_without_trusting_user_json() {
        let mut journal = Journal::new();
        journal
            .write_document(
                501,
                "/data",
                "personal-assistants.json",
                0,
                json!({"events":[],"tasks":[]}),
                true,
            )
            .unwrap();
        let restored: Journal = Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            new_key().unwrap().public_key().as_ref(),
        )
        .unwrap();
        assert_eq!(
            restored
                .read_document(501, "/data", "personal-assistants.json", true)
                .unwrap()
                .value,
            json!({"events":[],"tasks":[]})
        );
    }

    #[test]
    fn untrusted_process_cannot_issue_even_with_full_filesystem_access() {
        let mut journal = Journal::new();
        assert!(journal
            .issue(501, "/data", command("hello"), false)
            .is_err());
        assert!(journal.entries.is_empty());
    }

    #[test]
    fn exact_retry_is_idempotent_but_changed_request_is_rejected() {
        let mut journal = Journal::new();
        let first = journal.issue(501, "/data", command("hello"), true).unwrap();
        assert_eq!(
            first,
            journal.issue(501, "/data", command("hello"), true).unwrap()
        );
        assert!(journal
            .issue(501, "/data", command("changed"), true)
            .is_err());
    }

    #[test]
    fn handoff_controls_bind_request_and_exact_scope() {
        for name in ["personal_handoff_select","personal_handoff_control"] {
            let mut journal=Journal::new();
            let command=json!({"cmd":name,"args":{"assistantId":"a","requestId":"handoff-1","taskId":"t","expectedTaskRevision":7,"action":"stop"}});
            assert!(journal.issue(501,"/data",command.clone(),false).is_err());
            let receipt=journal.issue(501,"/data",command.clone(),true).unwrap();
            assert_eq!(journal.issue(501,"/data",command.clone(),true).unwrap(),receipt);
            for (field,value) in [("assistantId",json!("other")),("taskId",json!("t2")),("expectedTaskRevision",json!(8)),("action",json!("continue"))] {
                let mut changed=command.clone();changed["args"][field]=value;
                assert!(journal.issue(501,"/data",changed,true).is_err());
            }
            journal.claim(501,"/data",&receipt,NONCE).unwrap();
            assert!(journal.claim(501,"/data",&receipt,NONCE).is_err());
        }
    }

    #[test]
    fn atomic_always_approval_binds_request_scope_revision_and_decision() {
        let mut journal=Journal::new();
        let command=json!({"cmd":"personal_decide_always","args":{"assistantId":"alfred","requestId":"always-1","decisionId":"decision-1","paramsHash":"hash","expectedRevision":7,"capability":"commandRun","scope":{"kind":"project","host":"mac","cwd":"/project"}}});
        assert!(journal.issue(501,"/data",command.clone(),false).is_err());
        let receipt=journal.issue(501,"/data",command.clone(),true).unwrap();
        assert_eq!(journal.issue(501,"/data",command.clone(),true).unwrap(),receipt);
        for (field,value) in [("scope",json!({"kind":"allProjects"})),("expectedRevision",json!(8)),("decisionId",json!("decision-2")),("paramsHash",json!("other")),("assistantId",json!("another")),("capability",json!("fileRead"))] {
            let mut changed=command.clone();changed["args"][field]=value;
            assert!(journal.issue(501,"/data",changed,true).is_err(),"changed {field} under same request");
        }
        let mut missing=command.clone();missing["args"].as_object_mut().unwrap().remove("requestId");
        assert!(journal.issue(501,"/data",missing,true).is_err());
        journal.claim(501,"/data",&receipt,NONCE).unwrap();
        assert!(journal.claim(501,"/data",&receipt,NONCE).is_err());
    }

    #[test]
    fn permission_trash_and_action_label_receipts_bind_exact_delivery_content() {
        for (command,field,value) in [
            (json!({"cmd":"personal_permission_set","provenanceRequestId":"permission-1","args":{"assistantId":"alfred","expectedRevision":7,"capability":"commandRun","scope":{"kind":"allProjects"},"mode":"always","delegate":false}}),"expectedRevision",json!(8)),
            (json!({"cmd":"room_set_trashed","provenanceRequestId":"trash-1","args":{"id":"thread-1","trashed":true}}),"trashed",json!(false)),
            (json!({"cmd":"computer_set_action_labels","provenanceRequestId":"labels-1","args":{"enabled":true}}),"enabled",json!(false)),
            (json!({"cmd":"computer_set_app_prompts","provenanceRequestId":"prompts-1","args":{"skip":true}}),"skip",json!(false)),
        ] {
            let mut journal=Journal::new();
            assert!(journal.issue(501,"/data",command.clone(),false).is_err());
            let receipt=journal.issue(501,"/data",command.clone(),true).unwrap();
            assert_eq!(receipt.command,command);
            assert_eq!(journal.issue(501,"/data",command.clone(),true).unwrap(),receipt);
            let mut changed=command.clone();changed["args"][field]=value;
            assert!(journal.issue(501,"/data",changed,true).is_err());
            let mut missing=command.clone();missing.as_object_mut().unwrap().remove("provenanceRequestId");
            assert!(journal.issue(501,"/data",missing,true).is_err());
            journal.claim(501,"/data",&receipt,NONCE).unwrap();
            assert!(journal.claim(501,"/data",&receipt,NONCE).is_err());
        }
    }

    fn task_action(action:&str, qualified:bool)->Value {
        let mut command=json!({"cmd":"assistant_task_action","args":{"taskId":"task-1","revision":4,"action":action,"owner":{"workspaceId":"qa","cwd":"/qa","hostId":"local","conversationId":"monitor"}}});
        if qualified {command["provenanceRequestId"]=json!(format!("task-action:{action}"));}
        command
    }
    fn startup_preflight(thread: &str) -> Value {
        let mut command=task_action("revise_startup",true);
        command["provenanceRequestId"]=json!("task-action:revise_startup:content-v1");
        command["args"]["mode"]=json!("isolated");
        command["args"]["destination"]=json!({"threadId":thread,"workers":["worker"],"newThread":false});
        command
    }
    #[test]
    fn startup_preflight_content_can_change_after_failure_without_reusing_authority() {
        let mut journal=Journal::new();
        let first=journal.issue(501,"/data",startup_preflight("worker-a"),true).unwrap();
        assert_eq!(first,journal.issue(501,"/data",startup_preflight("worker-a"),true).unwrap());
        let second=journal.issue(501,"/data",startup_preflight("worker-b"),true).unwrap();
        assert_ne!(first.key,second.key,"a different preflight destination needs its own exact authority");
        let mut other_worker=startup_preflight("worker-a");other_worker["args"]["destination"]["workers"]=json!(["replacement-worker"]);
        assert_ne!(first.key,journal.issue(501,"/data",other_worker,true).unwrap().key,"switching workers is a distinct preflight even in the same room");
        let mut altered=startup_preflight("worker-a");altered["args"]["owner"]["cwd"]=json!("/other");
        assert_ne!(first.key,journal.issue(501,"/data",altered,true).unwrap().key,"all preflight content is bound");
        journal.claim(501,"/data",&second,NONCE).unwrap();
        assert!(journal.claim(501,"/data",&second,NONCE).is_err());
        journal.finish(501,"/data",&second.key,json!({"status":"succeeded"}),true).unwrap();
        let key=new_key().unwrap();journal.compact(&key).unwrap();
        let mut reopened=Journal::open(&serde_json::to_vec(&journal).unwrap(),key.public_key().as_ref()).unwrap();
        assert!(reopened.issue(501,"/data",startup_preflight("worker-b"),true).is_err(),"compaction must not revive consumed content");
        assert!(reopened.claim(501,"/data",&second,NONCE).is_err());
        assert_eq!(first,reopened.issue(501,"/data",startup_preflight("worker-a"),true).unwrap());
    }
    #[test]
    fn startup_preflight_migrates_only_unclaimed_legacy_receipts_and_keeps_originals() {
        for qualified in [false,true] {
            let mut journal=Journal::new();let mut old_command=startup_preflight("failed-worker");
            if qualified {old_command["provenanceRequestId"]=json!("task-action:revise_startup");} else {old_command.as_object_mut().unwrap().remove("provenanceRequestId");}
            let old=journal.issue(501,"/data",old_command,true).unwrap();
            let next=journal.issue(501,"/data",startup_preflight("different-worker"),true).unwrap();
            assert_ne!(old.key,next.key);
            assert_eq!(journal.entries.get(&old.key).unwrap().receipt,old,"migration never edits protected originals");
            let key=new_key().unwrap();let mut reopened=Journal::open(&serde_json::to_vec(&journal).unwrap(),key.public_key().as_ref()).unwrap();
            assert_eq!(next,reopened.issue(501,"/data",startup_preflight("different-worker"),true).unwrap());
            reopened.claim(501,"/data",&old,NONCE).unwrap();
            assert!(reopened.issue(501,"/data",startup_preflight("third-worker"),true).is_err(),"a consumed legacy action remains a barrier");
            reopened.finish(501,"/data",&old.key,json!({"status":"succeeded"}),true).unwrap();reopened.compact(&key).unwrap();
            assert!(reopened.issue(501,"/data",startup_preflight("fourth-worker"),true).is_err(),"compacted legacy authority stays blocked");
        }
    }
    #[test]
    fn content_preflight_marker_cannot_change_other_task_action_keys() {
        let mut journal=Journal::new();
        for action in ["approve","retry","cancel"] {
            let mut forged=task_action(action,true);forged["provenanceRequestId"]=json!("task-action:revise_startup:content-v1");
            assert!(journal.issue(501,"/data",forged,true).is_err());
        }
    }
    #[test]
    fn task_actions_allow_cancel_after_rejected_retry_but_never_replay_the_same_action() {
        let mut journal=Journal::new();
        let retry=journal.issue(501,"/data",task_action("retry",true),true).unwrap();
        journal.claim(501,"/data",&retry,NONCE).unwrap();
        journal.finish(501,"/data",&retry.key,json!({"status":"rejected"}),true).unwrap();
        let cancel=journal.issue(501,"/data",task_action("cancel",true),true).unwrap();
        assert_ne!(retry.key,cancel.key);journal.claim(501,"/data",&cancel,NONCE).unwrap();
        let repeated=journal.issue(501,"/data",task_action("retry",true),true).unwrap();assert_eq!(repeated,retry);
        assert!(journal.issue(501,"/data",task_action("retry",false),true).unwrap_err().contains("action-qualified submission"));
        assert!(journal.claim(501,"/data",&repeated,NONCE).unwrap_err().contains("already consumed"));
        let mut changed=task_action("retry",true);changed["args"]["owner"]["cwd"]=json!("/other");
        assert!(journal.issue(501,"/data",changed,true).unwrap_err().contains("conflicts"));
        let mut mismatched=task_action("cancel",true);mismatched["provenanceRequestId"]=json!("task-action:retry");
        assert!(journal.issue(501,"/data",mismatched,true).is_err());
    }
    #[test]
    fn legacy_task_receipts_load_and_keep_same_action_replay_barriers_after_upgrade() {
        let mut journal=Journal::new();let legacy=journal.issue(501,"/data",task_action("retry",false),true).unwrap();
        journal.claim(501,"/data",&legacy,NONCE).unwrap();journal.finish(501,"/data",&legacy.key,json!({"status":"rejected"}),true).unwrap();
        let key=new_key().unwrap();let mut restored=Journal::open(&serde_json::to_vec(&journal).unwrap(),key.public_key().as_ref()).unwrap();
        assert!(restored.issue(501,"/data",task_action("retry",true),true).unwrap_err().contains("legacy submission"));
        let cancel=restored.issue(501,"/data",task_action("cancel",true),true).unwrap();assert_ne!(cancel.key,legacy.key);restored.claim(501,"/data",&cancel,NONCE).unwrap();
        assert!(restored.claim(501,"/data",&legacy,NONCE).is_err());
        let mut compacted=journal;compacted.compact(&key).unwrap();
        assert!(compacted.issue(501,"/data",task_action("cancel",true),true).unwrap_err().contains("Historical task submission"));
    }

    #[test]
    fn legacy_import_apply_is_issued_only_for_trusted_ui_and_bound_to_a_delivery_id() {
        let mut journal = Journal::new();
        let apply = |delivery: Option<&str>| {
            let mut command = json!({"cmd":"legacy_import_apply","args":{"snapshot":"20261022-101501","sources":{"assistant-tasks-v1.json":"ab"}}});
            if let Some(id) = delivery { command["provenanceRequestId"] = json!(id); }
            command
        };
        assert!(journal.issue(501, "/data", apply(Some("d-1")), false).is_err());
        assert!(journal.issue(501, "/data", apply(None), true).is_err());
        let receipt = journal.issue(501, "/data", apply(Some("d-1")), true).unwrap();
        assert_eq!(receipt.command, apply(Some("d-1")));
        let mut changed = apply(Some("d-1"));
        changed["args"]["sources"]["assistant-tasks-v1.json"] = json!("cd");
        assert!(journal.issue(501, "/data", changed, true).is_err());
        for read_only in ["legacy_import_preview", "legacy_import_history"] {
            assert!(journal.issue(501, "/data", json!({"cmd":read_only,"args":{},"provenanceRequestId":"d-2"}), true).is_err());
        }
    }

    #[test]
    fn claim_is_durable_and_cannot_be_replayed_after_reload() {
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal
            .claim(501, "/data", &receipt, "0123456789abcdef0123456789abcdef")
            .unwrap();
        let mut restored: Journal = Journal::open(
            &serde_json::to_vec(&journal).unwrap(),
            new_key().unwrap().public_key().as_ref(),
        )
        .unwrap();
        assert!(restored
            .claim(501, "/data", &receipt, "fedcba9876543210fedcba9876543210")
            .is_err());
    }

    #[test]
    fn signature_binds_every_byte_and_scope() {
        let key = new_key().unwrap();
        let signed = sign(
            &key,
            &json!({"uid":501,"dataDir":"/data","command":command("hello")}),
        )
        .unwrap();
        verify(key.public_key().as_ref(), &signed).unwrap();
        let mut tampered = signed.clone();
        tampered.payload = tampered.payload.replace("hello", "changed");
        assert!(verify(key.public_key().as_ref(), &tampered).is_err());
        assert!(verify(new_key().unwrap().public_key().as_ref(), &signed).is_err());
    }

    #[test]
    fn copied_receipt_cannot_cross_user_project_or_data_directory() {
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        assert!(journal
            .claim(502, "/data", &receipt, "0123456789abcdef0123456789abcdef")
            .is_err());
        assert!(journal
            .claim(501, "/other", &receipt, "0123456789abcdef0123456789abcdef")
            .is_err());
        let mut changed = receipt.clone();
        changed.command["args"]["workspaceId"] = json!("p2");
        assert!(journal
            .claim(501, "/data", &changed, "0123456789abcdef0123456789abcdef")
            .is_err());
    }

    #[test]
    fn print_grant_receipts_bind_every_limit_and_claim_in_the_issuing_epoch() {
        let mut journal = Journal::new();
        let command = json!({"cmd":"print_grant_create", "provenanceRequestId":"grant-1", "args":{
            "folder":"/work", "agent":"bot", "profileKey":"chosen-profile", "allow":["edit:src/**"],
            "expiresAt":123456, "maxRuns":5
        }});
        let receipt = journal.issue_at_epoch(501, "/data", command, true, 3).unwrap();
        for (field, value) in [
            ("folder", json!("/elsewhere")), ("agent", json!("other")),
            ("profileKey", json!("replacement")), ("allow", json!(["full"])),
            ("expiresAt", Value::Null), ("maxRuns", Value::Null)
        ] {
            let mut changed = receipt.clone();
            changed.command["args"][field] = value;
            assert!(journal.claim_at_epoch(501, "/data", &changed, NONCE, 3).is_err(), "{field}");
        }
        assert!(journal.claim_at_epoch(501, "/data", &receipt, NONCE, 4).is_err());
        assert!(journal.claim_at_epoch(502, "/data", &receipt, NONCE, 3).is_err());
        assert!(journal.claim_at_epoch(501, "/other", &receipt, NONCE, 3).is_err());
        journal.claim_at_epoch(501, "/data", &receipt, NONCE, 3).unwrap();
        assert!(journal.claim_at_epoch(501, "/data", &receipt, NONCE, 3).is_err());
    }

    #[test]
    fn print_grant_document_requires_the_pinned_daemon_and_scoped_revision() {
        let name = "print-grants-v1.json";
        let mut journal = Journal::new();
        let ledger = json!({"version":1,"grants":{}});
        assert!(journal.read_document(501, "/data", name, false).is_err());
        assert!(journal.write_document(501, "/data", name, 0, ledger.clone(), false).is_err());
        journal.write_document(501, "/data", name, 0, ledger.clone(), true).unwrap();
        let mut reopened = Journal::open(&serde_json::to_vec(&journal).unwrap(), new_key().unwrap().public_key().as_ref()).unwrap();
        assert_eq!(reopened.write_document(501, "/data", name, 0, json!({}), true).unwrap_err(), DOCUMENT_CHANGED);
        assert_eq!(reopened.read_document(501, "/data", name, true).unwrap().value, ledger);
        assert!(reopened.read_document(502, "/data", name, true).unwrap().value.is_null());
        assert!(reopened.read_document(501, "/other", name, true).unwrap().value.is_null());
    }

    #[test]
    fn shared_cli_intents_require_trust_and_bind_exact_content_and_replay() {
        for (name, args) in [
            ("agent_profile_save", json!({"handle":"null","name":"Null","provider":"codex","instructions":"shared agent","access":"ask","expectedRevision":2})),
            ("provider_setup_begin", json!({"provider":"codex","method":"reuse"})),
            ("backend_stop", json!({"bootId":"shared-boot"})),
            ("print_grant_create", json!({"folder":"/work","agent":"bot","profileKey":"bound","allow":["edit:src/**"],"expiresAt":null,"maxRuns":1})),
            ("print_grant_revoke", json!({"id":"g_a"})),
        ] {
            let mut journal=Journal::new();
            let command=json!({"cmd":name,"args":args,"provenanceRequestId":"shared-delivery"});
            assert!(journal.issue(501,"/data",command.clone(),false).is_err());
            let receipt=journal.issue(501,"/data",command.clone(),true).unwrap();
            assert_eq!(receipt.command,command);
            let mut changed=command.clone();
            changed["args"]["substituted"]=json!(true);
            assert!(journal.issue(501,"/data",changed,true).is_err());
            journal.claim(501,"/data",&receipt,NONCE).unwrap();
            assert!(journal.claim(501,"/data",&receipt,NONCE).is_err());
            let mut reopened=Journal::open(&serde_json::to_vec(&journal).unwrap(),new_key().unwrap().public_key().as_ref()).unwrap();
            assert!(reopened.claim(501,"/data",&receipt,NONCE).is_err());
        }
    }

    #[test]
    fn unknown_and_nested_commands_never_gain_authority() {
        let mut journal = Journal::new();
        for name in [
            "provenance_execute",
            "host.command",
            "unknown",
            "mod_process_run",
        ] {
            assert!(journal
                .issue(
                    501,
                    "/data",
                    json!({"cmd":name,"args":{"requestId":"r"}}),
                    true
                )
                .is_err());
        }
    }

    #[test]
    fn room_runners_are_protected_and_survive_helper_restart() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let name = "room-runners-v1.json";
        assert!(journal.read_document(501, "/data", name, false).is_err());
        let empty = journal.read_document(501, "/data", name, true).unwrap();
        assert!(empty.value.is_null());
        let value = json!({"runners":{},"receipts":{}});
        assert!(journal.write_document(501, "/data", name, 0, value.clone(), false).is_err());
        journal.write_document(501, "/data", name, 0, value.clone(), true).unwrap();
        assert!(journal.write_document(501, "/data", name, 0, json!({}), true).is_err());
        journal.compact(&key).unwrap();
        let restored = Journal::open(&serde_json::to_vec(&journal).unwrap(), key.public_key().as_ref()).unwrap();
        assert_eq!(restored.read_document(501, "/data", name, true).unwrap().value, value);
        assert!(restored.read_document(502, "/data", name, true).unwrap().value.is_null());
        assert!(restored.read_document(501, "/other", name, true).unwrap().value.is_null());
        for invalid in ["../room-runners-v1.json", "room-runners-v1.json.bak", "room-runners-v2.json"] {
            assert!(restored.read_document(501, "/data", invalid, true).is_err());
        }
    }

    #[test]
    fn apexdriver_ledgers_are_accepted_protected_ledger_names() {
        // The Island's permission switches save through this broker on the Mac.
        // A missing name here shows up only as "Couldn't save" in the installed app.
        for name in ["driver-preview-enabled.json", "driver-capabilities.json"] {
            assert!(document_key(501, "/data", name).is_ok(), "refused {name}");
        }
        for name in ["driver-capabilities.json.bak", "../driver-capabilities.json", "driver-qualifications.json"] {
            assert!(document_key(501, "/data", name).is_err(), "accepted {name}");
        }
    }

    #[test]
    fn project_memory_is_an_accepted_protected_ledger_name() {
        assert!(document_key(501, "/data", "project-memory-v1.json").is_ok());
    }

    #[test]
    fn project_memory_ledger_name_is_exactly_scoped() {
        // Near-misses and traversal must not be accepted as the same ledger.
        for name in [
            "project-memory-v2.json",
            "project-memory-v1.json.bak",
            "../project-memory-v1.json",
            "Project-Memory-v1.json",
            "",
        ] {
            assert!(
                document_key(501, "/data", name).is_err(),
                "accepted protected ledger name: {name}"
            );
        }
        // The data directory must still be absolute.
        assert!(document_key(501, "relative", "project-memory-v1.json").is_err());
    }

    // Checklist: "Crash between claim/dispatch/outcome, then verify uncertain
    // status and no repeated effects." The claim is consumed before dispatch, so
    // a daemon that dies after claiming leaves one claim with no outcome, and
    // neither a retry nor a re-issued identical request can repeat the effect.
    #[test]
    fn a_crash_between_claim_and_outcome_leaves_one_claim_and_no_replay() {
        let key = new_key().unwrap();
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", command("hello"), true).unwrap();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        // The daemon dies here, before anything records an outcome.
        let mut recovered =
            Journal::open(&serde_json::to_vec(&journal).unwrap(), key.public_key().as_ref())
                .unwrap();
        let entry = &recovered.entries[&receipt.key];
        assert!(
            entry.claimed && entry.outcome.is_none(),
            "a claimed submission with no outcome is uncertain, never succeeded"
        );
        // The retry says so, rather than running the same effect a second time.
        assert!(recovered
            .claim(501, "/data", &receipt, NONCE)
            .unwrap_err()
            .contains("uncertain"));
        assert!(recovered
            .claim(501, "/data", &receipt, "fedcba9876543210fedcba9876543210")
            .unwrap_err()
            .contains("uncertain"));
        // An identical request hands back its original token; no new effect exists.
        let again = recovered.issue(501, "/data", command("hello"), true).unwrap();
        assert_eq!(again.issuance_id, receipt.issuance_id);
        assert_eq!(recovered.entries.len(), 1);
        // The recovered daemon records the outcome it does know, and only once.
        assert!(recovered
            .finish(
                501,
                "/data",
                &receipt.key,
                json!({"status":"succeeded"}),
                false
            )
            .is_err());
        recovered
            .finish(501, "/data", &receipt.key, json!({"status":"succeeded"}), true)
            .unwrap();
        assert!(recovered
            .finish(501, "/data", &receipt.key, json!({"status":"rejected"}), true)
            .is_err());
        // A changed request is a new effect only under a new request ID.
        assert!(recovered
            .issue(501, "/data", command("changed"), true)
            .is_err());
        let mut fresh = command("changed");
        fresh["args"]["requestId"] = json!("r2");
        assert!(recovered.issue(501, "/data", fresh, true).is_ok());
    }

    // Checklist: "test concurrent compare-and-swap". The broker applies every
    // request to the committed journal (main.rs clones it, then commits), so two
    // writers that read the same revision cannot both commit: the second is
    // refused and the first writer's document stands.
    #[test]
    fn two_writers_from_the_same_read_commit_once_and_the_second_is_refused() {
        let name = "assistant-tasks-v1.json";
        let mut journal = Journal::new();
        journal
            .write_document(501, "/data", name, 0, json!({"writer":"start"}), true)
            .unwrap();
        // Each request begins from its own copy of the journal.
        let mut first = journal.clone();
        let mut second = journal.clone();
        first
            .write_document(501, "/data", name, 1, json!({"writer":"first"}), true)
            .unwrap();
        // On its own stale copy the second would have committed: the lost update
        // that committing only through the authoritative journal prevents.
        second
            .write_document(501, "/data", name, 1, json!({"writer":"second"}), true)
            .unwrap();
        let mut committed = first.clone();
        assert!(committed
            .write_document(501, "/data", name, 1, json!({"writer":"second"}), true)
            .unwrap_err()
            .contains("changed"));
        let current = committed.read_document(501, "/data", name, true).unwrap();
        assert_eq!(current.value, json!({"writer":"first"}));
        assert_eq!(current.revision, 2);
        // The refused writer reloads and writes again at the revision it just read.
        committed
            .write_document(
                501,
                "/data",
                name,
                current.revision,
                json!({"writer":"second"}),
                true,
            )
            .unwrap();
        assert_eq!(
            committed
                .read_document(501, "/data", name, true)
                .unwrap()
                .value,
            json!({"writer":"second"})
        );
    }
}

#[cfg(test)]
mod write_cost_bench {
    //! Measures one broker write transaction's in-memory cost at the compaction
    //! threshold with nothing foldable. Run: cargo test --release -p apex-provenance write_cost -- --nocapture --ignored
    use super::*;
    fn fill(journal: &mut Journal, n: usize, claims: usize, key: &Ed25519KeyPair) {
        let now = now_ms();
        for i in 0..n {
            let command = json!({"cmd":"room_post","args":{"id":"work-abc","text":"append a line"},"provenanceRequestId":format!("req-{i:08}")});
            let k = command_key(501, "/Users/x/Library/Application Support/Apex Deck", &command).unwrap();
            journal.entries.insert(k.clone(), Entry { receipt: Receipt { uid: 501, data_dir: "/Users/x/Library/Application Support/Apex Deck".into(), command, key: k, issuance_id: Some("aaaa".into()), installation_epoch: None }, claimed: true, outcome: None, issued_at: now, claimed_at: now });
        }
        let mut map = BTreeMap::new();
        for i in 0..claims { map.insert(format!("{:064x}", i), now); }
        let payload = CheckpointPayload { domain: DOMAIN.into(), kind: "checkpoint".into(), generation: 1, claims: map.clone(), folded: claims as u64, resolved: claims as u64, orphaned: 0, expired: 0, archive: Vec::new() };
        journal.checkpoint = Some(sign(key, &serde_json::to_value(&payload).unwrap()).unwrap());
        journal.claims = map;
    }
    fn one_write(journal: &mut Journal, key: &Ed25519KeyPair, i: usize) -> (f64, f64, f64, f64) {
        let t0 = std::time::Instant::now();
        let compacting = journal.compaction_would_fold(COMPACT_AT);
        let backup = compacting.then(|| journal.clone());
        let t1 = std::time::Instant::now();
        if compacting { journal.compact_if_due(key, COMPACT_AT).unwrap(); }
        let t2 = std::time::Instant::now();
        let command = json!({"cmd":"room_post","args":{"id":"work-abc","text":"new"},"provenanceRequestId":format!("new-{i}")});
        journal.issue(501, "/Users/x/Library/Application Support/Apex Deck", command, true).unwrap();
        let line = match journal.change().unwrap() { Change::Append(l) => l.len(), _ => 0 };
        let t3 = std::time::Instant::now();
        drop(backup); journal.committed();
        let _ = line;
        (t1.duration_since(t0).as_secs_f64()*1e3, t2.duration_since(t1).as_secs_f64()*1e3, t3.duration_since(t2).as_secs_f64()*1e3, t3.duration_since(t0).as_secs_f64()*1e3)
    }
    #[test]
    #[ignore]
    fn write_cost_at_threshold_with_nothing_foldable() {
        let key = new_key().unwrap();
        for (label, n, claims) in [("below threshold", COMPACT_AT - 1000, 100_000usize), ("at threshold, 100k checkpoint claims", COMPACT_AT, 100_000), ("at threshold, 10k claims", COMPACT_AT, 10_000)] {
            let mut journal = Journal::new();
            fill(&mut journal, n, claims, &key);
            let bytes = serde_json::to_vec(&journal).unwrap().len();
            for i in 0..3 {
                let (clone, compact, issue, total) = one_write(&mut journal, &key, i);
                eprintln!("{label}: entries={} journal={:.1}MB  clone {clone:.0}ms  compact_if_due {compact:.0}ms  issue+change {issue:.0}ms  total {total:.0}ms", journal.entries.len(), bytes as f64/1e6);
            }
        }
    }
}

/// Only for Preview Unix streams. No broker permission or receipt is produced.
#[cfg(all(target_os = "macos", feature = "apexdriver-preview", not(feature = "apexdriver-dev")))]
pub fn preview_peer(stream: &impl std::os::fd::AsRawFd, helper: bool) -> bool {
    extern "C" {
        fn apex_driver_preview_peer(fd: i32, helper: i32) -> i32;
    }
    // SAFETY: the borrowed socket remains open throughout audit token validation.
    unsafe { apex_driver_preview_peer(stream.as_raw_fd(), i32::from(helper)) == 1 }
}

/// The debug build's other end: ApexDriver Dev and the dev helper, never the installed pair.
#[cfg(all(target_os = "macos", feature = "apexdriver-dev"))]
pub fn preview_peer(stream: &impl std::os::fd::AsRawFd, helper: bool) -> bool {
    extern "C" {
        fn apex_driver_dev_peer(fd: i32, helper: i32, executable: *const libc::c_char) -> i32;
    }
    let path = if helper {
        std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(DEV_HELPER))
    } else {
        std::env::current_exe().ok().and_then(|exe| exe.canonicalize().ok()).and_then(|exe| dev_driver_app(&exe))
    };
    let Some(path) = path.and_then(|path| std::ffi::CString::new(path.into_os_string().into_encoded_bytes()).ok()) else {
        return false;
    };
    // SAFETY: the borrowed socket and the path both outlive the call.
    unsafe { apex_driver_dev_peer(stream.as_raw_fd(), i32::from(helper), path.as_ptr()) == 1 }
}

#[cfg(all(target_os = "macos", feature = "apexdriver-dev"))]
const DEV_HELPER: &str = "Library/Application Support/Apex Unified Computer Use Dev/Unified Computer Use Dev.app/Contents/MacOS/SpikeApp";

/// `<checkout>/target/debug/<daemon>` answers `<checkout>/target/driver-dev/ApexDriver Dev.app` and no other.
#[cfg(all(feature = "apexdriver-dev", any(target_os = "macos", test)))]
fn dev_driver_app(daemon: &std::path::Path) -> Option<std::path::PathBuf> {
    let debug = daemon.parent()?;
    let target = debug.parent()?;
    (debug.file_name()? == "debug" && target.file_name()? == "target")
        .then(|| target.join("driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp"))
}

#[cfg(all(test, feature = "apexdriver-dev"))]
mod dev_driver_tests {
    use super::*;

    #[test]
    fn the_dev_daemon_names_the_app_in_its_own_checkout() {
        let app = |daemon: &str| dev_driver_app(std::path::Path::new(daemon));
        assert_eq!(app("/r/deck/target/debug/apex-daemon-dev").unwrap(),
            std::path::Path::new("/r/deck/target/driver-dev/ApexDriver Dev.app/Contents/MacOS/ApexDriverApp"));
        assert_eq!(app("/r/deck/target/release/apex-daemon-dev"), None);
        assert_eq!(app("/usr/local/bin/apex-daemon-dev"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_unsigned_peer_is_neither_the_dev_app_nor_the_dev_helper() {
        let (here, _there) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(!preview_peer(&here, false));
        assert!(!preview_peer(&here, true));
    }
}
