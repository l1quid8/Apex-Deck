//! Standalone Linux home. Only the daemon holding the data lock can resume
//! an explicitly provisioned handoff. A saved pairing, the SSH receipt and
//! a backup of the app directory are each insufficient to start sharing.
use super::{recover, sessions::Joined, Key, Roots, Signed, DOMAIN};
use crate::{
    alfred_link::transfer::{service, status},
    devices::now_ms,
    protocol::Daemon,
    remote_settings,
};
use apex_host::{
    lock::DataLock,
    one_alfred::handoff::{Handoff, ReplyProvider},
};
use apex_provenance::{
    alfred_membership::roster::{enrollment::Store, Head, Site},
    Journal,
};
use iroh::Endpoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::sync::{watch, Mutex};

mod disk;
use disk::Snapshot;

const INVALID: &str = "One Alfred installation changed or unavailable";

/// File under an administrator-controlled path, independent of the app and
/// SSH login. Never accept this type from a client or an environment option.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Provision {
    version: u8,
    domain: String,
    uid: u32,
    data_dir: String,
    device: u64,
    inode: u64,
    assistant: String,
    alfred: [u8; 16],
    home: Key,
    phone: Key,
    phone_endpoint: Key,
    ssh: Key,
    receipt: Key,
    anchor: Head,
}

impl Provision {
    fn roots(&self) -> Roots {
        Roots {
            alfred: self.alfred,
            home: self.home,
            phone: self.phone,
            phone_endpoint: self.phone_endpoint,
        }
    }

    fn validate(&self, uid: u32, data: &Path) -> Result<(), String> {
        let dir = data.symlink_metadata().map_err(|_| INVALID)?;
        self.roots().validate()?;
        if self.version != 1
            || self.domain != DOMAIN
            || self.uid != uid
            || !dir.is_dir()
            || dir.uid() != uid
            || dir.mode() & 0o077 != 0
            || (dir.dev(), dir.ino()) != (self.device, self.inode)
            || data.to_str() != Some(self.data_dir.as_str())
            || data.canonicalize().map_err(|_| INVALID)?.as_os_str() != data.as_os_str()
            || self.assistant.trim().is_empty()
            || self.assistant.len() > 256
            || self.assistant.chars().any(char::is_control)
            || [[0; 32], self.home, self.phone, self.phone_endpoint].contains(&self.ssh)
            || self.receipt == [0; 32]
            || self.anchor.revision == 0
            || self.anchor.digest == [0; 32]
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

struct Location {
    authority: PathBuf,
    state: PathBuf,
    uid: u32,
    #[cfg(test)]
    fixture: bool,
}

#[derive(PartialEq, Eq)]
struct PolicyFile(u64, u64, i64, i64);

impl Location {
    fn installed() -> Self {
        // SAFETY: no arguments, returns this process's effective user.
        let uid = unsafe { libc::geteuid() };
        Self {
            uid,
            authority: Path::new("/etc/apex-deck/one-alfred")
                .join(DOMAIN)
                .join(format!("{uid}.json")),
            state: Path::new("/var/lib/apex-deck/one-alfred")
                .join(DOMAIN)
                .join(uid.to_string()),
            #[cfg(test)]
            fixture: false,
        }
    }

    fn read(&self) -> Result<(Vec<u8>, PolicyFile), String> {
        let file = self.authority.symlink_metadata().map_err(|_| INVALID)?;
        if !file.is_file() || file.nlink() != 1 || file.len() > super::LIMIT as u64 {
            return Err(INVALID.into());
        }
        let dir = self.state.symlink_metadata().map_err(|_| INVALID)?;
        if !dir.is_dir() || dir.uid() != self.uid || dir.mode() & 0o7777 != 0o700 {
            return Err(INVALID.into());
        }
        let version = PolicyFile(file.dev(), file.ino(), file.ctime(), file.ctime_nsec());
        #[cfg(test)]
        if self.fixture {
            return Ok((
                std::fs::read(&self.authority).map_err(|_| INVALID)?,
                version,
            ));
        }
        apex_provenance::linux_install::protected_path(self.state.parent().ok_or(INVALID)?)?;
        Ok((
            apex_provenance::io::root_file_limit(&self.authority, super::LIMIT)?,
            version,
        ))
    }
}

struct Installation {
    location: Location,
    policy: PolicyFile,
    pins: Provision,
    scope: Key,
    endpoint: Endpoint,
}

impl Installation {
    async fn load(location: Location, daemon: &Daemon, lock: &DataLock) -> Result<Self, String> {
        if !daemon.uses_linux_device_policy() || !lock.covers(&daemon.data) {
            return Err(INVALID.into());
        }
        daemon.require_confinement().await?;
        let (bytes, policy) = location.read()?;
        let pins: Provision = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        pins.validate(location.uid, &daemon.data)?;
        if location.state.starts_with(&daemon.data) || daemon.data.starts_with(&location.state) {
            return Err(INVALID.into());
        }
        let endpoint = daemon
            .remote
            .with_alfred(|endpoint, _| endpoint.clone())
            .await
            .ok_or(INVALID)?;
        let receipt = recover(
            &daemon.devices,
            endpoint.secret_key(),
            pins.roots(),
            pins.ssh,
        )?;
        let current = Self {
            location,
            policy,
            pins,
            scope: Sha256::digest(bytes).into(),
            endpoint,
        };
        current.check(&current.endpoint, &receipt)?;
        Ok(current)
    }

    // Called by Joined::check at admission and on resumption of network I/O,
    // including the final release of a prompt or answer. No timer-only grant.
    fn check(&self, endpoint: &Endpoint, receipt: &Signed) -> Result<(), String> {
        let data = Path::new(&self.pins.data_dir);
        let (bytes, policy) = self.location.read()?;
        if endpoint.is_closed()
            || !std::ptr::eq(endpoint.secret_key(), self.endpoint.secret_key())
            || remote_settings::enabled(data) != Some(true)
            || self.pins.receipt != <Key>::from(Sha256::digest(receipt.payload.as_bytes()))
            || self.policy != policy
            || self.scope != <Key>::from(Sha256::digest(bytes))
        {
            return Err(INVALID.into());
        }
        self.pins.validate(self.location.uid, data)
    }

    async fn resume(
        &self,
        daemon: &Daemon,
        owner: &DataLock,
        active: watch::Receiver<()>,
        report: impl Fn(service::Event),
        provider: impl Fn() -> ReplyProvider,
    ) -> Result<(), String> {
        let pins = &self.pins;
        let (snapshot, journal) = Snapshot::open(self)?;
        let store = Mutex::new(Store::new(journal, |j| snapshot.save(self, j))?);
        let joined = Joined {
            daemon,
            owner,
            store: &store,
            uid: pins.uid,
            roots: pins.roots(),
            pinned_ssh: pins.ssh,
            assistant: &pins.assistant,
            grant: &|endpoint, receipt| {
                self.check(endpoint, receipt)?;
                snapshot.check()
            },
        };
        // A saved renewal (including one from a restored archive) can never
        // open data routes at startup. Wait for all signers on the live list.
        loop {
            let after = now_ms();
            if active.has_changed().is_err() {
                return Ok(());
            }
            joined.check(&self.endpoint)?;
            store.try_lock().map_err(|_| INVALID)?.with_replica(
                pins.uid,
                &pins.data_dir,
                pins.roots(),
                Site::Home,
                |r| r.begin_home_recovery(after),
            )?;
            if !joined.synchronize_until(active.clone(), after).await? {
                return Ok(());
            }
            let result = joined
                .serve(false, active.clone(), &report, provider())
                .await;
            if result.is_ok() || active.has_changed().is_err() {
                return result;
            }
            // Only a suspended, changed or expired list can return to phone
            // recovery. Never retry a failing provider, ledger or installation.
            let current = store.try_lock().map_err(|_| INVALID)?.with_replica(
                pins.uid,
                &pins.data_dir,
                pins.roots(),
                Site::Home,
                |r| r.current_until(now_ms()),
            )?;
            if current.is_some() {
                return result;
            }
        }
    }
}

/// Called once by serve, only for an endpoint started at boot. Do not
/// create an endpoint or reactivate sharing in response to a remote toggle.
pub(crate) async fn startup(
    daemon: &Daemon,
    owner: &DataLock,
    active: watch::Receiver<()>,
) -> Result<(), String> {
    if !cfg!(target_os = "linux") || remote_settings::enabled(&daemon.data) != Some(true) {
        return Ok(());
    }
    let location = Location::installed();
    if matches!(location.authority.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(());
    }
    let installation = Installation::load(location, daemon, owner).await?;
    installation
        .resume(
            daemon,
            owner,
            active,
            |event| {
                use service::Event;
                match event {
                    Event::Unconfirmed => {
                        tracing::warn!("One Alfred reply unconfirmed; automatic replay disabled")
                    }
                    Event::TransferFailed | Event::RoutingFailed | Event::DeliveryFailed => {
                        tracing::warn!("One Alfred delivery incomplete")
                    }
                    _ => (),
                }
            },
            || ReplyProvider::Direct,
        )
        .await
}

impl Installation {
    // Only the initial native handoff holds this exact committed journal.
    // Reserve its snapshot before initializing the queue. Only commit the
    // snapshot after the fresh queue is durable and trust still holds.
    fn finish_handoff(
        &self,
        daemon: &Daemon,
        lock: &DataLock,
        mut journal: Journal,
    ) -> Result<(), String> {
        let pins = &self.pins;
        if !lock.covers(&daemon.data) || !matches!(journal.change()?, apex_provenance::Change::None)
        {
            return Err(INVALID.into());
        }
        let _permit = daemon.host.maintenance.enter()?;
        let key = self.endpoint.secret_key();
        let mut roster =
            journal.alfred_replica(pins.uid, &pins.data_dir, pins.roots(), Site::Home)?;
        if roster.head() != pins.anchor
            || Handoff::joined_sources(&daemon.host, &pins.assistant, &mut roster)?.is_empty()
        {
            return Err(INVALID.into());
        }
        let trusted = || {
            if !lock.covers(&daemon.data) {
                return Err(INVALID.into());
            }
            self.check(
                &self.endpoint,
                &recover(&daemon.devices, key, pins.roots(), pins.ssh)?,
            )
        };
        trusted()?;
        Snapshot::create(self, journal, |journal| {
            let store = Mutex::new(Store::new(journal, |_| Err(INVALID.into()))?);
            status::Home::open(
                &daemon.host,
                &store,
                pins.uid,
                &pins.data_dir,
                pins.roots(),
                key,
                true,
            )?;
            trusted()
        })
    }
}

/// Local, one-time native handoff boundary. No wire command supplies pins,
/// selects the journal or invokes initial ledger creation. Startup only reads.
pub async fn finish_handoff(
    daemon: &Daemon,
    lock: &DataLock,
    journal: Journal,
) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        return Err(INVALID.into());
    }
    let installation = Installation::load(Location::installed(), daemon, lock).await?;
    daemon
        .remote
        .with_alfred(|endpoint, _| {
            if !std::ptr::eq(endpoint.secret_key(), installation.endpoint.secret_key()) {
                return Err(INVALID.into());
            }
            installation.finish_handoff(daemon, lock, journal)
        })
        .await
        .ok_or(INVALID)?
}

#[cfg(test)]
mod tests;
