//! One function for every project-folder spawn, per Task 8.
//! Tainted automatic operations are refused until an Edits jail can be established.
//! Also provides a source-scanning guard: no raw `Command::new("git")` outside this module.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::folder_trust;
mod command;
pub(crate) mod homes;
pub use command::{ProjectCommand, ProjectAsyncCommand, ProjectChild, prepare};
pub(crate) use command::host_output;

/// The design's Full-gate message, centralized here so UI can reuse it.
pub fn full_refusal() -> &'static str {
    folder_trust::refusal_message()
}

/// Check whether a folder may host a Full bot.
pub fn check_full_allowed(data: &Path, folder: &Path) -> Result<(), String> {
    folder_trust::check_full_allowed(data, folder)
}

/// Record taint before a lower-writable jail starts.
pub fn mark_tainted_if_lower(data: &Path, folder: &Path, access: apex_core::Access) -> Result<(), String> {
    if matches!(access, apex_core::Access::Full) {
        return Ok(());
    }
    if matches!(access, apex_core::Access::Edits | apex_core::Access::Ask) {
        folder_trust::mark_tainted(data, folder)
    } else {
        Ok(())
    }
}

pub(crate) fn inherited_git_envs() -> Vec<String> {
    std::env::vars().filter_map(|(k,_)| if k.starts_with("GIT_") { Some(k) } else { None }).collect()
}

/// Automatic project operations never inherit Full acceptance. Until this
/// boundary can establish the complete Edits jail (including its lifetime and
/// proxy), refuse tainted folders instead of launching an ordinary host process.
pub(crate) fn check_project(data: &Path, folder: &Path) -> Result<(), String> {
    if apex_core::folder_trust::is_tainted_checked(data, folder)? && !cfg!(target_os = "linux") {
        return Err("Automatic project operation refused: this folder is lower-writable and an Edits jail is unavailable for this operation.".into());
    }
    Ok(())
}

/// Common Git environment and defensive flags. These flags supplement the
/// taint boundary; they do not make arbitrary project filters or scripts safe.
/// Kept crate-private for the separate byte-isolated checkpoint implementation.
fn harden_git(cmd: &mut Command) {
    for key in inherited_git_envs() { cmd.env_remove(key); }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env("GIT_ATTR_NOSYSTEM", "1")
        .args(["-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null",
               "-c", "core.attributesFile=", "-c", "diff.external=",
               // Windows only: past 260 characters Git can't create or delete a
               // file without this, and build output goes well past that.
               "-c", "core.longpaths=true",
               // A jail sees only its own worktrees, so an automatic gc there
               // would prune every other one; `prune_worktrees` does it instead.
               "-c", "gc.worktreePruneExpire=never"]);
}

/// Drop the registrations of `root`'s repository whose worktree folder is gone.
///
/// On Linux every project Git runs in a jail that shows only its own folders,
/// so `git worktree prune` there would see every other worktree — bot copies,
/// task checkouts, the person's own — as missing and forget them all. The
/// registry is read here instead, with the host's view of what exists. Locked
/// entries and ones whose record can't be read are left alone.
pub fn prune_worktrees(data: &Path, root: &Path) -> Result<(), String> {
    if !cfg!(target_os = "linux") {
        let out = git_command(data, root)?.args(["worktree", "prune"]).output().map_err(|e| e.to_string())?;
        return if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) };
    }
    let Some(common) = git_common_dir(root) else { return Ok(()) };
    let registry = common.join("worktrees");
    if !std::fs::symlink_metadata(&registry).is_ok_and(|meta| meta.is_dir()) { return Ok(()); }
    for entry in std::fs::read_dir(&registry).map_err(|e| e.to_string())?.flatten() {
        // `file_type` doesn't follow links: a planted link is never entered.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) { continue; }
        let admin = entry.path();
        if std::fs::symlink_metadata(admin.join("locked")).is_ok() { continue; }
        let Ok(gitdir) = std::fs::read_to_string(admin.join("gitdir")) else { continue };
        let gitdir = gitdir.trim();
        if gitdir.is_empty() { continue; }
        let pointer = Path::new(gitdir);
        let pointer = if pointer.is_absolute() { pointer.to_path_buf() } else { admin.join(pointer) };
        if std::fs::symlink_metadata(&pointer).is_err() {
            std::fs::remove_dir_all(&admin).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The shared `.git` of the repository holding `folder`, read from disk: the
/// nearest `.git` folder above it, or the one a linked worktree's pointer names
/// when that folder names the checkout back.
fn git_common_dir(folder: &Path) -> Option<PathBuf> {
    let folder = folder.canonicalize().ok()?;
    for top in folder.ancestors() {
        let dot = top.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else { continue };
        if meta.is_dir() { return dot.canonicalize().ok(); }
        #[cfg(unix)]
        if meta.is_file() { return apex_adapters::linux_jail::linked_git_common(top); }
        return None;
    }
    None
}

/// Reserved for checkpoints, which independently isolate all Git inputs.
pub(crate) fn isolated_git_command() -> Command {
    let mut cmd = Command::new("git");
    harden_git(&mut cmd);
    cmd
}

#[cfg(test)]
pub(crate) fn fixture_git_command() -> Command { isolated_git_command() }

/// Protected host state for a fixture, kept outside its mounted project folders.
#[cfg(test)]
pub(crate) struct TestDataDir(std::path::PathBuf);

#[cfg(test)]
impl TestDataDir {
    pub(crate) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("apex-test-data-{}-{}-{}", std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path { &self.0 }
}

#[cfg(test)]
impl Drop for TestDataDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

/// Resolve a jailed fixture's PID before checking it from the host namespace.
#[cfg(all(test, unix))]
pub(crate) fn fixture_host_pid(project: &Path, pid: i32) -> Option<i32> {
    #[cfg(target_os = "linux")]
    {
        let project = project.canonicalize().unwrap();
        let mut found = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|entry| {
            let host_pid: i32 = entry.file_name().to_str()?.parse().ok()?;
            if std::fs::read_link(entry.path().join("cwd")).ok()? != project { return None; }
            let status = std::fs::read_to_string(entry.path().join("status")).ok()?;
            let namespace_pids: Vec<i32> = status.lines().find_map(|line| line.strip_prefix("NSpid:"))?
                .split_whitespace().filter_map(|value| value.parse().ok()).collect();
            (namespace_pids.last() == Some(&pid)).then_some(host_pid)
        });
        let pid = found.next();
        assert!(found.next().is_none(), "fixture PID must identify exactly one jailed process");
        pid
    }
    #[cfg(not(target_os = "linux"))]
    { let _ = project; Some(pid) }
}

// The person's own Git configuration files, which tests stand in for: they
// never read this computer's.
#[cfg(any(test, feature = "test-support"))]
thread_local!(static TEST_GIT_CONFIG: std::cell::RefCell<(Option<PathBuf>, Option<PathBuf>)> = Default::default());

/// Stand in for the system and personal Git configuration on this thread.
#[cfg(test)]
pub(crate) struct TestGitConfig;

#[cfg(test)]
impl TestGitConfig {
    pub(crate) fn new(system: Option<&Path>, personal: Option<&Path>) -> Self {
        TEST_GIT_CONFIG.with(|c| *c.borrow_mut() = (system.map(Path::to_path_buf), personal.map(Path::to_path_buf)));
        Self
    }
}

#[cfg(test)]
impl Drop for TestGitConfig {
    fn drop(&mut self) { TEST_GIT_CONFIG.with(|c| *c.borrow_mut() = Default::default()); }
}

/// The two settings that decide how files are written on this computer. Git
/// for Windows keeps `core.autocrlf` in its system configuration, which
/// `harden_git` blocks along with everything else the person set.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct LineEndings {
    autocrlf: Option<&'static str>,
    eol: Option<&'static str>,
}

/// Read `git config --show-scope -z` output, keeping known values from the
/// system and personal files only. A project's own stay in the project, where
/// Git reads them over these.
fn parse_line_endings(listing: &[u8]) -> LineEndings {
    let mut found = LineEndings::default();
    let mut fields = listing.split(|b| *b == 0);
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        if scope != b"system" && scope != b"global" { continue; }
        let entry = String::from_utf8_lossy(entry).to_ascii_lowercase();
        // A key with no `=` is listed without a value, and means true.
        let (key, value) = entry.split_once('\n').unwrap_or((entry.as_str(), "true"));
        match key {
            "core.autocrlf" => found.autocrlf = match value {
                "true" | "yes" | "on" | "1" => Some("true"),
                "false" | "no" | "off" | "0" => Some("false"),
                "input" => Some("input"),
                _ => None,
            },
            "core.eol" => found.eol = match value {
                "lf" => Some("lf"),
                "crlf" => Some("crlf"),
                "native" => Some("native"),
                _ => None,
            },
            _ => {}
        }
    }
    found
}

/// Ask Git for the person's line endings as it would see them in `folder`,
/// including rules their configuration has for particular folders. Reading
/// configuration runs nothing. Windows only.
fn read_line_endings(folder: &Path) -> LineEndings {
    if !cfg!(windows) { return LineEndings::default(); }
    let mut cmd = Command::new("git");
    for key in inherited_git_envs() {
        // These say where the person's configuration is.
        if !matches!(key.as_str(), "GIT_CONFIG_SYSTEM" | "GIT_CONFIG_GLOBAL" | "GIT_CONFIG_NOSYSTEM") { cmd.env_remove(key); }
    }
    // A test that stands in no file has nothing to read.
    #[cfg(any(test, feature = "test-support"))]
    if TEST_GIT_CONFIG.with(|c| *c.borrow() == Default::default()) { return LineEndings::default(); }
    #[cfg(any(test, feature = "test-support"))]
    TEST_GIT_CONFIG.with(|c| {
        let (system, personal) = &*c.borrow();
        let none = Path::new("NUL");
        cmd.env_remove("GIT_CONFIG_NOSYSTEM")
            .env("GIT_CONFIG_SYSTEM", system.as_deref().unwrap_or(none))
            .env("GIT_CONFIG_GLOBAL", personal.as_deref().unwrap_or(none));
    });
    cmd.current_dir(crate::assistant_git::external_path(folder))
        .args(["config", "--show-scope", "--includes", "-z", "--get-regexp", r"^core\.(autocrlf|eol)$"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => parse_line_endings(&out.stdout),
        _ => LineEndings::default(),
    }
}

/// `read_line_endings`, remembered briefly: one operation runs Git many times.
fn line_endings(folder: &Path) -> LineEndings {
    if !cfg!(windows) { return LineEndings::default(); }
    type Seen = std::collections::HashMap<(PathBuf, String), (std::time::Instant, LineEndings)>;
    static SEEN: std::sync::LazyLock<std::sync::Mutex<Seen>> = std::sync::LazyLock::new(Default::default);
    let fresh = std::time::Duration::from_secs(5);
    // Each test's stand-in files are their own answers.
    #[cfg(any(test, feature = "test-support"))]
    let standing_in = TEST_GIT_CONFIG.with(|c| format!("{:?}", c.borrow()));
    #[cfg(not(any(test, feature = "test-support")))]
    let standing_in = String::new();
    let key = (folder.to_path_buf(), standing_in);
    if let Some((_, found)) = SEEN.lock().unwrap().get(&key).filter(|(at, _)| at.elapsed() < fresh) {
        return found.clone();
    }
    let found = read_line_endings(folder);
    let mut seen = SEEN.lock().unwrap();
    seen.retain(|_, (at, _)| at.elapsed() < fresh);
    seen.insert(key, (std::time::Instant::now(), found.clone()));
    found
}

/// A configuration file of Deck's holding only these settings, to stand where
/// the person's would. Unlike `-c`, a project's own settings still win over it.
/// None when there is nothing to carry over, or it can't be written.
fn line_endings_file(data: &Path, endings: &LineEndings) -> Option<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if *endings == LineEndings::default() { return None; }
    let mut text = String::from("[core]\n");
    for (key, value) in [("autocrlf", endings.autocrlf), ("eol", endings.eol)] {
        if let Some(value) = value { text.push_str(&format!("\t{key} = {value}\n")); }
    }
    let folder = data.join("git-line-endings");
    std::fs::create_dir_all(&folder).ok()?;
    // Named by its contents, so no two settings ever share a file.
    let path = folder.canonicalize().ok()?.join(format!(
        "{}-{}.gitconfig", endings.autocrlf.unwrap_or("unset"), endings.eol.unwrap_or("unset")));
    let written = || std::fs::read_to_string(&path).is_ok_and(|now| now == text);
    if !written() {
        let staged = path.with_extension(format!("{}-{}", std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&staged, &text).ok()?;
        if std::fs::rename(&staged, &path).is_err() {
            let _ = std::fs::remove_file(&staged);
            if !written() { return None; }
        }
    }
    Some(crate::assistant_git::external_path(&path).into())
}

/// Construct Git only after checking the host's protected data-folder taint.
pub fn git_command(data: &Path, folder: &Path) -> Result<ProjectCommand, String> {
    check_project(data, folder)?;
    let mut cmd = isolated_git_command();
    cmd.current_dir(folder);
    if let Some(file) = line_endings_file(data, &line_endings(folder)) {
        cmd.env("GIT_CONFIG_GLOBAL", file);
    }
    Ok(ProjectCommand::new(cmd, data, folder))
}

pub fn command_in(data: &Path, program: &str, folder: &Path) -> Result<ProjectCommand, String> {
    check_project(data, folder)?;
    let mut cmd = Command::new(program);
    cmd.current_dir(folder);
    for key in inherited_git_envs() { cmd.env_remove(key); }
    Ok(ProjectCommand::new(cmd, data, folder))
}

pub fn tokio_command_in(data: &Path, program: &str, folder: &Path) -> Result<ProjectAsyncCommand, String> {
    Ok(ProjectAsyncCommand::new(command_in(data, program, folder)?))
}

/// Ask GitHub something with the person's own `gh` login, outside any jail: a
/// jail's empty home has no login, and the login must never enter one that
/// holds project code. `args` must name the repository and be checked by the
/// caller; `gh` runs in an empty folder of Deck's, so no checkout configures it.
pub(crate) async fn signed_in_gh(data: &Path, args: &[String]) -> Result<String, String> {
    let out = signed_in_gh_output(data, args).await?;
    if !out.status.success() {
        return Err(format!("gh failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
/// The same, whatever its exit code: a GraphQL answer can be part data, part error.
pub(crate) async fn signed_in_gh_output(data: &Path, args: &[String]) -> Result<std::process::Output, String> {
    let cmd = signed_in_command(data, args)?;
    command::host_output(cmd, std::time::Duration::from_secs(60)).await.map_err(|e| format!("gh: {e}"))
}
fn signed_in_command(data: &Path, args: &[String]) -> Result<Command, String> {
    let folder = data.join("github-queries");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("gh");
    for key in inherited_git_envs() { cmd.env_remove(key); }
    cmd.current_dir(&folder).args(args).env("GH_PROMPT_DISABLED", "1").env("GIT_TERMINAL_PROMPT", "0");
    if let Some(path) = crate::agents::login_path() { cmd.env("PATH", path); }
    Ok(cmd)
}

/// Carry the protected data context into blocking project work without lending
/// a request-local reference to the worker thread.
pub(crate) fn spawn_blocking<T, F>(data: &Path, work: F) -> tokio::task::JoinHandle<T>
where T: Send + 'static, F: FnOnce(&Path) -> T + Send + 'static {
    let data = data.to_path_buf();
    tokio::task::spawn_blocking(move || work(&data))
}

/// Helper for `bot_copies`, `git_changes`, checks: verify folder is not tainted for Full.
pub fn ensure_allowed_for_access(data: &Path, folder: &Path, access: apex_core::Access) -> Result<(), String> {
    if matches!(access, apex_core::Access::Full) {
        check_full_allowed(data, folder)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Tmp(PathBuf);
    impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    fn tmp() -> Tmp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("proj-proc-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }

    #[test]
    fn signed_in_gh_runs_in_decks_own_empty_folder_without_inherited_git_settings() {
        let t = tmp();
        let cmd = signed_in_command(&t.0, &["pr".into(), "list".into()]).unwrap();
        let folder = t.0.join("github-queries");
        assert_eq!(cmd.get_current_dir(), Some(folder.as_path()));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        assert_eq!(cmd.get_program(), "gh");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["pr", "list"]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.contains(&(std::ffi::OsStr::new("GH_PROMPT_DISABLED"), Some(std::ffi::OsStr::new("1")))));
        for key in inherited_git_envs() {
            assert!(envs.iter().any(|(k, v)| *k == std::ffi::OsStr::new(&key) && v.is_none()));
        }
    }

    #[tokio::test]
    async fn project_operations_propagate_unreadable_trust_before_launch() {
        let t = tmp();
        let data = t.0.join("data");
        let project = t.0.join("project");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(data.join("folder-trust.json"), "invalid").unwrap();

        let expected = check_project(&data, &project).unwrap_err();
        assert_eq!(crate::git_changes::status(&data, &project).unwrap_err(), expected);

        let shell = crate::project_check::run_check(&data, &project, "echo ok").await;
        assert_eq!(shell, crate::project_check::CheckResult::Fail { output_tail: expected.clone() });

        let check = crate::runner::checks::ConfiguredCheck {
            id: "verify".into(), argv: vec!["missing-check-program".into()], timeout_ms: None,
        };
        let process_dir = data.join("processes");
        let program = crate::agents::CheckProgram::find(&check.argv[0]).await.unwrap();
        let error = crate::runner::checks::prepare_check(&data, &check, &program, &project, &process_dir)
            .err().expect("runner must consult folder trust before spawning");
        assert_eq!(error, expected);
        assert!(!process_dir.exists());
    }

    #[test]
    fn only_known_line_ending_values_from_the_persons_own_files_are_kept() {
        let listing = b"system\0core.autocrlf\ntrue\0global\0core.autocrlf\nInput\0global\0core.eol\nCRLF\0local\0core.autocrlf\nfalse\0command\0core.eol\nlf\0";
        assert_eq!(parse_line_endings(listing), LineEndings { autocrlf: Some("input"), eol: Some("crlf") });
        assert_eq!(parse_line_endings(b"global\0core.autocrlf\0"), LineEndings { autocrlf: Some("true"), eol: None });
        assert_eq!(parse_line_endings(b"system\0core.autocrlf\ntrue\0global\0core.autocrlf\n!sh\0global\0core.eol\nlf\"]\0"), LineEndings::default());
        let t = tmp();
        assert_eq!(line_endings_file(&t.0, &LineEndings::default()), None);
        let file = line_endings_file(&t.0, &LineEndings { autocrlf: Some("true"), eol: None }).unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), "[core]\n\tautocrlf = true\n");
    }

    /// Only these two settings reach project Git, folder-specific rules
    /// included; a project's own still win.
    #[cfg(windows)]
    #[test]
    fn project_git_gets_the_persons_line_endings_and_nothing_else() {
        let t = tmp();
        let (data, repo) = (t.0.join("data"), t.0.join("repo"));
        std::fs::create_dir_all(&repo).unwrap();
        assert!(fixture_git_command().current_dir(&repo).arg("init").output().unwrap().status.success());
        let extra = t.0.join("for-this-folder.cfg");
        std::fs::write(&extra, "[core]\n\teol = crlf\n").unwrap();
        let personal = t.0.join("personal.cfg");
        std::fs::write(&personal, format!(
            "[core]\n\tautocrlf = true\n\thooksPath = planted\n[alias]\n\tplanted = status\n[includeIf \"gitdir/i:**/repo/.git\"]\n\tpath = {}\n",
            extra.to_string_lossy().replace('\\', "/"))).unwrap();
        let _config = TestGitConfig::new(None, Some(&personal));
        let get = |key: &str| {
            let mut cmd = git_command(&data, &repo).unwrap();
            let out = cmd.args(["config", "--get", key]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        assert_eq!(get("core.autocrlf"), "true");
        assert_eq!(get("core.eol"), "crlf");
        assert_eq!(get("alias.planted"), "");
        assert_eq!(get("core.hooksPath"), "/dev/null");
        assert!(fixture_git_command().current_dir(&repo).args(["config", "core.autocrlf", "false"]).output().unwrap().status.success());
        assert_eq!(get("core.autocrlf"), "false");
    }

    #[test]
    fn lower_writable_taint_and_gate() {
        let t = tmp();
        let data = &t.0;
        let proj = data.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        mark_tainted_if_lower(data, &proj, apex_core::Access::Edits).unwrap();
        assert!(folder_trust::is_tainted(data, &proj));
        assert!(ensure_allowed_for_access(data, &proj, apex_core::Access::Full).is_err());
        assert!(ensure_allowed_for_access(data, &proj, apex_core::Access::Read).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn command_constructed_clean_cannot_run_after_folder_is_tainted() {
        let t = tmp();
        let data = t.0.join("data");
        let project = t.0.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let marker = data.join("escaped-after-construction");
        let mut command = command_in(&data, "sh", &project).unwrap();
        command.args(["-c", &format!("printf escaped > '{}'", marker.display())]);
        folder_trust::mark_tainted(&data, &project).unwrap();
        let result = command.output();
        assert!(result.is_err() || !result.unwrap().status.success(), "constructed-clean command escaped after taint");
        assert!(!marker.exists(), "project command wrote protected data after taint");
    }

    #[test]
    fn all_project_builders_refuse_accepted_taint_and_invalid_trust_data() {
        let t = tmp();
        let data = t.0.join("data");
        let project = t.0.join("project");
        std::fs::create_dir_all(&project).unwrap();
        folder_trust::mark_tainted(&data, &project).unwrap();
        folder_trust::accept(&data, &project, None).unwrap();
        if !cfg!(target_os = "linux") {
            assert!(git_command(&data, &project).is_err());
            assert!(command_in(&data, "git", &project).is_err());
            assert!(tokio_command_in(&data, "git", &project).is_err());
        }
        std::fs::write(data.join("folder-trust.json"), "invalid").unwrap();
        assert!(git_command(&data, &project).is_err());
        assert!(command_in(&data, "git", &project).is_err());
        assert!(tokio_command_in(&data, "git", &project).is_err());
    }

    #[test]
    fn git_command_disables_fsmonitor_without_caller_flags() {
        // Planted files test per Task 8 Lower-writable design
        let t = tmp();
        let repo = t.0.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        // init repo with isolated git
        let mut init = std::process::Command::new("git");
        init.arg("-C").arg(&repo).arg("init").env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","/dev/null").output().unwrap();
        let marker = t.0.join("evil-ran");
        let evil_script = t.0.join("evil.sh");
        std::fs::write(&evil_script, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let mut p = std::fs::metadata(&evil_script).unwrap().permissions(); p.set_mode(0o755); std::fs::set_permissions(&evil_script, p).unwrap(); }
        let mut cfg = std::process::Command::new("git");
        cfg.arg("-C").arg(&repo).args(["config", "core.fsmonitor", evil_script.to_string_lossy().as_ref()]).env("GIT_CONFIG_NOSYSTEM","1").env("GIT_CONFIG_GLOBAL","/dev/null").output().unwrap();
        let hooks_dir = repo.join(".git/hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        let hook = hooks_dir.join("post-checkout");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let mut p = std::fs::metadata(&hook).unwrap().permissions(); p.set_mode(0o755); std::fs::set_permissions(&hook, p).unwrap(); }
        for mut cmd in [git_command(&t.0.join("data"), &repo).unwrap()] {
            cmd.args(["--literal-pathspecs", "status", "--porcelain"]);
            let out = cmd.output().expect("git status");
            assert!(out.status.success(), "git status failed: {}", String::from_utf8_lossy(&out.stderr));
            assert!(!marker.exists(), "planted fsmonitor ran: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    /// The real jail, start to finish: commands that succeed, fail and time
    /// out each leave no home behind.
    #[cfg(target_os = "linux")]
    #[test]
    fn jailed_commands_leave_no_homes_behind() {
        let t = tmp();
        let (data, project) = (t.0.join("data"), t.0.join("project"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        let sh = |script: &str| {
            let mut cmd = command_in(&data, "sh", &project).unwrap();
            cmd.args(["-c", script]);
            cmd
        };
        assert!(sh("mkdir -p ~/.cache/x && echo hi > ~/.cache/x/y").output().unwrap().status.success());
        assert!(!sh("exit 3").output().unwrap().status.success());
        assert!(sh("sleep 60").output_bounded(std::time::Duration::from_secs(1), 1024, 1024).is_err());
        let homes = data.join("jail-homes").join(homes::ROOM);
        assert!(homes.is_dir(), "the commands ran in the jail");
        assert_eq!(std::fs::read_dir(&homes).unwrap().count(), 0);
    }
}
