//! Durable ownership for one CLI worker process group.
//!
//! Unix workers get a fresh process group. When a persistent registry is
//! configured, a pre-exec pipe gate keeps the worker from running until its
//! PID, PGID and birth signature have been synced to the registry directory.
//! Windows workers enter a kill-on-close Job before any user code runs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::process::{Child, Command};

#[derive(Clone, Default)]
pub struct Registry {
    active: Arc<Mutex<Vec<Group>>>,
    directory: Option<PathBuf>,
}

#[derive(Clone)]
struct Group {
    #[cfg(windows)]
    job: Arc<crate::windows_job::Job>,
    #[cfg(unix)]
    id: i32,
    #[cfg(not(unix))]
    id: u32,
    terminated: Arc<AtomicBool>,
    manifest: Option<PathBuf>,
    manifest_pending: Arc<AtomicBool>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Manifest {
    pid: u32,
    pgid: i32,
    birth: String,
}

pub struct OwnedChild {
    child: Child,
    group: Group,
    registry: Registry,
}

impl Registry {
    /// Create a registry. When `directory` is set, each Unix process group is
    /// durably recorded before the command is allowed to execute.
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self { active: Arc::default(), directory }
    }

    /// Spawn and own one command. Unix commands run in a fresh process group;
    /// configured registries persist a verified recovery record.
    pub fn spawn(&self, command: &mut Command) -> std::io::Result<OwnedChild> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        self.start(command, true)
    }

    /// Like `spawn`, but the child gets only what was set on the command,
    /// never this process's environment.
    pub fn spawn_cleared(&self, command: &mut Command) -> std::io::Result<OwnedChild> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.as_std_mut().process_group(0);
        }
        clear_inherited(command);
        self.start(command, false)
    }

    /// Like `spawn_cleared`, but the command leads a new session, so it has no
    /// controlling terminal. Its group id still equals its pid, so everything
    /// else here is unchanged. `setsid` fails on a group leader, which is why
    /// this replaces `process_group(0)`, and it goes before the start gate
    /// because the gate's `exec` ends the pre-exec hooks.
    #[cfg(unix)]
    pub fn spawn_session(&self, command: &mut Command) -> std::io::Result<OwnedChild> {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            command.as_std_mut().pre_exec(|| {
                if libc::setsid() < 0 { return Err(std::io::Error::last_os_error()); }
                Ok(())
            });
        }
        clear_inherited(command);
        self.start(command, false)
    }

    /// `inherits` is false once `clear_inherited` ran: the gate execs for itself
    /// and stable Rust can't ask a command whether its environment was cleared.
    #[cfg_attr(windows, allow(unused_variables))]
    fn start(&self, command: &mut Command, inherits: bool) -> std::io::Result<OwnedChild> {
        #[cfg(unix)]
        let gate = if self.directory.is_some() {
            let gate = StartGate::new()?;
            gate.install(command, inherits)?;
            Some(gate)
        } else { None };

        #[cfg(target_os = "macos")]
        ready_to_fork();
        #[cfg(windows)]
        let (child, job) = crate::windows_job::Job::spawn(command)?;
        #[cfg(not(windows))]
        let child = command.spawn()?;
        let id = child.id().expect("spawned child has a process id");
        #[cfg(unix)]
        let manifest = if let (Some(directory), Some(gate)) = (&self.directory, gate) {
            let birth = match birth_signature(id) {
                Ok(birth) => birth,
                Err(error) => { drop(gate); drop(child); return Err(error); }
            };
            let path = match persist_manifest(directory, Manifest { pid: id, pgid: id as i32, birth }) {
                Ok(path) => path,
                Err(error) => { drop(gate); drop(child); return Err(error); }
            };
            if let Err(error) = gate.release() {
                let _ = std::fs::remove_file(&path);
                drop(child);
                return Err(error);
            }
            Some(path)
        } else { None };
        #[cfg(not(unix))]
        let manifest = None;

        #[cfg(unix)]
        let group_id = id as i32;
        #[cfg(not(unix))]
        let group_id = id;
        let group = Group {
            #[cfg(windows)]
            job: Arc::new(job),
            id: group_id,
            terminated: Arc::new(AtomicBool::new(false)),
            manifest_pending: Arc::new(AtomicBool::new(manifest.is_some())),
            manifest,
        };
        self.active.lock().unwrap().push(group.clone());
        Ok(OwnedChild { child, group, registry: self.clone() })
    }

    /// Stop every currently owned group, wait at most 1.25 seconds for live
    /// members, and remove its durable record only after the group is gone.
    pub async fn terminate_all(&self) -> Result<bool, String> {
        let groups = self.active.lock().unwrap().clone();
        if groups.is_empty() { return Ok(false); }
        terminate_groups(&groups).await?;
        self.remove_manifests(&groups)?;
        // A worker can be dropped before cleanup (e.g. an MCP handshake
        // failed). Its Drop had to retain the pending ownership record.
        // Leave any workers started during termination alone.
        self.active.lock().unwrap().retain(|group| {
            !group.terminated.load(Ordering::SeqCst) || group.manifest_pending.load(Ordering::SeqCst)
        });
        Ok(true)
    }

    fn remove_manifests(&self, groups: &[Group]) -> Result<(), String> {
        for group in groups {
            group.terminated.store(true, Ordering::SeqCst);
            if let Some(path) = &group.manifest {
                remove_manifest(path).map_err(|error| format!("could not remove worker ownership record {}: {error}", path.display()))?;
                group.manifest_pending.store(false, Ordering::SeqCst);
                if let Some(parent) = path.parent() { sync_directory(parent).map_err(|e| format!("could not sync worker registry {}: {e}", parent.display()))?; }
            }
        }
        Ok(())
    }
}

/// Recover every worker manifest below one persistent per-thread directory.
/// A missing leader is safe to forget only when no live member remains in its
/// recorded group. A reused PID or an unprovable group is never signaled.
pub(crate) fn recover(directory: &Path) -> Result<(), String> {
    let Some(directory) = registry_directory(directory, false).map_err(|e| format!("invalid worker registry path {}: {e}", directory.display()))? else { return Ok(()); };
    #[cfg(not(unix))]
    {
        // Windows Jobs leave no durable PID records: the OS closes their
        // non-inherited handles when the host dies. An old Unix manifest must
        // still refuse safely if a data folder was copied between machines.
        if std::fs::read_dir(directory).map_err(|e| e.to_string())?.any(|entry| {
            entry.map(|entry| entry.path().extension().is_some_and(|ext| ext == "json")).unwrap_or(true)
        }) {
            return Err("this worker registry contains unsupported process records; manual cleanup is required".into());
        }
        return Ok(());
    }
    #[cfg(unix)]
    {
        let entries = std::fs::read_dir(&directory).map_err(|e| format!("could not read worker registry {}: {e}", directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("could not inspect worker registry: {e}"))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") { continue; }
            let metadata = std::fs::symlink_metadata(&path).map_err(|e| format!("could not inspect worker record {}: {e}", path.display()))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(format!("worker record {} is not a regular file; manual cleanup is required", path.display()));
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("could not read worker record {}: {e}", path.display()))?;
            let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|e| format!("invalid worker record {}: {e}; manual cleanup is required", path.display()))?;
            let group = Group {
                id: manifest.pgid,
                terminated: Arc::new(AtomicBool::new(false)),
                manifest: Some(path.clone()),
                manifest_pending: Arc::new(AtomicBool::new(true)),
            };
            match birth_signature(manifest.pid) {
                Ok(birth) if birth == manifest.birth && process_group(manifest.pid) == Some(manifest.pgid) && manifest.pid as i32 == manifest.pgid => {
                    terminate_groups_blocking(std::slice::from_ref(&group))?;
                }
                Ok(_) | Err(_) if !group.exists() => {}
                Ok(_) | Err(_) => return Err(format!("worker record {} cannot be tied safely to its original process; no signal was sent and manual cleanup is required", path.display())),
            }
            remove_manifest(&path).map_err(|e| format!("could not remove recovered worker record {}: {e}", path.display()))?;
            if let Some(parent) = path.parent() { sync_directory(parent).map_err(|e| format!("could not sync worker registry {}: {e}", parent.display()))?; }
        }
        Ok(())
    }
}

#[cfg(unix)]
async fn terminate_groups(groups: &[Group]) -> Result<(), String> {
    for group in groups {
        if !group.terminated.load(Ordering::SeqCst) { group.signal(libc::SIGTERM); }
    }
    let soft = Instant::now() + Duration::from_millis(350);
    while groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) && Instant::now() < soft {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for group in groups {
        if !group.terminated.load(Ordering::SeqCst) && group.exists() { group.signal(libc::SIGKILL); }
    }
    let hard = Instant::now() + Duration::from_millis(900);
    while groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) && Instant::now() < hard {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) {
        let ids = groups.iter().filter(|group| group.exists()).map(|group| group.id.to_string()).collect::<Vec<_>>().join(", ");
        return Err(format!("worker process group {ids} remained after the 1.25 second cleanup window"));
    }
    Ok(())
}

#[cfg(unix)]
fn terminate_groups_blocking(groups: &[Group]) -> Result<(), String> {
    for group in groups {
        if !group.terminated.load(Ordering::SeqCst) { group.signal(libc::SIGTERM); }
    }
    let soft = Instant::now() + Duration::from_millis(350);
    while groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) && Instant::now() < soft {
        std::thread::sleep(Duration::from_millis(20));
    }
    for group in groups {
        if !group.terminated.load(Ordering::SeqCst) && group.exists() { group.signal(libc::SIGKILL); }
    }
    let hard = Instant::now() + Duration::from_millis(900);
    while groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) && Instant::now() < hard {
        std::thread::sleep(Duration::from_millis(20));
    }
    if groups.iter().any(|group| !group.terminated.load(Ordering::SeqCst) && group.exists()) {
        let ids = groups.iter().filter(|group| group.exists()).map(|group| group.id.to_string()).collect::<Vec<_>>().join(", ");
        return Err(format!("worker process group {ids} remained after the 1.25 second cleanup window"));
    }
    Ok(())
}

#[cfg(windows)]
async fn terminate_groups(groups: &[Group]) -> Result<(), String> {
    for group in groups {
        if !group.terminated.load(Ordering::SeqCst) {
            group.job.terminate().map_err(|e| format!("could not stop worker job {}: {e}", group.id))?;
        }
    }
    let deadline = Instant::now() + Duration::from_millis(1250);
    loop {
        let mut active = false;
        for group in groups {
            if !group.terminated.load(Ordering::SeqCst) {
                active |= group.job.active().map_err(|e| format!("could not verify worker job {}: {e}", group.id))? != 0;
            }
        }
        if !active { return Ok(()); }
        if Instant::now() >= deadline { return Err("worker job remained after the 1.25 second cleanup window".into()); }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(not(any(unix, windows)))]
async fn terminate_groups(_: &[Group]) -> Result<(), String> {
    Err("process-tree cancellation is not supported on this platform; only the direct child is stopped".into())
}

impl Group {
    #[cfg(unix)]
    fn signal(&self, signal: i32) {
        // SAFETY: negative id targets the process group created for this child.
        unsafe { libc::kill(-self.id, signal); }
    }

    #[cfg(unix)]
    fn exists(&self) -> bool {
        // Most checks follow a reaped child. Avoid scanning the process table
        // when the kernel already proves its entire process group is gone.
        // EPERM and other errors still take the conservative inspection path.
        if unsafe { libc::kill(-self.id, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            return false;
        }
        #[cfg(target_os = "linux")]
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().parse::<u32>().is_err() { continue; }
                let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue; };
                let Some((_, fields)) = stat.rsplit_once(") ") else { continue; };
                let fields: Vec<_> = fields.split_whitespace().collect();
                if fields.len() > 2 && fields[0] != "Z" && fields[0] != "X" && fields[2].parse::<i32>().ok() == Some(self.id) { return true; }
            }
            return false;
        }
        #[cfg(not(target_os = "linux"))]
        if let Ok(output) = std::process::Command::new("ps").args(["-axo", "pgid=,stat="]).output() {
            if output.status.success() {
                return String::from_utf8_lossy(&output.stdout).lines().any(|line| {
                    let mut fields = line.split_whitespace();
                    fields.next().and_then(|pgid| pgid.parse::<i32>().ok()) == Some(self.id)
                        && fields.next().is_some_and(|state| !state.starts_with('Z') && !state.starts_with('X'))
                });
            }
        }
        // SAFETY: signal 0 only checks group existence.
        unsafe { libc::kill(-self.id, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
    }
}

impl OwnedChild {
    /// Stop an evicted worker immediately; its owner subsequently verifies cleanup.
    pub(crate) fn signal_tree_kill(&mut self) {
        #[cfg(unix)]
        if !self.group.terminated.load(Ordering::SeqCst) { self.group.signal(libc::SIGKILL); }
        #[cfg(windows)]
        if !self.group.terminated.load(Ordering::SeqCst) { let _ = self.group.job.terminate(); }
    }

    /// Terminate the owned process group/Job and clear its durable record.
    pub async fn terminate_tree(&mut self) -> Result<(), String> {
        terminate_groups(std::slice::from_ref(&self.group)).await?;
        // Once cleanup proved the group gone, never signal its numeric Unix
        // id again, even if removing the durable record fails afterwards.
        self.group.terminated.store(true, Ordering::SeqCst);
        if let Some(path) = &self.group.manifest {
            remove_manifest(path).map_err(|e| format!("could not remove worker ownership record {}: {e}", path.display()))?;
            if let Some(parent) = path.parent() { sync_directory(parent).map_err(|e| format!("could not sync worker registry {}: {e}", parent.display()))?; }
        }
        self.group.terminated.store(true, Ordering::SeqCst);
        self.group.manifest_pending.store(false, Ordering::SeqCst);
        Ok(())
    }
}

impl std::ops::Deref for OwnedChild {
    type Target = Child;
    fn deref(&self) -> &Self::Target { &self.child }
}
impl std::ops::DerefMut for OwnedChild {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.child }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        self.signal_tree_kill();
        if !self.group.manifest_pending.load(Ordering::SeqCst) {
            // A verified group may already have been retired and its PID reused.
            self.registry.active.lock().unwrap().retain(|group| !Arc::ptr_eq(&group.terminated, &self.group.terminated));
        }
    }
}

#[cfg(unix)]
fn birth_signature(pid: u32) -> std::io::Result<String> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let (_, fields) = stat.rsplit_once(") ").ok_or_else(|| std::io::Error::other("malformed /proc process stat"))?;
        let fields: Vec<_> = fields.split_whitespace().collect();
        let start = fields.get(19).ok_or_else(|| std::io::Error::other("process start time is missing"))?;
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        return Ok(format!("linux:{}:{}", boot.trim(), start));
    }
    #[cfg(target_os = "macos")]
    {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
        let size = unsafe {
            libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), std::mem::size_of::<libc::proc_bsdinfo>() as i32)
        };
        if size != std::mem::size_of::<libc::proc_bsdinfo>() as i32 { return Err(std::io::Error::other("could not read macOS process start identity")); }
        let info = unsafe { info.assume_init() };
        if info.pbi_pid != pid { return Err(std::io::Error::other("process ID changed while reading its start identity")); }
        Ok(format!("macos:{}:{}", info.pbi_start_tvsec, info.pbi_start_tvusec))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    { Err(std::io::Error::other("process birth identity is unsupported on this Unix platform")) }
}

#[cfg(unix)]
fn process_group(pid: u32) -> Option<i32> {
    // SAFETY: getpgid only queries the current process group for this PID.
    let result = unsafe { libc::getpgid(pid as i32) };
    (result >= 0).then_some(result)
}

#[cfg(unix)]
fn persist_manifest(directory: &Path, manifest: Manifest) -> std::io::Result<PathBuf> {
    let directory = registry_directory(directory, true)?.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "process registry was removed during creation"))?;
    let path = directory.join(format!("{}.json", manifest.pid));
    let temp = directory.join(format!(".{}.tmp", manifest.pid));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    serde_json::to_writer(&mut file, &manifest).map_err(std::io::Error::other)?;
    file.sync_all()?;
    std::fs::hard_link(&temp, &path)?;
    std::fs::remove_file(&temp)?;
    sync_directory(&directory)?;
    Ok(path)
}

/// A process registry is always a leaf below an app-owned namespace, such as
/// `worker-processes/<thread>` or `operation-processes/<operation>`. Treat the
/// namespace's parent as trusted app data, canonicalize it (which resolves
/// macOS `/var` aliases), then reject links in the two app-created components.
fn registry_directory(directory: &Path, create: bool) -> std::io::Result<Option<PathBuf>> {
    let leaf = directory.file_name().filter(|name| *name != "." && *name != "..").ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "worker registry must name a directory"))?;
    let namespace = directory.parent().and_then(Path::file_name).filter(|name| *name != "." && *name != "..").ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "worker registry must be inside an app-owned namespace"))?;
    let data_root = directory.parent().and_then(Path::parent).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "worker registry has no app data root"))?;
    let canonical_root = match std::fs::canonicalize(data_root) {
        Ok(root) => root,
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !std::fs::metadata(&canonical_root)?.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotADirectory, "app data root is not a directory"));
    }
    let namespace = checked_directory(&canonical_root.join(namespace), create)?;
    let Some(namespace) = namespace else { return Ok(None); };
    checked_directory(&namespace.join(leaf), create)
}

fn checked_directory(path: &Path, create: bool) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} must be a real directory, not a symlink", path.display())));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o022 != 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} is not privately owned by this user", path.display())));
                }
            }
            Ok(Some(path.to_path_buf()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match create_private_directory(path) {
                Ok(()) => {},
                // Independent workers can create their common namespace at
                // the same time. Revalidate the winner's directory below.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
                Err(error) => return Err(error),
            }
            checked_directory(path, false)
        }
        Err(error) => Err(error),
    }
}

fn create_private_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    { std::fs::create_dir(path) }
}

fn remove_manifest(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(directory)?.sync_all()?;
    Ok(())
}

/// Keeps what was set on the command and drops everything inherited.
fn clear_inherited(command: &mut Command) {
    let command = command.as_std_mut();
    let own: Vec<_> = command.get_envs()
        .filter_map(|(key, value)| Some((key.to_os_string(), value?.to_os_string())))
        .collect();
    command.env_clear().envs(own);
}

/// Call before starting a program that has to be forked. macOS sets up its
/// notification library the first time any thread uses it, which looking up a
/// host or reading the time zone does. A child forked while another thread is
/// halfway through that finds it half done, and macOS kills it before it can
/// run anything. Using the library once here finishes the setup first, or
/// waits for the thread that is doing it.
#[cfg(target_os = "macos")]
pub fn ready_to_fork() {
    unsafe extern "C" { fn notify_is_valid_token(token: libc::c_int) -> bool; }
    static READY: std::sync::Once = std::sync::Once::new();
    // SAFETY: only looks a number up in the library's own table.
    READY.call_once(|| { let _ = unsafe { notify_is_valid_token(0) }; });
}

#[cfg(unix)]
struct StartGate { read: i32, write: i32 }

#[cfg(unix)]
impl StartGate {
    fn new() -> std::io::Result<Self> {
        let mut fds = [-1; 2];
        // SAFETY: pipe writes two fresh descriptors into this local array.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 { return Err(std::io::Error::last_os_error()); }
        for fd in fds {
            // SAFETY: each descriptor came from pipe and is still open.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
                let error = std::io::Error::last_os_error();
                unsafe { libc::close(fds[0]); libc::close(fds[1]); }
                return Err(error);
            }
        }
        Ok(Self { read: fds[0], write: fds[1] })
    }

    fn install(&self, command: &mut Command, inherits: bool) -> std::io::Result<()> {
        use std::os::unix::process::CommandExt;
        let read = self.read;
        let write = self.write;
        let std_command = command.as_std_mut();
        let program = std_command.get_program().to_os_string();
        let args: Vec<_> = std_command.get_args().map(std::ffi::OsStr::to_os_string).collect();
        use std::os::unix::ffi::OsStrExt;
        let mut environment: std::collections::HashMap<std::ffi::OsString, std::ffi::OsString> =
            if inherits { std::env::vars_os().collect() } else { Default::default() };
        for (key, value) in std_command.get_envs() {
            if let Some(value) = value { environment.insert(key.to_os_string(), value.to_os_string()); }
            else { environment.remove(key); }
        }
        let env: Vec<std::ffi::CString> = environment.into_iter().map(|(key, value)| {
            let mut entry = key.as_os_str().as_bytes().to_vec();
            entry.push(b'=');
            entry.extend_from_slice(value.as_os_str().as_bytes());
            std::ffi::CString::new(entry).expect("process environment cannot contain NUL")
        }).collect();
        let mut argv = vec![
            std::ffi::CString::new("/bin/sh").unwrap(),
            std::ffi::CString::new("-c").unwrap(),
            std::ffi::CString::new("IFS= read -r _ <&3 || exit 125; exec 3<&-; exec \"$@\"").unwrap(),
            std::ffi::CString::new("apex-deck-start-gate").unwrap(),
            std::ffi::CString::new(program.as_os_str().as_bytes()).map_err(std::io::Error::other)?,
        ];
        argv.extend(args.into_iter().map(|arg| std::ffi::CString::new(arg.as_os_str().as_bytes()).map_err(std::io::Error::other)).collect::<Result<Vec<_>, _>>()?);
        // Store pointers as integers so the pre_exec closure meets Send+Sync;
        // the pointed-to CString buffers remain owned by this closure.
        let mut argv_ptrs: Vec<usize> = argv.iter().map(|arg| arg.as_ptr() as usize).collect();
        argv_ptrs.push(0);
        let mut env_ptrs: Vec<usize> = env.iter().map(|entry| entry.as_ptr() as usize).collect();
        env_ptrs.push(0);
        // `Command::spawn` waits for pre_exec to return, so the child cannot
        // block in this hook. Instead, exec a tiny shell gate which waits
        // after spawn has returned; the parent can then persist its identity.
        unsafe {
            std_command.pre_exec(move || {
                let _keep_argv_and_env_alive = (&argv, &env);
                libc::close(write);
                if libc::dup2(read, 3) < 0 { return Err(std::io::Error::last_os_error()); }
                let flags = libc::fcntl(3, libc::F_GETFD);
                if flags < 0 || libc::fcntl(3, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 { return Err(std::io::Error::last_os_error()); }
                if read != 3 { libc::close(read); }
                libc::execve(c"/bin/sh".as_ptr(), argv_ptrs.as_ptr().cast(), env_ptrs.as_ptr().cast());
                Err(std::io::Error::last_os_error())
            });
        }
        Ok(())
    }

    fn release(mut self) -> std::io::Result<()> {
        // SAFETY: parent closes the read end, then writes the single release byte.
        unsafe { libc::close(self.read); }
        self.read = -1;
        let bytes = *b"1\n";
        let result = unsafe { libc::write(self.write, bytes.as_ptr() as *const libc::c_void, bytes.len()) };
        let error = (result != bytes.len() as isize).then(std::io::Error::last_os_error);
        unsafe { libc::close(self.write); }
        self.write = -1;
        error.map_or(Ok(()), Err)
    }
}

#[cfg(unix)]
impl Drop for StartGate {
    fn drop(&mut self) {
        // Closing without the release byte makes the child fail before exec.
        unsafe {
            if self.read >= 0 { libc::close(self.read); }
            if self.write >= 0 { libc::close(self.write); }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_session_child_leads_its_session_and_stops_as_a_group() {
        let temp = TempDir::new();
        for registry in [Registry::default(), Registry::new(Some(temp.0.join("workers")))] {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "sleep 30"]);
            let mut child = registry.spawn_session(&mut command).unwrap();
            let id = child.id().unwrap() as i32;
            // SAFETY: both only query this child.
            assert_eq!((unsafe { libc::getsid(id) }, unsafe { libc::getpgid(id) }), (id, id));
            child.terminate_tree().await.unwrap();
        }
    }

    async fn env_of(spawn: impl FnOnce(&mut Command) -> std::io::Result<OwnedChild>) -> String {
        let mut command = Command::new("/usr/bin/env");
        command.env("KEPT", "yes").stdout(std::process::Stdio::piped());
        let mut child = spawn(&mut command).unwrap();
        let mut seen = String::new();
        tokio::io::AsyncReadExt::read_to_string(child.stdout.as_mut().unwrap(), &mut seen).await.unwrap();
        child.wait().await.unwrap();
        seen
    }

    #[tokio::test]
    async fn cleared_launches_get_only_their_own_environment_with_or_without_the_gate() {
        let temp = TempDir::new();
        assert!(std::env::var_os("PATH").is_some(), "the test needs an inherited variable");
        for registry in [Registry::default(), Registry::new(Some(temp.0.join("workers")))] {
            for seen in [env_of(|command| registry.spawn_cleared(command)).await, env_of(|command| registry.spawn_session(command)).await] {
                assert!(seen.lines().any(|line| line == "KEPT=yes"), "{seen}");
                assert!(!seen.lines().any(|line| line.starts_with("PATH=")), "{seen}");
            }
            let inherited = env_of(|command| registry.spawn(command)).await;
            assert!(inherited.lines().any(|line| line == "KEPT=yes") && inherited.lines().any(|line| line.starts_with("PATH=")), "{inherited}");
        }
    }

    #[test]
    fn concurrent_workers_can_create_their_shared_registry_namespace() {
        let temp = TempDir::new();
        let data = temp.0.join("data");
        std::fs::create_dir(&data).unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8).map(|index| {
            let directory = data.join("worker-processes").join(format!("worker-{index}"));
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                let created = registry_directory(&directory, true).unwrap().unwrap();
                assert!(created.is_dir());
            })
        }).collect();
        for worker in workers { worker.join().unwrap(); }
        assert_eq!(std::fs::read_dir(data.join("worker-processes")).unwrap().count(), 8);
        std::fs::remove_dir_all(data).unwrap();
    }
    use std::os::unix::fs::{symlink, PermissionsExt};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let path = std::env::temp_dir().join(format!("apex-owned-process-symlink-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    #[tokio::test]
    async fn symlinked_registry_components_fail_closed_without_touching_the_target() {
        for link_leaf in [false, true] {
            let temp = TempDir::new();
            let data = temp.0.join("data");
            let namespace = data.join("worker-processes");
            let outside = temp.0.join("outside");
            std::fs::create_dir_all(&data).unwrap();
            std::fs::create_dir(&outside).unwrap();
            std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).unwrap();
            let outside_mode = std::fs::symlink_metadata(&outside).unwrap().permissions().mode();
            let registry = namespace.join("thread-1");
            if link_leaf {
                std::fs::create_dir(&namespace).unwrap();
                symlink(&outside, &registry).unwrap();
            } else {
                symlink(&outside, &namespace).unwrap();
            }

            let error = recover(&registry).expect_err("a symlinked registry must be reported for recovery");
            assert!(error.contains("symlink"), "{error}");
            let marker = outside.join("provider-executed");
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg(format!("echo started > '{}'", marker.display())).kill_on_drop(true);
            assert!(Registry::new(Some(registry)).spawn(&mut command).is_err());
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert!(!marker.exists(), "provider must not execute before safe registry setup");
            assert_eq!(std::fs::symlink_metadata(&outside).unwrap().permissions().mode(), outside_mode, "outside directory permissions must not be changed");
        }
    }
}
