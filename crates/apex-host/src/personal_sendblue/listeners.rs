//! Advisory only. Each running copy holds an exclusive lock on its own empty
//! file. A shared probe can coexist with other probes of a leftover file, but
//! never with a live listener. No profile or message store is shared.

use super::e164;
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Weak};

const DUPLICATE: &str = "Another copy of Apex Deck on this computer is set to answer this line. Turn off texting in one copy to avoid duplicate replies.";
const UNAVAILABLE: &str = "Couldn't check whether another copy of Apex Deck is using this line. Keep texting on in only one copy.";

#[derive(Default)]
pub(super) struct Listeners {
    held: Mutex<HashMap<String, Option<Marker>>>,
}

// The personal worker is the only registrar. Its successor cannot start
// until the previous task has finished dropping its future.
struct WorkerListeners(Weak<crate::Host>);

impl Drop for WorkerListeners {
    fn drop(&mut self) {
        if let Some(host) = self.0.upgrade() {
            let held = &host.sendblue.listeners.held;
            held.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }
}

struct Marker {
    path: PathBuf,
    lock: File,
}

impl Drop for Marker {
    fn drop(&mut self) {
        // Best effort. A crash or failed unlink leaves an unlocked, inert file.
        if self.visible() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn prefix(line: &str) -> String {
    format!("{:x}-", Sha256::digest(line.as_bytes()))
}

fn check_directory(root: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() {
        return Err(io::Error::other("Invalid listener directory"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::mode(&meta) & 0o077 != 0 {
        return Err(io::Error::other("Listener directory is not private"));
    }
    Ok(())
}

impl Marker {
    // An open lock survives unlink. Re-register if a cleanup removed its path.
    fn visible(&self) -> bool {
        let Ok(current) = fs::symlink_metadata(&self.path) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let Ok(open) = self.lock.metadata() else {
                return false;
            };
            if open.dev() != current.dev() || open.ino() != current.ino() {
                return false;
            }
        }
        current.is_file()
    }

    fn acquire(root: &Path, line: &str) -> io::Result<Self> {
        let (mut marker, published) = Self::stage(root, line)?;
        // Publish only after locking. Otherwise a concurrent status probe can
        // take a shared lock between create_new and try_lock, blocking startup.
        fs::rename(&marker.path, &published)?;
        marker.path = published;
        Ok(marker)
    }

    fn stage(root: &Path, line: &str) -> io::Result<(Self, PathBuf)> {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        dir.create(root)?;
        check_directory(root)?;
        let mut id = [0; 16];
        SystemRandom::new()
            .fill(&mut id)
            .map_err(|_| io::Error::other("No listener ID"))?;
        let id = format!("{:032x}", u128::from_le_bytes(id));
        let path = root.join(&id);
        let file = File::create_new(&path)?;
        let marker = Self { path, lock: file };
        marker.lock.try_lock()?;
        Ok((marker, root.join(format!("{}{id}", prefix(line)))))
    }
}

impl Listeners {
    pub(super) fn covers(&self, lines: &[(String, String, String)]) -> bool {
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        held.len() == lines.len()
            && lines
                .iter()
                .all(|(line, _, _)| matches!(held.get(line), Some(Some(_))))
    }

    // Only the worker registers. Reading a status must never claim a line.
    pub(super) fn sync<'a>(&self, root: Option<&Path>, lines: impl Iterator<Item = &'a str>) {
        let wanted: HashSet<_> = lines.filter_map(e164).collect();
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|line, _| wanted.contains(line));
        let Some(root) = root else { return };
        for line in wanted {
            let slot = held.entry(line.clone()).or_default();
            if slot.as_ref().is_none_or(|marker| !marker.visible()) {
                // Retry on the next worker tick. Status reports an unavailable check.
                *slot = Marker::acquire(root, &line).ok();
            }
        }
    }

    pub(super) fn warning(&self, root: Option<&Path>, line: &str) -> Option<String> {
        let line = e164(line)?;
        let Some(root) = root else {
            return Some(UNAVAILABLE.into());
        };
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let own = match held.get(&line) {
            Some(Some(marker)) => Some(marker),
            Some(None) => return Some(UNAVAILABLE.into()),
            None => None, // The settings response can precede the first worker tick.
        };
        match another(root, &line, own) {
            Ok(true) => Some(DUPLICATE.into()),
            Ok(false) => None,
            Err(_) => Some(UNAVAILABLE.into()),
        }
    }
}

fn another(root: &Path, line: &str, own: Option<&Marker>) -> io::Result<bool> {
    let prefix = prefix(line);
    match check_directory(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && own.is_none() => return Ok(false),
        result => result?,
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.as_encoded_bytes().starts_with(prefix.as_bytes())
            || own.is_some_and(|marker| marker.path == entry.path())
        {
            continue;
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::custom_flags(
            &mut options,
            libc::O_NOFOLLOW | libc::O_NONBLOCK,
        );
        let file = match options.open(entry.path()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if !file.metadata()?.is_file() {
            continue;
        }
        match file.try_lock_shared() {
            Err(TryLockError::WouldBlock) => return Ok(true),
            Err(TryLockError::Error(e)) => return Err(e),
            Ok(()) => {}
        }
    }
    Ok(false)
}

impl crate::Host {
    pub(crate) fn sendblue_listener_guard(owner: Weak<Self>) -> impl Drop {
        WorkerListeners(owner)
    }

    pub(super) fn sendblue_listener_dir(&self) -> Option<PathBuf> {
        #[cfg(test)]
        return Some(self.data_dir().join("test-listeners"));
        #[cfg(not(test))]
        std::env::home_dir().map(|home| home.join(".deck").join("sendblue-listeners"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LINE: &str = "+15551234567";

    #[test]
    fn a_probe_only_sees_markers_published_after_locking() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("listeners");
        let (pending, _) = Marker::stage(&dir, LINE).unwrap();
        assert!(!another(&dir, LINE, None).unwrap());
        let active = Marker::acquire(&dir, LINE).unwrap();
        assert!(another(&dir, LINE, None).unwrap());
        drop(active);
        assert!(!another(&dir, LINE, None).unwrap());
        drop(pending);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    }

    #[test]
    fn live_copies_see_each_other_but_never_themselves_or_other_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("listeners");
        let root = Some(dir.as_path());
        let first = Listeners::default();
        let second = Listeners::default();
        first.sync(root, [LINE].into_iter());
        first.sync(root, [LINE].into_iter());
        assert_eq!(first.warning(root, LINE), None);
        second.sync(root, ["+15555550000"].into_iter());
        assert_eq!(first.warning(root, LINE), None);
        second.sync(root, ["+1 (555) 123-4567"].into_iter());
        assert_eq!(first.warning(root, LINE).as_deref(), Some(DUPLICATE));
        assert_eq!(second.warning(root, LINE).as_deref(), Some(DUPLICATE));
        for file in fs::read_dir(&dir).unwrap() {
            let file = file.unwrap();
            assert!(!file.file_name().to_string_lossy().contains(&LINE[1..]));
            assert_eq!(file.metadata().unwrap().len(), 0);
        }
        first.sync(root, std::iter::empty());
        assert_eq!(second.warning(root, LINE), None);
    }

    #[test]
    fn a_second_process_sees_the_first_and_leaves_no_warning_after_exit() {
        const CHILD: &str = "APEX_TEST_LISTENER_CHILD";
        let listeners = Listeners::default();
        if std::env::var_os(CHILD).is_some() {
            let root = Some(Path::new("listeners"));
            listeners.sync(root, [LINE].into_iter());
            assert_eq!(listeners.warning(root, LINE).as_deref(), Some(DUPLICATE));
            // Simulate exit without any cleanup. The OS must release the lock.
            std::mem::forget(listeners);
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("listeners");
        let root = Some(dir.as_path());
        listeners.sync(root, [LINE].into_iter());
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .current_dir(tmp.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(listeners.warning(root, LINE), None);
    }

    #[test]
    fn a_scheduled_pass_replaces_a_missing_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("listeners");
        let root = Some(dir.as_path());
        let first = Listeners::default();
        let second = Listeners::default();
        first.sync(root, [LINE].into_iter());
        let marker = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        fs::remove_file(marker).unwrap();
        first.sync(root, [LINE].into_iter());
        assert_eq!(second.warning(root, LINE).as_deref(), Some(DUPLICATE));
        assert_eq!(first.warning(root, LINE), None);
    }

    #[test]
    fn a_failed_registration_is_reported_and_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("listeners");
        let root = Some(dir.as_path());
        fs::write(&dir, []).unwrap();
        let first = Listeners::default();
        first.sync(root, [LINE].into_iter());
        assert_eq!(first.warning(root, LINE).as_deref(), Some(UNAVAILABLE));
        fs::remove_file(&dir).unwrap();
        first.sync(root, [LINE].into_iter());
        assert_eq!(first.warning(root, LINE), None);
        assert_eq!(
            Listeners::default().warning(root, LINE).as_deref(),
            Some(DUPLICATE)
        );
    }
}
