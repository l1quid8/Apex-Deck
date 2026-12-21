//! Running out of disk stops everything, Deck's own cleanup included. When a
//! task folder's disk runs low, the build output of folders nobody is working
//! in goes first: Cargo makes it again, and it needs no answer from GitHub.
use std::path::Path;
use std::time::{Duration, SystemTime};

const LOW_PERCENT: u64 = 15;
/// 15% of a large disk is still plenty of room, so it isn't low above this.
const LOW_BYTES: u64 = 50 * 1024 * 1024 * 1024;
/// A folder built in this recently may be in use from a terminal, where Deck
/// sees no turn running.
const SETTLED: Duration = Duration::from_secs(60 * 60);

fn low(free: u64, total: u64) -> bool {
    free < LOW_BYTES && u128::from(free) * 100 < u128::from(total) * u128::from(LOW_PERCENT)
}

/// Whether the disk holding `path` is low. False where that can't be asked.
pub(crate) fn is_low(path: &Path) -> bool {
    space(path).is_some_and(|(free, total)| low(free, total))
}

/// Bytes free to this user and in total on the disk holding `path`.
#[cfg(unix)]
// The field widths differ between Linux and macOS.
#[allow(clippy::unnecessary_cast)]
fn space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let block = stat.f_frsize as u64;
    Some(((stat.f_bavail as u64).saturating_mul(block), (stat.f_blocks as u64).saturating_mul(block)))
}

#[cfg(not(unix))]
fn space(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// Whether nothing was built in `folder/target` for a while. Cargo writes
/// into folders at most three levels down as it goes.
pub(crate) fn settled(folder: &Path, now: SystemTime) -> bool {
    fn quiet(dir: &Path, now: SystemTime, depth: u8) -> bool {
        // Links aren't followed, and anything unreadable counts as in use.
        let Ok(meta) = std::fs::symlink_metadata(dir) else { return false };
        if !meta.is_dir() || !meta.modified().is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age >= SETTLED)) {
            return false;
        }
        if depth == 0 {
            return true;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return false };
        entries.flatten().filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir())).all(|e| quiet(&e.path(), now, depth - 1))
    }
    quiet(&folder.join("target"), now, 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_process::TestDataDir;
    const GB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn low_means_under_fifteen_percent_and_under_fifty_gigabytes() {
        assert!(low(31 * GB, 210 * GB));
        assert!(low(0, 210 * GB));
        assert!(!low(32 * GB, 210 * GB), "just over 15%");
        assert!(!low(60 * GB, 1000 * GB), "a large disk with room left");
        assert!(low(49 * GB, 1000 * GB));
        assert!(!low(0, 0), "a disk that reports no size");
    }

    #[cfg(unix)]
    #[test]
    fn the_disk_reports_its_space() {
        let (free, total) = space(TestDataDir::new().path()).unwrap();
        assert!(total > 0 && free <= total);
        assert_eq!(space(Path::new("/no/such/folder")), None);
    }

    // Windows can't open a folder to set its time, and never reads as low.
    #[cfg(unix)]
    #[test]
    fn a_recent_build_anywhere_cargo_writes_is_not_settled() {
        let dir = TestDataDir::new();
        let deps = dir.path().join("target/debug/deps");
        std::fs::create_dir_all(&deps).unwrap();
        let now = SystemTime::now();
        assert!(!settled(dir.path(), now));
        assert!(settled(dir.path(), now + SETTLED + Duration::from_secs(60)));
        // Only the deepest folder is fresh.
        let later = now + SETTLED * 2;
        std::fs::File::open(&deps).unwrap().set_modified(later).unwrap();
        assert!(!settled(dir.path(), later + Duration::from_secs(60)));
        assert!(!settled(dir.path(), now), "a clock that went back");
    }

    #[test]
    fn a_folder_without_build_output_has_nothing_to_settle() {
        assert!(!settled(TestDataDir::new().path(), SystemTime::now() + SETTLED * 2));
    }
}
