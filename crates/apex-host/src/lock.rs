//! One owner per data folder. The desktop app and the daemon both keep
//! chats and settings there, and two writers would corrupt them, so each
//! takes this lock first. The kernel lets go of it when the process dies.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::Path;

/// Held while the process owns the data folder.
#[derive(Debug)]
pub struct DataLock {
    _file: File,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    /// Another process owns the folder; `owner` is what it wrote about itself.
    Held { owner: String },
    Failed(String),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Held { owner } => write!(f, "the data folder is in use by {owner}"),
            LockError::Failed(why) => write!(f, "could not lock the data folder: {why}"),
        }
    }
}

/// The lock file inside a data folder.
pub const LOCK_FILE: &str = "owner.lock";

#[cfg(not(windows))]
fn try_lock(file: &File) -> Result<(), std::fs::TryLockError> {
    file.try_lock()
}

#[cfg(windows)]
fn try_lock(file: &File) -> Result<(), std::fs::TryLockError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::ERROR_LOCK_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    };
    use windows_sys::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};

    // Windows byte-range locks are mandatory, including for readers. Reserve
    // one byte well beyond EOF so other owners can still read the description.
    // Every owner locks this same byte; closing the handle releases ownership.
    // LockFileEx permits ranges beyond EOF without extending the file.
    const OWNER_BYTE: u64 = 0x7fff_ffff_ffff_fffe;
    let mut overlapped = OVERLAPPED {
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: OWNER_BYTE as u32,
                OffsetHigh: (OWNER_BYTE >> 32) as u32,
            },
        },
        ..Default::default()
    };
    // SAFETY: the file handle remains owned by DataLock. It is synchronous,
    // and FAIL_IMMEDIATELY ensures the stack OVERLAPPED cannot outlive this call.
    if unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    } != 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
        Err(std::fs::TryLockError::WouldBlock)
    } else {
        Err(std::fs::TryLockError::Error(error))
    }
}

impl DataLock {
    /// A borrowed owner lock must still be the lock for this folder. Reject
    /// a replaced file or a handle from a different running host.
    #[cfg(unix)]
    pub fn covers(&self, data: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(open) = self._file.metadata() else { return false };
        let Ok(current) = std::fs::symlink_metadata(data.join(LOCK_FILE)) else { return false };
        current.is_file() && open.dev() == current.dev() && open.ino() == current.ino()
    }

    /// Take the lock on `data`, describing this process as `owner` (say
    /// "apex-daemon serve (pid 12)") for anyone who finds it taken.
    pub fn acquire(data: &Path, owner: &str) -> Result<DataLock, LockError> {
        let failed = |e: std::io::Error| LockError::Failed(e.to_string());
        #[cfg(windows)]
        crate::private_data::prepare(data).map_err(failed)?;
        #[cfg(not(windows))]
        std::fs::create_dir_all(data).map_err(failed)?;
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(data.join(LOCK_FILE)).map_err(failed)?;
        match try_lock(&file) {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                let mut owner = String::new();
                let _ = file.read_to_string(&mut owner);
                let owner = if owner.trim().is_empty() { "another program".to_string() } else { owner.trim().to_string() };
                return Err(LockError::Held { owner });
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(failed(e)),
        }
        file.set_len(0).map_err(failed)?;
        file.rewind().map_err(failed)?;
        file.write_all(owner.as_bytes()).map_err(failed)?;
        Ok(DataLock { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-host-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Take a lock this process just let go of. On Linux a test running
    /// alongside may be between fork and exec of a child, which briefly holds
    /// a copy of the lock's descriptor; that copy closes at exec.
    fn reacquire(data: &Path, owner: &str) -> DataLock {
        let start = std::time::Instant::now();
        loop {
            match DataLock::acquire(data, owner) {
                Ok(lock) => return lock,
                Err(LockError::Held { .. }) if start.elapsed() < std::time::Duration::from_secs(5) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(e) => panic!("{e}"),
            }
        }
    }

    #[test]
    fn a_second_owner_is_told_who_has_the_folder() {
        let data = folder("second");
        let first = DataLock::acquire(&data, "Apex Deck desktop app (pid 1)").unwrap();
        assert_eq!(DataLock::acquire(&data, "apex-daemon serve (pid 2)").unwrap_err(), LockError::Held { owner: "Apex Deck desktop app (pid 1)".into() });
        drop(first);
        let second = reacquire(&data, "apex-daemon serve (pid 2)");
        assert_eq!(DataLock::acquire(&data, "x").unwrap_err(), LockError::Held { owner: "apex-daemon serve (pid 2)".into() });
        drop(second);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_shorter_owner_replaces_a_longer_one_completely() {
        let data = folder("shorter");
        drop(DataLock::acquire(&data, "a very long description of the first owner").unwrap());
        let _lock = reacquire(&data, "short");
        assert_eq!(std::fs::read_to_string(data.join(LOCK_FILE)).unwrap(), "short");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_folder_is_made_if_missing() {
        let data = folder("missing").join("nested");
        assert!(DataLock::acquire(&data, "me").is_ok());
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }
}
