//! Looking through folders on the host, for the folder picker a window shows
//! when the host is on another machine and this Mac's file dialog can't look.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// The most names one listing sends; a bigger folder is cut short.
pub const MAX_ENTRIES: usize = 2000;

/// What is in one folder, folders first, each sorted by name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Folder {
    /// The folder's full path, with links and `..` resolved.
    pub path: String,
    /// The folder it is in; `None` at the top.
    pub parent: Option<String>,
    pub folders: Vec<String>,
    pub files: Vec<String>,
    /// Set when there were more than `MAX_ENTRIES` and the rest were left out.
    pub truncated: bool,
    /// Every drive on a Windows host, like `D:\`, since no folder holds them
    /// all. Left out elsewhere: there everything is under `/`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drives: Vec<String>,
}

/// Asks Windows which letters are in use, without touching the drives, so an
/// empty card reader or a sleeping network drive can't hold up a listing.
#[cfg(windows)]
fn drives() -> Vec<String> {
    // SAFETY: takes no arguments and only returns a bit mask; 0 means it failed.
    drives_in(unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() })
}

#[cfg(not(windows))]
fn drives() -> Vec<String> {
    Vec::new()
}

/// Bit 0 is `A:`, bit 1 is `B:`, and so on.
#[cfg(any(windows, test))]
fn drives_in(mask: u32) -> Vec<String> {
    (b'A'..=b'Z').enumerate().filter(|(bit, _)| mask & (1 << bit) != 0).map(|(_, letter)| format!("{}:\\", letter as char)).collect()
}

fn resolve_dir(path: Option<&str>, home: Option<PathBuf>) -> Result<(String, PathBuf), String> {
    let typed = path.map(str::trim).unwrap_or_default();
    let home = || home.clone().unwrap_or_else(|| PathBuf::from("/"));
    let wanted = if typed.is_empty() || typed == "~" {
        home()
    } else if let Some(rest) = typed.strip_prefix("~/") {
        home().join(rest)
    } else if Path::new(typed).is_absolute() {
        PathBuf::from(typed)
    } else {
        return Err("Use a full path, starting with / or ~.".into());
    };
    let shown = wanted.to_string_lossy().into_owned();
    // A picker may send a canonical Windows path with a child or `..` appended.
    // Verbatim paths disable separator and dot resolution in the Win32 API.
    let dir = std::fs::canonicalize(crate::assistant_git::external_path(&wanted))
        .map_err(|e| unreadable(&shown, e))?;
    if !dir.is_dir() {
        return Err(format!("{shown} is a file, not a folder."));
    }
    Ok((shown, dir))
}

/// List the folder at `path`, or at `home` when there is none. A leading `~`
/// is `home` too.
pub fn list(path: Option<&str>, home: Option<PathBuf>) -> Result<Folder, String> {
    let (shown, dir) = resolve_dir(path, home)?;
    list_dir(&shown, &dir)
}

/// Create one new folder named `name` inside `parent` (or `home` when there is
/// none), and return the listing of the new folder.
pub fn create(parent: Option<&str>, name: &str, home: Option<PathBuf>) -> Result<Folder, String> {
    let name = name.trim();
    crate::project_files::validate_name(name)?;
    let (_, parent_dir) = resolve_dir(parent, home)?;
    let target = parent_dir.join(name);
    let shown = target.to_string_lossy().into_owned();
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("A file or folder with that name already exists.".into());
    }
    std::fs::create_dir(&target).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "A file or folder with that name already exists.".into(),
        std::io::ErrorKind::PermissionDenied => format!("You don't have permission to create {shown}."),
        std::io::ErrorKind::NotFound => format!("Nothing is at {}.", parent_dir.to_string_lossy()),
        _ => format!("Could not create {shown}: {e}"),
    })?;
    let dir = std::fs::canonicalize(crate::assistant_git::external_path(&target))
        .map_err(|e| unreadable(&shown, e))?;
    list_dir(&shown, &dir)
}

fn list_dir(shown: &str, dir: &Path) -> Result<Folder, String> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| unreadable(shown, e))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // A link counts as what it points at.
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && entry.path().is_dir()));
        if is_dir { folders.push(name) } else { files.push(name) }
    }
    let by_name = |a: &String, b: &String| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b));
    folders.sort_by(by_name);
    files.sort_by(by_name);
    let truncated = folders.len() + files.len() > MAX_ENTRIES;
    folders.truncate(MAX_ENTRIES);
    files.truncate(MAX_ENTRIES - folders.len());
    Ok(Folder {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        folders,
        files,
        truncated,
        drives: drives(),
    })
}

fn unreadable(path: &str, error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => format!("Nothing is at {path}."),
        std::io::ErrorKind::PermissionDenied => format!("You don't have permission to open {path}."),
        _ => format!("Could not open {path}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("apex-folders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["b-src", "A-docs", ".git"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        std::fs::write(dir.join("readme.md"), "x").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "x").unwrap();
        dir
    }

    fn text(path: &std::path::Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_folder_lists_its_folders_and_files_by_name() {
        let dir = fixture("list");
        let folder = list(Some(&text(&dir)), None).unwrap();
        assert_eq!(folder.path, text(&dir));
        assert_eq!(folder.parent, dir.parent().map(text));
        assert_eq!(folder.folders, vec![".git", "A-docs", "b-src"]);
        assert_eq!(folder.files, vec!["Cargo.toml", "readme.md"]);
        assert!(!folder.truncated);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_drive_mask_becomes_drive_paths() {
        assert_eq!(drives_in(0b1100), vec!["C:\\", "D:\\"]);
        assert_eq!(drives_in(1 | 1 << 25), vec!["A:\\", "Z:\\"]);
        assert!(drives_in(0).is_empty());
    }

    #[test]
    fn a_listing_names_the_drives_on_windows_only() {
        let dir = fixture("drives");
        let folder = list(Some(&text(&dir)), None).unwrap();
        #[cfg(windows)]
        {
            let plain = text(&crate::assistant_git::external_path(&dir));
            let own = folder.drives.iter().find(|drive| plain.starts_with(drive.as_str())).expect("the temp folder's drive is listed");
            // The drive's own path opens, and is a top with no parent.
            assert_eq!(list(Some(own), None).unwrap().parent, None);
        }
        #[cfg(not(windows))]
        {
            assert!(folder.drives.is_empty());
            assert!(serde_json::to_value(&folder).unwrap().get("drives").is_none());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_to_a_folder_is_a_folder() {
        let dir = fixture("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("b-src"), dir.join("linked")).unwrap();
        #[cfg(unix)]
        assert!(list(Some(&text(&dir)), None).unwrap().folders.contains(&"linked".to_string()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_path_or_a_tilde_starts_at_home() {
        let dir = fixture("home");
        assert_eq!(list(None, Some(dir.clone())).unwrap().path, text(&dir));
        assert_eq!(list(Some("  "), Some(dir.clone())).unwrap().path, text(&dir));
        assert_eq!(list(Some("~"), Some(dir.clone())).unwrap().path, text(&dir));
        assert_eq!(list(Some("~/b-src"), Some(dir.clone())).unwrap().path, text(&dir.join("b-src")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dot_dot_is_resolved_and_the_root_has_no_parent() {
        let dir = fixture("dots");
        assert_eq!(list(Some(&format!("{}/b-src/..", text(&dir))), None).unwrap().path, text(&dir));
        let root = dir.ancestors().last().unwrap();
        assert_eq!(list(Some(&text(root)), None).unwrap().parent, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_paths_files_and_relative_paths_are_plain_errors() {
        let dir = fixture("errors");
        let missing = text(&dir.join("nope"));
        assert_eq!(list(Some(&missing), None).unwrap_err(), format!("Nothing is at {missing}."));
        let file = text(&dir.join("readme.md"));
        assert_eq!(list(Some(&file), None).unwrap_err(), format!("{file} is a file, not a folder."));
        assert_eq!(list(Some("src"), None).unwrap_err(), "Use a full path, starting with / or ~.");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_huge_folder_is_cut_short_and_says_so() {
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("apex-folders-huge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..MAX_ENTRIES + 5 {
            std::fs::write(dir.join(format!("f{n:05}")), "").unwrap();
        }
        let folder = list(Some(&text(&dir)), None).unwrap();
        assert_eq!(folder.files.len(), MAX_ENTRIES);
        assert!(folder.truncated);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn creates_a_new_folder_and_returns_its_listing() {
        let dir = fixture("create");
        let created = create(Some(&text(&dir)), "  new-project  ", None).unwrap();
        assert_eq!(created.path, text(&dir.join("new-project")));
        assert_eq!(created.parent, Some(text(&dir)));
        assert!(created.folders.is_empty());
        assert!(created.files.is_empty());
        assert!(dir.join("new-project").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn creates_a_folder_under_home_or_tilde() {
        let dir = fixture("create-home");
        let created = create(None, "from-home", Some(dir.clone())).unwrap();
        assert_eq!(created.path, text(&dir.join("from-home")));
        let created_sub = create(Some("~/b-src"), "nested", Some(dir.clone())).unwrap();
        assert_eq!(created_sub.path, text(&dir.join("b-src").join("nested")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn create_rejects_bad_names_and_existing_entries() {
        let dir = fixture("create-errors");
        for bad in ["", "   ", ".", "..", ".git", "a/b", "a\\b", "a\0b"] {
            assert!(create(Some(&text(&dir)), bad, None).is_err(), "expected error for {bad:?}");
        }
        assert_eq!(
            create(Some(&text(&dir)), "b-src", None).unwrap_err(),
            "A file or folder with that name already exists."
        );
        assert_eq!(
            create(Some(&text(&dir)), "readme.md", None).unwrap_err(),
            "A file or folder with that name already exists."
        );
        #[cfg(windows)]
        for bad in ["C:apex-escape", "NUL", "dots..."] {
            assert!(create(Some(&text(&dir)), bad, None).is_err(), "expected error for {bad:?}");
        }
        let missing = text(&dir.join("nope"));
        assert_eq!(
            create(Some(&missing), "child", None).unwrap_err(),
            format!("Nothing is at {missing}.")
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("b-src"), dir.join("linked")).unwrap();
            assert_eq!(
                create(Some(&text(&dir)), "linked", None).unwrap_err(),
                "A file or folder with that name already exists."
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
