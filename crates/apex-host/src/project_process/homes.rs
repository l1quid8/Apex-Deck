//! The private homes jailed project commands run with:
//! `<data>/jail-homes/project-operations/<Deck's pid>-<n>`, one per command.
//! A home goes when its command's processes are proven gone. One whose command
//! was dropped, or outlived its Deck, waits for the sweep at the next start.
use std::path::Path;

pub(super) const ROOM: &str = "project-operations";

/// Remove the homes left by Decks that are no longer running. A pid reused by
/// another program only delays its folders to a later start.
pub(crate) fn sweep(data: &Path, running: impl Fn(u32) -> bool) -> usize {
    let Ok(entries) = std::fs::read_dir(data.join("jail-homes").join(ROOM)) else { return 0 };
    let mut removed = 0;
    for entry in entries.flatten() {
        // `file_type` doesn't follow links: a planted link is never entered.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) { continue; }
        let Some(pid) = entry.file_name().to_str().and_then(owner) else { continue };
        if !running(pid) && std::fs::remove_dir_all(entry.path()).is_ok() { removed += 1; }
    }
    removed
}

/// The pid in `<pid>-<n>`; None for any other name.
fn owner(name: &str) -> Option<u32> {
    let (pid, count) = name.split_once('-')?;
    count.parse::<u64>().ok()?;
    pid.parse().ok()
}

/// Sweep on a thread of its own: a neglected folder can hold hundreds of
/// thousands of homes, and starting Deck doesn't wait for them.
#[cfg(unix)]
pub(crate) fn sweep_at_start(data: &Path) {
    let data = data.to_path_buf();
    let _ = std::thread::Builder::new().name("apex-jail-home-sweep".into()).spawn(move || {
        let removed = sweep(&data, |pid| {
            // kill(pid, 0) sends nothing; ESRCH means there is no such process.
            i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, 0) } == 0
                || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
        });
        if removed > 0 { eprintln!("[apex-deck] removed {removed} leftover sandbox folders"); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_process::TestDataDir;

    #[test]
    fn the_sweep_takes_only_homes_of_decks_that_are_gone() {
        let data = TestDataDir::new();
        let homes = data.path().join("jail-homes").join(ROOM);
        for name in ["11-0", "11-1", "22-0", "notes", "33", "33-x", "-1"] {
            std::fs::create_dir_all(homes.join(name).join(".cache")).unwrap();
        }
        // An agent's own home, beside them, is never a command's.
        let agent = data.path().join("jail-homes/room/11-0");
        std::fs::create_dir_all(&agent).unwrap();

        assert_eq!(sweep(data.path(), |pid| pid == 22), 2);
        let mut left: Vec<_> = std::fs::read_dir(&homes).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["-1", "22-0", "33", "33-x", "notes"]);
        assert!(agent.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn the_sweep_never_follows_a_link() {
        let data = TestDataDir::new();
        let homes = data.path().join("jail-homes").join(ROOM);
        let outside = data.path().join("outside");
        std::fs::create_dir_all(homes.join("11-0")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(&outside, homes.join("11-0/link")).unwrap();
        std::os::unix::fs::symlink(&outside, homes.join("11-1")).unwrap();
        sweep(data.path(), |_| false);
        assert!(!homes.join("11-0").exists());
        assert!(outside.join("keep.txt").is_file());
    }

    #[test]
    fn a_data_folder_without_homes_sweeps_nothing() {
        assert_eq!(sweep(TestDataDir::new().path(), |_| false), 0);
    }
}
