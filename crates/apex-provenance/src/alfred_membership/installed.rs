//! Installed computer identity. Only public pins live in the journal. The
//! broker keeps service and per-agreement keys in its own private directory.
//! The daemon can learn the public keys, never choose them or sign with them.
use super::*;
use crate::{sign, Signed};
pub use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair;

mod desktop;
pub use desktop::{Desktop, Presentation};
use roster::{signing_identity, Computer};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    service: Key,
    link: Key,
}

impl Identity {
    fn validate(self, authority: &[u8]) -> Result<Self, String> {
        if self.service == self.link
            || [self.service, self.link]
                .iter()
                .any(|k| *k == [0; 32] || k == authority)
        {
            return Err("Invalid Alfred service identity".into());
        }
        Ok(self)
    }

    /// The transport supplies its own endpoint, independently of the broker.
    pub fn computer(self, endpoint: Key) -> Result<Computer, String> {
        if [[0; 32], self.service, self.link].contains(&endpoint) {
            return Err("Invalid Alfred computer endpoint".into());
        }
        Ok(Computer {
            service: self.service,
            endpoint,
            link: self.link,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    identity: Identity,
    retired: Option<[u8; 16]>,
}

pub(super) struct Installed {
    document: String,
    revision: u64,
    entry: Registration,
}

impl Installed {
    pub(super) fn allow_start(&self, pins: &Pins) -> Result<(), String> {
        if self.entry.retired.is_some()
            || self.entry.identity.service != pins.service
            || self.entry.identity.link != pins.link
        {
            return Err("Retired or changed Alfred installation".into());
        }
        Ok(())
    }

    // Both locally initiated Off and a verified remote departure retire the
    // same private key. Save the tombstone together with the membership change.
    pub(super) fn retire(&mut self, journal: &mut Journal, id: [u8; 16]) -> Result<(), String> {
        if let Some(old) = self.entry.retired {
            return if old == id {
                Ok(())
            } else {
                Err("Alfred check changed".into())
            };
        }
        self.entry.retired = Some(id);
        let value = serde_json::to_value(&self.entry).map_err(|e| e.to_string())?;
        self.revision = journal
            .store_document(self.document.clone(), self.revision, value)?
            .revision;
        Ok(())
    }
}

pub(super) fn registration(
    journal: &Journal,
    uid: u32,
    folder: &str,
) -> Result<Option<Installed>, String> {
    let document = document_key(uid, folder, INSTALLATION)?;
    let Some(doc) = journal.documents.get(&document) else {
        return Ok(None);
    };
    let entry =
        serde_json::from_value(doc.value.clone()).map_err(|_| "Unreadable Alfred installation")?;
    Ok(Some(Installed {
        document,
        revision: doc.revision,
        entry,
    }))
}

/// A service signer lives inside the broker for the duration of a direct
/// connection. No key bytes, arbitrary signing operation or private link
/// material are returned to the transport.
pub struct ComputerService {
    uid: u32,
    folder: String,
    device: Computer,
    signer: Ed25519KeyPair,
}

impl ComputerService {
    /// The independently pinned computer includes the actual local endpoint.
    /// Off still needs its original service key and public link for delivery.
    pub fn open(
        journal: &Journal,
        uid: u32,
        folder: &str,
        pinned: Computer,
        keys: &impl KeyStore,
    ) -> Result<Self, String> {
        let local = registration(journal, uid, folder)?
            .ok_or("Missing installed Alfred identity")?
            .entry;
        let device = local.identity.computer(pinned.endpoint)?;
        if device != pinned {
            return Err("Computer differs from the installed Alfred identity".into());
        }
        if local.retired.is_some() {
            keys.discard_link()?;
        }
        let signer = keys.service(false)?;
        if signing_identity(&signer) != device.service {
            return Err("Alfred service key changed".into());
        }
        if local.retired.is_none() && signing_identity(&keys.link(false)?) != device.link {
            return Err("Alfred link key changed".into());
        }
        Ok(Self {
            uid,
            folder: folder.into(),
            device,
            signer,
        })
    }

    /// Caller supplies the authenticated direct transport and native roots,
    /// never values from a remote frame or a renderer command.
    pub fn connect(
        &self,
        roots: roster::Roots,
        peer: Key,
        binding: Key,
    ) -> Result<roster::enrollment::Enrollment<'_>, String> {
        let local = roster::enrollment::Installation {
            uid: self.uid,
            folder: &self.folder,
            roots,
            site: roster::Site::Computer(self.device),
            signer: &self.signer,
        };
        roster::enrollment::Enrollment::connect(local, self.device, peer, binding)
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
enum Operation {
    #[serde(rename = "alfred_identity")]
    Identity {
        #[serde(rename = "dataDir")]
        folder: String,
        nonce: String,
    },
    #[serde(rename = "alfred_state")]
    State {
        #[serde(rename = "dataDir")]
        folder: String,
        nonce: String,
    },
    #[serde(rename = "alfred_answer")]
    Answer {
        #[serde(rename = "dataDir")]
        folder: String,
        nonce: String,
        prompt: Value,
        action: String,
    },
    #[serde(rename = "alfred_off")]
    Off {
        #[serde(rename = "dataDir")]
        folder: String,
        nonce: String,
        #[serde(rename = "attemptId")]
        attempt_id: [u8; 16],
    },
}

/// Authenticated by the platform broker before dispatch. No wire field selects
/// a role, OS user, key file or service root.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    Daemon,
    App,
}

impl Peer {
    pub fn authenticated(ui: bool, daemon: bool) -> Result<Self, String> {
        match (ui, daemon) {
            (false, true) => Ok(Self::Daemon),
            (true, false) => Ok(Self::App),
            _ => Err("Expected one installed Alfred peer".into()),
        }
    }
}

pub trait KeyStore {
    /// A partial first creation may be resumed. An established key must never
    /// be generated again, even if a subsequent read fails.
    fn service(&self, create: bool) -> Result<Ed25519KeyPair, String>;
    fn link(&self, create: bool) -> Result<Ed25519KeyPair, String>;
    fn discard_link(&self) -> Result<(), String>;
}

fn identity_answer(uid: u32, folder: &str, nonce: &str, identity: Identity) -> Value {
    json!({"domain":DOMAIN,"kind":"alfred.identity.v1","uid":uid,"dataDir":folder,
        "nonce":nonce,"identity":identity})
}

fn challenge(nonce: &str) -> Result<(), String> {
    if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid Alfred service challenge".into());
    }
    Ok(())
}

struct Scope<'a> {
    uid: u32,
    folder: &'a str,
    document: String,
}

impl<'a> Scope<'a> {
    fn new(uid: u32, folder: &'a str) -> Result<Self, String> {
        if folder.len() > 4096
            || folder.contains(['\0', '\\'])
            || folder.split('/').any(|part| part == "." || part == "..")
        {
            return Err("Invalid Alfred service scope".into());
        }
        Ok(Self {
            uid,
            folder,
            document: document_key(uid, folder, INSTALLATION)?,
        })
    }

    fn identity(
        &self,
        journal: &mut Journal,
        authority: &[u8],
        keys: &impl KeyStore,
    ) -> Result<Identity, String> {
        let existing = registration(journal, self.uid, self.folder)?;
        if let Some(installation) = &existing {
            if installation.entry.retired.is_some() {
                // Retry cleanup after a crash between committing Off and
                // retiring the private key. Do not silently rejoin.
                keys.discard_link()?;
                return Err("This Alfred link has been switched off".into());
            }
        } else {
            for name in [LEDGER, ROSTER, CHECKPOINTS] {
                if journal
                    .documents
                    .contains_key(&document_key(self.uid, self.folder, name)?)
                {
                    return Err("Missing established Alfred installation".into());
                }
            }
        }
        let create = existing.is_none();
        let identity = Identity {
            service: signing_identity(&keys.service(create)?),
            link: signing_identity(&keys.link(create)?),
        }
        .validate(authority)?;
        match existing {
            Some(old) if old.entry.identity != identity => {
                return Err("Alfred installation keys changed".into())
            }
            None => {
                let value = serde_json::to_value(Registration {
                    identity,
                    retired: None,
                })
                .map_err(|e| e.to_string())?;
                journal.store_document(self.document.clone(), 0, value)?;
            }
            _ => {}
        }
        Ok(identity)
    }

    fn off(&self, journal: &mut Journal, id: [u8; 16]) -> Result<(), String> {
        let mut membership = journal.alfred_membership(self.uid, self.folder)?;
        let installation = membership
            .installation
            .as_ref()
            .ok_or("No Alfred installation")?;
        if let Some(retired) = installation.entry.retired {
            return if retired == id {
                Ok(())
            } else {
                Err("Alfred check changed".into())
            };
        }
        let attempt = match &membership.record {
            Record::Pending { attempt }
            | Record::Matched { attempt, .. }
            | Record::Removed { attempt, .. } => attempt,
            _ => return Err("No Alfred check to turn off".into()),
        };
        if attempt.id != id || id == [0; 16] {
            return Err("Alfred check changed".into());
        }
        membership.off()?;
        // Explicit Off during a pending check also retires the link. A
        // normal cancellation or incorrect number can retry with the same key.
        membership
            .installation
            .as_mut()
            .ok_or("No Alfred installation")?
            .retire(membership.journal, id)
    }
}

pub fn handles(request: &Value) -> bool {
    matches!(
        request["op"].as_str(),
        Some("alfred_identity" | "alfred_state" | "alfred_answer" | "alfred_off")
    )
}

impl Desktop {
    fn prepare(
        &self,
        journal: &mut Journal,
        authority: &Ed25519KeyPair,
        uid: u32,
        peer: Peer,
        request: &Value,
        keys: &impl KeyStore,
    ) -> Result<(Signed, bool), String> {
        let operation: Operation = serde_json::from_value(request.clone())
            .map_err(|_| "Invalid Alfred service operation")?;
        let (payload, retire) = match operation {
            Operation::Identity { folder, nonce } if peer == Peer::Daemon => {
                challenge(&nonce)?;
                let scope = Scope::new(uid, &folder)?;
                let identity = scope.identity(journal, authority.public_key().as_ref(), keys)?;
                (identity_answer(uid, &folder, &nonce, identity), false)
            }
            Operation::State { folder, nonce } if peer == Peer::App => {
                challenge(&nonce)?;
                let scope = Scope::new(uid, &folder)?;
                let state = self.state(journal, signing_identity(authority), &scope)?;
                (
                    json!({"domain":DOMAIN,"kind":"alfred.state.v1","uid":uid,"dataDir":folder,
                "nonce":nonce,"state":state}),
                    false,
                )
            }
            Operation::Answer {
                folder,
                nonce,
                prompt,
                action,
            } if peer == Peer::App => {
                challenge(&nonce)?;
                let scope = Scope::new(uid, &folder)?;
                self.answer(
                    journal,
                    signing_identity(authority),
                    &scope,
                    &prompt,
                    &action,
                )?;
                // The driver still has to recheck the channel, exact prompt and
                // journal under lock. This receipt only acknowledges the handoff.
                (
                    json!({"domain":DOMAIN,"kind":"alfred.answered.v1","uid":uid,"dataDir":folder,
                "nonce":nonce,"prompt":prompt,"action":action}),
                    false,
                )
            }
            Operation::Off {
                folder,
                nonce,
                attempt_id,
            } if peer == Peer::App => {
                challenge(&nonce)?;
                let scope = Scope::new(uid, &folder)?;
                scope.off(journal, attempt_id)?;
                self.dismiss(signing_identity(authority), &scope, attempt_id);
                (
                    json!({"domain":DOMAIN,"kind":"alfred.off.v1","uid":uid,"dataDir":folder,
                "nonce":nonce,"attemptId":attempt_id}),
                    true,
                )
            }
            _ => return Err("Wrong installed peer for this Alfred operation".into()),
        };
        Ok((sign(authority, &payload)?, retire))
    }

    /// Serialize with the ordinary service journal. The callback must durably
    /// persist the supplied journal before returning. On an ambiguous save the
    /// caller must reopen the journal before handling any further requests.
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch(
        &self,
        journal: &mut Journal,
        authority: &Ed25519KeyPair,
        uid: u32,
        peer: Peer,
        request: &Value,
        keys: &impl KeyStore,
        save: impl FnOnce(&mut Journal) -> Result<(), String>,
    ) -> Result<Signed, String> {
        if !matches!(journal.change()?, crate::Change::None) {
            return Err("Alfred operation requires a committed journal".into());
        }
        let (response, retire) = self.prepare(journal, authority, uid, peer, request, keys)?;
        if !matches!(journal.change()?, crate::Change::None) {
            save(journal)?;
            journal.committed();
        }
        if retire {
            keys.discard_link()?;
        }
        Ok(response)
    }

    /// A service driving a direct channel uses the same serialized store
    /// for the connection and app requests, including an offline Off.
    pub fn request<F: FnMut(&mut Journal) -> Result<(), String>>(
        &self,
        store: &mut roster::enrollment::Store<F>,
        authority: &Ed25519KeyPair,
        uid: u32,
        peer: Peer,
        request: &Value,
        keys: &impl KeyStore,
    ) -> Result<Signed, String> {
        let (response, retire) = store
            .transaction(|journal| self.prepare(journal, authority, uid, peer, request, keys))?;
        if retire {
            keys.discard_link()?;
        }
        Ok(response)
    }
}

fn verify_identity(
    authority: &[u8],
    signed: &Signed,
    uid: u32,
    folder: &str,
    nonce: &str,
) -> Result<Identity, String> {
    challenge(nonce)?;
    let payload = verify(authority, signed)?;
    let identity: Identity = serde_json::from_value(payload["identity"].clone())
        .map_err(|_| "Invalid Alfred identity reply")?;
    if payload != identity_answer(uid, folder, nonce, identity) {
        return Err("Alfred service identity binding mismatch".into());
    }
    identity.validate(authority)
}

/// Local daemon only. No environment override, renderer inputs, or fallback
/// to the ordinary iroh identity if the installed service is unavailable.
#[cfg(any(unix, windows))]
pub fn identity(data_dir: &std::path::Path) -> Result<Identity, String> {
    use crate::io;
    let canonical = data_dir.canonicalize().map_err(|e| e.to_string())?;
    let _ownership = crate::ownership::require(&canonical)?;
    #[cfg(unix)]
    let (uid, folder, public) = (
        unsafe { libc::geteuid() },
        canonical
            .to_str()
            .ok_or("Host folder is not UTF-8")?
            .to_owned(),
        std::path::Path::new(crate::ROOT).join("public-key"),
    );
    #[cfg(windows)]
    let (uid, folder, public) = (
        0,
        crate::windows::folder(&canonical)?,
        crate::windows::public_path()?,
    );
    let nonce = io::challenge()?;
    let response = io::exchange(&json!({"op":"alfred_identity","dataDir":folder,"nonce":nonce}))?;
    if let Some(error) = response["error"].as_str() {
        return Err(error.to_owned());
    }
    let signed = serde_json::from_value(response).map_err(|_| "Invalid Alfred service reply")?;
    verify_identity(
        &io::root_file_limit(&public, 32)?,
        &signed,
        uid,
        &folder,
        &nonce,
    )
}

#[cfg(test)]
mod tests;
