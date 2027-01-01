//! The phones this daemon lets in from outside, what each may do, and the
//! ones revoked for good. A phone is known only by its iroh endpoint ID.
//!
//! Mac production grants live in the root broker. Its legacy `devices.json`
//! cannot establish authority. Linux retains its owner-only local registry,
//! since the signed Mac broker is unavailable there. Every change is durable
//! before it takes effect, so a revoke survives a crash or restart. A revoked
//! ID stays as a tombstone: adding it again needs `restore`, a local action.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::files;

pub const FILE: &str = "devices.json";

/// How many revokes a session may fall behind on before its receiver lags
/// (and it re-reads the registry instead).
pub const REVOKE_CAPACITY: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub endpoint_id: String,
    pub label: String,
    /// ms since the epoch.
    pub added_at: u64,
    pub last_seen: Option<u64>,
    /// Confined epoch when this device was paired (Linux trusted host). None = pre-epoch, cannot act on trusted host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confined_epoch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revoked {
    pub endpoint_id: String,
    pub revoked_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub version: u32,
    pub devices: Vec<Device>,
    pub revoked: Vec<Revoked>,
    /// How many times each ID's entry has changed: add, restore, revoke,
    /// tier and thread changes (not `seen`). Never removed, so an ID's
    /// revision only grows; a pairing approval compares it to catch a change
    /// that leaves the tombstone looking the same.
    #[serde(default)]
    pub revisions: BTreeMap<String, u64>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry { version: 1, devices: Vec::new(), revoked: Vec::new(), revisions: BTreeMap::new() }
    }
}

impl Registry {
    fn is_revoked(&self, id: &str) -> bool {
        self.revoked.iter().any(|r| r.endpoint_id == id)
    }

    fn revision(&self, id: &str) -> u64 {
        self.revisions.get(id).copied().unwrap_or(0)
    }

    fn bump(&mut self, id: &str) {
        *self.revisions.entry(id.to_string()).or_insert(0) += 1;
    }
}

/// Why `Devices::approve_pairing` added nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApproveError {
    /// The ID's entry changed since the claim's snapshot.
    Changed,
    Registry(String),
}

impl From<String> for ApproveError {
    fn from(why: String) -> Self {
        ApproveError::Registry(why)
    }
}

/// The registry, shared by every session.
pub struct Devices {
    path: PathBuf,
    /// `Err` when `devices.json` couldn't be read: every device is refused
    /// and nothing is written, rather than forget a revoke.
    state: Mutex<Result<Registry, String>>,
    revoked: broadcast::Sender<String>,
    // One private SSH prompt per running registry. Never hold the registry
    // state lock while waiting for the person to make a decision.
    #[cfg(all(unix, feature = "remote"))]
    pub(crate) home_sign_in: tokio::sync::Mutex<()>,
    /// Tests: make the folder sync after the rename fail.
    #[cfg(test)]
    pub fail_sync: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
thread_local! {
    static FROZEN_MS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Tests: make `now_ms` on this thread return `at` (or the real clock again
/// with `None`).
#[cfg(test)]
pub fn freeze_clock(at: Option<u64>) {
    FROZEN_MS.with(|f| f.set(at));
}

pub fn now_ms() -> u64 {
    #[cfg(test)]
    if let Some(at) = FROZEN_MS.with(|f| f.get()) {
        return at;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// An endpoint ID is 64 lowercase hex characters.
pub fn check_id(id: &str) -> Result<(), String> {
    if id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(())
    } else {
        Err(format!("{id} is not an endpoint ID (64 lowercase hex characters)"))
    }
}

/// Linux retains its local registry. Mac never selects local authority based
/// on broker availability: only unit tests and registered fixtures may do so.
fn local_registry(path: &Path) -> bool {
    if cfg!(target_os = "linux") { return true; }
    #[cfg(test)] { let _ = path; return true; }
    #[cfg(all(not(test), feature = "test-support"))]
    if apex_host::test_support::isolated(path) { return true; }
    #[cfg(all(not(test), debug_assertions, feature = "dev-hmr"))]
    if apex_host::dev_hmr::is_dev_hmr_path(path) { return true; }
    #[cfg(not(test))] { let _ = path; false }
}

fn read(path: &Path) -> Result<Registry, String> {
    let bytes = if local_registry(path) { std::fs::read(path) }
        else { apex_host::read_device_registry(path.parent().unwrap()) };
    let state = match bytes {
        Ok(bytes) => serde_json::from_slice::<Registry>(&bytes).map_err(|e| format!("{} could not be read ({e}); remote devices are refused until it's fixed", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registry::default()),
        Err(e) => Err(format!("{} could not be read ({e}); remote devices are refused until it's fixed", path.display())),
    };
    if let Err(why) = &state {
        tracing::warn!("{why}");
    }
    state
}

impl Devices {
    /// Open the platform registry. Mac refuses devices without protected
    /// authority; Linux, unit tests and registered fixtures use local files.
    pub fn open(data: &Path) -> Devices {
        let path = data.join(FILE);
        let state = read(&path);
        Devices {
            path,
            state: Mutex::new(state),
            revoked: broadcast::channel(REVOKE_CAPACITY).0,
            #[cfg(all(unix, feature = "remote"))]
            home_sign_in: Default::default(),
            #[cfg(test)]
            fail_sync: Default::default(),
        }
    }

    pub fn requires_ui_receipt(&self) -> bool { !local_registry(&self.path) }

    /// The device with this ID, if it's listed and not revoked.
    pub fn get(&self, id: &str) -> Option<Device> {
        let state = self.state.lock().unwrap();
        let registry = state.as_ref().ok()?;
        if registry.is_revoked(id) {
            return None;
        }
        registry.devices.iter().find(|d| d.endpoint_id == id).cloned()
    }

    /// Serialize a transfer save with revocation. The callback must not
    /// re-enter the registry. Linux also requires its live confinement epoch.
    #[cfg(feature = "remote")]
    pub(crate) fn commit_move(&self, id: &str, revision: u64, save: &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> {
        self.with_current_pairing(id, |data, device, current| {
            if current != revision {
                return Err("Pairing changed during the move.".into());
            }
            if cfg!(target_os = "linux") {
                crate::trust_host::check_device_epoch(data, device)?;
            }
            save()
        })
    }

    /// Keep a VPS enrollment check and its durable decision within the same
    /// device revision. The callback must not re-enter this registry.
    #[cfg(feature = "remote")]
    pub(crate) fn with_trusted_pairing<T>(
        &self,
        id: &str,
        use_current: impl FnOnce(&Path, &str, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_current_pairing(id, |data, device, revision| {
            crate::trust_host::check_device_epoch(data, device)?;
            let epoch = device.confined_epoch.as_deref().ok_or("Missing pairing epoch")?;
            use_current(data, epoch, revision)
        })
    }

    #[cfg(feature = "remote")]
    fn with_current_pairing<T>(
        &self,
        id: &str,
        use_current: impl FnOnce(&Path, &Device, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let state = self.state.lock().map_err(|_| "Device list unavailable")?;
        let registry = state.as_ref().map_err(Clone::clone)?;
        let device = registry.devices.iter().find(|d| d.endpoint_id == id)
            .filter(|_| !registry.is_revoked(id)).ok_or("Expected a current paired device")?;
        // The daemon owns the data lock and is the sole registry writer.
        // Refuse a stale handle after a restore or a second registry's revoke.
        let saved = read(&self.path)?;
        if saved.is_revoked(id) || saved.revision(id) != registry.revision(id)
            || saved.devices.iter().find(|d| d.endpoint_id == id) != Some(device)
        {
            return Err("The saved device pairing changed".into());
        }
        let data = self.path.parent().ok_or("Missing host directory")?;
        use_current(data, device, registry.revision(id))
    }

    /// Everything, for `devices_list`.
    pub fn list(&self) -> Result<Registry, String> {
        self.state.lock().unwrap().clone()
    }

    /// How many times this ID's entry has changed; 0 if never.
    pub fn revision(&self, id: &str) -> u64 {
        self.snapshot(id).0
    }

    /// This ID's revision and, if it's revoked, when; read together.
    pub fn snapshot(&self, id: &str) -> (u64, Option<u64>) {
        let state = self.state.lock().unwrap();
        match state.as_ref() {
            Ok(registry) => (registry.revision(id), registry.revoked.iter().find(|r| r.endpoint_id == id).map(|r| r.revoked_at)),
            Err(_) => (0, None),
        }
    }

    /// Hear about every revoke from now on. A fast path only: the registry is
    /// the authority.
    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.revoked.subscribe()
    }

    /// Change the registry: `change` edits a copy, the copy is written, and
    /// only then does it replace what sessions see.
    fn change<T, E: From<String>>(&self, change: impl FnOnce(&mut Registry) -> Result<T, E>) -> Result<T, E> {
        self.change_then(false, change)
    }

    /// `change`; with `landed_is_ok`, a write that reported an error but
    /// left exactly the new registry on disk (only the folder sync failed)
    /// counts as done, decided under the same hold of the lock.
    fn change_then<T, E: From<String>>(&self, landed_is_ok: bool, change: impl FnOnce(&mut Registry) -> Result<T, E>) -> Result<T, E> {
        let mut state = self.state.lock().unwrap();
        let current = state.as_ref().map_err(|why| E::from(why.clone()))?;
        let mut next = current.clone();
        let result = change(&mut next)?;
        let text = serde_json::to_string_pretty(&next).map_err(|e| E::from(e.to_string()))?;
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| E::from(format!("could not create {}: {e}", folder.display())))?;
        }
        if let Err(why) = self.write(&format!("{text}\n")) {
            // The file may already hold `next` (only the folder sync failed),
            // so what's on disk decides; a later write then can't drop a
            // revoke that got there.
            *state = read(&self.path);
            if landed_is_ok && state.as_ref() == Ok(&next) {
                return Ok(result);
            }
            return Err(E::from(why));
        }
        *state = Ok(next);
        Ok(result)
    }

    #[cfg(not(test))]
    fn write(&self, contents: &str) -> Result<(), String> {
        if local_registry(&self.path) { files::write_private(&self.path, contents) }
        else { apex_host::write_device_registry(self.path.parent().unwrap(), contents.as_bytes()).map_err(|e| e.to_string()) }
    }

    #[cfg(test)]
    fn write(&self, contents: &str) -> Result<(), String> {
        if self.fail_sync.load(std::sync::atomic::Ordering::SeqCst) {
            files::write_private_then(&self.path, contents, |_| Err(std::io::Error::other("sync failed")))
        } else {
            if local_registry(&self.path) { files::write_private(&self.path, contents) }
        else { apex_host::write_device_registry(self.path.parent().unwrap(), contents.as_bytes()).map_err(|e| e.to_string()) }
        }
    }

    fn current_confined_epoch(&self) -> Option<String> {
        let data = self.path.parent()?;
        let trust_path = data.join(crate::trust_host::FILE);
        let bytes = std::fs::read(trust_path).ok()?;
        let rec: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        if rec.get("trusted").and_then(|v| v.as_bool()).unwrap_or(false) {
            rec.get("epoch").and_then(|v| v.as_str()).map(|s| s.to_string())
        } else {
            None
        }
    }

    /// Add a device. A revoked ID is refused unless `restore`, which lifts
    /// its tombstone.
    pub fn add(&self, id: &str, label: &str, restore: bool) -> Result<Device, String> {
        check_id(id)?;
        let confined_epoch = self.current_confined_epoch();
        self.change(|registry| {
            if registry.is_revoked(id) {
                if !restore {
                    return Err(format!("{id} was revoked; add it again with restore to let it back in"));
                }
                registry.revoked.retain(|r| r.endpoint_id != id);
            }
            if registry.devices.iter().any(|d| d.endpoint_id == id) {
                return Err(format!("{id} is already paired"));
            }
            let device = Device { endpoint_id: id.to_string(), label: label.to_string(), added_at: now_ms(), last_seen: None, confined_epoch: confined_epoch.clone() };
            registry.devices.push(device.clone());
            registry.bump(id);
            Ok(device)
        })
    }

    /// Add a phone the user approved on the pairing screen, but only if its
    /// entry is still at `expect_revision`, the revision its claim saw. The
    /// compare and the write happen under one hold of the registry lock, so
    /// a revoke or restore can't land between them. A matching revision
    /// means the tombstone (if any) is the one the user was warned about, so
    /// it's lifted. `Ok` exactly when the device is in `devices.json`: a
    /// write whose folder sync failed but whose file landed is `Ok` too.
    pub fn approve_pairing(&self, id: &str, label: &str, expect_revision: u64) -> Result<Device, ApproveError> {
        check_id(id)?;
        let confined_epoch = self.current_confined_epoch();
        self.change_then(true, |registry| {
            if registry.revision(id) != expect_revision {
                return Err(ApproveError::Changed);
            }
            registry.revoked.retain(|r| r.endpoint_id != id);
            if registry.devices.iter().any(|d| d.endpoint_id == id) {
                return Err(ApproveError::Registry(format!("{id} is already paired")));
            }
            let device = Device { endpoint_id: id.to_string(), label: label.to_string(), added_at: now_ms(), last_seen: None, confined_epoch: confined_epoch.clone() };
            registry.devices.push(device.clone());
            registry.bump(id);
            Ok(device)
        })
    }

    /// Note that a device just connected. Not a change to its entry, so the
    /// revision stays.
    pub fn seen(&self, id: &str) -> Result<Device, String> {
        self.edit(id, false, |device| device.last_seen = Some(now_ms()))
    }

    fn edit(&self, id: &str, bump: bool, edit: impl FnOnce(&mut Device)) -> Result<Device, String> {
        self.change(|registry| {
            if registry.is_revoked(id) {
                return Err(format!("{id} was revoked"));
            }
            let device = registry.devices.iter_mut().find(|d| d.endpoint_id == id).ok_or_else(|| format!("no paired device {id}"))?;
            edit(device);
            let device = device.clone();
            if bump {
                registry.bump(id);
            }
            Ok(device)
        })
    }

    /// Revoke for good: written to disk first, then every session holding
    /// this ID is told to close.
    pub fn revoke(&self, id: &str) -> Result<(), String> {
        check_id(id)?;
        let result = self.change(|registry| {
            registry.devices.retain(|d| d.endpoint_id != id);
            if !registry.is_revoked(id) {
                registry.revoked.push(Revoked { endpoint_id: id.to_string(), revoked_at: now_ms() });
            }
            // Always, even for an ID already revoked: any pairing approval
            // in flight for it must start again.
            registry.bump(id);
            Ok(())
        });
        // Even when the write reported an error, the revoke may be in force
        // now; then tell sessions. No sessions listening is not an error.
        if self.get(id).is_none() {
            let _ = self.revoked.send(id.to_string());
        }
        result
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn id(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    pub struct Folder(pub PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn folder() -> Folder {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("apex-daemon-devices-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    /// A folder sync that fails after the rename leaves the new file in
    /// place; memory follows the file, so a later write keeps the revoke.
    #[test]
    fn a_revoke_whose_folder_sync_failed_still_holds() {
        let data = folder();
        let devices = Devices::open(&data.0);
        devices.add(&id(1), "Phone", false).unwrap();
        devices.add(&id(2), "Tablet", false).unwrap();
        let mut revokes = devices.subscribe();
        devices.fail_sync.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(devices.revoke(&id(1)).is_err());
        devices.fail_sync.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(devices.get(&id(1)), None, "the revoke on disk is in force");
        assert_eq!(revokes.try_recv().unwrap(), id(1), "sessions were told");
        devices.seen(&id(2)).unwrap();
        assert_eq!(Devices::open(&data.0).get(&id(1)), None, "a later write didn't erase it");
    }

    #[test]
    fn a_missing_file_is_an_empty_registry() {
        let data = folder();
        let devices = Devices::open(&data.0);
        assert_eq!(devices.list(), Ok(Registry::default()));
        assert_eq!(devices.get(&id(1)), None);
    }

    #[test]
    fn old_registry_with_tier_and_threads_loads() {
        let data = folder();
        let old = serde_json::json!({
            "version": 1,
            "devices": [{ "endpointId": id(1), "label": "Phone", "tier": "read_only", "threads": ["r1"], "addedAt": 1, "lastSeen": null }],
            "revoked": []
        });
        std::fs::write(data.0.join(FILE), old.to_string()).unwrap();
        let devices = Devices::open(&data.0);
        assert_eq!(devices.get(&id(1)).unwrap().label, "Phone");
        devices.seen(&id(1)).unwrap();
        let saved = std::fs::read_to_string(data.0.join(FILE)).unwrap();
        assert!(!saved.contains("tier") && !saved.contains("threads"), "{saved}");
    }

    #[test]
    fn devices_and_revokes_survive_a_restart() {
        let data = folder();
        let devices = Devices::open(&data.0);
        devices.add(&id(1), "Phone", false).unwrap();
        devices.add(&id(2), "Tablet", false).unwrap();
        devices.revoke(&id(2)).unwrap();

        let again = Devices::open(&data.0);
        let phone = again.get(&id(1)).unwrap();
        assert_eq!(phone.label.as_str(), "Phone");
        assert_eq!(again.get(&id(2)), None);
        assert_eq!(again.list().unwrap().revoked.iter().map(|r| r.endpoint_id.clone()).collect::<Vec<_>>(), vec![id(2)]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(data.0.join(FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn the_file_keeps_the_documented_shape() {
        let data = folder();
        let devices = Devices::open(&data.0);
        devices.add(&id(1), "Phone", false).unwrap();
        devices.add(&id(2), "Tab", false).unwrap();
        devices.revoke(&id(2)).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(data.0.join(FILE)).unwrap()).unwrap();
        assert_eq!(saved["version"], 1);
        assert_eq!(saved["devices"][0]["endpointId"], id(1));
        assert!(saved["devices"][0].get("tier").is_none());
        assert!(saved["devices"][0].get("threads").is_none());
        assert_eq!(saved["devices"][0]["lastSeen"], serde_json::Value::Null);
        assert_eq!(saved["revoked"][0]["endpointId"], id(2));
        assert!(saved["revoked"][0]["revokedAt"].as_u64().unwrap() > 0);
    }

    #[test]
    fn a_revoked_id_comes_back_only_with_restore() {
        let data = folder();
        let devices = Devices::open(&data.0);
        devices.add(&id(1), "Phone", false).unwrap();
        devices.revoke(&id(1)).unwrap();
        assert!(devices.add(&id(1), "Phone", false).unwrap_err().contains("revoked"));
        assert_eq!(devices.get(&id(1)), None);
        devices.add(&id(1), "Phone", true).unwrap();
        assert_eq!(devices.get(&id(1)).unwrap().label, "Phone");
        assert!(devices.list().unwrap().revoked.is_empty());
    }

    #[test]
    fn a_revoke_is_on_disk_before_sessions_hear_it() {
        let data = folder();
        let devices = std::sync::Arc::new(Devices::open(&data.0));
        devices.add(&id(1), "Phone", false).unwrap();
        let mut heard = devices.subscribe();
        devices.revoke(&id(1)).unwrap();
        assert_eq!(heard.try_recv().unwrap(), id(1));
        let saved = Devices::open(&data.0).list().unwrap();
        assert!(saved.devices.is_empty());
        assert_eq!(saved.revoked[0].endpoint_id, id(1));
    }

    #[test]
    fn mistakes_are_refused() {
        let data = folder();
        let devices = Devices::open(&data.0);
        assert!(devices.add("ABC", "x", false).unwrap_err().contains("endpoint ID"));
        assert!(devices.add(&id(0xab).to_uppercase(), "x", false).is_err());
        devices.add(&id(1), "x", false).unwrap();
        assert!(devices.add(&id(1), "x", false).unwrap_err().contains("already"));
        assert!(devices.seen(&id(9)).unwrap_err().contains("no paired device"));
    }

    #[test]
    fn revisions_persist() {
        let data = folder();
        let devices = Devices::open(&data.0);
        assert_eq!(devices.revision(&id(1)), 0, "never seen");
        devices.add(&id(1), "Phone", false).unwrap();
        assert_eq!(devices.revision(&id(1)), 1);
        devices.seen(&id(1)).unwrap();
        assert_eq!(devices.revision(&id(1)), 1, "seen does not bump");
        devices.revoke(&id(1)).unwrap();
        devices.add(&id(1), "Phone", true).unwrap();
        assert_eq!(devices.revision(&id(1)), 3, "revoke and restore bump");
        assert!(devices.add(&id(1), "Phone", false).is_err());
        assert_eq!(devices.revision(&id(1)), 3, "a refused change bumps nothing");
        assert_eq!(Devices::open(&data.0).revision(&id(1)), 3);
        devices.revoke(&id(1)).unwrap();
        let (revision, revoked_at) = Devices::open(&data.0).snapshot(&id(1));
        assert_eq!(revision, 4);
        assert_eq!(revoked_at, Some(devices.list().unwrap().revoked[0].revoked_at));
        assert_eq!(devices.snapshot(&id(2)), (0, None));

        let old = folder();
        let milestone_2 = serde_json::json!({ "version": 1, "devices": [{ "endpointId": id(1), "label": "x", "tier": "full", "threads": "all", "addedAt": 1, "lastSeen": null }], "revoked": [{ "endpointId": id(2), "revokedAt": 5 }] });
        std::fs::write(old.0.join(FILE), milestone_2.to_string()).unwrap();
        let loaded = Devices::open(&old.0);
        assert!(loaded.get(&id(1)).is_some());
        assert_eq!(loaded.revision(&id(1)), 0);
        assert_eq!(loaded.snapshot(&id(2)), (0, Some(5)));
    }

    #[test]
    fn approve_pairing_compares_the_revision_and_adds() {
        let data = folder();
        let devices = Devices::open(&data.0);
        assert_eq!(devices.approve_pairing(&id(1), "Phone", 1), Err(ApproveError::Changed));
        assert_eq!(devices.get(&id(1)), None);
        let device = devices.approve_pairing(&id(1), "Phone", 0).unwrap();
        assert_eq!(devices.get(&id(1)), Some(device));
        assert_eq!(devices.revision(&id(1)), 1);
        assert!(matches!(devices.approve_pairing(&id(1), "Phone", 1), Err(ApproveError::Registry(_))), "already paired");
        devices.revoke(&id(1)).unwrap();
        devices.approve_pairing(&id(1), "Phone", 2).unwrap();
        assert!(devices.get(&id(1)).is_some(), "an approval with a matching revision lifts the tombstone");
        assert!(devices.list().unwrap().revoked.is_empty());
        assert!(matches!(devices.approve_pairing("ABC", "x", 0), Err(ApproveError::Registry(_))));
    }

    #[test]
    fn an_unreadable_file_refuses_every_device_and_is_never_overwritten() {
        let data = folder();
        std::fs::write(data.0.join(FILE), "{ not json").unwrap();
        let devices = Devices::open(&data.0);
        assert_eq!(devices.get(&id(1)), None);
        assert!(devices.add(&id(1), "x", false).is_err());
        assert_eq!(std::fs::read_to_string(data.0.join(FILE)).unwrap(), "{ not json");
    }
}
