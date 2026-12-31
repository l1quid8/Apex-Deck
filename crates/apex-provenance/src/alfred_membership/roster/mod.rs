//! Verified One Alfred membership replicated over untrusted delivery.
//!
//! The main phone orders changes, it cannot supply either an installation's
//! pins or its signed decision. An outstanding removal stops links immediately,
//! including while the phone is away. None of this grants a Deck session.
//!
//! As for other Journal operations, serialize each transaction, persist the
//! entire change before sending its response, and roll back on storage errors.
use super::*;
use crate::sign;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::collections::BTreeMap;

pub mod access;
mod changes;
mod checkpoints;
mod home;
pub use checkpoints::Checkpoint;
pub mod enrollment;
mod link;
mod sync;
pub mod work;
pub use changes::{Applied, Commit, Join, Removal, Target, Withdrawal};
pub use link::{Challenge, Link, PendingLink, Response};
pub use sync::{Receipt, Renewal};

type Id = [u8; 16];
const MAX_JOINS: usize = 128;

/// Independently established by native enrollment. Never decoded from sync
/// frames. The home is the authenticated server endpoint, not an SSH label.
#[derive(Clone, Copy, Serialize)]
pub struct Roots {
    pub alfred: Id,
    pub home: Key,
    pub phone: Key,
    pub phone_endpoint: Key,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Computer {
    pub service: Key,
    pub endpoint: Key,
    pub link: Key,
}

/// Obtained from this installation on each open, never from the peer.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Site {
    Phone,
    Home,
    Computer(Computer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub revision: u64,
    pub digest: Key,
}

#[derive(Clone)]
struct Member {
    device: Computer,
    attempt: Attempt,
}

#[derive(Clone)]
struct View {
    head: Head,
    members: BTreeMap<Key, Member>,
    stopped: bool,
    joined: usize,
    retired_links: BTreeSet<Key>,
}

fn digest(value: &impl Serialize) -> Result<Key, String> {
    Ok(Sha256::digest(serde_json::to_vec(value).map_err(|e| e.to_string())?).into())
}

pub fn signing_identity(key: &Ed25519KeyPair) -> Key {
    key.public_key()
        .as_ref()
        .try_into()
        .expect("Ed25519 public identity")
}

fn ensure_key(expected: Key, key: &Ed25519KeyPair) -> Result<(), String> {
    if signing_identity(key) != expected {
        return Err("Wrong Alfred installation key".into());
    }
    Ok(())
}

impl Roots {
    /// Check independent phone signing, transport and home identities before
    /// using the pins for a native sign-in or opening a replica.
    pub fn validate(self) -> Result<(), String> {
        self.empty().map(|_| ())
    }

    fn empty(self) -> Result<View, String> {
        let keys = BTreeSet::from([self.phone, self.phone_endpoint, self.home]);
        if keys.len() != 3 || keys.contains(&[0; 32]) || self.alfred == [0; 16] {
            return Err("Invalid Alfred trust roots".into());
        }
        Ok(View {
            head: Head {
                revision: 0,
                digest: digest(&(DOMAIN, "alfred.root.v1", self))?,
            },
            members: BTreeMap::new(),
            stopped: false,
            joined: 0,
            retired_links: BTreeSet::new(),
        })
    }
}

impl View {
    fn pins(&self, roots: Roots, device: Computer) -> Result<Pins, String> {
        if self.stopped || self.joined >= MAX_JOINS || self.members.len() >= MAX_COMPUTERS {
            return Err("The Alfred list cannot accept another computer".into());
        }
        let mut used = BTreeSet::from([roots.home, roots.phone, roots.phone_endpoint, [0; 32]]);
        used.extend(self.retired_links.iter().copied());
        let mut computers = BTreeSet::new();
        for d in self.members.values().map(|m| m.device).chain([device]) {
            if ![d.service, d.endpoint, d.link]
                .into_iter()
                .all(|k| used.insert(k))
            {
                return Err("Missing or overlapping Alfred installation keys".into());
            }
            computers.insert(d.service);
        }
        Ok(Pins {
            alfred: roots.alfred,
            home: roots.home,
            phone: roots.phone,
            phone_endpoint: roots.phone_endpoint,
            service: device.service,
            computer_endpoint: device.endpoint,
            link: device.link,
            computers,
            list_revision: self.head.revision + 1,
            // The attempt ID is generated *after* both sides know these pins.
            list_digest: digest(&(DOMAIN, "alfred.propose.v1", self.head, device))?,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    owner: Key,
    log: Vec<Commit>,
    pending: Vec<Removal>,
    receipts: Vec<Receipt>,
    renewal: Option<Renewal>,
    conflict: Option<Box<Commit>>,
    // Minimum acceptable issue time and latest locally observed transition
    // are separate. Network delay can put a valid issue before the latter.
    clock_floor: u64,
    #[serde(default)]
    observed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enrollment: Option<enrollment::Checkpoint>,
    #[serde(default, skip_serializing_if = "home::Protection::empty")]
    protection: home::Protection,
}

pub struct Replica<'a> {
    local: Membership<'a>,
    roots: Roots,
    site: Site,
    key: String,
    revision: u64,
    state: State,
    // Derived only by replaying verified events. No serialized list of grants.
    history: Vec<View>,
}

impl Journal {
    pub fn alfred_replica(
        &mut self,
        uid: u32,
        folder: &str,
        roots: Roots,
        site: Site,
    ) -> Result<Replica<'_>, String> {
        let key = document_key(uid, folder, ROSTER)?;
        let empty = roots.empty()?;
        // A dedicated link key lasts one agreement. The protected service
        // and endpoint stay pinned through deletion and generation of a link.
        let installation = match site {
            Site::Computer(d) => Site::Computer(Computer { link: [0; 32], ..d }),
            other => other,
        };
        let owner = digest(&(DOMAIN, "alfred.replica.v1", &key, roots, installation))?;
        let (revision, state) = match self.documents.get(&key) {
            Some(doc) => (
                doc.revision,
                serde_json::from_value(doc.value.clone())
                    .map_err(|_| "Unreadable Alfred device list")?,
            ),
            None => (
                0,
                State {
                    owner,
                    log: vec![],
                    pending: vec![],
                    receipts: vec![],
                    renewal: None,
                    conflict: None,
                    clock_floor: 0,
                    observed_ms: 0,
                    enrollment: None,
                    protection: Default::default(),
                },
            ),
        };
        if state.owner != owner
            || state.log.len() > MAX_JOINS * 2 + 1
            || state.pending.len() > MAX_COMPUTERS + 2
            || state.receipts.len() > state.log.len() * (MAX_COMPUTERS + 1)
        {
            return Err("Invalid or changed Alfred installation".into());
        }
        state.protection.validate(site)?;
        let mut replica = Replica {
            local: self.alfred_membership(uid, folder)?,
            key,
            revision,
            roots,
            site,
            state,
            history: vec![empty],
        };
        for entry in &replica.state.log {
            let view = replica.next(entry)?;
            replica.history.push(view);
        }
        for notice in &replica.state.pending {
            replica.check_notice(notice)?;
        }
        for receipt in &replica.state.receipts {
            replica.check_receipt(receipt)?;
        }
        if let Some(renewal) = &replica.state.renewal {
            if renewal.issued != replica.state.clock_floor {
                return Err("Inconsistent Alfred renewal time".into());
            }
            replica.check_renewal(renewal)?;
        }
        if let Some(check) = &replica.state.enrollment {
            check.validate(&replica)?;
        }
        Ok(replica)
    }
}

impl Replica<'_> {
    fn view(&self) -> &View {
        self.history.last().expect("the root is always present")
    }

    fn at(&self, head: Head) -> Result<&View, String> {
        self.history
            .get(usize::try_from(head.revision).map_err(|_| "Invalid revision")?)
            .filter(|v| v.head == head)
            .ok_or_else(|| "Missing or conflicting Alfred revision".into())
    }

    pub fn head(&self) -> Head {
        self.view().head
    }

    fn identity(&self) -> Key {
        match self.site {
            Site::Phone => self.roots.phone,
            Site::Home => self.roots.home,
            Site::Computer(d) => d.service,
        }
    }

    fn save(&mut self, state: State) -> Result<(), String> {
        let value = serde_json::to_value(&state).map_err(|e| e.to_string())?;
        let doc = self
            .local
            .journal
            .store_document(self.key.clone(), self.revision, value)?;
        self.revision = doc.revision;
        self.state = state;
        Ok(())
    }

    fn ready(&self) -> Result<(), String> {
        if self.state.conflict.is_some() || self.view().stopped || !self.state.pending.is_empty() {
            return Err("Alfred membership is paused".into());
        }
        Ok(())
    }

    /// A local agreement must match the *original* join. Later revisions
    /// change head and require a fresh renewal, never a new number comparison.
    fn participating(&self) -> Result<(), String> {
        self.ready()?;
        if let Site::Computer(d) = self.site {
            let member = self
                .view()
                .members
                .get(&d.service)
                .ok_or("Computer has not joined")?;
            if member.device != d
                || !matches!(&self.local.record,
                Record::Matched { attempt, confirmed_ms, decisions: Some(_), .. }
                if attempt == &member.attempt && attempt.live(*confirmed_ms))
            {
                return Err("Local Alfred is off or this installation changed".into());
            }
        }
        Ok(())
    }

    pub fn pins_for(&self, device: Computer) -> Result<Pins, String> {
        self.ready()?;
        self.view().pins(self.roots, device)
    }

    pub fn begin(&mut self, now: u64) -> Result<(Attempt, Pins), String> {
        let Site::Computer(device) = self.site else {
            return Err("Expected a computer".into());
        };
        let pins = self.pins_for(device)?;
        let attempt = self.local.begin(&pins, now)?;
        Ok((attempt, pins))
    }

    pub fn confirm(
        &mut self,
        code: &MatchedCode,
        phone: &Signed,
        computer: &Signed,
        now: u64,
    ) -> Result<Join, String> {
        let Site::Computer(device) = self.site else {
            return Err("Expected a computer".into());
        };
        let pins = self.pins_for(device)?;
        self.local.confirm(&pins, code, phone, computer, now)?;
        self.join_request()
    }

    pub fn join_request(&self) -> Result<Join, String> {
        let (
            Site::Computer(device),
            Record::Matched {
                attempt,
                decisions: Some(decisions),
                link: Some(link),
                ..
            },
        ) = (self.site, &self.local.record)
        else {
            return Err("No confirmed join to deliver".into());
        };
        if device.link != *link {
            return Err("The Alfred link key changed during enrollment".into());
        }
        Ok(Join {
            device,
            attempt: attempt.clone(),
            decisions: decisions.clone(),
        })
    }
}

#[cfg(test)]
mod tests;
