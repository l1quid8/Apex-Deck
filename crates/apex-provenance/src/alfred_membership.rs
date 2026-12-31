//! Computer side of the One Alfred device check. A match records agreement,
//! never a Deck device grant, a remote session, or permission to run a job.
//! The broker can establish this service's public identity and turn it off.
//! Neither operation authorizes joining, reading or running work.
//!
//! As with claim_device_command the broker must serialize the transition and
//! commit the journal before acknowledging it. Times come from its local clock.
pub mod challenge;
pub mod installed;
pub mod roster;

use crate::{document_key, verify, Journal, Signed, DOMAIN};
use challenge::{MatchedCode, Side};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(super) const INSTALLATION: &str = "alfred-installation-v1.json";
pub(super) const LEDGER: &str = "alfred-membership-v1.json";
pub(super) const CHECKPOINTS: &str = "alfred-checkpoints-v1.json";
pub(super) const ROSTER: &str = "alfred-roster-v1.json";
const CHECK_MS: u64 = 10 * 60 * 1000;
const FRESH_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_COMPUTERS: usize = 32;

type Key = [u8; 32];

/// Independently trusted inputs from the installed service and native phone.
/// Never deserialize trust roots from an invitation, saved host, or the VPS.
/// The ordered set contains every computer service allowed to remove a device.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pins {
    pub alfred: [u8; 16],
    pub home: Key,
    pub phone: Key,
    pub phone_endpoint: Key,
    pub computer_endpoint: Key,
    pub service: Key,
    pub link: Key,
    pub computers: BTreeSet<Key>,
    pub list_revision: u64,
    pub list_digest: Key,
}

impl Pins {
    fn digest(&self) -> Result<Key, String> {
        let mut keys = self.computers.clone();
        if self.alfred == [0; 16]
            || self.list_revision == 0
            || self.list_digest == [0; 32]
            || keys.len() > MAX_COMPUTERS
            || !keys.contains(&self.service)
            || keys.contains(&[0; 32])
            || [
                self.home,
                self.phone,
                self.phone_endpoint,
                self.computer_endpoint,
                self.link,
            ]
            .into_iter()
            .any(|key| key == [0; 32] || !keys.insert(key))
        {
            return Err("Missing or overlapping Alfred device identities".into());
        }
        // The two native clients use this same encoding. No renderer strings.
        let bytes =
            serde_json::to_vec(&(DOMAIN, "alfred.devices.v1", self)).map_err(|e| e.to_string())?;
        Ok(Sha256::digest(bytes).into())
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub id: [u8; 16],
    pub started_ms: u64,
    generation: u64,
    list_revision: u64,
    pins: Key,
}

impl Attempt {
    /// Both peers recompute this with their own pins before committing.
    pub fn binding(&self, pins: &Pins) -> Result<Key, String> {
        if self.list_revision != pins.list_revision
            || self.pins != pins.digest()?
            || self.id == [0; 16]
            || self.generation == 0
        {
            return Err("The Alfred device list or device identity changed".into());
        }
        let bytes =
            serde_json::to_vec(&(DOMAIN, "alfred.match.v1", self)).map_err(|e| e.to_string())?;
        Ok(Sha256::digest(bytes).into())
    }

    fn live(&self, now: u64) -> bool {
        now.checked_sub(self.started_ms)
            .is_some_and(|age| age < CHECK_MS)
    }

    fn agreement(&self, code: &MatchedCode, action: &str) -> Value {
        json!({"domain": DOMAIN, "kind": "alfred.agree.v1", "action": action,
            "attempt": self, "match": code.digest(), "selected": code.digits()})
    }

    /// Consume the phone's challenge on *any* answer. Only a correct selection
    /// produces a document eligible for signing by the native phone.
    pub fn selection(
        &self,
        pins: &Pins,
        phone: MatchedCode,
        selected: &str,
    ) -> Result<Value, String> {
        if phone.side() != Side::Phone
            || phone.binding() != self.binding(pins)?
            || selected != phone.digits()
        {
            return Err("The device check did not match".into());
        }
        Ok(self.agreement(&phone, "select-number"))
    }

    /// Only show “Was that you?” for a valid, signed phone choice. The
    /// installed service signs this document only on a separate confirmation.
    pub fn confirmation(
        &self,
        pins: &Pins,
        computer: &MatchedCode,
        choice: &Signed,
        now: u64,
    ) -> Result<Value, String> {
        if !self.live(now)
            || computer.side() != Side::Computer
            || computer.binding() != self.binding(pins)?
        {
            return Err("Expired or invalid device check".into());
        }
        check(
            &pins.phone,
            choice,
            &self.agreement(computer, "select-number"),
        )?;
        Ok(self.agreement(computer, "confirm-share-chat-and-work"))
    }

    pub fn freshness(&self, issued_ms: u64) -> Value {
        json!({"domain": DOMAIN, "kind": "alfred.current.v1", "attempt": self, "issuedMs": issued_ms})
    }

    pub fn removal(&self) -> Value {
        json!({"domain": DOMAIN, "kind": "alfred.remove.v1", "attempt": self})
    }

    pub fn removal_ack(&self) -> Value {
        json!({"domain": DOMAIN, "kind": "alfred.removed.v1", "attempt": self})
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", deny_unknown_fields)]
enum Record {
    Pending {
        attempt: Attempt,
    },
    Cancelled {
        min_revision: u64,
    },
    Matched {
        attempt: Attempt,
        confirmed_ms: u64,
        current_ms: Option<u64>,
        // Keep both decisions for delivery after a restart. Older local-only
        // matches have no proofs and cannot be published as a join.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decisions: Option<Box<[Signed; 2]>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<Key>,
    },
    Removed {
        attempt: Attempt,
        acknowledged: bool,
        // Public identity only. A withdrawal still binds the original link
        // after Off has disposed of its private key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<Key>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decisions: Option<Box<[Signed; 2]>>,
    },
}

/// Evidence only. Even Current is insufficient to release any data.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Status {
    Off,
    Checking,
    NeedsRefresh,
    Current,
    RemovalPending,
}

fn check(key: &Key, signed: &Signed, expected: &Value) -> Result<(), String> {
    if signed.payload.len() > 4096
        || signed.signature.len() > 128
        || verify(key, signed)? != *expected
    {
        return Err("Expected a signed response for this exact Alfred check".into());
    }
    Ok(())
}

/// A local, revision-checked view of one protected scope. Callers must obtain
/// the independent pins again at each transition, including at admission.
pub struct Membership<'a> {
    journal: &'a mut Journal,
    key: String,
    revision: u64,
    record: Record,
    checkpoints: String,
    installation: Option<installed::Installed>,
}

impl Journal {
    pub fn alfred_membership(&mut self, uid: u32, folder: &str) -> Result<Membership<'_>, String> {
        let key = document_key(uid, folder, LEDGER)?;
        let (revision, record) = match self.documents.get(&key) {
            None => (0, Record::Cancelled { min_revision: 1 }),
            Some(doc) => {
                let record = serde_json::from_value(doc.value.clone())
                    .map_err(|_| "Unreadable Alfred membership")?;
                (doc.revision, record)
            }
        };
        let installation = installed::registration(self, uid, folder)?;
        Ok(Membership {
            installation,
            checkpoints: document_key(uid, folder, CHECKPOINTS)?,
            journal: self,
            key,
            revision,
            record,
        })
    }
}

impl Membership<'_> {
    fn save(&mut self, next: Record) -> Result<(), String> {
        if let (Some(installation), Record::Removed { attempt, .. }) = (&mut self.installation, &next) {
            installation.retire(self.journal, attempt.id)?;
        }
        if matches!(&next, Record::Removed { .. } | Record::Cancelled { .. }) {
            self.clear_checkpoints()?;
        }
        let value = serde_json::to_value(&next).map_err(|e| e.to_string())?;
        let doc = self
            .journal
            .store_document(self.key.clone(), self.revision, value)?;
        self.revision = doc.revision;
        self.record = next;
        Ok(())
    }

    /// Recover the original ID for renewal and removal delivery after a
    /// restart. Pending checks have lost their random values and must restart.
    pub fn active_attempt(&self) -> Option<&Attempt> {
        match &self.record {
            Record::Matched { attempt, .. }
            | Record::Removed {
                attempt,
                acknowledged: false,
                ..
            } => Some(attempt),
            _ => None,
        }
    }

    /// Only an explicit start from the native client may begin another check.
    pub fn begin(&mut self, pins: &Pins, now: u64) -> Result<Attempt, String> {
        if let Some(installed) = &self.installation {
            installed.allow_start(pins)?;
        }
        match &self.record {
            Record::Cancelled { min_revision } if pins.list_revision >= *min_revision => {}
            Record::Pending { attempt }
                if !attempt.live(now)
                    && now >= attempt.started_ms
                    && pins.list_revision >= attempt.list_revision => {}
            Record::Removed {
                acknowledged: true,
                attempt,
                ..
            } if pins.list_revision > attempt.list_revision => {}
            _ => return Err("Finish or remove the existing Alfred check first".into()),
        }
        let mut id = [0; 16];
        SystemRandom::new()
            .fill(&mut id)
            .map_err(|_| "Cannot create a device check")?;
        let attempt = Attempt {
            id,
            started_ms: now,
            pins: pins.digest()?,
            list_revision: pins.list_revision,
            generation: self
                .revision
                .checked_add(1)
                .ok_or("Device check revision exhausted")?,
        };
        self.save(Record::Pending {
            attempt: attempt.clone(),
        })?;
        Ok(attempt)
    }

    pub fn cancel(&mut self, id: [u8; 16]) -> Result<(), String> {
        if !matches!(&self.record, Record::Pending { attempt } if attempt.id == id) {
            return Err("No matching device check".into());
        }
        self.off()
    }

    pub fn confirm(
        &mut self,
        pins: &Pins,
        local: &MatchedCode,
        phone: &Signed,
        computer: &Signed,
        now: u64,
    ) -> Result<(), String> {
        let Record::Pending { attempt } = &self.record else {
            return Err("No pending Alfred match".into());
        };
        if attempt.generation != self.revision {
            return Err("Superseded device check".into());
        }
        let confirmed = attempt.confirmation(pins, local, phone, now)?;
        check(&pins.service, computer, &confirmed)?;
        self.save(Record::Matched {
            attempt: attempt.clone(),
            confirmed_ms: now,
            current_ms: None,
            decisions: Some(Box::new([phone.clone(), computer.clone()])),
            link: Some(pins.link),
        })
    }

    /// No peer-to-peer refresh. Every computer with removal authority and the
    /// main phone must attest to the same list and original issuance time.
    /// A missing or sleeping peer can delay renewal, never extend the deadline.
    pub fn refresh(
        &mut self,
        pins: &Pins,
        issued_ms: u64,
        phone: &Signed,
        peers: &[(Key, Signed)],
        now: u64,
    ) -> Result<(), String> {
        let Record::Matched {
            attempt,
            confirmed_ms,
            current_ms,
            decisions,
            link,
        } = &self.record
        else {
            return Err("No confirmed Alfred match".into());
        };
        attempt.binding(pins)?;
        if issued_ms < *confirmed_ms
            || issued_ms > now
            || now - issued_ms >= FRESH_MS
            || current_ms.is_some_and(|last| issued_ms <= last)
        {
            return Err("Stale Alfred device list".into());
        }
        let word = attempt.freshness(issued_ms);
        check(&pins.phone, phone, &word)?;
        let mut required = pins.computers.clone();
        required.remove(&pins.service);
        if peers.len() != required.len() {
            return Err("Waiting for every computer to confirm the list".into());
        }
        for (key, proof) in peers {
            if !required.remove(key) {
                return Err("Unexpected or duplicate device confirmation".into());
            }
            check(key, proof, &word)?;
        }
        self.save(Record::Matched {
            attempt: attempt.clone(),
            confirmed_ms: *confirmed_ms,
            current_ms: Some(issued_ms),
            decisions: decisions.clone(),
            link: *link,
        })
    }

    pub fn status(&self, pins: &Pins, now: u64) -> Status {
        match &self.record {
            Record::Pending { attempt } if attempt.live(now) && attempt.binding(pins).is_ok() => {
                Status::Checking
            }
            Record::Matched {
                attempt,
                confirmed_ms,
                current_ms,
                ..
            } if attempt.binding(pins).is_ok()
                && attempt.live(*confirmed_ms)
                && *confirmed_ms <= now =>
            {
                match current_ms {
                    Some(at) if *at >= *confirmed_ms && *at <= now && now - *at < FRESH_MS => {
                        Status::Current
                    }
                    _ => Status::NeedsRefresh,
                }
            }
            Record::Removed {
                acknowledged: false,
                ..
            } => Status::RemovalPending,
            _ => Status::Off,
        }
    }

    /// Local Off does not require a server, a fresh list, or even a working
    /// phone. It invalidates in-flight confirmations before acknowledging.
    pub fn off(&mut self) -> Result<(), String> {
        match &self.record {
            Record::Pending { attempt } => self.save(Record::Cancelled {
                min_revision: attempt.list_revision,
            }),
            Record::Matched {
                attempt,
                link,
                decisions,
                ..
            } => self.save(Record::Removed {
                attempt: attempt.clone(),
                acknowledged: false,
                link: *link,
                decisions: decisions.clone(),
            }),
            Record::Removed { .. } | Record::Cancelled { .. } => self.clear_checkpoints(),
        }
    }

    pub fn remove_from_peer(
        &mut self,
        pins: &Pins,
        signer: Key,
        proof: &Signed,
    ) -> Result<(), String> {
        let attempt = match &self.record {
            Record::Pending { attempt } | Record::Matched { attempt, .. } => attempt,
            _ => return Err("No matching membership".into()),
        };
        attempt.binding(pins)?;
        if signer != pins.phone && !pins.computers.contains(&signer) {
            return Err("This device cannot remove Alfred".into());
        }
        check(&signer, proof, &attempt.removal())?;
        self.off()
    }

    pub fn acknowledge_off(&mut self, pins: &Pins, proof: &Signed) -> Result<(), String> {
        let Record::Removed {
            attempt,
            acknowledged: false,
            ..
        } = &self.record
        else {
            return Err("No unconfirmed removal".into());
        };
        attempt.binding(pins)?;
        check(&pins.phone, proof, &attempt.removal_ack())?;
        self.save(Record::Removed {
            attempt: attempt.clone(),
            acknowledged: true,
            link: None,
            decisions: None,
        })
    }
}

#[cfg(test)]
mod tests;
