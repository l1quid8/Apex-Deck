//! Reuse a full check of installed files for as long as none of them changed.
//!
//! The full check reads every byte, and the broker used to repeat it for every
//! request. Here the kernel's own record of each file stands in for its bytes: a
//! file cannot be edited, replaced, added, removed or given other permissions
//! without a new inode or a new change time, and no program can set the change
//! time. Whoever can still get round that is root already (by moving the clock
//! back, writing to the raw disk, or holding a file mapped for writing), so a
//! check also expires after a minute, like the module signatures on Windows.
use crate::signature_cache::SignatureCache;
use sha2::{Digest, Sha256};
use std::{
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// A file changed this recently could change again within the same clock tick,
/// so a check of it is not kept. The same goes for a change time still to come.
const SETTLED: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct Print([u8; 32]);

/// Every file, folder and link at and below `path`. None when they cannot all be
/// read, or when one of them changed a moment ago.
fn fingerprint(path: &Path, wall: SystemTime) -> Option<Print> {
    fn add(path: &Path, hash: &mut Sha256, newest: &mut (i64, i64)) -> std::io::Result<()> {
        let meta = std::fs::symlink_metadata(path)?;
        let name = path.as_os_str().as_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name);
        for value in [
            meta.dev(),
            meta.ino(),
            meta.nlink(),
            meta.size(),
            meta.mode().into(),
            meta.uid().into(),
            meta.gid().into(),
        ] {
            hash.update(value.to_le_bytes());
        }
        for value in [
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
        ] {
            hash.update(value.to_le_bytes());
        }
        *newest = (*newest).max((meta.ctime(), meta.ctime_nsec()));
        if meta.is_dir() {
            let mut entries = std::fs::read_dir(path)?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<Vec<_>, _>>()?;
            entries.sort();
            hash.update((entries.len() as u64).to_le_bytes());
            for entry in entries {
                add(&entry, hash, newest)?;
            }
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    let mut newest = (i64::MIN, 0);
    add(path, &mut hash, &mut newest).ok()?;
    settled(newest, wall)?;
    Some(Print(hash.finalize().into()))
}
/// None for a change a moment ago, or at a time that cannot be right.
fn settled((seconds, nanos): (i64, i64), wall: SystemTime) -> Option<()> {
    let changed = Duration::new(seconds.try_into().ok()?, nanos.try_into().ok()?);
    let age = wall.duration_since(UNIX_EPOCH.checked_add(changed)?).ok()?;
    (age >= SETTLED).then_some(())
}

/// Full checks that passed, each for one `rule` and one exact state of the files.
#[derive(Default)]
pub struct SealedFiles {
    passed: SignatureCache<(String, Print)>,
}

impl SealedFiles {
    /// Run `full` on `path` unless it already passed under this rule, less than a
    /// minute ago, and nothing at or below `path` has changed since. A failure is
    /// never kept, and neither is a check during which a file changed.
    pub fn check(
        &mut self,
        rule: &str,
        path: &Path,
        full: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.check_at(rule, path, Instant::now(), SystemTime::now, full)
    }

    fn check_at(
        &mut self,
        rule: &str,
        path: &Path,
        now: Instant,
        wall: impl Fn() -> SystemTime,
        full: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let state = || fingerprint(path, wall()).map(|print| (rule.to_owned(), print));
        self.passed.verify_unchanged(now, state, full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, os::unix::fs::PermissionsExt, path::PathBuf};

    /// The installed files, alone in a folder that belongs to this test only.
    struct Tree(PathBuf);
    impl Tree {
        fn new(name: &str) -> Self {
            let own =
                std::env::temp_dir().join(format!("apex-sealed-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&own);
            let root = own.join("installed");
            std::fs::create_dir_all(root.join("Resources/deep")).unwrap();
            std::fs::write(root.join("program"), b"the program").unwrap();
            std::fs::write(root.join("Resources/deep/page"), b"the page").unwrap();
            std::os::unix::fs::symlink("program", root.join("link")).unwrap();
            Self(root)
        }
        /// Wait until this disk gives a file changed now another time than the
        /// files so far, however coarse its clock is.
        fn next_tick(&self) {
            let probe = self.0.join("../clock");
            let changed = || {
                std::fs::write(&probe, b"tick").unwrap();
                let meta = std::fs::metadata(&probe).unwrap();
                (meta.ctime(), meta.ctime_nsec())
            };
            let (first, start) = (changed(), Instant::now());
            while changed() == first {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "the clock stands still"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }
    /// The files as if they had been installed a while ago.
    fn later() -> SystemTime {
        SystemTime::now() + Duration::from_secs(10)
    }
    fn full_checks(files: &mut SealedFiles, path: &Path, now: Instant) -> usize {
        let ran = Cell::new(0);
        files
            .check_at("rule", path, now, later, || {
                ran.set(1);
                Ok(())
            })
            .unwrap();
        ran.get()
    }

    #[test]
    fn unchanged_files_are_checked_in_full_once_a_minute() {
        let tree = Tree::new("once");
        let (mut files, now) = (SealedFiles::default(), Instant::now());
        assert_eq!(full_checks(&mut files, &tree.0, now), 1);
        for second in 0..60 {
            assert_eq!(
                full_checks(&mut files, &tree.0, now + Duration::from_secs(second)),
                0
            );
        }
        assert_eq!(
            full_checks(&mut files, &tree.0, now + Duration::from_secs(60)),
            1
        );
    }

    #[test]
    fn any_change_brings_back_the_full_check() {
        let page = "Resources/deep/page";
        let changes: [(&str, fn(&Path)); 9] = [
            ("edited in place, same size and modification time", |root| {
                let page = root.join("Resources/deep/page");
                let before = std::fs::metadata(&page).unwrap().modified().unwrap();
                std::fs::write(&page, b"the PAGE").unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&page)
                    .unwrap()
                    .set_modified(before)
                    .unwrap();
                assert_eq!(
                    std::fs::metadata(&page).unwrap().modified().unwrap(),
                    before
                );
            }),
            (
                "swapped by a rename, same size and modification time",
                |root| {
                    let (page, other) = (root.join("Resources/deep/page"), root.join("../swap"));
                    let before = std::fs::metadata(&page).unwrap().modified().unwrap();
                    std::fs::write(&other, b"the PAGE").unwrap();
                    std::fs::File::options()
                        .write(true)
                        .open(&other)
                        .unwrap()
                        .set_modified(before)
                        .unwrap();
                    std::fs::rename(other, page).unwrap();
                },
            ),
            ("replaced after a delete", |root| {
                std::fs::remove_file(root.join("program")).unwrap();
                std::fs::write(root.join("program"), b"the program").unwrap();
            }),
            ("added", |root| {
                std::fs::write(root.join("Resources/deep/extra"), b"x").unwrap()
            }),
            ("removed", |root| {
                std::fs::remove_file(root.join("Resources/deep/page")).unwrap()
            }),
            ("renamed", |root| {
                std::fs::rename(root.join("program"), root.join("Program2")).unwrap()
            }),
            ("given other permissions", |root| {
                std::fs::set_permissions(
                    root.join("program"),
                    std::fs::Permissions::from_mode(0o666),
                )
                .unwrap()
            }),
            ("hard linked elsewhere", |root| {
                std::fs::hard_link(root.join("program"), root.join("Resources/second")).unwrap()
            }),
            ("a link pointed elsewhere", |root| {
                std::fs::remove_file(root.join("link")).unwrap();
                std::os::unix::fs::symlink("Resources", root.join("link")).unwrap();
            }),
        ];
        for (name, change) in changes {
            let tree = Tree::new("change");
            assert!(tree.0.join(page).exists());
            let (mut files, now) = (SealedFiles::default(), Instant::now());
            assert_eq!(full_checks(&mut files, &tree.0, now), 1);
            assert_eq!(full_checks(&mut files, &tree.0, now), 0);
            tree.next_tick();
            change(&tree.0);
            let refused = files.check_at("rule", &tree.0, now, later, || Err("changed".into()));
            assert_eq!(refused.unwrap_err(), "changed", "{name}");
            // A refusal is not kept either.
            assert_eq!(full_checks(&mut files, &tree.0, now), 1, "{name}");
        }
    }

    #[test]
    fn one_rule_does_not_answer_for_another() {
        let tree = Tree::new("rule");
        let (mut files, now) = (SealedFiles::default(), Instant::now());
        assert_eq!(full_checks(&mut files, &tree.0, now), 1);
        assert!(files
            .check_at("other", &tree.0, now, later, || Err("asked".into()))
            .is_err());
    }

    #[test]
    fn files_that_just_changed_or_cannot_be_read_are_checked_every_time() {
        let tree = Tree::new("fresh");
        let (mut files, now) = (SealedFiles::default(), Instant::now());
        for wall in [SystemTime::now as fn() -> SystemTime, || UNIX_EPOCH] {
            files
                .check_at("rule", &tree.0, now, wall, || Ok(()))
                .unwrap();
            assert!(files
                .check_at("rule", &tree.0, now, wall, || Err("asked".into()))
                .is_err());
        }
        let missing = tree.0.join("missing");
        files
            .check_at("rule", &missing, now, later, || Ok(()))
            .unwrap();
        assert!(files
            .check_at("rule", &missing, now, later, || Err("asked".into()))
            .is_err());
    }

    #[test]
    fn a_change_time_that_cannot_be_right_is_never_settled() {
        let wall = UNIX_EPOCH + Duration::from_secs(100);
        assert!(settled((98, 0), wall).is_some());
        for wrong in [
            (98, 1),
            (101, 0),
            (-1, 0),
            (1, -1),
            (i64::MAX, 1_000_000_000),
        ] {
            assert!(settled(wrong, wall).is_none(), "{wrong:?}");
        }
    }

    #[test]
    fn a_change_during_the_full_check_is_not_missed() {
        let tree = Tree::new("during");
        let (mut files, now) = (SealedFiles::default(), Instant::now());
        tree.next_tick();
        let edit = || std::fs::write(tree.0.join("program"), b"the PROGRAM").unwrap();
        files
            .check_at("rule", &tree.0, now, later, || {
                edit();
                Ok(())
            })
            .unwrap();
        assert!(files
            .check_at("rule", &tree.0, now, later, || Err("asked".into()))
            .is_err());
    }
}
