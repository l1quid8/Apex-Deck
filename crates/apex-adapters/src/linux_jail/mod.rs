//! The jail every bot below Full runs in on Linux. Pure pieces build on every
//! Unix so they're tested on a Mac; what the kernel does is tested on Linux.
//! Nothing is present in the jail unless it's named here, because a list of
//! secrets to hide can never be complete.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

pub mod channel;
pub mod home;
pub mod init;
#[cfg(unix)]
pub mod launch;
pub mod paths;
pub mod probe;
pub mod proxy;
pub mod refresh;
pub mod seccomp;

pub use probe::JailState;
pub fn find_bwrap(path: Option<&str>) -> Option<std::path::PathBuf> { crate::gateway_sandbox::find_bwrap(path) }

use std::ffi::OsString;
use std::path::{Path, PathBuf};

static OVERRIDE_STATE: std::sync::RwLock<Option<probe::JailState>> = std::sync::RwLock::new(None);
static FORCE_JAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INIT_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn state(bwrap_path: Option<&Path>) -> probe::JailState {
    if let Some(state) = OVERRIDE_STATE.read().unwrap().as_ref() {
        return state.clone();
    }
    #[cfg(target_os = "linux")]
    {
        if bwrap_path.is_none() && crate::gateway_sandbox::find_bwrap(None).is_none() {
            return probe::JailState::Fails(format!("{}: it isn't installed", probe::NEEDS_ADMIN));
        }
        probe::JailState::Works
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = bwrap_path;
        probe::JailState::Works
    }
}

pub fn set_state_for_test(state: Option<probe::JailState>) {
    *OVERRIDE_STATE.write().unwrap() = state;
}

/// The actual boot verdict, distinct from a mere installed-bwrap check.
pub fn recorded_probe_state() -> Option<probe::JailState> {
    OVERRIDE_STATE.read().unwrap_or_else(|error| error.into_inner()).clone()
}

/// Publish the real boot probe to every launch point in this daemon process.
pub fn record_probe_state(state: probe::JailState) {
    *OVERRIDE_STATE.write().unwrap() = Some(state);
}

pub fn set_forced_for_test(forced: bool) {
    // Every unit test in this crate shares one process, and so this switch.
    #[cfg(test)]
    assert!(std::env::var_os(RUNS_ALONE).is_some(), "start this test with `if reran_alone() {{ return; }}`");
    FORCE_JAIL.store(forced, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
const RUNS_ALONE: &str = "APEX_TEST_RUNS_ALONE";

/// Runs the calling test again in a process of its own, where this returns
/// false. Returns true once it has passed there, leaving the caller nothing to
/// do. A test that forces the jail in the shared process also jails the bots of
/// whichever tests happen to be running beside it.
#[cfg(all(test, unix))]
pub(crate) fn reran_alone() -> bool {
    if std::env::var_os(RUNS_ALONE).is_some() {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap(), "--include-ignored", "--nocapture"])
        .env(RUNS_ALONE, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Matching no test at all also exits cleanly.
    assert!(output.status.success() && stdout.contains("1 passed"), "{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    true
}

/// The jail's first program is this executable (see `build_spec`), so only a
/// program that answers INIT_ARG can jail bots. The shipped daemon's main
/// calls this before anything else; test programs (including the daemon test
/// fixture) never do, so their bots run unjailed unless a test forces it on.
pub fn this_program_is_the_jail_init() {
    INIT_READY.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn should_jail(access: apex_core::Access) -> bool {
    let init_ready = cfg!(target_os = "linux") && INIT_READY.load(std::sync::atomic::Ordering::SeqCst);
    (init_ready || FORCE_JAIL.load(std::sync::atomic::Ordering::SeqCst)) && !matches!(access, apex_core::Access::Full)
}

pub struct DaemonPurposes {
    pub net: std::sync::Arc<proxy::Internet>,
    pub codex_hook_token: Option<String>,
    pub codex_hook_sender: Option<tokio::sync::mpsc::Sender<tokio::net::UnixStream>>,
}

impl DaemonPurposes {
    pub fn new(net: std::sync::Arc<proxy::Internet>) -> Self {
        Self { net, codex_hook_token: None, codex_hook_sender: None }
    }

    pub fn with_hook(net: std::sync::Arc<proxy::Internet>, token: String, sender: tokio::sync::mpsc::Sender<tokio::net::UnixStream>) -> Self {
        Self { net, codex_hook_token: Some(token), codex_hook_sender: Some(sender) }
    }
}

#[async_trait::async_trait]
impl channel::Purposes for DaemonPurposes {
    async fn proxy(&self, stream: tokio::net::UnixStream) {
        proxy::serve(stream, self.net.as_ref()).await;
    }

    async fn codex_hook(&self, mut stream: tokio::net::UnixStream) {
        use tokio::io::AsyncBufReadExt;
        if let (Some(expected), Some(sender)) = (&self.codex_hook_token, &self.codex_hook_sender) {
            let mut reader = tokio::io::BufReader::new(&mut stream);
            let mut line = String::new();
            if let Ok(Ok(_)) = tokio::time::timeout(std::time::Duration::from_secs(5), reader.read_line(&mut line)).await {
                if line.trim_end() == expected {
                    let _ = sender.send(stream).await;
                }
            }
        }
    }
}

/// The port the forwarder listens on, on the jail's own loopback.
pub const PROXY_PORT: u16 = 18080;
/// The Codex hook's port, always the one after the proxy's.
pub const HOOK_PORT: u16 = PROXY_PORT + 1;
/// Where the daemon's own binary appears, to run the in-jail start-up.
pub const INIT_PATH: &str = "/.apex/init";
/// Where a program living inside a protected host folder (such as `~/.local/bin`)
/// is bound read-only as a single file, without exposing the folder around it.
pub const BIN_DIR: &str = "/.apex/bin";
pub const INIT_ARG: &str = "__jail-init";

/// `/etc` entries beyond the chat sandbox's: names for `getpwuid`, nothing more.
const ACCOUNT_FILES: &[&str] = &["/etc/passwd", "/etc/group"];

#[derive(Debug)]
pub enum JailError {
    Refused(paths::Refused),
    Io(std::io::Error),
    /// A sign-in that can't be handed to the jail, in words for the person.
    Login(String),
}

impl std::fmt::Display for JailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(refused) => refused.fmt(f),
            Self::Io(error) => write!(f, "could not start the agent's sandbox: {error}"),
            Self::Login(message) => f.write_str(message),
        }
    }
}

impl From<std::io::Error> for JailError { fn from(error: std::io::Error) -> Self { Self::Io(error) } }
impl From<paths::Refused> for JailError { fn from(refused: paths::Refused) -> Self { Self::Refused(refused) } }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind { pub source: PathBuf, pub target: PathBuf, pub writable: bool }

#[derive(Debug, Clone)]
pub struct JailSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The real `$HOME`, where `private_home` appears.
    pub home: PathBuf,
    pub private_home: PathBuf,
    /// Project and mounts, already through `paths::check_writable` if writable.
    pub folders: Vec<Bind>,
    /// Deck's own folders inside the data folder, bound writable at their own
    /// path: the copy or task checkout the launch runs in or is about to make.
    pub writable: Vec<Bind>,
    /// PATH folders and provider or runtime install folders.
    pub read_only: Vec<PathBuf>,
    /// Never bound, under any name: a folder showing any of these stops the launch.
    pub protected: Vec<PathBuf>,
    /// Deck's own pieces of those, bound last: attachments, session history.
    pub restored: Vec<Bind>,
    pub init: PathBuf,
    pub path: OsString,
    pub provider_env: Vec<(String, OsString)>,
    /// Set by `launch::jailed_command`, which owns both fds.
    pub seccomp_fd: i32,
    pub control_fd: i32,
}

fn bind(out: &mut Vec<OsString>, item: &Bind) {
    out.push(if item.writable { "--bind" } else { "--ro-bind" }.into());
    out.push(item.source.clone().into());
    out.push(item.target.clone().into());
}

/// `is_dir` is `None` for a path that doesn't exist, so tests need no real tree.
/// Refused when a folder holds protected content, so no launch skips the check.
pub fn bwrap_args(spec: &JailSpec, mounts: &paths::Mounts, is_dir: impl Fn(&Path) -> Option<bool>) -> Result<Vec<OsString>, paths::Refused> {
    // A daemon running as root would otherwise hand the bot every capability.
    let mut out: Vec<OsString> = [
        "--cap-drop", "ALL", "--die-with-parent", "--unshare-pid", "--unshare-ipc", "--unshare-uts",
        "--unshare-cgroup", "--unshare-net", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/tmp",
    ].map(OsString::from).into();
    out.extend(["--seccomp".into(), spec.seccomp_fd.to_string().into()]);
    let clean = |folder: &Path| paths::check_read(folder, &spec.protected, mounts).is_ok() && is_dir(folder).is_some();
    for system in crate::gateway_sandbox::SYSTEM_RO_PATHS.iter().chain(ACCOUNT_FILES) {
        if clean(Path::new(system)) {
            out.extend(["--ro-bind".into(), (*system).into(), (*system).into()]);
        }
    }
    out.extend(["--ro-bind".into(), spec.init.clone().into(), INIT_PATH.into()]);
    bind(&mut out, &Bind { source: spec.private_home.clone(), target: spec.home.clone(), writable: true });
    for folder in &spec.read_only {
        if clean(folder) {
            out.extend(["--ro-bind".into(), folder.clone().into(), folder.clone().into()]);
        }
    }
    for folder in &spec.folders {
        paths::check_read(&folder.source, &spec.protected, mounts)?;
        bind(&mut out, folder);
    }
    // Deck's own folders inside the data folder: the copy or task checkout this
    // launch runs in or creates. `build_spec` checked each one for its launch.
    for item in &spec.writable {
        bind(&mut out, item);
    }
    for item in &spec.restored {
        bind(&mut out, item);
    }
    out.extend(["--remount-ro".into(), "/".into()]);
    out.extend(["--chdir".into(), spec.cwd.clone().into(), "--".into()]);
    out.extend([INIT_PATH.into(), INIT_ARG.into(), spec.control_fd.to_string().into(), PROXY_PORT.to_string().into()]);
    out.push(spec.program.clone().into());
    out.extend(spec.args.iter().map(OsString::from));
    Ok(out)
}

/// The shared `.git` folder of a linked worktree at `checkout`. `None` for an
/// empty folder not yet made a worktree, an ordinary repository, or anything
/// that doesn't hold together. The checkout's `.git` file is the bot's to
/// rewrite, so it is only believed when the folder it names is
/// `<common>/worktrees/<name>` and that folder names this checkout back: the
/// bot can't point the jail at a folder it couldn't already write.
pub fn linked_git_common(checkout: &Path) -> Option<PathBuf> {
    let checkout = checkout.canonicalize().ok()?;
    let text = std::fs::read_to_string(checkout.join(".git")).ok()?;
    let gitdir = Path::new(text.lines().next()?.strip_prefix("gitdir:")?.trim());
    let gitdir = if gitdir.is_absolute() { gitdir.to_path_buf() } else { checkout.join(gitdir) };
    let gitdir = gitdir.canonicalize().ok()?;
    let back = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    if Path::new(back.trim()).canonicalize().ok()? != checkout.join(".git") { return None; }
    let common = std::fs::read_to_string(gitdir.join("commondir")).ok()?;
    let common = Path::new(common.trim());
    let common = if common.is_absolute() { common.to_path_buf() } else { gitdir.join(common) };
    let common = common.canonicalize().ok()?;
    (gitdir.parent()? == common.join("worktrees")).then_some(common)
}

/// The Git folders a writable launch in `cwd` (resolved: `real`) needs from
/// outside it, and whether Git has to look across a mount to find them.
///
/// A project that is a subfolder of a repository needs that repository's
/// `.git`; a linked worktree — a bot copy, a task checkout, or one the person
/// made beside their project — needs its `.git` pointer and the shared `.git`
/// it names. Nothing else of the repository comes in. Each is checked as a
/// project folder would be, and the repository's own work tree has to be one
/// too, so a dotfiles repository at home, or one holding the data folder, brings
/// nothing: Git there simply finds no repository, as before.
fn repository_binds(cwd: &Path, real: &Path, guard: &paths::Guard, mounts: &paths::Mounts) -> (Vec<Bind>, bool) {
    let none = (Vec::new(), false);
    for top in real.ancestors() {
        let dot = top.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else { continue };
        // Bound where Git, walking up from the launch's own path, will look.
        let up = real.strip_prefix(top).map(|rest| rest.components().count()).unwrap_or(0);
        let Some(seen) = cwd.ancestors().nth(up).map(|top| top.join(".git")) else { return none };
        let above = top != real;
        if meta.is_dir() {
            if !above || paths::check_writable(top, guard, mounts).is_err() { return none; }
            return (vec![Bind { source: dot, target: seen, writable: true }], true);
        }
        if !meta.is_file() { return none; }
        let Some(common) = linked_git_common(top) else { return none };
        if paths::check_writable(&common, guard, mounts).is_err() { return none; }
        // A repository's `.git` speaks for the checkout around it.
        if common.file_name() == Some(std::ffi::OsStr::new(".git"))
            && common.parent().is_some_and(|main| paths::check_writable(main, guard, mounts).is_err()) {
            return none;
        }
        let mut out = Vec::new();
        if above { out.push(Bind { source: dot, target: seen, writable: false }); }
        out.push(Bind { source: common.clone(), target: common, writable: true });
        return (out, above);
    }
    none
}

/// Names that hand a bot a way out, whatever a provider's settings ask for.
fn blocked(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    name.starts_with("APEX_") || name.starts_with("LD_")
        || matches!(name.as_str(), "SSH_AUTH_SOCK" | "DBUS_SESSION_BUS_ADDRESS" | "XDG_RUNTIME_DIR"
            | "DISPLAY" | "WAYLAND_DISPLAY" | "XAUTHORITY" | "HTTP_PROXY" | "NO_PROXY"
            | "HTTPS_PROXY" | "ALL_PROXY" | "PATH" | "HOME" | "BASH_ENV" | "ENV")
}

/// The whole environment. The caller clears the inherited one first.
pub fn jail_env(spec: &JailSpec) -> Vec<(String, OsString)> {
    let proxy = format!("http://127.0.0.1:{PROXY_PORT}");
    let mut out: Vec<(String, OsString)> = vec![
        ("PATH".into(), spec.path.clone()),
        ("HOME".into(), spec.home.clone().into()),
        ("TMPDIR".into(), "/tmp".into()),
        ("TERM".into(), "dumb".into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("NO_COLOR".into(), "1".into()),
        ("SSL_CERT_FILE".into(), "/etc/ssl/certs/ca-certificates.crt".into()),
        ("NODE_USE_ENV_PROXY".into(), "1".into()),
    ];
    for name in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY"] {
        out.push((name.into(), proxy.clone().into()));
    }
    for name in ["NO_PROXY", "no_proxy"] {
        out.push((name.into(), "127.0.0.1,localhost".into()));
    }
    out.extend(spec.provider_env.iter().filter(|(name, _)| !blocked(name)).cloned());
    out
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() { return false; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    { true }
}

fn is_bare_program(program: &Path) -> bool {
    !program.is_absolute()
        && matches!(
            program.components().collect::<Vec<_>>().as_slice(),
            [std::path::Component::Normal(_)]
        )
}

/// Finds `program` on the host, returning `(found_path, canonical_path)`.
/// Bare names are searched in `path`; paths with a separator resolve directly.
fn resolve_program(program: &Path, cwd: &Path, path: &std::ffi::OsStr) -> Option<(PathBuf, PathBuf)> {
    if !is_bare_program(program) {
        let candidate = if program.is_absolute() { program.to_path_buf() } else { cwd.join(program) };
        let canonical = candidate.canonicalize().ok()?;
        return std::fs::metadata(&canonical).ok().is_some_and(|m| m.is_file()).then_some((candidate, canonical));
    }
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            let candidate = dir.join(program);
            if !is_executable_file(&candidate) { return None; }
            let canonical = candidate.canonicalize().ok()?;
            std::fs::metadata(&canonical).ok().is_some_and(|m| m.is_file()).then_some((candidate, canonical))
        })
}

fn plain_file_name(path: &Path) -> Option<std::ffi::OsString> {
    let name = path.file_name()?;
    let text = name.to_str()?;
    (!text.is_empty() && text != "." && text != ".." && !text.contains('/') && !text.contains('\0'))
        .then(|| name.to_os_string())
}

fn check_bindable_file(
    canonical: &Path,
    home: &Path,
    data_dir: &Path,
    protected: &[PathBuf],
    mounts: &paths::Mounts,
    require_exec: bool,
) -> Result<(), JailError> {
    paths::check_bindable_file(canonical, home, data_dir, protected, mounts)?;
    if require_exec {
        if !is_executable_file(canonical) {
            return Err(JailError::Refused(paths::Refused(canonical.to_path_buf())));
        }
    } else if !std::fs::metadata(canonical).ok().is_some_and(|m| m.is_file()) {
        return Err(JailError::Refused(paths::Refused(canonical.to_path_buf())));
    }
    Ok(())
}

fn read_small_regular_file(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::Read;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// When the resolved program (or its symlink target) lives outside the clean
/// directories `bwrap_args` will mount — e.g. under `~/.local/bin` or `~/.grok` —
/// bind just that executable file (and Muse's sibling versioned binary, if any)
/// read-only under `/.apex/bin/` on the jail's clean root tmpfs.
fn bind_program_if_needed(
    program: &Path,
    resolved_program: Option<&(PathBuf, PathBuf)>,
    read_only: &[PathBuf],
    folders: &[Bind],
    own: &[Bind],
    protected: &[PathBuf],
    mounts: &paths::Mounts,
    home: &Path,
    data_dir: &Path,
    restored: &mut Vec<Bind>,
) -> Result<PathBuf, JailError> {
    let Some((found, canonical)) = resolved_program else {
        return Ok(program.to_path_buf());
    };
    let mut clean_dirs: Vec<PathBuf> = Vec::new();
    for sys in crate::gateway_sandbox::SYSTEM_RO_PATHS {
        let dir = Path::new(sys);
        if dir.is_dir() && paths::check_read(dir, protected, mounts).is_ok() {
            clean_dirs.push(dir.to_path_buf());
            clean_dirs.push(paths::resolved(dir));
        }
    }
    for dir in read_only {
        if paths::check_read(dir, protected, mounts).is_ok() {
            clean_dirs.push(dir.clone());
            clean_dirs.push(paths::resolved(dir));
        }
    }
    for bind in folders.iter().chain(own.iter()) {
        if bind.source == bind.target && bind.source.is_dir() {
            clean_dirs.push(bind.source.clone());
            clean_dirs.push(paths::resolved(&bind.source));
        }
    }
    let dir_covered = |dir_path: &Path| {
        let real = paths::resolved(dir_path);
        clean_dirs.iter().any(|dir| dir_path.starts_with(dir) || real.starts_with(dir))
    };
    let found_covered = found.parent().is_some_and(dir_covered);
    let canonical_covered = clean_dirs.iter().any(|dir| canonical.starts_with(dir));
    if found_covered && canonical_covered {
        return Ok(program.to_path_buf());
    }
    check_bindable_file(canonical, home, data_dir, protected, mounts, true)?;
    let name = plain_file_name(program)
        .or_else(|| plain_file_name(canonical))
        .ok_or_else(|| JailError::Refused(paths::Refused(canonical.clone())))?;
    let bin_dir = Path::new(BIN_DIR);
    let target = bin_dir.join(&name);
    restored.push(Bind { source: canonical.clone(), target: target.clone(), writable: false });
    if name == std::ffi::OsStr::new("muse") {
        if let Some(parent) = canonical.parent() {
            let version_path = parent.join(".muse-version");
            if let Ok(version_real) = version_path.canonicalize() {
                check_bindable_file(&version_real, home, data_dir, protected, mounts, false)?;
                if let Some(raw) = read_small_regular_file(&version_real, 64) {
                    let version = raw.trim();
                    if !version.is_empty()
                        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
                    {
                        restored.push(Bind {
                            source: version_real,
                            target: bin_dir.join(".muse-version"),
                            writable: false,
                        });
                        let muse_bin = parent.join(format!("muse-bin-{version}"));
                        if let Ok(muse_bin_real) = muse_bin.canonicalize() {
                            check_bindable_file(&muse_bin_real, home, data_dir, protected, mounts, true)?;
                            restored.push(Bind {
                                source: muse_bin_real,
                                target: bin_dir.join(format!("muse-bin-{version}")),
                                writable: false,
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(target)
}

pub fn build_spec(
    program: &Path,
    args: &[String],
    cwd: &Path,
    access: apex_core::Access,
    backend: Option<&apex_core::Backend>,
    home: &Path,
    data_dir: &Path,
    room: &str,
    bot: &str,
    path: &std::ffi::OsStr,
    attachment_roots: &[PathBuf],
    read_only_extra: &[PathBuf],
    writable_extra: &[PathBuf],
) -> Result<JailSpec, JailError> {
    let mounts = paths::Mounts::current()?;
    let protected = paths::standard_protected(home, data_dir);
    let resolved_program = resolve_program(program, cwd, path);

    let writable = matches!(access, apex_core::Access::Ask | apex_core::Access::Edits);
    // The folders inside the data folder this launch may write: the empty work
    // tree a copy or a task checkout is about to be created in. They have to
    // exist, because a jail can only expose a folder that does.
    let mut own: Vec<PathBuf> = Vec::new();
    // Folders outside the data folder Deck's own Git is about to create a
    // worktree in, beside the project. Checked below exactly like a project.
    let mut outside: Vec<PathBuf> = Vec::new();
    if writable {
        let data = data_dir.canonicalize().unwrap_or_else(|_| data_dir.to_path_buf());
        for folder in writable_extra {
            let folder = folder.canonicalize()?;
            if !folder.starts_with(&data) && !data.starts_with(&folder) {
                outside.push(folder);
                continue;
            }
            // Only the checkout Deck makes for itself: a copy's work tree or a
            // task's worktree. Keys, sessions and the records beside a checkout
            // are not that shape, so no caller can open them here.
            match paths::deck_checkout(&data, &folder) {
                Some(folder) => own.push(folder),
                None => return Err(JailError::Login(format!("{} is not a checkout this launch may write in the data folder.", folder.display()))),
            }
        }
    }
    // True when the launch runs inside its own copy or task checkout. That
    // folder is inside the protected data folder, so it is bound with Deck's own
    // folders below rather than as a project folder `bwrap_args` refuses.
    let mut in_own = false;
    // A copy or task checkout is a linked Git worktree: its history, index and
    // refs live in the project's `.git`, outside the checkout. Git inside the
    // checkout needs that one folder, never the project's files.
    let mut git_binds: Vec<Bind> = Vec::new();
    let mut across_filesystems = false;
    if writable {
        // Taint before any check that could fail, per spec: on disk before jail starts.
        // Must not start jail if taint write fails (Task 6)
        mark_tainted(data_dir, cwd).map_err(|e| JailError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;
        let path_dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
        let mut executables = Vec::new();
        if let Some((found, canonical)) = &resolved_program {
            let found_in_path = found.parent().is_some_and(|parent| {
                let parent_real = paths::resolved(parent);
                path_dirs.iter().filter(|d| !d.as_os_str().is_empty()).any(|dir| {
                    parent == dir || parent_real == paths::resolved(dir)
                })
            });
            // Protect host CLI binaries (any bot backend launch or any PATH-resolved
            // command) from being overwritten inside a writable project folder, while
            // still allowing explicit project-local check/setup executables to run.
            if backend.is_some() || is_bare_program(program) || found_in_path {
                executables.push(found.clone());
                if canonical != found { executables.push(canonical.clone()); }
            }
        }
        let cwd_real = paths::resolved(cwd);
        let guard = paths::Guard {
            home: home.to_path_buf(),
            protected: protected.clone(),
            path_dirs,
            executables,
            // A turn inside a bot copy runs in `<data>/bot-copies/<thread>/<bot>/work`.
            // Deck's own Git also runs in, or creates, the copy or task folder it
            // names. Either way, that one folder is inside the data folder the
            // guard protects, and it is the folder the launch is let into.
            own_folder: own.iter().find(|folder| cwd.starts_with(folder) || cwd_real.starts_with(folder)).cloned()
                .or_else(|| paths::copy_work(data_dir, room, bot)),
        };
        let real = paths::check_writable(cwd, &guard, &mounts)?;
        in_own = guard.own_folder.as_deref().map(paths::resolved).is_some_and(|folder| real.starts_with(folder));
        // Checked as a project folder: no exception for anything protected.
        let plain = paths::Guard { own_folder: None, ..guard.clone() };
        (git_binds, across_filesystems) = repository_binds(cwd, &real, &plain, &mounts);
        for folder in &own {
            let opening = paths::Guard { own_folder: Some(folder.clone()), ..guard.clone() };
            paths::check_writable(folder, &opening, &mounts)?;
        }
        for folder in &outside {
            paths::check_writable(folder, &plain, &mounts)?;
        }
    } else {
        paths::check_read(cwd, &protected, &mounts)?;
    }

    let project = Bind { source: cwd.to_path_buf(), target: cwd.to_path_buf(), writable };
    let mut own: Vec<Bind> = own.into_iter().map(|folder| Bind { source: folder.clone(), target: folder, writable: true }).collect();
    let mut folders = if in_own {
        if !own.iter().any(|item| paths::resolved(&item.source) == paths::resolved(&project.source)) { own.push(project); }
        Vec::new()
    } else {
        vec![project]
    };
    folders.extend(outside.into_iter().map(|folder| Bind { source: folder.clone(), target: folder, writable: true }));
    folders.extend(git_binds);

    let safe_room = folder_name(room);
    let safe_bot = folder_name(bot);
    let mut private_home = data_dir.join("jail-homes").join(&safe_room).join(&safe_bot);
    let mut provider_env = Vec::new();

    if let Some(backend) = backend {
        let values = home::HomeValues {
            cwd: cwd.to_string_lossy().into_owned(),
            effort: None,
            host: home::HostPaths::from_env(home),
        };
        let jail_home = home::prepare(data_dir, room, bot, backend, &values)?;
        private_home = jail_home.path().to_path_buf();
        provider_env = jail_home.env().to_vec();
    } else {
        std::fs::create_dir_all(&private_home)?;
    }
    if across_filesystems {
        // The repository's `.git` is its own mount above the project's, and Git
        // stops looking for it at a mount boundary unless told otherwise.
        provider_env.push(("GIT_DISCOVERY_ACROSS_FILESYSTEM".into(), "1".into()));
    }

    let mut read_only = Vec::new();
    for entry in std::env::split_paths(path) {
        if entry.is_dir() {
            read_only.push(entry);
        }
    }
    read_only.extend_from_slice(read_only_extra);

    let mut restored = Vec::new();
    for root in attachment_roots {
        if root.is_dir() {
            restored.push(Bind {
                source: root.clone(),
                target: root.clone(),
                writable: false,
            });
        }
    }
    let spec_program = bind_program_if_needed(
        program,
        resolved_program.as_ref(),
        &read_only,
        &folders,
        &own,
        &protected,
        &mounts,
        home,
        data_dir,
        &mut restored,
    )?;

    let init = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(INIT_PATH));

    Ok(JailSpec {
        program: spec_program,
        args: args.to_vec(),
        cwd: cwd.to_path_buf(),
        home: home.to_path_buf(),
        private_home,
        folders,
        writable: own,
        read_only,
        protected,
        restored,
        init,
        path: path.to_os_string(),
        provider_env,
        seccomp_fd: -1,
        control_fd: -1,
    })
}

fn folder_name(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(*c, '-' | '_')).collect()
}

// ---- Task 8 taint / Full-gate: single copy in apex-core/folder_trust.rs ----
const TRUST_FILE: &str = "folder-trust.json";
fn trust_path(data_dir: &std::path::Path) -> std::path::PathBuf { data_dir.join(TRUST_FILE) }

pub fn mark_tainted(data_dir: &std::path::Path, folder: &std::path::Path) -> Result<(), String> {
    apex_core::folder_trust::mark_tainted(data_dir, folder)
}
pub fn check_full_allowed(data_dir: &std::path::Path, folder: &std::path::Path) -> Result<(), String> {
    apex_core::folder_trust::check_full_allowed(data_dir, folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> JailSpec {
        let home = PathBuf::from("/fake/me");
        let data = home.join(".local/share/apex");
        JailSpec {
            program: "/usr/bin/claude".into(),
            args: vec!["-p".into(), "hi".into()],
            cwd: home.join("work/app"),
            home: home.clone(),
            private_home: data.join("jail-homes/r/b"),
            folders: vec![Bind { source: home.join("work/app"), target: home.join("work/app"), writable: true }],
            writable: vec![],
            read_only: vec!["/opt/node/bin".into(), home.join(".ssh/bin")],
            protected: paths::standard_protected(&home, &data),
            restored: vec![Bind { source: data.join("attachments"), target: data.join("attachments"), writable: false }],
            init: "/usr/local/bin/apex-daemon".into(),
            path: "/usr/bin:/opt/node/bin".into(),
            provider_env: vec![("ANTHROPIC_API_KEY".into(), "k".into())],
            seccomp_fd: 11,
            control_fd: 12,
        }
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn all_dirs(path: &Path) -> Option<bool> { let _ = path; Some(true) }

    fn none() -> paths::Mounts { paths::Mounts::default() }

    fn position(args: &[String], item: &str) -> Option<usize> { args.iter().position(|a| a == item) }

    #[test]
    fn every_process_boundary_flag_is_there() {
        let args = strings(&bwrap_args(&spec(), &none(), all_dirs).unwrap());
        for flag in ["--die-with-parent", "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--unshare-cgroup", "--unshare-net"] {
            assert!(args.iter().any(|a| a == flag), "{flag}");
        }
        assert!(args.windows(2).any(|w| w == ["--cap-drop", "ALL"]));
        assert!(args.windows(2).any(|w| w == ["--proc", "/proc"]));
        assert!(args.windows(2).any(|w| w == ["--dev", "/dev"]));
        assert!(args.windows(2).any(|w| w == ["--seccomp", "11"]));
        assert!(!args.iter().any(|a| a == "--new-session"), "group stop needs setsid() instead");
        assert!(!args.iter().any(|a| a == "--share-net"));
    }

    #[test]
    fn the_program_runs_through_init_after_the_separator() {
        let args = strings(&bwrap_args(&spec(), &none(), all_dirs).unwrap());
        let split = position(&args, "--").unwrap();
        assert_eq!(args[split + 1..], [INIT_PATH, INIT_ARG, "12", "18080", "/usr/bin/claude", "-p", "hi"]);
    }

    #[test]
    fn a_read_only_folder_overlapping_a_protected_path_is_not_bound() {
        let args = strings(&bwrap_args(&spec(), &none(), all_dirs).unwrap());
        assert!(args.iter().any(|a| a == "/opt/node/bin"));
        assert!(!args.iter().any(|a| a == "/fake/me/.ssh/bin"));
    }

    #[test]
    fn a_folder_holding_protected_content_stops_the_launch() {
        let mut spec = spec();
        spec.folders = vec![Bind { source: "/fake/me".into(), target: "/fake/me".into(), writable: false }];
        assert!(bwrap_args(&spec, &none(), all_dirs).is_err());
        let mounts = paths::Mounts::parse("1 0 8:1 /fake/me /alt rw - ext4 d rw\n2 0 8:1 /fake/me /fake/me rw - ext4 d rw\n").unwrap();
        spec.folders = vec![Bind { source: "/alt".into(), target: "/project".into(), writable: false }];
        assert!(bwrap_args(&spec, &mounts, all_dirs).is_err());
    }

    #[test]
    fn a_protected_folder_can_not_be_the_project() {
        let mut spec = spec();
        spec.folders = vec![Bind { source: "/fake/me/.ssh".into(), target: "/fake/me/.ssh".into(), writable: false }];
        assert!(bwrap_args(&spec, &none(), all_dirs).is_err());
    }

    #[test]
    fn nothing_is_mounted_over_a_bound_folder_to_hide_it() {
        let args = strings(&bwrap_args(&spec(), &none(), all_dirs).unwrap());
        assert_eq!(args.iter().filter(|a| *a == "--tmpfs").count(), 1, "/tmp only");
        assert!(!args.iter().any(|a| a == "/dev/null"));
    }

    #[test]
    fn attachments_come_in_after_the_private_home() {
        let args = strings(&bwrap_args(&spec(), &none(), all_dirs).unwrap());
        let home = position(&args, "/fake/me").unwrap();
        let back = position(&args, "/fake/me/.local/share/apex/attachments").unwrap();
        assert!(home < back);
    }

    #[test]
    fn nothing_blocked_reaches_the_environment() {
        let mut spec = spec();
        for name in ["SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR", "DISPLAY",
                     "WAYLAND_DISPLAY", "APEX_DECK_BIN", "APEX_DECK_PHONE_SOCKET", "LD_PRELOAD", "HTTPS_PROXY"] {
            spec.provider_env.push((name.into(), "/evil".into()));
        }
        let env = jail_env(&spec);
        assert!(env.iter().any(|(n, _)| n == "ANTHROPIC_API_KEY"));
        assert!(!env.iter().any(|(_, v)| v == "/evil"));
        let names = env.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
        assert!(names.contains(&"NO_PROXY") && names.contains(&"PATH"));
    }

    /// A spec for a turn in `work`, the room and bot being the ones the host
    /// names a copy after.
    fn spec_for(work: &Path, data: &Path, room: &str, bot: &str) -> Result<JailSpec, JailError> {
        spec_writing(work, data, room, bot, &[])
    }

    /// A spec for a launch that may also write `writable` in the data folder:
    /// Deck's own Git, running in a project and creating a copy or task checkout.
    fn spec_writing(work: &Path, data: &Path, room: &str, bot: &str, writable: &[PathBuf]) -> Result<JailSpec, JailError> {
        build_spec(
            Path::new("/usr/bin/claude"), &[], work, apex_core::Access::Edits, None,
            &data.parent().unwrap().parent().unwrap().parent().unwrap(), data, room, bot,
            std::ffi::OsStr::new("/usr/bin"), &[], &[], writable,
        )
    }

    #[test]
    fn deck_may_create_the_checkout_it_names_and_nothing_else_in_the_data_folder() {
        // Deck's own Git runs in the project and creates an empty folder inside
        // the data folder. Only that checkout may be named; the records beside
        // it, keys and sessions can't be.
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-checkout", std::process::id()));
        let data = root.join("me/.local/share/apex");
        let project = root.join("me/project");
        let task = data.join("apex-agent/tasks/task1");
        let checkout = task.join("worktree");
        for folder in [&project, &checkout, &data.join("keys")] { std::fs::create_dir_all(folder).unwrap(); }

        let spec = spec_writing(&project, &data, "project-operations", "7", &[checkout.clone()]).unwrap();
        // The empty folder is bound writable at its own path, so `git worktree
        // add` writes it on the real disk rather than inside the jail.
        let checkout = checkout.canonicalize().unwrap();
        assert_eq!(spec.writable, vec![Bind { source: checkout.clone(), target: checkout.clone(), writable: true }]);
        // Later Git in that checkout runs with it as its folder: still only it.
        let inside = spec_writing(&checkout, &data, "project-operations", "7", &[checkout.clone()]).unwrap();
        assert!(inside.folders.is_empty());
        assert_eq!(inside.writable, vec![Bind { source: checkout.clone(), target: checkout.clone(), writable: true }]);
        assert!(bwrap_args(&inside, &none(), all_dirs).is_ok());
        for refused in [data.clone(), data.join("keys"), task.clone(), data.join("sessions")] {
            assert!(spec_writing(&project, &data, "project-operations", "7", &[refused.clone()]).is_err(), "{refused:?}");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_bot_copys_work_tree_launches_and_its_neighbours_do_not() {
        // The host makes a copy at `<data>/bot-copies/<thread>/<bot>/work`, so the
        // launch has to let that one folder in where it refuses the rest.
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-copy", std::process::id()));
        let data = root.join("me/.local/share/apex");
        let mine = data.join("bot-copies/t1/bot1/work");
        let theirs = data.join("bot-copies/t1/bot2/work");
        for folder in [&mine, &theirs, &data.join("keys")] { std::fs::create_dir_all(folder).unwrap(); }

        // The whole launch, mounts included: the work tree is inside the data
        // folder `bwrap_args` refuses, so it must arrive as Deck's own folder.
        let spec = spec_for(&mine, &data, "t1", "bot1").unwrap();
        let real = mine.clone();
        assert!(spec.folders.is_empty());
        assert_eq!(spec.writable, vec![Bind { source: real.clone(), target: real.clone(), writable: true }]);
        let args = strings(&bwrap_args(&spec, &none(), all_dirs).unwrap());
        assert!(args.windows(3).any(|w| w == ["--bind", real.to_str().unwrap(), real.to_str().unwrap()]));
        assert!(!args.iter().any(|arg| arg == data.to_str().unwrap() || arg == theirs.to_str().unwrap()));
        assert!(spec_for(&theirs, &data, "t1", "bot1").is_err());
        assert!(spec_for(&mine, &data, "t1", "bot2").is_err());

        // Once it is a worktree, its project's `.git` comes along, and nothing
        // else of the project; a `.git` file the bot rewrote brings nothing.
        let project = root.join("me/work/app");
        let common = project.join(".git");
        let link = common.join("worktrees/work");
        std::fs::create_dir_all(&link).unwrap();
        std::fs::write(mine.join(".git"), format!("gitdir: {}\n", link.display())).unwrap();
        std::fs::write(link.join("gitdir"), format!("{}\n", mine.join(".git").display())).unwrap();
        std::fs::write(link.join("commondir"), "../..\n").unwrap();
        let common = common.canonicalize().unwrap();
        let spec = spec_for(&mine, &data, "t1", "bot1").unwrap();
        assert_eq!(spec.folders, vec![Bind { source: common.clone(), target: common.clone(), writable: true }]);
        assert!(bwrap_args(&spec, &none(), all_dirs).is_ok());
        let elsewhere = root.join("me/Documents/worktrees/work");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("commondir"), "../..\n").unwrap();
        std::fs::write(mine.join(".git"), format!("gitdir: {}\n", elsewhere.display())).unwrap();
        assert!(spec_for(&mine, &data, "t1", "bot1").unwrap().folders.is_empty());
        std::fs::write(mine.join(".git"), format!("gitdir: {}\n", data.join("keys").display())).unwrap();
        assert!(spec_for(&mine, &data, "t1", "bot1").unwrap().folders.is_empty());
        assert!(spec_for(&data.join("keys"), &data, "t1", "bot1").is_err());
        assert!(spec_for(&data, &data, "t1", "bot1").is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    fn git_env(spec: &JailSpec) -> bool {
        spec.provider_env.iter().any(|(name, value)| name == "GIT_DISCOVERY_ACROSS_FILESYSTEM" && value == "1")
    }

    #[test]
    fn a_project_inside_a_repository_brings_only_that_repositorys_git() {
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-repo", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("me/.local/share/apex");
        let repo = root.join("me/work/repo");
        let sub = repo.join("packages/app");
        for folder in [&data, &sub, &repo.join(".git"), &root.join("me/.ssh")] { std::fs::create_dir_all(folder).unwrap(); }
        let (root, repo, sub) = (root.canonicalize().unwrap(), repo.canonicalize().unwrap(), sub.canonicalize().unwrap());
        let dot = repo.join(".git");

        // The repository itself is the project: its `.git` is already inside.
        let whole = spec_for(&repo, &data, "r", "b").unwrap();
        assert_eq!(whole.folders, vec![Bind { source: repo.clone(), target: repo.clone(), writable: true }]);
        assert!(!git_env(&whole));
        // A folder inside it gets the `.git` above, and none of its neighbours.
        let inner = spec_for(&sub, &data, "r", "b").unwrap();
        assert_eq!(inner.folders, vec![
            Bind { source: sub.clone(), target: sub.clone(), writable: true },
            Bind { source: dot.clone(), target: dot.clone(), writable: true },
        ]);
        assert!(git_env(&inner));
        assert!(bwrap_args(&inner, &none(), all_dirs).is_ok());

        // A dotfiles repository at home would bring home's history: nothing comes.
        std::fs::create_dir_all(root.join("me/.git")).unwrap();
        let loose = root.join("me/notes");
        std::fs::create_dir_all(&loose).unwrap();
        let spec = spec_for(&loose, &data, "r", "b").unwrap();
        assert_eq!(spec.folders.len(), 1, "only the project: {:?}", spec.folders);
        assert!(!git_env(&spec));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_worktree_beside_its_project_brings_the_shared_git_and_deck_may_make_one() {
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-beside", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("me/.local/share/apex");
        let repo = root.join("me/work/repo");
        let wt = root.join("me/work/repo-worktrees/feat");
        let link = repo.join(".git/worktrees/feat");
        for folder in [&data, &wt.join("src"), &link, &root.join("me/.ssh")] { std::fs::create_dir_all(folder).unwrap(); }
        let (root, repo, wt) = (root.canonicalize().unwrap(), repo.canonicalize().unwrap(), wt.canonicalize().unwrap());
        let common = repo.join(".git");
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", common.join("worktrees/feat").display())).unwrap();
        std::fs::write(common.join("worktrees/feat/gitdir"), format!("{}\n", wt.join(".git").display())).unwrap();
        std::fs::write(common.join("worktrees/feat/commondir"), "../..\n").unwrap();

        let spec = spec_for(&wt, &data, "r", "b").unwrap();
        assert_eq!(spec.folders, vec![
            Bind { source: wt.clone(), target: wt.clone(), writable: true },
            Bind { source: common.clone(), target: common.clone(), writable: true },
        ]);
        // From a folder inside the worktree, Git also needs the pointer above it.
        let src = wt.join("src");
        let inner = spec_for(&src, &data, "r", "b").unwrap();
        assert!(inner.folders.contains(&Bind { source: wt.join(".git"), target: wt.join(".git"), writable: false }));
        assert!(inner.folders.contains(&Bind { source: common.clone(), target: common.clone(), writable: true }));
        assert!(git_env(&inner));

        // Deck's own Git may be handed the empty folder it is about to fill
        // beside the project, checked like a project: never home or a login folder.
        let next = root.join("me/work/repo-worktrees/next");
        std::fs::create_dir_all(&next).unwrap();
        let making = spec_writing(&repo, &data, "project-operations", "1", &[next.clone()]).unwrap();
        assert!(making.folders.contains(&Bind { source: next.clone(), target: next.clone(), writable: true }));
        assert!(making.writable.is_empty());
        for refused in [root.join("me"), root.join("me/.ssh"), root.join("me/.local")] {
            assert!(spec_writing(&repo, &data, "project-operations", "1", &[refused.clone()]).is_err(), "{refused:?}");
        }

        // A pointer the bot rewrote to a folder that doesn't name it back brings nothing.
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", root.join("me/.ssh").display())).unwrap();
        assert_eq!(spec_for(&wt, &data, "r", "b").unwrap().folders.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn programs_in_protected_path_dirs_are_bound_individually_under_apex_bin() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-protected-bin", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("me");
        let data = home.join(".local/share/apex");
        let local_bin = home.join(".local/bin");
        let claude_ver = home.join(".local/share/claude/versions");
        let grok_dl = home.join(".grok/downloads");
        let grok_bin = home.join(".grok/bin");
        let project = home.join("work/app");
        for dir in [&data, &local_bin, &claude_ver, &grok_dl, &grok_bin, &project, &home.join(".ssh")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let make_exec = |p: &Path, body: &str| {
            std::fs::write(p, body).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let agy = local_bin.join("agy");
        make_exec(&agy, "#!/bin/sh\necho ok\n");
        let claude_real = claude_ver.join("2.1.331");
        make_exec(&claude_real, "#!/bin/sh\necho claude\n");
        symlink(&claude_real, local_bin.join("claude")).unwrap();
        let grok_real = grok_dl.join("grok-1.0");
        make_exec(&grok_real, "#!/bin/sh\necho grok\n");
        symlink(&grok_real, grok_bin.join("grok")).unwrap();
        symlink(grok_bin.join("grok"), local_bin.join("grok")).unwrap();
        let muse = local_bin.join("muse");
        make_exec(&muse, "#!/bin/sh\necho muse\n");
        std::fs::write(local_bin.join(".muse-version"), "1.4.14-R7\n").unwrap();
        let muse_bin = local_bin.join("muse-bin-1.4.14-R7");
        make_exec(&muse_bin, "#!/bin/sh\necho muse-bin\n");

        let path = std::env::join_paths([&local_bin, Path::new("/usr/bin")]).unwrap();
        let build = |prog: &str| {
            build_spec(
                Path::new(prog), &[], &project, apex_core::Access::Read, None,
                &home, &data, "r", "b", &path, &[], &[], &[],
            )
        };

        // Direct binary in ~/.local/bin
        let agy_spec = build("agy").unwrap();
        assert_eq!(agy_spec.program, PathBuf::from("/.apex/bin/agy"));
        assert!(agy_spec.restored.contains(&Bind {
            source: agy.canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/agy"),
            writable: false,
        }));
        let args = strings(&bwrap_args(&agy_spec, &none(), all_dirs).unwrap());
        assert!(!args.iter().any(|a| a == local_bin.to_str().unwrap()), "must not expose ~/.local/bin folder");
        assert!(args.windows(3).any(|w| w == ["--ro-bind", agy.canonicalize().unwrap().to_str().unwrap(), "/.apex/bin/agy"]));

        // Symlinked binary in ~/.local/share/claude/versions
        let claude_spec = build("claude").unwrap();
        assert_eq!(claude_spec.program, PathBuf::from("/.apex/bin/claude"));
        assert!(claude_spec.restored.contains(&Bind {
            source: claude_real.canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/claude"),
            writable: false,
        }));

        // Double-symlinked binary in ~/.grok/downloads
        let grok_spec = build("grok").unwrap();
        assert_eq!(grok_spec.program, PathBuf::from("/.apex/bin/grok"));
        assert!(grok_spec.restored.contains(&Bind {
            source: grok_real.canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/grok"),
            writable: false,
        }));

        // Muse launcher script brings its validated sibling version + binary
        let muse_spec = build("muse").unwrap();
        assert_eq!(muse_spec.program, PathBuf::from("/.apex/bin/muse"));
        assert!(muse_spec.restored.contains(&Bind {
            source: muse.canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/muse"),
            writable: false,
        }));
        assert!(muse_spec.restored.contains(&Bind {
            source: local_bin.join(".muse-version").canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/.muse-version"),
            writable: false,
        }));
        assert!(muse_spec.restored.contains(&Bind {
            source: muse_bin.canonicalize().unwrap(),
            target: PathBuf::from("/.apex/bin/muse-bin-1.4.14-R7"),
            writable: false,
        }));

        // Symlinks pointing into Deck's data_dir or any protected config/credential dir are refused
        let secret = data.join("keys.sh");
        make_exec(&secret, "#!/bin/sh\n");
        symlink(&secret, local_bin.join("sneaky-data")).unwrap();
        assert!(build("sneaky-data").is_err());

        for (dir_name, link_name) in [
            (".ssh", "sneaky-ssh"),
            (".config", "sneaky-config"),
            (".claude", "sneaky-claude"),
            (".codex", "sneaky-codex"),
            (".gemini", "sneaky-gemini"),
            (".muse", "sneaky-muse"),
            (".grok", "sneaky-grok-auth"),
            (".local/share/other", "sneaky-local-other"),
        ] {
            let dir = home.join(dir_name);
            std::fs::create_dir_all(&dir).unwrap();
            let target = dir.join("secret.sh");
            make_exec(&target, "#!/bin/sh\n");
            symlink(&target, local_bin.join(link_name)).unwrap();
            assert!(build(link_name).is_err(), "expected refused: {dir_name}");
        }

        // Oversized .muse-version is ignored rather than read unboundedly
        std::fs::write(local_bin.join(".muse-version"), "a".repeat(256)).unwrap();
        let muse_oversized = build("muse").unwrap();
        assert!(!muse_oversized.restored.iter().any(|b| b.target == Path::new("/.apex/bin/.muse-version")));

        // Redirecting ~/.local/bin itself via symlink to another protected .local subtree is refused
        let alt_home = root.join("me-symlink");
        let alt_data = alt_home.join(".local/share/apex");
        let alt_secrets = alt_home.join(".local/share/secrets");
        let alt_project = alt_home.join("work/app");
        for dir in [&alt_data, &alt_secrets, &alt_project] {
            std::fs::create_dir_all(dir).unwrap();
        }
        make_exec(&alt_secrets.join("tool"), "#!/bin/sh\n");
        symlink(&alt_secrets, alt_home.join(".local/bin")).unwrap();
        let alt_path = std::env::join_paths([alt_home.join(".local/bin"), PathBuf::from("/usr/bin")]).unwrap();
        assert!(
            build_spec(
                Path::new("tool"), &[], &alt_project, apex_core::Access::Read, None,
                &alt_home, &alt_data, "r", "b", &alt_path, &[], &[], &[],
            ).is_err(),
            "symlinking ~/.local/bin itself to another protected .local subtree must be refused"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn project_local_executables_run_without_rebinding_while_host_clis_stay_protected() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = std::env::temp_dir().join(format!("apex-jail-spec-{}-project-local", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("me");
        let data = home.join(".local/share/apex");
        let project = root.join("project");
        let host_bin = root.join("host-bin");
        let copy_work = data.join("bot-copies/thread1/bot1/work");
        for dir in [&data, &project, &host_bin, &copy_work, &home.join(".ssh")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let make_exec = |p: &Path| {
            std::fs::write(p, "#!/bin/sh\necho ok\n").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let check_fixture = project.join("check-fixture");
        make_exec(&check_fixture);
        let copy_fixture = copy_work.join("check-fixture");
        make_exec(&copy_fixture);
        let path = std::env::join_paths([&host_bin, &PathBuf::from("/usr/bin")]).unwrap();

        // 1. Explicit project-local check executable in writable project passes and keeps its path.
        let spec = build_spec(
            &check_fixture, &[], &project, apex_core::Access::Edits, None,
            &home, &data, "project-operations", "1", &path, &[], &[], &[],
        ).expect("project-local check executable must be allowed in writable project");
        assert_eq!(spec.program, check_fixture);
        assert!(!spec.restored.iter().any(|b| b.target.starts_with(BIN_DIR)));

        // 1b. A PATH entry that is an ancestor of the project does not falsely mark a
        // project-local executable in a subdirectory as a PATH binary.
        let ancestor_path = std::env::join_paths([&root, &host_bin, &PathBuf::from("/usr/bin")]).unwrap();
        let ancestor_spec = build_spec(
            &check_fixture, &[], &project, apex_core::Access::Edits, None,
            &home, &data, "project-operations", "1b", &ancestor_path, &[], &[], &[],
        ).expect("project-local executable under an ancestor PATH entry must still be allowed");
        assert_eq!(ancestor_spec.program, check_fixture);
        assert!(!ancestor_spec.restored.iter().any(|b| b.target.starts_with(BIN_DIR)));

        // 2. Explicit project-local executable in a bot copy worktree (inside data_dir) passes and keeps its path.
        let copy_spec = build_spec(
            &copy_fixture, &[], &copy_work, apex_core::Access::Edits, None,
            &home, &data, "project-operations", "2", &path, &[], &[], &[copy_work.clone()],
        ).expect("project-local check executable in bot copy must be allowed");
        assert_eq!(copy_spec.program, copy_fixture);
        assert!(!copy_spec.restored.iter().any(|b| b.target.starts_with(BIN_DIR)));

        // 2b. Same when cwd reaches the bot copy via a symlinked ancestor (e.g. /var -> /private/var).
        let home_link = root.join("me-link");
        symlink(&home, &home_link).unwrap();
        let linked_copy_work = home_link.join(".local/share/apex/bot-copies/thread1/bot1/work");
        let linked_copy_fixture = linked_copy_work.join("check-fixture");
        let linked_copy_spec = build_spec(
            &linked_copy_fixture, &[], &linked_copy_work, apex_core::Access::Edits, None,
            &home, &data, "project-operations", "2b", &path, &[], &[], &[linked_copy_work.clone()],
        ).expect("project-local check executable via symlinked ancestor must be allowed");
        assert_eq!(linked_copy_spec.program, linked_copy_fixture);
        assert!(!linked_copy_spec.restored.iter().any(|b| b.target.starts_with(BIN_DIR)));

        // 3. A symlink inside the project pointing to a protected secret is still refused.
        let ssh_secret = home.join(".ssh/secret.sh");
        make_exec(&ssh_secret);
        let sneaky = project.join("sneaky-check");
        symlink(&ssh_secret, &sneaky).unwrap();
        assert!(
            build_spec(
                &sneaky, &[], &project, apex_core::Access::Edits, None,
                &home, &data, "project-operations", "3", &path, &[], &[], &[],
            ).is_err(),
            "symlink from project to ~/.ssh must be refused"
        );

        // 4. A bare PATH executable whose canonical target lives inside the writable project is still refused.
        let linked_tool = host_bin.join("linked-tool");
        symlink(&check_fixture, &linked_tool).unwrap();
        assert!(
            build_spec(
                Path::new("linked-tool"), &[], &project, apex_core::Access::Edits, None,
                &home, &data, "project-operations", "4", &path, &[], &[], &[],
            ).is_err(),
            "PATH executable pointing into writable project must be refused"
        );
        // Same if the caller pre-resolved the PATH executable to its full path (like mcp_client).
        assert!(
            build_spec(
                &linked_tool, &[], &project, apex_core::Access::Edits, None,
                &home, &data, "project-operations", "5", &path, &[], &[], &[],
            ).is_err(),
            "pre-resolved PATH executable pointing into writable project must be refused"
        );

        // 5. A bot launch (backend.is_some()) whose CLI lives inside the writable project is still refused.
        let backend = apex_core::Backend::Cli {
            program: check_fixture.to_string_lossy().into_owned(),
            args: Vec::new(),
        };
        assert!(
            build_spec(
                &check_fixture, &[], &project, apex_core::Access::Edits, Some(&backend),
                &home, &data, "r", "b", &path, &[], &[], &[],
            ).is_err(),
            "bot CLI executable inside writable project must be refused"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
