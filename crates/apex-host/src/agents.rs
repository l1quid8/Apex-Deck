//! Which coding agents can be launched in a pane.
//!
//! The table below is the single place to add or rename a tool. The program
//! names are the commands these tools are commonly installed under; if yours
//! differs, change it here.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use apex_core::AgentTool;
use serde::Serialize;

pub struct KnownAgent {
    pub key: &'static str,
    pub label: &'static str,
    pub program: &'static str,
    pub candidates: &'static [&'static str],
}

pub const KNOWN_AGENTS: &[KnownAgent] = &[
    KnownAgent { key: "claude", label: "Claude Code", program: "claude", candidates: &["claude"] },
    KnownAgent { key: "codex", label: "Codex", program: "codex", candidates: &["codex"] },
    KnownAgent { key: "gemini", label: "Antigravity / Gemini", program: "agy", candidates: &["agy", "gemini", "antigravity"] },
    KnownAgent { key: "cursor", label: "Cursor Agent", program: "cursor-agent", candidates: &["cursor-agent"] },
    KnownAgent { key: "copilot", label: "GitHub Copilot", program: "copilot", candidates: &["copilot"] },
    KnownAgent { key: "grok", label: "Grok", program: "grok", candidates: &["grok"] },
    KnownAgent { key: "muse", label: "Muse Code", program: "muse", candidates: &["muse"] },
    KnownAgent { key: "opencode", label: "OpenCode", program: "opencode", candidates: &["opencode"] },
    KnownAgent { key: "aider", label: "Aider", program: "aider", candidates: &["aider"] },
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AgentInfo {
    pub key: String,
    pub label: String,
    pub program: String,
    pub found: bool,
    /// Native isolated assistant executable; Threads keep their existing preference.
    #[serde(rename="assistantProgram",skip_serializing_if="Option::is_none")]
    pub assistant_program: Option<String>,
}

/// The user's shell, used both to find tools and to launch them. Desktop
/// apps on macOS do not inherit the PATH set in shell startup files, so
/// going through the shell is the reliable way to see what the user sees in
/// their own terminal.
pub fn user_shell() -> String {
    if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string())
    } else {
        std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".to_string())
    }
}

/// True if `shell` understands `-l -i -c` and `command -v`.
fn is_posix_like(shell: &str) -> bool {
    matches!(
        Path::new(shell).file_name().and_then(|n| n.to_str()),
        Some("zsh" | "bash" | "sh" | "dash" | "ksh")
    )
}

/// Is `program` an executable file in one of the directories in `path`?
pub fn on_path(program: &str, path: &str) -> bool {
    #[cfg(windows)]
    { return apex_adapters::executable_on_path(program, path); }
    #[cfg(not(windows))]
    let extensions: &[&str] = &[""];
    #[cfg(not(windows))]
    std::env::split_paths(path).any(|dir| {
        extensions.iter().any(|ext| {
            let candidate = dir.join(format!("{program}{ext}"));
            is_executable(&candidate)
        })
    })
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

#[cfg(not(any(unix, windows)))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Ask the user's login shell which of `programs` it can find. Returns the
/// names it found, or `None` if the shell could not be asked in time.
fn probe_with_shell(shell: &str, programs: &[&str]) -> Option<Vec<String>> {
    if !is_posix_like(shell) {
        return None;
    }
    // Program names come from the table above, never from user input.
    let script = format!(
        "for p in {}; do command -v \"$p\" >/dev/null 2>&1 && echo \"APEXFOUND:$p\"; done",
        programs.join(" ")
    );
    let text = run_with_deadline(
        Command::new(shell)
            .args(["-l", "-i", "-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    Some(
        text.lines()
            .filter_map(|line| line.trim().strip_prefix("APEXFOUND:"))
            .map(str::to_string)
            .collect(),
    )
}

/// The PATH the user's own terminal has, read once. On macOS and Linux it
/// comes from their login shell. Windows has no login shell to ask, so it is
/// the app's own PATH followed by the saved machine and user PATH (what a new
/// terminal gets) and npm's global folder. `None` if it could not be read;
/// callers then keep the app's PATH.
pub fn login_path() -> Option<String> {
    static CACHE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            #[cfg(windows)]
            {
                Some(windows_path::read())
            }
            #[cfg(not(windows))]
            {
                read_login_path(&user_shell())
            }
        })
        .clone()
}

/// The PATH to search for installed tools: the login PATH when known, else the app's own.
pub fn search_path() -> String {
    login_path().unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
}

/// Windows keeps the PATH a new terminal gets in the registry. A daemon
/// started by Task Scheduler, or before a tool was installed, can have an
/// older PATH without the npm folder where `claude.cmd` and `codex.cmd` live.
mod windows_path {
    /// Each folder once (ignoring case and a trailing slash), in the order given.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) fn merged(parts: &[Option<&str>]) -> String {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<&str> = Vec::new();
        for part in parts.iter().flatten() {
            for dir in part.split(';').map(str::trim).filter(|d| !d.is_empty()) {
                if seen.insert(dir.trim_end_matches(['\\', '/']).to_lowercase()) {
                    out.push(dir);
                }
            }
        }
        out.join(";")
    }

    #[cfg(windows)]
    pub(super) fn read() -> String {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        let process = std::env::var("PATH").ok();
        let machine = registry_path(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
        let user = registry_path(HKEY_CURRENT_USER, "Environment");
        let npm = std::env::var_os("APPDATA")
            .filter(|d| !d.is_empty())
            .map(|d| std::path::Path::new(&d).join("npm").to_string_lossy().into_owned());
        merged(&[process.as_deref(), machine.as_deref(), user.as_deref(), npm.as_deref()])
    }

    /// The `Path` value under `key`, with `%VARIABLES%` expanded.
    #[cfg(windows)]
    fn registry_path(root: windows_sys::Win32::System::Registry::HKEY, key: &str) -> Option<String> {
        use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (key, name) = (wide(key), wide("Path"));
        let mut buffer: Vec<u16> = vec![0; 4096];
        for _ in 0..4 {
            let mut bytes = (buffer.len() * 2) as u32;
            // RRF_RT_REG_SZ without RRF_NOEXPAND also accepts REG_EXPAND_SZ and expands it.
            let status = unsafe {
                RegGetValueW(root, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes)
            };
            if status == ERROR_SUCCESS {
                let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                return Some(String::from_utf16_lossy(&buffer[..len]));
            }
            if status != ERROR_MORE_DATA {
                return None;
            }
            buffer.resize((bytes as usize).div_ceil(2) + 1, 0);
        }
        None
    }
}

fn read_login_path(shell: &str) -> Option<String> {
    if !is_posix_like(shell) {
        return None;
    }
    let output = run_with_deadline(
        Command::new(shell)
            .args(["-l", "-i", "-c", "echo \"APEXPATH:$PATH\""])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("APEXPATH:"))
        .next_back()
        .map(str::to_string)
        .filter(|path| !path.is_empty())
}

/// Run a command and return what it printed, giving up after five seconds
/// because shell startup files can hang.
fn run_with_deadline(command: &mut Command) -> Option<String> {
    let mut child = command.spawn().ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether a tool still needs signing in on this headless machine. Only Linux
/// keeps these logins in plain files; elsewhere the answer lies in a keychain,
/// so the tool itself reports it when it runs.
pub fn needs_sign_in(tool: AgentTool) -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return false };
    cfg!(target_os = "linux") && sign_in_missing(tool, &home, |name| std::env::var_os(name).is_some())
}

fn sign_in_missing(tool: AgentTool, home: &Path, env: impl Fn(&str) -> bool) -> bool {
    let filled = |path: PathBuf| std::fs::metadata(path).is_ok_and(|file| file.len() > 0);
    match tool {
        AgentTool::ClaudeCode => !filled(home.join(".claude/.credentials.json")) && !env("ANTHROPIC_API_KEY"),
        AgentTool::Codex => !filled(home.join(".codex/auth.json")) && !env("OPENAI_API_KEY"),
        _ => false,
    }
}

/// Report which known agents are installed.
pub fn detect() -> Vec<AgentInfo> {
    let programs: Vec<&str> = KNOWN_AGENTS.iter().flat_map(|a| a.candidates.iter().copied()).collect();
    let from_shell = probe_with_shell(&user_shell(), &programs).unwrap_or_default();
    // Windows has no login shell to probe, so search its saved PATH instead.
    let path = if cfg!(windows) { search_path() } else { std::env::var("PATH").unwrap_or_default() };

    detected_from(&from_shell,&path)
}

fn detected_from(from_shell:&[String],path:&str)->Vec<AgentInfo> {
    KNOWN_AGENTS
        .iter()
        .map(|agent| {
            let found_prog = agent
                .candidates
                .iter()
                .find(|&&p| from_shell.iter().any(|s| s == p) || on_path(p, &path));
            AgentInfo {
                key: agent.key.to_string(),
                label: agent.label.to_string(),
                program: found_prog.unwrap_or(&agent.program).to_string(),
                found: found_prog.is_some(),
                assistant_program: (agent.key=="gemini"&&(from_shell.iter().any(|program|program=="gemini")||on_path("gemini",path))).then(||"gemini".into()),
            }
        })
        .collect()
}

/// The command line that starts `program` the way the user's own terminal
/// would: through their login shell, so PATH and environment match.
/// `None` for `program` means a plain interactive shell.
pub fn launch_command(program: Option<&str>) -> (String, Vec<String>) {
    let shell = user_shell();
    match program {
        None if cfg!(windows) => (shell, vec![]),
        None => (shell, vec!["-l".to_string()]),
        Some(program) if cfg!(windows) => (shell, vec!["/C".to_string(), program.to_string()]),
        Some(program) if is_posix_like(&shell) => {
            (shell, vec!["-l".to_string(), "-i".to_string(), "-c".to_string(), program.to_string()])
        }
        Some(program) => (program.to_string(), vec![]),
    }
}

#[cfg(test)]
mod windows_path_tests {
    #[test]
    fn windows_path_keeps_order_and_adds_saved_folders_once() {
        let merged = super::windows_path::merged(&[
            Some(r"C:\Windows;C:\Tools\"),
            Some(r"c:\windows;C:\Program Files\nodejs"),
            None,
            Some(r"C:\Users\me\AppData\Roaming\npm;;C:\tools"),
            Some(r"C:\Users\me\AppData\Roaming\npm"),
        ]);
        assert_eq!(merged, r"C:\Windows;C:\Tools\;C:\Program Files\nodejs;C:\Users\me\AppData\Roaming\npm");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn assistant_native_gemini_discovery_does_not_change_threads_antigravity_preference() {
        let both=detected_from(&["agy".into(),"gemini".into()],"/no-provider-binaries");
        let gemini=both.iter().find(|agent|agent.key=="gemini").unwrap();
        assert_eq!(gemini.program,"agy");assert_eq!(gemini.assistant_program.as_deref(),Some("gemini"));
        let agy=detected_from(&["agy".into()],"/no-provider-binaries");
        assert!(agy.iter().find(|agent|agent.key=="gemini").unwrap().assistant_program.is_none());
    }

    #[test]
    fn on_path_finds_executables_and_ignores_plain_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("apex-deck-agents-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("mytool");
        let notes = dir.join("notes");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        std::fs::write(&notes, "text").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o644)).unwrap();

        let path = dir.to_string_lossy().into_owned();
        assert!(on_path("mytool", &path));
        assert!(!on_path("notes", &path));
        assert!(!on_path("missing", &path));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn shell_probe_reports_only_programs_that_exist() {
        let found = probe_with_shell("/bin/sh", &["sh", "apex-deck-no-such-program"]).unwrap();
        assert_eq!(found, vec!["sh".to_string()]);
    }

    #[test]
    fn login_path_is_read_from_the_shell() {
        let path = read_login_path("/bin/sh").unwrap();
        assert!(path.split(':').any(|dir| dir == "/usr/bin" || dir == "/bin"), "{path}");
        assert!(read_login_path("/usr/bin/fish").is_none());
    }

    #[test]
    fn shells_we_do_not_know_are_not_probed() {
        assert!(probe_with_shell("/usr/bin/fish", &["sh"]).is_none());
    }
}
