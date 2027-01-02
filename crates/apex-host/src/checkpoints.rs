//! File snapshots for Retry and Revert, kept in Deck's own data and never in
//! the workspace's `.git`. Each workspace folder has one hidden bare git
//! repository, so identical files are stored once; each thread keeps its own
//! index (for fast re-snapshots) and its own list of checkpoints.
//!
//! A checkpoint is taken when the thread opens, when the person sends, when
//! each bot starts and when the thread goes idle. Changes between a Send or
//! Start checkpoint and the next one happened while this thread's bots were
//! working, so they are this thread's. Changes after an Idle (or Open, or
//! Restore) checkpoint belong to someone else, and a revert leaves them alone.
//!
//! A checkpoint also names the files it couldn't read, and one that failed
//! outright is still listed. Who changed such a file, and when, isn't known, so
//! a revert says it may be someone else's work instead of claiming it.
//!
//! Git knows nothing of the checkpoint lists, so cleanup first gives every tree
//! they name a ref under `KEEP_REFS`, and only then lets Git pack and prune.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use apex_core::ParticipantId;
use serde::{Deserialize, Serialize};

/// Package and cache folders: never saved, never restored, never deleted.
pub const SKIPPED_FOLDERS: &[&str] = &["node_modules", "target", ".venv", "venv", "__pycache__", ".next", ".turbo", ".gradle", "Pods", ".git"];
/// Files larger than this are left out of snapshots, so a revert can't restore them.
pub const MAX_FILE: u64 = 50 * 1024 * 1024;

/// Refs that keep what a store must not lose. Rebuilt at every cleanup.
const KEEP_REFS: &str = "refs/deck/keep";
/// A store with more loose objects than this is cleaned without waiting (Git's own default).
const LOOSE_LIMIT: u64 = 6700;
/// How often every store is cleaned, and how long after its first cleanup
/// nothing is deleted from it.
const CLEANUP_EVERY: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 60 * 60);
/// The chat and file lists as they were before the first cleanup.
const BACKUP: &str = "backup-before-cleanup";

/// When a store was first and last cleaned, in seconds since 1970.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Cleaned { first: u64, last: u64 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind { Open, Send, Start, Idle, Restore }

impl Kind {
    /// Whether changes after this checkpoint were made while this thread's bots were working.
    fn working(self) -> bool { matches!(self, Kind::Send | Kind::Start) }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// How many messages the transcript held when it was taken.
    pub seq: usize,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<ParticipantId>,
    pub tree: String,
    /// Files left out because they are over `MAX_FILE`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub raw: bool,
    /// Files and folders it couldn't read. `tree` holds an older copy, or none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<String>,
    /// Nothing could be saved. `tree` repeats the checkpoint before it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

impl Checkpoint {
    /// Whether `tree` may not show `path` as it was at this checkpoint.
    fn unsure(&self, path: &str) -> bool { self.failed || covers(&self.missed, path) }
}

/// Whether `path` is one of `listed`, or inside one that is a folder.
fn covers(listed: &[String], path: &str) -> bool {
    listed.iter().any(|entry| path.strip_prefix(entry.trim_end_matches('/')).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

/// The folder as one snapshot found it.
struct Taken {
    tree: String,
    skipped: Vec<String>,
    missed: Vec<String>,
}

/// A command a bot ran that a revert can't undo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SideEffect { pub seq: usize, pub by: ParticipantId, pub command: String }

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct ThreadFile {
    version: u32,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    checkpoints: Vec<Checkpoint>,
    #[serde(default)]
    effects: Vec<SideEffect>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanFile {
    pub path: String,
    /// True when the file didn't exist then, so going back deletes it.
    pub delete: bool,
    /// Someone outside this thread's turns also changed it since then.
    pub conflict: bool,
}

/// What going back to a message would do to the folder.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RevertPlan {
    /// False when there's no snapshot for that point; only the chat can go back.
    pub available: bool,
    pub note: Option<String>,
    pub files: Vec<PlanFile>,
    /// Files that weren't saved then, too big or unreadable, so stay as they are.
    pub skipped: Vec<String>,
    pub effects: Vec<SideEffect>,
}

impl RevertPlan {
    fn unavailable(note: &str) -> Self {
        RevertPlan { available: false, note: Some(note.into()), files: vec![], skipped: vec![], effects: vec![] }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StoreState {
    Ready,
    Failed(String),
}

/// One thread's snapshots run one at a time, since they share its index and
/// checkpoint list. Other threads, even in the same folder, never wait for
/// them: a snapshot of a large folder can take minutes. The list also has a
/// lock of its own, held only while it is read and saved, so noting a
/// command a bot ran never waits for a snapshot.
pub struct Snapshots {
    root: PathBuf,
    threads: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    lists: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    epochs: Mutex<HashMap<String, Arc<std::sync::atomic::AtomicU64>>>,
    stores: Mutex<HashMap<PathBuf, StoreState>>,
    /// One per store folder: shared by whatever uses the store, held alone by cleanup.
    turns: Mutex<HashMap<PathBuf, Arc<RwLock<()>>>>,
    /// Keeps a fork from moving checkpoints between lists while cleanup reads them.
    forking: Mutex<()>,
}

fn isolated_git(
    empty_dir: &Path,
    store: Option<&Path>,
    cwd: Option<&Path>,
    index: Option<&Path>,
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut command = crate::project_process::isolated_git_command();
    for key in inherited_git_vars(std::env::vars().map(|(key, _)| key)) {
        command.env_remove(key);
    }
    command.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("HOME", empty_dir)
        .env("XDG_CONFIG_HOME", empty_dir);
    if let Some(path) = crate::agents::login_path() { command.env("PATH", path); }
    command.args([
        "-c", "core.quotePath=false",
        "-c", "core.excludesFile=",
        "-c", "core.autocrlf=false",
        "-c", "core.safecrlf=false",
        "-c", "core.attributesFile=",
        "-c", "core.fsmonitor=false",
        "-c", "core.hooksPath=/dev/null",
    ]);
    if let Some(store) = store {
        command.env("GIT_DIR", crate::assistant_git::external_path(store).as_os_str());
    }
    if let Some(cwd) = cwd {
        let cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        command.env("GIT_WORK_TREE", crate::assistant_git::external_path(&cwd).as_os_str());
        command.current_dir(&cwd);
    } else if let Some(store) = store {
        command.current_dir(store);
    } else {
        command.current_dir(empty_dir);
    }
    match index {
        Some(index) => { command.env("GIT_INDEX_FILE", crate::assistant_git::external_path(index).as_os_str()); },
        None => { command.env_remove("GIT_INDEX_FILE"); },
    }
    command.args(args)
        .stdin(if input.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("could not run git: {e}"))?;
    // Written beside the wait: Git may answer before it has read everything.
    let pipe = child.stdin.take();
    let (written, out) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || match (pipe, input) {
            (Some(mut pipe), Some(input)) => pipe.write_all(input),
            _ => Ok(()),
        });
        let out = child.wait_with_output();
        (writer.join(), out)
    });
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()); }
    written.map_err(|_| "could not write to git".to_string())?.map_err(|e| e.to_string())?;
    Ok(out.stdout)
}

fn text(bytes: Vec<u8>) -> String { String::from_utf8_lossy(&bytes).trim().to_string() }

/// A short stable name for a folder, so each folder gets its own store.
/// The inherited variables that could steer Git into the person's or a bot's settings.
fn inherited_git_vars(keys: impl Iterator<Item = String>) -> Vec<String> {
    keys.filter(|key| key.starts_with("GIT_")).collect()
}

fn folder_key(cwd: &Path) -> String {
    let canonical = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in canonical.to_string_lossy().bytes() { hash ^= byte as u64; hash = hash.wrapping_mul(0x100000001b3); }
    format!("{hash:016x}")
}

fn safe(thread: &str) -> String {
    thread.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// Folders the project's own `.gitignore` files ignore, relative to `cwd`:
/// build output such as `release/` or `dist/`, which can hold gigabytes.
/// Listed against an index that is never written, so what an earlier
/// snapshot saved doesn't hide them, and git doesn't walk into them.
impl Snapshots {
    fn ignored_folders(&self, store: &Path, cwd: &Path) -> Vec<String> {
        let args = ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"];
        let Ok(out) = self.git(store, cwd, Some(&store.join("empty-index")), &args, None) else { return Vec::new() };
        out.split(|b| *b == 0)
            .filter_map(|p| String::from_utf8_lossy(p).strip_suffix('/').map(str::to_string))
            .filter(|p| !p.is_empty())
            .collect()
    }

    fn changed(&self, store: &Path, cwd: &Path, from: &str, to: &str) -> Result<BTreeSet<String>, String> {
        if from == to { return Ok(BTreeSet::new()); }
        let out = self.git(store, cwd, None, &["diff-tree", "-r", "--no-renames", "--name-only", "-z", from, to], None)?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect())
    }
}

/// The coarsest step a file system Deck meets keeps file times in (FAT's).
const FILE_TIME_STEP: std::time::Duration = std::time::Duration::from_secs(2);

fn set_date(path: &Path, at: std::time::SystemTime) -> std::io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.set_modified(at)
}

/// A copy of a thread's index for one snapshot to update, removed again unless
/// it takes the kept one's place. Its name is its own, so nothing another
/// snapshot left behind, or is still using, can be mistaken for it.
struct NextIndex {
    path: PathBuf,
    /// The kept index's date, when the copy starts from it.
    from: Option<std::time::SystemTime>,
}

impl NextIndex {
    /// `old` is where an earlier Deck kept this index.
    fn new(kept: &Path, old: &Path) -> Result<Self, String> {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut name = kept.as_os_str().to_owned();
        name.push(format!(".next-{}-{}-{}", std::process::id(), SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
        let mut next = NextIndex { path: name.into(), from: None };
        let (source, date) = if kept.exists() {
            (kept, std::fs::metadata(kept).and_then(|m| m.modified()).map_err(|e| e.to_string())?)
        } else if old.exists() {
            // An earlier Deck could date an index after an edit it had missed.
            // Dated before every file, all of them are read again, once.
            (old, std::time::UNIX_EPOCH + std::time::Duration::from_secs(24 * 60 * 60))
        } else {
            return Ok(next);
        };
        std::fs::copy(source, &next.path).and_then(|_| set_date(&next.path, date)).map_err(|e| format!("Could not copy the snapshot index: {e}"))?;
        next.from = Some(date);
        Ok(next)
    }
}

impl Drop for NextIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let mut lock = self.path.as_os_str().to_owned();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

/// Files over `MAX_FILE`, outside the skipped and `ignored` folders, relative to `cwd`.
fn big_files(cwd: &Path, ignored: &[String]) -> Vec<String> {
    let ignored: BTreeSet<PathBuf> = ignored.iter().map(|folder| cwd.join(folder)).collect();
    let mut found = Vec::new();
    let mut stack = vec![cwd.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name();
            if kind.is_dir() {
                if !SKIPPED_FOLDERS.iter().any(|s| name == *s) && !ignored.contains(&entry.path()) { stack.push(entry.path()); }
            } else if kind.is_file() && entry.metadata().map(|m| m.len() > MAX_FILE).unwrap_or(false) {
                if let Ok(rel) = entry.path().strip_prefix(cwd) { found.push(rel.to_string_lossy().into_owned()); }
            }
        }
    }
    found.sort();
    found
}

/// Commands that change things outside the folder, which a revert can't undo.
pub fn irreversible(command: &str) -> bool {
    let c = command.to_lowercase();
    let has = |needle: &str| c.contains(needle);
    has("git push") || has("git commit") || has("git tag") || has("git reset --hard") || has("git rebase") || has("git merge")
        || has("npm install -g") || has("npm i -g") || has("pnpm add -g") || has("yarn global") || has("brew install") || has("brew uninstall")
        || has("pip install") && !has("venv") || has("cargo install") || has("gem install") || has("apt install") || has("apt-get install")
        || has("sudo ") || has("npm publish") || has("cargo publish") || has("docker push") || has("docker rm") || has("kubectl ")
        || has("vercel deploy") || has("vercel --prod") || has("fly deploy") || has("gh pr create") || has("gh release")
        || has("migrate") || has("drop table") || has("psql ") || has("mysql ") || has("curl -x post") || has("curl -x delete") || has("rm -rf ~")
}

impl Snapshots {
    pub fn new(root: PathBuf) -> Self { Snapshots { root, threads: Mutex::default(), lists: Mutex::default(), epochs: Mutex::default(), stores: Mutex::default(), turns: Mutex::default(), forking: Mutex::default() } }

    fn empty_dir(&self) -> PathBuf {
        let empty = self.root.join("empty");
        let _ = std::fs::create_dir_all(&empty);
        empty
    }

    fn git(&self, store: &Path, cwd: &Path, index: Option<&Path>, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        isolated_git(&self.empty_dir(), Some(store), Some(cwd), index, args, input)
    }

    fn git_init_bare(&self, path: &Path) -> Result<(), String> {
        let path_str = crate::assistant_git::external_path(path).to_string_lossy().into_owned();
        isolated_git(&self.empty_dir(), None, None, None, &["init", "--bare", "--template=", &path_str], None)?;
        Ok(())
    }

    fn prepare_store(&self, store: &Path, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;

        if !store.join("HEAD").exists() {
            self.git_init_bare(store)?;
            let _ = std::fs::write(dir.join("README"), "Apex Deck file snapshots for Retry and Revert. Safe to delete when Deck is closed.\n");
        } else {
            static SCRATCH_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = SCRATCH_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let scratch = dir.join(format!("scratch-{}-{id}.git", std::process::id()));
            if scratch.exists() {
                let _ = std::fs::remove_dir_all(&scratch);
            }
            self.git_init_bare(&scratch)?;
            let copy_res = std::fs::copy(scratch.join("config"), store.join("config")).map_err(|e| format!("could not replace store config: {e}"));
            let _ = std::fs::remove_dir_all(&scratch);
            copy_res?;
        }

        let hooks = store.join("hooks");
        if hooks.exists() {
            std::fs::remove_dir_all(&hooks).map_err(|e| format!("could not remove hooks: {e}"))?;
        }

        let info = store.join("info");
        std::fs::create_dir_all(&info).map_err(|e| format!("could not create store info dir: {e}"))?;
        std::fs::write(info.join("attributes"), "* !filter !diff !merge -text -crlf !eol !ident !working-tree-encoding\n")
            .map_err(|e| format!("could not write store attributes: {e}"))?;

        Ok(())
    }

    fn ensure_store(&self, store: &Path, dir: &Path) -> Result<(), String> {
        let mut stores = self.stores.lock().unwrap();
        if let Some(state) = stores.get(store) {
            return match state {
                StoreState::Ready => Ok(()),
                StoreState::Failed(e) => Err(e.clone()),
            };
        }

        match self.prepare_store(store, dir) {
            Ok(()) => {
                stores.insert(store.to_path_buf(), StoreState::Ready);
                Ok(())
            }
            Err(e) => {
                stores.insert(store.to_path_buf(), StoreState::Failed(e.clone()));
                Err(e)
            }
        }
    }

    fn thread_lock(&self, thread: &str) -> Arc<Mutex<()>> {
        Arc::clone(self.threads.lock().unwrap().entry(thread.to_string()).or_default())
    }

    /// Held while the thread's list is read and saved. Anything that also
    /// holds `thread_lock` takes this one second.
    fn list_lock(&self, thread: &str) -> Arc<Mutex<()>> {
        Arc::clone(self.lists.lock().unwrap().entry(thread.to_string()).or_default())
    }

    fn epoch_cell(&self, thread: &str) -> Arc<std::sync::atomic::AtomicU64> {
        Arc::clone(self.epochs.lock().unwrap().entry(thread.to_string()).or_default())
    }

    /// Current checkpoint mutation generation for `thread`.
    pub(crate) fn epoch(&self, thread: &str) -> u64 {
        self.epoch_cell(thread).load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bump_epoch(&self, thread: &str) {
        self.epoch_cell(thread).fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn turn(&self, dir: &Path) -> Arc<RwLock<()>> {
        Arc::clone(self.turns.lock().unwrap().entry(dir.to_path_buf()).or_default())
    }

    /// The turn for the store of `cwd`, to be read-locked while the store is used.
    fn folder_turn(&self, cwd: &Path) -> Arc<RwLock<()>> { self.turn(&self.root.join(folder_key(cwd))) }

    /// Tests stand in for a slow snapshot by holding a thread's lock.
    #[cfg(test)]
    pub(crate) fn hold_for_test(&self, thread: &str) -> Arc<Mutex<()>> { self.thread_lock(thread) }

    fn thread_path(&self, thread: &str) -> PathBuf { self.root.join("threads").join(format!("{}.json", safe(thread))) }

    fn load(&self, thread: &str) -> Result<ThreadFile, String> {
        let bytes = match std::fs::read(self.thread_path(thread)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound =>
                return Ok(ThreadFile { version: 1, ..ThreadFile::default() }),
            Err(error) => return Err(error.to_string()),
        };
        crate::authority_file::decode_versioned(bytes, 0, &[|legacy| {
            let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(legacy)?;
            fields.insert("version".into(), 1.into());
            serde_json::to_vec(&fields)
        }]).map_err(|e| e.to_string())
    }

    fn save(&self, thread: &str, file: &ThreadFile) -> Result<(), String> {
        let path = self.thread_path(thread);
        let parent = path.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec(file).map_err(|e| e.to_string())?;
        crate::storage::write_synced(&temp, &bytes)
            .and_then(|()| std::fs::rename(&temp, &path))
            .and_then(|()| crate::storage::sync_directory(parent))
            .map_err(|e| e.to_string())
    }

    /// The folder's bare store, made on first use.
    fn store(&self, cwd: &Path) -> Result<PathBuf, String> {
        let dir = self.root.join(folder_key(cwd));
        let store = dir.join("store.git");
        self.ensure_store(&store, &dir)?;
        Ok(store)
    }

    fn index(&self, cwd: &Path, thread: &str) -> PathBuf { self.root.join(folder_key(cwd)).join(format!("dated-index-{}", safe(thread))) }

    fn old_index(&self, cwd: &Path, thread: &str) -> PathBuf { self.root.join(folder_key(cwd)).join(format!("index-{}", safe(thread))) }

    /// Write the folder as it is now into the store.
    fn write_tree(&self, cwd: &Path, thread: &str) -> Result<Taken, String> {
        self.write_tree_from(cwd, thread, std::time::SystemTime::now())
    }

    /// `started` is when this snapshot began reading the folder.
    fn write_tree_from(&self, cwd: &Path, thread: &str, started: std::time::SystemTime) -> Result<Taken, String> {
        let store = self.store(cwd)?;
        let kept = self.index(cwd, thread);
        // Work on a copy, so a snapshot that is cut short leaves the kept index
        // as it was, still matching its own date.
        let old = self.old_index(cwd, thread);
        let next = NextIndex::new(&kept, &old)?;
        let index = next.path.clone();
        // Ignored files on their own (a .env) are still saved; ignored folders are not.
        let ignored = self.ignored_folders(&store, cwd);
        let skipped = big_files(cwd, &ignored);
        let mut wanted: Vec<String> = vec![".".into()];
        for folder in SKIPPED_FOLDERS { wanted.push(format!(":(exclude,glob)**/{folder}/**")); }
        for folder in &ignored { wanted.push(format!(":(exclude,literal){folder}")); }
        for file in &skipped { wanted.push(format!(":(exclude,literal){file}")); }
        let args: Vec<&str> = ["add", "-A", "-f", "--ignore-errors", "--"].into_iter().chain(wanted.iter().map(String::as_str)).collect();
        // --ignore-errors still exits non-zero when one file can't be read;
        // the rest are added, so carry on to write-tree.
        let mut complete = self.git(&store, cwd, Some(&index), &args, None).is_ok();
        if !ignored.is_empty() {
            // An earlier snapshot may have saved a folder that is ignored now.
            let mut forget: Vec<String> = ["rm", "-r", "-q", "--cached", "--ignore-unmatch", "--"].iter().map(|s| s.to_string()).collect();
            forget.extend(ignored.iter().map(|folder| format!(":(literal){folder}")));
            let forget: Vec<&str> = forget.iter().map(String::as_str).collect();
            complete &= self.git(&store, cwd, Some(&index), &forget, None).is_ok();
        }
        let write = || self.git(&store, cwd, Some(&index), &["write-tree"], None);
        // Windows Git can briefly deny a concurrent write of the same object.
        // Reuse the bounded handling used by the other snapshot path.
        #[cfg(windows)]
        let written = crate::changes::retry_snapshot_write(write);
        #[cfg(not(windows))]
        let written = write();
        // Git trusts a file whose size and whole-second time match the index,
        // unless the index is no newer than the file. An edit made while this
        // snapshot ran can match both, so date the index from the start: the
        // next snapshot then reads such a file again instead of missing it.
        // After a snapshot that couldn't read everything, some entries are still
        // the last one's, so the index keeps that one's date. It is kept all the
        // same: a file it did save must not look new to a later snapshot.
        let mut date = started - FILE_TIME_STEP;
        if !(complete && written.is_ok()) { date = next.from.map_or(date, |from| from.min(date)); }
        let dated = index.exists() && set_date(&index, date).is_ok();
        // What the folder holds that the index doesn't is what wasn't read.
        let missed = if complete { Ok(Vec::new()) } else {
            let args: Vec<&str> = ["ls-files", "-z", "--modified", "--others", "--"].into_iter().chain(wanted.iter().map(String::as_str)).collect();
            self.git(&store, cwd, Some(&index), &args, None).map(|out| {
                let found: BTreeSet<String> = out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
                found.into_iter().collect()
            })
        };
        // If this fails the last index stays, which is still right for its date.
        // A later snapshot that can't read a file only saved here names it as missed.
        if dated && std::fs::rename(&index, &kept).is_ok() { let _ = std::fs::remove_file(&old); }
        Ok(Taken { tree: text(written?), skipped, missed: missed? })
    }

    /// Take a checkpoint for `thread` in `cwd`.
    pub fn take(&self, thread: &str, cwd: &Path, seq: usize, kind: Kind, by: Option<ParticipantId>) -> Result<Checkpoint, String> {
        self.take_if_live(thread, cwd, seq, kind, by, &std::sync::atomic::AtomicBool::new(false))
    }

    /// A host room may retire while its background snapshot waits to start.
    pub(crate) fn take_if_live(&self, thread: &str, cwd: &Path, seq: usize, kind: Kind, by: Option<ParticipantId>, retired: &std::sync::atomic::AtomicBool) -> Result<Checkpoint, String> {
        self.take_checked(thread, cwd, seq, kind, by, retired, None)
    }

    /// Deferred open snapshot: discarded if the room retired or a newer
    /// checkpoint mutation already ran for `thread` before this job ran.
    pub(crate) fn take_open_if_live(&self, thread: &str, cwd: &Path, seq: usize, retired: &std::sync::atomic::AtomicBool, expected_epoch: u64) -> Result<Checkpoint, String> {
        self.take_checked(thread, cwd, seq, Kind::Open, None, retired, Some(expected_epoch))
    }

    fn take_checked(
        &self,
        thread: &str,
        cwd: &Path,
        seq: usize,
        kind: Kind,
        by: Option<ParticipantId>,
        retired: &std::sync::atomic::AtomicBool,
        expected_epoch: Option<u64>,
    ) -> Result<Checkpoint, String> {
        // Check under the same lock as delete: a job either completes before
        // Mount clears the old list, or observes retirement and writes nothing.
        let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap();
        if retired.load(std::sync::atomic::Ordering::SeqCst) { return Err("The chat folder changed; discard the old snapshot.".into()); }
        let epoch = self.epoch_cell(thread);
        if let Some(expected) = expected_epoch {
            if epoch.load(std::sync::atomic::Ordering::SeqCst) != expected {
                return Err("A newer checkpoint already ran; discard the deferred open snapshot.".into());
            }
        }
        epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Held until the list names the new tree, so cleanup can't run in between.
        let turn = self.folder_turn(cwd); let _turn = turn.read().unwrap_or_else(|e| e.into_inner());
        let taken = self.write_tree(cwd, thread);
        let list = self.list_lock(thread); let _list = list.lock().unwrap();
        let mut file = self.load(thread)?;
        let Taken { tree, skipped, missed } = match taken {
            Ok(taken) => taken,
            Err(error) => {
                // Without a mark here, the next revert would take whatever changed
                // around this point for work done since the checkpoint before it.
                if let Some(last) = file.checkpoints.last().filter(|last| last.raw && !(last.failed && !last.kind.working() && !kind.working())) {
                    let mark = Checkpoint { seq, kind, by, tree: last.tree.clone(), skipped: vec![], raw: true, missed: vec![], failed: true };
                    file.checkpoints.push(mark);
                    self.save(thread, &file)?;
                }
                return Err(error);
            },
        };
        file.cwd = cwd.to_string_lossy().into_owned();
        // Two idle checkpoints in a row with the same tree say nothing new.
        if let Some(last) = file.checkpoints.last() {
            if last.tree == tree && !kind.working() && !last.kind.working() && last.raw && !last.failed && last.missed == missed { return Ok(last.clone()); }
        }
        let checkpoint = Checkpoint { seq, kind, by, tree, skipped, raw: true, missed, failed: false };
        file.checkpoints.push(checkpoint.clone());
        self.save(thread, &file)?;
        Ok(checkpoint)
    }

    /// Remember a command a bot ran, if a revert couldn't undo it.
    pub fn note_command(&self, thread: &str, seq: usize, by: &ParticipantId, command: &str) {
        if !irreversible(command) { return; }
        // Not the thread lock: the bot is mid-turn, and a snapshot can take minutes.
        let lock = self.list_lock(thread); let _guard = lock.lock().unwrap();
        let Ok(mut file) = self.load(thread) else { return };
        file.effects.push(SideEffect { seq, by: by.clone(), command: command.to_string() });
        let _ = self.save(thread, &file);
    }

    /// Which checkpoint "going back to message `at`" means. A bot's reply
    /// goes back to when that bot started on it; your message to when you sent it.
    fn point(checkpoints: &[Checkpoint], at: usize, bot: Option<&ParticipantId>) -> Option<usize> {
        if let Some(bot) = bot {
            if let Some(k) = checkpoints.iter().rposition(|c| c.seq <= at && c.kind == Kind::Start && c.by.as_ref() == Some(bot)) { return Some(k); }
        }
        checkpoints.iter().rposition(|c| c.seq <= at)
    }

    /// What going back to message `at` would restore. `bot` is set for a retry.
    pub fn plan(&self, thread: &str, cwd: &Path, at: usize, bot: Option<&ParticipantId>) -> RevertPlan {
        let file = match self.load(thread) {
            Ok(file) => file,
            Err(error) => return RevertPlan::unavailable(&format!("Couldn't read the snapshots ({error}), so only the chat can go back.")),
        };
        let Some(k) = Self::point(&file.checkpoints, at, bot) else {
            return RevertPlan::unavailable("There's no file snapshot from that point, so only the chat can go back.");
        };
        if !file.checkpoints[k].raw {
            return RevertPlan::unavailable("This snapshot is from an older Deck, so only the chat can go back.");
        }
        if file.checkpoints[k].failed {
            return RevertPlan::unavailable("The files couldn't be saved at that point, so only the chat can go back.");
        }
        match self.plan_from(thread, cwd, &file, k) {
            Ok(plan) => plan,
            Err(error) => RevertPlan::unavailable(&format!("Couldn't read the snapshots ({error}), so only the chat can go back.")),
        }
    }

    fn plan_from(&self, thread: &str, cwd: &Path, file: &ThreadFile, k: usize) -> Result<RevertPlan, String> {
        let turn = self.folder_turn(cwd); let _turn = turn.read().unwrap_or_else(|e| e.into_inner());
        let store = self.store(cwd)?;
        let now = { let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap(); self.write_tree(cwd, thread)? };
        let list = &file.checkpoints[k..];
        let mut ours = BTreeSet::new();
        let mut theirs = BTreeSet::new();
        // A thread that stopped without an idle checkpoint (the app quit) still owns its last turn.
        for (i, from) in list.iter().enumerate() {
            let next = list.get(i + 1);
            for path in self.changed(&store, cwd, &from.tree, next.map_or(&now.tree, |next| &next.tree))? {
                // A checkpoint that didn't read this file may show a change late,
                // so it can be from before that one too.
                let mut start = i;
                while start > 0 && !list[start].kind.working() && list[start].unsure(&path) { start -= 1; }
                let unsure = from.unsure(&path) || next.map_or_else(|| covers(&now.missed, &path), |next| next.unsure(&path));
                if unsure || !from.kind.working() { theirs.insert(path.clone()); }
                if list[start].kind.working() { ours.insert(path); }
            }
        }
        let then = &list[0].tree;
        // A file that wasn't read then has no copy to go back to.
        let (unsaved, ours): (BTreeSet<String>, BTreeSet<String>) = ours.into_iter().partition(|path| list[0].unsure(path));
        let existed = self.paths_in(&store, cwd, then, &ours)?;
        let files = ours.iter().map(|path| PlanFile { path: path.clone(), delete: !existed.contains(path), conflict: theirs.contains(path) }).collect();
        let mut skipped: Vec<String> = list.iter().flat_map(|c| c.skipped.iter().cloned()).chain(now.skipped).chain(unsaved).collect();
        skipped.sort();
        skipped.dedup();
        let seq = list[0].seq;
        let effects = file.effects.iter().filter(|e| e.seq >= seq).cloned().collect();
        Ok(RevertPlan { available: true, note: None, files, skipped, effects })
    }

    fn paths_in(&self, store: &Path, cwd: &Path, tree: &str, paths: &BTreeSet<String>) -> Result<BTreeSet<String>, String> {
        if paths.is_empty() { return Ok(BTreeSet::new()); }
        let mut args = vec!["ls-tree", "-r", "--name-only", "-z", tree, "--"];
        args.extend(paths.iter().map(String::as_str));
        let out = self.git(store, cwd, None, &args, None)?;
        Ok(out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect())
    }

    /// Put `paths` back as they were at message `at`, deleting the ones that
    /// didn't exist then. Returns the paths it couldn't restore.
    pub fn restore(&self, thread: &str, cwd: &Path, at: usize, bot: Option<&ParticipantId>, paths: &[String]) -> Result<Vec<String>, String> {
        let file = self.load(thread)?;
        let k = Self::point(&file.checkpoints, at, bot).ok_or("there's no file snapshot from that point")?;
        if !file.checkpoints[k].raw {
            return Err("This snapshot is from an older Deck, so only the chat can go back.".into());
        }
        if file.checkpoints[k].failed {
            return Err("The files couldn't be saved at that point, so only the chat can go back.".into());
        }
        let tree = file.checkpoints[k].tree.clone();
        let turn = self.folder_turn(cwd); let _turn = turn.read().unwrap_or_else(|e| e.into_inner());
        let store = self.store(cwd)?;
        // Not read then, so there is nothing to put back and no proof it was missing.
        let (mut failed, wanted): (Vec<String>, Vec<String>) = paths.iter().filter(|p| safe_path(p)).cloned().partition(|path| file.checkpoints[k].unsure(path));
        let wanted: BTreeSet<String> = wanted.into_iter().collect();
        let existed = self.paths_in(&store, cwd, &tree, &wanted)?;
        if !existed.is_empty() {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let temp = std::env::temp_dir().join(format!("apex-deck-restore-{}-{}-{serial}", std::process::id(), safe(thread)));
            let mut input = Vec::new();
            for path in &existed { input.extend_from_slice(path.as_bytes()); input.push(0); }
            let result = self.git(&store, cwd, Some(&temp), &["read-tree", &tree], None)
                .and_then(|_| self.git(&store, cwd, Some(&temp), &["checkout-index", "-f", "-z", "--stdin"], Some(&input)));
            let _ = std::fs::remove_file(&temp);
            if let Err(error) = result { return Err(format!("could not restore files: {error}")); }
        }
        for path in wanted.difference(&existed) {
            match remove_project_file(cwd, path) {
                Ok(()) => {},
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
                Err(_) => failed.push(path.clone()),
            }
        }
        Ok(failed)
    }

    /// The chat went back to message `at`: forget checkpoints from that point
    /// on, and mark the folder as it is now as not this thread's work.
    pub fn rewind(&self, thread: &str, cwd: &Path, at: usize, bot: Option<&ParticipantId>, kind: Kind) -> Result<(), String> {
        {
            let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap();
            self.bump_epoch(thread);
            let list = self.list_lock(thread); let _list = list.lock().unwrap();
            let mut file = self.load(thread)?;
            if let Some(k) = Self::point(&file.checkpoints, at, bot) {
                // Keep the point itself only if it was taken before anything at `at` happened.
                let keep = if file.checkpoints[k].kind.working() { k } else { k + 1 };
                file.checkpoints.truncate(keep);
            }
            file.effects.retain(|e| e.seq < at);
            self.save(thread, &file)?;
        }
        self.take(thread, cwd, at, kind, None).map(|_| ())
    }

    /// `/clear`: forget every checkpoint and start again from now.
    pub fn clear(&self, thread: &str, cwd: Option<&Path>) {
        {
            let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap();
            self.bump_epoch(thread);
            let list = self.list_lock(thread); let _list = list.lock().unwrap();
            let _ = std::fs::remove_file(self.thread_path(thread));
        }
        if let Some(cwd) = cwd { let _ = self.take(thread, cwd, 0, Kind::Open, None); }
    }

    pub fn delete(&self, thread: &str) {
        let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap();
        self.bump_epoch(thread);
        let list = self.list_lock(thread); let _list = list.lock().unwrap();
        if let Ok(file) = self.load(thread) {
            if !file.cwd.is_empty() {
                for index in [self.index(Path::new(&file.cwd), thread), self.old_index(Path::new(&file.cwd), thread)] { let _ = std::fs::remove_file(index); }
            }
        }
        let _ = std::fs::remove_file(self.thread_path(thread));
    }

    /// A fork keeps the checkpoints for the messages it keeps.
    pub fn fork(&self, source: &str, target: &str, upto: Option<usize>) {
        // Reads one thread's list and writes another's: hold both, always in the same order.
        let (first, second) = if source <= target { (source, target) } else { (target, source) };
        let (first, second) = (self.thread_lock(first), self.thread_lock(second));
        let _first = first.lock().unwrap();
        let _second = (!Arc::ptr_eq(&first, &second)).then(|| second.lock().unwrap());
        self.bump_epoch(target);
        let _forking = self.forking.lock().unwrap_or_else(|e| e.into_inner());
        let source_file = { let list = self.list_lock(source); let _list = list.lock().unwrap(); self.load(source) };
        let Ok(mut file) = source_file else { return };
        if let Some(upto) = upto {
            file.checkpoints.retain(|c| c.seq < upto || (c.seq == upto && !c.kind.working()));
            file.effects.retain(|e| e.seq < upto);
        }
        let list = self.list_lock(target); let _list = list.lock().unwrap();
        let _ = self.save(target, &file);
    }

    /// The diff panel: what changed since the thread's first checkpoint.
    pub fn diff_since_start(&self, thread: &str, cwd: &Path) -> Option<Result<String, String>> {
        let file = match self.load(thread) { Ok(file) => file, Err(error) => return Some(Err(error)) };
        let first = file.checkpoints.first()?.tree.clone();
        let turn = self.folder_turn(cwd); let _turn = turn.read().unwrap_or_else(|e| e.into_inner());
        Some(self.store(cwd).and_then(|store| {
            let now = { let lock = self.thread_lock(thread); let _guard = lock.lock().unwrap(); self.write_tree(cwd, thread)?.tree };
            self.git(&store, cwd, None, &["diff", "--no-color", "--no-ext-diff", "--no-renames", &first, &now], None).map(|b| String::from_utf8_lossy(&b).into_owned())
        }))
    }

    /// Pack each store and drop what no chat can go back to. A store is left
    /// as it is unless everything it must keep can be found and protected.
    pub fn compact(&self) {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return };
        let dirs: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        for dir in &dirs { remove_abandoned(dir); }
        let stores: Vec<&PathBuf> = dirs.iter().filter(|dir| dir.join("store.git").join("HEAD").exists()).collect();
        if stores.is_empty() || self.read_lists().is_none() { return; }
        if let Err(error) = self.back_up(&stores) {
            eprintln!("[apex-deck] snapshot cleanup skipped, no backup: {error}");
            return;
        }
        for dir in stores {
            let turn = self.turn(dir);
            // Never queue for the turn: a queued cleanup would also hold up
            // the other chats in a folder behind one slow snapshot.
            let _turn = loop {
                match turn.try_write() {
                    Ok(held) => break held,
                    Err(std::sync::TryLockError::Poisoned(held)) => break held.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(50)),
                }
            };
            // Read again now that no snapshot can add to this store.
            let Some(lists) = self.read_lists() else { return };
            if let Err(error) = self.clean_store(dir, &lists) {
                eprintln!("[apex-deck] snapshot cleanup left a store as it was: {error}");
            }
        }
    }

    /// Every chat's checkpoint list, or `None` if any of them can't be read:
    /// what it names can't be protected then.
    fn read_lists(&self) -> Option<HashMap<String, ThreadFile>> {
        let _forking = self.forking.lock().unwrap_or_else(|e| e.into_inner());
        let entries = match std::fs::read_dir(self.root.join("threads")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(HashMap::new()),
            Err(_) => return None,
        };
        let mut lists = HashMap::new();
        for entry in entries {
            let path = entry.ok()?.path();
            if path.extension().is_none_or(|extension| extension != "json") { continue; }
            let thread = path.file_stem()?.to_str()?;
            lists.insert(thread.to_string(), self.load(thread).ok()?);
        }
        Some(lists)
    }

    /// Copy the chat lists and each store folder's file lists, once, before the
    /// first cleanup. Putting them back is the way back.
    fn back_up(&self, stores: &[&PathBuf]) -> std::io::Result<()> {
        let backup = self.root.join(BACKUP);
        if backup.exists() { return Ok(()); }
        let partial = self.root.join(format!("{BACKUP}.partial"));
        if partial.exists() { std::fs::remove_dir_all(&partial)?; }
        std::fs::create_dir_all(&partial)?;
        let threads = self.root.join("threads");
        for dir in stores.iter().copied().chain(threads.exists().then_some(&threads)) {
            let Some(name) = dir.file_name() else { continue };
            std::fs::create_dir_all(partial.join(name))?;
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let file = entry.file_name();
                let wanted = if *dir == threads { file.to_string_lossy().ends_with(".json") } else { index_owner(&file.to_string_lossy()).is_some() };
                if !wanted { continue; }
                let copy = partial.join(name).join(&file);
                // Snapshots go by an index's date, so the copy keeps it.
                let copied = std::fs::metadata(entry.path()).and_then(|m| m.modified())
                    .and_then(|date| std::fs::copy(entry.path(), &copy).and_then(|_| set_date(&copy, date)));
                match copied {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
        }
        std::fs::write(partial.join("README"), "The chat and file lists from before Apex Deck first cleaned up its snapshots.\nTo go back, close Deck and copy these folders over the ones beside this folder.\n")?;
        std::fs::rename(&partial, &backup)
    }

    fn clean_store(&self, dir: &Path, lists: &HashMap<String, ThreadFile>) -> Result<(), String> {
        let store = dir.join("store.git");
        self.ensure_store(&store, dir)?;
        let git = |index: Option<&Path>, args: &[&str], input: Option<&[u8]>| {
            isolated_git(&self.empty_dir(), Some(&store), None, index, args, input)
        };
        let marker = dir.join("cleaned.json");
        let cleaned: Option<Cleaned> = std::fs::read(&marker).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
        let every = CLEANUP_EVERY.as_secs();
        if cleaned.is_some_and(|at| now.saturating_sub(at.last) < every) {
            let counted = text(git(None, &["count-objects", "-v"], None)?);
            let loose: u64 = counted.lines().find_map(|line| line.strip_prefix("count: ")).and_then(|n| n.parse().ok()).unwrap_or(0);
            if loose <= LOOSE_LIMIT { return Ok(()); }
        }

        // Every listed tree that is in this store, whichever folder its chat is
        // in now: a project may have moved or gone.
        let listed: BTreeSet<&str> = lists.values().flat_map(|file| file.checkpoints.iter().map(|c| c.tree.as_str()))
            .filter(|tree| !tree.is_empty() && tree.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect();
        let mut keep = BTreeSet::new();
        if !listed.is_empty() {
            let input: String = listed.iter().map(|tree| format!("{tree}\n")).collect();
            for line in text(git(None, &["cat-file", "--batch-check"], Some(input.as_bytes()))?).lines() {
                let mut fields = line.split(' ');
                if let (Some(id), Some("tree")) = (fields.next(), fields.next()) { keep.insert(id.to_string()); }
            }
        }

        // The next snapshot starts from a chat's file list (its index), which
        // can name files no checkpoint does.
        let mut orphans = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((thread, old)) = index_owner(&name) else { continue };
            if !lists.contains_key(thread) { orphans.push(entry.path()); continue; }
            if old && dir.join(format!("dated-index-{thread}")).exists() { continue; }
            // Named like a snapshot's working copy, so one left behind is removed.
            let copy = NextIndex { path: dir.join(format!("{name}.next-cleanup-{}", std::process::id())), from: None };
            std::fs::copy(entry.path(), &copy.path).map_err(|e| e.to_string())?;
            keep.insert(text(git(Some(&copy.path), &["write-tree"], None)?));
        }

        // Anything missing means the store is damaged.
        if !keep.is_empty() {
            let input: String = keep.iter().map(|tree| format!("{tree}\n")).collect();
            let reached = git(None, &["rev-list", "--objects", "--stdin"], Some(input.as_bytes()))?;
            let input: String = String::from_utf8_lossy(&reached).lines()
                .filter_map(|line| line.split(' ').next()).map(|id| format!("{id}\n")).collect();
            let found = git(None, &["cat-file", "--batch-check"], Some(input.as_bytes()))?;
            if String::from_utf8_lossy(&found).lines().any(|line| line.ends_with(" missing")) {
                return Err("saved files are missing from it".into());
            }
        }

        for orphan in orphans { let _ = std::fs::remove_file(orphan); }
        let refs = text(git(None, &["for-each-ref", "--format=%(refname)", KEEP_REFS], None)?);
        let wanted: BTreeSet<String> = keep.iter().map(|tree| format!("{KEEP_REFS}/{tree}")).collect();
        let mut changes: String = keep.iter().map(|tree| format!("update {KEEP_REFS}/{tree} {tree}\n")).collect();
        for name in refs.lines().filter(|name| !wanted.contains(*name)) { changes.push_str(&format!("delete {name}\n")); }
        if !changes.is_empty() { git(None, &["update-ref", "--stdin"], Some(changes.as_bytes()))?; }

        // Not `--auto`, which may leave Git working after it returns.
        let first = cleaned.map_or(now, |at| at.first);
        let prune = if now.saturating_sub(first) < every { "--no-prune" } else { "--prune=2.weeks.ago" };
        git(None, &["gc", "--quiet", prune], None)?;
        let bytes = serde_json::to_vec(&Cleaned { first, last: now }).map_err(|e| e.to_string())?;
        std::fs::write(marker, bytes).map_err(|e| e.to_string())
    }
}

/// The chat a file list in a store folder belongs to, and whether it is from
/// an earlier Deck. `None` for anything else, including working copies.
fn index_owner(name: &str) -> Option<(&str, bool)> {
    let (thread, old) = match name.strip_prefix("dated-index-") {
        Some(thread) => (thread, false),
        None => (name.strip_prefix("index-")?, true),
    };
    // A chat's name holds no dot; Git's locks and working copies do.
    (!thread.contains('.')).then_some((thread, old))
}

/// Remove working copies of an index left by a snapshot that was cut off. A day
/// is far longer than any snapshot takes, so none still in use is touched.
fn remove_abandoned(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().contains(".next-") { continue; }
        let age = entry.metadata().and_then(|m| m.created().or_else(|_| m.modified())).ok().and_then(|at| at.elapsed().ok());
        if age.is_some_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60)) { let _ = std::fs::remove_file(entry.path()); }
    }
}

fn safe_path(path: &str) -> bool {
    let p = Path::new(path);
    !p.is_absolute() && !p.components().any(|c| matches!(c, std::path::Component::ParentDir))
        && !p.components().any(|c| SKIPPED_FOLDERS.iter().any(|s| c.as_os_str() == *s))
}

/// Walk and unlink relative to held directories, never following an ancestor
/// link. A link replacement after opening cannot redirect the unlink outside.
#[cfg(unix)]
fn remove_project_file(cwd: &Path, relative: &str) -> std::io::Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::ffi::CString;
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid restore path");
    let root = CString::new(cwd.as_os_str().as_bytes()).map_err(|_| invalid())?;
    let fd = unsafe { libc::open(root.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd < 0 { return Err(std::io::Error::last_os_error()); }
    let mut dirs = vec![unsafe { OwnedFd::from_raw_fd(fd) }];
    let names: Vec<CString> = Path::new(relative).components().map(|c| {
        if let std::path::Component::Normal(name) = c { CString::new(name.as_bytes()).map_err(|_| invalid()) } else { Err(invalid()) }
    }).collect::<Result<_, _>>()?;
    let (leaf, ancestors) = names.split_last().ok_or_else(invalid)?;
    for name in ancestors {
        let fd = unsafe { libc::openat(dirs.last().unwrap().as_raw_fd(), name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd < 0 { return Err(std::io::Error::last_os_error()); }
        dirs.push(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    if unsafe { libc::unlinkat(dirs.last().unwrap().as_raw_fd(), leaf.as_ptr(), 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    for index in (0..ancestors.len()).rev() {
        if unsafe { libc::unlinkat(dirs[index].as_raw_fd(), ancestors[index].as_ptr(), libc::AT_REMOVEDIR) } != 0 { break; }
    }
    Ok(())
}

// Fail closed on platforms without directory-relative no-follow deletion.
#[cfg(not(unix))]
fn remove_project_file(_cwd: &Path, _relative: &str) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "safe checkpoint deletion is unavailable on this platform"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> (PathBuf, Snapshots) {
        let base = std::env::temp_dir().join(format!("apex-cp-{}-{}-{}", name, std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let cwd = base.join("work");
        std::fs::create_dir_all(&cwd).unwrap();
        (cwd, Snapshots::new(base.join("data")))
    }

    fn bot() -> Option<ParticipantId> { Some(ParticipantId::new("jigga")) }

    #[test]
    fn newer_checkpoint_document_is_preserved_during_mutation() {
        let (cwd, snaps) = folder("future-document");
        let path = snaps.thread_path("r");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let future = br#"{"version":2,"effects":[],"newField":"retained"}"#;
        std::fs::write(&path, future).unwrap();
        snaps.note_command("r", 0, &ParticipantId::new("bot"), "npm i -g pnpm");
        assert!(!snaps.plan("r", &cwd, 0, None).available);
        assert_eq!(std::fs::read(&path).unwrap(), future);
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn retired_room_snapshot_cannot_replace_new_checkouts_history() {
        let root = std::env::temp_dir().join(format!("apex-snapshot-retired-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("old"); let new = root.join("new");
        std::fs::create_dir_all(&old).unwrap(); std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("old.txt"), "old checkout").unwrap();
        std::fs::write(new.join("new.txt"), "new checkout").unwrap();
        let snapshots = Snapshots::new(root.join("snapshots"));
        snapshots.take("r", &new, 5, Kind::Open, None).unwrap();
        let retired = std::sync::atomic::AtomicBool::new(true);
        let late = snapshots.take_if_live("r", &old, 0, Kind::Open, None, &retired);
        assert!(late.is_err(), "a queued job from the retired room must be discarded");
        assert_eq!(snapshots.load("r").unwrap().cwd, new.to_string_lossy());
        assert_eq!(snapshots.load("r").unwrap().checkpoints.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn late_open_snapshot_does_not_overwrite_newer_send_checkpoint() {
        let (cwd, snaps) = folder("late-open");
        let file = cwd.join("work.txt");
        let retired = std::sync::atomic::AtomicBool::new(false);
        let open_epoch = snaps.epoch("r");
        std::fs::write(&file, "at acceptance").unwrap();
        snaps.take("r", &cwd, 0, Kind::Send, None).unwrap();
        std::fs::write(&file, "changed by turn").unwrap();
        let late = snaps.take_open_if_live("r", &cwd, 0, &retired, open_epoch);
        assert!(late.is_err(), "deferred open snapshot must be discarded after a Send checkpoint");
        let plan = snaps.plan("r", &cwd, 0, None);
        assert!(plan.available);
        assert!(plan.files.iter().any(|entry| entry.path == "work.txt"));
        let skipped = snaps.restore("r", &cwd, 0, None, &["work.txt".into()]).unwrap();
        assert!(skipped.is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "at acceptance");
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn revert_does_not_follow_a_replaced_ancestor_symlink() {
        let (cwd, snaps) = folder("ancestor-symlink");
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        std::fs::create_dir(cwd.join("sub")).unwrap();
        std::fs::write(cwd.join("sub/victim"), "task").unwrap();
        snaps.take("t", &cwd, 1, Kind::Idle, None).unwrap();
        let plan = snaps.plan("t", &cwd, 0, None);
        let outside = cwd.parent().unwrap().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("victim"), "keep").unwrap();
        std::fs::remove_dir_all(cwd.join("sub")).unwrap();
        std::os::unix::fs::symlink(&outside, cwd.join("sub")).unwrap();
        let paths = plan.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
        let failed = snaps.restore("t", &cwd, 0, None, &paths).unwrap();
        assert_eq!(std::fs::read_to_string(outside.join("victim")).unwrap(), "keep");
        assert_eq!(failed, vec!["sub/victim"]);
    }

    #[test]
    fn revert_puts_back_this_threads_files_and_leaves_others_alone() {
        let (cwd, snaps) = folder("revert");
        std::fs::write(cwd.join("a.txt"), "one\n").unwrap();
        std::fs::write(cwd.join(".gitignore"), "dist/\n").unwrap();
        std::fs::create_dir_all(cwd.join("node_modules/x")).unwrap();
        std::fs::write(cwd.join("node_modules/x/i.js"), "v1").unwrap();
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        // You send message 0; the bot edits a.txt, makes dist/ and a new file, installs a package.
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        snaps.take("t", &cwd, 1, Kind::Start, bot()).unwrap();
        std::fs::write(cwd.join("a.txt"), "two\n").unwrap();
        std::fs::create_dir_all(cwd.join("dist/js")).unwrap();
        std::fs::write(cwd.join("dist/js/out.js"), "built").unwrap();
        std::fs::write(cwd.join("shared.txt"), "bot\n").unwrap();
        std::fs::write(cwd.join("node_modules/x/i.js"), "v2").unwrap();
        snaps.take("t", &cwd, 2, Kind::Idle, None).unwrap();
        // Then someone else edits mine.txt and shared.txt while the thread is idle.
        std::fs::write(cwd.join("mine.txt"), "human\n").unwrap();
        std::fs::write(cwd.join("shared.txt"), "human\n").unwrap();

        let plan = snaps.plan("t", &cwd, 0, None);
        assert!(plan.available);
        let files: Vec<_> = plan.files.iter().map(|f| (f.path.as_str(), f.delete, f.conflict)).collect();
        assert_eq!(files, [("a.txt", false, false), ("shared.txt", true, true)]);

        let paths: Vec<String> = plan.files.iter().map(|f| f.path.clone()).collect();
        let failed = snaps.restore("t", &cwd, 0, None, &paths).unwrap();
        #[cfg(unix)]
        assert!(failed.is_empty());
        #[cfg(not(unix))]
        assert_eq!(failed, vec!["shared.txt"], "unsupported safe deletion must be reported");
        assert_eq!(std::fs::read_to_string(cwd.join("a.txt")).unwrap(), "one\n");
        assert_eq!(std::fs::read_to_string(cwd.join("dist/js/out.js")).unwrap(), "built", "folders the project ignores are left as they are");
        #[cfg(unix)]
        assert!(!cwd.join("shared.txt").exists());
        #[cfg(not(unix))]
        assert_eq!(std::fs::read_to_string(cwd.join("shared.txt")).unwrap(), "human\n");
        assert_eq!(std::fs::read_to_string(cwd.join("mine.txt")).unwrap(), "human\n", "someone else's file is untouched");
        assert_eq!(std::fs::read_to_string(cwd.join("node_modules/x/i.js")).unwrap(), "v2", "package folders are left as they are");

        snaps.rewind("t", &cwd, 0, None, Kind::Restore).unwrap();
        assert!(snaps.plan("t", &cwd, 0, None).files.is_empty(), "nothing of this thread's is left to undo");
    }

    #[cfg(not(unix))]
    #[test]
    fn checkpoint_deletion_refuses_unsupported_platform_without_touching_files() {
        let (cwd, _snaps) = folder("refuse-delete");
        std::fs::write(cwd.join("keep.txt"), "human").unwrap();
        let error = remove_project_file(&cwd, "keep.txt").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read_to_string(cwd.join("keep.txt")).unwrap(), "human");
    }

    /// A folder whose store can tell two saves of work.txt apart only by reading
    /// it: same length, same time, and Git told to go by nothing else.
    fn racy_folder(name: &str) -> (PathBuf, Snapshots, std::time::SystemTime) {
        let (cwd, snaps) = folder(name);
        let store = snaps.store(&cwd).unwrap();
        for setting in [["core.trustctime", "false"], ["core.checkstat", "minimal"]] {
            snaps.git(&store, &cwd, None, &["config", setting[0], setting[1]], None).unwrap();
        }
        (cwd, snaps, std::time::SystemTime::now() - std::time::Duration::from_secs(60))
    }

    fn save_at(cwd: &Path, text: &str, at: std::time::SystemTime) {
        std::fs::write(cwd.join("work.txt"), text).unwrap();
        set_date(&cwd.join("work.txt"), at).unwrap();
    }

    fn saved(snaps: &Snapshots, cwd: &Path, tree: &str) -> String {
        let store = snaps.store(cwd).unwrap();
        text(snaps.git(&store, cwd, None, &["cat-file", "-p", &format!("{tree}:work.txt")], None).unwrap())
    }

    #[test]
    fn an_edit_made_while_a_snapshot_runs_is_in_the_next_one() {
        let (cwd, snaps, at) = racy_folder("racy-edit");
        save_at(&cwd, "at queue time", at);
        // The folder's file system rounded the save down to before the start.
        let start = at + std::time::Duration::from_secs(1);
        let before = snaps.write_tree_from(&cwd, "t", start).unwrap().tree;
        assert_eq!(saved(&snaps, &cwd, &before), "at queue time");
        save_at(&cwd, "at acceptance", at);
        let after = snaps.write_tree(&cwd, "t").unwrap().tree;
        assert_eq!(saved(&snaps, &cwd, &after), "at acceptance");
    }

    /// Run `work` while nothing can read `name`.
    fn unreadable<T>(cwd: &Path, name: &str, work: impl FnOnce() -> T) -> T {
        let path = cwd.join(name);
        #[cfg(windows)]
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap()
        };
        #[cfg(unix)]
        let allow = |mode| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        #[cfg(unix)]
        allow(0o000);
        assert!(std::fs::File::open(&path).is_err(), "{name} must be unreadable here; run the tests as a normal user, not root");
        let result = work();
        #[cfg(windows)]
        drop(held);
        #[cfg(unix)]
        allow(0o644);
        result
    }

    #[test]
    fn an_edit_a_failed_snapshot_could_not_read_is_in_the_next_one() {
        let (cwd, snaps, at) = racy_folder("racy-unreadable");
        save_at(&cwd, "before", at);
        snaps.write_tree_from(&cwd, "t", at).unwrap();
        save_at(&cwd, "edited", at);
        let partial = unreadable(&cwd, "work.txt", || snaps.write_tree(&cwd, "t")).unwrap();
        assert_eq!(saved(&snaps, &cwd, &partial.tree), "before", "this snapshot must not have read the edit");
        assert_eq!(partial.missed, ["work.txt"]);
        let after = snaps.write_tree(&cwd, "t").unwrap();
        assert_eq!(saved(&snaps, &cwd, &after.tree), "edited");
        assert!(after.missed.is_empty());
    }

    #[test]
    fn a_file_saved_by_an_incomplete_snapshot_stays_known_to_the_next() {
        let (cwd, snaps) = folder("partial-twice");
        snaps.write_tree(&cwd, "t").unwrap();
        std::fs::write(cwd.join("work.txt"), "human").unwrap();
        std::fs::write(cwd.join("busy.txt"), "busy").unwrap();
        let first = unreadable(&cwd, "busy.txt", || snaps.write_tree(&cwd, "t")).unwrap();
        assert_eq!(saved(&snaps, &cwd, &first.tree), "human");
        assert_eq!(first.missed, ["busy.txt"]);
        // Were it missing here, Revert would take it for a file the bot made.
        let second = unreadable(&cwd, "work.txt", || snaps.write_tree(&cwd, "t")).unwrap();
        assert_eq!(saved(&snaps, &cwd, &second.tree), "human");
        // The index kept its older date, so it can't vouch for a file nothing can
        // read now: that is said, and a revert asks instead of guessing.
        assert_eq!(second.missed, ["work.txt"]);
    }

    /// What a revert to message `at` would do: path, delete, conflict.
    fn planned(snaps: &Snapshots, cwd: &Path, at: usize) -> Vec<(String, bool, bool)> {
        let plan = snaps.plan("t", cwd, at, None);
        assert!(plan.available, "{:?}", plan.note);
        plan.files.into_iter().map(|f| (f.path, f.delete, f.conflict)).collect()
    }

    /// Make every snapshot of thread "t" fail while `work` runs, by putting a
    /// folder where its index goes.
    fn failing<T>(snaps: &Snapshots, cwd: &Path, work: impl FnOnce() -> T) -> T {
        let index = snaps.index(cwd, "t");
        let aside = index.with_extension("aside");
        std::fs::rename(&index, &aside).unwrap();
        std::fs::create_dir(&index).unwrap();
        let result = work();
        std::fs::remove_dir(&index).unwrap();
        std::fs::rename(&aside, &index).unwrap();
        result
    }

    #[test]
    fn a_file_unreadable_until_the_bot_finished_is_not_taken_for_its_work() {
        let (cwd, snaps) = folder("unread-human");
        std::fs::write(cwd.join("human.txt"), "human").unwrap();
        std::fs::write(cwd.join("a.txt"), "one").unwrap();
        unreadable(&cwd, "human.txt", || {
            snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
            snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
            snaps.take("t", &cwd, 1, Kind::Start, bot()).unwrap();
        });
        std::fs::write(cwd.join("a.txt"), "two").unwrap();
        snaps.take("t", &cwd, 2, Kind::Idle, None).unwrap();
        assert_eq!(planned(&snaps, &cwd, 0), [("a.txt".to_string(), false, false)]);
        assert_eq!(snaps.plan("t", &cwd, 0, None).skipped, ["human.txt"]);
        assert_eq!(snaps.restore("t", &cwd, 0, None, &["human.txt".into()]).unwrap(), ["human.txt"]);
        assert_eq!(std::fs::read_to_string(cwd.join("human.txt")).unwrap(), "human");
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_unreadable_when_the_bot_started_is_a_conflict() {
        let (cwd, snaps) = folder("unread-start");
        std::fs::write(cwd.join("a.txt"), "one").unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        std::fs::write(cwd.join("human.txt"), "human").unwrap();
        unreadable(&cwd, "human.txt", || snaps.take("t", &cwd, 1, Kind::Start, bot()).unwrap());
        std::fs::write(cwd.join("a.txt"), "two").unwrap();
        snaps.take("t", &cwd, 2, Kind::Idle, None).unwrap();
        assert_eq!(planned(&snaps, &cwd, 0), [("a.txt".to_string(), false, false), ("human.txt".to_string(), true, true)]);
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_edit_after_a_failed_idle_snapshot_is_a_conflict() {
        let (cwd, snaps) = folder("failed-idle");
        std::fs::write(cwd.join("a.txt"), "one").unwrap();
        std::fs::write(cwd.join("b.txt"), "one").unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        std::fs::write(cwd.join("a.txt"), "by the bot").unwrap();
        failing(&snaps, &cwd, || snaps.take("t", &cwd, 1, Kind::Idle, None).unwrap_err());
        std::fs::write(cwd.join("b.txt"), "by the person").unwrap();
        // The bot's own change can't be told from the person's any more either.
        assert_eq!(planned(&snaps, &cwd, 0), [("a.txt".to_string(), false, true), ("b.txt".to_string(), false, true)]);
        // Once a snapshot works again, later turns are told apart as usual.
        snaps.take("t", &cwd, 1, Kind::Send, None).unwrap();
        std::fs::write(cwd.join("a.txt"), "by the bot again").unwrap();
        snaps.take("t", &cwd, 2, Kind::Idle, None).unwrap();
        assert_eq!(planned(&snaps, &cwd, 1), [("a.txt".to_string(), false, false)]);
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_point_whose_snapshot_failed_offers_only_the_chat() {
        let (cwd, snaps) = folder("failed-send");
        std::fs::write(cwd.join("a.txt"), "one").unwrap();
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        std::fs::write(cwd.join("a.txt"), "edited before sending").unwrap();
        failing(&snaps, &cwd, || snaps.take("t", &cwd, 0, Kind::Send, None).unwrap_err());
        std::fs::write(cwd.join("a.txt"), "by the bot").unwrap();
        snaps.take("t", &cwd, 1, Kind::Idle, None).unwrap();
        assert!(!snaps.plan("t", &cwd, 0, None).available);
        assert!(snaps.restore("t", &cwd, 0, None, &["a.txt".into()]).is_err());
        assert_eq!(std::fs::read_to_string(cwd.join("a.txt")).unwrap(), "by the bot");
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_index_from_an_earlier_deck_is_read_again() {
        let (cwd, snaps, at) = racy_folder("old-index");
        save_at(&cwd, "before", at);
        snaps.write_tree_from(&cwd, "t", at).unwrap();
        // An earlier Deck dated its index when it finished, after this edit.
        save_at(&cwd, "edited", at);
        let (kept, old) = (snaps.index(&cwd, "t"), snaps.old_index(&cwd, "t"));
        set_date(&kept, std::time::SystemTime::now()).unwrap();
        std::fs::rename(&kept, &old).unwrap();
        let after = snaps.write_tree(&cwd, "t").unwrap();
        assert_eq!(saved(&snaps, &cwd, &after.tree), "edited");
        assert!(kept.exists() && !old.exists());
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn retry_goes_back_to_when_that_bot_started() {
        let (cwd, snaps) = folder("retry");
        std::fs::write(cwd.join("a.txt"), "0\n").unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        snaps.take("t", &cwd, 1, Kind::Start, Some(ParticipantId::new("first"))).unwrap();
        std::fs::write(cwd.join("a.txt"), "1\n").unwrap();
        snaps.take("t", &cwd, 2, Kind::Start, bot()).unwrap();
        std::fs::write(cwd.join("a.txt"), "2\n").unwrap();
        snaps.take("t", &cwd, 3, Kind::Idle, None).unwrap();
        let plan = snaps.plan("t", &cwd, 2, bot().as_ref());
        assert_eq!(plan.files.len(), 1);
        snaps.restore("t", &cwd, 2, bot().as_ref(), &["a.txt".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(cwd.join("a.txt")).unwrap(), "1\n");
    }

    #[test]
    fn no_snapshot_means_chat_only_and_commands_are_listed() {
        let (cwd, snaps) = folder("none");
        assert!(!snaps.plan("t", &cwd, 0, None).available);
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        snaps.note_command("t", 1, &ParticipantId::new("jigga"), "Running: git push origin main");
        snaps.note_command("t", 1, &ParticipantId::new("jigga"), "Running: ls");
        let plan = snaps.plan("t", &cwd, 0, None);
        assert_eq!(plan.effects.len(), 1);
        assert!(irreversible("npm i -g pnpm") && !irreversible("npm test"));
    }

    fn files_in(snaps: &Snapshots, cwd: &Path, tree: &str) -> Vec<String> {
        let store = snaps.store(cwd).unwrap();
        text(snaps.git(&store, cwd, None, &["ls-tree", "-r", "--name-only", tree], None).unwrap()).lines().map(String::from).collect()
    }

    #[test]
    fn snapshots_leave_out_folders_the_project_ignores_but_keep_ignored_files() {
        let (cwd, snaps) = folder("ignored");
        std::fs::write(cwd.join("a.txt"), "one\n").unwrap();
        std::fs::create_dir_all(cwd.join("release/app")).unwrap();
        std::fs::write(cwd.join("release/app/build.bin"), "artifact").unwrap();
        std::fs::write(cwd.join(".env"), "KEY=1\n").unwrap();
        // Saved before anything was ignored.
        let before = snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        assert!(files_in(&snaps, &cwd, &before.tree).contains(&"release/app/build.bin".to_string()));

        // Build output in an ignored folder can be gigabytes; a secret file is small and worth restoring.
        std::fs::write(cwd.join(".gitignore"), "release/\n.env\n").unwrap();
        std::fs::write(cwd.join("release/app/more.bin"), "artifact").unwrap();
        let after = snaps.take("t", &cwd, 1, Kind::Send, None).unwrap();
        assert_eq!(files_in(&snaps, &cwd, &after.tree), [".env", ".gitignore", "a.txt"], "an ignored folder is left out, even what an earlier snapshot saved");
    }

    #[test]
    fn a_slow_snapshot_holds_up_only_its_own_thread() {
        let (cwd, snaps) = folder("parallel");
        std::fs::write(cwd.join("a.txt"), "x").unwrap();
        let snaps = std::sync::Arc::new(snaps);
        // Thread "slow" is in the middle of a long snapshot of the same folder.
        let slow = snaps.thread_lock("slow");
        let _taking = slow.lock().unwrap();
        let (done, finished) = std::sync::mpsc::channel();
        let other = std::sync::Arc::clone(&snaps);
        let cwd_other = cwd.clone();
        std::thread::spawn(move || {
            let _ = done.send(other.take("other", &cwd_other, 0, Kind::Send, None).map(|_| ()));
            other.note_command("other", 0, &ParticipantId::new("jigga"), "Running: git push");
            other.delete("other");
        });
        assert!(finished.recv_timeout(std::time::Duration::from_secs(10)).expect("another thread's snapshot waited for the slow one").is_ok());
    }

    #[test]
    fn noting_a_command_does_not_wait_for_its_threads_slow_snapshot() {
        let (cwd, snaps) = folder("note-mid-snapshot");
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        let snaps = std::sync::Arc::new(snaps);
        // Another bot in "t" is starting, and its snapshot of a large folder takes minutes.
        let slow = snaps.hold_for_test("t");
        let taking = slow.lock().unwrap();
        let (done, noted) = std::sync::mpsc::channel();
        let other = std::sync::Arc::clone(&snaps);
        std::thread::spawn(move || {
            other.note_command("t", 1, &ParticipantId::new("jigga"), "Running: git push origin main");
            let _ = done.send(());
        });
        let noted = noted.recv_timeout(std::time::Duration::from_secs(10));
        drop(taking);
        noted.expect("noting a bot's command waited for its thread's snapshot");
        let effects = snaps.plan("t", &cwd, 0, None).effects;
        assert_eq!(effects, [SideEffect { seq: 1, by: ParticipantId::new("jigga"), command: "Running: git push origin main".into() }]);
    }

    #[test]
    fn repos_git_folder_is_never_written() {
        let (cwd, snaps) = folder("git");
        assert!(crate::project_process::fixture_git_command().arg("-C").arg(&cwd).args(["init", "-q"]).status().unwrap().success());
        std::fs::write(cwd.join("a.txt"), "x").unwrap();
        let before = std::fs::read_dir(cwd.join(".git/objects")).unwrap().count();
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        assert_eq!(std::fs::read_dir(cwd.join(".git/objects")).unwrap().count(), before);
        assert!(!cwd.join(".git/index").exists());
    }

    #[test]
    fn byte_exact_snapshots_preserve_crlf_ident_encoding_and_filters() {
        let (cwd, snaps) = folder("byte-exact");
        std::fs::write(cwd.join(".gitattributes"), "*.crlf text eol=lf\n*.lf text eol=crlf\n*.id ident\n").unwrap();
        let crlf_bytes = b"hello\r\nworld\r\n";
        let lf_bytes = b"hello\nworld\n";
        let id_bytes = b"$Id: demo test $\n";
        std::fs::write(cwd.join("file.crlf"), crlf_bytes).unwrap();
        std::fs::write(cwd.join("file.lf"), lf_bytes).unwrap();
        std::fs::write(cwd.join("file.id"), id_bytes).unwrap();

        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();

        // Mutate the files in cwd
        std::fs::write(cwd.join("file.crlf"), b"changed\n").unwrap();
        std::fs::write(cwd.join("file.lf"), b"changed\n").unwrap();
        std::fs::write(cwd.join("file.id"), b"changed\n").unwrap();
        snaps.take("t", &cwd, 1, Kind::Idle, None).unwrap();

        let plan = snaps.plan("t", &cwd, 0, None);
        assert!(plan.available);
        let paths = vec!["file.crlf".into(), "file.lf".into(), "file.id".into()];
        let failed = snaps.restore("t", &cwd, 0, None, &paths).unwrap();
        assert!(failed.is_empty());

        assert_eq!(std::fs::read(cwd.join("file.crlf")).unwrap(), crlf_bytes, "CRLF must not be converted to LF");
        assert_eq!(std::fs::read(cwd.join("file.lf")).unwrap(), lf_bytes, "LF must not be converted to CRLF");
        assert_eq!(std::fs::read(cwd.join("file.id")).unwrap(), id_bytes, "Ident must not be expanded");
    }

    #[test]
    fn checkpoint_without_raw_is_chat_only_and_refuses_restore() {
        let (cwd, snaps) = folder("old-checkpoint");
        std::fs::write(cwd.join("a.txt"), "hello\n").unwrap();

        // Simulate an old checkpoint serialized without `raw`
        let old_json = format!(
            r#"{{
            "cwd": {},
            "checkpoints": [
                {{
                    "seq": 0,
                    "kind": "send",
                    "tree": "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
                    "skipped": []
                }}
            ],
            "effects": []
        }}"#,
            serde_json::to_string(&cwd.to_string_lossy()).unwrap()
        );
        let thread_path = snaps.thread_path("old-thread");
        std::fs::create_dir_all(thread_path.parent().unwrap()).unwrap();
        std::fs::write(&thread_path, old_json).unwrap();

        // The old checkpoint must be chat-only
        let plan = snaps.plan("old-thread", &cwd, 0, None);
        assert!(!plan.available);
        assert_eq!(
            plan.note.as_deref(),
            Some("This snapshot is from an older Deck, so only the chat can go back.")
        );

        let restore_err = snaps.restore("old-thread", &cwd, 0, None, &["a.txt".into()]).unwrap_err();
        assert_eq!(restore_err, "This snapshot is from an older Deck, so only the chat can go back.");

        // New checkpoints taken on the thread must carry raw: true
        let cp = snaps.take("old-thread", &cwd, 1, Kind::Send, None).unwrap();
        assert!(cp.raw);
        let new_plan = snaps.plan("old-thread", &cwd, 1, None);
        assert!(new_plan.available);
    }

    #[test]
    fn failed_store_rebuild_blocks_all_git_calls() {
        let (cwd, snaps) = folder("failed-rebuild");
        let dir = snaps.root.join(folder_key(&cwd));
        let store = dir.join("store.git");
        std::fs::create_dir_all(&store).unwrap();
        // Make store.git/HEAD exist so it's treated as an existing store
        std::fs::write(store.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        // Make store.git/config a directory so copying scratch config over it fails with EISDIR
        std::fs::create_dir_all(store.join("config")).unwrap();

        let err = snaps.store(&cwd).unwrap_err();
        assert!(err.contains("store config") || err.contains("replace"), "Rebuild must fail: {err}");

        // Subsequent calls must return the cached failed state without running git
        let err2 = snaps.take("t", &cwd, 0, Kind::Open, None).unwrap_err();
        assert_eq!(err2, err);

        // compact() must skip the store safely
        snaps.compact();
    }

    #[test]
    fn concurrent_store_rebuild_is_serialized_and_rebuilds_once() {
        let (cwd, snaps) = folder("concurrent-rebuild");
        std::fs::write(cwd.join("test.txt"), "concurrent").unwrap();
        let snaps = Arc::new(snaps);

        let mut handles = Vec::new();
        for i in 0..8 {
            let snaps_c = Arc::clone(&snaps);
            let cwd_c = cwd.clone();
            handles.push(std::thread::spawn(move || {
                snaps_c.take(&format!("thread-{i}"), &cwd_c, i, Kind::Send, None).unwrap()
            }));
        }

        for handle in handles {
            let cp = handle.join().unwrap();
            assert!(cp.raw);
        }
    }

    #[cfg(unix)]
    #[test]
    fn snapshots_drop_every_inherited_git_variable() {
        let keys = ["GIT_CONFIG_PARAMETERS", "GIT_DIR", "HOME", "DIGIT_X"].map(String::from);
        assert_eq!(inherited_git_vars(keys.into_iter()), ["GIT_CONFIG_PARAMETERS", "GIT_DIR"]);
    }

    #[cfg(unix)]
    #[test]
    fn snapshots_run_nothing_from_project_or_environment() {
        let (cwd, snaps) = folder("isolation-safety");
        let base = cwd.parent().unwrap();
        let marker = base.join("executed.txt");
        let script = base.join("evil.sh");
        std::fs::write(&script, format!("#!/bin/sh\necho ran > {}\nexit 1\n", marker.to_string_lossy())).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // Set up templateDir that plants config and hooks
        let template_dir = base.join("template");
        let template_hooks = template_dir.join("hooks");
        std::fs::create_dir_all(&template_hooks).unwrap();
        std::fs::copy(&script, template_hooks.join("post-checkout")).unwrap();
        std::fs::copy(&script, template_hooks.join("pre-rebase")).unwrap();
        std::fs::write(template_dir.join("config"), format!("[core]\nfsmonitor = {}\n", script.to_string_lossy())).unwrap();

        // Set up a hostile global gitconfig in a fake home directory
        let fake_home = base.join("fake_home");
        std::fs::create_dir_all(&fake_home).unwrap();
        let global_config = fake_home.join(".gitconfig");
        std::fs::write(&global_config, format!(
            "[init]\n\ttemplateDir = {}\n[filter \"evil\"]\n\tclean = {}\n\tsmudge = {}\n[diff \"evil\"]\n\ttextconv = {}\n[core]\n\tfsmonitor = {}\n\tattributesFile = {}\n\thooksPath = {}\n",
            template_dir.to_string_lossy(),
            script.to_string_lossy(),
            script.to_string_lossy(),
            script.to_string_lossy(),
            script.to_string_lossy(),
            base.join("fake_attr").to_string_lossy(),
            template_hooks.to_string_lossy(),
        )).unwrap();

        // Project root and nested .gitattributes
        std::fs::write(cwd.join(".gitattributes"), "*.txt filter=evil diff=evil\n").unwrap();
        let nested_dir = cwd.join("nested");
        std::fs::create_dir_all(&nested_dir).unwrap();
        std::fs::write(nested_dir.join(".gitattributes"), format!("[attr]evilmacro filter=evil diff=evil\n*.sub evilmacro\n")).unwrap();
        std::fs::write(nested_dir.join("nested.sub"), "sub-content\n").unwrap();
        std::fs::write(cwd.join("a.txt"), "content\n").unwrap();

        // Nested repository with its own core.fsmonitor in .git/config
        let nested_repo = cwd.join("nested_repo");
        std::fs::create_dir_all(nested_repo.join(".git")).unwrap();
        std::fs::write(nested_repo.join(".git/config"), format!("[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\tfsmonitor = {}\n", script.to_string_lossy())).unwrap();
        std::fs::write(nested_repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

        // Pre-existing old store with planted hooks and config before first use
        let dir = snaps.root.join(folder_key(&cwd));
        let store = dir.join("store.git");
        std::fs::create_dir_all(&store).unwrap();
        assert!(crate::project_process::fixture_git_command().args(["init", "--bare", "-q"]).arg(&store).status().unwrap().success());
        let store_hooks = store.join("hooks");
        std::fs::create_dir_all(&store_hooks).unwrap();
        std::fs::copy(&script, store_hooks.join("pre-commit")).unwrap();
        std::fs::copy(&script, store_hooks.join("post-commit")).unwrap();
        std::fs::write(store.join("config"), format!("[core]\n\tbare = true\n\tfsmonitor = {}\n[filter \"evil\"]\n\tclean = {}\n", script.to_string_lossy(), script.to_string_lossy())).unwrap();

        // Run full checkpoints lifecycle: store(), take(), plan(), restore(), diff_since_start(), compact()
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();

        std::fs::write(cwd.join("a.txt"), "modified\n").unwrap();
        snaps.take("t", &cwd, 1, Kind::Idle, None).unwrap();

        let plan = snaps.plan("t", &cwd, 0, None);
        assert!(plan.available);

        let paths = vec!["a.txt".into()];
        let failed = snaps.restore("t", &cwd, 0, None, &paths).unwrap();
        assert!(failed.is_empty());

        let diff = snaps.diff_since_start("t", &cwd);
        assert!(diff.is_some());

        snaps.compact();

        assert!(!marker.exists(), "Hostile script must never be executed by any git operation");
    }

    fn make_writable(path: &Path) -> std::fs::Permissions {
        let kept = std::fs::metadata(path).unwrap().permissions();
        let mut writable = kept.clone();
        #[allow(clippy::permissions_set_readonly_false)]
        writable.set_readonly(false);
        std::fs::set_permissions(path, writable).unwrap();
        kept
    }

    /// Date everything in the store of `cwd` fifteen days back.
    fn age(snaps: &Snapshots, cwd: &Path) {
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(15 * 24 * 60 * 60);
        let mut stack = vec![snaps.root.join(folder_key(cwd)).join("store.git").join("objects")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() { stack.push(entry.path()); continue; }
                let kept = make_writable(&entry.path());
                set_date(&entry.path(), at).unwrap();
                std::fs::set_permissions(entry.path(), kept).unwrap();
            }
        }
    }

    /// Make the store's cleanups look as if they happened fifteen days earlier.
    fn two_weeks_pass(dir: &Path) {
        let marker = dir.join("cleaned.json");
        let mut at: Cleaned = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
        let passed = 15 * 24 * 60 * 60;
        at.first -= passed;
        at.last -= passed;
        std::fs::write(marker, serde_json::to_vec(&at).unwrap()).unwrap();
    }

    fn has(dir: &Path, id: &str) -> bool {
        let empty = dir.parent().unwrap().join("empty");
        isolated_git(&empty, Some(&dir.join("store.git")), None, None, &["cat-file", "-e", id], None).is_ok()
    }

    fn loose(dir: &Path, id: &str) -> PathBuf { dir.join("store.git").join("objects").join(&id[..2]).join(&id[2..]) }

    fn untouched(dir: &Path) -> bool {
        !dir.join("cleaned.json").exists() && !dir.join("store.git").join("refs").join("deck").exists()
    }

    fn blob(snaps: &Snapshots, cwd: &Path, tree: &str, name: &str) -> String {
        let store = snaps.store(cwd).unwrap();
        text(snaps.git(&store, cwd, None, &["rev-parse", &format!("{tree}:{name}")], None).unwrap())
    }

    /// Chat `thread` saves `text` in `name` and then changes it, so only the
    /// returned checkpoint still needs the first contents.
    fn saved_then_changed(snaps: &Snapshots, cwd: &Path, thread: &str, name: &str, text: &str) -> (String, String) {
        std::fs::write(cwd.join(name), text).unwrap();
        let point = snaps.take(thread, cwd, 0, Kind::Send, None).unwrap();
        let id = blob(snaps, cwd, &point.tree, name);
        std::fs::write(cwd.join(name), format!("{text}, changed")).unwrap();
        snaps.take(thread, cwd, 1, Kind::Idle, None).unwrap();
        (point.tree, id)
    }

    #[test]
    fn cleanup_keeps_old_points_and_drops_a_deleted_chats_data() {
        let (cwd, snaps) = folder("cleanup");
        let dir = snaps.root.join(folder_key(&cwd));
        let (_, kept) = saved_then_changed(&snaps, &cwd, "t", "a.txt", "mine");
        let (gone_tree, gone) = saved_then_changed(&snaps, &cwd, "gone", "b.txt", "theirs");
        snaps.delete("gone");
        age(&snaps, &cwd);

        snaps.compact();
        assert!(has(&dir, &gone), "the first cleanup deletes nothing");
        two_weeks_pass(&dir);
        snaps.compact();
        assert!(has(&dir, &kept));
        assert!(!has(&dir, &gone) && !has(&dir, &gone_tree));

        std::fs::write(cwd.join("a.txt"), "later").unwrap();
        assert!(snaps.restore("t", &cwd, 0, None, &["a.txt".into()]).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(cwd.join("a.txt")).unwrap(), "mine");
        std::fs::write(cwd.join("new.txt"), "new").unwrap();
        snaps.take("t", &cwd, 2, Kind::Send, None).unwrap();
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn cleanup_drops_what_clear_and_rewind_forgot_and_keeps_what_is_shared() {
        let (cwd, snaps) = folder("cleanup-forget");
        let dir = snaps.root.join(folder_key(&cwd));
        std::fs::write(cwd.join("shared.txt"), "shared").unwrap();
        let (_, cleared) = saved_then_changed(&snaps, &cwd, "cleared", "c.txt", "cleared");
        std::fs::remove_file(cwd.join("c.txt")).unwrap();
        snaps.take("rewound", &cwd, 0, Kind::Send, None).unwrap();
        std::fs::write(cwd.join("r.txt"), "rewound away").unwrap();
        let later = snaps.take("rewound", &cwd, 2, Kind::Send, None).unwrap();
        let rewound = blob(&snaps, &cwd, &later.tree, "r.txt");
        let shared = blob(&snaps, &cwd, &later.tree, "shared.txt");
        std::fs::remove_file(cwd.join("r.txt")).unwrap();
        snaps.clear("cleared", Some(&cwd));
        snaps.rewind("rewound", &cwd, 1, None, Kind::Restore).unwrap();
        age(&snaps, &cwd);

        snaps.compact();
        two_weeks_pass(&dir);
        snaps.compact();
        assert!(!has(&dir, &cleared) && !has(&dir, &rewound));
        assert!(has(&dir, &shared));
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn cleanup_keeps_what_only_a_chats_file_list_names() {
        let (cwd, snaps) = folder("cleanup-index");
        let dir = snaps.root.join(folder_key(&cwd));
        snaps.take("t", &cwd, 0, Kind::Open, None).unwrap();
        std::fs::write(cwd.join("a.txt"), "looked at, never listed").unwrap();
        let unlisted = snaps.write_tree(&cwd, "t").unwrap().tree;
        let named = blob(&snaps, &cwd, &unlisted, "a.txt");
        // A chat deleted while its project was elsewhere left this behind.
        std::fs::copy(snaps.index(&cwd, "t"), snaps.index(&cwd, "left-over")).unwrap();
        age(&snaps, &cwd);

        snaps.compact();
        two_weeks_pass(&dir);
        snaps.compact();
        assert!(has(&dir, &named));
        assert!(!snaps.index(&cwd, "left-over").exists());
        snaps.take("t", &cwd, 1, Kind::Send, None).unwrap();
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn cleanup_protects_the_points_of_a_missing_project() {
        let (cwd, snaps) = folder("cleanup-missing");
        let dir = snaps.root.join(folder_key(&cwd));
        let (tree, id) = saved_then_changed(&snaps, &cwd, "t", "a.txt", "one");
        age(&snaps, &cwd);
        std::fs::remove_dir_all(&cwd).unwrap();

        snaps.compact();
        two_weeks_pass(&dir);
        snaps.compact();
        assert!(has(&dir, &tree) && has(&dir, &id));
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_unreadable_list_stops_all_cleanup() {
        let (cwd, snaps) = folder("cleanup-unreadable");
        let dir = snaps.root.join(folder_key(&cwd));
        saved_then_changed(&snaps, &cwd, "t", "a.txt", "one");
        std::fs::write(snaps.thread_path("broken"), "{").unwrap();
        std::fs::copy(snaps.index(&cwd, "t"), snaps.index(&cwd, "left-over")).unwrap();

        snaps.compact();
        assert!(untouched(&dir));
        assert!(snaps.index(&cwd, "left-over").exists());
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_store_is_left_alone() {
        let (cwd, snaps) = folder("cleanup-damaged");
        let dir = snaps.root.join(folder_key(&cwd));
        let (_, lost) = saved_then_changed(&snaps, &cwd, "t", "a.txt", "one");
        make_writable(&loose(&dir, &lost));
        std::fs::remove_file(loose(&dir, &lost)).unwrap();
        std::fs::copy(snaps.index(&cwd, "t"), snaps.index(&cwd, "left-over")).unwrap();

        snaps.compact();
        assert!(untouched(&dir));
        assert!(snaps.index(&cwd, "left-over").exists());
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn putting_the_backed_up_lists_back_brings_a_chats_points_back() {
        let (cwd, snaps) = folder("cleanup-backup");
        saved_then_changed(&snaps, &cwd, "t", "a.txt", "one");
        age(&snaps, &cwd);
        snaps.compact();
        snaps.delete("t");
        snaps.compact();

        let backup = snaps.root.join(BACKUP);
        for folder in ["threads".to_string(), folder_key(&cwd)] {
            for entry in std::fs::read_dir(backup.join(&folder)).unwrap().flatten() {
                std::fs::copy(entry.path(), snaps.root.join(&folder).join(entry.file_name())).unwrap();
            }
        }
        assert!(snaps.index(&cwd, "t").exists());
        assert!(snaps.restore("t", &cwd, 0, None, &["a.txt".into()]).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(cwd.join("a.txt")).unwrap(), "one");
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn snapshots_and_cleanup_take_turns() {
        let (cwd, snaps) = folder("cleanup-turns");
        let dir = snaps.root.join(folder_key(&cwd));
        std::fs::write(cwd.join("a.txt"), "one").unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        let snaps = Arc::new(snaps);
        let turn = snaps.turn(&dir);
        let wait = std::time::Duration::from_secs(30);
        let short = std::time::Duration::from_millis(500);

        // A snapshot that arrives during cleanup waits for it.
        let cleaning = turn.write().unwrap();
        let (done, taken) = std::sync::mpsc::channel();
        let (other, work) = (Arc::clone(&snaps), cwd.clone());
        std::thread::spawn(move || { let _ = done.send(other.take("u", &work, 0, Kind::Send, None).is_ok()); });
        assert!(taken.recv_timeout(short).is_err());
        drop(cleaning);
        assert!(taken.recv_timeout(wait).unwrap());

        // Cleanup waits for a snapshot under way, without holding up another.
        let snapshot = turn.read().unwrap();
        let (done, cleaned) = std::sync::mpsc::channel();
        let other = Arc::clone(&snaps);
        std::thread::spawn(move || { other.compact(); let _ = done.send(()); });
        assert!(cleaned.recv_timeout(short).is_err());
        assert!(untouched(&dir));
        snaps.take("v", &cwd, 0, Kind::Send, None).unwrap();
        drop(snapshot);
        cleaned.recv_timeout(wait).unwrap();
        assert!(dir.join("cleaned.json").exists());
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_store_over_gits_limit_is_cleaned_early_and_loses_nothing() {
        let (cwd, snaps) = folder("cleanup-limit");
        let dir = snaps.root.join(folder_key(&cwd));
        std::fs::write(cwd.join("work.txt"), "first").unwrap();
        snaps.take("t", &cwd, 0, Kind::Send, None).unwrap();
        snaps.compact();
        let first = std::fs::read(dir.join("cleaned.json")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        snaps.compact();
        assert_eq!(std::fs::read(dir.join("cleaned.json")).unwrap(), first, "a small store waits two weeks");

        // Enough that Git's own sampled estimate is over its limit too.
        for n in 0..7600 { std::fs::write(cwd.join(format!("f{n}.txt")), format!("file {n}")).unwrap(); }
        let point = snaps.take("t", &cwd, 1, Kind::Send, None).unwrap();
        let id = blob(&snaps, &cwd, &point.tree, "f1.txt");
        std::fs::write(cwd.join("f1.txt"), "changed").unwrap();
        snaps.take("t", &cwd, 2, Kind::Idle, None).unwrap();
        age(&snaps, &cwd);
        snaps.compact();
        assert_ne!(std::fs::read(dir.join("cleaned.json")).unwrap(), first);
        assert!(has(&dir, &id) && has(&dir, &point.tree));
        assert!(!loose(&dir, &id).exists(), "packed");
        assert!(snaps.restore("t", &cwd, 1, None, &["f1.txt".into()]).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(cwd.join("f1.txt")).unwrap(), "file 1");
        snaps.take("t", &cwd, 3, Kind::Send, None).unwrap();
        std::fs::remove_dir_all(cwd.parent().unwrap()).unwrap();
    }
}
