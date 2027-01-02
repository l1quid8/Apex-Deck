//! Task folders: one Deck-owned worktree per agent task, on its own branch made
//! from `origin/main`. `"$APEX_DECK_BIN" task start` makes one and moves the
//! agent's copy's changes into it. Deck never folds a task folder back into
//! the main folder; it removes it after the pull request merges.

use crate::bot_copies::{BotCopy, SHARED_SHORTCUT_PATHS};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) const NOT_GITHUB: &str = "This thread's folder is not a Git checkout with a GitHub origin.";
const STALE_COPY: &str = "Deck's record of your copy doesn't match Git, so no task branch was started and nothing changed. End your turn, then run task start again in your next one.";
const NAMING: &str = "Use a branch name like fix/paste-images: feat, fix, chore, docs, ci, refactor, test or perf, a slash, then lowercase letters, digits and dashes.";
const KINDS: [&str; 8] = ["feat", "fix", "chore", "docs", "ci", "refactor", "test", "perf"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFolder {
    pub thread: String,
    pub agent: String,
    pub branch: String,
    /// The task folder, canonicalized.
    pub path: PathBuf,
    /// The GitHub repository, `owner/name`.
    pub repo: String,
    /// The checkout the folder was made from, canonicalized: where its
    /// worktree and branch are removed, and where a thread on a subfolder of
    /// it finds the matching subfolder.
    pub root: PathBuf,
}

/// How a task's pull request ended.
pub enum Close {
    Merged { head: String, result_oid: Option<String> },
    Abandoned,
    /// Merged, but the folder stays for this reason (its agent is working in it).
    Leave(String),
}
#[derive(Debug, PartialEq, Eq)]
pub enum Closed {
    Removed,
    Kept { path: PathBuf, why: String },
}

#[derive(Debug)]
pub struct Started {
    pub folder: TaskFolder,
    pub moved: bool,
    pub conflicts: Vec<String>,
    /// Why the agent's copy couldn't be put back to its base, so its changes
    /// may also fold back into the main folder.
    pub copy_left: Option<String>,
}

/// Saved as the user's own file beside the agent copies, not a protected
/// ledger: the root broker keeps only the ledgers it lists, and a task
/// folder record grants nothing (merging still needs the person's words).
#[derive(Clone, Default, Serialize, Deserialize)]
struct Ledger {
    version: u32,
    folders: Vec<TaskFolder>,
}

pub struct TaskBranches {
    path: PathBuf,
    cache: Mutex<Option<Ledger>>,
    #[cfg(test)]
    fail_save: std::sync::atomic::AtomicBool,
}

/// One repository inside a folder of checkouts: the checkout Deck runs Git
/// in (its main worktree) and the name an agent calls it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamedRepo {
    pub(crate) dir: PathBuf,
    /// The GitHub repository it pushes to, when it has one.
    pub(crate) slug: Option<String>,
    /// The folder's name, and the repository slug: what an agent writes.
    pub(crate) names: Vec<String>,
}

/// The GitHub repository `dir` pushes to, when it has one.
pub(crate) fn slug_of(data: &Path, dir: &Path) -> Option<String> {
    let url = git(data, dir, &[], &[], &["remote", "get-url", "--push", "origin"]).ok()?;
    crate::thread_git::repository(url.trim()).ok()
}

/// Every repository checked out directly inside `folder`, in a fixed order.
/// A thread whose own folder is a checkout has exactly one: itself.
/// A folder with none is no repository at all.
pub(crate) fn repos_in(data: &Path, folder: &Path) -> Vec<NamedRepo> {
    let read = |dir: &Path| -> Option<String> {
        let raw = git(data, dir, &[], &[], &["worktree", "list", "--porcelain", "-z"]).ok()?;
        let first = raw.split('\0').next()?.strip_prefix("worktree ")?.to_owned();
        Some(first)
    };
    let named = |dir: PathBuf, folder_name: String, slug: Option<String>| {
        let mut names = vec![folder_name];
        if let Some(slug) = &slug {
            names.push(slug.clone());
        }
        NamedRepo { dir, slug, names }
    };
    if let Ok(top) = git(data, folder, &[], &[], &["rev-parse", "--show-toplevel"]) {
        // A folder inside a checkout names that checkout's top: its worktrees
        // and branches are made there, never in the subfolder.
        let dir = std::fs::canonicalize(top.trim()).unwrap_or_else(|_| folder.to_path_buf());
        let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty())
            .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| dir.display().to_string());
        let slug = slug_of(data, &dir);
        return vec![named(dir, name, slug)];
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found: Vec<NamedRepo> = Vec::new();
    for entry in entries.flatten().filter(|e| e.file_type().is_ok_and(|k| k.is_dir()) && !e.file_name().to_string_lossy().starts_with('.')).take(256) {
        let path = entry.path();
        // A stat first, so a thread opened on a big plain folder (say
        // ~/Downloads) never runs Git in every child.
        if !path.join(".git").exists() {
            continue;
        }
        // Only a checkout whose own top folder is this child, so nothing outside `folder` is reached.
        let Ok(top) = git(data, &path, &[], &[], &["rev-parse", "--path-format=absolute", "--show-toplevel"]) else { continue };
        match (std::fs::canonicalize(top.trim()), std::fs::canonicalize(&path)) {
            (Ok(top), Ok(path)) if top == path => {}
            _ => continue,
        }
        let Some(dir) = read(&path).filter(|main| Path::new(main).is_dir()).and_then(|main| std::fs::canonicalize(main).ok()) else { continue };
        if found.iter().any(|known| known.dir == dir) {
            continue;
        }
        let slug = slug_of(data, &dir);
        found.push(named(dir, entry.file_name().to_string_lossy().into_owned(), slug));
    }
    found.sort_by(|a, b| a.names[0].cmp(&b.names[0]));
    found
}

/// Every checkout in `folder` that pushes to GitHub: where to run Git in it,
/// and its repository slug. Empty when the folder holds no GitHub checkout.
pub(crate) fn github_repos(data: &Path, folder: &Path) -> Vec<(PathBuf, String)> {
    repos_in(data, folder).into_iter().filter_map(|repo| Some((repo.dir, repo.slug?))).collect()
}

/// The checkout an agent named, in a folder of several. Nothing is guessed:
/// a name that matches none or more than one is refused with the names that work.
fn repo_named(data: &Path, folder: &Path, named: &str) -> Result<PathBuf, String> {
    let repos = repos_in(data, folder);
    let wanted = named.trim().trim_end_matches('/').to_ascii_lowercase();
    let hits: Vec<&NamedRepo> = repos.iter().filter(|repo| repo.names.iter().any(|name| name.to_ascii_lowercase() == wanted)).collect();
    match hits.as_slice() {
        [one] => Ok(one.dir.clone()),
        [] => {
            let names: Vec<&str> = repos.iter().map(|repo| repo.names[0].as_str()).collect();
            if names.is_empty() {
                Err(format!("No Git repository named {named} in {}.", crate::assistant_git::external_path(folder).display()))
            } else {
                Err(format!("No Git repository named {named} in {}. Name one of: {}.", crate::assistant_git::external_path(folder).display(), names.join(", ")))
            }
        }
        _ => Err(format!("More than one repository here is named {named}. Name one by its folder: {}.", hits.iter().map(|repo| repo.names[0].as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// Why a folder of checkouts can't start a task branch unasked, and what to write instead.
pub(crate) fn multi_repo_refusal(repos: &[NamedRepo]) -> String {
    let names: Vec<&str> = repos.iter().map(|repo| repo.names[0].as_str()).collect();
    format!(
        "This thread's folder holds {} Git checkouts ({}), so Deck can't tell which one to branch. Run \"$APEX_DECK_BIN\" task start <type>/<name> --repo <name>, for example: task start fix/paste-images --repo {}.",
        names.len(),
        names.join(", "),
        names[0]
    )
}

/// `feat|fix|chore|docs|ci|refactor|test|perf`, a slash, then 1 to 48
/// lowercase letters, digits and dashes, not starting with a dash.
pub(crate) fn valid_branch(name: &str) -> bool {
    let Some((kind, rest)) = name.split_once('/') else { return false };
    KINDS.contains(&kind)
        && (1..=48).contains(&rest.len())
        && rest.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Deck's own git: hooks, fsmonitor and the person's global config off.
fn git(data: &Path, cwd: &Path, writable: &[&Path], envs: &[(&str, &OsStr)], args: &[&str]) -> Result<String, String> {
    let mut cmd = crate::project_process::git_command(data, cwd)?;
    for folder in writable {
        cmd.writable(folder);
    }
    cmd.current_dir(cwd);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.args(args);
    let out = cmd.output().map_err(|e| format!("Could not run git {}: {e}", args.first().unwrap_or(&"")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches(['\r', '\n']).to_owned())
    } else {
        Err(format!("git {} failed: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Between tries at deleting a folder something still holds.
const HELD_PAUSE: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 100 } else { 500 });

/// Delete a folder, giving whatever holds it about five seconds to let go. On
/// Windows a sync app, a virus scan or a program that is just closing does.
fn remove_held(folder: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(folder) {
            Err(e) if !matches!(folder.try_exists(), Ok(false)) => {
                if tries == 10 {
                    return Err(e);
                }
            }
            _ => return Ok(()),
        }
        tries += 1;
        std::thread::sleep(HELD_PAUSE);
    }
}

/// Whether `folder` is there and Git still lists it as a worktree. Any doubt
/// counts as yes, because a no lets Deck delete the folder itself.
fn still_listed(data: &Path, root: &Path, folder: &Path) -> bool {
    !matches!(folder.try_exists(), Ok(false))
        && git(data, root, &[], &[], &["worktree", "list", "--porcelain", "-z"]).map_or(true, |raw| {
            crate::worktrees::parse_list(&raw, folder).iter().any(|row| crate::worktrees::same_path(Path::new(&row.path), folder))
        })
}

/// Remove `folder/target`, Cargo's build output, when it is a real folder
/// that Git ignores and holds nothing tracked. The next build remakes it.
/// Best effort: a failure is logged and the folder is otherwise untouched.
/// True when it was removed.
pub(crate) fn drop_build_output(data: &Path, folder: &Path) -> bool {
    let target = folder.join("target");
    if !std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    let ignored = git(data, folder, &[], &[], &["check-ignore", "-q", "--", "target/"]).is_ok();
    let tracked = git(data, folder, &[], &[], &["ls-files", "--", "target"]).map_or(true, |out| !out.is_empty());
    if !ignored || tracked {
        return false;
    }
    if let Err(e) = std::fs::remove_dir_all(&target) {
        eprintln!("[apex-deck] could not remove the build output in {}: {e}", folder.display());
        return false;
    }
    true
}

/// Git that talks to GitHub: the person's own config, so their credential
/// helper signs in, with hooks and fsmonitor still off.
fn git_remote(data: &Path, cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = crate::project_process::command_in(data, "git", cwd)?;
    cmd.args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"]).args(args);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(path) = crate::agents::login_path() {
        cmd.env("PATH", path);
    }
    let out = cmd.output().map_err(|e| format!("Could not run git {}: {e}", args.first().unwrap_or(&"")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(format!("git {} failed: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// A commit holding `copy`'s working tree (shortcut links left out) on top
/// of the copy's base, or `None` when the copy has no changes.
fn copy_changes(data: &Path, copy: &BotCopy) -> Result<Option<String>, String> {
    // On any other base, work merged in from the main folder would read as the agent's.
    let saved = git(data, &copy.work, &[&copy.work], &[], &["rev-parse", "--verify", &crate::bot_copies::base_ref(copy)]);
    if saved.ok().as_deref() != Some(copy.base.as_str()) {
        return Err(STALE_COPY.into());
    }
    let tree = crate::bot_copies::snapshot_tree_id(data, &copy.work)?;
    let base_tree = git(data, &copy.work, &[&copy.work], &[], &["rev-parse", &format!("{}^{{tree}}", copy.base)])?;
    if tree == base_tree {
        return Ok(None);
    }
    let commit = git(data, &copy.work, &[&copy.work], &[], &[
        "-c", "user.name=Deck", "-c", "user.email=deck@localhost",
        "commit-tree", &tree, "-p", &copy.base, "-m", "Deck task start: the copy's changes",
    ])?;
    Ok(Some(commit))
}

/// Links the shortcut paths that exist in `root` into `folder`, and makes
/// git ignore the links (a `node_modules/` rule doesn't match a link).
fn link_shortcuts(data: &Path, root: &Path, folder: &Path) -> Result<(), String> {
    let common = PathBuf::from(git(data, folder, &[folder], &[], &["rev-parse", "--path-format=absolute", "--git-common-dir"])?);
    let exclude = common.join("info").join("exclude");
    let mut rules = std::fs::read_to_string(&exclude).unwrap_or_default();
    let before = rules.clone();
    for rel in SHARED_SHORTCUT_PATHS {
        let target = root.join(rel);
        if !target.is_dir() {
            continue;
        }
        crate::git_changes::link_dir(&target, &folder.join(rel))
            .map_err(|e| format!("Could not link {} into {}: {e}", crate::assistant_git::external_path(&target).display(), crate::assistant_git::external_path(folder).display()))?;
        let rule = format!("/{rel}");
        if !rules.lines().any(|line| line.trim() == rule) {
            if !rules.is_empty() && !rules.ends_with('\n') {
                rules.push('\n');
            }
            rules.push_str(&rule);
            rules.push('\n');
        }
    }
    if rules != before {
        std::fs::create_dir_all(common.join("info")).map_err(|e| format!("Could not write {}: {e}", exclude.display()))?;
        std::fs::write(&exclude, rules).map_err(|e| format!("Could not write {}: {e}", exclude.display()))?;
    }
    Ok(())
}

/// Puts the copy back to its base, keeping its shortcut links, so its
/// fold has nothing to bring back.
fn reset_copy(data: &Path, copy: &BotCopy) -> Result<(), String> {
    git(data, &copy.work, &[&copy.work], &[], &["checkout", "-q", "--force", "--detach", &copy.base])?;
    let mut clean = vec!["clean", "-fdq"];
    for rel in SHARED_SHORTCUT_PATHS {
        clean.extend(["-e", rel]);
    }
    git(data, &copy.work, &[&copy.work], &[], &clean)?;
    Ok(())
}

impl TaskBranches {
    pub fn new(data: &Path) -> Self {
        Self {
            path: data.join("task-branches-v1.json"),
            cache: Mutex::new(None),
            #[cfg(test)]
            fail_save: Default::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_next_save(&self) {
        self.fail_save.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn save(&self, ledger: &Ledger) -> Result<(), String> {
        #[cfg(test)]
        if self.fail_save.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err("Injected task ledger save failure.".into());
        }
        crate::plain_file::save(&self.path, ledger)
    }

    fn edit<T>(&self, f: impl FnOnce(&mut Vec<TaskFolder>) -> Result<T, String>) -> Result<T, String> {
        let mut cache = self.cache.lock().map_err(|e| e.to_string())?;
        if cache.is_none() {
            let saved = crate::plain_file::read::<Ledger>(&self.path)?.unwrap_or(Ledger { version: 1, folders: Vec::new() });
            if saved.version != 1 {
                return Err(format!("{} is from a newer Deck (version {}).", self.path.display(), saved.version));
            }
            *cache = Some(saved);
        }
        let current = cache.as_ref().unwrap();
        let mut next = current.clone();
        let result = f(&mut next.folders)?;
        if current.folders != next.folders {
            if let Err(e) = self.save(&next) {
                *cache = None;
                return Err(e);
            }
            *cache = Some(next);
        }
        Ok(result)
    }

    /// Drops the saved record and returns `Ok(None)` if `folder.path` no longer exists.
    pub fn get(&self, thread: &str, agent: &str) -> Result<Option<TaskFolder>, String> {
        self.edit(|folders| {
            let Some(at) = folders.iter().position(|f| f.thread == thread && f.agent == agent) else { return Ok(None) };
            let folder = &folders[at];
            if !valid_branch(&folder.branch) {
                return Err("Invalid saved task branch name.".into());
            }
            let data = self.path.parent().expect("task ledger has a parent");
            let name = folder.branch.replace('/', "-");
            if folder.path.file_name() != Some(std::ffi::OsStr::new(&name)) {
                return Err("Saved task folder is outside its expected location.".into());
            }
            if folder.path.try_exists().map_err(|e| e.to_string())? {
                if !folder.path.is_dir() || folder.path.canonicalize().map_err(|e| e.to_string())? != folder.path {
                    return Err("Saved task folder is no longer its original directory.".into());
                }
                // Roots can change. Verify the saved location against the owning
                // repository instead of trusting an arbitrary path from the ledger.
                let raw = git(data, &folder.root, &[], &[], &["worktree", "list", "--porcelain", "-z"])?;
                if !crate::worktrees::parse_list(&raw, &data.join("apex-agent/tasks")).iter().any(|row| {
                    !row.main && !row.prunable && !row.task && row.branch.as_deref() == Some(folder.branch.as_str())
                        && crate::worktrees::same_path(Path::new(&row.path), &folder.path)
                }) {
                    return Err("Saved task folder is outside its expected location.".into());
                }
                return Ok(Some(folders[at].clone()));
            }
            folders.remove(at);
            Ok(None)
        })
    }

    /// Every recorded task folder that still exists where it was made.
    pub fn all(&self) -> Result<Vec<TaskFolder>, String> {
        let named = self.edit(|folders| Ok(folders.iter().map(|f| (f.thread.clone(), f.agent.clone())).collect::<Vec<_>>()))?;
        Ok(named.into_iter().filter_map(|(thread, agent)| self.get(&thread, &agent).ok().flatten()).collect())
    }

    /// Release only the task folder that the caller inspected. Its checkout
    /// and branch remain available on disk.
    pub(crate) fn abandon(&self, expected: &TaskFolder) -> Result<(), String> {
        self.edit(|folders| {
            folders.retain(|folder| folder != expected);
            Ok(())
        })
    }

    /// The task folder on this branch of this GitHub repository, if one still exists.
    pub fn owner(&self, repo: &str, branch: &str) -> Result<Option<TaskFolder>, String> {
        let named = self.edit(|folders| Ok(folders.iter().find(|f| f.repo == repo && f.branch == branch).map(|f| (f.thread.clone(), f.agent.clone()))))?;
        match named {
            Some((thread, agent)) => self.get(&thread, &agent),
            None => Ok(None),
        }
    }

    /// Always drops the record; removes the folder and branch only when nothing
    /// in them is missing from the merge.
    pub fn close(&self, data: &Path, thread: &str, agent: &str, why: Close) -> Result<Closed, String> {
        let folder = self.get(thread, agent)?;
        self.edit(|folders| {
            folders.retain(|f| !(f.thread == thread && f.agent == agent));
            Ok(())
        })?;
        let Some(folder) = folder else { return Ok(Closed::Removed) };
        let leave = |why: String| Ok(Closed::Kept { path: folder.path.clone(), why });
        // The task is over, so a folder kept for its source loses its build output.
        let kept = |why: String| {
            drop_build_output(data, &folder.path);
            leave(why)
        };
        let (head, result_oid) = match why {
            Close::Abandoned => return kept("the pull request was closed without merging".into()),
            Close::Leave(why) => return leave(why),
            Close::Merged { head, result_oid } => (head, result_oid),
        };
        let path = &folder.path;
        let read = |args: &[&str]| git(data, path, &[path], &[], args);
        let clean = read(&["status", "--porcelain"]).is_ok_and(|status| {
            status.lines().all(|line| SHARED_SHORTCUT_PATHS.contains(&line.get(3..).unwrap_or("").trim_end_matches('/')))
        });
        // At the merged head, or contained in the merge (GitHub's "Update branch" made a newer head).
        let at = read(&["rev-parse", "HEAD"]).unwrap_or_default();
        let contained = at == head || result_oid.as_deref().is_some_and(|merge| read(&["merge-base", "--is-ancestor", &at, merge]).is_ok());
        if !(clean && contained) {
            return kept("it has changes the pull request doesn't contain".into());
        }
        let registered = git(data, &folder.root, &[path], &[], &["worktree", "list", "--porcelain", "-z"])?;
        let row = crate::worktrees::parse_list(&registered, path).into_iter().find(|row| {
            !row.main && row.branch.as_ref() == Some(&folder.branch)
                && Path::new(&row.path).canonicalize().ok().as_deref() == Some(path)
        });
        match row {
            None => return kept("the registered worktree or branch changed".into()),
            // Someone locked it on purpose: leave everything in it alone.
            Some(row) if row.locked => return leave("Deck couldn't remove it: the worktree is locked".into()),
            _ => {}
        }
        // The links go first, so removing the folder can never reach what they point to.
        for rel in SHARED_SHORTCUT_PATHS {
            let link = path.join(rel);
            if std::fs::read_link(&link).is_ok() {
                // A Windows junction is a directory entry; a Unix link is a file.
                #[cfg(windows)]
                let removed = std::fs::remove_dir(&link).or_else(|_| std::fs::remove_file(&link));
                #[cfg(not(windows))]
                let removed = std::fs::remove_file(&link);
                if let Err(e) = removed {
                    return kept(format!("Deck couldn't unlink {rel}: {e}"));
                }
            }
        }
        let external = crate::assistant_git::external_path(path);
        if let Err(e) = git(data, &folder.root, &[path], &[], &["worktree", "remove", "--force", "--", &external.to_string_lossy()]) {
            // Git can empty a Linux bind mount. Only the host can remove its final directory entry.
            let emptied = cfg!(target_os = "linux") && std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none());
            if !emptied || std::fs::remove_dir(path).is_err() {
                // Git stops at a file it can't delete, but forgets the folder all
                // the same, so nothing would ever finish the job. Still listed
                // means Git refused before deleting anything: leave it alone.
                if still_listed(data, &folder.root, path) {
                    return kept(format!("Deck couldn't remove it: {e}"));
                }
                if let Err(e) = remove_held(path) {
                    return kept(format!("Deck couldn't remove it: {e}"));
                }
            }
        }
        let _ = crate::project_process::prune_worktrees(data, &folder.root);
        // `-D`: when the Mac's main wasn't updated, git doesn't know the branch is merged.
        // The folder is gone either way; a branch name left behind is harmless.
        if let Err(e) = git(data, &folder.root, &[], &[], &["branch", "-D", &folder.branch]) {
            eprintln!("[apex-deck] task branch {} stays: {e}", folder.branch);
        }
        Ok(Closed::Removed)
    }

    /// `root` is the thread's checkout; `copy` is the agent's active copy, if any.
    /// `named`: the repository the agent asked for, for a thread whose folder
    /// holds several checkouts (see `repos_in`).
    pub fn start(&self, data: &Path, root: &Path, copy: Option<&BotCopy>, thread: &str, agent: &str, branch: &str, named: Option<&str>) -> Result<Started, String> {
        if !valid_branch(branch) {
            return Err(NAMING.into());
        }
        if let Some(have) = self.get(thread, agent)? {
            return Err(format!("You already have a task branch in this thread: {} in {}.", have.branch, crate::assistant_git::external_path(&have.path).display()));
        }
        let top = match named {
            Some(named) => repo_named(data, root, named)?,
            None => match git(data, root, &[], &[], &["rev-parse", "--show-toplevel"]) {
                Ok(top) => std::fs::canonicalize(top.trim()).map_err(|e| format!("Cannot resolve {top}: {e}"))?,
                // A folder of checkouts: one is unambiguous, several must be named.
                Err(_) => match repos_in(data, root).as_slice() {
                    [one] => one.dir.clone(),
                    [] => return Err(NOT_GITHUB.into()),
                    many => return Err(multi_repo_refusal(many)),
                },
            },
        };
        let push = git(data, &top, &[], &[], &["remote", "get-url", "--push", "origin"]).map_err(|_| NOT_GITHUB.to_string())?;
        let repo = crate::thread_git::repository(&push).map_err(|_| NOT_GITHUB.to_string())?;
        let parent = crate::bot_copies::worktrees_dir(data, &top)?;
        let name = branch.replace('/', "-");
        let path = parent.join(&name);
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("A folder named {name} already exists in {}. Pick another name.", crate::assistant_git::external_path(&parent).display()));
        }
        let taken = || Err(format!("{branch} already exists. Pick another name."));
        if git(data, &top, &[], &[], &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
            return taken();
        }
        if !git_remote(data, &top, &["ls-remote", "--heads", "origin", &format!("refs/heads/{branch}")])?.is_empty() {
            return taken();
        }
        // Taken before anything changes, so a refusal below leaves the copy as it was.
        let changes = copy.map(|copy| copy_changes(data, copy)).transpose()?.flatten();
        git_remote(data, &top, &["fetch", "--no-tags", "origin", "+refs/heads/main:refs/remotes/origin/main"])?;
        // `git worktree add` fills an empty folder, and the jail can only show
        // one that already exists, so the folder is made first.
        crate::worktrees::reserve_folder(&path)?;
        let made = (|| -> Result<Started, String> {
            let external = crate::assistant_git::external_path(&path);
            let folder_arg = external.to_str().ok_or("The folder's path is not valid UTF-8.")?;
            git(data, &top, &[&path], &[], &["worktree", "add", "-q", "--no-track", "-b", branch, folder_arg, "origin/main"])?;
            let mut conflicts = Vec::new();
            if let Some(commit) = &changes {
                let picked = git(data, &path, &[&path], &[], &["-c", "user.name=Deck", "-c", "user.email=deck@localhost", "cherry-pick", "--no-commit", commit]);
                if let Err(why) = picked {
                    conflicts = git(data, &path, &[&path], &[], &["diff", "--name-only", "--diff-filter=U"])?.lines().map(str::to_owned).collect();
                    if conflicts.is_empty() {
                        return Err(why);
                    }
                }
                // Both a clean pick and a conflicted one leave MERGE_MSG and
                // AUTO_MERGE behind; this keeps the staged changes and markers.
                git(data, &path, &[&path], &[], &["cherry-pick", "--quit"])?;
            }
            link_shortcuts(data, &top, &path)?;
            let path = std::fs::canonicalize(&path).map_err(|e| format!("Cannot resolve {}: {e}", path.display()))?;
            let folder = TaskFolder { thread: thread.into(), agent: agent.into(), branch: branch.into(), path, repo, root: top.clone() };
            Ok(Started { folder, moved: changes.is_some(), conflicts, copy_left: None })
        })();
        let started = match made {
            Ok(started) => started,
            Err(why) => {
                let external = crate::assistant_git::external_path(&path);
                let _ = git(data, &top, &[&path], &[], &["worktree", "remove", "--force", &external.to_string_lossy()]);
                let _ = std::fs::remove_dir_all(&path);
                let _ = crate::project_process::prune_worktrees(data, &top);
                let _ = git(data, &top, &[], &[], &["branch", "-D", branch]);
                return Err(why);
            }
        };
        // Recorded before the copy is touched, so the folder is never orphaned.
        let folder = started.folder.clone();
        self.edit(|folders| {
            folders.retain(|f| !(f.thread == folder.thread && f.agent == folder.agent));
            folders.push(folder);
            Ok(())
        })?;
        let copy_left = match (copy, &changes) {
            (Some(copy), Some(_)) => reset_copy(data, copy).err(),
            _ => None,
        };
        Ok(Started { copy_left, ..started })
    }
}

/// A main checkout for tests whose `origin` fetches from a local bare
/// repository and pushes to GitHub (never reached), with `main` pushed.
/// The bare repository sits inside the checkout's own `.git`: on Linux,
/// Deck's git runs in a jail that sees the checkout and its `.git`, not the
/// rest of `/tmp`.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;
    use crate::project_process::{fixture_git_command, TestDataDir};

    pub(crate) fn git(cwd: &Path, args: &[&str]) -> String {
        let out = fixture_git_command().args(args).current_dir(cwd).output().unwrap();
        assert!(out.status.success(), "git {args:?} in {}: {}", cwd.display(), String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    pub(crate) struct Repo {
        pub(crate) data: TestDataDir,
        root: TestDataDir,
        pub(crate) bare: PathBuf,
        pub(crate) store: TaskBranches,
    }
    /// A checkout at `dir` whose `origin` fetches from its own bare repository
    /// (inside its `.git`) and pushes to `github.com/<slug>` (never reached).
    pub(crate) fn checkout(dir: &Path, slug: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-qb", "main"]);
        let bare = dir.join(".git").join("github.git");
        git(dir, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(dir, &["config", "user.name", "Fixture"]);
        git(dir, &["config", "user.email", "test@example.invalid"]);
        std::fs::write(dir.join(".gitignore"), "node_modules/\n").unwrap();
        std::fs::write(dir.join("shared.txt"), "a\n").unwrap();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/inner.txt"), "inner\n").unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", "base"]);
        git(dir, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(dir, &["config", "remote.origin.pushurl", &format!("https://github.com/{slug}.git")]);
        git(dir, &["config", "http.proxy", "http://127.0.0.1:9"]);
        git(dir, &["push", "-q", bare.to_str().unwrap(), "main:main"]);
        git(dir, &["fetch", "-q", "origin"]);
        bare
    }
    /// A thread folder that is not itself a checkout, holding one checkout per
    /// name: what a person points Deck at when their work sits in several repos.
    pub(crate) struct Several {
        pub(crate) data: TestDataDir,
        parent: TestDataDir,
        names: Vec<String>,
        pub(crate) store: TaskBranches,
    }
    impl Several {
        pub(crate) fn new(names: &[&str]) -> Self {
            let (data, parent) = (TestDataDir::new(), TestDataDir::new());
            for name in names {
                checkout(&parent.path().join(name), &format!("test/{name}"));
            }
            let store = TaskBranches::new(data.path());
            Self { data, parent, names: names.iter().map(|n| n.to_string()).collect(), store }
        }
        pub(crate) fn parent(&self) -> &Path { self.parent.path() }
        pub(crate) fn root(&self, name: &str) -> PathBuf { std::fs::canonicalize(self.parent.path().join(name)).unwrap() }
        /// Where Deck puts this checkout's task folders.
        pub(crate) fn worktrees(&self, name: &str) -> PathBuf {
            self.parent.path().canonicalize().unwrap().join(".deck").join("worktrees").join(name)
        }
        pub(crate) fn start(&self, name: Option<&str>, agent: &str, branch: &str) -> Result<Started, String> {
            self.store.start(self.data.path(), self.parent(), None, "t", agent, branch, name)
        }
    }
    impl Drop for Several {
        fn drop(&mut self) {
            for name in &self.names {
                let _ = std::fs::remove_dir_all(self.worktrees(name));
            }
        }
    }
    impl Repo {
        pub(crate) fn new() -> Self {
            let (data, root) = (TestDataDir::new(), TestDataDir::new());
            let r = root.path();
            git(r, &["init", "-qb", "main"]);
            let bare = r.join(".git").join("github.git");
            git(r, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
            git(r, &["config", "user.name", "Fixture"]);
            git(r, &["config", "user.email", "test@example.invalid"]);
            std::fs::write(r.join(".gitignore"), "node_modules/\n").unwrap();
            std::fs::write(r.join("shared.txt"), "a\n").unwrap();
            std::fs::create_dir_all(r.join("sub")).unwrap();
            std::fs::write(r.join("sub/inner.txt"), "inner\n").unwrap();
            git(r, &["add", "-A"]);
            git(r, &["commit", "-qm", "base"]);
            git(r, &["remote", "add", "origin", bare.to_str().unwrap()]);
            git(r, &["config", "remote.origin.pushurl", "https://github.com/test/repo.git"]);
            // Nothing in a test reaches GitHub: a merge worker's push fails here, locally.
            git(r, &["config", "http.proxy", "http://127.0.0.1:9"]);
            git(r, &["push", "-q", bare.to_str().unwrap(), "main:main"]);
            git(r, &["fetch", "-q", "origin"]);
            let store = TaskBranches::new(data.path());
            Self { data, root, bare, store }
        }
        pub(crate) fn root(&self) -> &Path { self.root.path() }
        /// Where Deck puts this checkout's copies and task folders.
        pub(crate) fn parent(&self) -> PathBuf {
            let root = std::fs::canonicalize(self.root()).unwrap();
            root.parent().unwrap().join(".deck").join("worktrees").join(root.file_name().unwrap())
        }
        pub(crate) fn copy(&self, agent: &str) -> BotCopy {
            crate::bot_copies::create_copy(self.root(), self.data.path(), "t", agent).unwrap()
        }
        pub(crate) fn start(&self, copy: Option<&BotCopy>, agent: &str, branch: &str) -> Result<Started, String> {
            self.store.start(self.data.path(), self.root(), copy, "t", agent, branch, None)
        }
        /// Moves `main` on GitHub (the bare origin) without touching the checkout's `main`.
        pub(crate) fn advance_origin(&self, file: &str, text: &str) {
            let r = self.root();
            git(r, &["switch", "-qc", "upstream"]);
            std::fs::write(r.join(file), text).unwrap();
            git(r, &["commit", "-qam", "upstream change"]);
            git(r, &["push", "-q", self.bare.to_str().unwrap(), "upstream:main"]);
            git(r, &["switch", "-q", "main"]);
            git(r, &["branch", "-qD", "upstream"]);
        }
    }
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.parent());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{git, Repo, Several};
    use super::*;

    const NAMING: &str = "Use a branch name like fix/paste-images: feat, fix, chore, docs, ci, refactor, test or perf, a slash, then lowercase letters, digits and dashes.";

    /// `git status --porcelain` without the shared shortcut links.
    fn status(dir: &Path) -> Vec<String> {
        git(dir, &["status", "--porcelain"]).lines().filter(|l| !l.ends_with(" node_modules") && !l.ends_with(" node_modules/")).map(str::to_owned).collect()
    }
    fn no_pick_leftovers(folder: &Path) {
        let git_dir = PathBuf::from(git(folder, &["rev-parse", "--absolute-git-dir"]));
        for name in ["MERGE_MSG", "AUTO_MERGE", "CHERRY_PICK_HEAD"] {
            assert!(!git_dir.join(name).exists(), "{name} left in {}", git_dir.display());
        }
    }

    #[test]
    fn configured_root_is_shared_and_changing_it_preserves_active_tasks() {
        let repo = Repo::new();
        let data = repo.data.path();
        let store = crate::storage::Store::new(data.join("saved-chats-v1"));
        let custom_dir = crate::project_process::TestDataDir::new();
        let custom = custom_dir.path().canonicalize().unwrap();
        let prefs = serde_json::json!({"worktrees":{
            "root":"~/global",
            "environments":[{"project":repo.root(),"root":custom}]
        }});
        store.save_settings(&prefs).unwrap();
        let parent = custom.join(repo.root().file_name().unwrap());
        let copy = repo.copy("a");
        assert_eq!(copy.work, parent.join("agent-worktrees").join("agent-a-t"));
        assert!(crate::bot_copies::is_copy_work(data, &copy));
        let started = repo.start(None, "b", "fix/example").unwrap();
        assert_eq!(started.folder.path, parent.join("fix-example"));
        store.save_settings(&serde_json::json!({"worktrees":{"root":"~/next"}})).unwrap();
        assert_eq!(repo.store.get("t", "b").unwrap(), Some(started.folder));
        assert!(crate::bot_copies::is_copy_work(data, &copy));
        let next = crate::bot_copies::worktrees_dir(data, repo.root()).unwrap();
        let root = std::fs::canonicalize(repo.root()).unwrap();
        assert_eq!(next, root.parent().unwrap().join("next").join(root.file_name().unwrap()));
    }

    #[test]
    fn start_moves_only_this_agents_changes() {
        let repo = Repo::new();
        // Another agent's work, not folded or committed yet, is in the copy's base.
        std::fs::write(repo.root().join("other.txt"), "theirs\n").unwrap();
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("mine.txt"), "mine\n").unwrap();
        let started = repo.start(Some(&copy), "a", "fix/paste-images").unwrap();
        let folder = &started.folder.path;
        assert_eq!(git(folder, &["diff", "--name-only", "origin/main"]), "mine.txt");
        assert_eq!(std::fs::read_to_string(folder.join("mine.txt")).unwrap(), "mine\n");
        assert!(!folder.join("other.txt").exists());
        no_pick_leftovers(folder);
        assert_eq!(*folder, std::fs::canonicalize(git(folder, &["rev-parse", "--show-toplevel"])).unwrap());
        assert_eq!(*folder, repo.parent().join("fix-paste-images"));
        assert_eq!(git(folder, &["symbolic-ref", "--short", "HEAD"]), "fix/paste-images");
        assert_eq!((started.moved, started.conflicts.len()), (true, 0));
        assert_eq!(started.folder.repo, "test/repo");
        // The copy is back to its base: nothing for the fold to bring back.
        assert_eq!(git(&copy.work, &["rev-parse", "HEAD"]), copy.base);
        assert!(status(&copy.work).is_empty(), "{:?}", status(&copy.work));
        assert!(!copy.work.join("mine.txt").exists());
        assert!(copy.work.join("other.txt").exists(), "the base keeps the other agent's file");
        assert_eq!(repo.store.get("t", "a").unwrap(), Some(started.folder.clone()));
        assert_eq!(repo.store.get("t", "b").unwrap(), None);
    }

    #[tokio::test]
    async fn start_while_fixing_a_clash_moves_only_this_agents_changes() {
        use crate::bot_copies::{load_copies, FoldQueue, FoldTask};
        use std::sync::{Arc, Mutex};
        let repo = Repo::new();
        let data = repo.data.path();
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("shared.txt"), "mine\n").unwrap();
        std::fs::write(copy.work.join("mine.txt"), "mine\n").unwrap();
        std::fs::write(repo.root().join("shared.txt"), "theirs\n").unwrap();
        std::fs::write(repo.root().join("extra.txt"), "uncommitted\n").unwrap();
        let queue = Arc::new(FoldQueue::new(data.to_path_buf()));
        let fold = |copy: BotCopy| queue.enqueue(FoldTask {
            thread: "t".into(),
            copy,
            editor_handle: Arc::new(Mutex::new(None)),
            event_sink: Arc::new(|_| {}),
            reconcile: Some(Arc::new(|_, _, _| Box::pin(async { Ok(()) }))),
            room: None,
        });
        fold(copy.clone());
        queue.wait_idle().await;

        // The turn that fixes the clash loads the saved record, as the host does.
        let record = load_copies(data).remove(0);
        assert!(crate::bot_copies::adoptable(&record.state), "{record:?}");
        std::fs::write(record.work.join("shared.txt"), "both\n").unwrap();
        let started = repo.start(Some(&record), "a", "fix/clash").unwrap();
        let changed = git(&started.folder.path, &["diff", "--name-only", "origin/main"]);
        let mut changed: Vec<&str> = changed.lines().collect();
        changed.sort();
        changed.dedup();
        assert_eq!(changed, ["mine.txt", "shared.txt"]);

        fold(record);
        queue.wait_idle().await;
        assert!(load_copies(data).is_empty(), "{:?}", load_copies(data));
        assert_eq!(std::fs::read_to_string(repo.root().join("shared.txt")).unwrap(), "theirs\n");
        assert!(!repo.root().join("mine.txt").exists());
    }

    #[test]
    fn start_refuses_a_base_that_differs_from_gits() {
        let repo = Repo::new();
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("mine.txt"), "mine\n").unwrap();
        let base_ref = crate::bot_copies::base_ref(&copy);
        git(repo.root(), &["commit", "-q", "--allow-empty", "-m", "elsewhere"]);
        for change in [&["update-ref", &base_ref, "HEAD"][..], &["update-ref", "-d", &base_ref]] {
            git(repo.root(), change);
            assert_eq!(repo.start(Some(&copy), "a", "fix/stale").unwrap_err(), STALE_COPY);
            assert_eq!(repo.store.get("t", "a").unwrap(), None);
            assert!(!repo.parent().join("fix-stale").exists());
            assert!(git(repo.root(), &["branch", "--list", "fix/stale"]).is_empty());
            assert!(copy.work.join("mine.txt").exists());
        }
    }

    #[test]
    fn start_reports_conflicts_and_keeps_the_markers() {
        let repo = Repo::new();
        repo.advance_origin("shared.txt", "origin\n");
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("shared.txt"), "mine\n").unwrap();
        let started = repo.start(Some(&copy), "a", "fix/paste-images").unwrap();
        assert_eq!(started.conflicts, vec!["shared.txt".to_string()]);
        assert!(started.moved);
        let text = std::fs::read_to_string(started.folder.path.join("shared.txt")).unwrap();
        assert!(text.contains("<<<<<<<") && text.contains("origin") && text.contains("mine"), "{text}");
        no_pick_leftovers(&started.folder.path);
        assert_eq!(git(&copy.work, &["rev-parse", "HEAD"]), copy.base);
        assert!(status(&copy.work).is_empty());
    }

    #[test]
    fn start_without_a_copy_moves_nothing() {
        let repo = Repo::new();
        repo.advance_origin("shared.txt", "newer\n");
        let started = repo.start(None, "a", "feat/alert-timer").unwrap();
        let folder = &started.folder.path;
        assert_eq!(git(folder, &["rev-parse", "HEAD"]), git(repo.root(), &["rev-parse", "origin/main"]));
        assert_eq!(std::fs::read_to_string(folder.join("shared.txt")).unwrap(), "newer\n", "made from GitHub's main, not the checkout's");
        assert!(status(folder).is_empty(), "{:?}", status(folder));
        assert_eq!((started.moved, started.conflicts.len()), (false, 0));
    }

    #[test]
    fn start_refuses_bad_names_existing_branches_and_folders() {
        let repo = Repo::new();
        for name in ["Fix/X", "fix", "fix/a b", "feature/x", "fix/", "fix/-x", "fix/a/b", "fix/a_b"] {
            assert_eq!(repo.start(None, "a", name).unwrap_err(), NAMING, "{name}");
        }
        git(repo.root(), &["branch", "fix/paste-images"]);
        assert_eq!(repo.start(None, "a", "fix/paste-images").unwrap_err(), "fix/paste-images already exists. Pick another name.");
        git(repo.root(), &["push", "-q", repo.bare.to_str().unwrap(), "main:refs/heads/fix/remote-only"]);
        assert_eq!(repo.start(None, "a", "fix/remote-only").unwrap_err(), "fix/remote-only already exists. Pick another name.");
        std::fs::create_dir_all(repo.parent().join("fix-taken")).unwrap();
        // The folder is named as git reports it, which on Windows mixes slashes.
        let taken = repo.start(None, "a", "fix/taken").unwrap_err();
        assert!(taken.starts_with("A folder named fix-taken already exists in ") && taken.ends_with(". Pick another name."), "{taken}");
        assert_eq!(repo.store.get("t", "a").unwrap(), None, "nothing was started");
        // The type is part of the folder's name, so these two don't collide.
        let feat = repo.start(None, "a", "feat/paste-images").unwrap();
        let fix = repo.start(None, "b", "fix/other-images").unwrap();
        assert_eq!(feat.folder.path, repo.parent().join("feat-paste-images"));
        assert_ne!(feat.folder.path, fix.folder.path);
    }

    #[test]
    fn start_refuses_a_second_task_branch() {
        let repo = Repo::new();
        let first = repo.start(None, "a", "fix/one").unwrap();
        assert_eq!(
            repo.start(None, "a", "fix/two").unwrap_err(),
            format!("You already have a task branch in this thread: fix/one in {}.", crate::assistant_git::external_path(&first.folder.path).display())
        );
        assert!(!repo.parent().join("fix-two").exists());
    }

    #[test]
    fn a_deleted_task_folder_drops_its_stale_record() {
        let repo = Repo::new();
        let first = repo.start(None, "a", "fix/one").unwrap();
        std::fs::remove_dir_all(&first.folder.path).unwrap();
        assert_eq!(repo.store.get("t", "a").unwrap(), None);
        assert_eq!(TaskBranches::new(repo.data.path()).get("t", "a").unwrap(), None, "the record is gone from disk too");
        let again = repo.start(None, "a", "fix/two").unwrap();
        assert_eq!(repo.store.get("t", "a").unwrap(), Some(again.folder));
    }

    #[test]
    fn the_node_modules_link_is_ignored_and_missing_shortcuts_are_skipped() {
        let repo = Repo::new();
        std::fs::create_dir_all(repo.root().join("node_modules/pkg")).unwrap();
        std::fs::write(repo.root().join("node_modules/pkg/index.js"), "x").unwrap();
        let before = git(repo.root(), &["status", "--porcelain", "--ignored"]);
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("mine.txt"), "mine\n").unwrap();
        let started = repo.start(Some(&copy), "a", "fix/linked").unwrap();
        let folder = &started.folder.path;
        assert!(folder.join("node_modules/pkg/index.js").exists(), "the shortcut is linked");
        assert_eq!(git(folder, &["status", "--porcelain"]), "A  mine.txt");
        git(folder, &["add", "-A"]);
        assert_eq!(git(folder, &["diff", "--cached", "--name-only", "origin/main"]), "mine.txt");
        assert_eq!(git(repo.root(), &["status", "--porcelain", "--ignored"]), before, "the main checkout's status is unchanged");

        let bare = Repo::new();
        let started = bare.start(None, "a", "fix/no-modules").unwrap();
        assert!(std::fs::symlink_metadata(started.folder.path.join("node_modules")).is_err(), "nothing to link");
        assert_eq!(git(&started.folder.path, &["status", "--porcelain"]), "");
    }

    #[tokio::test]
    async fn the_agents_task_folder_is_where_its_turns_run() {
        use apex_core::{CopyProvider, ParticipantId};
        let repo = Repo::new();
        let started = repo.start(None, "a", "fix/turns").unwrap();
        let copies = |thread_dir: PathBuf| crate::bot_copies::BotCopies::new(
            repo.data.path().to_path_buf(), "t".into(), thread_dir, Default::default(), std::sync::Arc::new(|_: apex_core::RoomEvent| {}), Default::default(),
        ).with_task_branches(std::sync::Arc::new(TaskBranches::new(repo.data.path())));
        // The turn runs, and is told it runs, in the folder as git takes it:
        // never Windows' \\?\ form, which git refuses.
        let plain = crate::assistant_git::external_path(&started.folder.path).into_owned();
        let grant = copies(repo.root().to_path_buf()).active_copy(&ParticipantId::new("a")).await.unwrap();
        assert_eq!(grant, apex_core::CopyGrant { path: plain.clone(), task_branch: Some("fix/turns".into()) });
        assert!(!grant.path.to_string_lossy().starts_with(r"\\?\"));
        // A thread on a subfolder starts in the same subfolder of the task folder.
        let grant = copies(repo.root().join("sub")).active_copy(&ParticipantId::new("a")).await.unwrap();
        assert_eq!(grant.path, plain.join("sub"));
        assert_eq!(copies(repo.root().to_path_buf()).active_copy(&ParticipantId::new("b")).await, None, "another agent has none");
        // Deleted outside Deck: the record goes, and the next turn is an ordinary one.
        std::fs::remove_dir_all(&started.folder.path).unwrap();
        assert_eq!(copies(repo.root().to_path_buf()).active_copy(&ParticipantId::new("a")).await, None);
        assert_eq!(repo.store.get("t", "a").unwrap(), None);
    }

    fn merged(repo: &Repo, agent: &str, head: &str, result_oid: Option<String>) -> Closed {
        repo.store.close(repo.data.path(), "t", agent, Close::Merged { head: head.into(), result_oid }).unwrap()
    }

    #[test]
    fn after_the_update_the_task_folder_and_branch_are_removed() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/done").unwrap().folder.path;
        std::fs::create_dir_all(repo.root().join("node_modules")).unwrap();
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        assert_eq!(merged(&repo, "a", &head, None), Closed::Removed);
        assert!(std::fs::symlink_metadata(&folder).is_err(), "the folder is gone");
        assert_eq!(git(repo.root(), &["branch", "--list", "fix/done"]), "", "the branch is gone");
        assert!(!git(repo.root(), &["worktree", "list"]).contains("fix-done"));
        assert_eq!(repo.store.get("t", "a").unwrap(), None);
        assert!(repo.root().join("node_modules").is_dir(), "the linked shortcut's target is untouched");
    }

    #[test]
    fn a_task_folder_whose_head_is_contained_in_the_merge_commit_is_removed() {
        // GitHub's "Update branch" merged main into the PR first: the merged head is newer than the folder.
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/updated").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let mine = git(&folder, &["rev-parse", "HEAD"]);
        let tree = git(&folder, &["rev-parse", "HEAD^{tree}"]);
        let main = git(repo.root(), &["rev-parse", "origin/main"]);
        let updated = git(&folder, &["commit-tree", &tree, "-p", &mine, "-p", &main, "-m", "Merge main into fix/updated"]);
        let merge = git(&folder, &["commit-tree", &tree, "-p", &main, "-p", &updated, "-m", "Merge pull request #42"]);
        assert_eq!(merged(&repo, "a", &updated, Some(merge)), Closed::Removed);
        assert!(std::fs::symlink_metadata(&folder).is_err());
    }

    #[test]
    fn a_task_folder_with_changes_or_new_commits_is_kept() {
        let repo = Repo::new();
        let kept = |agent: &str, branch: &str, change: &dyn Fn(&Path)| {
            let folder = repo.start(None, agent, branch).unwrap().folder.path;
            git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
            let head = git(&folder, &["rev-parse", "HEAD"]);
            change(&folder);
            let closed = merged(&repo, agent, &head, None);
            assert_eq!(closed, Closed::Kept { path: folder.clone(), why: "it has changes the pull request doesn't contain".into() }, "{branch}");
            assert!(folder.is_dir(), "{branch}: the folder stays");
            assert_eq!(git(repo.root(), &["branch", "--list", branch]), format!("+ {branch}"), "{branch}: the branch stays");
            assert_eq!(repo.store.get("t", agent).unwrap(), None, "{branch}: the record goes either way");
        };
        kept("a", "fix/dirty", &|folder| std::fs::write(folder.join("unsaved.txt"), "work in progress\n").unwrap());
        kept("b", "fix/later", &|folder| { git(folder, &["commit", "--allow-empty", "-qm", "after the PR"]); });
        // A pull request closed without merging keeps the folder too.
        let folder = repo.start(None, "c", "fix/closed").unwrap().folder.path;
        assert!(matches!(repo.store.close(repo.data.path(), "t", "c", Close::Abandoned).unwrap(), Closed::Kept { .. }));
        assert!(folder.is_dir());
        assert_eq!(repo.store.get("t", "c").unwrap(), None);
    }

    /// A Cargo build's output in `folder`, ignored the way the real repository ignores it.
    fn built(repo: &Repo, folder: &Path) -> PathBuf {
        let exclude = PathBuf::from(git(repo.root(), &["rev-parse", "--git-common-dir"]));
        let exclude = if exclude.is_absolute() { exclude } else { repo.root().join(exclude) }.join("info/exclude");
        std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        std::fs::write(&exclude, "target\n").unwrap();
        let target = folder.join("target/debug");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("apex-daemon"), "binary").unwrap();
        folder.join("target")
    }

    #[test]
    fn a_kept_task_folder_loses_its_build_output_once_the_task_is_over() {
        let repo = Repo::new();
        // Merged, but kept for unsaved work: the source stays, the build output goes.
        let folder = repo.start(None, "a", "fix/dirty").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        std::fs::write(folder.join("unsaved.txt"), "work in progress\n").unwrap();
        let target = built(&repo, &folder);
        assert!(matches!(merged(&repo, "a", &head, None), Closed::Kept { .. }));
        assert!(!target.exists(), "the build output is gone");
        assert!(folder.join("unsaved.txt").is_file(), "the unsaved work stays");

        // Closed without merging: the same.
        let folder = repo.start(None, "b", "fix/closed").unwrap().folder.path;
        let target = built(&repo, &folder);
        assert!(matches!(repo.store.close(repo.data.path(), "t", "b", Close::Abandoned).unwrap(), Closed::Kept { .. }));
        assert!(!target.exists());

        // An agent still working in it keeps its build.
        let folder = repo.start(None, "c", "fix/busy").unwrap().folder.path;
        let target = built(&repo, &folder);
        assert!(matches!(repo.store.close(repo.data.path(), "t", "c", Close::Leave("busy".into())).unwrap(), Closed::Kept { .. }));
        assert!(target.join("debug/apex-daemon").is_file());
    }

    /// Windows caps ordinary paths at 260 characters, and Git gives up on a
    /// longer one ("Filename too long") unless Deck turns long paths on.
    #[test]
    fn a_merged_task_folder_with_very_long_build_paths_is_removed() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/long-paths").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        let mut deep = built(&repo, &folder);
        for _ in 0..6 {
            deep.push("intermediates-".repeat(4));
        }
        std::fs::create_dir_all(&deep).unwrap();
        let file = deep.join("classes.dex");
        std::fs::write(&file, "binary").unwrap();
        assert!(file.strip_prefix(&folder).unwrap().as_os_str().len() > 260);
        assert_eq!(merged(&repo, "a", &head, None), Closed::Removed);
        assert!(std::fs::symlink_metadata(&folder).is_err(), "the folder is gone");
        assert!(!git(repo.root(), &["worktree", "list"]).contains("fix-long-paths"));
    }

    /// A folder nothing can be deleted from, as an open file makes one on Windows.
    #[cfg(unix)]
    fn hold(folder: &Path, held: bool) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(if held { 0o555 } else { 0o755 })).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_merged_task_folder_held_for_a_moment_is_still_removed() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/held").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        let debug = built(&repo, &folder).join("debug");
        hold(&debug, true);
        let release = std::thread::spawn(move || {
            std::thread::sleep(HELD_PAUSE * 3);
            hold(&debug, false);
        });
        let closed = merged(&repo, "a", &head, None);
        release.join().unwrap();
        assert_eq!(closed, Closed::Removed);
        assert!(std::fs::symlink_metadata(&folder).is_err(), "the folder is gone");
        assert!(git(repo.root(), &["branch", "--list", "fix/held"]).is_empty(), "and so is its branch");
    }

    #[cfg(unix)]
    #[test]
    fn a_merged_task_folder_still_held_is_kept_and_says_why() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/in-use").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        let debug = built(&repo, &folder).join("debug");
        hold(&debug, true);
        let closed = merged(&repo, "a", &head, None);
        hold(&debug, false);
        let Closed::Kept { path, why } = closed else { panic!("said it removed a folder that is still there") };
        assert_eq!(path, folder);
        assert!(why.starts_with("Deck couldn't remove it: "), "{why}");
        assert!(debug.join("apex-daemon").is_file());
    }

    /// Deck deletes a folder itself only once Git has let go of it, so a folder
    /// it can't look at has to count as listed.
    #[cfg(unix)]
    #[test]
    fn a_task_folder_that_cannot_be_looked_at_still_counts_as_listed() {
        use std::os::unix::fs::PermissionsExt;
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/unreadable").unwrap().folder;
        let parent = folder.path.parent().unwrap();
        let mode = |mode| std::fs::set_permissions(parent, std::fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        let hidden = folder.path.canonicalize().is_err();
        let listed = still_listed(repo.data.path(), &folder.root, &folder.path);
        mode(0o755);
        assert!(hidden, "the test needs a folder that can't be resolved");
        assert!(listed);
    }

    /// Git deletes the folder first and its own record of it second. When only
    /// the record is held, the folder is gone and nothing was kept.
    #[cfg(unix)]
    #[test]
    fn a_task_folder_that_is_gone_is_not_reported_as_kept() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/record-held").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        let record = PathBuf::from(git(&folder, &["rev-parse", "--absolute-git-dir"]));
        hold(&record, true);
        let closed = merged(&repo, "a", &head, None);
        let recorded = record.join("gitdir").is_file();
        hold(&record, false);
        assert!(recorded, "the test needs Git's record to survive");
        assert_eq!(closed, Closed::Removed);
        assert!(std::fs::symlink_metadata(&folder).is_err(), "the folder is gone");
    }

    #[test]
    fn a_tracked_or_linked_target_folder_is_not_build_output() {
        let repo = Repo::new();
        // Tracked files under target/ are source, even if target is ignored.
        let folder = repo.start(None, "a", "fix/tracked").unwrap().folder.path;
        let target = built(&repo, &folder);
        git(&folder, &["add", "-f", "target/debug/apex-daemon"]);
        git(&folder, &["commit", "-qm", "track it"]);
        assert!(matches!(repo.store.close(repo.data.path(), "t", "a", Close::Abandoned).unwrap(), Closed::Kept { .. }));
        assert!(target.join("debug/apex-daemon").is_file());

        // A link named target is followed nowhere.
        let folder = repo.start(None, "b", "fix/linked-target").unwrap().folder.path;
        let elsewhere = repo.parent().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep.txt"), "keep").unwrap();
        built(&repo, &folder);
        std::fs::remove_dir_all(folder.join("target")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&elsewhere, folder.join("target")).unwrap();
        repo.store.close(repo.data.path(), "t", "b", Close::Abandoned).unwrap();
        assert!(elsewhere.join("keep.txt").is_file());
    }

    #[test]
    fn unstaged_first_status_entry_keeps_its_full_filename() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/status").unwrap().folder.path;
        let file = folder.join("anode_modules");
        std::fs::write(&file, "original").unwrap();
        git(&folder, &["add", "anode_modules"]);
        git(&folder, &["commit", "-qm", "track file"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        std::fs::write(&file, "user edit").unwrap();
        assert!(matches!(merged(&repo, "a", &head, None), Closed::Kept { .. }));
        assert_eq!(std::fs::read_to_string(file).unwrap(), "user edit");
    }

    #[test]
    fn a_mismatched_ledger_path_cannot_select_or_remove_a_worktree() {
        let repo = Repo::new();
        let folder = repo.start(None, "a", "fix/saved").unwrap().folder;
        repo.store.edit(|folders| { folders[0].path = folder.root.clone(); Ok(()) }).unwrap();
        assert!(repo.store.get("t", "a").is_err());
        assert!(repo.store.close(repo.data.path(), "t", "a", Close::Abandoned).is_err());
        assert!(folder.path.join(".git").is_file());
    }

    #[test]
    fn the_record_is_a_plain_file_beside_the_copies() {
        // Protected ledgers take only the names the root broker lists; this one is the user's own file.
        let repo = Repo::new();
        let started = repo.start(None, "a", "fix/plain").unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(repo.data.path().join("task-branches-v1.json")).unwrap()).unwrap();
        assert_eq!(saved["version"], 1);
        assert_eq!(saved["folders"][0]["branch"], "fix/plain");
        assert_eq!(saved["folders"][0]["path"].as_str(), started.folder.path.to_str());
        assert!(!crate::authority_file::fixture_path(&repo.data.path().join("task-branches-v1.json")).exists());
        assert_eq!(TaskBranches::new(repo.data.path()).get("t", "a").unwrap(), Some(started.folder), "read back after a restart");
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_cannot_be_emptied_keeps_the_task_folder_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let repo = Repo::new();
        let copy = repo.copy("a");
        std::fs::write(copy.work.join("sub/inner.txt"), "mine\n").unwrap();
        // Git can't write the restored file back into a read-only folder.
        std::fs::set_permissions(copy.work.join("sub"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let started = repo.start(Some(&copy), "a", "fix/stuck-copy");
        std::fs::set_permissions(copy.work.join("sub"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = started.unwrap();
        assert!(started.copy_left.is_some(), "the agent is told its copy still holds the changes");
        assert_eq!(std::fs::read_to_string(started.folder.path.join("sub/inner.txt")).unwrap(), "mine\n");
        assert_eq!(repo.store.get("t", "a").unwrap(), Some(started.folder), "the folder is recorded, not orphaned");
    }

    #[test]
    fn a_folder_git_cannot_remove_is_kept_and_says_why() {
        let repo = Repo::new();
        std::fs::create_dir_all(repo.root().join("node_modules/pkg")).unwrap();
        let folder = repo.start(None, "a", "fix/locked").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        git(repo.root(), &["worktree", "lock", "--reason", "in use", folder.to_str().unwrap()]);
        let closed = merged(&repo, "a", &head, None);
        let Closed::Kept { path, why } = closed else { panic!("removed a locked worktree") };
        assert_eq!(path, folder);
        assert!(why.starts_with("Deck couldn't remove it: "), "{why}");
        assert!(folder.is_dir());
        assert_eq!(repo.store.get("t", "a").unwrap(), None);
        assert!(folder.join("node_modules/pkg").is_dir());
        git(repo.root(), &["worktree", "unlock", folder.to_str().unwrap()]);
    }

    #[cfg(unix)]
    #[test]
    fn a_shortcut_link_that_cannot_be_removed_keeps_the_folder() {
        use std::os::unix::fs::PermissionsExt;
        let repo = Repo::new();
        std::fs::create_dir_all(repo.root().join("node_modules/pkg")).unwrap();
        let folder = repo.start(None, "a", "fix/linked-shut").unwrap().folder.path;
        git(&folder, &["commit", "--allow-empty", "-qm", "the fix"]);
        let head = git(&folder, &["rev-parse", "HEAD"]);
        // Removing anything in a read-only folder fails, so the link stays.
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        let closed = merged(&repo, "a", &head, None);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Closed::Kept { why, .. } = closed else { panic!("removed the folder around a link it couldn't remove") };
        assert!(why.starts_with("Deck couldn't unlink node_modules: "), "{why}");
        assert!(repo.root().join("node_modules/pkg").is_dir(), "the linked folder is untouched");
    }

    #[test]
    fn a_folder_of_checkouts_names_them_and_refuses_to_guess() {
        let several = Several::new(&["api", "web"]);
        assert!(repos_in(several.data.path(), several.parent()).len() == 2, "it is not itself a checkout");
        let refused = several.start(None, "a", "fix/paste-images").unwrap_err();
        assert!(refused.starts_with("This thread's folder holds 2 Git checkouts (api, web), so Deck can't tell which one to branch."), "{refused}");
        assert!(refused.contains("task start fix/paste-images --repo api"), "{refused}");
        assert_eq!(several.store.get("t", "a").unwrap(), None, "nothing was started");
        for name in ["nope", "test/nope", "ap"] {
            let why = several.start(Some(name), "a", "fix/paste-images").unwrap_err();
            assert!(why.starts_with(&format!("No Git repository named {name} in ")), "{why}");
            assert!(why.ends_with(" Name one of: api, web."), "{why}");
        }
        assert_eq!(several.store.get("t", "a").unwrap(), None);
    }

    #[test]
    fn a_named_repository_gets_the_task_folder_branch_and_record() {
        let several = Several::new(&["api", "web"]);
        // By folder name, then by GitHub slug, case-insensitively.
        for (agent, name, branch) in [("a", "api", "fix/in-api"), ("b", "TEST/WEB", "feat/in-web"), ("c", "web/", "docs/in-web")] {
            let started = several.start(Some(name), agent, branch).unwrap();
            let folder = &started.folder;
            assert_eq!(folder.root, several.root(if name.to_ascii_lowercase().contains("api") { "api" } else { "web" }), "{name}");
            assert_eq!(folder.path, several.worktrees(if name.to_ascii_lowercase().contains("api") { "api" } else { "web" }).join(branch.replace('/', "-")));
            assert_eq!(folder.repo, if name.to_ascii_lowercase().contains("api") { "test/api" } else { "test/web" }, "{name}");
            assert_eq!(git(&folder.path, &["symbolic-ref", "--short", "HEAD"]), branch);
            // The worktree is registered in the checkout it was made from, not its sibling.
            let registered = git(&folder.root, &["worktree", "list", "--porcelain"]);
            // Git prints C:/ paths on Windows, so match the branch and folder name, not the path text.
            let leaf = format!("/{}", folder.path.file_name().unwrap().to_str().unwrap());
            assert!(
                registered.lines().any(|line| line.starts_with("worktree ") && line.ends_with(&leaf))
                    && registered.contains(&format!("branch refs/heads/{branch}")),
                "{registered}"
            );
            assert_eq!(several.store.get("t", agent).unwrap(), Some(folder.clone()));
        }
        // The other checkout never saw a branch of the first one's.
        assert!(git(&several.root("api"), &["branch", "--list"]).contains("fix/in-api"));
        assert!(!git(&several.root("api"), &["branch", "--list"]).contains("in-web"));
        assert!(git(&several.root("web"), &["branch", "--list"]).contains("in-web"));
    }

    #[test]
    fn one_checkout_inside_a_folder_needs_no_name() {
        let several = Several::new(&["only"]);
        let started = several.start(None, "a", "fix/only").unwrap();
        assert_eq!(started.folder.root, several.root("only"));
        assert_eq!(started.folder.repo, "test/only");
    }

    #[test]
    fn a_subfolder_of_a_checkout_branches_the_checkout_itself() {
        let repo = Repo::new();
        let sub = repo.root().join("sub");
        let found = repos_in(repo.data.path(), &sub);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].dir, std::fs::canonicalize(repo.root()).unwrap(), "worktrees are made at the top");
        assert_eq!(found[0].slug.as_deref(), Some("test/repo"));
    }
}
