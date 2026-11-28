//! Design file operations are relative to an opened workspace directory. Opening
//! each component without following links keeps IO bound to the chosen checkout.
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions, Permissions};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{
    io::{self, ErrorKind, Read, Write},
    path::{Component, Path},
    sync::{Mutex, MutexGuard},
};

const MAX_DESIGN: u64 = 4 * 1024 * 1024;
const CONFLICT: &str = "changed-on-disk";
static SAVES: Mutex<()> = Mutex::new(());

/// The Files tab and assistant edits use mtime/size versions. Serialize their
/// compare-and-replace with the Design editor's SHA-256 compare-and-replace.
pub(crate) fn is_design_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|part| part.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower == "canvas.json" || lower.ends_with(".dc.html")
}

pub(crate) fn lock_writes() -> Result<MutexGuard<'static, ()>, String> {
    SAVES
        .lock()
        .map_err(|_| "Design save lock unavailable.".into())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn destination<'a>(cwd: &Path, path: &'a Path) -> Result<(Dir, &'a str), String> {
    if !cwd.is_absolute() {
        return Err("A design needs an absolute workspace folder.".into());
    }
    let root = cwd.canonicalize().map_err(|e| e.to_string())?;
    let relative = if path.is_absolute() {
        path.strip_prefix(cwd)
            .or_else(|_| path.strip_prefix(&root))
            .map_err(|_| "That design is outside the workspace.")?
    } else {
        path
    };
    let name = relative
        .file_name()
        .and_then(|part| part.to_str())
        .ok_or("Missing design filename.")?;
    if !is_design_path(relative) {
        return Err("Choose canvas.json or a .dc.html artboard.".into());
    }
    let mut parent =
        Dir::open_ambient_dir(&root, cap_std::ambient_authority()).map_err(|e| e.to_string())?;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        if component == Component::CurDir {
            continue;
        }
        let Component::Normal(part) = component else {
            return Err("Invalid design path.".into());
        };
        let part = part.to_str().ok_or("Invalid design path.")?;
        if part.starts_with('.') || part.contains([':', '\\']) || part.ends_with(['.', ' ']) {
            return Err("Invalid design path.".into());
        }
        if components.peek().is_some() {
            parent = parent
                .open_dir_nofollow(part)
                .map_err(|e| format!("Could not open design folder: {e}"))?;
        }
    }
    Ok((parent, name))
}

fn current(parent: &Dir, name: &str) -> Result<Option<(String, Permissions)>, String> {
    let meta = match parent.symlink_metadata(name) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() || meta.len() > MAX_DESIGN {
        return Err("Only regular design files up to 4 MiB can be edited.".into());
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        // A concurrent replacement with a FIFO must not block the host.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = parent
        .open_with(name, &options)
        .map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("Invalid design file.".into());
    }
    let mut source = String::new();
    file.take(MAX_DESIGN + 1)
        .read_to_string(&mut source)
        .map_err(|e| e.to_string())?;
    if source.len() as u64 > MAX_DESIGN {
        return Err("Design exceeds 4 MiB.".into());
    }
    Ok(Some((source, metadata.permissions())))
}

pub(crate) fn read(cwd: &Path, path: &Path) -> Result<Option<String>, String> {
    let (parent, name) = destination(cwd, path)?;
    Ok(current(&parent, name)?.map(|(source, _)| source))
}

pub(crate) fn save(
    cwd: &Path,
    path: &Path,
    expected: Option<&str>,
    source: &str,
) -> Result<String, String> {
    if source.len() as u64 > MAX_DESIGN {
        return Err("Design exceeds 4 MiB.".into());
    }
    if expected.is_some_and(|hash| hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Expected a SHA-256 revision.".into());
    }
    let (parent, name) = destination(cwd, path)?;
    let revision = digest(source.as_bytes());
    let mut nonce = [0u8; 16];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|e| e.to_string())?;
    let temp = format!(".apex-design-{:032x}", u128::from_be_bytes(nonce));
    let mut stage_options = OpenOptions::new();
    stage_options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        stage_options.mode(0o600);
    }
    let mut file = parent
        .open_with(&temp, &stage_options)
        .map_err(|e| e.to_string())?;
    let publish = || -> Result<(), String> {
        file.write_all(source.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        // Two app windows saving the same revision may not both replace it.
        let _guard = lock_writes()?;
        match current(&parent, name)? {
            Some((disk, _)) if disk == source => Ok(()),
            Some((disk, permissions))
                if expected
                    .is_some_and(|hash| hash.eq_ignore_ascii_case(&digest(disk.as_bytes()))) =>
            {
                file.set_permissions(permissions)
                    .map_err(|e| e.to_string())?;
                drop(file);
                parent
                    .rename(&temp, &parent, name)
                    .map_err(|e| e.to_string())
            }
            None if expected.is_none() => {
                drop(file);
                parent
                    .hard_link(&temp, &parent, name)
                    .map_err(|e: io::Error| {
                        if e.kind() == ErrorKind::AlreadyExists {
                            CONFLICT.into()
                        } else {
                            e.to_string()
                        }
                    })
            }
            _ => Err(CONFLICT.into()),
        }
    };
    let result = publish();
    let _ = parent.remove_file(&temp);
    result.map(|_| revision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    #[test]
    fn exact_source_create_update_and_retry() {
        let root = tempfile::tempdir().unwrap();
        let path = Path::new("canvas.json");
        assert_eq!(read(root.path(), path).unwrap(), None);
        let original = "café\r\n";
        let initial = save(root.path(), path, None, original).unwrap();
        assert_eq!(initial, digest(original.as_bytes()));
        let update = "好き\n".repeat(160_000);
        let revision = save(root.path(), path, Some(&initial), &update).unwrap();
        assert_eq!(
            save(root.path(), path, Some(&initial), &update).unwrap(),
            revision
        );
        assert_eq!(
            save(root.path(), path, None, "other").unwrap_err(),
            CONFLICT
        );
        assert_eq!(
            save(root.path(), path, Some(&initial), original).unwrap_err(),
            CONFLICT
        );
        assert_eq!(
            read(root.path(), &root.path().join(path))
                .unwrap()
                .as_deref(),
            Some(update.as_str())
        );
        fs::remove_file(root.path().join(path)).unwrap();
        assert_eq!(
            save(root.path(), path, Some(&revision), "new").unwrap_err(),
            CONFLICT
        );
    }

    #[test]
    fn concurrent_writers_preserve_one_winner() {
        let root = tempfile::tempdir().unwrap();
        let path = Path::new("sample.dc.html");
        let first = save(root.path(), path, None, "original").unwrap();
        thread::scope(|scope| {
            let a = scope.spawn(|| save(root.path(), path, Some(&first), "left"));
            let b = scope.spawn(|| save(root.path(), path, Some(&first), "right"));
            let result = [a.join().unwrap(), b.join().unwrap()];
            assert_eq!(result.iter().filter(|r| r.is_ok()).count(), 1);
            assert_eq!(
                result
                    .iter()
                    .filter_map(|r| r.as_ref().err())
                    .next()
                    .unwrap(),
                CONFLICT
            );
        });
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn files_or_assistant_write_and_design_save_cannot_both_replace_one_revision() {
        use crate::project_files::{self, FilePreview};
        use std::sync::Barrier;
        let root = tempfile::tempdir().unwrap();
        let path = Path::new("A.dc.html");
        for _ in 0..20 {
            fs::write(root.path().join(path), "old").unwrap();
            let FilePreview::Text { version, .. } = project_files::read(root.path(), path).unwrap()
            else {
                panic!("expected editable source")
            };
            let revision = digest(b"old");
            let begin = Barrier::new(2);
            thread::scope(|scope| {
                let generic = scope.spawn(|| {
                    begin.wait();
                    project_files::write(root.path(), path, "assistant edit", Some(&version))
                });
                begin.wait();
                let design = save(root.path(), path, Some(&revision), "design editor");
                let generic = generic.join().unwrap();
                match (design, generic) {
                    (Ok(_), Err(err)) => {
                        assert_eq!(err, CONFLICT);
                        assert_eq!(
                            fs::read_to_string(root.path().join(path)).unwrap(),
                            "design editor"
                        );
                    }
                    (Err(err), Ok(_)) => {
                        assert_eq!(err, CONFLICT);
                        assert_eq!(
                            fs::read_to_string(root.path().join(path)).unwrap(),
                            "assistant edit"
                        );
                    }
                    other => panic!("expected one winner and one conflict: {other:?}"),
                }
            });
        }
    }

    #[test]
    fn rejects_escape_unrelated_files_and_oversized_source() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        for path in [
            "../canvas.json",
            ".git/canvas.json",
            "index.html",
            "config.json",
        ] {
            assert!(save(root.path(), Path::new(path), None, "x").is_err());
        }
        let path = Path::new("canvas.json");
        assert!(save(root.path(), &outside.path().join(path), None, "x").is_err());
        let huge = "x".repeat(MAX_DESIGN as usize + 1);
        assert!(save(root.path(), path, None, &huge).is_err());
        fs::write(root.path().join(path), huge).unwrap();
        assert!(read(root.path(), path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_file_and_parent() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("canvas.json"), "untouched").unwrap();
        symlink(outside.path(), root.path().join("escape")).unwrap();
        symlink(
            outside.path().join("canvas.json"),
            root.path().join("canvas.json"),
        )
        .unwrap();
        for path in ["escape/canvas.json", "canvas.json"] {
            let path = Path::new(path);
            assert!(read(root.path(), path).is_err());
            assert!(save(root.path(), path, Some(&digest(b"untouched")), "overwrite").is_err());
        }
        assert_eq!(
            fs::read_to_string(outside.path().join("canvas.json")).unwrap(),
            "untouched"
        );
    }
}
