//! Git snapshots and isolated worktrees for concurrent bot editing.

use apex_core::{CopyProvider, ParticipantId, Room, RoomEvent};
use futures::future::BoxFuture;
use futures::lock::Mutex as AsyncMutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, Mutex},
};

pub const SHARED_SHORTCUT_PATHS: &[&str] = &["node_modules"];

fn file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    { std::os::unix::fs::symlink(target, link) }
    #[cfg(windows)]
    {
        let _ = (target, link);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Git symlink materialization is not supported on Windows",
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CopyState {
    Working,
    Folding,
    Reconciling {
        attempt: u8,
        #[serde(default)]
        files: Vec<String>,
    },
    NeedsYou { reason: String },
    Folded,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BotCopy {
    pub thread: String,
    pub bot: String,
    pub root: PathBuf,
    pub work: PathBuf,
    /// Main as last merged into the copy; it moves with every merge.
    pub base: String,
    /// The snapshot the copy was made from, which never moves. Older copies
    /// have none, and `base` was the same until their first merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    pub state: CopyState,
    /// The bot's display name, for notes. Older copies have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The thread's folder when it sits inside `root` rather than being it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_dir: Option<PathBuf>,
}

/// Files a fold brought back from outside the thread's folder, so the thread
/// can say so: an agent on `crates/` that edited `package.json` changed more
/// than the thread shows.
fn outside_thread_dir(copy: &BotCopy, files: &[String]) -> Vec<String> {
    let Some(rel) = copy.thread_dir.as_deref().and_then(|dir| dir.strip_prefix(&copy.root).ok()) else {
        return Vec::new();
    };
    if rel.as_os_str().is_empty() {
        return Vec::new();
    }
    files.iter().filter(|f| !Path::new(f).starts_with(rel)).cloned().collect()
}

static SNAPSHOT_INDEX_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempIndexGuard(PathBuf);
impl Drop for TempIndexGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let mut lock = self.0.as_os_str().to_owned();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

/// Git that creates `checkout`, a folder inside the data folder: the jail is
/// handed that folder and no other, so the checkout lands on the real disk.
fn run_git_writing(
    project_data: &Path,
    root: &Path,
    checkout: &Path,
    args: &[&str],
) -> Result<String, String> {
    let mut cmd = crate::project_process::git_command(project_data, root)?;
    cmd.writable(checkout).current_dir(root).args(args);
    let out = bounded_git(&mut cmd, args.first().copied().unwrap_or("command"), 16 << 20)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "Git {} failed: {}",
            args.first().unwrap_or(&"command"),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn run_git(project_data: &Path,
    root: &Path,
    envs: &[(&str, &std::ffi::OsStr)],
    args: &[&str],
) -> Result<String, String> {
    let mut cmd = crate::project_process::git_command(project_data, root)?;
    // A copy's work tree lives in the data folder, where the jail writes nothing
    // unless the launch names the folder: the command's own folder is that one.
    let data = std::fs::canonicalize(project_data).unwrap_or_else(|_| project_data.to_path_buf());
    if root.starts_with(&data) || is_copy_work_path(root) { cmd.writable(root); }
    cmd.current_dir(root);
    for (k, v) in envs {
        if *k == "GIT_INDEX_FILE" {
            cmd.env(k, crate::assistant_git::external_path(Path::new(v)).as_os_str());
        } else {
            cmd.env(k, v);
        }
    }
    cmd.args(args);
    let out = bounded_git(&mut cmd, args.first().copied().unwrap_or("command"), 16 << 20)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_string())
    } else {
        Err(format!(
            "Git {} failed: {}",
            args.first().unwrap_or(&"command"),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

const MAX_COPY_FILE: usize = 100 << 20;
const MAX_COPY_TOTAL: u64 = 2 << 30;

fn bounded_git(
    cmd: &mut crate::project_process::ProjectCommand,
    operation: &str,
    cap: usize,
) -> Result<std::process::Output, String> {
    let result = cmd.output_bounded(std::time::Duration::from_secs(60), cap, 64 << 10)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => format!("Agent copy timed out during git {operation}. Ignore generated files and retry."),
            _ => format!("Could not run git {operation}: {e}"),
        })?;
    if result.stdout_truncated {
        return Err(format!("Agent copy exceeded the output limit during git {operation}. Ignore generated files and retry."));
    }
    Ok(result.output)
}

fn verify_git_repo(project_data: &Path, root: &Path) -> Result<PathBuf, String> {
    crate::project_process::check_project(project_data, root)?;
    let root = std::fs::canonicalize(root).map_err(|e| format!("Cannot resolve path: {e}"))?;
    let toplevel_str = match run_git(project_data, &root, &[], &["rev-parse", "--show-toplevel"]) {
        Ok(s) => s,
        Err(_) => {
            let mut sub_repos = 0;
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() && entry.path().join(".git").exists() {
                        sub_repos += 1;
                    }
                }
            }
            if sub_repos > 1 {
                return Err("Folder contains several Git checkouts.".into());
            }
            return Err("The folder is not a Git repository.".into());
        }
    };
    let toplevel = std::fs::canonicalize(Path::new(&toplevel_str))
        .map_err(|e| format!("Cannot resolve git toplevel: {e}"))?;
    // A thread on a folder inside the project copies the whole project; the
    // agent then starts in the matching folder inside its copy.
    if !root.starts_with(&toplevel) {
        return Err("The folder is not inside its Git checkout.".into());
    }
    let root = toplevel;
    let mut nested_checkouts = 0;
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.file_name().map(|n| n == ".git").unwrap_or(false) {
                continue;
            }
            if path.is_dir() && (path.join(".git").exists() || path.join(".git").is_file()) {
                nested_checkouts += 1;
            }
        }
    }
    if nested_checkouts > 0 {
        return Err("Folder contains several Git checkouts.".into());
    }
    Ok(root)
}

// Only new SwiftPM output is disposable. A tracked file under .build must
// still participate in edits and deletes, including in older agent copies.
pub(crate) fn untracked_args(root: &Path) -> Vec<&'static str> {
    let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--", ".", ":(exclude)node_modules"];
    if root.join("Package.swift").is_file() && root.join(".build").is_dir() {
        args.push(":(exclude).build");
    }
    args
}

// Enumerate before hashing. In particular a sparse Swift compiler cache can
// occupy a few MB on disk while Git has to read tens of GB of logical bytes.
fn stage_copy(data: &Path, root: &Path, index: &Path) -> Result<(), String> {
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    // run_git translates the index for its own calls. Direct commands must
    // use the same spelling, including Windows verbatim paths.
    let git_index = crate::assistant_git::external_path(index);
    let mut total = 0_u64;
    let mut additions = Vec::new();
    for tracked in [true, false] {
        let mut cmd = crate::project_process::git_command(data, root)?;
        cmd.env("GIT_INDEX_FILE", git_index.as_os_str());
        if tracked {
            cmd.args(["ls-files", "-z", "--cached"]);
        } else {
            cmd.args(untracked_args(root));
        }
        let out = bounded_git(&mut cmd, "ls-files", 16 << 20)?;
        if !out.status.success() {
            return Err(format!("Could not enumerate agent copy files: {}", String::from_utf8_lossy(&out.stderr)));
        }
        for raw in out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            #[cfg(unix)]
            let path = Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(raw));
            #[cfg(not(unix))]
            let path = Path::new(std::str::from_utf8(raw).map_err(|_| "Invalid Git path")?);
            if SHARED_SHORTCUT_PATHS.iter().any(|shared| path.starts_with(shared)) {
                continue;
            }
            let meta = match std::fs::symlink_metadata(root.join(path)) {
                Ok(meta) => meta,
                // A build can remove a temporary file mid-scan. Tracked
                // deletions are still picked up by add -u below.
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => continue,
                Err(e) => return Err(format!("Cannot inspect {}: {e}", path.display())),
            };
            if meta.is_file() {
                total = total.saturating_add(meta.len());
                if meta.len() > MAX_COPY_FILE as u64 || total > MAX_COPY_TOTAL {
                    let help = if tracked {
                        "Tracked files count toward this limit. Use a smaller checkout or work in the original folder."
                    } else {
                        "Move large assets outside the checkout or ignore untracked build output and retry."
                    };
                    return Err(format!("Agent copy too large at {} (100 MiB per file, 2 GiB total). {help}", path.display()));
                }
            }
            if !tracked {
                if raw.ends_with(b"/") {
                    return Err(format!("Nested repository at {}. Open it separately or ignore it.", path.display()));
                }
                additions.extend_from_slice(raw);
                additions.push(0);
            }
        }
    }
    // Preserve deletions, tracked edits inside ignored directories and Git's
    // racy-index checks. Feed new paths literally, without pathspec expansion.
    run_git(data, root, &env, &["add", "-u"])?;
    if !additions.is_empty() {
        let mut cmd = crate::project_process::git_command(data, root)?;
        if root.starts_with(data) || is_copy_work_path(root) { cmd.writable(root); }
        cmd.env("GIT_INDEX_FILE", git_index.as_os_str())
            .args(["update-index", "--add", "--remove", "--replace", "-z", "--stdin"]).input(&additions);
        let out = bounded_git(&mut cmd, "update-index", 64 << 10)?;
        if !out.status.success() {
            return Err(format!("Could not stage agent copy: {}", String::from_utf8_lossy(&out.stderr)));
        }
    }
    Ok(())
}

pub fn snapshot_tree_and_id(project_data: &Path, root: &Path) -> Result<(String, String), String> {
    let root = verify_git_repo(project_data, root)?;
    let git_dir_str = run_git(project_data, &root, &[], &["rev-parse", "--absolute-git-dir"])?;
    let git_dir = PathBuf::from(git_dir_str.trim());

    let temp_index = git_dir.join(format!(
        "apex-copy-index-{}-{}",
        std::process::id(),
        SNAPSHOT_INDEX_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = TempIndexGuard(temp_index.clone());

    let real_index = git_dir.join("index");
    if real_index.exists() {
        // Git uses the index timestamp to decide whether matching cached file
        // stats could hide a same-size edit. Linux's fs::copy gives the copy
        // a newer timestamp, which incorrectly makes those entries look clean.
        let modified = std::fs::metadata(&real_index).and_then(|m| m.modified())
            .map_err(|e| format!("Could not read real index timestamp: {e}"))?;
        std::fs::copy(&real_index, &temp_index)
            .map_err(|e| format!("Could not seed temporary index from real index: {e}"))?;
        std::fs::OpenOptions::new().write(true).open(&temp_index)
            .and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)))
            .map_err(|e| format!("Could not preserve temporary index timestamp: {e}"))?;
    } else {
        run_git(project_data,
            &root,
            &[("GIT_INDEX_FILE", temp_index.as_os_str())],
            &["read-tree", "--empty"],
        )?;
    }

    // Remove shared shortcuts before any file content is read.
    let mut rm_args = vec!["rm", "-r", "--cached", "-q", "--ignore-unmatch", "--"];
    rm_args.extend_from_slice(SHARED_SHORTCUT_PATHS);
    run_git(project_data,
        &root,
        &[("GIT_INDEX_FILE", temp_index.as_os_str())],
        &rm_args,
    )?;

    stage_copy(project_data, &root, &temp_index)?;
    let tree = run_git(project_data,
        &root,
        &[("GIT_INDEX_FILE", temp_index.as_os_str())],
        &["write-tree"],
    )?;

    // Deck's git ignores the user's global config, so the snapshot carries a
    // fixed identity instead of depending on one being set in the project.
    let mut args = vec![
        "-c", "user.name=Deck", "-c", "user.email=deck@localhost",
        "commit-tree", &tree, "-m", "Deck agent copy snapshot",
    ];
    let head_commit = run_git(project_data, &root, &[], &["rev-parse", "--verify", "HEAD"]).ok();
    if let Some(head) = &head_commit {
        args.extend(["-p", head]);
    }
    let commit = run_git(project_data, &root, &[], &args)?;

    Ok((commit, tree))
}

pub fn snapshot_tree(project_data: &Path, root: &Path) -> Result<String, String> {
    snapshot_tree_and_id(project_data, root).map(|(commit, _)| commit)
}

pub fn snapshot_tree_id(project_data: &Path, root: &Path) -> Result<String, String> {
    snapshot_tree_and_id(project_data, root).map(|(_, tree)| tree)
}

pub(crate) fn validate_identifier(name: &str, kind: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(format!("Invalid {kind} name: cannot be empty, '.' or '..'"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err(format!(
            "Invalid {kind} name: only letters, digits, '-', '_' and '.' are allowed"
        ));
    }
    Ok(())
}

fn cleanup_copy_artifacts(root: &Path, data: &Path, thread: &str, bot: &str, work: &Path) {
    let work_path = crate::assistant_git::external_path(work);
    let work_str = work_path.to_str().unwrap_or_default();
    let _ = run_git(data, root, &[], &["worktree", "unlock", work_str]);
    let _ = run_git_writing(data, root, work, &["worktree", "remove", "--force", "--force", work_str]);
    if work.exists() {
        let _ = std::fs::remove_dir_all(work);
    }
    let _ = crate::project_process::prune_worktrees(data, root);

    for name in ["base", "checking"] {
        let _ = run_git(data, root, &[], &["update-ref", "-d", &format!("refs/apex-copies/{thread}/{bot}/{name}")]);
    }

    let bot_dir = data.join("bot-copies").join(thread).join(bot);
    let _ = std::fs::remove_dir_all(&bot_dir);

    let thread_dir = data.join("bot-copies").join(thread);
    if let Ok(mut entries) = std::fs::read_dir(&thread_dir) {
        if entries.next().is_none() {
            let _ = std::fs::remove_dir(&thread_dir);
        }
    }
}

/// The folder name of an agent's copy, beside the user's own worktrees.
fn copy_folder_name(thread: &str, bot: &str) -> String {
    format!("agent-{bot}-{thread}")
}

/// Keep temporary copies separate from branch names. The -worktrees suffix
/// is also used to restrict writable copy paths and command destinations.
fn copy_work_dir(data: &Path, root: &Path, thread: &str, bot: &str) -> Result<PathBuf, String> {
    Ok(worktrees_dir(data, root)?.join("agent-worktrees").join(copy_folder_name(thread, bot)))
}

pub(crate) fn worktrees_dir(data: &Path, root: &Path) -> Result<PathBuf, String> {
    let main = run_git(data, root, &[], &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .ok()
        .map(PathBuf::from)
        .filter(|common| common.file_name() == Some(std::ffi::OsStr::new(".git")))
        .and_then(|common| common.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| root.to_path_buf());
    #[cfg(test)]
    let home = main
        .canonicalize()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| main.parent().map(Path::to_path_buf));
    #[cfg(not(test))]
    let home = std::env::home_dir();
    crate::worktrees::repository_folder(data, &main, home.as_deref())
}

/// True when `copy.work` is where Deck puts this agent's copy: beside the
/// worktrees, or in the data folder for copies made before the move. A
/// `copy.json` pointing anywhere else is not trusted.
pub fn is_copy_work(data: &Path, copy: &BotCopy) -> bool {
    let legacy = data.join("bot-copies").join(&copy.thread).join(&copy.bot).join("work");
    if copy.work == legacy {
        return true;
    }
    copy.work.file_name() == Some(std::ffi::OsStr::new(&copy_folder_name(&copy.thread, &copy.bot)))
        && copy.work.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().ends_with("-worktrees"))
}

pub(crate) fn is_copy_work_path(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-"))
        && path.parent().and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().ends_with("-worktrees"))
}

pub fn create_copy(root: &Path, data: &Path, thread: &str, bot: &str) -> Result<BotCopy, String> {
    validate_identifier(thread, "thread")?;
    validate_identifier(bot, "bot")?;

    let root = verify_git_repo(data, root)?;

    let copy_dir = data.join("bot-copies").join(thread).join(bot);
    let work = copy_work_dir(data, &root, thread, bot)?;
    let copy_json = copy_dir.join("copy.json");

    if copy_json.exists() {
        return Err("this agent already has a copy".into());
    }
    if std::fs::symlink_metadata(&work).is_ok() {
        return Err(format!("{} already exists.", work.display()));
    }

    let base = snapshot_tree(data, &root)?;

    let ref_name = format!("refs/apex-copies/{thread}/{bot}/base");

    std::fs::create_dir_all(&copy_dir)
        .map_err(|e| format!("Could not create agent copy directory: {e}"))?;
    crate::worktrees::reserve_folder(&work)?;
    let res = (|| -> Result<BotCopy, String> {

        run_git(data, &root, &[], &["update-ref", &ref_name, &base])?;

        let work_path = crate::assistant_git::external_path(&work);
        let work_str = work_path.to_str().ok_or("Invalid UTF-8 in worktree path")?;
        run_git_writing(data,
            &root,
            &work,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "worktree",
                "add",
                "--detach",
                "--lock",
                work_str,
                &base,
            ],
        )?;

        for rel in SHARED_SHORTCUT_PATHS {
            let target = root.join(rel);
            let link = work.join(rel);
            if link.exists() || link.is_symlink() {
                let _ = std::fs::remove_file(&link);
                let _ = std::fs::remove_dir_all(&link);
            }
            crate::git_changes::link_dir(&target, &link).map_err(|e| {
                format!("Could not link {} to {}: {e}", target.display(), link.display())
            })?;
        }

        let copy = BotCopy {
            thread: thread.to_string(),
            bot: bot.to_string(),
            root: root.clone(),
            work: work.clone(),
            start: Some(base.clone()),
            base,
            state: CopyState::Working,
            name: None,
            thread_dir: None,
        };
        save_state(data, &copy)?;
        Ok(copy)
    })();

    match res {
        Ok(copy) => Ok(copy),
        Err(err) => {
            cleanup_copy_artifacts(&root, data, thread, bot, &work);
            Err(err)
        }
    }
}

pub fn save_state(data: &Path, copy: &BotCopy) -> Result<(), String> {
    let copy_dir = data.join("bot-copies").join(&copy.thread).join(&copy.bot);
    std::fs::create_dir_all(&copy_dir)
        .map_err(|e| format!("Could not create copy directory: {e}"))?;
    let json_path = copy_dir.join("copy.json");
    let temp_json = copy_dir.join(format!("copy.json.tmp-{}", std::process::id()));
    let serialized = serde_json::to_string_pretty(copy)
        .map_err(|e| format!("Could not serialize copy state: {e}"))?;
    std::fs::write(&temp_json, serialized)
        .map_err(|e| format!("Could not write copy state: {e}"))?;
    std::fs::rename(&temp_json, &json_path)
        .map_err(|e| format!("Could not commit copy state: {e}"))?;
    Ok(())
}

pub fn load_copies(data: &Path) -> Vec<BotCopy> {
    let base_dir = data.join("bot-copies");
    let mut copies = Vec::new();
    let thread_entries = match std::fs::read_dir(&base_dir) {
        Ok(entries) => entries,
        Err(_) => return copies,
    };
    for thread_entry in thread_entries.flatten() {
        if !thread_entry.path().is_dir() {
            continue;
        }
        let bot_entries = match std::fs::read_dir(thread_entry.path()) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for bot_entry in bot_entries.flatten() {
            if !bot_entry.path().is_dir() {
                continue;
            }
            let json_path = bot_entry.path().join("copy.json");
            if let Ok(bytes) = std::fs::read(&json_path) {
                if let Ok(copy) = serde_json::from_slice::<BotCopy>(&bytes) {
                    copies.push(copy);
                }
            }
        }
    }
    copies
}

pub fn remove_copy(data: &Path, copy: &BotCopy) -> Result<(), String> {
    cleanup_copy_artifacts(&copy.root, data, &copy.thread, &copy.bot, &copy.work);
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FoldOutcome {
    Clean {
        files: Vec<String>,
        ignored_skipped: Vec<String>,
        /// The snapshot of the copy these files were read from.
        snapshot: String,
    },
    Conflicts {
        files: Vec<String>,
    },
    MainMoved,
    /// The copy lost files Deck gave it, so nothing was copied. `back_to` is the
    /// commit that brings them back; none once main was merged into the copy,
    /// because the starting commit lacks what came with that.
    LeftStart { back_to: Option<String> },
}

#[derive(Debug, Clone)]
struct DiffEntry {
    old_mode: String,
    new_mode: String,
    old_sha: String,
    new_sha: String,
    status: char,
    #[allow(dead_code)]
    path: String,
}

#[cfg(windows)]
fn check_windows_materialization<'a>(
    entries: impl IntoIterator<Item = (&'a String, &'a DiffEntry)>,
) -> Result<(), String> {
    // Git mode 120000 does not record whether a link targets a directory.
    // Refuse before any destination writes rather than create a broken Windows
    // file link, or remove an existing destination before discovering this.
    for (path, entry) in entries {
        if entry.new_mode == "120000"
            && !SHARED_SHORTCUT_PATHS.contains(&path.as_str())
            && !path.starts_with("node_modules/")
        {
            return Err(format!(
                "Git symlink materialization is not supported on Windows: {path}"
            ));
        }
    }
    Ok(())
}

fn diff_trees(project_data: &Path,
    repo: &Path,
    commit_a: &str,
    commit_b: &str,
) -> Result<std::collections::HashMap<String, DiffEntry>, String> {
    let mut map = std::collections::HashMap::new();
    let mut cmd = crate::project_process::git_command(project_data, repo)?;
    cmd.current_dir(repo);
    cmd.args(["diff-tree", "-r", "--raw", "--no-renames", "-z", commit_a, commit_b]);
    let out = bounded_git(&mut cmd, "diff-tree", 32 << 20)?;
    if !out.status.success() {
        return Err(format!(
            "git diff-tree failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let stdout = out.stdout;
    let mut i = 0;
    while i < stdout.len() {
        let next_null = match stdout[i..].iter().position(|&b| b == 0) {
            Some(pos) => i + pos,
            None => break,
        };
        let header_bytes = &stdout[i..next_null];
        i = next_null + 1;
        if header_bytes.is_empty() {
            continue;
        }
        let header_str = String::from_utf8_lossy(header_bytes);
        let header_str = header_str.trim();
        if !header_str.starts_with(':') {
            continue;
        }
        let path_null = match stdout[i..].iter().position(|&b| b == 0) {
            Some(pos) => i + pos,
            None => break,
        };
        let path_bytes = &stdout[i..path_null];
        i = path_null + 1;
        let path = String::from_utf8_lossy(path_bytes).to_string();

        let parts: Vec<&str> = header_str[1..].split_whitespace().collect();
        if parts.len() < 5 {
            continue;
        }
        let old_mode = parts[0].to_string();
        let new_mode = parts[1].to_string();
        let old_sha = parts[2].to_string();
        let new_sha = parts[3].to_string();
        let status = parts[4].chars().next().unwrap_or('M');

        map.insert(
            path.clone(),
            DiffEntry {
                old_mode,
                new_mode,
                old_sha,
                new_sha,
                status,
                path,
            },
        );
    }
    Ok(map)
}

fn get_blob(project_data: &Path, repo: &Path, sha: &str) -> Result<Vec<u8>, String> {
    if sha.chars().all(|c| c == '0') {
        return Ok(Vec::new());
    }
    let mut cmd = crate::project_process::git_command(project_data, repo)?;
    cmd.current_dir(repo);
    cmd.args(["cat-file", "-p", sha]);
    let out = bounded_git(&mut cmd, "cat-file", MAX_COPY_FILE)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "git cat-file failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

fn is_attributes(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| name.eq_ignore_ascii_case(".gitattributes"))
}

/// The `.gitattributes` files of `tree`, by path. Git ignores linked ones.
fn attribute_files(project_data: &Path, repo: &Path, tree: &str) -> Result<BTreeMap<String, String>, String> {
    let mut cmd = crate::project_process::git_command(project_data, repo)?;
    cmd.args(["ls-tree", "-r", "-z", "--full-tree", tree]);
    let out = bounded_git(&mut cmd, "ls-tree", 64 << 20)?;
    if !out.status.success() {
        return Err(format!("git ls-tree failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).split('\0').filter_map(|entry| {
        let (head, path) = entry.split_once('\t')?;
        let mut head = head.split(' ');
        let (mode, sha) = (head.next()?, head.nth(1)?);
        (mode.starts_with("100") && is_attributes(path)).then(|| (path.to_string(), sha.to_string()))
    }).collect())
}

/// The paths among `paths` that `.gitattributes` hands to a filter program,
/// such as Git LFS, as `check-attr`, already set up to run somewhere, sees it.
fn with_filter(mut check_attr: crate::project_process::ProjectCommand, paths: &[&str]) -> Result<HashSet<String>, String> {
    let input: Vec<u8> = paths.iter().flat_map(|path| path.bytes().chain([0])).collect();
    check_attr.args(["check-attr", "-z", "--stdin", "filter"]).input(&input);
    let out = bounded_git(&mut check_attr, "check-attr", 32 << 20)?;
    if !out.status.success() {
        return Err(format!("git check-attr failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
    Ok(fields.chunks_exact(3)
        .filter(|row| !matches!(row[2], b"unspecified" | b"unset" | b"set"))
        .map(|row| String::from_utf8_lossy(row[0]).into_owned())
        .collect())
}

/// Keep `bytes` as a blob, so that `Checkout::contents` can write them out.
fn store_blob(project_data: &Path, repo: &Path, bytes: &[u8]) -> Result<String, String> {
    let mut cmd = crate::project_process::git_command(project_data, repo)?;
    cmd.args(["hash-object", "-w", "--no-filters", "--stdin"]).input(bytes);
    let out = bounded_git(&mut cmd, "hash-object", 64 << 10)?;
    if !out.status.success() {
        return Err(format!("git hash-object failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Writes Git files the way a checkout would: with this computer's line endings
/// and the `.gitattributes` that will apply once the changes are in place. Those
/// files alone are laid out in a scratch folder Git runs in, so neither the
/// attributes still on disk nor an index can answer differently. Both questions,
/// "is this filtered?" and "what are its bytes?", are asked there, so a
/// project's filter program is never run.
struct Checkout<'a> {
    project_data: &'a Path,
    root: &'a Path,
    git_dir: PathBuf,
    scratch: PathBuf,
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

impl<'a> Checkout<'a> {
    fn new(project_data: &'a Path, root: &'a Path, attributes: &BTreeMap<String, String>) -> Result<Self, String> {
        let git_dir = PathBuf::from(run_git(project_data, root, &[], &["rev-parse", "--absolute-git-dir"])?);
        let scratch = git_dir.join(format!("apex-attributes-{}-{}", std::process::id(), SNAPSHOT_INDEX_SEQ.fetch_add(1, Ordering::Relaxed)));
        let failed = |e: std::io::Error| format!("Could not prepare the project's .gitattributes: {e}");
        std::fs::create_dir(&scratch).map_err(failed)?;
        let checkout = Self { project_data, root, git_dir, scratch };
        for (path, sha) in attributes {
            if path.split('/').any(|part| part == ".." || part.eq_ignore_ascii_case(".git")) {
                continue;
            }
            let file = checkout.scratch.join(path);
            let bytes = get_blob(project_data, root, sha)?;
            file.parent().map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&file, bytes))
                .map_err(failed)?;
        }
        Ok(checkout)
    }

    fn git(&self) -> Result<crate::project_process::ProjectCommand, String> {
        let spelled = |path: &Path| crate::assistant_git::external_path(path).as_os_str().to_owned();
        let mut git_dir = std::ffi::OsString::from("--git-dir=");
        git_dir.push(spelled(&self.git_dir));
        let mut no_index = self.scratch.clone().into_os_string();
        no_index.push("-no-index");
        let mut cmd = crate::project_process::git_command(self.project_data, self.root)?;
        cmd.env("GIT_INDEX_FILE", spelled(Path::new(&no_index)))
            .arg("-C").arg(spelled(&self.scratch)).arg(git_dir).arg("--work-tree=.");
        Ok(cmd)
    }

    fn filtered(&self, paths: &[&str]) -> Result<HashSet<String>, String> {
        with_filter(self.git()?, paths)
    }

    /// The bytes of blob `sha` as the file at `path`. A filtered file stays as
    /// Git stores it.
    fn contents(&self, path: &str, sha: &str) -> Result<Vec<u8>, String> {
        if !self.filtered(&[path])?.is_empty() {
            return get_blob(self.project_data, self.root, sha);
        }
        let mut cmd = self.git()?;
        cmd.args(["cat-file", "--filters", &format!("--path={path}"), sha]);
        // Added carriage returns can at most double a file.
        let out = bounded_git(&mut cmd, "cat-file", 2 * MAX_COPY_FILE)?;
        if !out.status.success() {
            return Err(format!("git cat-file failed: {}", String::from_utf8_lossy(&out.stderr)));
        }
        Ok(out.stdout)
    }

    /// Stop before writing anything when the agent changed a filtered file: Deck
    /// runs no filters, so it would put the wrong bytes there. `self` is the
    /// project as the agent leaves it; the main folder is it as it is now.
    fn refuse_filtered<'b>(&self, changed: impl IntoIterator<Item = (&'b String, &'b DiffEntry)>) -> Result<(), String> {
        let paths: Vec<&str> = changed.into_iter()
            .filter(|(path, entry)| entry.status != 'D' && entry.new_mode.starts_with("100")
                && !SHARED_SHORTCUT_PATHS.contains(&path.as_str()) && !path.starts_with("node_modules/"))
            .map(|(path, _)| path.as_str())
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        let mut filtered = self.filtered(&paths)?;
        filtered.extend(with_filter(crate::project_process::git_command(self.project_data, self.root)?, &paths)?);
        match filtered.into_iter().min() {
            Some(path) => Err(format!("{path} goes through this project's own Git filter (such as Git LFS), so copy it by hand")),
            None => Ok(()),
        }
    }
}

fn is_binary(bytes: &[u8]) -> bool {
    let check_len = bytes.len().min(8000);
    bytes[..check_len].contains(&0)
}

fn get_ignored_new_in_work(project_data: &Path, root: &Path, work: &Path) -> Result<Vec<String>, String> {
    let mut skipped = Vec::new();
    let mut command = crate::project_process::git_command(project_data, work)?;
    let data = std::fs::canonicalize(project_data).unwrap_or_else(|_| project_data.to_path_buf());
    if work.starts_with(&data) { command.writable(work); }
    command.current_dir(work).args(["status", "--ignored", "--porcelain", "-z"]);
    let Ok(out) = bounded_git(&mut command, "status", 16 << 20) else {
        return Ok(skipped);
    };
    let stdout = out.stdout;
    let mut i = 0;
    while i < stdout.len() {
        let next_null = match stdout[i..].iter().position(|&b| b == 0) {
            Some(pos) => i + pos,
            None => break,
        };
        let entry_bytes = &stdout[i..next_null];
        i = next_null + 1;
        if entry_bytes.len() < 3 {
            continue;
        }
        let prefix = &entry_bytes[..3];
        if prefix == b"!! " {
            let rel_bytes = &entry_bytes[3..];
            let rel = String::from_utf8_lossy(rel_bytes);
            let rel = rel.trim_end_matches('/');
            if SHARED_SHORTCUT_PATHS.contains(&rel) || rel.starts_with("node_modules") {
                continue;
            }
            if !root.join(rel).exists() {
                skipped.push(rel.to_string());
            }
        }
    }
    skipped.sort();
    skipped.dedup();
    Ok(skipped)
}

fn check_unresolved_markers(work: &Path, files_to_check: &[String]) -> Vec<String> {
    let mut still_conflicted = Vec::new();
    for f in files_to_check {
        let target = work.join(f);
        if let Ok(bytes) = std::fs::read(&target) {
            let s = String::from_utf8_lossy(&bytes);
            let has_marker = s.lines().any(|line| {
                line.starts_with("<<<<<<< ")
                    || line.starts_with("=======")
                    || line.starts_with(">>>>>>> ")
            });
            if has_marker {
                still_conflicted.push(f.clone());
            }
        }
    }
    still_conflicted.sort();
    still_conflicted.dedup();
    still_conflicted
}

const LEFT_START: &str = "its copy no longer builds on the files Deck gave it, as after switching branches or a rebase, and copying that back could undo work in the main folder";

/// What changes when Git switches or rewrites the checkout at `work`; `None`
/// while Git is doing so. Git holds the index lock while it replaces files and
/// moves HEAD last, so HEAD alone would still look right halfway through.
fn checkout_stamp(git_dir: &Path) -> Option<impl PartialEq> {
    if std::fs::symlink_metadata(git_dir.join("index.lock")).is_ok() {
        return None;
    }
    let index = std::fs::metadata(git_dir.join("index")).ok().map(|m| (m.len(), m.modified().ok()));
    let moves = std::fs::metadata(git_dir.join("logs/HEAD")).ok().map(|m| m.len());
    Some((std::fs::read(git_dir.join("HEAD")).ok(), index, moves))
}

fn copy_git_dir(project_data: &Path, copy: &BotCopy) -> Result<PathBuf, String> {
    run_git(project_data, &copy.work, &[], &["rev-parse", "--absolute-git-dir"]).map(PathBuf::from)
}

/// The snapshot the copy was made from. Older copies didn't save it, but it is
/// the first commit in their own log.
fn start_of(git_dir: &Path, copy: &BotCopy) -> String {
    copy.start.clone().unwrap_or_else(|| {
        std::fs::read_to_string(git_dir.join("logs/HEAD")).ok()
            .and_then(|log| log.split_whitespace().nth(1).filter(|id| id.len() >= 40).map(str::to_string))
            .unwrap_or_else(|| copy.base.clone())
    })
}

/// Whether the copy's index is another line of history while its HEAD is not:
/// Git writes the files and the index of a branch before it moves HEAD, and a
/// switch that stops in between leaves exactly that.
fn half_switched(project_data: &Path, git_dir: &Path, work: &Path, base: &str, start: &str) -> Result<bool, String> {
    if std::fs::symlink_metadata(git_dir.join("index")).is_err() {
        return Ok(false);
    }
    let index = git_dir.join(format!("apex-copy-index-{}-{}", std::process::id(), SNAPSHOT_INDEX_SEQ.fetch_add(1, Ordering::Relaxed)));
    let _guard = TempIndexGuard(index.clone());
    std::fs::copy(git_dir.join("index"), &index).map_err(|e| format!("Could not read its copy's index: {e}"))?;
    // Fails for an unfinished merge, which no switch leaves behind.
    let Ok(tree) = run_git(project_data, work, &[("GIT_INDEX_FILE", index.as_os_str())], &["write-tree"]) else {
        return Ok(false);
    };
    for expected in ["HEAD", base] {
        if run_git(project_data, work, &[], &["rev-parse", "--verify", &format!("{expected}^{{tree}}")])? == tree {
            return Ok(false);
        }
    }
    let log = run_git(project_data, work, &[], &["log", "--exclude=refs/apex-copies/*", "--all", "--reflog", "--max-count=100000", "--format=%T %H"])?;
    let same: Vec<&str> = log.lines().filter_map(|line| line.strip_prefix(&tree)).map(str::trim).collect();
    for commit in &same {
        // The agent may have staged what it already committed on top of its start.
        if run_git(project_data, work, &[], &["rev-list", "--max-count=1", start, "--not", commit])?.is_empty() {
            return Ok(false);
        }
    }
    Ok(!same.is_empty())
}

/// Snapshot the copy for a fold; `None` when it left its starting snapshot.
///
/// A fold reads every file missing from the copy as one the agent deleted.
/// That only holds while the copy still builds on the snapshot it started from:
/// on another branch, the person's uncommitted files are missing because that
/// branch never had them. The answer is about the very files returned, so a
/// switch made meanwhile can't slip in between a check and the snapshot.
fn snapshot_copy(project_data: &Path, copy: &BotCopy, git_dir: &Path, base: &str, start: &str) -> Result<Option<String>, String> {
    let work = &copy.work;
    let mut tries = 0;
    let (snapshot, switching) = loop {
        if let Some(before) = checkout_stamp(git_dir) {
            let snapshot = snapshot_tree(project_data, work)?;
            let switching = half_switched(project_data, git_dir, work, base, start)?;
            if checkout_stamp(git_dir).is_some_and(|after| after == before) {
                break (snapshot, switching);
            }
        }
        tries += 1;
        if tries == 10 {
            return Err("Git is still changing its copy".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    // The snapshot's parent is the copy's HEAD. Git names the start only when
    // the snapshot does not contain it.
    let left = run_git(project_data, work, &[], &["rev-list", "--max-count=1", start, "--not", &snapshot])?;
    Ok((left.is_empty() && !switching).then_some(snapshot))
}

/// How a path looks on disk, to notice that someone changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Look {
    Missing,
    File { len: u64, hash: u64, mode: u32 },
    Link(PathBuf),
    Folder,
    Other,
}

fn metadata_of(path: &Path) -> Result<Option<std::fs::Metadata>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(format!("Cannot inspect {}: {e}", path.display())),
    }
}

fn look(path: &Path) -> Result<Look, String> {
    use std::hash::Hasher;
    use std::io::Read;
    let Some(meta) = metadata_of(path)? else { return Ok(Look::Missing) };
    let unreadable = |e: std::io::Error| format!("Could not read {}: {e}", path.display());
    if meta.file_type().is_symlink() {
        return std::fs::read_link(path).map(Look::Link).map_err(unreadable);
    }
    if meta.is_dir() {
        return Ok(Look::Folder);
    }
    if !meta.is_file() {
        return Ok(Look::Other);
    }
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut buffer = vec![0; 64 << 10];
    loop {
        match file.read(&mut buffer).map_err(unreadable)? {
            0 => break,
            n => hasher.write(&buffer[..n]),
        }
    }
    #[cfg(unix)]
    let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
    #[cfg(not(unix))]
    let mode = u32::from(meta.permissions().readonly());
    Ok(Look::File { len: meta.len(), hash: hasher.finish(), mode })
}

/// The folders above a Git path, outermost first.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

/// `look` that never reads through a link or a file standing where a folder was.
fn look_in(dir: &Path, path: &str) -> Result<Look, String> {
    for parent in parents(path) {
        if !metadata_of(&dir.join(parent))?.is_some_and(|m| m.is_dir()) {
            return Ok(Look::Missing);
        }
    }
    look(&dir.join(path))
}

/// `path` as the disk spells it, which differs where the disk ignores capitals.
fn real_path(dir: &Path, path: &str) -> String {
    let mut real: Vec<String> = Vec::new();
    let mut folder = dir.to_path_buf();
    for name in path.split('/') {
        let names: Vec<String> = std::fs::read_dir(&folder)
            .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        let found = names.iter().find(|n| *n == name)
            .or_else(|| names.iter().find(|n| n.to_lowercase() == name.to_lowercase()))
            .map_or(name, String::as_str)
            .to_string();
        folder.push(&found);
        real.push(found);
    }
    real.join("/")
}

/// Whether a file stands where `path` needs a folder, or a folder where it
/// needs a file.
fn in_the_way(dir: &Path, path: &str) -> Result<bool, String> {
    for parent in parents(path) {
        if metadata_of(&dir.join(parent))?.is_some_and(|m| !m.is_dir()) {
            return Ok(true);
        }
    }
    Ok(metadata_of(&dir.join(path))?.is_some_and(|m| m.is_dir()))
}

/// Copy a file to a name that must be free, with its permissions and time.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut target = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let copied = (|| {
        std::io::copy(&mut source, &mut target)?;
        let meta = source.metadata()?;
        let _ = target.set_modified(meta.modified()?);
        target.set_permissions(meta.permissions())
    })();
    if copied.is_err() {
        drop(target);
        let _ = std::fs::remove_file(to);
    }
    copied
}

/// Give `to` the file or link at `from`, never over anything already there.
fn place(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(from)?.file_type().is_symlink() {
        return file_symlink(&std::fs::read_link(from)?, to);
    }
    match std::fs::hard_link(from, to) {
        // Another drive, or a disk without hard links.
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => copy_new(from, to),
        linked => linked,
    }
}

/// Move to a free name, which may be on another drive.
fn move_aside(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            place(from, to)?;
            std::fs::remove_file(from).inspect_err(|_| {
                let _ = std::fs::remove_file(to);
            })
        }
        moved => moved,
    }
}

#[cfg(test)]
type StepHook = Box<dyn FnMut(&str) -> Result<(), String>>;
#[cfg(test)]
thread_local!(static BEFORE_STEP: std::cell::RefCell<Option<StepHook>> = Default::default());

/// Tests stop or edit files here, between the checks and each change.
fn before_step(_path: &str) -> Result<(), String> {
    #[cfg(test)]
    BEFORE_STEP.with(|hook| hook.borrow_mut().as_mut().map_or(Ok(()), |hook| hook(_path)))?;
    Ok(())
}

struct Change {
    /// The prepared file; none for a removal.
    new: Option<PathBuf>,
    adds: bool,
    old_mode: String,
    saw: Look,
    in_place: bool,
}

enum Step {
    MovedAside(String),
    Placed(String, Look),
    MadeFolder(String),
    RemovedFolder(String, std::fs::Permissions),
}

/// Changes to the files of `dir` that all happen or are all undone. New files
/// are prepared, and originals set aside, in a folder inside the project's Git
/// folder, which is deleted only once nothing in it is needed.
struct Swap<'a> {
    project_data: &'a Path,
    root: &'a Path,
    dir: &'a Path,
    folder: Option<PathBuf>,
    changes: std::collections::BTreeMap<String, Change>,
    done: Vec<Step>,
    keep: bool,
}

impl Drop for Swap<'_> {
    fn drop(&mut self) {
        if let Some(folder) = self.folder.as_ref().filter(|_| !self.keep) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

impl<'a> Swap<'a> {
    fn new(project_data: &'a Path, root: &'a Path, dir: &'a Path) -> Self {
        Self { project_data, root, dir, folder: None, changes: Default::default(), done: Vec::new(), keep: false }
    }

    fn folder(&mut self) -> Result<PathBuf, String> {
        if let Some(folder) = &self.folder {
            return Ok(folder.clone());
        }
        let git_dir = PathBuf::from(run_git(self.project_data, self.root, &[], &["rev-parse", "--absolute-git-dir"])?);
        let failed = |e: std::io::Error| format!("Could not make a folder to prepare files in: {e}");
        let folder = loop {
            let folder = git_dir.join(format!("apex-swap-{}-{}", std::process::id(), SNAPSHOT_INDEX_SEQ.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&folder) {
                Ok(()) => break folder,
                // Originals an earlier run kept are never reused.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(failed(e)),
            }
        };
        self.folder = Some(folder.clone());
        std::fs::create_dir(folder.join("new")).map_err(failed)?;
        std::fs::create_dir(folder.join("old")).map_err(failed)?;
        Ok(folder)
    }

    fn add(&mut self, path: &str, new: Option<PathBuf>, adds: bool, old_mode: &str) {
        let change = Change { new, adds, old_mode: old_mode.to_string(), saw: Look::Missing, in_place: false };
        self.changes.insert(path.to_string(), change);
    }

    fn prepared(&mut self) -> Result<PathBuf, String> {
        Ok(self.folder()?.join("new").join(self.changes.len().to_string()))
    }

    /// Take `entry`'s new side for `path`, or its removal.
    fn put_entry(&mut self, path: &str, entry: &DiffEntry, checkout: &Checkout) -> Result<(), String> {
        if entry.status == 'D' {
            self.add(path, None, false, &entry.old_mode);
            return Ok(());
        }
        // A link's target has no line endings to change.
        let bytes = if entry.new_mode == "120000" {
            get_blob(self.project_data, self.root, &entry.new_sha)?
        } else {
            checkout.contents(path, &entry.new_sha)?
        };
        let staged = self.prepared()?;
        let failed = |e: std::io::Error| format!("Could not prepare {path}: {e}");
        if entry.new_mode == "120000" {
            let target = String::from_utf8(bytes).map_err(|e| format!("Invalid utf-8 in symlink {path}: {e}"))?;
            file_symlink(Path::new(&target), &staged).map_err(failed)?;
        } else {
            std::fs::write(&staged, bytes).map_err(failed)?;
            #[cfg(unix)]
            if entry.new_mode == "100755" {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(failed)?;
            }
        }
        self.add(path, Some(staged), entry.status == 'A', &entry.old_mode);
        Ok(())
    }

    /// New contents for the file at `path`, keeping its permissions.
    fn rewrite(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let staged = self.prepared()?;
        std::fs::write(&staged, bytes)
            .and_then(|()| std::fs::set_permissions(&staged, std::fs::metadata(self.dir.join(path))?.permissions()))
            .map_err(|e| format!("Could not prepare {path}: {e}"))?;
        self.add(path, Some(staged), false, "100644");
        Ok(())
    }

    /// Make every change, or none. `false`, with nothing changed, when
    /// `unchanged` says the files moved on since the changes were worked out.
    fn run(mut self, unchanged: impl FnOnce() -> Result<bool, String>) -> Result<bool, String> {
        for (path, change) in &mut self.changes {
            change.saw = look_in(self.dir, path)?;
        }
        if !unchanged()? {
            return Ok(false);
        }
        self.check_the_way()?;
        self.keep = true;
        let Err(cause) = self.apply() else {
            self.keep = false;
            return Ok(true);
        };
        if self.undo() {
            self.keep = false;
            return Err(cause);
        }
        // Only the originals stay: a prepared file is a hard link to the one
        // placed from it, which may still be in the working files.
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder.join("new"));
        }
        let originals = self.folder.as_deref().unwrap_or(self.dir).join("old");
        Err(format!(
            "{cause}. Deck couldn't put everything back; your original files are in {}",
            crate::assistant_git::external_path(&originals).display()
        ))
    }

    /// Refuse, before anything changes, what these changes would have to
    /// destroy or write through.
    fn check_the_way(&mut self) -> Result<(), String> {
        let dir = self.dir;
        let removed: HashSet<String> = self.changes.iter().filter(|(_, c)| c.new.is_none()).map(|(p, _)| p.clone()).collect();
        let goes = |path: &str| removed.contains(path) || removed.contains(&real_path(dir, path));
        let unexpected = |path: &str| format!("{path}: an ignored or unexpected file is in the way");
        'changes: for (path, change) in &mut self.changes {
            for parent in parents(path) {
                let Some(meta) = metadata_of(&dir.join(parent))? else { continue 'changes };
                if meta.is_dir() {
                    continue;
                }
                let link = meta.file_type().is_symlink();
                // A removal below a file has nothing left to remove.
                if goes(parent) || (!link && change.new.is_none()) {
                    continue 'changes;
                }
                return Err(if link { format!("{parent}: a folder link is in the way") } else { unexpected(parent) });
            }
            let Some(new) = &change.new else { continue };
            let Some(meta) = metadata_of(&dir.join(path))? else { continue };
            if meta.is_dir() {
                let mut folders = vec![real_path(dir, path)];
                while let Some(folder) = folders.pop() {
                    let failed = |e: std::io::Error| format!("Could not read folder {folder}: {e}");
                    for entry in std::fs::read_dir(dir.join(&folder)).map_err(failed)? {
                        let entry = entry.map_err(failed)?;
                        let inside = format!("{folder}/{}", entry.file_name().to_string_lossy());
                        if entry.file_type().map_err(failed)?.is_dir() {
                            folders.push(inside);
                        } else if !removed.contains(&inside) {
                            return Err(unexpected(&inside));
                        }
                    }
                }
                continue;
            }
            if goes(path) {
                continue;
            }
            if change.adds {
                // Already what it should be: there is nothing to replace.
                change.in_place = match (&change.saw, look(new)?) {
                    (Look::File { len, hash, .. }, Look::File { len: new_len, hash: new_hash, .. }) => (*len, *hash) == (new_len, new_hash),
                    (saw, new) => *saw == new,
                };
                if !change.in_place {
                    return Err(unexpected(path));
                }
            } else if meta.file_type().is_symlink() && change.old_mode != "120000" {
                return Err(format!("{path}: a link is in the way"));
            }
        }
        Ok(())
    }

    fn apply(&mut self) -> Result<(), String> {
        let changes = std::mem::take(&mut self.changes);
        let changed = |path: &str| format!("{path} changed while Deck was copying");
        let mut removals: Vec<_> = changes.iter().filter(|(_, c)| c.new.is_none()).collect();
        removals.sort_by_key(|(path, _)| std::cmp::Reverse(path.matches('/').count()));
        // Folders the removals may have emptied, by their name without capitals.
        let mut emptied = HashMap::new();
        for (path, change) in removals {
            before_step(path)?;
            if look_in(self.dir, path)? != change.saw {
                return Err(changed(path));
            }
            if matches!(change.saw, Look::File { .. } | Look::Link(_)) {
                self.set_aside(path, &change.saw)?;
                emptied.extend(parents(path).map(|parent| (parent.to_lowercase(), parent.to_string())));
            }
        }
        for (path, change) in &changes {
            let Some(new) = change.new.as_ref().filter(|_| !change.in_place) else { continue };
            before_step(path)?;
            for parent in parents(path) {
                let folder = self.dir.join(parent);
                if let Some(meta) = metadata_of(&folder)? {
                    if !meta.is_dir() {
                        return Err(changed(parent));
                    }
                    // A folder renamed only in its capitals is made again,
                    // unless it holds anything the removals did not empty.
                    let Some(old) = emptied.get(&parent.to_lowercase()).filter(|old| *old != parent) else { continue };
                    if real_path(self.dir, parent) != *old || !self.holds_only(old, &emptied)? {
                        continue;
                    }
                    self.remove_empty(old)?;
                }
                std::fs::create_dir(&folder).map_err(|e| format!("Could not create folder {parent}: {e}"))?;
                self.done.push(Step::MadeFolder(parent.to_string()));
            }
            let target = self.dir.join(path);
            if metadata_of(&target)?.is_some_and(|m| m.is_dir()) {
                let real = real_path(self.dir, path);
                self.remove_empty(&real)?;
            }
            let expected = match change.saw {
                Look::File { .. } | Look::Link(_) if !change.adds => change.saw.clone(),
                _ => Look::Missing,
            };
            if look(&target)? != expected {
                return Err(changed(path));
            }
            if expected != Look::Missing {
                self.set_aside(path, &expected)?;
            }
            let placed = look(new)?;
            place(new, &target).map_err(|e| format!("Could not write {path}: {e}"))?;
            self.done.push(Step::Placed(path.clone(), placed));
        }
        Ok(())
    }

    fn set_aside(&mut self, path: &str, saw: &Look) -> Result<(), String> {
        let aside = self.folder()?.join("old").join(path);
        let failed = |e: std::io::Error| format!("Could not move {path} aside: {e}");
        if let Some(parent) = aside.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        move_aside(&self.dir.join(path), &aside).map_err(failed)?;
        self.done.push(Step::MovedAside(path.to_string()));
        // An edit made just before the move came along with the file.
        if look(&aside)? != *saw {
            return Err(format!("{path} changed while Deck was copying"));
        }
        Ok(())
    }

    /// Whether all that is in the folder at `path` is folders in `emptied`.
    fn holds_only(&self, path: &str, emptied: &HashMap<String, String>) -> Result<bool, String> {
        let failed = |e: std::io::Error| format!("Could not read folder {path}: {e}");
        for entry in std::fs::read_dir(self.dir.join(path)).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let inside = format!("{path}/{}", entry.file_name().to_string_lossy());
            if !entry.file_type().map_err(failed)?.is_dir()
                || !emptied.contains_key(&inside.to_lowercase())
                || !self.holds_only(&inside, emptied)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Remove a folder that holds nothing but empty folders.
    fn remove_empty(&mut self, path: &str) -> Result<(), String> {
        let folder = self.dir.join(path);
        let failed = |e: std::io::Error| format!("Could not remove folder {path}: {e}");
        let permissions = std::fs::symlink_metadata(&folder).map_err(failed)?.permissions();
        for entry in std::fs::read_dir(&folder).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            if entry.file_type().map_err(failed)?.is_dir() {
                self.remove_empty(&format!("{path}/{}", entry.file_name().to_string_lossy()))?;
            }
        }
        std::fs::remove_dir(&folder).map_err(failed)?;
        self.done.push(Step::RemovedFolder(path.to_string(), permissions));
        Ok(())
    }

    /// Undo in reverse, never over a newer edit. `false` when something could
    /// not be put back.
    fn undo(&mut self) -> bool {
        let mut complete = true;
        while let Some(step) = self.done.pop() {
            complete &= match step {
                Step::Placed(path, placed) => match look_in(self.dir, &path) {
                    Ok(now) if now == placed => std::fs::remove_file(self.dir.join(&path)).is_ok(),
                    now => now == Ok(Look::Missing),
                },
                Step::MovedAside(path) => self.put_back(&path),
                Step::MadeFolder(path) => {
                    // One that has since gained files stays.
                    let _ = std::fs::remove_dir(self.dir.join(path));
                    true
                }
                Step::RemovedFolder(path, permissions) => {
                    let folder = self.dir.join(path);
                    match std::fs::create_dir(&folder) {
                        Ok(()) => std::fs::set_permissions(&folder, permissions).is_ok(),
                        Err(_) => std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()),
                    }
                }
            };
        }
        complete
    }

    fn put_back(&self, path: &str) -> bool {
        let Some(folder) = &self.folder else { return false };
        let (aside, target) = (folder.join("old").join(path), self.dir.join(path));
        let real_parents = parents(path).all(|p| std::fs::symlink_metadata(self.dir.join(p)).is_ok_and(|m| m.is_dir()));
        if !real_parents || !matches!(look(&target), Ok(Look::Missing)) {
            return false;
        }
        // A link is moved whole: not every system can make it again.
        if std::fs::symlink_metadata(&aside).is_ok_and(|m| m.file_type().is_symlink()) {
            return move_aside(&aside, &target).is_ok();
        }
        let back = place(&aside, &target).is_ok();
        if back {
            let _ = std::fs::remove_file(&aside);
        }
        back
    }
}

/// Remember the copy as merged while the project check runs in it.
fn begin_check(project_data: &Path, copy: &BotCopy, snapshot: &str) -> Result<(), String> {
    let checking = format!("refs/apex-copies/{}/{}/checking", copy.thread, copy.bot);
    run_git(project_data, &copy.root, &[], &["update-ref", &checking, snapshot]).map(|_| ())
}

/// Put back what the project check changed in the copy: a check may clean or
/// rewrite files, and none of that is the agent's work. Also finishes a check
/// that Deck was closed during; without one there is nothing to do.
fn end_check(project_data: &Path, copy: &BotCopy) -> Result<(), String> {
    let checking = format!("refs/apex-copies/{}/{}/checking", copy.thread, copy.bot);
    let snapshot = run_git(project_data, &copy.root, &[], &["for-each-ref", "--format=%(objectname)", &checking])?;
    if snapshot.is_empty() {
        return Ok(());
    }
    let now = snapshot_tree(project_data, &copy.work)?;
    let changed = diff_trees(project_data, &copy.root, &now, &snapshot)?;
    #[cfg(windows)]
    check_windows_materialization(&changed)?;
    let checkout = Checkout::new(project_data, &copy.root, &attribute_files(project_data, &copy.root, &snapshot)?)?;
    let mut swap = Swap::new(project_data, &copy.root, &copy.work);
    for (path, entry) in &changed {
        if SHARED_SHORTCUT_PATHS.contains(&path.as_str()) || path.starts_with("node_modules/")
            || entry.old_mode == "160000" || entry.new_mode == "160000" {
            continue;
        }
        swap.put_entry(path, entry, &checkout)?;
    }
    swap.run(|| Ok(true))?;
    run_git(project_data, &copy.root, &[], &["update-ref", "-d", &checking]).map(|_| ())
}

/// The ref Git keeps a copy's base in; `BotCopy::base` is the saved record of it.
pub(crate) fn base_ref(copy: &BotCopy) -> String {
    format!("refs/apex-copies/{}/{}/base", copy.thread, copy.bot)
}

pub fn merge_main_into_copy(project_data: &Path, copy: &BotCopy) -> Result<FoldOutcome, String> {
    merge_and_record(project_data, &mut copy.clone())
}

/// `merge_main_into_copy`, leaving in `copy` the record as it is now saved,
/// whatever the outcome: a later save of an older one would put the base back.
fn merge_and_record(project_data: &Path, copy: &mut BotCopy) -> Result<FoldOutcome, String> {
    let root = verify_git_repo(project_data, &copy.root)?;
    let work = &copy.work.clone();
    let base_ref = base_ref(copy);
    let base = match run_git(project_data, &root, &[], &["rev-parse", "--verify", &base_ref]) {
        Ok(s) => s,
        Err(_) => copy.base.clone(),
    };

    let mut files_to_check: Vec<String> = Vec::new();
    if let CopyState::Reconciling { files: ref cf, .. } = copy.state {
        files_to_check.extend(cf.clone());
    }

    end_check(project_data, copy)?;
    let git_dir = copy_git_dir(project_data, copy)?;
    let start = start_of(&git_dir, copy);
    // A record an earlier Deck saved over a merge has the base from before it.
    if copy.base != base {
        copy.base = base.clone();
        save_state(project_data, copy)?;
    }
    let left_start = || FoldOutcome::LeftStart { back_to: (base == start).then(|| start.clone()) };

    let m_commit = snapshot_tree(project_data, &root)?;
    let Some(c_commit) = snapshot_copy(project_data, copy, &git_dir, &base, &start)? else {
        return Ok(left_start());
    };

    let diff_m = diff_trees(project_data, &root, &base, &m_commit)?;
    let diff_c = diff_trees(project_data, &root, &base, &c_commit)?;

    // Main's changes were merged into the copy without a commit there, so going
    // back to the start drops them, and they would look undone by the agent.
    if base != start {
        let undone = diff_trees(project_data, &root, &base, &start)?;
        if diff_c.iter().any(|(path, c)| {
            let same = |other: Option<&DiffEntry>| other.is_some_and(|o| o.new_sha == c.new_sha && o.new_mode == c.new_mode);
            same(undone.get(path)) && !same(diff_m.get(path))
        }) {
            return Ok(left_start());
        }
    }

    // The copy as the agent left it, whose attributes main's changes go on top of.
    let mut attributes = attribute_files(project_data, &root, &c_commit)?;
    // What main already has the same way is not written anywhere.
    Checkout::new(project_data, &root, &attributes)?.refuse_filtered(diff_c.iter().filter(|(path, c)| {
        !diff_m.get(*path).is_some_and(|m| m.new_sha == c.new_sha && m.new_mode == c.new_mode)
    }))?;

    if diff_m.is_empty() {
        let diff_after = diff_trees(project_data, &root, &m_commit, &c_commit)?;
        let mut files: Vec<String> = diff_after
            .into_keys()
            .filter(|f| !SHARED_SHORTCUT_PATHS.contains(&f.as_str()) && !f.starts_with("node_modules/"))
            .collect();
        files.sort();
        files.dedup();

        let still_conflicted = check_unresolved_markers(work, &files_to_check);
        if !still_conflicted.is_empty() {
            return Ok(FoldOutcome::Conflicts { files: still_conflicted });
        }

        return Ok(FoldOutcome::Clean {
            files,
            ignored_skipped: get_ignored_new_in_work(project_data, &root, work)?,
            snapshot: c_commit,
        });
    }

    #[cfg(windows)]
    check_windows_materialization(diff_m.iter().filter(|(path, _)| !diff_c.contains_key(*path)))?;

    let mut all_paths: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for p in diff_m.keys() {
        all_paths.insert(p.clone());
    }
    for p in diff_c.keys() {
        all_paths.insert(p.clone());
    }

    let mut conflicts = Vec::new();
    let mut swap = Swap::new(project_data, &root, work);
    // Nothing is written until every `.gitattributes` change is known.
    let mut taken = Vec::new();
    let mut merged = Vec::new();
    for (path, m) in diff_m.iter().filter(|(path, _)| is_attributes(path) && !diff_c.contains_key(*path)) {
        if m.status != 'D' && m.new_mode.starts_with("100") {
            attributes.insert(path.clone(), m.new_sha.clone());
        } else {
            attributes.remove(path);
        }
    }

    for path in &all_paths {
        if SHARED_SHORTCUT_PATHS.contains(&path.as_str()) || path.starts_with("node_modules/") {
            continue;
        }
        let m_opt = diff_m.get(path);
        let c_opt = diff_c.get(path);

        if let (Some(m), None) = (m_opt, c_opt) {
            if m.old_mode == "160000" || m.new_mode == "160000" {
                continue;
            }
            taken.push((path, m));
        } else if let (None, Some(_c)) = (m_opt, c_opt) {
            continue;
        } else if let (Some(m), Some(c)) = (m_opt, c_opt) {
            if m.old_mode == "160000"
                || m.new_mode == "160000"
                || c.old_mode == "160000"
                || c.new_mode == "160000"
            {
                continue;
            }
            if m.new_sha == c.new_sha && m.new_mode == c.new_mode {
                continue;
            }
            if m.status == 'D' || c.status == 'D' {
                // There is no text to clash over when the copy made a folder
                // of main's file, or a file of its folder.
                if m.status != 'D' && in_the_way(work, path)? {
                    return Err(format!("{path}: main's changes need a file or folder where the copy has the other"));
                }
                conflicts.push(path.clone());
                continue;
            }
            // Links and file-type changes never go through a text merge: writing
            // the merged text would follow the link and overwrite its target.
            if [c.old_mode.as_str(), c.new_mode.as_str(), m.new_mode.as_str()]
                .iter()
                .any(|mode| !mode.starts_with("100"))
            {
                conflicts.push(path.clone());
                continue;
            }

            let c_bytes = get_blob(project_data, &root, &c.new_sha)?;
            let m_bytes = get_blob(project_data, &root, &m.new_sha)?;
            let base_bytes = get_blob(project_data, &root, &c.old_sha)?;

            if is_binary(&c_bytes) || is_binary(&m_bytes) || is_binary(&base_bytes) {
                conflicts.push(path.clone());
                continue;
            }

            let temp_dir = std::env::temp_dir().join(format!(
                "apex-merge-{}-{}",
                std::process::id(),
                SNAPSHOT_INDEX_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::create_dir_all(&temp_dir);
            let c_file = temp_dir.join("c");
            let base_file = temp_dir.join("base");
            let m_file = temp_dir.join("m");
            std::fs::write(&c_file, &c_bytes)
                .map_err(|e| format!("Could not write temp c: {e}"))?;
            std::fs::write(&base_file, &base_bytes)
                .map_err(|e| format!("Could not write temp base: {e}"))?;
            std::fs::write(&m_file, &m_bytes)
                .map_err(|e| format!("Could not write temp m: {e}"))?;

            // The three sides sit in the host's temp folder, which the Linux
            // jail replaces with its own unless it is handed this one.
            let mut merge = crate::project_process::git_command(project_data, &root)?;
            merge.readable(&temp_dir)
                .args(["merge-file", "-p", "-L", "copy", "-L", "base", "-L", "main"])
                .arg(&c_file)
                .arg(&base_file)
                .arg(&m_file);
            let res = bounded_git(&mut merge, "merge-file", MAX_COPY_FILE);
            let _ = std::fs::remove_dir_all(&temp_dir);
            let res = res?;

            let target = work.join(path);
            if target.is_symlink() {
                conflicts.push(path.clone());
                continue;
            }
            if res.status.code() != Some(0) {
                conflicts.push(path.clone());
            } else if is_attributes(path) {
                attributes.insert(path.clone(), store_blob(project_data, &root, &res.stdout)?);
            }
            merged.push((path, res.stdout));
        }
    }

    let checkout = Checkout::new(project_data, &root, &attributes)?;
    for (path, entry) in taken {
        swap.put_entry(path, entry, &checkout)?;
    }
    for (path, bytes) in merged {
        let sha = store_blob(project_data, &root, &bytes)?;
        swap.rewrite(path, &checkout.contents(path, &sha)?)?;
    }
    drop(checkout);

    swap.run(|| Ok(true))?;

    // Update base ref to M: work has now received M's changes (cleanly or with conflict markers)
    run_git(project_data, &root, &[], &["update-ref", &base_ref, &m_commit])?;

    copy.base = m_commit.clone();
    save_state(project_data, copy)?;

    if !conflicts.is_empty() {
        conflicts.sort();
        conflicts.dedup();
        return Ok(FoldOutcome::Conflicts { files: conflicts });
    }

    let Some(c_prime) = snapshot_copy(project_data, copy, &git_dir, &m_commit, &start)? else {
        return Ok(FoldOutcome::LeftStart { back_to: None });
    };
    let diff_after = diff_trees(project_data, &root, &m_commit, &c_prime)?;
    let mut files: Vec<String> = diff_after
        .keys()
        .filter(|p| !SHARED_SHORTCUT_PATHS.contains(&p.as_str()) && !p.starts_with("node_modules/"))
        .cloned()
        .collect();
    files.sort();

    let still_conflicted = check_unresolved_markers(work, &files_to_check);
    if !still_conflicted.is_empty() {
        return Ok(FoldOutcome::Conflicts { files: still_conflicted });
    }

    let ignored_skipped = get_ignored_new_in_work(project_data, &root, work)?;

    Ok(FoldOutcome::Clean {
        files,
        ignored_skipped,
        snapshot: c_prime,
    })
}

/// `snapshot` is the copy as the merge left it. The project check runs in the
/// copy after that, and what it removes or rewrites there is not the agent's
/// work, so the copy's folder is not read again.
pub fn apply_copy_to_main(project_data: &Path, copy: &BotCopy, snapshot: &str) -> Result<FoldOutcome, String> {
    let root = verify_git_repo(project_data, &copy.root)?;
    let work = &copy.work;

    let base_ref = format!("refs/apex-copies/{}/{}/base", copy.thread, copy.bot);
    let expected_tree = run_git(project_data,
        &root,
        &[],
        &["rev-parse", "--verify", &format!("{base_ref}^{{tree}}")],
    )?;
    let base = run_git(project_data, &root, &[], &["rev-parse", "--verify", &base_ref])?;
    let diff = diff_trees(project_data, &root, &base, snapshot)?;

    #[cfg(windows)]
    check_windows_materialization(&diff)?;

    let checkout = Checkout::new(project_data, &root, &attribute_files(project_data, &root, snapshot)?)?;
    checkout.refuse_filtered(&diff)?;

    let mut files = Vec::new();
    let mut swap = Swap::new(project_data, &root, &root);

    for (path, entry) in &diff {
        if SHARED_SHORTCUT_PATHS.contains(&path.as_str()) || path.starts_with("node_modules/") {
            continue;
        }
        if entry.old_mode == "160000" || entry.new_mode == "160000" {
            continue;
        }
        swap.put_entry(path, entry, &checkout)?;
        files.push(path.clone());
    }
    drop(checkout);

    if !swap.run(|| Ok(snapshot_tree_id(project_data, &root)? == expected_tree))? {
        return Ok(FoldOutcome::MainMoved);
    }

    files.sort();
    files.dedup();
    let ignored_skipped = get_ignored_new_in_work(project_data, &root, work)?;

    Ok(FoldOutcome::Clean {
        files,
        ignored_skipped,
        snapshot: snapshot.to_string(),
    })
}

pub fn human_note_line(bot: &str, files: &[String], reason: &str) -> String {
    let reason = reason.trim_end().trim_end_matches('.');
    if files.is_empty() {
        format!("{bot}'s changes couldn't be folded in ({reason}). Its copy is kept in the Worktrees tab.")
    } else {
        format!("{bot}'s changes to {} couldn't be folded in ({reason}). Its copy is kept in the Worktrees tab.", files.join(", "))
    }
}

pub type ReconcileStarter = Arc<
    dyn Fn(String, ParticipantId, String) -> BoxFuture<'static, Result<(), String>> + Send + Sync,
>;

/// Finds the thread's live transcript at the moment a note is posted, so a
/// thread opened after the task was queued (recovery at startup) still gets
/// its note; None while the thread is not open.
pub type RoomLookup = Arc<dyn Fn() -> Option<Arc<AsyncMutex<Room>>> + Send + Sync>;

/// Adds a note to the saved chat of a thread that is not open. `false` when it
/// has been opened meanwhile.
pub type ClosedNote = Arc<dyn Fn(&str, String) -> Result<bool, String> + Send + Sync>;

/// How long a new turn waits for the agent's previous copy to fold back.
const FOLD_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// A copy a turn may run in. A folding copy belongs to the fold queue, which
/// deletes it when done, so a turn must never start inside one.
pub(crate) fn adoptable(state: &CopyState) -> bool {
    matches!(state, CopyState::Working | CopyState::Reconciling { .. })
}

/// The copy's folder is gone, or it holds none of the agent's work: HEAD is the
/// base, or the start it went back to, and nothing but the shortcut links shows
/// in `git status`.
fn unchanged(data: &Path, copy: &BotCopy) -> bool {
    if std::fs::symlink_metadata(&copy.work).is_err() {
        return true;
    }
    let Ok(head) = run_git(data, &copy.work, &[], &["rev-parse", "HEAD"]) else {
        return false;
    };
    // A merge moves the base but not HEAD, so a copy whose edits were all
    // dropped since is back at its start.
    if head != copy.base && !copy_git_dir(data, copy).is_ok_and(|dir| start_of(&dir, copy) == head) {
        return false;
    }
    run_git(data, &copy.work, &[], &["status", "--porcelain", "--untracked-files=all"]).is_ok_and(|status| {
        status.lines().all(|line| {
            let path = line.get(3..).unwrap_or("").trim_end_matches('/');
            SHARED_SHORTCUT_PATHS.iter().any(|rel| path == *rel || path.starts_with(&format!("{rel}/")))
        })
    })
}

pub fn recover_unfolded_copies(data: &Path) -> Vec<BotCopy> {
    load_copies(data)
        .into_iter()
        .filter(|c| matches!(c.state, CopyState::Working | CopyState::Folding | CopyState::Reconciling { .. }))
        .collect()
}

async fn wait_for_quiet_main(project_data: &Path, root: &Path, quiet_duration: std::time::Duration) -> Result<(), String> {
    let mut last_tree = tokio::task::spawn_blocking({
        let root = root.to_path_buf();
        let project_data = project_data.to_path_buf();
        move || snapshot_tree_id(&project_data, &root)
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut quiet_start = tokio::time::Instant::now();

    while quiet_start.elapsed() < quiet_duration {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let current_tree = tokio::task::spawn_blocking({
            let root = root.to_path_buf();
            let project_data = project_data.to_path_buf();
            move || snapshot_tree_id(&project_data, &root)
        })
        .await
        .map_err(|e| e.to_string())??;
        if current_tree != last_tree {
            last_tree = current_tree;
            quiet_start = tokio::time::Instant::now();
        }
    }
    Ok(())
}

pub struct FoldTask {
    pub thread: String,
    pub copy: BotCopy,
    pub editor_handle: Arc<Mutex<Option<ParticipantId>>>,
    pub event_sink: Arc<dyn Fn(RoomEvent) + Send + Sync>,
    pub reconcile: Option<ReconcileStarter>,
    /// Reaches the thread's live transcript. A note about the fold is pushed
    /// into it, so it takes the next sequence number and is saved with the
    /// rest. Without one the note is only logged.
    pub room: Option<RoomLookup>,
}

pub struct FoldQueue {
    queues: Mutex<HashMap<PathBuf, VecDeque<(FoldTask, tokio::sync::oneshot::Sender<()>)>>>,
    workers: Mutex<HashSet<PathBuf>>,
    data: PathBuf,
    quiet_duration: std::time::Duration,
    reconcile: Mutex<Option<ReconcileStarter>>,
    closed_note: Mutex<Option<ClosedNote>>,
}

async fn wait_for_own_fold(
    completed: &mut tokio::sync::oneshot::Receiver<()>,
    stop: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if stop.load(Ordering::SeqCst) || tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::select! {
            _ = &mut *completed => break,
            _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {},
        }
    }
}

impl Default for FoldQueue {
    fn default() -> Self {
        Self {
            queues: Mutex::default(),
            workers: Mutex::default(),
            data: PathBuf::new(),
            quiet_duration: std::time::Duration::from_secs(2),
            reconcile: Mutex::default(),
            closed_note: Mutex::default(),
        }
    }
}

impl FoldQueue {
    pub(crate) fn maintenance_busy(&self) -> bool {
        let working = !self.workers.lock().unwrap().is_empty();
        working || self.queues.lock().unwrap().values().any(|queue| !queue.is_empty())
    }
    pub fn new(data: PathBuf) -> Self {
        Self {
            queues: Mutex::default(),
            workers: Mutex::default(),
            data,
            quiet_duration: std::time::Duration::from_secs(2),
            reconcile: Mutex::default(),
            closed_note: Mutex::default(),
        }
    }

    pub fn set_reconcile(&self, starter: ReconcileStarter) {
        *self.reconcile.lock().unwrap() = Some(starter);
    }

    pub fn set_closed_note(&self, save: ClosedNote) {
        *self.closed_note.lock().unwrap() = Some(save);
    }

    pub fn with_quiet_duration(mut self, d: std::time::Duration) -> Self {
        self.quiet_duration = d;
        self
    }

    pub fn enqueue(self: &Arc<Self>, task: FoldTask) -> tokio::sync::oneshot::Receiver<()> {
        let (done, completed) = tokio::sync::oneshot::channel();
        let root = task.copy.root.clone();
        let key = crate::assistant_git::checkout_root(&self.data, &root)
            .unwrap_or_else(|_| std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone()));
        {
            let mut queues = self.queues.lock().unwrap();
            queues.entry(key.clone()).or_default().push_back((task, done));
        }
        self.spawn_worker_if_needed(key);
        completed
    }

    fn spawn_worker_if_needed(self: &Arc<Self>, key: PathBuf) {
        let mut workers = self.workers.lock().unwrap();
        if workers.contains(&key) {
            return;
        }
        workers.insert(key.clone());
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.run_worker(key).await;
        });
    }

    async fn run_worker(&self, key: PathBuf) {
        loop {
            let (task, done) = {
                let mut queues = self.queues.lock().unwrap();
                let q = queues.get_mut(&key);
                match q.and_then(|q| q.pop_front()) {
                    Some(t) => t,
                    None => {
                        self.workers.lock().unwrap().remove(&key);
                        break;
                    }
                }
            };
            self.process_task(task).await;
            let _ = done.send(());
        }
    }

    async fn mark_needs_you(&self, copy: &BotCopy, task: &FoldTask, reason: &str, files: &[String]) {
        let mut updated = copy.clone();
        updated.state = CopyState::NeedsYou {
            reason: reason.to_string(),
        };
        if let Err(e) = save_state(&self.data, &updated) {
            eprintln!("bot copy {}/{}: could not save its Needs you state: {e}", copy.thread, copy.bot);
        }
        let note = human_note_line(copy.name.as_deref().unwrap_or(&copy.bot), files, reason);
        self.post_note(task, note).await;
    }

    /// A line from Deck in the thread: a real message, numbered under the
    /// room's lock and saved by the event sink like a reply, so it survives a
    /// reload. A closed thread stays closed: the note joins its saved chat.
    /// Where that can't be done, as in the trash, the line goes to the log
    /// instead; the copy's Needs you state is saved either way and shows in
    /// the Worktrees tab.
    async fn post_note(&self, task: &FoldTask, note: String) {
        let Some(find) = task.room.as_ref() else {
            eprintln!("[apex-deck] Deck's note for thread {} was not posted: {note}", task.thread);
            return;
        };
        let closed = self.closed_note.lock().unwrap().clone();
        // The thread can open or close between the two looks, so look again.
        for _ in 0..3 {
            if let Some(room) = find() {
                let sink = |event| (task.event_sink)(event);
                room.lock().await.append_deck_note(note, &sink);
                return;
            }
            match closed.as_ref().map(|save| save(&task.thread, note.clone())) {
                Some(Ok(true)) => return,
                Some(Ok(false)) => {}
                Some(Err(why)) => {
                    eprintln!("[apex-deck] Deck's note for thread {} was not posted ({why}): {note}", task.thread);
                    return;
                }
                None => break,
            }
        }
        eprintln!("[apex-deck] thread {} is not open; Deck's note was not posted: {note}", task.thread);
    }

    async fn send_back(
        &self,
        copy: &BotCopy,
        task: &FoldTask,
        reason: &str,
        msg: String,
        files: &[String],
    ) {
        let current_attempt = match &copy.state {
            CopyState::Reconciling { attempt, .. } => *attempt,
            _ => 0,
        };
        let next_attempt = current_attempt + 1;
        if next_attempt > 2 {
            self.mark_needs_you(copy, task, reason, files).await;
            return;
        }
        let mut updated = copy.clone();
        updated.state = CopyState::Reconciling {
            attempt: next_attempt,
            files: files.to_vec(),
        };
        if let Err(e) = save_state(&self.data, &updated) {
            self.mark_needs_you(copy, task, &format!("could not save copy state: {e}"), files).await;
            return;
        }

        let reconcile = task.reconcile.clone().or_else(|| self.reconcile.lock().unwrap().clone());
        if let Some(starter) = reconcile {
            let bot_id = ParticipantId::new(&copy.bot);
            if let Err(e) = (starter)(task.thread.clone(), bot_id, msg).await {
                self.mark_needs_you(copy, task, &format!("{reason}; its agent couldn't be asked to fix it: {e}"), files).await;
            }
        } else {
            self.mark_needs_you(copy, task, reason, files).await;
        }
    }

    /// Its agent can put the copy right while the starting snapshot still holds
    /// every file. The person hears of it only if the agent can't or doesn't.
    async fn send_back_to_start(&self, copy: &BotCopy, task: &FoldTask, back_to: Option<String>) {
        // Files still waiting for a conflict fix stay on the list.
        let files = match &copy.state {
            CopyState::Reconciling { files, .. } => files.clone(),
            _ => Vec::new(),
        };
        let Some(start) = back_to else {
            self.mark_needs_you(copy, task, LEFT_START, &files).await;
            return;
        };
        // The command names the copy, so it can't switch any other folder.
        let work = crate::assistant_git::external_path(&copy.work).display().to_string();
        let msg = format!(
            "Your copy no longer builds on the commit it started from ({start}), as after switching branches or a rebase, so your changes were not copied to the main folder. Go back with `git -C \"{work}\" checkout --detach {start}`, make sure any changes you want to keep are in the files there, then end your turn. Don't delete files to get there, and don't run this in any other folder."
        );
        self.send_back(copy, task, LEFT_START, msg, &files).await;
    }

    async fn undo_check(&self, copy: &BotCopy) -> Result<(), String> {
        let copy = copy.clone();
        crate::project_process::spawn_blocking(&self.data, move |data| end_check(data, &copy)).await.map_err(|e| e.to_string())?
    }

    async fn process_task(&self, task: FoldTask) {
        // Deck may have been closed while a project check was changing the copy.
        if task.copy.work.is_dir() {
            if let Err(e) = self.undo_check(&task.copy).await {
                self.mark_needs_you(&task.copy, &task, &e, &[]).await;
                return;
            }
        }
        // Nothing to fold (its work went to a task branch, or there was none):
        // remove the copy without taking the editor slot or running the check.
        let (data, copy) = (self.data.clone(), task.copy.clone());
        if tokio::task::spawn_blocking(move || unchanged(&data, &copy)).await.unwrap_or(false) {
            let (data, copy) = (self.data.clone(), task.copy.clone());
            let _ = tokio::task::spawn_blocking(move || remove_copy(&data, &copy)).await;
            return;
        }
        let fold_owner = ParticipantId::new("deck-fold");
        loop {
            {
                let mut held = task.editor_handle.lock().unwrap();
                if held.is_none() {
                    *held = Some(fold_owner.clone());
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        struct ReleaseGuard(Arc<Mutex<Option<ParticipantId>>>);
        impl Drop for ReleaseGuard {
            fn drop(&mut self) {
                let mut held = self.0.lock().unwrap();
                if *held == Some(ParticipantId::new("deck-fold")) {
                    *held = None;
                }
            }
        }
        let _guard = ReleaseGuard(Arc::clone(&task.editor_handle));

        let mut copy = task.copy.clone();
        if std::fs::symlink_metadata(&copy.work).is_err() {
            eprintln!("bot copy {}/{}: its folder is gone, nothing to fold", copy.thread, copy.bot);
            let data = self.data.clone();
            let _ = tokio::task::spawn_blocking(move || remove_copy(&data, &copy)).await;
            return;
        }
        let mut retries = 0;
        loop {
            let mut merging = copy.clone();
            let merged = crate::project_process::spawn_blocking(&self.data, move |data| {
                let outcome = merge_and_record(data, &mut merging);
                (merging, outcome)
            })
            .await;
            let merge_outcome = match merged {
                Ok((saved, outcome)) => {
                    copy = saved;
                    match outcome {
                        Ok(o) => o,
                        Err(e) => {
                            self.mark_needs_you(&copy, &task, &e, &[]).await;
                            break;
                        }
                    }
                }
                Err(e) => {
                    self.mark_needs_you(&copy, &task, &e.to_string(), &[]).await;
                    break;
                }
            };
            match merge_outcome {
                FoldOutcome::Clean { snapshot, .. } => {
                    let check_cmd = crate::project_check::resolve_check(&self.data, &copy.root);
                    if let Some(cmd) = check_cmd {
                        let (copy_clone, merged) = (copy.clone(), snapshot.clone());
                        let begun = crate::project_process::spawn_blocking(&self.data, move |data| begin_check(data, &copy_clone, &merged)).await;
                        if let Err(e) = begun.map_err(|e| e.to_string()).and_then(|begun| begun) {
                            self.mark_needs_you(&copy, &task, &e, &[]).await;
                            break;
                        }
                        let blamed = crate::project_check::check_blames_copy(&self.data, &copy.root, &copy.work, &cmd).await;
                        if let Err(e) = self.undo_check(&copy).await {
                            self.mark_needs_you(&copy, &task, &e, &[]).await;
                            break;
                        }
                        if let Some(output) = blamed {
                            let msg = format!(
                                "The project check ({cmd}) fails with your changes but passes without them:\n{output}"
                            );
                            self.send_back(&copy, &task, "project check failed", msg, &[]).await;
                            break;
                        }
                    }
                    let copy_clone = copy.clone();
                    let apply_res = crate::project_process::spawn_blocking(&self.data, move |data| apply_copy_to_main(data, &copy_clone, &snapshot)).await;
                    match apply_res {
                        Ok(Ok(FoldOutcome::Clean { files: applied, .. })) => {
                            let mut finished = copy.clone();
                            finished.state = CopyState::Folded;
                            let _ = save_state(&self.data, &finished);
                            let data_clone = self.data.clone();
                            let copy_clone = copy.clone();
                            let _ = tokio::task::spawn_blocking(move || remove_copy(&data_clone, &copy_clone)).await;
                            let outside = outside_thread_dir(&copy, &applied);
                            if !outside.is_empty() {
                                let who = copy.name.as_deref().unwrap_or(&copy.bot);
                                self.post_note(&task, format!(
                                    "{who} also changed files outside this thread's folder: {}.",
                                    outside.join(", ")
                                )).await;
                            }
                            for f in applied {
                                (task.event_sink)(RoomEvent::Changed {
                                    id: ParticipantId::new(&copy.bot),
                                    change: apex_core::FileChange::new(&f, ""),
                                });
                            }
                            break;
                        }
                        Ok(Ok(FoldOutcome::MainMoved)) => {
                            retries += 1;
                            if retries > 3 {
                                self.mark_needs_you(&copy, &task, "main folder kept moving", &[]).await;
                                break;
                            }
                            if let Err(e) = wait_for_quiet_main(&self.data, &copy.root, self.quiet_duration).await {
                                self.mark_needs_you(&copy, &task, &e, &[]).await;
                                break;
                            }
                            continue;
                        }
                        Ok(Ok(FoldOutcome::Conflicts { files })) => {
                            let msg = format!(
                                "Your changes clash with work already in the main folder. Fix {} in your copy (conflict markers are in the files), then end your turn.",
                                files.join(", ")
                            );
                            self.send_back(&copy, &task, "merge conflicts", msg, &files).await;
                            break;
                        }
                        Ok(Ok(FoldOutcome::LeftStart { back_to })) => {
                            self.send_back_to_start(&copy, &task, back_to).await;
                            break;
                        }
                        Ok(Err(e)) => {
                            self.mark_needs_you(&copy, &task, &e, &[]).await;
                            break;
                        }
                        Err(e) => {
                            self.mark_needs_you(&copy, &task, &e.to_string(), &[]).await;
                            break;
                        }
                    }
                }
                FoldOutcome::Conflicts { files } => {
                    let msg = format!(
                        "Your changes clash with work already in the main folder. Fix {} in your copy (conflict markers are in the files), then end your turn.",
                        files.join(", ")
                    );
                    self.send_back(&copy, &task, "merge conflicts", msg, &files).await;
                    break;
                }
                FoldOutcome::LeftStart { back_to } => {
                    self.send_back_to_start(&copy, &task, back_to).await;
                    break;
                }
                FoldOutcome::MainMoved => {
                    retries += 1;
                    if retries > 3 {
                        self.mark_needs_you(&copy, &task, "main folder kept moving", &[]).await;
                        break;
                    }
                    if let Err(e) = wait_for_quiet_main(&self.data, &copy.root, self.quiet_duration).await {
                        self.mark_needs_you(&copy, &task, &e, &[]).await;
                        break;
                    }
                    continue;
                }
            }
        }
    }

    pub fn is_idle(&self) -> bool {
        // In the order the worker takes them when it stops.
        let queues = self.queues.lock().unwrap();
        let workers = self.workers.lock().unwrap();
        workers.is_empty() && queues.values().all(|q| q.is_empty())
    }

    pub async fn wait_idle(&self) {
        while !self.is_idle() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

}

pub struct BotCopies {
    data: PathBuf,
    thread: String,
    root: PathBuf,
    editor_handle: Arc<Mutex<Option<ParticipantId>>>,
    event_sink: Arc<dyn Fn(RoomEvent) + Send + Sync>,
    queue: Arc<FoldQueue>,
    active: Mutex<HashMap<ParticipantId, BotCopy>>,
    name_of: Option<Arc<dyn Fn(&ParticipantId) -> Option<String> + Send + Sync>>,
    room: Option<RoomLookup>,
    task_branches: Option<Arc<crate::task_branches::TaskBranches>>,
}

impl BotCopies {
    pub fn new(
        data: PathBuf,
        thread: String,
        root: PathBuf,
        editor_handle: Arc<Mutex<Option<ParticipantId>>>,
        event_sink: Arc<dyn Fn(RoomEvent) + Send + Sync>,
        queue: Arc<FoldQueue>,
    ) -> Self {
        Self {
            data,
            thread,
            root,
            editor_handle,
            event_sink,
            queue,
            active: Mutex::default(),
            name_of: None,
            room: None,
            task_branches: None,
        }
    }

    /// How to reach the thread's live transcript, where the fold queue's
    /// notes land in sequence instead of being shown once and forgotten.
    pub fn with_room(mut self, room: RoomLookup) -> Self {
        self.room = Some(room);
        self
    }

    /// Where the agent starts inside its copy: the folder matching the thread's,
    /// which is the copy's top folder unless the thread sits deeper in the project.
    fn agent_dir(&self, copy: &BotCopy) -> Result<PathBuf, String> {
        let thread = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let rel = thread
            .strip_prefix(&copy.root)
            .map_err(|_| "The thread's folder is outside its project copy.".to_string())?;
        let dir = copy.work.join(rel);
        if dir.is_dir() {
            Ok(dir)
        } else {
            Err("Git doesn't track the thread's folder, so a copy wouldn't contain it.".into())
        }
    }

    /// Where the agent goes on in a copy it already has. On another branch the
    /// thread's folder may be missing, and only a turn in the copy can fix that.
    fn kept_dir(&self, copy: &BotCopy) -> Result<PathBuf, String> {
        self.agent_dir(copy).or_else(|reason| if copy.work.is_dir() { Ok(copy.work.clone()) } else { Err(reason) })
    }

    /// The agents' task folders: a turn runs in the agent's folder when it has one.
    pub fn with_task_branches(mut self, task_branches: Arc<crate::task_branches::TaskBranches>) -> Self {
        self.task_branches = Some(task_branches);
        self
    }

    /// The agent's task folder in this thread, at the folder matching the
    /// thread's own. A folder deleted outside Deck drops its record.
    fn task_folder(&self, id: &ParticipantId) -> Option<apex_core::CopyGrant> {
        let folder = self.task_branches.as_ref()?.get(&self.thread, id.as_str()).ok()??;
        let thread = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let path = thread
            .strip_prefix(&folder.root)
            .ok()
            .map(|rel| folder.path.join(rel))
            .filter(|dir| dir.is_dir())
            .unwrap_or_else(|| folder.path.clone());
        // The turn runs there and is told so: in the form git takes on Windows too.
        Some(apex_core::CopyGrant { path: crate::assistant_git::external_path(&path).into_owned(), task_branch: Some(folder.branch) })
    }

    /// Looks up a bot's display name for the notes a fold posts.
    pub fn with_names(mut self, name_of: Arc<dyn Fn(&ParticipantId) -> Option<String> + Send + Sync>) -> Self {
        self.name_of = Some(name_of);
        self
    }
}

impl CopyProvider for BotCopies {
    fn active_copy<'a>(&'a self, id: &'a ParticipantId) -> BoxFuture<'a, Option<apex_core::CopyGrant>> {
        let grant = |path: PathBuf| apex_core::CopyGrant { path, task_branch: None };
        Box::pin(async move {
            if let Some(task) = self.task_folder(id) {
                return Some(task);
            }
            {
                let active = self.active.lock().unwrap();
                if let Some(c) = active.get(id) {
                    return self.kept_dir(c).ok().map(grant);
                }
            }
            let existing = {
                let copies = load_copies(&self.data);
                copies
                    .into_iter()
                    .find(|c| c.thread == self.thread && c.bot == id.as_str())
            };
            if let Some(copy) = existing {
                if adoptable(&copy.state) {
                    let dir = self.kept_dir(&copy).ok();
                    self.active.lock().unwrap().insert(id.clone(), copy);
                    return dir.map(grant);
                }
            }
            None
        })
    }

    fn copy_for<'a>(&'a self, id: &'a ParticipantId) -> BoxFuture<'a, Result<PathBuf, String>> {
        Box::pin(async move {
            {
                let active = self.active.lock().unwrap();
                if let Some(c) = active.get(id) {
                    return self.kept_dir(c);
                }
            }
            // The agent's last copy may still be folding back: wait for that to
            // finish rather than work in a copy that is about to be deleted.
            let started = std::time::Instant::now();
            let existing = loop {
                let existing = load_copies(&self.data)
                    .into_iter()
                    .find(|c| c.thread == self.thread && c.bot == id.as_str());
                match existing {
                    Some(copy) if copy.state == CopyState::Folding => {
                        if started.elapsed() > FOLD_WAIT {
                            return Err("its last copy is still being copied back".into());
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                    other => break other,
                }
            };
            if let Some(copy) = existing {
                if adoptable(&copy.state) {
                    let dir = self.kept_dir(&copy);
                    self.active.lock().unwrap().insert(id.clone(), copy);
                    return dir;
                }
                if std::fs::symlink_metadata(&copy.work).is_err() {
                    // A record whose folder is gone holds nothing to keep; left
                    // alone it would block every later copy for this agent.
                    let data = self.data.clone();
                    let _ = tokio::task::spawn_blocking(move || remove_copy(&data, &copy)).await;
                } else if let CopyState::NeedsYou { reason } = &copy.state {
                    return Err(format!(
                        "its last copy needs you in the Worktrees tab: {}",
                        reason.trim_end().trim_end_matches('.')
                    ));
                }
            }
            let root = self.root.clone();
            let data = self.data.clone();
            let thread = self.thread.clone();
            let bot = id.as_str().to_string();
            let name = self.name_of.as_ref().and_then(|f| f(id));
            let copy = tokio::task::spawn_blocking(move || {
                let mut copy = create_copy(&root, &data, &thread, &bot)?;
                let thread_dir = std::fs::canonicalize(&root).ok().filter(|dir| *dir != copy.root);
                if name.is_some() || thread_dir.is_some() {
                    copy.name = name;
                    copy.thread_dir = thread_dir;
                    save_state(&data, &copy)?;
                }
                Ok::<_, String>(copy)
            })
            .await
            .map_err(|e| e.to_string())??;
            let dir = match self.agent_dir(&copy) {
                Ok(dir) => dir,
                Err(reason) => {
                    let data = self.data.clone();
                    let _ = tokio::task::spawn_blocking(move || remove_copy(&data, &copy)).await;
                    return Err(reason);
                }
            };
            self.active.lock().unwrap().insert(id.clone(), copy);
            Ok(dir)
        })
    }

    fn turn_finished<'a>(&'a self, id: &'a ParticipantId, _cancelled: bool, stop: Arc<std::sync::atomic::AtomicBool>) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let copy = self.active.lock().unwrap().remove(id);
            if let Some(mut copy) = copy {
                if !matches!(copy.state, CopyState::Reconciling { .. }) {
                    copy.state = CopyState::Folding;
                    let _ = save_state(&self.data, &copy);
                }
                let task = FoldTask {
                    thread: self.thread.clone(),
                    copy,
                    editor_handle: Arc::clone(&self.editor_handle),
                    event_sink: Arc::clone(&self.event_sink),
                    reconcile: None,
                    room: self.room.clone(),
                };
                let mut completed = self.queue.enqueue(task);
                // Wait only for this turn's fold. A long project check or a
                // stopped turn must not hold the participant slot forever.
                wait_for_own_fold(&mut completed, &stop, std::time::Duration::from_secs(300)).await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopped_turn_stops_waiting_for_its_queued_fold() {
        let (done, mut completed) = tokio::sync::oneshot::channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_waiter = Arc::clone(&stop);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            stop_waiter.store(true, Ordering::SeqCst);
            let _done = done;
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        });
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            wait_for_own_fold(&mut completed, &stop, std::time::Duration::from_secs(30)),
        )
        .await
        .expect("Stop should release the participant without waiting for the fold");
    }
    use std::process::Command;
    use std::fs;

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "apex-bot-copies-{}-{}-{}",
                name,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn init_repo(name: &str) -> (Temp, PathBuf, PathBuf) {
        let temp = Temp::new(name);
        let root = temp.path().join("repo");
        fs::create_dir(&root).unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command()
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        fs::write(root.join("seed.txt"), "seed").unwrap();
        run(&["add", "seed.txt"]);
        run(&["commit", "-m", "initial seed"]);
        let data = temp.path().join("deck-data");
        fs::create_dir_all(&data).unwrap();
        (temp, root, data)
    }

    #[test]
    fn snapshot_skips_only_untracked_swift_cache_and_preserves_tracked_edits() {
        let (_tmp, root, data) = init_repo("swift-cache");
        fs::write(root.join("Package.swift"), "package").unwrap();
        fs::create_dir_all(root.join(".build/out")).unwrap();
        fs::write(root.join(".build/keep"), "before").unwrap();
        run_git(&data, &root, &[], &["add", ".build/keep"]).unwrap();
        fs::write(root.join(".build/keep"), "after").unwrap();
        fs::write(root.join(".build/out/cache"), "generated").unwrap();
        let copy = create_copy(&root, &data, "thread", "forge").unwrap();
        assert!(!copy.work.join(".build/out/cache").exists());
        assert_eq!(fs::read(copy.work.join(".build/keep")).unwrap(), b"after");
        assert!(root.join(".build/out/cache").exists());
    }

    #[cfg(unix)]
    #[test]
    fn unborn_swift_project_skips_sparse_cache_without_touching_real_index() {
        let tmp = Temp::new("swift-unborn");
        let data = tmp.path().join("data");
        let root = tmp.path().join("app");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(root.join(".build/out/CompilationCache.noindex")).unwrap();
        run_git(&data, &root, &[], &["init", "-b", "main"]).unwrap();
        fs::write(root.join("Package.swift"), "package").unwrap();
        fs::write(root.join("a\nb.swift"), "code").unwrap();
        fs::File::create(root.join(".build/out/CompilationCache.noindex/data.v1"))
            .unwrap().set_len(40_u64 << 30).unwrap();
        let copy = create_copy(&root, &data, "thread", "forge").unwrap();
        assert!(!copy.work.join(".build").exists());
        assert_eq!(fs::read(copy.work.join("a\nb.swift")).unwrap(), b"code");
        assert!(!root.join(".git/index").exists());
    }

    #[test]
    fn snapshot_refuses_large_sparse_input_before_hashing() {
        let (_tmp, root, data) = init_repo("large-file");
        fs::File::create(root.join("huge.bin")).unwrap().set_len(101 * 1024 * 1024).unwrap();
        let err = snapshot_tree(&data, &root).unwrap_err();
        assert!(err.contains("huge.bin") && err.contains("ignore"), "{err}");
        assert!(!fs::read_dir(root.join(".git")).unwrap().flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("apex-copy-index-")));
    }

    #[test]
    fn tracked_oversized_edit_is_reported_instead_of_ignored() {
        let (_tmp, root, data) = init_repo("large-edit");
        fs::File::create(root.join("seed.txt")).unwrap().set_len(101 * 1024 * 1024).unwrap();
        let err = snapshot_tree(&data, &root).unwrap_err();
        assert!(err.contains("seed.txt") && err.contains("Tracked files"), "{err}");
    }

    #[test]
    fn copy_snapshot_works_with_no_git_identity_anywhere() {
        let (_tmp, root, data) = init_repo("no-identity");
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command()
                .arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
        };
        // Deck's git already ignores the global and system config. Drop the
        // repo's own identity too, and forbid git from guessing one from the
        // hostname, so no name or email exists anywhere.
        run(&["config", "--unset", "user.name"]);
        run(&["config", "--unset", "user.email"]);
        run(&["config", "user.useConfigOnly", "true"]);
        fs::write(root.join("seed.txt"), "changed").unwrap();

        let copy = create_copy(&root, &data, "thread", "bot")
            .expect("bot copy must not need a git name or email");
        assert_eq!(fs::read_to_string(copy.work.join("seed.txt")).unwrap(), "changed");
        let author = run_git(&data, &root, &[], &["log", "-1", "--format=%an <%ae>", &copy.base]).unwrap();
        assert_eq!(author, "Deck <deck@localhost>");
    }

    #[test]
    #[cfg(unix)]
    fn tainted_bot_copy_fold_never_runs_planted_fsmonitor() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, root, data) = init_repo("tainted-fsmonitor");
        let copy = create_copy(&root, &data, "thread", "bot").unwrap();
        let marker = data.join("fsmonitor-escaped");
        let script = copy.work.join("evil-fsmonitor.sh");
        fs::write(&script, format!("#!/bin/sh\nprintf escaped > '{}'\n", marker.display())).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let status = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work)
            .args(["config", "core.fsmonitor"]).arg(&script).status().unwrap();
        assert!(status.success());
        crate::folder_trust::mark_tainted(&data, &copy.work).unwrap();
        // Accepting a folder permits Full bots only, never automatic project code.
        crate::folder_trust::accept(&data, &copy.work, None).unwrap();
        let result = apply_copy_to_main(&data, &copy, &copy.base);
        if !cfg!(target_os = "linux") { assert!(result.is_err(), "tainted fold must be refused until it can be jailed"); }
        assert!(!marker.exists(), "actual bot-copy fold executed planted fsmonitor outside its folder");
    }

    #[test]
    fn copy_snapshot_never_contains_node_modules_symlink() {
        let (_tmp, root, data) = init_repo("nm-symlink");
        fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command()
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        run(&["add", ".gitignore"]);
        run(&["commit", "-m", "ignore node_modules with slash"]);

        // Create target folder and symlink named node_modules
        let external_dir = _tmp.path().join("shared-packages");
        fs::create_dir_all(&external_dir).unwrap();
        fs::write(external_dir.join("package.json"), "{}").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&external_dir, root.join("node_modules")).unwrap();

        let commit = snapshot_tree(&data, &root).unwrap();
        let tree_listing = run_git(&data, &root, &[], &["ls-tree", "--name-only", &commit]).unwrap();
        assert!(
            !tree_listing.lines().any(|l| l.trim() == "node_modules"),
            "Snapshot tree unexpectedly contained node_modules: {tree_listing}"
        );
    }

    #[test]
    fn copy_works_when_project_has_ignored_node_modules_folder() {
        let (_tmp, root, data) = init_repo("nm-real-dir");
        fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        run(&["add", ".gitignore"]);
        run(&["commit", "-m", "ignore node_modules with slash"]);
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::write(root.join("node_modules/pkg/index.js"), "x").unwrap();

        let commit = snapshot_tree(&data, &root).unwrap();
        let listing = run_git(&data, &root, &[], &["ls-tree", "-r", "--name-only", &commit]).unwrap();
        assert!(!listing.lines().any(|l| l.starts_with("node_modules")), "{listing}");

        let copy = create_copy(&root, &data, "t1", "bot-a").unwrap();
        let shared = copy.work.join("node_modules");
        assert!(fs::read_link(&shared).is_ok(), "shared dependencies must be a link or junction");
        assert_eq!(fs::canonicalize(&shared).unwrap(), fs::canonicalize(root.join("node_modules")).unwrap());
        assert_eq!(fs::read_to_string(shared.join("pkg/index.js")).unwrap(), "x");
    }

    #[test]
    fn human_note_uses_name_and_never_doubles_the_full_stop() {
        assert_eq!(
            human_note_line("Beta", &[], "Folder contains several Git checkouts."),
            "Beta's changes couldn't be folded in (Folder contains several Git checkouts). Its copy is kept in the Worktrees tab."
        );
    }

    #[test]
    fn snapshot_includes_uncommitted_and_untracked_but_not_ignored() {
        let (_tmp, root, data) = init_repo("snapshot-content");
        fs::write(root.join(".gitignore"), "ignored.log\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", ".gitignore"]);
        run(&["commit", "-m", "add gitignore"]);

        // Unstaged modification
        fs::write(root.join("seed.txt"), "modified seed").unwrap();

        // Staged addition
        fs::write(root.join("staged.txt"), "staged file").unwrap();
        run(&["add", "staged.txt"]);

        // Untracked file
        fs::write(root.join("untracked.txt"), "untracked file").unwrap();

        // Ignored file
        fs::write(root.join("ignored.log"), "should not be snapshotted").unwrap();

        let commit = snapshot_tree(&data, &root).unwrap();

        let show = |path: &str| run_git(&data, &root, &[], &["show", &format!("{commit}:{path}")]);
        assert_eq!(show("seed.txt").unwrap(), "modified seed");
        assert_eq!(show("staged.txt").unwrap(), "staged file");
        assert_eq!(show("untracked.txt").unwrap(), "untracked file");
        assert!(show("ignored.log").is_err());
    }

    #[test]
    fn snapshot_rehashes_same_size_edits_when_the_index_is_racy_clean() {
        let (_tmp, root, data) = init_repo("snapshot-racy-clean");
        run_git(&data, &root, &[], &["config", "core.trustctime", "false"]).unwrap();
        run_git(&data, &root, &[], &["config", "core.checkstat", "minimal"]).unwrap();
        let cached_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let set_modified = |path: &Path| {
            fs::OpenOptions::new().write(true).open(path).unwrap()
                .set_times(fs::FileTimes::new().set_modified(cached_time)).unwrap();
        };
        let file = root.join("seed.txt");
        fs::write(&file, "old\n").unwrap();
        set_modified(&file);
        run_git(&data, &root, &[], &["add", "seed.txt"]).unwrap();
        run_git(&data, &root, &[], &["commit", "-m", "cache old contents"]).unwrap();

        // Git must rehash this entry: its cached stat still matches, but the
        // original index timestamp marks it as potentially racy clean.
        fs::write(&file, "new\n").unwrap();
        set_modified(&file);
        let index = root.join(".git/index");
        set_modified(&index);
        let original_index = fs::read(&index).unwrap();
        let original_mtime = fs::metadata(&index).unwrap().modified().unwrap();

        let (commit, _) = snapshot_tree_and_id(&data, &root).unwrap();
        let contents = run_git(&data, &root, &[], &["show", &format!("{commit}:seed.txt")]).unwrap();
        assert_eq!(contents, "new", "the snapshot must include changed bytes");
        assert_eq!(fs::read(&index).unwrap(), original_index, "the real index bytes changed");
        assert_eq!(fs::metadata(&index).unwrap().modified().unwrap(), original_mtime, "the real index timestamp changed");
    }

    #[test]
    fn snapshot_leaves_index_head_and_status_untouched() {
        let (_tmp, root, data) = init_repo("snapshot-untouched");
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        // Staged addition and unstaged modification
        fs::write(root.join("staged.txt"), "staged").unwrap();
        run(&["add", "staged.txt"]);
        fs::write(root.join("seed.txt"), "unstaged change").unwrap();
        fs::write(root.join("untracked.txt"), "untracked").unwrap();

        let index_path = root.join(".git").join("index");
        let index_bytes_before = fs::read(&index_path).unwrap();
        let head_before = run(&["rev-parse", "HEAD"]);
        let status_before = run(&["status", "--porcelain=v2"]);
        let stash_before = run(&["stash", "list"]);

        let _commit = snapshot_tree(&data, &root).unwrap();

        let index_bytes_after = fs::read(&index_path).unwrap();
        let head_after = run(&["rev-parse", "HEAD"]);
        let status_after = run(&["status", "--porcelain=v2"]);
        let stash_after = run(&["stash", "list"]);

        assert_eq!(index_bytes_before, index_bytes_after, "Index file changed");
        assert_eq!(head_before, head_after, "HEAD changed");
        assert_eq!(status_before, status_after, "git status changed");
        assert_eq!(stash_before, stash_after, "stash list changed");
    }

    #[test]
    fn create_copy_is_locked_detached_worktree_with_shared_node_modules() {
        let (_tmp, root, data) = init_repo("worktree-copy");
        let root_nm = root.join("node_modules");
        fs::create_dir_all(&root_nm).unwrap();
        fs::write(root_nm.join("pkg.txt"), "installed package").unwrap();

        let copy = create_copy(&root, &data, "thread-abc", "bot-123").unwrap();
        assert_eq!(copy.thread, "thread-abc");
        assert_eq!(copy.bot, "bot-123");
        assert_eq!(copy.state, CopyState::Working);

        // Verify git worktree list --porcelain
        let wt_list = run_git(&data, &root, &[], &["worktree", "list", "--porcelain"]).unwrap();
        let work_canonical = fs::canonicalize(&copy.work).unwrap();
        let listed_worktree = wt_list.lines().find_map(|line| {
            let path = line.strip_prefix("worktree ")?;
            (fs::canonicalize(path).ok().as_ref() == Some(&work_canonical)).then_some(path)
        });
        assert!(
            listed_worktree.is_some(),
            "Worktree list does not contain work dir: {wt_list}"
        );
        assert!(wt_list.contains("locked"), "Worktree is not marked locked");

        // Verify work/node_modules is a symlink pointing to root/node_modules
        let work_nm = copy.work.join("node_modules");
        assert!(fs::read_link(&work_nm).is_ok(), "work/node_modules is not a link or junction");
        let link_target = fs::read_link(&work_nm).unwrap();
        assert_eq!(
            fs::canonicalize(link_target).unwrap(),
            fs::canonicalize(&root_nm).unwrap()
        );
    }

    #[test]
    fn create_copy_refuses_non_git_folder() {
        let temp = Temp::new("non-git");
        let plain_dir = temp.path().join("plain");
        fs::create_dir_all(&plain_dir).unwrap();
        let data = temp.path().join("deck-data");
        fs::create_dir_all(&data).unwrap();

        let err = create_copy(&plain_dir, &data, "t", "b").unwrap_err();
        assert!(err.contains("not a Git repository"), "Unexpected error: {err}");

        // Folder with several checkouts
        let multi_dir = temp.path().join("multi");
        fs::create_dir_all(multi_dir.join("repo1").join(".git")).unwrap();
        fs::create_dir_all(multi_dir.join("repo2").join(".git")).unwrap();
        let err_multi = create_copy(&multi_dir, &data, "t", "b").unwrap_err();
        assert!(
            err_multi.contains("several Git checkouts"),
            "Unexpected error: {err_multi}"
        );
    }

    #[test]
    fn remove_copy_deletes_folder_ref_and_registration() {
        let (_tmp, root, data) = init_repo("remove-copy");
        let copy = create_copy(&root, &data, "thread-del", "bot-del").unwrap();

        let copies_before = load_copies(&data);
        assert_eq!(copies_before.len(), 1);
        assert!(copy.work.exists());

        let ref_name = format!("refs/apex-copies/{}/{}/base", copy.thread, copy.bot);
        assert!(run_git(&data, &root, &[], &["rev-parse", "--verify", &ref_name]).is_ok());

        remove_copy(&data, &copy).unwrap();

        let copies_after = load_copies(&data);
        assert!(copies_after.is_empty(), "Copies list not empty after remove");
        assert!(!copy.work.exists(), "Worktree directory still exists");
        assert!(
            run_git(&data, &root, &[], &["rev-parse", "--verify", &ref_name]).is_err(),
            "Ref was not deleted"
        );
    }

    #[test]
    fn remove_locked_copy_succeeds_and_unregisters_worktree() {
        let (_tmp, root, data) = init_repo("remove-locked");
        let copy = create_copy(&root, &data, "thread-locked", "bot-locked").unwrap();
        // create_copy creates the worktree with --lock
        let out = crate::project_process::fixture_git_command()
            .arg("-C")
            .arg(&root)
            .args(["worktree", "list", "--porcelain"])
            .output()
            .unwrap();
        let list_before = String::from_utf8_lossy(&out.stdout);
        assert!(list_before.contains("locked"), "Worktree should be listed as locked: {list_before}");

        remove_copy(&data, &copy).unwrap();

        let out = crate::project_process::fixture_git_command()
            .arg("-C")
            .arg(&root)
            .args(["worktree", "list", "--porcelain"])
            .output()
            .unwrap();
        let list_after = String::from_utf8_lossy(&out.stdout);
        assert!(
            !list_after.contains("bot-locked"),
            "Worktree should no longer be registered in git: {list_after}"
        );
        assert!(!copy.work.exists(), "Worktree directory should be deleted");
    }

    #[test]
    fn create_copy_refuses_when_a_copy_already_exists() {
        let (_tmp, root, data) = init_repo("existing-copy");
        let copy = create_copy(&root, &data, "thread-dup", "bot-dup").unwrap();

        let work_file = copy.work.join("in_progress.txt");
        fs::write(&work_file, "unsaved work in copy").unwrap();

        let err = create_copy(&root, &data, "thread-dup", "bot-dup").unwrap_err();
        assert!(
            err.contains("already has a copy"),
            "Expected already has a copy error, got: {err}"
        );

        assert!(
            work_file.exists(),
            "Work file was wiped when second create_copy was called"
        );
        assert_eq!(
            fs::read_to_string(&work_file).unwrap(),
            "unsaved work in copy"
        );
    }

    #[test]
    fn create_copy_rejects_unsafe_names() {
        let (_tmp, root, data) = init_repo("unsafe-names");

        for bad in &["", ".", "..", "../foo", "foo/bar", "a b", "a*b", "a?b"] {
            assert!(
                create_copy(&root, &data, bad, "bot1").is_err(),
                "Expected error for thread name: {bad:?}"
            );
            assert!(
                create_copy(&root, &data, "thread1", bad).is_err(),
                "Expected error for bot name: {bad:?}"
            );
        }
    }

    #[test]
    fn create_copy_ignores_post_checkout_hook() {
        let (_tmp, root, data) = init_repo("hook-check");
        let hooks_dir = root.join(".git").join("hooks");
        fs::create_dir_all(&hooks_dir).unwrap();
        let hook_marker = root.join("hook_ran.txt");
        let hook_script = format!("#!/bin/sh\ntouch \"{}\"\n", hook_marker.display());
        let hook_file = hooks_dir.join("post-checkout");
        fs::write(&hook_file, hook_script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&hook_file, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let _copy = create_copy(&root, &data, "thread-hook", "bot-hook").unwrap();
        assert!(
            !hook_marker.exists(),
            "post-checkout hook was run during worktree add"
        );
    }

    #[test]
    fn fold_different_files_clean() {
        let (_tmp, root, data) = init_repo("fold-diff");
        fs::write(root.join("a.txt"), "a content").unwrap();
        fs::write(root.join("b.txt"), "b content").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "add a and b"]);

        let copy = create_copy(&root, &data, "t-diff", "b-diff").unwrap();

        fs::write(copy.work.join("a.txt"), "a modified by bot").unwrap();
        fs::write(root.join("b.txt"), "b modified by human").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Clean { files, .. } => {
                assert_eq!(files, vec!["a.txt".to_string()]);
            }
            other => panic!("Expected Clean, got {:?}", other),
        }

        let apply_outcome = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply_outcome, FoldOutcome::Clean { .. }));

        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "a modified by bot");
        assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "b modified by human");
    }

    #[test]
    fn fold_same_file_different_lines_clean() {
        let (_tmp, root, data) = init_repo("fold-diff-lines");
        let initial = "line 1\nline 2\nline 3\nline 4\nline 5\n";
        fs::write(root.join("file.txt"), initial).unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "initial lines"]);

        let copy = create_copy(&root, &data, "t-lines", "b-lines").unwrap();

        fs::write(copy.work.join("file.txt"), "line 1 - bot\nline 2\nline 3\nline 4\nline 5\n").unwrap();
        fs::write(root.join("file.txt"), "line 1\nline 2\nline 3\nline 4\nline 5 - human\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        let merged = fs::read_to_string(root.join("file.txt")).unwrap();
        assert!(merged.contains("line 1 - bot"));
        assert!(merged.contains("line 5 - human"));
    }

    #[test]
    fn fold_same_lines_conflict_leaves_markers_in_copy_only() {
        let (_tmp, root, data) = init_repo("fold-conflict");
        fs::write(root.join("file.txt"), "original line\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "base"]);

        let copy = create_copy(&root, &data, "t-conf", "b-conf").unwrap();

        fs::write(copy.work.join("file.txt"), "bot line\n").unwrap();
        fs::write(root.join("file.txt"), "human line\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Conflicts { files } => {
                assert!(files.contains(&"file.txt".to_string()));
            }
            other => panic!("Expected Conflicts, got {:?}", other),
        }

        let copy_content = fs::read_to_string(copy.work.join("file.txt")).unwrap();
        assert!(copy_content.contains("<<<<<<< copy"));
        assert!(copy_content.contains(">>>>>>> main"));

        let root_content = fs::read_to_string(root.join("file.txt")).unwrap();
        assert_eq!(root_content, "human line\n");

        // The moved base is saved in the copy's own copy.json, not a stray folder.
        let saved = load_copies(&data).into_iter().find(|c| c.bot == "b-conf").unwrap();
        assert_ne!(saved.base, copy.base);
        assert!(!data.join("bot-copies").join("bot-copies").exists());
    }

    #[test]
    fn fold_edit_vs_delete_conflict() {
        let (_tmp, root, data) = init_repo("fold-edit-del");
        fs::write(root.join("file.txt"), "content\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "base"]);

        let copy = create_copy(&root, &data, "t-ed", "b-ed").unwrap();

        fs::write(copy.work.join("file.txt"), "edited by bot\n").unwrap();
        fs::remove_file(root.join("file.txt")).unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Conflicts { files } => {
                assert!(files.contains(&"file.txt".to_string()));
            }
            other => panic!("Expected Conflicts, got {:?}", other),
        }
    }

    #[test]
    fn fold_new_file_both_identical_clean() {
        let (_tmp, root, data) = init_repo("fold-same-new");
        let copy = create_copy(&root, &data, "t-ident", "b-ident").unwrap();

        fs::write(copy.work.join("new.txt"), "identical\n").unwrap();
        fs::write(root.join("new.txt"), "identical\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        assert_eq!(fs::read_to_string(root.join("new.txt")).unwrap(), "identical\n");
    }

    #[test]
    fn fold_binary_both_changed_conflict() {
        let (_tmp, root, data) = init_repo("fold-bin");
        fs::write(root.join("data.bin"), [0u8, 1, 2, 0, 4]).unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "bin"]);

        let copy = create_copy(&root, &data, "t-bin", "b-bin").unwrap();

        fs::write(copy.work.join("data.bin"), [0u8, 1, 99, 0, 4]).unwrap();
        fs::write(root.join("data.bin"), [0u8, 1, 88, 0, 4]).unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Conflicts { files } => {
                assert!(files.contains(&"data.bin".to_string()));
            }
            other => panic!("Expected Conflicts, got {:?}", other),
        }
    }

    #[test]
    fn fold_keeps_human_edit_made_in_main_meanwhile() {
        let (_tmp, root, data) = init_repo("fold-human-keeps");
        fs::write(root.join("bot.txt"), "bot base\n").unwrap();
        fs::write(root.join("human.txt"), "human base\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "base"]);

        let copy = create_copy(&root, &data, "t-keep", "b-keep").unwrap();

        fs::write(copy.work.join("bot.txt"), "bot changed\n").unwrap();
        fs::write(root.join("human.txt"), "human changed\n").unwrap();
        fs::write(root.join("human2.txt"), "human added\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        assert_eq!(fs::read_to_string(root.join("bot.txt")).unwrap(), "bot changed\n");
        assert_eq!(fs::read_to_string(root.join("human.txt")).unwrap(), "human changed\n");
        assert_eq!(fs::read_to_string(root.join("human2.txt")).unwrap(), "human added\n");
    }

    #[test]
    fn fold_after_bot_commits_and_switches_branch_in_copy() {
        let (_tmp, root, data) = init_repo("fold-branch");
        let copy = create_copy(&root, &data, "t-br", "b-br").unwrap();

        let run_copy = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run_copy(&["checkout", "-b", "bot-branch"]);
        fs::write(copy.work.join("feature.txt"), "feature by bot\n").unwrap();
        run_copy(&["add", "."]);
        run_copy(&["commit", "-m", "bot feature commit"]);

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        let current_branch = run_git(&data, &root, &[], &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap();
        assert_eq!(current_branch, "main");
        assert_eq!(fs::read_to_string(root.join("feature.txt")).unwrap(), "feature by bot\n");
    }

    #[test]
    fn fold_reports_ignored_files_not_copied() {
        let (_tmp, root, data) = init_repo("fold-ignored");
        fs::write(root.join(".gitignore"), ".env\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "add gitignore"]);

        let copy = create_copy(&root, &data, "t-ign", "b-ign").unwrap();

        fs::write(copy.work.join(".env"), "SECRET=true\n").unwrap();
        fs::write(copy.work.join("allowed.txt"), "allowed\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Clean { ignored_skipped, .. } => {
                assert!(ignored_skipped.contains(&".env".to_string()));
            }
            other => panic!("Expected Clean, got {:?}", other),
        }

        let apply = merged_then_apply(&data, &copy).unwrap();
        match apply {
            FoldOutcome::Clean { ignored_skipped, .. } => {
                assert!(ignored_skipped.contains(&".env".to_string()));
            }
            other => panic!("Expected Clean, got {:?}", other),
        }

        assert!(!root.join(".env").exists(), ".env was unexpectedly copied to root");
        assert_eq!(fs::read_to_string(root.join("allowed.txt")).unwrap(), "allowed\n");
    }

    #[test]
    fn apply_returns_main_moved_when_main_changed_after_merge() {
        let (_tmp, root, data) = init_repo("fold-main-moved");
        let copy = create_copy(&root, &data, "t-mov", "b-mov").unwrap();

        fs::write(copy.work.join("bot.txt"), "bot edit\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        // Main moves after merge
        fs::write(root.join("new_main.txt"), "main edit\n").unwrap();

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert_eq!(apply, FoldOutcome::MainMoved);
    }

    #[test]
    fn apply_touches_only_changed_paths() {
        let (_tmp, root, data) = init_repo("fold-mtime");
        fs::write(root.join("untouched.txt"), "untouched\n").unwrap();
        fs::write(root.join("changed.txt"), "orig\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);

        let mtime_before = fs::metadata(root.join("untouched.txt")).unwrap().modified().unwrap();

        let copy = create_copy(&root, &data, "t-mtime", "b-mtime").unwrap();

        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(copy.work.join("changed.txt"), "changed\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        let mtime_after = fs::metadata(root.join("untouched.txt")).unwrap().modified().unwrap();
        assert_eq!(mtime_before, mtime_after, "untouched.txt mtime changed");
        assert_eq!(fs::read_to_string(root.join("changed.txt")).unwrap(), "changed\n");
    }

    #[test]
    fn fold_never_writes_over_shared_paths() {
        let (_tmp, root, data) = init_repo("fold-shared-nm");
        let pkg_dir = root.join("node_modules");
        fs::create_dir_all(&pkg_dir).unwrap();
        fs::write(pkg_dir.join("pkg.txt"), "root pkg\n").unwrap();

        let copy = create_copy(&root, &data, "t-nm", "b-nm").unwrap();
        assert!(fs::read_link(copy.work.join("node_modules")).is_ok());

        fs::write(copy.work.join("file.txt"), "normal file\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        assert!(root.join("node_modules").is_dir());
        assert!(!root.join("node_modules").is_symlink());
        assert_eq!(
            fs::read_to_string(root.join("node_modules").join("pkg.txt")).unwrap(),
            "root pkg\n"
        );
    }

    #[test]
    fn fold_handles_unusual_file_names() {
        let (_tmp, root, data) = init_repo("fold-unusual-names");
        let copy = create_copy(&root, &data, "t-unusual", "b-unusual").unwrap();

        fs::write(copy.work.join("café.txt"), "cafe content\n").unwrap();
        fs::write(copy.work.join(" lead.txt"), "lead content\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Clean { files, .. } => {
                assert!(files.contains(&"café.txt".to_string()));
                assert!(files.contains(&" lead.txt".to_string()));
            }
            other => panic!("Expected Clean, got {:?}", other),
        }

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        assert_eq!(
            fs::read_to_string(root.join("café.txt")).unwrap(),
            "cafe content\n"
        );
        assert_eq!(
            fs::read_to_string(root.join(" lead.txt")).unwrap(),
            "lead content\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fold_keeps_symlinks_as_links() {
        let (_tmp, root, data) = init_repo("fold-symlinks");
        let copy = create_copy(&root, &data, "t-symlink", "b-symlink").unwrap();

        fs::write(copy.work.join("real.txt"), "real file content\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(Path::new("real.txt"), copy.work.join("link_working.txt"))
                .unwrap();
            std::os::unix::fs::symlink(
                Path::new("non_existent.txt"),
                copy.work.join("link_dangling.txt"),
            )
            .unwrap();
        }

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Clean { .. }));

        let apply = merged_then_apply(&data, &copy).unwrap();
        assert!(matches!(apply, FoldOutcome::Clean { .. }));

        let link_working = root.join("link_working.txt");
        let link_dangling = root.join("link_dangling.txt");

        assert!(
            link_working.is_symlink(),
            "working link in root is not a symlink"
        );
        assert!(
            link_dangling.is_symlink(),
            "dangling link in root is not a symlink"
        );
        assert_eq!(
            fs::read_link(&link_working).unwrap(),
            PathBuf::from("real.txt")
        );
        assert_eq!(
            fs::read_link(&link_dangling).unwrap(),
            PathBuf::from("non_existent.txt")
        );
    }

    fn stage_directory_link_without_symlink_privileges(data: &Path, repo: &Path) {
        run_git(data, repo, &[], &["config", "core.symlinks", "false"]).unwrap();
        fs::write(repo.join("z-link"), "target-dir").unwrap();
        let blob = run_git(data, repo, &[], &["hash-object", "-w", "--", "z-link"]).unwrap();
        run_git(data, repo, &[], &["update-index", "--add", "--cacheinfo", "120000", &blob, "z-link"]).unwrap();
        let snapshot = snapshot_tree(data, repo).unwrap();
        let entry = run_git(data, repo, &[], &["ls-tree", &snapshot, "--", "z-link"]).unwrap();
        assert!(entry.starts_with("120000 "), "fixture lost symlink mode: {entry}");
    }

    #[test]
    fn snapshots_preserve_git_symlink_mode_without_os_symlink_privileges() {
        let (_tmp, root, data) = init_repo("link-index-mode");
        fs::create_dir(root.join("target-dir")).unwrap();
        stage_directory_link_without_symlink_privileges(&data, &root);
    }

    #[cfg(windows)]
    #[test]
    fn windows_merge_refuses_directory_links_before_replacing_any_files() {
        let (_tmp, root, data) = init_repo("merge-directory-link");
        fs::create_dir(root.join("target-dir")).unwrap();
        fs::write(root.join("target-dir/payload.txt"), "target payload").unwrap();
        fs::write(root.join("z-link"), "existing file").unwrap();
        fs::write(root.join("a.txt"), "before").unwrap();
        let copy = create_copy(&root, &data, "thread", "bot").unwrap();
        fs::write(root.join("a.txt"), "after").unwrap();
        stage_directory_link_without_symlink_privileges(&data, &root);

        let error = merge_main_into_copy(&data, &copy).unwrap_err();
        assert!(error.contains("symlink materialization is not supported on Windows"), "{error}");
        assert_eq!(fs::read(copy.work.join("z-link")).unwrap(), b"existing file");
        assert_eq!(fs::read(copy.work.join("a.txt")).unwrap(), b"before");
        assert_eq!(fs::read(copy.work.join("target-dir/payload.txt")).unwrap(), b"target payload");
    }

    #[cfg(windows)]
    #[test]
    fn windows_apply_refuses_directory_links_before_replacing_any_files() {
        let (_tmp, root, data) = init_repo("apply-directory-link");
        fs::create_dir(root.join("target-dir")).unwrap();
        fs::write(root.join("target-dir/payload.txt"), "target payload").unwrap();
        fs::write(root.join("z-link"), "existing file").unwrap();
        fs::write(root.join("a.txt"), "before").unwrap();
        let copy = create_copy(&root, &data, "thread", "bot").unwrap();
        fs::write(copy.work.join("a.txt"), "after").unwrap();
        stage_directory_link_without_symlink_privileges(&data, &copy.work);

        let error = merged_then_apply(&data, &copy).unwrap_err();
        assert!(error.contains("symlink materialization is not supported on Windows"), "{error}");
        assert_eq!(fs::read(root.join("z-link")).unwrap(), b"existing file");
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"before");
        assert_eq!(fs::read(root.join("target-dir/payload.txt")).unwrap(), b"target payload");
    }

    #[cfg(unix)]
    #[test]
    fn fold_never_writes_through_a_symlink_both_sides_changed() {
        let (tmp, root, data) = init_repo("fold-link-both");
        let outside_a = tmp.path().join("outside-a.txt");
        let outside_b = tmp.path().join("outside-b.txt");
        fs::write(&outside_a, "outside a\n").unwrap();
        fs::write(&outside_b, "outside b\n").unwrap();
        std::os::unix::fs::symlink(&outside_a, root.join("link")).unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "link"]);

        let copy = create_copy(&root, &data, "t-link-both", "b-link-both").unwrap();
        fs::remove_file(copy.work.join("link")).unwrap();
        std::os::unix::fs::symlink(&outside_b, copy.work.join("link")).unwrap();
        fs::remove_file(root.join("link")).unwrap();
        std::os::unix::fs::symlink(Path::new("elsewhere"), root.join("link")).unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Conflicts { files } => assert_eq!(files, vec!["link".to_string()]),
            other => panic!("Expected Conflicts, got {:?}", other),
        }
        assert_eq!(fs::read_to_string(&outside_a).unwrap(), "outside a\n");
        assert_eq!(fs::read_to_string(&outside_b).unwrap(), "outside b\n");
        assert_eq!(fs::read_link(copy.work.join("link")).unwrap(), outside_b);
        assert_eq!(fs::read_link(root.join("link")).unwrap(), PathBuf::from("elsewhere"));
    }

    #[cfg(unix)]
    #[test]
    fn fold_treats_file_type_change_as_conflict() {
        let (tmp, root, data) = init_repo("fold-type-change");
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, "outside\n").unwrap();
        fs::write(root.join("f.txt"), "one\ntwo\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "file"]);

        let copy = create_copy(&root, &data, "t-type", "b-type").unwrap();
        fs::remove_file(copy.work.join("f.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, copy.work.join("f.txt")).unwrap();
        fs::write(root.join("f.txt"), "one\ntwo changed\n").unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Conflicts { files } => assert_eq!(files, vec!["f.txt".to_string()]),
            other => panic!("Expected Conflicts, got {:?}", other),
        }
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside\n");
        assert_eq!(fs::read_link(copy.work.join("f.txt")).unwrap(), outside);
        assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "one\ntwo changed\n");
    }

    #[tokio::test]
    async fn thread_on_a_subfolder_gets_a_copy_that_lands_in_that_subfolder() {
        let (_tmp, root, data) = init_repo("subfolder-copy");
        let sub = root.join("crates").join("app");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("lib.rs"), "one\n").unwrap();
        let fold_queue = Arc::new(FoldQueue::new(data.clone()).with_quiet_duration(std::time::Duration::from_millis(10)));
        let notes = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = Arc::clone(&notes);
        let sink: Arc<dyn Fn(RoomEvent) + Send + Sync> = Arc::new(move |event| {
            if let RoomEvent::MessageAdded { message } = event { seen.lock().unwrap().push(message.text); }
        });
        let copies = BotCopies::new(
            data.clone(),
            "thread-sub".into(),
            sub.clone(),
            Arc::new(Mutex::new(None)),
            sink,
            Arc::clone(&fold_queue),
        ).with_room(open_room().1);
        let id = ParticipantId::new("bot1");
        let dir = copies.copy_for(&id).await.unwrap();
        let copy = load_copies(&data).into_iter().find(|c| c.bot == "bot1").unwrap();
        assert_eq!(copy.root, fs::canonicalize(&root).unwrap(), "the copy is of the whole project");
        assert_eq!(dir, copy.work.join("crates").join("app"), "the agent starts in the thread's folder");
        assert_eq!(
            fs::canonicalize(&copy.work).unwrap(),
            fs::canonicalize(&root).unwrap().parent().unwrap().join(".deck").join("worktrees").join("repo").join("agent-worktrees").join("agent-bot1-thread-sub"),
            "the copy sits beside the user's worktrees"
        );
        assert!(!data.join("bot-copies/thread-sub/bot1/work").exists());
        assert_eq!(copies.active_copy(&id).await, Some(apex_core::CopyGrant { path: dir.clone(), task_branch: None }));
        fs::write(dir.join("lib.rs"), "two\n").unwrap();
        fs::write(copy.work.join("outside.txt"), "root\n").unwrap();
        copies.turn_finished(&id, false, Arc::new(std::sync::atomic::AtomicBool::new(false))).await;
        assert_eq!(fs::read_to_string(sub.join("lib.rs")).unwrap(), "two\n");
        assert_eq!(fs::read_to_string(root.join("outside.txt")).unwrap(), "root\n", "outside changes come back too");
        let notes = notes.lock().unwrap();
        assert!(notes.iter().any(|n| n.contains("outside this thread's folder: outside.txt")), "{notes:?}");
        assert!(!copy.work.exists(), "the copy folder is removed");
        assert!(load_copies(&data).is_empty(), "the folded copy is removed");
    }

    /// An open thread with an empty transcript, for tests that read the
    /// notes the fold queue posts into it.
    fn open_room() -> (Arc<AsyncMutex<Room>>, RoomLookup) {
        let room = Arc::new(AsyncMutex::new(Room::new(vec![], apex_core::RoomOptions::default())));
        let lookup: RoomLookup = Arc::new({ let room = Arc::clone(&room); move || Some(Arc::clone(&room)) });
        (room, lookup)
    }

    fn plain_copies(data: &Path, thread: &str, root: &Path) -> BotCopies {
        BotCopies::new(
            data.to_path_buf(),
            thread.into(),
            root.to_path_buf(),
            Arc::new(Mutex::new(None)),
            Arc::new(|_| {}),
            Arc::new(FoldQueue::new(data.to_path_buf())),
        )
    }

    #[tokio::test]
    async fn next_turn_waits_for_the_last_copy_to_fold_instead_of_reusing_it() {
        let (_tmp, root, data) = init_repo("folding-not-adopted");
        let mut old = create_copy(&root, &data, "t-fold", "bot1").unwrap();
        old.state = CopyState::Folding;
        save_state(&data, &old).unwrap();
        let copies = plain_copies(&data, "t-fold", &root);
        let id = ParticipantId::new("bot1");
        assert_eq!(copies.active_copy(&id).await, None, "a folding copy is not this turn's");
        let (fold_data, fold_copy) = (data.clone(), old.clone());
        let fold = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            tokio::task::spawn_blocking(move || remove_copy(&fold_data, &fold_copy)).await.unwrap().unwrap();
        });
        let dir = copies.copy_for(&id).await.unwrap();
        fold.await.unwrap();
        assert_eq!(dir, old.work, "a fresh copy is made in the same place once the fold is done");
        assert!(dir.is_dir(), "the new copy survives the old copy's cleanup");
        let copy = load_copies(&data).into_iter().find(|c| c.bot == "bot1").unwrap();
        assert_eq!(copy.state, CopyState::Working);
    }

    #[tokio::test]
    async fn a_dead_copy_record_does_not_block_new_copies() {
        let (_tmp, root, data) = init_repo("dead-record");
        let mut old = create_copy(&root, &data, "t-dead", "bot1").unwrap();
        fs::remove_dir_all(&old.work).unwrap();
        old.state = CopyState::NeedsYou { reason: "Cannot resolve path: No such file or directory (os error 2)".into() };
        save_state(&data, &old).unwrap();
        let copies = plain_copies(&data, "t-dead", &root);
        let dir = copies.copy_for(&ParticipantId::new("bot1")).await.unwrap();
        assert!(dir.is_dir());
        let copy = load_copies(&data).into_iter().find(|c| c.bot == "bot1").unwrap();
        assert_eq!(copy.state, CopyState::Working);
    }

    #[tokio::test]
    async fn a_kept_copy_that_needs_you_says_so() {
        let (_tmp, root, data) = init_repo("kept-needs-you");
        let mut old = create_copy(&root, &data, "t-kept", "bot1").unwrap();
        old.state = CopyState::NeedsYou { reason: "merge conflicts".into() };
        save_state(&data, &old).unwrap();
        let copies = plain_copies(&data, "t-kept", &root);
        let err = copies.copy_for(&ParticipantId::new("bot1")).await.unwrap_err();
        assert!(err.contains("needs you in the Worktrees tab: merge conflicts"), "{err}");
        assert!(old.work.is_dir(), "the kept copy is left for the user");
    }

    #[tokio::test]
    async fn folding_a_copy_whose_folder_is_gone_just_forgets_it() {
        let (_tmp, root, data) = init_repo("fold-gone");
        let copy = create_copy(&root, &data, "t-gone", "bot1").unwrap();
        fs::remove_dir_all(&copy.work).unwrap();
        let notes = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = Arc::clone(&notes);
        let queue = Arc::new(FoldQueue::new(data.clone()));
        queue.enqueue(FoldTask {
            thread: "t-gone".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(move |e| if let RoomEvent::MessageAdded { message } = e { seen.lock().unwrap().push(message.text); }),
            reconcile: None,
            room: None,
        });
        queue.wait_idle().await;
        assert!(load_copies(&data).is_empty(), "no record is left to block the next copy");
        assert!(notes.lock().unwrap().is_empty(), "no misleading 'kept in the Worktrees tab' note");
    }

    #[tokio::test]
    async fn an_unchanged_copy_is_removed_without_a_fold() {
        let (_tmp, root, data) = init_repo("fold-unchanged");
        // Work in the main folder that isn't this agent's: the copy's base holds it.
        fs::write(root.join("theirs.txt"), "theirs").unwrap();
        let copy = create_copy(&root, &data, "t-same", "bot").unwrap();
        // Someone else holds the editor slot throughout. A fold would wait for
        // it (and then run the project check); an unchanged copy needs neither.
        let held = Some(ParticipantId::new("someone-else"));
        let editor = Arc::new(Mutex::new(held.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let queue = Arc::new(FoldQueue::new(data.clone()));
        queue.enqueue(FoldTask {
            thread: "t-same".into(),
            copy: copy.clone(),
            editor_handle: Arc::clone(&editor),
            event_sink: Arc::new(move |e| seen.lock().unwrap().push(e)),
            reconcile: None,
            room: None,
        });
        tokio::time::timeout(std::time::Duration::from_secs(20), queue.wait_idle())
            .await
            .expect("an unchanged copy is removed without waiting for the editor slot");
        assert!(load_copies(&data).is_empty(), "no record is left");
        assert!(!copy.work.exists(), "the copy folder is gone");
        assert_eq!(*editor.lock().unwrap(), held, "the editor slot was never taken");
        assert!(events.lock().unwrap().is_empty(), "nothing to report: {:?}", events.lock().unwrap());
        assert_eq!(fs::read_to_string(root.join("theirs.txt")).unwrap(), "theirs", "the main folder is untouched");
    }

    #[test]
    fn untracked_thread_folder_gets_no_copy() {
        let (_tmp, root, data) = init_repo("subfolder-untracked");
        let empty = root.join("empty");
        fs::create_dir_all(&empty).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let copies = BotCopies::new(
            data.clone(),
            "thread-empty".into(),
            empty,
            Arc::new(Mutex::new(None)),
            Arc::new(|_| {}),
            Arc::new(FoldQueue::new(data.clone())),
        );
        let err = rt.block_on(copies.copy_for(&ParticipantId::new("bot1"))).unwrap_err();
        assert!(err.contains("doesn't track"), "{err}");
        assert!(load_copies(&data).is_empty(), "the half-made copy is cleaned up");
    }

    #[tokio::test]
    async fn two_writers_same_thread_both_land_in_main() {
        let (_tmp, root, data) = init_repo("two-writers-land");
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));

        struct FileWriterBot {
            id: ParticipantId,
            root: PathBuf,
            file: String,
            content: String,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for FileWriterBot {
            fn config(&self) -> &apex_core::ParticipantConfig {
                Box::leak(Box::new(apex_core::ParticipantConfig {
                    can_read_images: false,
                    id: self.id.clone(),
                    display_name: self.id.as_str().to_string(),
                    backend: apex_core::Backend::Scripted { lines: vec![] },
                    persona: String::new(),
                    access: apex_core::Access::Full,
                    effort: None,
                    speed: None,
                    voice: None,
                    appearance: None,
                    media: None,
                }))
            }
            async fn respond(
                &self,
                request: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                let write_dir = request.cwd.unwrap_or_else(|| self.root.clone());
                fs::write(write_dir.join(&self.file), &self.content).unwrap();
                Ok(apex_core::Reply::text("done"))
            }
        }

        struct HoldFirstUntilSecondStarts {
            tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
            rx: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
        }
        impl apex_core::TurnStartHook for HoldFirstUntilSecondStarts {
            fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> futures::future::BoxFuture<'a, ()> {
                Box::pin(async move {
                    if id.as_str() == "A" {
                        let rx = self.rx.lock().unwrap().take();
                        if let Some(rx) = rx {
                            let _ = rx.await;
                        }
                    } else if id.as_str() == "B" {
                        let tx = self.tx.lock().unwrap().take();
                        if let Some(tx) = tx {
                            let _ = tx.send(());
                        }
                    }
                })
            }
        }

        let (tx, rx) = tokio::sync::oneshot::channel();
        let bot_a = Arc::new(FileWriterBot {
            id: ParticipantId::new("A"),
            root: root.clone(),
            file: "a.txt".into(),
            content: "content a from bot A\n".into(),
        });
        let bot_b = Arc::new(FileWriterBot {
            id: ParticipantId::new("B"),
            root: root.clone(),
            file: "b.txt".into(),
            content: "content b from bot B\n".into(),
        });

        let room = apex_core::Room::new(
            vec![bot_a, bot_b],
            apex_core::RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink_events = events.clone();
        let sink = Arc::new(move |event| sink_events.lock().unwrap().push(event));

        let mut concurrent = apex_core::ConcurrentRoom::new(room)
            .with_turn_start(Arc::new(HoldFirstUntilSecondStarts {
                tx: Mutex::new(Some(tx)),
                rx: Mutex::new(Some(rx)),
            }));
        let bot_copies = Arc::new(BotCopies::new(
            data.clone(),
            "thread-two-writers".into(),
            root.clone(),
            concurrent.editor_handle(),
            sink.clone(),
            Arc::clone(&fold_queue),
        ));
        concurrent = concurrent.with_copies(bot_copies);

        let s = move |e| (sink)(e);
        let batch = concurrent.begin_post("start", None, &s).await.unwrap();
        concurrent.run(batch, &s).await;

        fold_queue.wait_idle().await;

        assert_eq!(
            fs::read_to_string(root.join("a.txt")).unwrap(),
            "content a from bot A\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("b.txt")).unwrap(),
            "content b from bot B\n"
        );
        assert!(load_copies(&data).is_empty(), "Copy was not removed after fold");
    }

    #[tokio::test]
    async fn fold_waits_for_main_editor_to_finish() {
        let (_tmp, root, data) = init_repo("fold-waits-editor");
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));

        let (a_hold_tx, a_hold_rx) = tokio::sync::oneshot::channel();
        let a_hold_rx = Arc::new(tokio::sync::Mutex::new(Some(a_hold_rx)));

        let (b_started_tx, b_started_rx) = tokio::sync::oneshot::channel();
        let b_started_tx = Arc::new(Mutex::new(Some(b_started_tx)));

        struct WaitingBotA {
            rx: Arc<tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for WaitingBotA {
            fn config(&self) -> &apex_core::ParticipantConfig {
                Box::leak(Box::new(apex_core::ParticipantConfig {
                    can_read_images: false,
                    id: ParticipantId::new("A"),
                    display_name: "A".into(),
                    backend: apex_core::Backend::Scripted { lines: vec![] },
                    persona: String::new(),
                    access: apex_core::Access::Full,
                    effort: None,
                    speed: None,
                    voice: None,
                    appearance: None,
                    media: None,
                }))
            }
            async fn respond(
                &self,
                _: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                let rx = self.rx.lock().await.take();
                if let Some(rx) = rx {
                    let _ = rx.await;
                }
                Ok(apex_core::Reply::text("done A"))
            }
        }

        struct FastBotB {
            file: String,
            content: String,
            started: Arc<Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
        }
        #[async_trait::async_trait]
        impl apex_core::Participant for FastBotB {
            fn config(&self) -> &apex_core::ParticipantConfig {
                Box::leak(Box::new(apex_core::ParticipantConfig {
                    can_read_images: false,
                    id: ParticipantId::new("B"),
                    display_name: "B".into(),
                    backend: apex_core::Backend::Scripted { lines: vec![] },
                    persona: String::new(),
                    access: apex_core::Access::Full,
                    effort: None,
                    speed: None,
                    voice: None,
                    appearance: None,
                    media: None,
                }))
            }
            async fn respond(
                &self,
                request: apex_core::TurnRequest,
                _: apex_core::DeltaSink<'_>,
            ) -> Result<apex_core::Reply, apex_core::ParticipantError> {
                let write_dir = request.cwd.expect("B should have received a copy cwd");
                fs::write(write_dir.join(&self.file), &self.content).unwrap();
                let started = self.started.lock().unwrap().take();
                if let Some(tx) = started {
                    let _ = tx.send(());
                }
                Ok(apex_core::Reply::text("done B"))
            }
        }

        let bot_a = Arc::new(WaitingBotA { rx: a_hold_rx });
        let bot_b = Arc::new(FastBotB {
            file: "b_folded.txt".into(),
            content: "folded content\n".into(),
            started: b_started_tx,
        });

        let room = apex_core::Room::new(
            vec![bot_a, bot_b],
            apex_core::RoomOptions { policy: apex_core::TurnPolicy::Everyone, max_bot_hops: Some(0), ..Default::default() },
        );
        let sink = Arc::new(|_| {});
        let mut concurrent = apex_core::ConcurrentRoom::new(room);
        let bot_copies = Arc::new(BotCopies::new(
            data.clone(),
            "thread-waits".into(),
            root.clone(),
            concurrent.editor_handle(),
            sink.clone(),
            Arc::clone(&fold_queue),
        ));
        concurrent = concurrent.with_copies(bot_copies);

        let s = move |e| (sink)(e);
        let batch = concurrent.begin_post("start", None, &s).await.unwrap();
        let handle = tokio::spawn(async move {
            concurrent.run(batch, &s).await;
        });

        // Wait until B has finished writing its file and ended its turn
        let _ = b_started_rx.await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        // While A is still holding the editor, B's fold should not have applied to main yet
        assert!(
            !root.join("b_folded.txt").exists(),
            "B's file was applied to main before A released the editor slot"
        );

        // Now release A so it finishes its turn and releases the editor slot
        let _ = a_hold_tx.send(());
        let _ = handle.await;

        fold_queue.wait_idle().await;

        // Now B's fold must have been applied to main
        assert!(
            root.join("b_folded.txt").exists(),
            "B's file was not applied after editor was released"
        );
        assert_eq!(
            fs::read_to_string(root.join("b_folded.txt")).unwrap(),
            "folded content\n"
        );
    }

    /// A repo whose `review` branch lacks `later.txt` and the person's
    /// uncommitted work, with an agent's copy of its main folder.
    fn copy_beside_a_review_branch(name: &str) -> (Temp, PathBuf, PathBuf, BotCopy) {
        let (tmp, root, data) = init_repo(name);
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        run(&["branch", "review"]);
        fs::write(root.join("later.txt"), "committed later\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "later"]);
        fs::write(root.join("later.txt"), "uncommitted edit\n").unwrap();
        fs::write(root.join("notes.txt"), "never committed\n").unwrap();
        let copy = create_copy(&root, &data, "t1", "bot1").unwrap();
        (tmp, root, data, copy)
    }

    /// Applies the copy as it is, as the fold queue does when no check changed it.
    fn merged_then_apply(data: &Path, copy: &BotCopy) -> Result<FoldOutcome, String> {
        apply_copy_to_main(data, copy, &snapshot_tree(data, &copy.work)?)
    }

    fn switch_copy(copy: &BotCopy, to: &str) {
        let out = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work).args(["checkout", "--detach", to]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[tokio::test]
    async fn a_copy_left_on_another_branch_never_deletes_uncommitted_files() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("fold-switched");
        switch_copy(&copy, "review");
        assert!(!copy.work.join("notes.txt").exists());

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = {
            let ev = Arc::clone(&events);
            Arc::new(move |e| ev.lock().unwrap().push(e))
        };
        let (_room, lookup) = open_room();
        fold_queue.enqueue(FoldTask {
            thread: "t1".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: ev_sink,
            reconcile: None,
            room: Some(lookup),
        });
        fold_queue.wait_idle().await;

        assert_eq!(fs::read_to_string(root.join("notes.txt")).ok().as_deref(), Some("never committed\n"));
        assert_eq!(fs::read_to_string(root.join("later.txt")).ok().as_deref(), Some("uncommitted edit\n"));
        assert!(copy.work.exists(), "the copy is kept");
        assert!(matches!(&load_copies(&data)[0].state, CopyState::NeedsYou { reason } if reason == LEFT_START));
        assert!(events.lock().unwrap().iter().any(|e| matches!(e, RoomEvent::MessageAdded { message } if message.text.contains("no longer builds on"))), "the person is told");
    }

    #[test]
    fn a_merge_refuses_a_switched_copy_before_touching_it() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("merge-switched");
        switch_copy(&copy, "review");
        // The merge would write this into the copy.
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        assert_eq!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::LeftStart { back_to: Some(copy.base.clone()) });
        assert!(!copy.work.join("new.txt").exists());
        assert_eq!(load_copies(&data)[0].base, copy.base);
    }

    #[test]
    fn a_switch_after_the_merge_changes_nothing_in_main() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("apply-switched");
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        let FoldOutcome::Clean { snapshot, .. } = merge_main_into_copy(&data, &copy).unwrap() else { panic!() };
        switch_copy(&copy, "review");
        assert!(matches!(apply_copy_to_main(&data, &copy, &snapshot).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(fs::read_to_string(root.join("bot.txt")).unwrap(), "by the agent\n");
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "never committed\n");
        assert_eq!(fs::read_to_string(root.join("later.txt")).unwrap(), "uncommitted edit\n");
    }

    #[test]
    fn a_fold_never_reads_a_copy_git_is_halfway_through_switching() {
        let (_tmp, _root, data, copy) = copy_beside_a_review_branch("half-switched");
        // Git replaces the files under its index lock and moves HEAD last.
        let git_dir = PathBuf::from(run_git(&data, &copy.work, &[], &["rev-parse", "--absolute-git-dir"]).unwrap());
        fs::write(git_dir.join("index.lock"), "").unwrap();
        fs::remove_file(copy.work.join("notes.txt")).unwrap();
        assert!(merge_main_into_copy(&data, &copy).unwrap_err().contains("Git is still changing its copy"));
        fs::remove_file(git_dir.join("index.lock")).unwrap();
        switch_copy(&copy, "review");
        assert_eq!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::LeftStart { back_to: Some(copy.base.clone()) });
    }

    #[test]
    fn a_switch_that_stopped_before_moving_head_is_refused() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("stopped-switch");
        let git = |args: &[&str]| run_git(&data, &copy.work, &[], args).unwrap();
        // Work the agent committed and then staged again is still its own.
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        git(&["add", "bot.txt"]);
        git(&["-c", "user.name=a", "-c", "user.email=a@b", "commit", "-qm", "work"]);
        git(&["reset", "-q", "--soft", &copy.base]);
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        // The files and index of the other branch, with HEAD still at the start.
        git(&["read-tree", "--reset", "-u", "review"]);
        assert_eq!(git(&["rev-parse", "HEAD"]), copy.base);
        assert!(!copy.work.join("notes.txt").exists());
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::LeftStart { .. }));
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "never committed\n");
    }

    #[test]
    fn going_back_to_the_start_never_undoes_what_main_gained_meanwhile() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("back-after-merge");
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        fs::write(root.join("notes.txt"), "newer\n").unwrap();
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        switch_copy_hard(&copy, "review");
        // Nobody is told to go back to files that lack what was merged since.
        assert_eq!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::LeftStart { back_to: None });
        for lost in ["notes.txt", "new.txt"] {
            switch_copy_hard(&copy, &copy.base);
            for kept in ["notes.txt", "new.txt"].into_iter().filter(|kept| *kept != lost) {
                fs::copy(root.join(kept), copy.work.join(kept)).unwrap();
            }
            assert_eq!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::LeftStart { back_to: None }, "{lost}");
            let _ = fs::remove_file(copy.work.join("new.txt"));
        }
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "newer\n");
        assert_eq!(fs::read_to_string(root.join("new.txt")).unwrap(), "added meanwhile\n");
    }

    fn switch_copy_hard(copy: &BotCopy, to: &str) {
        let out = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work).args(["checkout", "--force", "--detach", to]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let out = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work).args(["clean", "-fdq", "-e", "bot.txt"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn a_copy_from_an_earlier_deck_finds_its_start_after_a_merge() {
        let (_tmp, root, data, mut copy) = copy_beside_a_review_branch("older-copy");
        let start = copy.start.take().unwrap();
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        let saved = load_copies(&data).remove(0);
        assert!(saved.start.is_none() && saved.base != start);
        assert!(matches!(merge_main_into_copy(&data, &saved).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(start_of(&copy_git_dir(&data, &saved).unwrap(), &saved), start);
    }

    /// What a project check may do to the copy: undo edits, remove files, add its own.
    fn check_that_cleans(copy: &BotCopy) {
        for args in [&["checkout", "-q", "--", "."][..], &["clean", "-fdq"]] {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&copy.work).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        fs::remove_file(copy.work.join("seed.txt")).unwrap();
        fs::write(copy.work.join("report.txt"), "by the check\n").unwrap();
    }

    fn assert_only_the_agents_work_landed(root: &Path) {
        let read = |name: &str| fs::read_to_string(root.join(name)).ok();
        assert_eq!(read("seed.txt").as_deref(), Some("edited by the agent\n"));
        assert_eq!(read("new.txt").as_deref(), Some("added meanwhile\n"));
        assert_eq!(read("notes.txt").as_deref(), Some("never committed\n"));
        assert_eq!(read("later.txt"), None, "what the agent deleted still goes");
        assert_eq!(read("report.txt"), None);
    }

    #[test]
    fn what_a_project_check_does_to_the_copy_never_reaches_main() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("check-cleans");
        fs::remove_file(copy.work.join("later.txt")).unwrap();
        fs::write(copy.work.join("seed.txt"), "edited by the agent\n").unwrap();
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        let FoldOutcome::Clean { snapshot, .. } = merge_main_into_copy(&data, &copy).unwrap() else { panic!() };
        begin_check(&data, &copy, &snapshot).unwrap();
        check_that_cleans(&copy);
        // Main moved during the check, so the merge runs again.
        fs::write(root.join("moved.txt"), "moved\n").unwrap();
        assert_eq!(apply_copy_to_main(&data, &copy, &snapshot).unwrap(), FoldOutcome::MainMoved);
        let FoldOutcome::Clean { snapshot, .. } = merge_main_into_copy(&data, &copy).unwrap() else { panic!() };
        // The next check cleans up too, and nothing puts it back before the apply.
        check_that_cleans(&copy);
        assert!(matches!(apply_copy_to_main(&data, &copy, &snapshot).unwrap(), FoldOutcome::Clean { .. }));
        assert_only_the_agents_work_landed(&root);
        assert!(root.join("moved.txt").exists());
    }

    #[tokio::test]
    async fn a_check_deck_was_closed_during_is_undone_first() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("check-stopped");
        fs::remove_file(copy.work.join("later.txt")).unwrap();
        fs::write(copy.work.join("seed.txt"), "edited by the agent\n").unwrap();
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        let FoldOutcome::Clean { snapshot, .. } = merge_main_into_copy(&data, &copy).unwrap() else { panic!() };
        begin_check(&data, &copy, &snapshot).unwrap();
        check_that_cleans(&copy);
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        fold_queue.enqueue(FoldTask {
            thread: "t1".into(),
            copy: recover_unfolded_copies(&data).remove(0),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;
        assert!(load_copies(&data).is_empty(), "{:?}", load_copies(&data));
        assert_only_the_agents_work_landed(&root);
        assert!(run_git(&data, &root, &[], &["for-each-ref", "refs/apex-copies"]).unwrap().is_empty(), "no refs are left behind");
    }

    #[tokio::test]
    async fn an_agent_whose_folder_is_missing_on_the_branch_stays_in_its_copy() {
        let (_tmp, root, data) = init_repo("missing-folder");
        run_git(&data, &root, &[], &["branch", "review"]).unwrap();
        fs::create_dir_all(root.join("crates/app")).unwrap();
        fs::write(root.join("crates/app/main.rs"), "fn main() {}\n").unwrap();
        let copy = create_copy(&root, &data, "t1", "bot1").unwrap();
        switch_copy(&copy, "review");
        let copies = BotCopies::new(data.clone(), "t1".into(), root.join("crates/app"), Arc::new(Mutex::new(None)), Arc::new(|_| {}), Arc::new(FoldQueue::new(data.clone())));
        let id = ParticipantId::new("bot1");
        // Read from disk first, then from memory.
        for _ in 0..2 {
            assert_eq!(copies.active_copy(&id).await.expect("never the shared folder").path, copy.work);
            assert_eq!(copies.copy_for(&id).await.unwrap(), copy.work);
        }
    }

    #[tokio::test]
    async fn a_merged_copy_still_folds_after_a_restart() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("restart-merged");
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        // Deck stops here; what it reads back has the moved base.
        let recovered = recover_unfolded_copies(&data).remove(0);
        assert_ne!(recovered.base, copy.base);
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        fold_queue.enqueue(FoldTask {
            thread: "t1".into(),
            copy: recovered,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;
        assert!(load_copies(&data).is_empty(), "{:?}", load_copies(&data));
        assert_eq!(fs::read_to_string(root.join("bot.txt")).unwrap(), "by the agent\n");
        assert_eq!(fs::read_to_string(root.join("new.txt")).unwrap(), "added meanwhile\n");
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "never committed\n");
    }

    #[tokio::test]
    async fn an_agent_told_to_go_back_can_still_fold() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("sent-back");
        switch_copy(&copy, "review");
        let told = Arc::new(Mutex::new(String::new()));
        let starter: ReconcileStarter = {
            let told = Arc::clone(&told);
            Arc::new(move |_, _, message| {
                *told.lock().unwrap() = message;
                Box::pin(async { Ok(()) })
            })
        };
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let fold = |copy: BotCopy| fold_queue.enqueue(FoldTask {
            thread: "t1".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: Some(Arc::clone(&starter)),
            room: None,
        });
        fold(copy.clone());
        fold_queue.wait_idle().await;
        let command = format!("git -C \"{}\" checkout --detach {}", crate::assistant_git::external_path(&copy.work).display(), copy.base);
        assert!(told.lock().unwrap().contains(&command), "the agent is told where to go back to, and in which folder");
        let kept = load_copies(&data).remove(0);
        assert!(adoptable(&kept.state), "its next turn runs in the same copy");

        switch_copy(&copy, &copy.base);
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        fold(kept);
        fold_queue.wait_idle().await;
        assert!(load_copies(&data).is_empty());
        assert_eq!(fs::read_to_string(root.join("bot.txt")).unwrap(), "by the agent\n");
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "never committed\n");
    }

    #[test]
    fn a_copy_switched_away_and_back_still_folds() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("fold-back");
        switch_copy(&copy, "review");
        switch_copy(&copy, &copy.base);
        fs::write(copy.work.join("bot.txt"), "by the agent\n").unwrap();
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(fs::read_to_string(root.join("bot.txt")).unwrap(), "by the agent\n");
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "never committed\n");
    }

    #[tokio::test]
    async fn fold_error_marks_needs_you_and_tells_the_chat() {
        let (_tmp, root, data) = init_repo("fold-err");
        let copy = create_copy(&root, &data, "t1", "bot1").unwrap();
        // Make the merge fail: the copy's folder is still there but no longer a checkout.
        fs::remove_file(copy.work.join(".git")).unwrap();

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = {
            let ev = Arc::clone(&events);
            Arc::new(move |e| ev.lock().unwrap().push(e))
        };
        let (room, lookup) = open_room();
        let task = FoldTask {
            thread: "t1".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: ev_sink,
            reconcile: None,
            room: Some(lookup),
        };
        fold_queue.enqueue(task);
        fold_queue.wait_idle().await;

        let copies = load_copies(&data);
        assert_eq!(copies.len(), 1);
        match &copies[0].state {
            CopyState::NeedsYou { reason } => {
                assert!(!reason.is_empty(), "reason should not be empty");
            }
            s => panic!("expected NeedsYou state, got {:?}", s),
        }

        let evs = events.lock().unwrap();
        let note = evs.iter().find(|e| matches!(e, RoomEvent::MessageAdded { .. }));
        assert!(note.is_some(), "chat line was not posted");
        if let Some(RoomEvent::MessageAdded { message }) = note {
            assert!(message.text.contains("bot1"));
            assert!(message.text.contains("Worktrees tab"));
            assert_eq!(room.lock().await.transcript(), std::slice::from_ref(message), "the note is the thread's first message, numbered 0");
        }
    }

    #[tokio::test]
    async fn a_note_for_a_thread_that_is_not_open_is_not_shown_with_a_made_up_number() {
        let (_tmp, root, data) = init_repo("fold-err-closed");
        let copy = create_copy(&root, &data, "t-closed", "bot1").unwrap();
        fs::remove_file(copy.work.join(".git")).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        fold_queue.enqueue(FoldTask {
            thread: "t-closed".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: { let ev = Arc::clone(&events); Arc::new(move |e| ev.lock().unwrap().push(e)) },
            reconcile: None,
            room: Some(Arc::new(|| None)),
        });
        fold_queue.wait_idle().await;
        assert!(matches!(load_copies(&data)[0].state, CopyState::NeedsYou { .. }), "the Worktrees tab still says it needs you");
        assert!(!events.lock().unwrap().iter().any(|e| matches!(e, RoomEvent::MessageAdded { .. })), "no message without a transcript to number it in");
    }

    #[tokio::test]
    async fn fold_retries_after_main_goes_quiet() {
        let (_tmp, root, data) = init_repo("fold-quiet");
        let copy = create_copy(&root, &data, "t-quiet", "bot-q").unwrap();
        fs::write(copy.work.join("from_copy.txt"), "copy content").unwrap();

        // Spawn a background task that keeps writing to main's seed.txt every 100ms for ~1s
        let root_bg = root.clone();
        let bg_handle = tokio::spawn(async move {
            for i in 0..10 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                fs::write(root_bg.join("seed.txt"), format!("bg edit {i}\n")).unwrap();
            }
        });

        // Use a fold queue with quiet duration 500ms so the test runs promptly
        let fold_queue = Arc::new(
            FoldQueue::new(data.clone()).with_quiet_duration(std::time::Duration::from_millis(500)),
        );
        let task = FoldTask {
            thread: "t-quiet".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        };
        fold_queue.enqueue(task);

        let _ = bg_handle.await;
        fold_queue.wait_idle().await;

        assert!(
            root.join("from_copy.txt").exists(),
            "from_copy.txt was not folded into main"
        );
        assert_eq!(
            fs::read_to_string(root.join("from_copy.txt")).unwrap(),
            "copy content"
        );
        let seed = fs::read_to_string(root.join("seed.txt")).unwrap();
        assert!(seed.starts_with("bg edit"), "human edit in seed.txt was lost");
    }

    #[tokio::test]
    async fn clash_starts_reconcile_turn_for_second_bot_only() {
        let (_tmp, root, data) = init_repo("clash-reconcile");
        fs::write(root.join("seed.txt"), "line 1\nline 2\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "seed.txt"]);
        run(&["commit", "-m", "seed base"]);

        let copy = create_copy(&root, &data, "thread-clash", "bot2").unwrap();
        fs::write(copy.work.join("seed.txt"), "line 1 bot2\nline 2\n").unwrap();

        // Main is modified concurrently
        fs::write(root.join("seed.txt"), "line 1 human\nline 2\n").unwrap();

        let reconcile_calls = Arc::new(Mutex::new(Vec::new()));
        let reconcile_mock: ReconcileStarter = {
            let calls = Arc::clone(&reconcile_calls);
            Arc::new(move |thread, bot, msg| {
                let calls = Arc::clone(&calls);
                Box::pin(async move {
                    calls.lock().unwrap().push((thread, bot, msg));
                    Ok(())
                })
            })
        };

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let task = FoldTask {
            thread: "thread-clash".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: Some(reconcile_mock),
            room: None,
        };
        fold_queue.enqueue(task);
        fold_queue.wait_idle().await;

        let calls = reconcile_calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "reconcile should be started once");
        assert_eq!(calls[0].0, "thread-clash");
        assert_eq!(calls[0].1.as_str(), "bot2");
        assert!(calls[0].2.contains("Your changes clash with work already in the main folder. Fix seed.txt in your copy (conflict markers are in the files), then end your turn."));

        let copies = load_copies(&data);
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0].state, CopyState::Reconciling { attempt: 1, files: vec!["seed.txt".to_string()] });
        // Markers left in the copy only
        let copy_seed = fs::read_to_string(copy.work.join("seed.txt")).unwrap();
        assert!(copy_seed.contains("<<<<<<<"), "copy should have conflict markers");
        let main_seed = fs::read_to_string(root.join("seed.txt")).unwrap();
        assert_eq!(main_seed, "line 1 human\nline 2\n", "main should remain untouched");
    }

    #[tokio::test]
    async fn reconciled_copy_folds_on_retry() {
        let (_tmp, root, data) = init_repo("clash-fix-retry");
        fs::write(root.join("seed.txt"), "line 1\nline 2\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "seed.txt"]);
        run(&["commit", "-m", "seed base"]);

        let copy = create_copy(&root, &data, "t-fix", "bot-fix").unwrap();
        fs::write(copy.work.join("seed.txt"), "line 1 bot\nline 2\n").unwrap();
        fs::write(root.join("seed.txt"), "line 1 human\nline 2\n").unwrap();

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let queue_clone = Arc::clone(&fold_queue);
        let copy_work = copy.work.clone();
        let data_clone = data.clone();
        let reconcile_starter: ReconcileStarter = Arc::new(move |thread, bot, _msg| {
            let copy_work = copy_work.clone();
            let data_clone = data_clone.clone();
            let queue = Arc::clone(&queue_clone);
            Box::pin(async move {
                // Bot resolves the conflict in copy
                fs::write(copy_work.join("seed.txt"), "line 1 resolved\nline 2\n").unwrap();
                let mut c = load_copies(&data_clone).into_iter().find(|c| c.thread == thread && c.bot == bot.as_str()).unwrap();
                c.state = CopyState::Folding;
                save_state(&data_clone, &c).unwrap();
                queue.enqueue(FoldTask {
                    thread,
                    copy: c,
                    editor_handle: Arc::new(Mutex::new(None)),
                    event_sink: Arc::new(|_| {}),
                    reconcile: None,
                    room: None,
                });
                Ok(())
            })
        });

        fold_queue.enqueue(FoldTask {
            thread: "t-fix".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: Some(reconcile_starter),
            room: None,
        });
        fold_queue.wait_idle().await;

        let main_seed = fs::read_to_string(root.join("seed.txt")).unwrap();
        assert_eq!(main_seed, "line 1 resolved\nline 2\n");
        assert!(load_copies(&data).is_empty(), "clean fold removes the copy");
    }

    fn git_base(data: &Path, copy: &BotCopy) -> String {
        run_git(data, &copy.root, &[], &["rev-parse", &base_ref(copy)]).unwrap()
    }

    /// Folds the saved record, as the end of a turn does; the agent changes nothing meanwhile.
    async fn fold_saved(data: &Path) {
        let fold_queue = Arc::new(FoldQueue::new(data.to_path_buf()));
        fold_queue.enqueue(FoldTask {
            thread: "t1".into(),
            copy: load_copies(data).remove(0),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: Some(Arc::new(|_, _, _| Box::pin(async { Ok(()) }))),
            room: None,
        });
        fold_queue.wait_idle().await;
    }

    /// An agent and the person edit the same line, and the person adds a file.
    fn clashing_copy(name: &str) -> (Temp, PathBuf, PathBuf, BotCopy) {
        let (tmp, root, data) = init_repo(name);
        let copy = create_copy(&root, &data, "t1", "bot1").unwrap();
        fs::write(copy.work.join("seed.txt"), "by the agent\n").unwrap();
        fs::write(root.join("seed.txt"), "by the person\n").unwrap();
        fs::write(root.join("extra.txt"), "uncommitted\n").unwrap();
        (tmp, root, data, copy)
    }

    #[tokio::test]
    async fn the_merged_base_outlives_a_send_back_a_retry_and_needs_you() {
        let (_tmp, _root, data, copy) = clashing_copy("base-kept");
        for attempt in [Some(1), Some(2), None] {
            fold_saved(&data).await;
            let saved = load_copies(&data).remove(0);
            assert_eq!(saved.base, git_base(&data, &saved), "{attempt:?}");
            assert_ne!(saved.base, copy.base);
            match (attempt, saved.state) {
                (Some(want), CopyState::Reconciling { attempt, .. }) => assert_eq!(attempt, want),
                (None, CopyState::NeedsYou { .. }) => {}
                (_, state) => panic!("{attempt:?}: {state:?}"),
            }
        }
    }

    #[test]
    fn an_old_wrong_base_is_corrected_at_the_next_merge() {
        let (_tmp, root, data, copy) = copy_beside_a_review_branch("old-wrong-base");
        fs::write(root.join("new.txt"), "added meanwhile\n").unwrap();
        merge_main_into_copy(&data, &copy).unwrap();
        let merged = git_base(&data, &copy);
        // Nothing new in main, and then a merge that fails.
        for fails in [false, true] {
            save_state(&data, &copy).unwrap();
            if fails {
                fs::write(copy_git_dir(&data, &copy).unwrap().join("index.lock"), "").unwrap();
            }
            let mut record = copy.clone();
            assert_eq!(merge_and_record(&data, &mut record).is_err(), fails);
            assert_eq!(record.base, merged);
            assert_eq!(load_copies(&data)[0].base, merged);
        }
    }

    #[tokio::test]
    async fn dropping_every_edit_after_a_clash_removes_the_copy_quietly() {
        let (_tmp, root, data, copy) = clashing_copy("dropped-after-clash");
        fold_saved(&data).await;
        switch_copy_hard(&copy, &copy.base);
        fold_saved(&data).await;
        assert!(load_copies(&data).is_empty(), "{:?}", load_copies(&data));
        assert_eq!(fs::read_to_string(root.join("seed.txt")).unwrap(), "by the person\n");
        assert_eq!(fs::read_to_string(root.join("extra.txt")).unwrap(), "uncommitted\n");
    }

    #[tokio::test]
    async fn two_failed_reconciles_post_one_note_and_keep_copy() {
        let (_tmp, root, data) = init_repo("clash-two-failed");
        fs::write(root.join("seed.txt"), "line 1\nline 2\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "seed.txt"]);
        run(&["commit", "-m", "seed base"]);

        let copy = create_copy(&root, &data, "t-fail2", "bot-fail").unwrap();
        fs::write(copy.work.join("seed.txt"), "line 1 bot\nline 2\n").unwrap();
        fs::write(root.join("seed.txt"), "line 1 human\nline 2\n").unwrap();

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let queue_clone = Arc::clone(&fold_queue);
        let data_clone = data.clone();
        let attempts_seen = Arc::new(Mutex::new(0));
        let attempts_cb = Arc::clone(&attempts_seen);

        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = {
            let ev = Arc::clone(&events);
            Arc::new(move |e| ev.lock().unwrap().push(e))
        };
        let ev_sink_cb = Arc::clone(&ev_sink);
        let (_room, lookup) = open_room();
        let lookup_cb = Arc::clone(&lookup);

        let reconcile_starter: ReconcileStarter = Arc::new(move |thread, bot, _msg| {
            let data_clone = data_clone.clone();
            let queue = Arc::clone(&queue_clone);
            let attempts_cb = Arc::clone(&attempts_cb);
            let ev_sink = Arc::clone(&ev_sink_cb);
            let lookup = Arc::clone(&lookup_cb);
            Box::pin(async move {
                *attempts_cb.lock().unwrap() += 1;
                // Bot does NOT fix the conflict, just re-queues turn finished
                let c = load_copies(&data_clone).into_iter().find(|c| c.thread == thread && c.bot == bot.as_str()).unwrap();
                queue.enqueue(FoldTask {
                    thread,
                    copy: c,
                    editor_handle: Arc::new(Mutex::new(None)),
                    event_sink: ev_sink,
                    reconcile: None,
                    room: Some(lookup),
                });
                Ok(())
            })
        });
        fold_queue.set_reconcile(reconcile_starter);

        fold_queue.enqueue(FoldTask {
            thread: "t-fail2".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: ev_sink,
            reconcile: None,
            room: Some(lookup),
        });
        fold_queue.wait_idle().await;

        assert_eq!(*attempts_seen.lock().unwrap(), 2, "reconcile should run exactly twice");

        let copies = load_copies(&data);
        assert_eq!(copies.len(), 1, "copy must be kept");
        match &copies[0].state {
            CopyState::NeedsYou { reason } => {
                assert_eq!(reason, "merge conflicts");
            }
            s => panic!("expected NeedsYou state, got {:?}", s),
        }
        assert!(copy.work.exists(), "copy work folder must still exist");

        let evs = events.lock().unwrap();
        let notes: Vec<_> = evs.iter().filter(|e| matches!(e, RoomEvent::MessageAdded { .. })).collect();
        assert_eq!(notes.len(), 1, "exactly one human note must be posted");
        if let RoomEvent::MessageAdded { message } = notes[0] {
            assert_eq!(
                message.text,
                "bot-fail's changes to seed.txt couldn't be folded in (merge conflicts). Its copy is kept in the Worktrees tab."
            );
        }
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn check_failure_keeps_copy_posts_one_note_and_stops_repairing() {
        let (_tmp, root, data) = init_repo("fold-check-fail");
        // A saved check that passes in the main folder and fails once the bot's file is in its copy.
        crate::project_check::save_check(&data, &root, Some("test ! -e broken.flag".into()))
            .unwrap();

        let mut copy = create_copy(&root, &data, "t-check", "null").unwrap();
        copy.name = Some("Null".into());
        fs::write(
            copy.work.join("broken.flag"),
            "the change that breaks the check",
        )
        .unwrap();

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let queue_clone = Arc::clone(&fold_queue);
        let data_clone = data.clone();
        let attempts_seen = Arc::new(Mutex::new(0));
        let attempts_cb = Arc::clone(&attempts_seen);

        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = {
            let ev = Arc::clone(&events);
            Arc::new(move |e| ev.lock().unwrap().push(e))
        };
        let ev_sink_cb = Arc::clone(&ev_sink);
        let (_room, lookup) = open_room();
        let lookup_cb = Arc::clone(&lookup);

        let reconcile_starter: ReconcileStarter = Arc::new(move |thread, bot, _msg| {
            let data_clone = data_clone.clone();
            let queue = Arc::clone(&queue_clone);
            let attempts_cb = Arc::clone(&attempts_cb);
            let ev_sink = Arc::clone(&ev_sink_cb);
            let lookup = Arc::clone(&lookup_cb);
            Box::pin(async move {
                *attempts_cb.lock().unwrap() += 1;
                // The bot answers without fixing the check, so the fold is attempted again.
                let c = load_copies(&data_clone)
                    .into_iter()
                    .find(|c| c.thread == thread && c.bot == bot.as_str())
                    .unwrap();
                queue.enqueue(FoldTask {
                    thread,
                    copy: c,
                    editor_handle: Arc::new(Mutex::new(None)),
                    event_sink: ev_sink,
                    reconcile: None,
                    room: Some(lookup),
                });
                Ok(())
            })
        });
        fold_queue.set_reconcile(reconcile_starter);

        fold_queue.enqueue(FoldTask {
            thread: "t-check".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: ev_sink,
            reconcile: None,
            room: Some(lookup),
        });
        fold_queue.wait_idle().await;

        assert_eq!(
            *attempts_seen.lock().unwrap(),
            2,
            "a failing check is sent back twice, then kept"
        );

        let copies = load_copies(&data);
        assert_eq!(copies.len(), 1, "the copy is kept so its work is not lost");
        match &copies[0].state {
            CopyState::NeedsYou { reason } => assert_eq!(reason, "project check failed"),
            s => panic!("expected NeedsYou state, got {s:?}"),
        }
        assert!(copy.work.exists(), "the kept copy stays on disk");
        assert!(
            !root.join("broken.flag").exists(),
            "a change that fails the check must not be folded into main"
        );

        let evs = events.lock().unwrap();
        let notes: Vec<_> = evs
            .iter()
            .filter_map(|e| match e {
                RoomEvent::MessageAdded { message } => Some(message.text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes,
            vec![
                "Null's changes couldn't be folded in (project check failed). Its copy is kept in the Worktrees tab."
                    .to_string()
            ],
            "exactly one Deck note names the check as the reason"
        );
    }

    #[tokio::test]
    async fn clean_fold_is_quiet_and_removes_the_copy() {
        let (_tmp, root, data) = init_repo("fold-silent");
        // Checks keep running with no setup: a passing saved check folds straight through.
        crate::project_check::save_check(&data, &root, Some("git status".into())).unwrap();

        let copy = create_copy(&root, &data, "t-silent", "bot-silent").unwrap();
        fs::write(copy.work.join("from_copy.txt"), "copy content").unwrap();

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = {
            let ev = Arc::clone(&events);
            Arc::new(move |e| ev.lock().unwrap().push(e))
        };
        fold_queue.enqueue(FoldTask {
            thread: "t-silent".into(),
            copy: copy.clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: ev_sink,
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;

        assert_eq!(
            fs::read_to_string(root.join("from_copy.txt")).unwrap(),
            "copy content"
        );
        assert!(
            load_copies(&data).is_empty(),
            "a folded copy leaves no row behind"
        );
        assert!(
            !copy.work.exists(),
            "the copy folder is removed after a clean fold"
        );

        let evs = events.lock().unwrap();
        assert!(
            !evs.iter()
                .any(|e| matches!(e, RoomEvent::MessageAdded { .. })),
            "a successful fold-back posts no chat message"
        );
        assert!(
            evs.iter().any(|e| matches!(e, RoomEvent::Changed { .. })),
            "folded files still reach the chat"
        );
    }

    #[tokio::test]
    async fn restart_requeues_unfolded_copies() {
        let (_tmp, root, data) = init_repo("restart-requeue");
        let copy1 = create_copy(&root, &data, "t1", "bot1").unwrap();
        fs::write(copy1.work.join("c1.txt"), "c1 content").unwrap();

        let copy2 = create_copy(&root, &data, "t2", "bot2").unwrap();
        let mut c2 = copy2;
        c2.state = CopyState::NeedsYou { reason: "prior error".into() };
        save_state(&data, &c2).unwrap();

        let unrecovered = recover_unfolded_copies(&data);
        assert_eq!(unrecovered.len(), 1, "only unfolded copy should be recovered");
        assert_eq!(unrecovered[0].bot, "bot1");

        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        fold_queue.enqueue(FoldTask {
            thread: unrecovered[0].thread.clone(),
            copy: unrecovered[0].clone(),
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;

        assert!(root.join("c1.txt").exists(), "c1.txt should have folded after restart");
        assert_eq!(fs::read_to_string(root.join("c1.txt")).unwrap(), "c1 content");
    }

    #[tokio::test]
    async fn restart_mid_apply_never_half_writes() {
        let (_tmp, root, data) = init_repo("restart-atomic");
        fs::write(root.join("f1.txt"), "f1 orig").unwrap();
        fs::write(root.join("f2.txt"), "f2 orig").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "f1.txt", "f2.txt"]);
        run(&["commit", "-m", "init files"]);

        let copy = create_copy(&root, &data, "t-atomic", "bot-atomic").unwrap();
        fs::write(copy.work.join("f1.txt"), "f1 new").unwrap();
        fs::write(copy.work.join("f2.txt"), "f2 new").unwrap();

        // Perform merge only
        let merge_outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(merge_outcome, FoldOutcome::Clean { .. }));

        // Simulate kill before apply: main is completely untouched
        assert_eq!(fs::read_to_string(root.join("f1.txt")).unwrap(), "f1 orig");
        assert_eq!(fs::read_to_string(root.join("f2.txt")).unwrap(), "f2 orig");

        // Now daemon restarts and performs fold
        let fold_queue = Arc::new(FoldQueue::new(data.clone()));
        fold_queue.enqueue(FoldTask {
            thread: "t-atomic".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;

        // Both files cleanly updated in main, never a half-applied state
        assert_eq!(fs::read_to_string(root.join("f1.txt")).unwrap(), "f1 new");
        assert_eq!(fs::read_to_string(root.join("f2.txt")).unwrap(), "f2 new");
    }

    #[test]
    fn fold_never_applies_markers_after_main_moves() {
        let (_tmp, root, data) = init_repo("fold-markers-main-moves");
        fs::write(root.join("seed.txt"), "line 1\nline 2\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "seed.txt"]);
        run(&["commit", "-m", "seed base"]);

        let copy = create_copy(&root, &data, "t-markers", "bot-markers").unwrap();
        fs::write(copy.work.join("seed.txt"), "line 1 bot\nline 2\n").unwrap();
        fs::write(root.join("seed.txt"), "line 1 human\nline 2\n").unwrap();

        // First fold: this clashes and writes conflict markers to copy's seed.txt
        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        assert!(matches!(outcome, FoldOutcome::Conflicts { .. }));

        // Now update copy state to Reconciling with the clashed file
        let mut copy_reconciling = copy.clone();
        copy_reconciling.state = CopyState::Reconciling {
            attempt: 1,
            files: vec!["seed.txt".to_string()],
        };
        save_state(&data, &copy_reconciling).unwrap();

        // Main now moves by modifying a completely DIFFERENT file
        fs::write(root.join("other.txt"), "other content created by human\n").unwrap();

        // Merge main into copy again (takes the slow path because other.txt changed in main)
        // With conflict markers still in seed.txt, this MUST NOT report Clean
        let outcome2 = merge_main_into_copy(&data, &copy_reconciling).unwrap();
        match outcome2 {
            FoldOutcome::Conflicts { files } => {
                assert!(files.contains(&"seed.txt".to_string()));
            }
            other => panic!("Expected Conflicts because seed.txt still has markers, got {:?}", other),
        }

        // Apply to main must never put conflict markers into main
        let main_seed = fs::read_to_string(root.join("seed.txt")).unwrap();
        assert!(!main_seed.contains("<<<<<<<"), "main should never contain conflict markers");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fifty_folds_do_not_leak_file_descriptors() {
        // /dev/fd measures this entire process, including other tests' sockets
        // and runtimes. Measure in a child running only this exact test.
        const CHILD_MARKER: &str = "APEX_DECK_FOLD_FD_TEST_CHILD";
        if std::env::var_os(CHILD_MARKER).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "bot_copies::tests::fifty_folds_do_not_leak_file_descriptors",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(CHILD_MARKER, "1")
                .output()
                .expect("the isolated fold descriptor test starts");
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success() && stdout.contains("running 1 test"),
                "isolated fold descriptor test exited {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
                output.status,
            );
            return;
        }
        let (_tmp, root, data) = init_repo("fold-leak-check");
        fs::write(root.join("seed.txt"), "seed\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);

        fn count_fds() -> usize {
            std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0)
        }

        let fold_queue = Arc::new(FoldQueue::new(data.clone()).with_quiet_duration(std::time::Duration::from_millis(10)));
        let editor_handle = Arc::new(Mutex::new(None));

        // Warm up run
        let copy = create_copy(&root, &data, "t-leak", "bot-0").unwrap();
        fs::write(copy.work.join("file-0.txt"), "content 0\n").unwrap();
        fold_queue.enqueue(FoldTask {
            thread: "t-leak".into(),
            copy,
            editor_handle: Arc::clone(&editor_handle),
            event_sink: Arc::new(|_| {}),
            reconcile: None,
            room: None,
        });
        fold_queue.wait_idle().await;

        let initial_fds = count_fds();

        for i in 1..=50 {
            let bot_name = format!("bot-{i}");
            let copy = create_copy(&root, &data, "t-leak", &bot_name).unwrap();
            fs::write(copy.work.join(format!("file-{i}.txt")), format!("content {i}\n")).unwrap();
            fold_queue.enqueue(FoldTask {
                thread: "t-leak".into(),
                copy,
                editor_handle: Arc::clone(&editor_handle),
                event_sink: Arc::new(|_| {}),
                reconcile: None,
                room: None,
            });
            fold_queue.wait_idle().await;
        }

        let final_fds = count_fds();
        assert!(
            final_fds <= initial_fds + 5,
            "FDs climbed from {initial_fds} to {final_fds}"
        );
    }

    #[test]
    fn fold_allows_marker_text_in_files_that_never_clashed() {
        let (_tmp, root, data) = init_repo("fold-marker-text-clean");
        fs::write(root.join("seed.txt"), "seed\n").unwrap();
        let run = |args: &[&str]| {
            let out = crate::project_process::fixture_git_command().arg("-C").arg(&root).args(args).output().unwrap();
            assert!(out.status.success());
        };
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);

        let copy = create_copy(&root, &data, "t-doc", "bot-doc").unwrap();
        let doc_content = "// This doc explains conflicts: <<<<<<< copy is a marker\n// along with =======\n// and >>>>>>> main\n";
        fs::write(copy.work.join("doc.txt"), doc_content).unwrap();

        let outcome = merge_main_into_copy(&data, &copy).unwrap();
        match outcome {
            FoldOutcome::Clean { files, .. } => {
                assert_eq!(files, vec!["doc.txt".to_string()]);
            }
            other => panic!("Expected Clean, got {:?}", other),
        }
    }

    fn commit_all(data: &Path, dir: &Path) {
        run_git(data, dir, &[], &["add", "-A"]).unwrap();
        run_git(data, dir, &[], &["commit", "-qm", "setup"]).unwrap();
    }

    fn put(dir: &Path, path: &str, content: &str) {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(dir: &Path, path: &str) -> Option<String> {
        fs::read_to_string(dir.join(path)).ok()
    }

    /// The folders a swap left inside Git's folder.
    fn kept_folders(root: &Path) -> Vec<PathBuf> {
        fs::read_dir(root.join(".git")).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("apex-swap-"))
            .map(|e| e.path())
            .collect()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    struct StepGuard;
    impl Drop for StepGuard {
        fn drop(&mut self) {
            BEFORE_STEP.with(|hook| *hook.borrow_mut() = None);
        }
    }

    fn on_step(hook: impl FnMut(&str) -> Result<(), String> + 'static) -> StepGuard {
        BEFORE_STEP.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        StepGuard
    }

    /// `a` is a file; `b` is a folder with nested files.
    fn swappable(name: &str) -> (Temp, PathBuf, PathBuf) {
        let (tmp, root, data) = init_repo(name);
        put(&root, "a", "a file\n");
        put(&root, "b/c/d.txt", "deep\n");
        put(&root, "b/e.txt", "shallow\n");
        commit_all(&data, &root);
        (tmp, root, data)
    }

    /// Make `a` a folder and `b` a file.
    fn swap_kinds(dir: &Path) {
        fs::remove_file(dir.join("a")).unwrap();
        put(dir, "a/x/index.ts", "now a folder\n");
        fs::remove_dir_all(dir.join("b")).unwrap();
        put(dir, "b", "now a file\n");
    }

    fn assert_swapped(dir: &Path) {
        assert_eq!(read(dir, "a/x/index.ts").as_deref(), Some("now a folder\n"));
        assert_eq!(read(dir, "b").as_deref(), Some("now a file\n"));
    }

    fn assert_unswapped(dir: &Path) {
        assert_eq!(read(dir, "a").as_deref(), Some("a file\n"));
        assert_eq!(read(dir, "b/c/d.txt").as_deref(), Some("deep\n"));
        assert_eq!(read(dir, "b/e.txt").as_deref(), Some("shallow\n"));
    }

    #[test]
    fn apply_swaps_files_and_folders() {
        let (_tmp, root, data) = swappable("swap-apply");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        fs::create_dir_all(root.join("b/empty/deeper")).unwrap();
        swap_kinds(&copy.work);
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_swapped(&root);
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn apply_replaces_empty_folders_with_a_new_file() {
        let (_tmp, root, data) = init_repo("swap-empty");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        fs::create_dir_all(root.join("new/empty")).unwrap();
        put(&copy.work, "new", "a file\n");
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(read(&root, "new").as_deref(), Some("a file\n"));
    }

    #[test]
    fn a_merge_swaps_files_and_folders_in_the_copy() {
        let (_tmp, root, data) = swappable("swap-merge");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        fs::create_dir_all(copy.work.join("b/empty")).unwrap();
        swap_kinds(&root);
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_swapped(&copy.work);
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn cleaning_up_after_a_check_swaps_files_and_folders_back() {
        let (_tmp, root, data) = swappable("swap-check");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        begin_check(&data, &copy, &snapshot_tree(&data, &copy.work).unwrap()).unwrap();
        swap_kinds(&copy.work);
        end_check(&data, &copy).unwrap();
        assert_unswapped(&copy.work);
        // And the other way: the agent swapped them and the check swaps back.
        swap_kinds(&copy.work);
        begin_check(&data, &copy, &snapshot_tree(&data, &copy.work).unwrap()).unwrap();
        fs::remove_dir_all(copy.work.join("a")).unwrap();
        put(&copy.work, "a", "a file\n");
        fs::remove_file(copy.work.join("b")).unwrap();
        fs::create_dir_all(copy.work.join("b/empty")).unwrap();
        end_check(&data, &copy).unwrap();
        assert_swapped(&copy.work);
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn a_merge_stops_before_touching_a_copy_with_the_other_kind() {
        // The agent edited the file main made a folder of.
        let (_tmp, root, data) = swappable("swap-merge-file");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "a", "by the agent\n");
        swap_kinds(&root);
        let err = merge_main_into_copy(&data, &copy).unwrap_err();
        assert!(err.starts_with("a:"), "{err}");
        assert_eq!(read(&copy.work, "a").as_deref(), Some("by the agent\n"));
        assert_eq!(read(&copy.work, "b/e.txt").as_deref(), Some("shallow\n"));

        // The agent added to the folder main made a file of.
        let (_tmp, root, data) = swappable("swap-merge-folder");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "b/added.txt", "by the agent\n");
        swap_kinds(&root);
        let err = merge_main_into_copy(&data, &copy).unwrap_err();
        assert!(err.contains("b/added.txt"), "{err}");
        assert_unswapped(&copy.work);
        assert_eq!(read(&copy.work, "b/added.txt").as_deref(), Some("by the agent\n"));

        // The agent made a folder of the file main edited.
        let (_tmp, root, data) = swappable("swap-merge-agent-folder");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        fs::remove_file(copy.work.join("a")).unwrap();
        put(&copy.work, "a/mine.txt", "by the agent\n");
        put(&root, "a", "main edit\n");
        let err = merge_main_into_copy(&data, &copy).unwrap_err();
        assert!(err.starts_with("a: main's changes need"), "{err}");
        assert_eq!(read(&copy.work, "a/mine.txt").as_deref(), Some("by the agent\n"));
    }

    #[test]
    fn a_failure_partway_puts_everything_back() {
        let (_tmp, root, data) = swappable("swap-partway");
        put(&root, "z.txt", "z\n");
        commit_all(&data, &root);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        fs::create_dir_all(root.join("b/empty/deeper")).unwrap();
        swap_kinds(&copy.work);
        put(&copy.work, "made/new.txt", "new\n");
        put(&copy.work, "z.txt", "z changed\n");
        let reached = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = reached.clone();
        let check_root = root.clone();
        let _hook = on_step(move |path| {
            if path != "z.txt" {
                return Ok(());
            }
            seen.set(check_root.join("made/new.txt").exists() && check_root.join("b").is_file());
            Err("stopped partway".into())
        });
        assert_eq!(merged_then_apply(&data, &copy).unwrap_err(), "stopped partway");
        assert!(reached.get(), "the earlier changes were made before it stopped");
        assert_unswapped(&root);
        assert!(root.join("b/empty/deeper").is_dir());
        assert_eq!(read(&root, "z.txt").as_deref(), Some("z\n"));
        assert_eq!(names(&root), [".git", "a", "b", "seed.txt", "z.txt"]);
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn ignored_files_are_never_replaced() {
        let (_tmp, root, data) = swappable("swap-ignored");
        put(&root, ".gitignore", "*.log\n");
        commit_all(&data, &root);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&root, "b/c/keep.log", "mine\n");
        swap_kinds(&copy.work);
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.contains("b/c/keep.log: an ignored or unexpected file"), "{err}");
        assert_unswapped(&root);
        assert_eq!(read(&root, "b/c/keep.log").as_deref(), Some("mine\n"));

        // An ignored file where the agent adds one.
        let (_tmp, root, data) = swappable("swap-ignored-add");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&root, ".git/info/exclude", "local.env\n");
        put(&root, "local.env", "mine\n");
        put(&copy.work, "a", "edited\n");
        put(&copy.work, "local.env", "the agent's\n");
        run_git(&data, &copy.work, &[], &["add", "-f", "local.env"]).unwrap();
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.contains("local.env: an ignored or unexpected file"), "{err}");
        assert_eq!(read(&root, "local.env").as_deref(), Some("mine\n"));
        assert_eq!(read(&root, "a").as_deref(), Some("a file\n"));
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn nothing_is_written_through_a_folder_link() {
        let (tmp, root, data) = init_repo("swap-link");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        put(&root, ".git/info/exclude", "linked\n");
        crate::git_changes::link_dir(&outside, &root.join("linked")).unwrap();
        put(&copy.work, "linked/new.txt", "new\n");
        run_git(&data, &copy.work, &[], &["add", "-f", "linked/new.txt"]).unwrap();
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.contains("linked: a folder link is in the way"), "{err}");
        assert!(names(&outside).is_empty());
    }

    /// The person's own Git configuration asking for Windows line endings.
    #[cfg(windows)]
    fn autocrlf(temp: &Temp) -> crate::project_process::TestGitConfig {
        let config = temp.path().join("theirs.cfg");
        fs::write(&config, "[core]\n\tautocrlf = true\n").unwrap();
        crate::project_process::TestGitConfig::new(Some(&config), None)
    }

    /// Check `path` out again as Git for Windows would: CRLF on disk, with the
    /// index recording that file, so Git has no reason to read it again.
    #[cfg(windows)]
    fn windows_checkout(data: &Path, root: &Path, path: &str) {
        fs::remove_file(root.join(path)).unwrap();
        run_git(data, root, &[], &["-c", "core.autocrlf=true", "checkout", "--", path]).unwrap();
        // Older than the index, or Git would not trust what it recorded.
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        fs::OpenOptions::new().write(true).open(root.join(path)).unwrap().set_modified(earlier).unwrap();
        run_git(data, root, &[], &["-c", "core.autocrlf=true", "update-index", "--refresh"]).unwrap();
        assert!(fs::read_to_string(root.join(path)).unwrap().contains("\r\n"));
    }

    #[cfg(windows)]
    #[test]
    fn a_one_line_agent_edit_keeps_windows_line_endings() {
        let (tmp, root, data) = init_repo("crlf-edit");
        put(&root, "a.txt", "1\n2\n3\n");
        commit_all(&data, &root);
        let _config = autocrlf(&tmp);
        windows_checkout(&data, &root, "a.txt");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        assert_eq!(read(&copy.work, "a.txt").as_deref(), Some("1\r\n2\r\n3\r\n"));
        // An agent's tool may well write LF.
        put(&copy.work, "a.txt", "1\nagent\n3\n");
        put(&copy.work, "new.txt", "new\n");
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(read(&root, "a.txt").as_deref(), Some("1\r\nagent\r\n3\r\n"));
        assert_eq!(read(&root, "new.txt").as_deref(), Some("new\r\n"));
        let leftovers = names(&root.join(".git")).into_iter().filter(|n| n.starts_with("apex-")).collect::<Vec<_>>();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[cfg(windows)]
    #[test]
    fn you_and_an_agent_can_edit_different_lines_of_a_windows_file() {
        let (tmp, root, data) = init_repo("crlf-both");
        put(&root, "a.txt", "1\n2\n3\n4\n5\n6\n7\n");
        commit_all(&data, &root);
        let _config = autocrlf(&tmp);
        windows_checkout(&data, &root, "a.txt");
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "a.txt", "agent\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n");
        put(&root, "a.txt", "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\nmine\r\n");
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        let both = "agent\r\n2\r\n3\r\n4\r\n5\r\n6\r\nmine\r\n";
        assert_eq!(read(&copy.work, "a.txt").as_deref(), Some(both));
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(read(&root, "a.txt").as_deref(), Some(both));
    }

    /// The project's `.gitattributes` wins, including a change to it that
    /// lands along with the files it covers. A link's text is left alone.
    #[cfg(windows)]
    #[test]
    fn project_attributes_win_and_links_are_left_alone() {
        let (tmp, root, data) = init_repo("crlf-attributes");
        put(&root, "a.txt", "a\n");
        commit_all(&data, &root);
        fs::write(tmp.path().join("target"), "a.txt").unwrap();
        let blob = run_git(&data, &root, &[], &["hash-object", "-w", "../target"]).unwrap();
        run_git(&data, &root, &[], &["update-index", "--add", "--cacheinfo", &format!("120000,{blob},link")]).unwrap();
        run_git(&data, &root, &[], &["commit", "-qm", "link"]).unwrap();
        put(&root, "link", "a.txt");
        let _config = autocrlf(&tmp);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, ".gitattributes", "*.sh text eol=lf\n");
        put(&copy.work, "run.sh", "echo\n");
        put(&copy.work, "b.txt", "b\n");
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(read(&root, "run.sh").as_deref(), Some("echo\n"));
        assert_eq!(read(&root, "b.txt").as_deref(), Some("b\r\n"));
        assert_eq!(read(&root, "link").as_deref(), Some("a.txt"));
    }

    /// A filter that leaves `ran` behind whenever Git writes a file through it.
    fn planted_filter(temp: &Temp, root: &Path, data: &Path) -> PathBuf {
        let ran = temp.path().join("ran");
        let smudge = format!("echo ran >> '{}'; cat", ran.to_string_lossy().replace('\\', "/"));
        run_git(data, root, &[], &["config", "filter.planted.smudge", &smudge]).unwrap();
        ran
    }

    #[test]
    fn a_filtered_file_the_agent_changed_is_not_overwritten() {
        let (tmp, root, data) = init_repo("filtered-edit");
        put(&root, ".gitattributes", "*.bin filter=planted\n");
        put(&root, "file.bin", "stored\n");
        put(&root, "plain.txt", "plain\n");
        commit_all(&data, &root);
        let ran = planted_filter(&tmp, &root, &data);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "file.bin", "agent\n");
        put(&copy.work, "plain.txt", "agent\n");
        let _ = fs::remove_file(&ran);
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.starts_with("file.bin goes through"), "{err}");
        assert_eq!(read(&root, "file.bin").as_deref(), Some("stored\n"));
        assert_eq!(read(&root, "plain.txt").as_deref(), Some("plain\n"));
        assert_eq!(read(&copy.work, "file.bin").as_deref(), Some("agent\n"));
        assert!(!ran.exists(), "the project's filter ran");
    }

    /// A nested `.gitattributes` turns the filter off until it is deleted.
    fn unfiltered_below(name: &str) -> (Temp, PathBuf, PathBuf, BotCopy, PathBuf) {
        let (tmp, root, data) = init_repo(name);
        put(&root, ".gitattributes", "*.bin filter=planted\n");
        put(&root, "sub/.gitattributes", "*.bin -filter\n");
        put(&root, "sub/file.bin", "stored\n");
        commit_all(&data, &root);
        let ran = planted_filter(&tmp, &root, &data);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        let _ = fs::remove_file(&ran);
        (tmp, root, data, copy, ran)
    }

    #[test]
    fn an_agent_that_brings_a_file_under_a_filter_is_stopped_before_writing() {
        let (_tmp, root, data, copy, ran) = unfiltered_below("filtered-unset-agent");
        fs::remove_file(copy.work.join("sub/.gitattributes")).unwrap();
        put(&copy.work, "sub/file.bin", "agent\n");
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.starts_with("sub/file.bin goes through"), "{err}");
        assert!(root.join("sub/.gitattributes").exists());
        assert_eq!(read(&root, "sub/file.bin").as_deref(), Some("stored\n"));
        assert!(!ran.exists(), "the project's filter ran");
    }

    #[test]
    fn a_merge_that_brings_a_file_under_a_filter_runs_no_filter() {
        let (_tmp, root, data, copy, ran) = unfiltered_below("filtered-unset-main");
        fs::remove_file(root.join("sub/.gitattributes")).unwrap();
        put(&root, "sub/file.bin", "main\n");
        assert!(matches!(merge_main_into_copy(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        assert_eq!(read(&copy.work, "sub/file.bin").as_deref(), Some("main\n"));
        assert!(!ran.exists(), "the project's filter ran");
    }

    /// Two edited files; `b.txt` is changed once `a.txt` is in place.
    fn two_edits(name: &str) -> (Temp, PathBuf, PathBuf, BotCopy) {
        let (tmp, root, data) = init_repo(name);
        put(&root, "a.txt", "a\n");
        put(&root, "b.txt", "b\n");
        commit_all(&data, &root);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "a.txt", "a by the agent\n");
        put(&copy.work, "b.txt", "b by the agent\n");
        (tmp, root, data, copy)
    }

    #[test]
    fn an_edit_made_while_copying_is_kept() {
        let (_tmp, root, data, copy) = two_edits("swap-late-edit");
        let edit = root.join("b.txt");
        let _hook = on_step(move |path| {
            if path == "b.txt" {
                fs::write(&edit, "newer\n").unwrap();
            }
            Ok(())
        });
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert_eq!(err, "b.txt changed while Deck was copying");
        assert_eq!(read(&root, "a.txt").as_deref(), Some("a\n"));
        assert_eq!(read(&root, "b.txt").as_deref(), Some("newer\n"));
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn a_failed_undo_keeps_the_originals_and_says_where() {
        let (_tmp, root, data, copy) = two_edits("swap-failed-undo");
        let edit = root.join("a.txt");
        let _hook = on_step(move |path| {
            if path != "b.txt" {
                return Ok(());
            }
            fs::write(&edit, "newer\n").unwrap();
            Err("stopped partway".into())
        });
        let err = merged_then_apply(&data, &copy).unwrap_err();
        let kept = kept_folders(&root);
        assert_eq!(kept.len(), 1, "{err}");
        assert!(err.starts_with("stopped partway. Deck couldn't put everything back; your original files are in "), "{err}");
        assert!(err.contains(kept[0].file_name().unwrap().to_str().unwrap()), "{err}");
        assert_eq!(read(&kept[0], "old/a.txt").as_deref(), Some("a\n"));
        // Prepared files are hard links to placed ones, so none may stay behind.
        assert_eq!(names(&kept[0]), ["old"]);
        assert_eq!(read(&root, "a.txt").as_deref(), Some("newer\n"));
        assert_eq!(read(&root, "b.txt").as_deref(), Some("b\n"));
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_leaves_main_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_tmp, root, data, copy) = two_edits("swap-locked");
        // Others may read it, but not move or delete it.
        let _lock = fs::OpenOptions::new().read(true).share_mode(1).open(root.join("b.txt")).unwrap();
        let err = merged_then_apply(&data, &copy).unwrap_err();
        assert!(err.starts_with("Could not move b.txt aside"), "{err}");
        assert_eq!(read(&root, "a.txt").as_deref(), Some("a\n"));
        assert_eq!(read(&root, "b.txt").as_deref(), Some("b\n"));
        assert!(kept_folders(&root).is_empty());
    }

    #[test]
    fn renames_that_only_change_capitals_land() {
        let (_tmp, root, data) = init_repo("swap-capitals");
        put(&root, "Readme.txt", "read me\n");
        put(&root, "Docs/page.txt", "page\n");
        commit_all(&data, &root);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        for (from, to) in [("Readme.txt", "step"), ("step", "readme.txt"), ("Docs", "step"), ("step", "docs")] {
            run_git(&data, &copy.work, &[], &["mv", from, to]).unwrap();
        }
        assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
        let mut found = names(&root);
        // A disk that tells capitals apart keeps the emptied `Docs`, as with any deletion.
        if cfg!(not(any(windows, target_os = "macos"))) {
            found.retain(|name| name != "Docs");
        }
        assert_eq!(found, [".git", "docs", "readme.txt", "seed.txt"]);
        assert_eq!(read(&root, "docs/page.txt").as_deref(), Some("page\n"));
    }

    #[test]
    fn a_folder_kept_for_its_capitals_keeps_everything_inside() {
        for ignored in [true, false] {
            let (_tmp, root, data) = init_repo(&format!("swap-capitals-kept-{ignored}"));
            put(&root, ".gitignore", "*.log\n");
            put(&root, "Docs/page.txt", "page\n");
            commit_all(&data, &root);
            let copy = create_copy(&root, &data, "t", "b").unwrap();
            for (from, to) in [("Docs", "step"), ("step", "docs")] {
                run_git(&data, &copy.work, &[], &["mv", from, to]).unwrap();
            }
            // An empty folder nothing touched.
            fs::create_dir_all(root.join("Docs/other/deeper")).unwrap();
            if ignored {
                put(&root, "Docs/keep.log", "mine\n");
            }
            assert!(matches!(merged_then_apply(&data, &copy).unwrap(), FoldOutcome::Clean { .. }));
            assert!(root.join("Docs/other/deeper").is_dir(), "ignored file beside it: {ignored}");
            assert_eq!(read(&root, "docs/page.txt").as_deref(), Some("page\n"));
        }
    }

    fn set_readonly(path: &Path, readonly: bool) {
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(readonly);
        fs::set_permissions(path, permissions).unwrap();
    }

    fn is_readonly(path: &Path) -> bool {
        fs::metadata(path).unwrap().permissions().readonly()
    }

    #[test]
    fn read_only_files_are_replaced_and_restored_without_leftovers() {
        for stop in [false, true] {
            let (_tmp, root, data, copy) = two_edits(&format!("swap-read-only-{stop}"));
            set_readonly(&root.join("a.txt"), true);
            let _hook = on_step(move |path| if stop && path == "b.txt" { Err("stopped partway".into()) } else { Ok(()) });
            assert_eq!(merged_then_apply(&data, &copy).is_err(), stop);
            assert_eq!(read(&root, "a.txt").as_deref(), Some(if stop { "a\n" } else { "a by the agent\n" }));
            if stop {
                assert!(is_readonly(&root.join("a.txt")));
                set_readonly(&root.join("a.txt"), false);
            }
            assert!(kept_folders(&root).is_empty());
        }
    }

    #[test]
    fn a_failed_merge_restores_a_read_only_file() {
        let (_tmp, root, data) = init_repo("swap-read-only-merge");
        put(&root, "a.txt", "1\n2\n3\n4\n5\n6\n7\n");
        put(&root, "b.txt", "b\n");
        commit_all(&data, &root);
        let copy = create_copy(&root, &data, "t", "b").unwrap();
        put(&copy.work, "a.txt", "agent\n2\n3\n4\n5\n6\n7\n");
        put(&root, "a.txt", "1\n2\n3\n4\n5\n6\nmain\n");
        put(&root, "b.txt", "b in main\n");
        set_readonly(&copy.work.join("a.txt"), true);
        let reached = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = reached.clone();
        let merged = copy.work.join("a.txt");
        let _hook = on_step(move |path| {
            if path != "b.txt" {
                return Ok(());
            }
            seen.set(fs::read_to_string(&merged).is_ok_and(|text| text.contains("main")));
            Err("stopped partway".into())
        });
        assert_eq!(merge_main_into_copy(&data, &copy).unwrap_err(), "stopped partway");
        assert!(reached.get(), "the read-only file was rewritten before it stopped");
        assert_eq!(read(&copy.work, "a.txt").as_deref(), Some("agent\n2\n3\n4\n5\n6\n7\n"));
        assert!(is_readonly(&copy.work.join("a.txt")));
        set_readonly(&copy.work.join("a.txt"), false);
        assert!(kept_folders(&root).is_empty());
    }
}
