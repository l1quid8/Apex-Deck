//! Worktrees tab integration for bot copies and project checks.
use crate::{
    bot_copies::{self, BotCopy, CopyState},
    project_check,
    storage::Store,
    worktrees::{self, CopyInfo, WorktreeList},
};
use std::{collections::HashSet, path::Path, time::Duration};

fn git(project_data: &Path, root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git_with_input(project_data, root, args, &[])
}
fn git_with_input(project_data: &Path, root: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    let out = crate::project_process::git_command(project_data, root)?
        .arg("-C")
        .arg(root)
        .args(args)
        .input(input)
        .output_bounded(Duration::from_secs(3), 8 << 20, 64 << 10)
        .map_err(|e| e.to_string())?;
    if out.stdout_truncated {
        return Err("Too many changes to count".into());
    }
    let out = out.output;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}
fn same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}
fn valid_copy(data: &Path, copy: &BotCopy) -> bool {
    bot_copies::validate_identifier(&copy.thread, "thread").is_ok()
        && bot_copies::validate_identifier(&copy.bot, "bot").is_ok()
        && bot_copies::is_copy_work(data, copy)
}
// Listing is a read. Compare tracked files directly to the hidden base
// (including agent commits), then union untracked paths without hashing them.
// Files main gained since the copy was made are in the base but not the copy's
// index, so only those are hashed (never written) to see if the agent changed them.
fn change_count(data: &Path, copy: &BotCopy) -> Result<u32, String> {
    let tracked = git(data, &copy.work, &[
        "diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--raw", "--no-abbrev", "-z",
        &copy.base, "--", ".", ":(exclude)node_modules",
    ])?;
    let other = git(data, &copy.work, &bot_copies::untracked_args(&copy.work))?;
    let mut paths: HashSet<&[u8]> = other.split(|b| *b == 0).filter(|path| !path.is_empty()).collect();
    let mut unindexed = Vec::new();
    // `:<old mode> <new mode> <old id> <new id> <status>`, then the path.
    let mut fields = tracked.split(|b| *b == 0).filter(|field| !field.is_empty());
    while let (Some(entry), Some(path)) = (fields.next(), fields.next()) {
        paths.insert(path);
        let entry = String::from_utf8_lossy(entry);
        let parts: Vec<&str> = entry.trim_start_matches(':').split(' ').collect();
        if let [mode, _, id, _, "D"] = parts[..] {
            unindexed.push((path, mode.to_owned(), id.to_owned()));
        }
    }
    for path in unchanged_files(data, &copy.work, &unindexed)? {
        paths.remove(path);
    }
    Ok(paths.len() as u32)
}

/// Which of these `(path, mode, id)` entries are still on disk as recorded.
fn unchanged_files<'a>(data: &Path, work: &Path, entries: &[(&'a [u8], String, String)]) -> Result<Vec<&'a [u8]>, String> {
    let mut same = Vec::new();
    let mut files = Vec::new();
    let mut names = Vec::new();
    for (path, mode, id) in entries {
        let Ok(name) = std::str::from_utf8(path) else { continue };
        let Ok(meta) = std::fs::symlink_metadata(work.join(name)) else { continue };
        if meta.is_symlink() {
            let Ok(target) = std::fs::read_link(work.join(name)) else { continue };
            let found = git_with_input(data, work, &["hash-object", "--stdin"], target.as_os_str().as_encoded_bytes())?;
            if mode == "120000" && String::from_utf8_lossy(&found).trim() == id {
                same.push(*path);
            }
            continue;
        }
        #[cfg(unix)]
        let mode_kept = {
            use std::os::unix::fs::PermissionsExt;
            (mode == "100755") == (meta.permissions().mode() & 0o100 != 0)
        };
        #[cfg(not(unix))]
        let mode_kept = true;
        // One name a line; Git reads a leading quote as a quoted name.
        if meta.is_file() && mode != "120000" && mode_kept && !name.contains(['\n', '\r']) && !name.starts_with('"') {
            names.extend_from_slice(path);
            names.push(b'\n');
            files.push((*path, id));
        }
    }
    if !files.is_empty() {
        let found = git_with_input(data, work, &["hash-object", "--stdin-paths"], &names)?;
        let found = String::from_utf8_lossy(&found);
        same.extend(files.iter().zip(found.lines()).filter(|((_, id), found)| id.as_str() == *found).map(|((path, _), _)| *path));
    }
    Ok(same)
}

pub fn list(root: &Path, data: &Path) -> Result<WorktreeList, String> {
    let copies = bot_copies::load_copies(data);
    let find_copy = |path: &Path| copies.iter().find(|c| valid_copy(data, c) && same(path, &c.work));
    let mut listing = worktrees::list_except(data, root, &data.join("apex-agent/tasks"), |path| find_copy(path).is_some())?;
    for row in &mut listing.items {
        if let Some(copy) = find_copy(Path::new(&row.path)) {
            let (state, reason) = match &copy.state {
                CopyState::Working => ("working", None),
                CopyState::Folding => ("folding", None),
                CopyState::Reconciling { .. } => ("reconciling", None),
                CopyState::NeedsYou { reason } => ("needs_you", Some(reason.clone())),
                CopyState::Folded => ("folded", None),
            };
            row.copy = Some(CopyInfo {
                bot: copy.bot.clone(),
                thread: copy.thread.clone(),
                thread_title: String::new(),
                state: state.into(),
                reason,
            });
            row.changes = change_count(data, copy).ok();
        }
    }
    listing.check_command = project_check::resolve_check(data, Path::new(&listing.root));
    Ok(listing)
}
pub fn label_copies(listing: &mut WorktreeList, store: &Store) {
    let session = store.session().ok().flatten();
    for row in &mut listing.items {
        let Some(info) = &mut row.copy else { continue };
        if let Ok(Some(room)) = store.room(&info.thread) {
            if let Some(bot) = room
                .snapshot
                .participants
                .iter()
                .find(|p| p.id.as_str() == info.bot)
            {
                info.bot = bot.display_name.clone();
            }
        }
        if let Some(title) = session
            .as_ref()
            .and_then(|s| s.get("panes"))
            .and_then(|p| p.as_array())
            .and_then(|panes| {
                panes
                    .iter()
                    .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(&info.thread))
            })
            .and_then(|p| p.get("title"))
            .and_then(|v| v.as_str())
        {
            info.thread_title = title.into();
        }
    }
}
/// Discard is explicit, confirmed, and limited to stalled copies of this repository.
pub fn remove(root: &Path, target: &Path, force: bool, data: &Path) -> Result<(), String> {
    let listing = list(root, data)?;
    if !listing
        .items
        .iter()
        .any(|r| same(Path::new(&r.path), target))
    {
        return Err("That folder is not a worktree for this project.".into());
    }
    let copy = bot_copies::load_copies(data)
        .into_iter()
        .find(|c| valid_copy(data, c) && same(&c.work, target));
    let Some(copy) = copy else {
        if target.starts_with(data.join("bot-copies")) {
            return Err("Copy metadata is missing; the folder has been kept.".into());
        }
        return worktrees::remove(data, root, target, force, &data.join("apex-agent/tasks"));
    };
    if !matches!(copy.state, CopyState::NeedsYou { .. }) {
        return Err("Deck manages this active agent copy. Wait until it needs you.".into());
    }
    if !force {
        return Err("has-changes:Discard this copy and all its changes?".into());
    }
    if std::fs::symlink_metadata(&copy.work).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("The copy folder was replaced.".into());
    }
    bot_copies::remove_copy(data, &copy)
}
pub fn set_check(root: &Path, data: &Path, cmd: Option<String>) -> Result<(), String> {
    let listing = worktrees::list(data, root, &data.join("apex-agent/tasks"))?;
    project_check::save_check(
        data,
        Path::new(&listing.root),
        cmd.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot_copies::{create_copy, save_state, CopyState};
    use std::{fs, path::PathBuf};
    fn fixture() -> (PathBuf, PathBuf, PathBuf) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let tmp = std::env::temp_dir().join(format!(
            "apex-copy-ui-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let root = tmp.join("repo");
        let data = tmp.join("data");
        fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.name", "Test"],
            vec!["config", "user.email", "test@example.com"],
        ] {
            assert!(crate::project_process::fixture_git_command()
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        }
        fs::write(root.join("seed"), "seed").unwrap();
        for args in [vec!["add", "seed"], vec!["commit", "-m", "seed"]] {
            assert!(crate::project_process::fixture_git_command()
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        }
        (tmp, root, data)
    }
    #[test]
    fn parse_list_marks_bot_copies() {
        let (tmp, root, data) = fixture();
        let copy = create_copy(&root, &data, "thread", "forge").unwrap();
        fs::write(copy.work.join("seed"), "committed").unwrap();
        git(&data, &copy.work, &["commit", "-am", "agent edit"]).unwrap();
        fs::write(copy.work.join("changed"), "new").unwrap();
        let objects = || git(&data, &root, &["count-objects", "-v"]).unwrap();
        let before = objects();
        let rows = list(&root, &data).unwrap();
        assert_eq!(objects(), before, "listing copies must not write Git objects");
        let row = rows
            .items
            .iter()
            .find(|r| same(Path::new(&r.path), &copy.work))
            .unwrap();
        let info = row.copy.as_ref().unwrap();
        assert_eq!(info.bot, "forge");
        assert_eq!(serde_json::to_value(info).unwrap()["thread"], "thread");
        assert_eq!(info.thread_title, "");
        assert_eq!(info.state, "working");
        assert_eq!(row.changes, Some(2));
        let store = Store::new(data.clone());
        store
            .save_session(&serde_json::json!({"panes": [{"id": "thread", "title": "Fix search"}]}))
            .unwrap();
        let mut rows = list(&root, &data).unwrap();
        label_copies(&mut rows, &store);
        label_copies(&mut rows, &store);
        let info = rows.items.iter().find_map(|r| r.copy.as_ref()).unwrap();
        assert_eq!(info.thread, "thread");
        assert_eq!(info.thread_title, "Fix search");
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn count_leaves_out_what_main_gained_and_the_agent_left_alone() {
        let (tmp, root, data) = fixture();
        for name in ["edited-by-main", "edited-by-both", "deleted-by-main"] {
            fs::write(root.join(name), "old\n").unwrap();
            for args in [vec!["add", name], vec!["commit", "-m", name]] {
                let run = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
                assert!(run.status.success());
            }
        }
        let copy = create_copy(&root, &data, "thread", "forge").unwrap();
        for name in ["edited-by-main", "edited-by-both", "new-kept", "new-edited", "new-deleted", "new spaced é"] {
            fs::write(root.join(name), "from main\n").unwrap();
        }
        fs::remove_file(root.join("deleted-by-main")).unwrap();
        crate::bot_copies::merge_main_into_copy(&data, &copy).unwrap();
        let copy = crate::bot_copies::load_copies(&data).remove(0);
        assert_eq!(change_count(&data, &copy).unwrap(), 0);

        fs::write(copy.work.join("edited-by-both"), "agent\n").unwrap();
        fs::write(copy.work.join("new-edited"), "agent\n").unwrap();
        fs::remove_file(copy.work.join("new-deleted")).unwrap();
        fs::write(copy.work.join("agents-own"), "agent\n").unwrap();
        let objects = || git(&data, &root, &["count-objects", "-v"]).unwrap();
        let before = objects();
        assert_eq!(change_count(&data, &copy).unwrap(), 4);
        assert_eq!(objects(), before, "listing copies must not write Git objects");
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn saved_check_is_shown_and_empty_disables_guess() {
        let (tmp, root, data) = fixture();
        fs::write(root.join("Cargo.toml"), "[package]").unwrap();
        assert_eq!(
            list(&root, &data).unwrap().check_command.as_deref(),
            Some("cargo check")
        );
        set_check(&root, &data, Some(" npm test ".into())).unwrap();
        assert_eq!(
            list(&root, &data).unwrap().check_command.as_deref(),
            Some("npm test")
        );
        set_check(&root, &data, Some("  ".into())).unwrap();
        assert_eq!(crate::project_check::saved_check(&data, &root), Some(None));
        assert_eq!(list(&root, &data).unwrap().check_command, None);
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn remove_refuses_working_copy() {
        let (tmp, root, data) = fixture();
        let copy = create_copy(&root, &data, "thread", "forge").unwrap();
        assert!(remove(&root, &copy.work, true, &data)
            .unwrap_err()
            .contains("active"));
        assert!(copy.work.exists());
        assert_eq!(crate::bot_copies::load_copies(&data).len(), 1);
        assert!(
            worktrees::remove(&data, &root, &copy.work, true, &data.join("apex-agent/tasks")).is_err()
        );
        assert!(
            worktrees::forget(&data, &root, &copy.work, true, &data.join("apex-agent/tasks")).is_err()
        );
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn remove_allows_needs_you_copy() {
        let (tmp, root, data) = fixture();
        let mut copy = create_copy(&root, &data, "thread", "forge").unwrap();
        copy.state = CopyState::NeedsYou {
            reason: "clash".into(),
        };
        save_state(&data, &copy).unwrap();
        fs::write(copy.work.join("unsaved"), "keep until confirmed").unwrap();
        assert!(remove(&root, &copy.work, false, &data)
            .unwrap_err()
            .starts_with("has-changes:"));
        assert!(copy.work.exists());
        remove(&root, &copy.work, true, &data).unwrap();
        assert!(!copy.work.exists());
        assert!(crate::bot_copies::load_copies(&data).is_empty());
        fs::remove_dir_all(tmp).unwrap();
    }
}
