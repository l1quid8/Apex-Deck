//! One-time adoption of a headless home. The verified SSH channel supplies
//! the host fingerprint and session binding. They are not Deck wire fields.
//! Opening a shell, pairing a phone, or knowing a host name cannot call this
//! module. Only a dedicated native SSH exec stream may carry this protocol.
//! The production daemon has no registered SSH command or network route.
use crate::{
    devices::{now_ms, Devices},
    files,
};
use apex_provenance::{alfred_membership::roster::Roots, verify, Signed, DOMAIN};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine,
};
use iroh::SecretKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

const FILE: &str = "alfred-home-v1.json";
const TTL: u64 = 10 * 60 * 1000;
const LIMIT: usize = 16 * 1024;
type Key = [u8; 32];

mod router;
pub(crate) use router::{route, Router};
#[cfg(all(unix, any(target_os = "linux", test)))]
pub mod activation;
#[cfg(unix)]
pub mod sessions;

#[cfg(any(unix, test))]
#[allow(dead_code)] // No production SSH subsystem registers this yet.
pub(crate) mod ssh;

/// Native-only values from a completed SSH sign-in. Never accept the observed
/// fingerprint or channel binding from the advertised machine or a web page.
struct Login {
    fingerprint: Key,
    binding: Key,
    started: Instant,
}

impl Login {
    fn checked(pinned: Key, authenticated: Key, binding: Key) -> Result<Self, String> {
        if pinned == [0; 32] || pinned != authenticated || binding == [0; 32] {
            return Err("The verified server sign-in does not match this machine".into());
        }
        Ok(Self {
            fingerprint: pinned,
            binding,
            started: Instant::now(),
        })
    }

    /// Deliver the challenge only on this SSH session. The phone verifies
    /// both the sign-in and the server's separate, previously saved Deck key.
    pub fn begin<'a>(
        &'a self,
        devices: &'a Devices,
        endpoint: &'a SecretKey,
        roots: Roots,
    ) -> Result<Pending<'a>, String> {
        if self.started.elapsed() >= Duration::from_millis(TTL) {
            return Err("Sign in to the server again".into());
        }
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).map_err(|_| "Cannot start server verification")?;
        let issued = now_ms();
        let challenge = with_pairing(devices, endpoint, roots, |_, epoch, revision| {
            let body = Body {
                fingerprint: self.fingerprint,
                session: Sha256::digest(self.binding).into(),
                epoch,
                revision,
                issued,
                nonce,
            };
            body.verify_time(issued)?;
            let proof = server_signature(endpoint, &body.offer(roots))?;
            Ok(Challenge { body, proof })
        })?;
        Ok(Pending {
            login: self,
            devices,
            endpoint,
            roots,
            challenge,
        })
    }
}

fn with_pairing<T>(
    devices: &Devices,
    endpoint: &SecretKey,
    roots: Roots,
    action: impl FnOnce(&Path, Key, u64) -> Result<T, String>,
) -> Result<T, String> {
    if endpoint.public().as_bytes() != &roots.home {
        return Err("The saved Deck server identity changed".into());
    }
    // Reuse the membership verifier's checks for zero and overlapping pins.
    roots.validate()?;
    let id: String = roots
        .phone_endpoint
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    devices.with_trusted_pairing(&id, |data, epoch, revision| {
        action(data, Sha256::digest(epoch.as_bytes()).into(), revision)
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    fingerprint: Key,
    session: Key,
    epoch: Key,
    revision: u64,
    issued: u64,
    nonce: Key,
}

impl Body {
    fn offer(&self, roots: Roots) -> Value {
        json!({"domain":DOMAIN,"kind":"alfred.home.offer.v1","roots":roots,"check":self})
    }

    fn verify_time(&self, now: u64) -> Result<(), String> {
        if self.issued == 0
            || self.nonce == [0; 32]
            || self.session == [0; 32]
            || self.fingerprint == [0; 32]
            || !now.checked_sub(self.issued).is_some_and(|age| age < TTL)
        {
            return Err("Expired or incomplete server verification".into());
        }
        Ok(())
    }
}

fn server_signature(key: &SecretKey, value: &Value) -> Result<Signed, String> {
    let payload = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let signature = STANDARD.encode(key.sign(payload.as_bytes()).to_bytes());
    Ok(Signed { payload, signature })
}

fn check(key: &Key, signed: &Signed, expected: Value) -> Result<(), String> {
    if signed.payload.len() > 4096
        || signed.signature.len() > 128
        || verify(key, signed)? != expected
    {
        return Err("The Alfred server decision does not match this sign-in".into());
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Challenge {
    body: Body,
    proof: Signed,
}

impl Challenge {
    fn decision(&self, roots: Roots) -> Value {
        // The phone builds these words independently from the checked pins.
        // The signature covers the exact title, summary and affirmative action.
        let summary = format!(
            "Make this server Alfred's home. Your shared chat and memory will be stored here.\n\nSSH key SHA256:{}\nDeck ID {}",
            STANDARD_NO_PAD.encode(self.body.fingerprint),
            STANDARD_NO_PAD.encode(roots.home)
        );
        json!({"domain":DOMAIN,"kind":"alfred.home.trust.v1","action":"trust-as-home",
            "roots":roots,"check":self.body,"title":"Trust this machine?",
            "summary":summary,"button":"Trust"})
    }

    /// Called only inside trusted phone code. This is the exact intent to
    /// approve in the native UI. The server cannot issue this signature.
    pub fn verify_on_phone(&self, login: &Login, pins: Roots) -> Result<Value, String> {
        pins.validate()?;
        if login.fingerprint != self.body.fingerprint
            || <Key>::from(Sha256::digest(login.binding)) != self.body.session
            || login.started.elapsed() >= Duration::from_millis(TTL)
        {
            return Err("Expected the same verified SSH sign-in".into());
        }
        self.body.verify_time(now_ms())?;
        check(&pins.home, &self.proof, self.body.offer(pins))?;
        Ok(self.decision(pins))
    }
}

struct Pending<'a> {
    login: &'a Login,
    devices: &'a Devices,
    endpoint: &'a SecretKey,
    roots: Roots,
    challenge: Challenge,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Agreement {
    challenge: Challenge,
    approval: Signed,
}

impl Pending<'_> {
    pub fn challenge(&self) -> &Challenge {
        &self.challenge
    }

    /// Consume the exchange. A trusted pairing revision is held through
    /// publication, so a revoke or restore cannot race the final check.
    pub fn finish(self, approval: Signed) -> Result<Signed, String> {
        let roots = self.roots;
        with_pairing(
            self.devices,
            self.endpoint,
            roots,
            |data, epoch, revision| {
                let expected = self.challenge.verify_on_phone(self.login, roots)?;
                check(&roots.phone, &approval, expected)?;
                if epoch != self.challenge.body.epoch || revision != self.challenge.body.revision {
                    return Err("The server trust or pairing changed".into());
                }
                let file = data.join(FILE);
                // A fresh challenge must never acknowledge an older decision.
                // A lost reply is recovered only through the pinned read path.
                if read(&file)?.is_some() {
                    return Err(
                        "An Alfred home already exists. Recover its original decision".into(),
                    );
                }
                let agreement = Agreement {
                    challenge: self.challenge,
                    approval,
                };
                let answer = receipt(
                    &agreement,
                    roots,
                    self.endpoint,
                    epoch,
                    revision,
                    self.login.fingerprint,
                )?;
                let encoded = serde_json::to_string(&agreement).map_err(|e| e.to_string())?;
                if encoded.len() > LIMIT {
                    return Err("Alfred home record is too large".into());
                }
                // Atomically publish once, even across independent registries.
                // The staging name is unique to this challenge. Never replace
                // the winning file or fall back to an overwriting rename.
                let tag = agreement
                    .challenge
                    .body
                    .nonce
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                let staging = data.join(format!("alfred-home-{tag}.pending"));
                files::write_private(&staging, &encoded)?;
                let published = std::fs::hard_link(&staging, &file);
                let _ = std::fs::remove_file(&staging);
                published.map_err(|_| {
                    "Unable to publish a new Alfred home. Check for an existing decision"
                })?;
                #[cfg(unix)]
                std::fs::File::open(data)
                    .and_then(|dir| dir.sync_all())
                    .map_err(|_| "Check the saved Alfred home before retrying")?;
                Ok(answer)
            },
        )
    }
}

fn read(file: &Path) -> Result<Option<Agreement>, String> {
    let file = match std::fs::File::open(file) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Cannot read the existing Alfred home".into()),
    };
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read Alfred home")?;
    if bytes.len() > LIMIT {
        return Err("Alfred home record is too large".into());
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "Unreadable Alfred home record".into())
}

fn receipt(
    saved: &Agreement,
    roots: Roots,
    endpoint: &SecretKey,
    epoch: Key,
    revision: u64,
    fingerprint: Key,
) -> Result<Signed, String> {
    let body = &saved.challenge.body;
    if body.epoch != epoch || body.revision != revision || body.fingerprint != fingerprint {
        return Err("The saved server or phone has changed".into());
    }
    check(&roots.home, &saved.challenge.proof, body.offer(roots))?;
    check(
        &roots.phone,
        &saved.approval,
        saved.challenge.decision(roots),
    )?;
    server_signature(
        endpoint,
        &json!({"domain":DOMAIN,"kind":"alfred.home.accepted.v1",
        "roots":roots,"fingerprint":fingerprint,"epoch":epoch,"revision":revision,
        "agreement":Sha256::digest(saved.approval.payload.as_bytes()).as_slice()}),
    )
}

/// Recovery uses independently pinned roots. A local file cannot appoint a
/// different phone. This receipt proves adoption only, never access or work.
fn recover(
    devices: &Devices,
    endpoint: &SecretKey,
    roots: Roots,
    pinned_ssh: Key,
) -> Result<Signed, String> {
    with_pairing(devices, endpoint, roots, |data, epoch, revision| {
        let saved = read(&data.join(FILE))?.ok_or("This server has no Alfred home")?;
        receipt(&saved, roots, endpoint, epoch, revision, pinned_ssh)
    })
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
pub(in crate::alfred_link) fn adopt_fixture(
    devices: &Devices,
    key: &SecretKey,
    phone: apex_provenance::alfred_membership::roster::enrollment::Installation<'_>,
) -> Result<(), String> {
    let login = Login::checked([5; 32], [5; 32], [6; 32])?;
    let pending = login.begin(devices, key, phone.roots)?;
    let decision = pending.challenge().verify_on_phone(&login, phone.roots)?;
    pending.finish(apex_provenance::sign(phone.signer, &decision)?)?;
    Ok(())
}
