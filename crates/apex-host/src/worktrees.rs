#[path = "managed_worktrees.rs"]
pub mod managed;

use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub changes: Option<u32>,
    pub task: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<CopyInfo>,
}
#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CopyInfo {
    pub bot: String,
    pub thread: String,
    pub thread_title: String,
    pub state: String,
    pub reason: Option<String>,
}
#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeList {
    pub root: String,
    pub items: Vec<Worktree>,
    #[serde(default)]
    pub check_command: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRequest {
    pub branch: String,
    pub new_branch: bool,
    pub base: Option<String>,
    pub folder: Option<String>,
}

fn git(project_data: &Path, project: &Path, args: &[String]) -> Result<String, String> {
    git_writing(project_data, project, None, args)
}
/// Git that may also write `target`, a worktree folder beside the project: the
/// Linux jail shows a command only the folders it is handed.
fn git_writing(project_data: &Path, project: &Path, target: Option<&Path>, args: &[String]) -> Result<String, String> {
    let mut command = crate::project_process::git_command(project_data, project)?;
    if let Some(target) = target { command.writable(target); }
    let output = command
        .arg("-C")
        .arg(crate::assistant_git::external_path(project).as_os_str())
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not run Git: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}
fn arg(s: impl AsRef<std::ffi::OsStr>) -> String {
    crate::assistant_git::external_path(Path::new(s.as_ref())).to_string_lossy().into_owned()
}
pub(crate) fn parse_list(raw: &str, task_dir: &Path) -> Vec<Worktree> {
    let mut records: Vec<Vec<&str>> = Vec::new();
    let mut current = Vec::new();
    for field in raw.split('\0').filter(|field| !field.is_empty()) {
        if field.starts_with("worktree ") && !current.is_empty() {
            records.push(std::mem::take(&mut current));
        }
        current.push(field);
    }
    if !current.is_empty() {
        records.push(current);
    }
    records
        .into_iter()
        .enumerate()
        .filter_map(|(index, fields)| {
            let mut path = None;
            let mut head = None;
            let mut branch = None;
            let mut locked = false;
            let mut prunable = false;
            for field in fields {
                if let Some(v) = field.strip_prefix("worktree ") {
                    path = Some(v.to_string());
                } else if let Some(v) = field.strip_prefix("HEAD ") {
                    head = Some(v.to_string());
                } else if let Some(v) = field.strip_prefix("branch refs/heads/") {
                    branch = Some(v.to_string());
                } else if field == "locked" || field.starts_with("locked ") {
                    locked = true;
                } else if field == "prunable" || field.starts_with("prunable ") {
                    prunable = true;
                }
            }
            let path = path?;
            // Git in the Linux jail sees no worktree but its own, so whether one
            // is missing is the host's call there.
            if cfg!(target_os = "linux") && index != 0 {
                prunable = std::fs::symlink_metadata(Path::new(&path).join(".git")).is_err();
            }
            let resolved = fs_canonical(Path::new(&path)).unwrap_or_else(|| PathBuf::from(&path));
            let task = crate::assistant_git::external_path(&resolved)
                .starts_with(crate::assistant_git::external_path(task_dir).as_ref());
            Some(Worktree {
                path,
                head,
                branch,
                main: index == 0,
                locked,
                prunable,
                changes: None,
                task,
                copy: None,
            })
        })
        .collect()
}
/// A repository the tab manages: the folder to run Git in, and its worktrees, main first.
struct Repo {
    dir: PathBuf,
    items: Vec<Worktree>,
}
/// The repository holding `project`. A project folder that isn't in one, such as a
/// folder of checkouts, gets every repository checked out directly inside it; the one
/// with the most checkouts there comes first and takes new worktrees.
fn repos(project_data: &Path, project: &Path, task_dir: &Path, skip_status: impl Fn(&Path) -> bool) -> Result<(String, Vec<Repo>), String> {
    let task_root = fs_canonical(task_dir).unwrap_or_else(|| task_dir.to_path_buf());
    let worktrees = |dir: &Path| {
        git(project_data,
            dir,
            &[
                "worktree".into(),
                "list".into(),
                "--porcelain".into(),
                "-z".into(),
            ],
        )
        .map(|raw| parse_list(&raw, &task_root))
    };
    let (root, mut repos) = match git(project_data, project, &["rev-parse".into(), "--show-toplevel".into()]) {
        Ok(root) => {
            let root = root.trim().to_string();
            let items = worktrees(Path::new(&root))?;
            (root, vec![Repo { dir: project.to_path_buf(), items }])
        }
        Err(_) => {
            let repos: Vec<Repo> = child_repos(project_data, project)
                .into_iter()
                .filter_map(|checkout| {
                    let items = worktrees(&checkout).ok()?;
                    // Git runs in the main checkout, so a new branch starts from its HEAD.
                    let dir = items
                        .first()
                        .map(|main| PathBuf::from(&main.path))
                        .filter(|main| main.is_dir())
                        .unwrap_or(checkout);
                    Some(Repo { dir, items })
                })
                .collect();
            let root = repos
                .first()
                .ok_or("This folder isn't a Git repository.")?
                .dir
                .to_string_lossy()
                .into_owned();
            (root, repos)
        }
    };
    for item in repos
        .iter_mut()
        .flat_map(|repo| repo.items.iter_mut())
        .filter(|w| !w.prunable && !skip_status(Path::new(&w.path)))
        .take(50)
    {
        item.changes = git(project_data, Path::new(&item.path), &["status".into(), "--porcelain".into()])
            .ok()
            .map(|s| s.lines().count().min(u32::MAX as usize) as u32);
    }
    Ok((root, repos))
}
/// One checkout per repository checked out directly inside `folder`, the repository
/// with the most checkouts there first. Hidden folders and symlinks are skipped, so
/// nothing outside `folder` is reached.
fn child_repos(project_data: &Path, folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    let children = entries
        .flatten()
        .filter(|entry| {
            !entry.file_name().to_string_lossy().starts_with('.')
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .take(256);
    for entry in children {
        let path = entry.path();
        let Ok(out) = git(project_data,
            &path,
            &[
                "rev-parse".into(),
                "--path-format=absolute".into(),
                "--show-toplevel".into(),
                "--git-common-dir".into(),
            ],
        ) else {
            continue;
        };
        let mut lines = out.lines();
        let (Some(top), Some(common)) = (lines.next(), lines.next()) else {
            continue;
        };
        match (fs_canonical(Path::new(top)), fs_canonical(&path)) {
            (Some(top), Some(path)) if top == path => {}
            _ => continue,
        }
        let common = fs_canonical(Path::new(common)).unwrap_or_else(|| PathBuf::from(common));
        match found.iter_mut().find(|(known, _)| *known == common) {
            Some((_, checkouts)) => checkouts.push(path),
            None => found.push((common, vec![path])),
        }
    }
    found.iter_mut().for_each(|(_, checkouts)| checkouts.sort());
    found.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.1[0].cmp(&b.1[0])));
    found
        .into_iter()
        .map(|(_, mut checkouts)| checkouts.swap_remove(0))
        .collect()
}
pub fn list(project_data: &Path, project: &Path, task_dir: &Path) -> Result<WorktreeList, String> {
    list_except(project_data, project, task_dir, |_| false)
}

pub(crate) fn list_except(project_data: &Path, project: &Path, task_dir: &Path, skip_status: impl Fn(&Path) -> bool) -> Result<WorktreeList, String> {
    let (root, repos) = repos(project_data, project, task_dir, skip_status)?;
    let items = repos.into_iter().flat_map(|repo| repo.items).collect();
    Ok(WorktreeList { root, items, check_command: None })
}
/// Only the creator of the final directory may run rollback on it. Different
/// repositories can have the same basename under a shared worktree root.
pub(crate) fn reserve_folder(path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or("Worktree folder has no parent.")?;
    std::fs::create_dir_all(parent)
        .and_then(|_| std::fs::create_dir(path))
        .map_err(|e| format!("Cannot create {}: {e}", path.display()))
}

/// The repository root is resolved on the machine that owns the checkout.
pub(crate) fn repository_folder(data: &Path, main: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let settings = crate::storage::Store::new(data.join("saved-chats-v1")).settings()?.unwrap_or_default();
    let prefs = &settings["worktrees"];
    let custom = prefs["environments"].as_array().into_iter().flatten()
        .filter(|env| env["project"].as_str().is_some_and(|s| !s.trim().is_empty() && same_path(Path::new(s.trim()), main)))
        .filter_map(|env| env["root"].as_str()).map(str::trim).find(|s| !s.is_empty())
        .or_else(|| prefs["root"].as_str().map(str::trim).filter(|s| !s.is_empty()));
    let root = Path::new(custom.unwrap_or("~/.deck/worktrees"));
    let base = expand_home(home, root)?;
    if !base.is_absolute() { return Err("Worktree root must be an absolute path or start with ~/.".into()); }
    Ok(base.join(main.file_name().ok_or("Missing repository name")?))
}

fn expand_home(home: Option<&Path>, path: &Path) -> Result<PathBuf, String> {
    if let Ok(relative) = path.strip_prefix("~") {
        let mut base = home.ok_or("Cannot locate the project host's home folder.")?.to_path_buf();
        base.extend(relative.components());
        return Ok(base);
    }
    Ok(path.to_owned())
}

fn checkout_folder(data: &Path, home: Option<&Path>, main: &Path, branch: &str, folder: Option<&str>) -> Result<PathBuf, String> {
    match folder.filter(|s| !s.trim().is_empty()) {
        Some(path) => {
            let path = expand_home(home, Path::new(path))?;
            if !path.is_absolute() {
                return Err("Worktree folder must be an absolute path or start with ~/.".into());
            }
            Ok(path)
        }
        None => Ok(repository_folder(data, main, home)?.join(branch.replace('/', "-"))),
    }
}

pub fn add(project_data: &Path, project: &Path, req: AddRequest) -> Result<Worktree, String> {
    add_configured(project_data, project, req, false)
}

pub fn add_configured(project_data: &Path, project: &Path, req: AddRequest, fetch: bool) -> Result<Worktree, String> {
    add_in_home(project_data, project, req, fetch, std::env::home_dir().as_deref())
}

fn add_in_home(project_data: &Path, project: &Path, req: AddRequest, fetch: bool, home: Option<&Path>) -> Result<Worktree, String> {
    let branch = req.branch.trim();
    if branch.is_empty()
        || !git(project_data,
            project,
            &["check-ref-format".into(), "--branch".into(), branch.into()],
        )
        .is_ok()
    {
        return Err("Enter a valid branch name.".into());
    }
    let (_, repos) = repos(project_data, project, Path::new("/__apexagent_task_dir_unavailable__"), |_| true)?;
    let repo = repos.first().ok_or("Git did not report a main worktree.")?;
    let project = repo.dir.as_path();
    let main = repo
        .items
        .first()
        .ok_or("Git did not report a main worktree.")?;
    let main_path = Path::new(&main.path);
    // Resolve ~ on the project host, which can differ from the phone or desktop.
    let folder = checkout_folder(project_data, home, main_path, branch, req.folder.as_deref())?;
    if std::fs::symlink_metadata(&folder).is_ok() {
        return Err("That folder already exists.".into());
    }
    if fetch && !git(project_data, project, &["remote".into()])?.trim().is_empty() {
        git(project_data, project, &["fetch".into()]).map_err(|_| "Could not fetch before creating the worktree.".to_string())?;
    }
    // Made empty first, so the jail can be handed it; Git fills an empty folder.
    reserve_folder(&folder)?;
    let made = folder.clone();
    let undo = |error: String| { let _ = std::fs::remove_dir(&made); error };
    let folder_arg = arg(&folder);
    if req.new_branch {
        let mut args = vec![
            "worktree".into(),
            "add".into(),
            "-b".into(),
            branch.into(),
            "--".into(),
            folder_arg,
        ];
        if let Some(base) = req.base.filter(|s| !s.trim().is_empty()) {
            let verified = git(project_data,
                project,
                &[
                    "rev-parse".into(),
                    "--verify".into(),
                    "--end-of-options".into(),
                    format!("{}^{{commit}}", base),
                ],
            ).map_err(undo)?;
            args.push(verified.trim().to_string());
        }
        git_writing(project_data, project, Some(&folder), &args).map_err(undo)?;
    } else {
        git(project_data,
            project,
            &[
                "rev-parse".into(),
                "--verify".into(),
                "--end-of-options".into(),
                format!("refs/heads/{branch}^{{commit}}"),
            ],
        ).map_err(undo)?;
        git_writing(project_data,
            project,
            Some(&folder),
            &[
                "worktree".into(),
                "add".into(),
                "--".into(),
                folder_arg,
                branch.into(),
            ],
        ).map_err(undo)?;
    }
    let raw = git(project_data,
        project,
        &[
            "worktree".into(),
            "list".into(),
            "--porcelain".into(),
            "-z".into(),
        ],
    )?;
    let mut row = parse_list(&raw, Path::new("/__apexagent_task_dir_unavailable__"))
        .into_iter()
        .find(|w| fs_canonical(Path::new(&w.path)) == fs_canonical(&folder))
        .ok_or("Git added the worktree but did not report it.")?;
    // Registration failure must never turn a successful checkout into a retry.
    if managed::register(project_data, main_path, &row).is_err() {
        eprintln!("Worktree created but unavailable for automatic cleanup");
    }
    row.changes = Some(0);
    Ok(row)
}
fn protect_copy(project_data: &Path, target: &Path) -> Result<(), String> {
    if crate::bot_copies::load_copies(project_data).iter().any(|copy| same_path(&copy.work, target)) {
        return Err("Deck manages this agent copy. Use Discard copy when it needs you.".into());
    }
    Ok(())
}
pub fn remove(project_data: &Path, project: &Path, target: &Path, force: bool, task_dir: &Path) -> Result<(), String> {
    protect_copy(project_data, target)?;
    let (_, repos) = repos(project_data, project, task_dir, |_| false)?;
    if std::fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("The worktree folder was replaced.".into());
    }
    let target = fs_canonical(target).unwrap_or_else(|| target.to_path_buf());
    let (project, row) = repos
        .iter()
        .find_map(|repo| {
            repo.items
                .iter()
                .find(|w| {
                    fs_canonical(Path::new(&w.path)).unwrap_or_else(|| PathBuf::from(&w.path))
                        == target
                })
                .map(|row| (repo.dir.as_path(), row))
        })
        .ok_or("That folder is not a worktree for this project.")?;
    if row.main {
        return Err("The main checkout can't be removed here.".into());
    }
    if row.task {
        return Err("ApexAgent manages this worktree.".into());
    }
    let mut args = vec!["worktree".into(), "remove".into()];
    if force {
        args.push("--force".into());
    }
    args.push("--".into());
    args.push(arg(&target));
    let removed = git_writing(project_data, project, Some(&target), &args);
    // In the Linux jail the folder is a mount Git can empty but not delete, so
    // Git reports the last step failed; an emptied folder is finished here.
    let emptied = || std::fs::read_dir(&target).is_ok_and(|mut entries| entries.next().is_none());
    if removed.is_err() && cfg!(target_os = "linux") && emptied() {
        return std::fs::remove_dir(&target).map_err(|e| e.to_string());
    }
    removed.map(|_| ()).map_err(|error| {
        if !force && (error.contains("modified or untracked") || error.contains("local changes")) {
            format!("has-changes:{error}")
        } else {
            error
        }
    })
}

/// Unregister only the selected worktree, retaining its working files.
/// A separate command prevents older hosts from interpreting Prune as deletion.
pub fn forget(project_data: &Path, project: &Path, target: &Path, force: bool, task_dir: &Path) -> Result<(), String> {
    protect_copy(project_data, target)?;
    let (_, repos) = repos(project_data, project, task_dir, |_| false)?;
    let (project, row) = repos.iter()
        .find_map(|repo| repo.items.iter().find(|w| same_path(Path::new(&w.path), target)).map(|row| (repo.dir.as_path(), row)))
        .ok_or("That folder is not a worktree for this project.")?;
    if row.main { return Err("The main checkout can't be removed here.".into()); }
    if row.task { return Err("ApexAgent manages this worktree.".into()); }
    if row.locked { return Err("Unlock this worktree before pruning it.".into()); }
    if !force && row.changes.unwrap_or(0) > 0 {
        return Err("has-changes:Unregister this worktree and keep its files?".into());
    }
    if let Ok(meta) = std::fs::symlink_metadata(target) {
        if !meta.is_dir() || meta.file_type().is_symlink() { return Err("The worktree folder was replaced.".into()); }
    }
    let common = git(project_data, project, &["rev-parse".into(), "--path-format=absolute".into(), "--git-common-dir".into()])?;
    let registry = Path::new(common.trim()).join("worktrees");
    let entries = std::fs::read_dir(&registry).map_err(|e| e.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_dir() { continue; }
        let admin = entry.path();
        let gitdir = std::fs::read_to_string(admin.join("gitdir")).map_err(|e| e.to_string())?;
        if !same_path(Path::new(gitdir.trim()), &target.join(".git")) { continue; }
        if admin.join("locked").exists() { return Err("Unlock this worktree before pruning it.".into()); }
        let pointer = target.join(".git");
        if let Ok(meta) = std::fs::symlink_metadata(&pointer) {
            if !meta.is_file() || meta.file_type().is_symlink() { return Err("The worktree Git pointer was replaced.".into()); }
            let contents = std::fs::read_to_string(&pointer).map_err(|e| e.to_string())?;
            if !contents.trim().strip_prefix("gitdir: ").is_some_and(|path| same_path(Path::new(path), &admin)) {
                return Err("The worktree Git pointer was replaced.".into());
            }
            std::fs::remove_file(pointer).map_err(|e| e.to_string())?;
        }
        std::fs::remove_dir_all(admin).map_err(|e| e.to_string())?;
        return Ok(());
    }
    Err("Could not find the selected worktree registration.".into())
}
pub fn prune(project_data: &Path, project: &Path) -> Result<(), String> {
    if git(project_data, project, &["rev-parse".into(), "--show-toplevel".into()]).is_ok() {
        return crate::project_process::prune_worktrees(project_data, project);
    }
    let checkouts = child_repos(project_data, project);
    if checkouts.is_empty() {
        return Err("This folder isn't a Git repository.".into());
    }
    for checkout in checkouts {
        crate::project_process::prune_worktrees(project_data, &checkout)?;
    }
    Ok(())
}
fn fs_canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    let a = fs_canonical(a).unwrap_or_else(|| a.to_path_buf());
    let b = fs_canonical(b).unwrap_or_else(|| b.to_path_buf());
    crate::assistant_git::external_path(&a) == crate::assistant_git::external_path(&b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(windows)]
    #[test]
    fn task_protection_matches_git_paths_against_verbatim_task_roots() {
        let rows = parse_list("worktree C:/apex/data/tasks/job/worktree\0HEAD abc\0", Path::new(r"\\?\C:\apex\data\tasks"));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].task, "native canonical and Git paths must identify the same task subtree");
    }
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "apex-worktrees-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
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
    // Keep default-folder tests inside the temporary repository fixture.
    fn add(data: &Path, project: &Path, request: AddRequest) -> Result<Worktree, String> {
        add_in_home(data, project, request, false, project.parent())
    }

    #[test]
    fn discovery_is_read_only_and_deduplicates_local_projects() {
        use serde_json::json;
        let data = crate::project_process::TestDataDir::new();
        let data = data.path();
        let (temp, root, _) = repo();
        let old = temp.path().join("repo-worktrees").join("old");
        let other = temp.path().join("elsewhere");
        for (branch, path) in [("old", &old), ("other", &other)] {
            fs::create_dir_all(path).unwrap();
            git_writing(data, &root, Some(path), &["worktree".into(), "add".into(), "-b".into(), branch.into(), arg(path)]).unwrap();
        }
        fs::write(old.join("local"), "untouched").unwrap();
        let store = crate::storage::Store::new(data.join("saved-chats-v1"));
        store.save_session_snapshot(&json!({"workspaces":[{"path":root,"hostId":"remote"}]})).unwrap();
        assert!(managed::inventory(data, &store).unwrap().is_empty());
        store.change_project(arg(&root), Some("Repo".into()), "add").unwrap();
        assert_eq!(managed::inventory(data, &store).unwrap().len(), 2, "catalog project absent from layout");
        store.save_settings(&json!({"worktrees":{"environments":[{"project":other},{"project":temp.path().join("missing")}]}})).unwrap();
        let rows = managed::inventory(data, &store).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| !row.managed));
        assert!(managed::list(data).unwrap().is_empty());

        let new = add(data, &root, AddRequest { branch:"feat/new".into(), new_branch:true, base:None, folder:None }).unwrap();
        assert!(same_path(Path::new(&new.path), &temp.path().join(".deck/worktrees/repo/feat-new")));
        let rows = managed::inventory(data, &store).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows.iter().filter(|row| row.managed).count(), 1);
        managed::cleanup(data, 1, Path::new(&new.path), |_| false);
        assert_eq!(fs::read_to_string(old.join("local")).unwrap(), "untouched");
        assert!(other.join("seed").exists());
    }

    #[test]
    fn only_one_checkout_can_reserve_a_shared_destination() {
        let home = Temp::new();
        let dest = home.path().join("repo").join("topic");
        reserve_folder(&dest).unwrap();
        assert!(reserve_folder(&dest).is_err());
        assert!(dest.is_dir());
    }

    #[test]
    fn host_expands_tilde_and_preserves_explicit_paths() {
        let home = Temp::new();
        let root = home.path().join("repo");
        let folder = |value| checkout_folder(home.path(), Some(home.path()), &root, "feat/topic", value).unwrap();
        assert!(checkout_folder(home.path(), Some(home.path()), &root, "feature", Some("relative/path")).is_err());
        assert_eq!(folder(None), home.path().join(".deck/worktrees/repo/feat-topic"));
        assert_eq!(folder(Some("~/.deck/worktrees/repo/feat-topic")), folder(None));
        assert_eq!(folder(Some("~/custom/folder")), home.path().join("custom/folder"));
        assert_eq!(folder(root.to_str()), root);
        let store = crate::storage::Store::new(home.path().join("saved-chats-v1"));
        store.save_settings(&serde_json::json!({"worktrees":{"root":"~/custom"}})).unwrap();
        assert_eq!(folder(None), home.path().join("custom/repo/feat-topic"));
        assert_eq!(folder(root.to_str()), root);
    }

    fn repo() -> (Temp, PathBuf, PathBuf) {
        let temp = Temp::new();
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
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        fs::write(root.join("seed"), "seed").unwrap();
        run(&["add", "seed"]);
        run(&["commit", "-m", "seed"]);
        let tasks = temp.path().join("agent-data");
        (temp, root, tasks)
    }
    #[test]
    fn managed_cleanup_only_retires_idle_clean_owned_copies() {
        let data = crate::project_process::TestDataDir::new();
        let data = data.path();
        let (temp, root, _) = repo();
        let create = |name: &str| {
            let folder = temp.path().join(name);
            add(data, &root, branch_at(name, folder.clone())).unwrap();
            folder
        };
        let mounted = create("mounted");
        let dirty = create("dirty");
        fs::write(dirty.join("seed"), "changed").unwrap();
        let ignored = create("ignored");
        fs::write(root.join(".git/info/exclude"), "local.txt").unwrap();
        fs::write(ignored.join("local.txt"), "local").unwrap();
        let hidden = create("hidden");
        git(data, &hidden, &["update-index".into(), "--assume-unchanged".into(), "seed".into()]).unwrap();
        fs::write(hidden.join("seed"), "hidden edit").unwrap();
        let clean = create("clean");
        let latest = create("latest");
        assert_eq!(managed::list(data).unwrap().len(), 6);
        managed::cleanup(data, 1, &latest, |p| same_path(p, &mounted));
        assert!(!clean.exists());
        for path in [mounted, dirty, ignored, hidden, latest] { assert!(path.exists()); }
        let refs = git(data, &root, &["for-each-ref".into(), "refs/apex/recovery".into()]).unwrap();
        assert_eq!(refs.lines().count(), 1);
    }

    #[test]
    fn failed_fetch_stops_creation_unless_disabled() {
        let data = crate::project_process::TestDataDir::new();
        let data = data.path();
        let (temp, root, _) = repo();
        let folder = temp.path().join("topic");
        git(data, &root, &["remote".into(), "add".into(), "origin".into(), arg(temp.path().join("unavailable"))]).unwrap();
        let request = branch_at("topic", folder.clone());
        let error = add_configured(data, &root, request.clone(), true).unwrap_err();
        assert!(error.contains("Could not fetch"));
        assert!(!folder.exists());
        add_configured(data, &root, request, false).unwrap();
        assert!(folder.join("seed").exists());
    }

    #[test]
    fn failed_snapshot_preserves_checkout() {
        let data = crate::project_process::TestDataDir::new();
        let data = data.path();
        let (temp, root, _) = repo();
        let path = temp.path().join("preserve");
        add(data, &root, branch_at("preserve", path.clone())).unwrap();
        // A parent ref prevents creation of any recovery ref below it.
        git(data, &root, &["update-ref".into(), "refs/apex/recovery".into(), "HEAD".into()]).unwrap();
        let latest = temp.path().join("latest");
        add(data, &root, branch_at("latest", latest.clone())).unwrap();
        managed::cleanup(data, 1, &latest, |_| false);
        assert!(path.join("seed").exists());
    }

    #[test]
    fn reused_path_is_not_managed() {
        let data = crate::project_process::TestDataDir::new();
        let data = data.path();
        let (temp, root, tasks) = repo();
        let path = temp.path().join("reuse");
        add(data, &root, branch_at("reuse", path.clone())).unwrap();
        remove(data, &root, &path, false, &tasks).unwrap();
        git(data, &root, &["worktree".into(), "add".into(), arg(&path), "reuse".into()]).unwrap();
        assert!(managed::list(data).unwrap().is_empty());
    }

    #[test]
    fn list_and_add_new_and_existing_branch() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let first = add(project_data.path(),
            &root,
            AddRequest {
                branch: "feature/one".into(),
                new_branch: true,
                base: Some("HEAD".into()),
                folder: None,
            },
        )
        .unwrap();
        assert_eq!(first.branch.as_deref(), Some("feature/one"));
        let rows = list(project_data.path(), &root, &tasks).unwrap();
        assert_eq!(rows.items.len(), 2);
        assert!(rows.items[0].main);
        remove(project_data.path(), &root, Path::new(&first.path), false, &tasks).unwrap();
        git(project_data.path(), &root, &["branch".into(), "feature/two".into()]).unwrap();
        let second = add(project_data.path(),
            &root,
            AddRequest {
                branch: "feature/two".into(),
                new_branch: false,
                base: None,
                folder: Some(
                    root.parent()
                        .unwrap()
                        .join("existing")
                        .to_string_lossy()
                        .to_string(),
                ),
            },
        )
        .unwrap();
        assert_eq!(second.branch.as_deref(), Some("feature/two"));
    }
    #[test]
    fn validates_branch_and_folder() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, _) = repo();
        assert!(add(project_data.path(),
            &root,
            AddRequest {
                branch: "bad name".into(),
                new_branch: true,
                base: None,
                folder: None
            }
        )
        .is_err());
        fs::create_dir(root.parent().unwrap().join("taken")).unwrap();
        assert!(add(project_data.path(),
            &root,
            AddRequest {
                branch: "okay".into(),
                new_branch: true,
                base: None,
                folder: Some(
                    root.parent()
                        .unwrap()
                        .join("taken")
                        .to_string_lossy()
                        .to_string()
                )
            }
        )
        .unwrap_err()
        .contains("already exists"));
    }
    #[test]
    fn removes_clean_and_requires_force_for_dirty() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(),
            &root,
            AddRequest {
                branch: "dirty".into(),
                new_branch: true,
                base: None,
                folder: None,
            },
        )
        .unwrap();
        fs::write(Path::new(&wt.path).join("untracked"), "x").unwrap();
        assert!(remove(project_data.path(), &root, Path::new(&wt.path), false, &tasks)
            .unwrap_err()
            .starts_with("has-changes:"));
        remove(project_data.path(), &root, Path::new(&wt.path), true, &tasks).unwrap();
        assert!(remove(project_data.path(), &root, &root, false, &tasks)
            .unwrap_err()
            .contains("main checkout"));
    }
    #[test]
    fn prune_one_keeps_files_and_only_unregisters_selected() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(), &root, AddRequest { branch: "keep-files".into(), new_branch: true, base: None, folder: None }).unwrap();
        let other = add(project_data.path(), &root, AddRequest { branch: "keep-registration".into(), new_branch: true, base: None, folder: None }).unwrap();
        fs::write(Path::new(&wt.path).join("notes"), "unsaved work").unwrap();
        forget(project_data.path(), &root, Path::new(&wt.path), true, &tasks).unwrap();
        assert_eq!(fs::read_to_string(Path::new(&wt.path).join("notes")).unwrap(), "unsaved work");
        assert_eq!(fs::read_to_string(Path::new(&wt.path).join("seed")).unwrap(), "seed");
        let rows = list(project_data.path(), &root, &tasks).unwrap();
        assert!(!rows.items.iter().any(|r| r.path == wt.path));
        assert!(rows.items.iter().any(|r| r.path == other.path));
    }
    #[test]
    fn prune_one_protects_locked_main_and_task_worktrees() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(), &root, AddRequest { branch: "prune-locked".into(), new_branch: true, base: None, folder: None }).unwrap();
        git(project_data.path(), &root, &["worktree".into(), "lock".into(), wt.path.clone()]).unwrap();
        assert!(forget(project_data.path(), &root, Path::new(&wt.path), true, &tasks).is_err());
        assert!(forget(project_data.path(), &root, &root, true, &tasks).is_err());
        assert_eq!(fs::read_to_string(Path::new(&wt.path).join("seed")).unwrap(), "seed");
        let task = add(project_data.path(), &root, AddRequest { branch: "prune-task".into(), new_branch: true, base: None, folder: Some(tasks.join("job").to_string_lossy().into_owned()) }).unwrap();
        assert!(forget(project_data.path(), &root, Path::new(&task.path), true, &tasks).is_err());
        assert!(Path::new(&task.path).exists());
    }
    #[test]
    fn prune_one_missing_does_not_prune_other_missing_worktrees() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(), &root, AddRequest { branch: "missing-one".into(), new_branch: true, base: None, folder: None }).unwrap();
        let other = add(project_data.path(), &root, AddRequest { branch: "missing-two".into(), new_branch: true, base: None, folder: None }).unwrap();
        fs::remove_dir_all(&wt.path).unwrap();
        fs::remove_dir_all(&other.path).unwrap();
        forget(project_data.path(), &root, Path::new(&wt.path), false, &tasks).unwrap();
        let rows = list(project_data.path(), &root, &tasks).unwrap();
        assert!(!rows.items.iter().any(|r| r.path == wt.path));
        assert!(rows.items.iter().any(|r| r.path == other.path));
    }
    #[test]
    fn delete_removes_folder_and_unregisters() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(),
            &root,
            AddRequest {
                branch: "gone".into(),
                new_branch: true,
                base: None,
                folder: None,
            },
        )
        .unwrap();
        assert!(Path::new(&wt.path).exists());
        remove(project_data.path(), &root, Path::new(&wt.path), false, &tasks).unwrap();
        assert!(!Path::new(&wt.path).exists());
        assert!(!list(project_data.path(), &root, &tasks)
            .unwrap()
            .items
            .iter()
            .any(|w| w.path == wt.path));
    }
    #[test]
    fn delete_requires_force_for_dirty_and_protects_main_and_task() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(),
            &root,
            AddRequest {
                branch: "messy".into(),
                new_branch: true,
                base: None,
                folder: None,
            },
        )
        .unwrap();
        fs::write(Path::new(&wt.path).join("untracked"), "x").unwrap();
        assert!(remove(project_data.path(), &root, Path::new(&wt.path), false, &tasks)
            .unwrap_err()
            .starts_with("has-changes:"));
        assert!(Path::new(&wt.path).exists());
        remove(project_data.path(), &root, Path::new(&wt.path), true, &tasks).unwrap();
        assert!(!Path::new(&wt.path).exists());
        assert!(remove(project_data.path(), &root, &root, true, &tasks)
            .unwrap_err()
            .contains("main checkout"));
    }
    #[test]
    fn delete_respects_locked_worktrees_even_with_force() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        let wt = add(project_data.path(), &root, AddRequest {
            branch: "locked".into(), new_branch: true, base: None, folder: None,
        }).unwrap();
        git(project_data.path(), &root, &["worktree".into(), "lock".into(), wt.path.clone()]).unwrap();
        assert!(remove(project_data.path(), &root, Path::new(&wt.path), true, &tasks).is_err());
        assert_eq!(fs::read_to_string(Path::new(&wt.path).join("seed")).unwrap(), "seed");
        assert!(list(project_data.path(), &root, &tasks).unwrap().items.iter().any(|w| w.path == wt.path && w.locked));
    }
    #[cfg(unix)]
    #[test]
    fn delete_does_not_follow_a_replaced_worktree_symlink() {
        let project_data = crate::project_process::TestDataDir::new();
        let (tmp, root, tasks) = repo();
        let wt = add(project_data.path(), &root, AddRequest {
            branch: "replaced".into(), new_branch: true, base: None, folder: None,
        }).unwrap();
        let elsewhere = tmp.path().join("unrelated");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("keep"), "unrelated work").unwrap();
        fs::remove_dir_all(&wt.path).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &wt.path).unwrap();
        assert!(remove(project_data.path(), &root, Path::new(&wt.path), false, &tasks).is_err());
        assert_eq!(fs::read_to_string(elsewhere.join("keep")).unwrap(), "unrelated work");
    }
    #[test]
    fn protects_task_and_prunes_missing() {
        let project_data = crate::project_process::TestDataDir::new();
        let (_tmp, root, tasks) = repo();
        fs::create_dir_all(&tasks).unwrap();
        let wt = add(project_data.path(),
            &root,
            AddRequest {
                branch: "task".into(),
                new_branch: true,
                base: None,
                folder: Some(tasks.join("task-1").to_string_lossy().to_string()),
            },
        )
        .unwrap();
        assert!(remove(project_data.path(), &root, Path::new(&wt.path), true, &tasks)
            .unwrap_err()
            .contains("ApexAgent"));
        let outside = add(project_data.path(),
            &root,
            AddRequest {
                branch: "missing".into(),
                new_branch: true,
                base: None,
                folder: None,
            },
        )
        .unwrap();
        fs::remove_dir_all(&outside.path).unwrap();
        prune(project_data.path(), &root).unwrap();
        assert!(!list(project_data.path(), &root, &tasks)
            .unwrap()
            .items
            .iter()
            .any(|w| w.prunable));
    }
    fn init(project_data: &Path, root: &Path) {
        fs::create_dir_all(root).unwrap();
        let run = |args: &[&str]| {
            git(project_data, root, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).unwrap();
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        fs::write(root.join("seed"), "seed").unwrap();
        run(&["add", "seed"]);
        run(&["commit", "-m", "seed"]);
    }
    fn branch_at(branch: &str, folder: PathBuf) -> AddRequest {
        AddRequest {
            branch: branch.into(),
            new_branch: true,
            base: None,
            folder: Some(folder.to_string_lossy().into_owned()),
        }
    }
    fn real(path: PathBuf) -> String {
        fs_canonical(&path).unwrap().to_string_lossy().into_owned()
    }
    #[test]
    fn folder_of_checkouts_lists_each_repository_once() {
        let project_data = crate::project_process::TestDataDir::new();
        let temp = Temp::new();
        let parent = temp.path().join("projects");
        let tasks = temp.path().join("agent-data");
        init(project_data.path(), &parent.join("app"));
        init(project_data.path(), &parent.join("tool"));
        init(project_data.path(), &parent.join(".hidden"));
        fs::create_dir_all(parent.join("notes")).unwrap();
        add(project_data.path(), &parent.join("app"), branch_at("feature", parent.join("app-feature"))).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(parent.join("tool"), parent.join("tool-link")).unwrap();
        let rows = list(project_data.path(), &parent, &tasks).unwrap();
        let shown: Vec<(String, bool)> = rows.items.iter().map(|w| (real(PathBuf::from(&w.path)), w.main)).collect();
        let (app, feature, tool) = (real(parent.join("app")), real(parent.join("app-feature")), real(parent.join("tool")));
        assert_eq!(shown, vec![(app.clone(), true), (feature, false), (tool, true)]);
        assert_eq!(real(PathBuf::from(&rows.root)), app);
        assert!(rows.items.iter().all(|w| w.changes == Some(0)));
    }
    #[test]
    fn folder_of_checkouts_routes_changes_to_the_owning_repository() {
        let project_data = crate::project_process::TestDataDir::new();
        let temp = Temp::new();
        let parent = temp.path().join("projects");
        let tasks = temp.path().join("agent-data");
        let (app, tool) = (parent.join("app"), parent.join("tool"));
        init(project_data.path(), &app);
        init(project_data.path(), &tool);
        // Two of app's checkouts are in the folder, so new worktrees go to app.
        add(project_data.path(), &app, branch_at("second", parent.join("app-second"))).unwrap();
        let added = add(project_data.path(), &parent, branch_at("from-folder", temp.path().join("app-new"))).unwrap();
        assert!(list(project_data.path(), &app, &tasks).unwrap().items.iter().any(|w| w.path == added.path));
        assert!(git(project_data.path(), &tool, &["rev-parse".into(), "--verify".into(), "refs/heads/from-folder".into()]).is_err());

        let outside = add(project_data.path(), &tool, branch_at("outside", temp.path().join("tool-outside"))).unwrap();
        assert!(list(project_data.path(), &parent, &tasks).unwrap().items.iter().any(|w| w.path == outside.path));
        remove(project_data.path(), &parent, Path::new(&outside.path), false, &tasks).unwrap();
        assert!(!Path::new(&outside.path).exists());
        assert!(remove(project_data.path(), &parent, &tool, false, &tasks).unwrap_err().contains("main checkout"));

        let gone = add(project_data.path(), &tool, branch_at("gone", temp.path().join("tool-gone"))).unwrap();
        let missing = add(project_data.path(), &app, branch_at("missing", temp.path().join("app-missing"))).unwrap();
        fs::remove_dir_all(&gone.path).unwrap();
        fs::remove_dir_all(&missing.path).unwrap();
        forget(project_data.path(), &parent, Path::new(&gone.path), false, &tasks).unwrap();
        let rows = list(project_data.path(), &parent, &tasks).unwrap();
        assert!(!rows.items.iter().any(|w| w.path == gone.path));
        assert!(rows.items.iter().any(|w| w.path == missing.path && w.prunable));
        prune(project_data.path(), &parent).unwrap();
        assert!(!list(project_data.path(), &parent, &tasks).unwrap().items.iter().any(|w| w.prunable));
    }
    #[test]
    fn folder_without_checkouts_is_not_a_repository() {
        let project_data = crate::project_process::TestDataDir::new();
        let temp = Temp::new();
        let folder = temp.path().join("empty");
        fs::create_dir_all(folder.join("notes")).unwrap();
        assert_eq!(list(project_data.path(), &folder, &temp.path().join("agent-data")).unwrap_err(), "This folder isn't a Git repository.");
        assert!(prune(project_data.path(), &folder).is_err());
    }
}
