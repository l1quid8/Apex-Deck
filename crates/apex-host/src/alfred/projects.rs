//! Every thread, always. Keeps an assistant's project bindings equal to the
//! projects this machine knows, with the tools its one access level gives.

mod summaries;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use apex_core::Access;
use sha2::{Digest, Sha256};

use crate::personal::PersonalAssistant;
use crate::personal_workspace::{AssistantProjectBinding, ProjectRef, ProjectTools};
pub(crate) use summaries::RoomSummary;

/// Folders deleted or remounted change no saved file, so look again this often.
const REFRESH: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct State {
    catalog: Mutex<Option<Catalog>>,
    /// The folders, tools and bindings each assistant was last brought in line with.
    synced: Mutex<HashMap<String, Synced>>,
    rooms: summaries::Cache,
    #[cfg(test)]
    sweeps: std::sync::atomic::AtomicUsize,
}

/// Canonical folder to the saved workspace and monitor ids that name it.
type Folders = BTreeMap<String, Vec<String>>;
/// Canonical folder to the ceiling the user gave that project alone.
type Limits = BTreeMap<String, ProjectTools>;
type Synced = (Arc<Folders>, Option<ProjectTools>, Limits, Vec<AssistantProjectBinding>);

/// Saved on the assistant, where an older Deck leaves it alone.
const LIMITS: &str = "alfredProjectLimits";

fn limits(assistant: &PersonalAssistant) -> Limits {
    assistant.extra.get(LIMITS).cloned().and_then(|saved| serde_json::from_value(saved).ok()).unwrap_or_default()
}

fn save_limits(assistant: &mut PersonalAssistant, limits: &Limits) {
    if limits.is_empty() {
        assistant.extra.remove(LIMITS);
    } else if let Ok(limits) = serde_json::to_value(limits) {
        assistant.extra.insert(LIMITS.into(), limits);
    }
}

/// Each project once had its own setting beside the access level. What the user had
/// set lower stays lower after the update, until they lift it.
pub(crate) fn keep_limits(assistant: &mut PersonalAssistant) {
    let mut limits = Limits::new();
    for binding in assistant.projects.iter().filter(|b| b.project.host_id == assistant.host_id) {
        // Before a saved access level, "Ask first" was only where every project started.
        let chosen = binding.tools == ProjectTools::Off || (binding.tools == ProjectTools::Ask && assistant.workspace_config_version == Some(4));
        if !chosen { continue; }
        let cwd = folder(&binding.project.cwd).unwrap_or_else(|| binding.project.cwd.clone());
        let limit = limits.entry(cwd).or_insert(binding.tools);
        if binding.tools == ProjectTools::Off { *limit = ProjectTools::Off; }
    }
    save_limits(assistant, &limits);
}

/// Take the settings of a saved project list. Its folders may be spelled another
/// way, so projects are matched by id. The bindings follow at the next sync.
pub(crate) fn set_limits(assistant: &mut PersonalAssistant, wanted: &[AssistantProjectBinding]) {
    let full = crate::personal::permissions::full_access(assistant);
    let mut limits = limits(assistant);
    for binding in &mut assistant.projects {
        let Some(wanted) = wanted.iter().find(|w| same_project(&w.project, &binding.project)) else { continue };
        let cwd = binding.project.cwd.clone();
        match wanted.tools {
            ProjectTools::Full => {
                // Before a saved access level, the binding itself holds the setting.
                if limits.remove(&cwd).is_some() && binding.tools == ProjectTools::Off { binding.tools = ProjectTools::Ask; }
            }
            ProjectTools::Off => { limits.insert(cwd, ProjectTools::Off); }
            // Below Full access every project reads "Ask first", so only a change from Off says anything.
            ProjectTools::Ask if full || limits.get(&cwd) == Some(&ProjectTools::Off) => { limits.insert(cwd, ProjectTools::Ask); }
            ProjectTools::Ask => {}
        }
    }
    save_limits(assistant, &limits);
}

pub(crate) fn same_project(a: &ProjectRef, b: &ProjectRef) -> bool {
    a.host_id == b.host_id && a.workspace_id == b.workspace_id
}

struct Catalog {
    generation: u64,
    at: Instant,
    folders: Arc<Folders>,
}

/// The canonical spelling of a folder that still exists.
fn folder(path: &str) -> Option<String> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    let real = path.canonicalize().ok()?;
    real.is_dir().then(|| real.to_string_lossy().into_owned())
}

/// The workspace id of a folder that only threads name.
pub(crate) fn folder_id(cwd: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(cwd.as_bytes()));
    format!("folder-{}", &digest[..16])
}

fn same_dir(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (a.metadata(), b.metadata()) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    a == b
}

/// Never a tool boundary: the disk root, the home folder or anything holding
/// it, and the folders under home that hold keys and app data.
fn usable_root(path: &Path, home: Option<&Path>) -> bool {
    if path.parent().is_none() {
        return false;
    }
    let Some(home) = home else { return true };
    if home.ancestors().any(|held| same_dir(held, path)) {
        return false;
    }
    let Ok(inner) = path.strip_prefix(home) else { return true };
    inner != Path::new("Library")
        && ![".ssh", ".aws", ".gnupg", ".kube", "Library/Application Support", "Library/Keychains"]
            .iter()
            .any(|private| inner.starts_with(private))
}

/// The project identity check has already canonicalized this directory.
pub(crate) fn safe_grant(cwd: &Path) -> bool {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from).and_then(|p| p.canonicalize().ok());
    usable_root(cwd, home.as_deref())
}

/// Thread discovery never grants file or command access. Only the user's
/// explicit folder grants count, including when Full access is selected.
pub(crate) fn tool_folders(assistant: &PersonalAssistant) -> Vec<String> {
    assistant.allowed_folders.clone()
}

/// Why nothing may be started or changed in this project, if anything.
pub(crate) fn may_work_in(assistant: &PersonalAssistant, project: &ProjectRef) -> Result<(), String> {
    let name = &assistant.name;
    if assistant.workspace_config_version.is_some() && assistant.profile.as_ref().is_some_and(|p| p.access == Access::Read) {
        return Err(format!("{name} has Read only access, so it can't start or change work."));
    }
    require_folder_grant(assistant, project)
}

/// Thread discovery alone never grants access to the project notebook or files.
pub(crate) fn require_folder_grant(assistant: &PersonalAssistant, project: &ProjectRef) -> Result<(), String> {
    let name = &assistant.name;
    let cwd = Path::new(&project.cwd).canonicalize().map_err(|_| "The project folder is unavailable.")?;
    let allowed = assistant.allowed_folders.iter()
        .filter_map(|f| Path::new(f).canonicalize().ok())
        .any(|f| cwd.starts_with(f));
    if allowed && project.host_id == assistant.host_id && safe_grant(&cwd) {
        Ok(())
    } else {
        Err(format!("{name} can read the threads in that folder but can't work there. Allow the project folder in Connections first."))
    }
}

/// The bindings an approval or a saved job rests on: its own folder only, so
/// another project appearing leaves it valid.
pub(crate) fn bindings_at<'a>(assistant: &'a PersonalAssistant, host: &str, cwd: &str) -> Vec<&'a AssistantProjectBinding> {
    assistant.projects.iter().filter(|b| b.project.host_id == host && b.project.cwd == cwd).collect()
}

impl crate::Host {
    /// Bring `assistant.projects` in line. Returns whether anything changed.
    /// Must be cheap when nothing changed: it runs on every clock pass.
    pub(crate) fn sync_alfred_projects(&self, assistant: &mut PersonalAssistant) -> Result<bool, String> {
        if assistant.host_id != self.local_host_id()? {
            return Ok(false);
        }
        let folders = self.alfred_folders()?;
        let tools = if crate::personal::permissions::full_access(assistant) { ProjectTools::Full } else { ProjectTools::Ask };
        let global = (assistant.workspace_config_version == Some(4)).then_some(tools);
        let limits = limits(assistant);
        let mut synced = self.alfred_projects.synced.lock().unwrap();
        if synced.get(&assistant.id).is_some_and(|(seen, level, limited, projects)| {
            Arc::ptr_eq(seen, &folders) && *level == global && *limited == limits && *projects == assistant.projects
        }) {
            return Ok(false);
        }
        let mut next = Vec::new();
        let mut taken = HashSet::new();
        let mut bind = |cwd: &str, ids: &[String], saved: Option<&str>| {
            if !taken.insert(cwd.to_owned()) {
                return;
            }
            let made = folder_id(cwd);
            // A saved id stays while it still names the folder: approvals and admin chats carry it.
            let workspace_id = saved.filter(|id| ids.iter().any(|known| known == id) || (ids.is_empty() && *id == made))
                .map(str::to_owned)
                .or_else(|| ids.first().cloned())
                .unwrap_or(made);
            let project = ProjectRef { host_id: assistant.host_id.clone(), workspace_id, cwd: cwd.to_owned() };
            // Older profiles have no saved global access. Preserve their existing
            // ceilings on exact identities until the user saves an access level.
            let tools = if assistant.workspace_config_version == Some(4) {
                tools
            } else {
                assistant.projects.iter().find(|b| b.project == project)
                    .map(|b| b.tools).unwrap_or(ProjectTools::Ask)
            };
            // The project's own ceiling, which never raises the access level.
            let tools = limits.get(cwd).copied().unwrap_or(tools);
            next.push(AssistantProjectBinding { project, tools });
        };
        for binding in assistant.projects.iter().filter(|b| b.project.host_id == assistant.host_id) {
            let cwd = if folders.contains_key(&binding.project.cwd) {
                Some(binding.project.cwd.clone())
            } else {
                folder(&binding.project.cwd)
            };
            if let Some((cwd, ids)) = cwd.and_then(|cwd| folders.get_key_value(&cwd)) {
                bind(cwd, ids, Some(&binding.project.workspace_id));
            }
        }
        for (cwd, ids) in folders.iter() {
            bind(cwd, ids, None);
        }
        // Keep the old identity for active runs only. It can no longer admit new work.
        if self.check_project_removals(assistant, &next).is_err() {
            for old in &assistant.projects {
                if !next.iter().any(|b| b.project == old.project) {
                    next.push(AssistantProjectBinding { project: old.project.clone(), tools: ProjectTools::Off });
                }
            }
        }
        let changed = next != assistant.projects;
        assistant.projects = next;
        if !assistant.projects.iter().any(|b| b.tools == ProjectTools::Off && !limits.contains_key(&b.project.cwd)) {
            synced.insert(assistant.id.clone(), (folders.clone(), global, limits, assistant.projects.clone()));
        }
        Ok(changed)
    }

    /// `sync_alfred_projects` for callers that carry on with the last bindings when it fails.
    pub(crate) fn keep_alfred_projects(&self, assistant: &mut PersonalAssistant) {
        if let Err(why) = self.sync_alfred_projects(assistant) {
            eprintln!("Personal assistant projects: {why}");
        }
    }

    /// Read the folders before taking the assistants lock, so the sweep isn't made under it.
    pub(crate) fn warm_alfred_projects(&self) {
        if let Err(why) = self.alfred_folders() {
            eprintln!("Personal assistant projects: {why}");
        }
    }

    /// Every folder a project, workspace, monitor or thread on this machine names, less the removed ones.
    fn alfred_folders(&self) -> Result<Arc<Folders>, String> {
        // Read first, so a save made during the sweep runs it again.
        let generation = self.store().catalog_generation();
        let mut cached = self.alfred_projects.catalog.lock().unwrap();
        if let Some(catalog) = cached.as_ref().filter(|c| c.generation == generation && c.at.elapsed() < REFRESH) {
            return Ok(catalog.folders.clone());
        }
        #[cfg(test)]
        self.alfred_projects.sweeps.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let local = self.local_host_id()?;
        let (mut recorded, mut removed, mut shown, mut hidden) = (HashSet::new(), HashSet::new(), HashSet::new(), HashSet::new());
        let mut independent = HashSet::new();
        let mut folders = Folders::new();
        for (row, implicit) in self.store().project_discovery()? {
            for cwd in std::iter::once(&row.path).chain(&row.aliases).filter_map(|path| folder(path)) {
                if !implicit { independent.insert(cwd.clone()); }
                if row.removed {
                    removed.insert(cwd);
                } else {
                    recorded.insert(cwd.clone());
                    folders.entry(cwd).or_default();
                }
            }
        }
        let session = self.store().session()?;
        let mut workspaces: Vec<_> = session.as_ref().and_then(|s| s["workspaces"].as_array()).into_iter().flatten()
            .filter(|w| matches!(w["hostId"].as_str(), None | Some("local")) || w["hostId"].as_str() == Some(&local))
            .collect();
        workspaces.sort_by_key(|w| w["hidden"] == true);
        for workspace in workspaces {
            let Some(cwd) = workspace["path"].as_str().and_then(folder) else { continue };
            let leaf = Path::new(&cwd).file_name().and_then(|n| n.to_str());
            if ["name", "family"].iter().any(|key| workspace[*key].as_str().is_some_and(|name| !name.is_empty() && leaf != Some(name)))
                || workspace["hostProjectRevision"].as_u64().is_some_and(|revision| revision != 1)
                || workspace["pinned"] == true || workspace["collapsed"] == true
                || !workspace["sidebarOrder"].is_null() {
                independent.insert(cwd.clone());
            }
            if workspace["hidden"] == true { hidden.insert(cwd.clone()); } else { shown.insert(cwd.clone()); }
            let ids = folders.entry(cwd).or_default();
            if let Some(id) = workspace["id"].as_str() {
                ids.push(id.to_owned());
            }
        }
        for monitor in self.monitor_list()? {
            if monitor.host_id != local && monitor.host_id != "local" { continue; }
            let Some(cwd) = folder(&monitor.cwd) else { continue };
            independent.insert(cwd.clone());
            let ids = folders.entry(cwd).or_default();
            if !ids.contains(&monitor.workspace_id) {
                ids.push(monitor.workspace_id);
            }
        }
        let reader = self.store().room_reader()?;
        let mut seen = HashSet::new();
        let mut isolated = HashSet::new();
        for thread in self.store().room_ids()? {
            // An unreadable thread names no folder here; listing threads reports it.
            let Ok(Some((saved, _))) = self.alfred_room(&reader, &thread) else { continue };
            if self.assistant_tasks.for_execution_room(&thread, saved.cwd.as_deref(), |task| task.mode)
                == Some(crate::assistant_tasks::TaskMode::Isolated) {
                if let Some(cwd) = saved.cwd.as_deref().and_then(folder) { isolated.insert(cwd); }
                continue;
            }
            if !saved.mounts.is_empty() {
                if let Some(cwd) = saved.cwd.as_deref().and_then(folder) { independent.insert(cwd); }
            }
            let Some(path) = saved.mounts.first().map(|m| m.from.clone()).or(saved.cwd) else { continue };
            if seen.insert(path.clone()) {
                if let Some(cwd) = folder(&path) {
                    independent.insert(cwd.clone());
                    folders.entry(cwd).or_default();
                }
            }
        }
        folders.retain(|cwd, _| !removed.contains(cwd) && (recorded.contains(cwd) || shown.contains(cwd) || !hidden.contains(cwd))
            && (!isolated.contains(cwd) || independent.contains(cwd)));
        // An unchanged sweep keeps the same map, so no assistant is compared again.
        let folders = match cached.take() {
            Some(old) if *old.folders == folders => old.folders,
            _ => Arc::new(folders),
        };
        *cached = Some(Catalog { generation, at: Instant::now(), folders: folders.clone() });
        Ok(folders)
    }
}
