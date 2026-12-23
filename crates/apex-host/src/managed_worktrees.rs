//! Require both a host record and a matching private Git directory marker.
use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
pub struct Managed {
    pub project: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    id: String,
    created: u128,
    admin: PathBuf,
}

impl Managed {
    fn record(&self, data: &Path) -> PathBuf {
        data.join("managed-worktrees")
            .join(format!("{}.json", self.id))
    }
    fn matches(&self) -> bool {
        if !fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_dir()) {
            return false;
        }
        let Ok(link) = fs::read_to_string(self.path.join(".git")) else {
            return false;
        };
        let Some(dir) = link.trim_end().strip_prefix("gitdir: ") else {
            return false;
        };
        self.admin.is_dir()
            && same_path(Path::new(dir), &self.admin)
            && fs::read_to_string(self.admin.join("apex-owner")).is_ok_and(|s| s == self.id)
            && fs::read_to_string(self.admin.join("gitdir"))
                .is_ok_and(|s| same_path(Path::new(s.trim_end()), &self.path.join(".git")))
    }
}

pub fn list(data: &Path) -> Result<Vec<Managed>, String> {
    let mut rows = Vec::new();
    let entries = match fs::read_dir(data.join("managed-worktrees")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(rows),
        Err(e) => return Err(e.to_string()),
    };
    for entry in entries.flatten() {
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        let Ok(row) = serde_json::from_slice::<Managed>(&bytes) else {
            continue;
        };
        if row.id.len() == 32
            && row.id.bytes().all(|b| b.is_ascii_hexdigit())
            && entry.path() == row.record(data)
            && row.matches()
        {
            rows.push(row);
        }
    }
    rows.sort_by_key(|r| r.created);
    Ok(rows)
}

/// Discovery is read-only. Only the private registry above feeds cleanup.
#[derive(Serialize)]
pub struct Summary {
    pub project: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    pub managed: bool,
}

pub fn inventory(data: &Path, store: &crate::storage::Store) -> Result<Vec<Summary>, String> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut projects: BTreeSet<_> = store.worktree_projects()?.into_iter().collect();
    let mut rows = BTreeMap::new();
    for item in list(data)? {
        projects.insert(item.project.clone());
        rows.insert(
            fs_canonical(&item.path).unwrap_or_else(|| item.path.clone()),
            Summary {
                project: item.project,
                path: item.path,
                branch: item.branch,
                managed: true,
            },
        );
    }
    let settings = store.settings()?.unwrap_or_default();
    for env in settings["worktrees"]["environments"].as_array().into_iter().flatten() {
        if let Some(path) = env["project"].as_str().map(str::trim).filter(|s| Path::new(s).is_absolute()) {
            projects.insert(PathBuf::from(path));
        }
    }

    let tasks = data.join("apex-agent/tasks");
    let mut seen = BTreeSet::new();
    for project in projects {
        let Some(key) = fs_canonical(&project) else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        // Skip status: this view needs only Git's registry, even for large repos.
        let Ok((_, repos)) = repos(data, &project, &tasks, |_| true) else {
            continue;
        };
        for repo in repos {
            let Some(main) = repo.items.first().map(|item| PathBuf::from(&item.path)) else {
                continue;
            };
            for item in repo.items {
                let path = PathBuf::from(item.path);
                let Some(key) = fs_canonical(&path) else {
                    continue;
                };
                seen.insert(key.clone());
                if item.main || item.prunable || !path.is_dir() {
                    continue;
                }
                let branch = item.branch.unwrap_or_else(|| "Detached HEAD".into());
                // A managed checkout may have switched branches since creation.
                rows.entry(key)
                    .and_modify(|row| row.branch = branch.clone())
                    .or_insert_with(|| Summary {
                        project: main.clone(),
                        path,
                        branch,
                        managed: false,
                    });
            }
        }
    }
    Ok(rows.into_values().collect())
}

pub fn register(data: &Path, main: &Path, row: &Worktree) -> Result<(), String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|e| e.to_string())?;
    let id = format!("{:032x}", u128::from_be_bytes(bytes));
    let path = PathBuf::from(&row.path);
    let admin = PathBuf::from(
        git(
            data,
            &path,
            &["rev-parse".into(), "--absolute-git-dir".into()],
        )?
        .trim_end(),
    );
    let common = git(
        data,
        main,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    )?;
    if !admin
        .parent()
        .is_some_and(|p| same_path(p, &Path::new(common.trim_end()).join("worktrees")))
    {
        return Err("Unexpected worktree metadata directory".into());
    }
    let item = Managed {
        project: main.to_owned(),
        path,
        admin,
        id,
        branch: row.branch.clone().unwrap_or_default(),
        created: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    };
    let file = item.record(data);
    fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::write(item.admin.join("apex-owner"), &item.id).map_err(|e| e.to_string())?;
    fs::write(file, serde_json::to_vec(&item).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub fn cleanup(data: &Path, keep: usize, newest: &Path, in_use: impl Fn(&Path) -> bool) {
    let Ok(rows) = list(data) else {
        return;
    };
    let mut excess = rows.len().saturating_sub(keep.max(1));
    for row in rows {
        if excess == 0 {
            break;
        }
        if same_path(&row.path, newest) || in_use(&row.path) {
            continue;
        }
        if retire(data, &row).is_ok() {
            let _ = fs::remove_file(row.record(data));
            excess -= 1;
        }
    }
}

fn retire(data: &Path, row: &Managed) -> Result<(), String> {
    let tasks = data.join("apex-agent").join("tasks");
    let raw = git(
        data,
        &row.project,
        &[
            "worktree".into(),
            "list".into(),
            "--porcelain".into(),
            "-z".into(),
        ],
    )?;
    let item = parse_list(&raw, &tasks)
        .into_iter()
        .find(|w| same_path(Path::new(&w.path), &row.path))
        .ok_or("Missing checkout")?;
    if item.main
        || item.task
        || item.locked
        || item.prunable
        || item.branch.as_deref() != Some(&row.branch)
        || !row.matches()
    {
        return Err("Protected checkout".into());
    }
    protect_copy(data, &row.path)?;
    let head = item.head.ok_or("No commit")?;
    // A commit ref cannot recover ignored files, untracked files or local edits.
    // Both status and worktree remove trust assume-unchanged and skip-worktree
    // entries. Only ordinary cached entries are eligible for unattended cleanup.
    let index = git(
        data,
        &row.path,
        &["ls-files".into(), "-v".into(), "-z".into()],
    )?;
    if index
        .split_terminator('\0')
        .any(|entry| !entry.starts_with("H "))
    {
        return Err("Protected index entries".into());
    }
    let status = git(
        data,
        &row.path,
        &[
            "status".into(),
            "--porcelain".into(),
            "--ignored".into(),
            "--untracked-files=all".into(),
            "--ignore-submodules=none".into(),
        ],
    )?;
    if !status.is_empty() {
        return Err("Local files".into());
    }
    git(
        data,
        &row.project,
        &[
            "update-ref".into(),
            format!("refs/apex/recovery/{}/{head}", row.id),
            head,
        ],
    )?;
    remove(data, &row.project, &row.path, false, &tasks)
}
