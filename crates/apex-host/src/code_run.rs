//! Running a code block from a reply: one command, plain output pipes, no
//! keyboard input and no terminal. Each run owns its process tree, so stopping
//! it, or quitting, ends everything it started.

use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apex_adapters::OwnedProcessRegistry;
use tokio::sync::oneshot;

use crate::pty::Utf8Stream;

/// Room for any block the app offers to run, well inside what Windows accepts
/// on one command line after it is packed.
const MAX_COMMAND_BYTES: usize = 16 * 1024;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Called with the run's output, stdout and stderr together, as it arrives.
pub type OutputSink = Box<dyn Fn(&str) + Send>;
/// Called once when the run ends. `None` means it was stopped or signalled.
/// Not called for a run replaced by another under its id.
pub type ExitSink = Box<dyn FnOnce(Option<i32>) + Send>;

struct Run {
    generation: u64,
    stop: Option<oneshot::Sender<()>>,
    registry: OwnedProcessRegistry,
    /// Set once this run's output and exit must no longer be reported.
    muted: Arc<AtomicBool>,
}

#[derive(Default, Clone)]
pub struct CodeRuns {
    runs: Arc<Mutex<HashMap<String, Run>>>,
    generation: Arc<AtomicU64>,
}

impl CodeRuns {
    pub fn start(
        &self,
        runtime: &tokio::runtime::Handle,
        id: &str,
        command: &str,
        cwd: Option<&str>,
        on_output: OutputSink,
        on_exit: ExitSink,
    ) -> Result<(), String> {
        if command.len() > MAX_COMMAND_BYTES {
            return Err("This code block is too long to run.".into());
        }
        let failed = |why: std::io::Error| format!("could not run the command: {why}");
        let (mut reader, writer) = std::io::pipe().map_err(failed)?;
        let mut shell = shell_command(command, &crate::agents::search_path());
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        match cwd.filter(|c| !c.is_empty()) {
            Some(cwd) => {
                shell.current_dir(cwd);
            }
            None => {
                if let Some(home) = home {
                    shell.current_dir(home);
                }
            }
        }
        shell.stdin(Stdio::null()).stdout(writer.try_clone().map_err(failed)?).stderr(writer);

        let _entered = runtime.enter();
        let registry = OwnedProcessRegistry::default();
        // The command holds the write ends; it is dropped here so the reader
        // sees the end of output once the run's processes are gone.
        let mut child = {
            let mut shell = tokio::process::Command::from(shell);
            registry.spawn(&mut shell).map_err(failed)?
        };

        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        let muted = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = oneshot::channel();
        let run = Run { generation, stop: Some(stop), registry, muted: Arc::clone(&muted) };
        if let Some(old) = self.runs.lock().unwrap().insert(id.to_string(), run) {
            // Dropping the old stop sender ends it.
            old.muted.store(true, Ordering::SeqCst);
        }

        let (drained, all_read) = oneshot::channel::<()>();
        let output_muted = Arc::clone(&muted);
        std::thread::spawn(move || {
            let _drained = drained;
            let mut decoder = Utf8Stream::default();
            let mut buffer = [0u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        let text = decoder.push(&buffer[..read]);
                        if !text.is_empty() && !output_muted.load(Ordering::SeqCst) {
                            on_output(&text);
                        }
                    }
                }
            }
        });

        let runs = Arc::clone(&self.runs);
        let id = id.to_string();
        runtime.spawn(async move {
            let code = tokio::select! {
                status = child.wait() => status.ok().and_then(|status| status.code()),
                _ = stopped => None,
            };
            // Also after a normal end: background programs stop with the run.
            if let Err(why) = child.terminate_tree().await {
                eprintln!("code run cleanup failed: {why}");
            }
            let _ = tokio::time::timeout(DRAIN_TIMEOUT, child.wait()).await;
            let _ = tokio::time::timeout(DRAIN_TIMEOUT, all_read).await;
            // Reported under the lock, so a stop that finds nothing running
            // knows the exit has already been sent.
            let mut runs = runs.lock().unwrap();
            if runs.get(&id).is_some_and(|run| run.generation == generation) {
                if !muted.swap(true, Ordering::SeqCst) {
                    on_exit(code);
                }
                runs.remove(&id);
            }
        });
        Ok(())
    }

    /// Stop a run. False when nothing is running under `id`.
    pub fn stop(&self, id: &str) -> bool {
        match self.runs.lock().unwrap().get_mut(id) {
            Some(run) => {
                if let Some(stop) = run.stop.take() {
                    let _ = stop.send(());
                }
                true
            }
            None => false,
        }
    }

    pub fn running(&self) -> bool {
        !self.runs.lock().unwrap().is_empty()
    }

    fn take_all(&self) -> Vec<Run> {
        let runs: Vec<Run> = self.runs.lock().unwrap().drain().map(|(_, run)| run).collect();
        for run in &runs {
            run.muted.store(true, Ordering::SeqCst);
        }
        runs
    }

    /// End every run and wait until its processes are gone.
    pub async fn end_all(&self) {
        for run in self.take_all() {
            if let Err(why) = run.registry.terminate_all().await {
                eprintln!("code run cleanup failed: {why}");
            }
        }
    }

    /// `end_all` for a caller that cannot await, on the way out.
    pub fn kill_all(&self) {
        if !self.running() {
            return;
        }
        let runs = self.clone();
        // Its own thread and reactor: the caller may already be inside one.
        let ended = std::thread::spawn(move || {
            match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime.block_on(runs.end_all()),
                Err(why) => eprintln!("code run cleanup failed: {why}"),
            }
        });
        let _ = ended.join();
    }
}

/// The person's own shell, not as a login or interactive one, with the tool
/// folders their terminal has.
#[cfg(not(windows))]
fn shell_command(command: &str, path: &str) -> Command {
    let mut shell = Command::new(crate::agents::user_shell());
    shell.arg("-c").arg(command).env("PATH", path);
    shell
}

/// PowerShell 7 when installed, otherwise the one built into Windows.
#[cfg(windows)]
fn powershell(path: &str) -> std::path::PathBuf {
    // `symlink_metadata`: the Store's `pwsh.exe` is an alias that can't be followed.
    std::env::split_paths(path)
        .map(|folder| folder.join("pwsh.exe"))
        .find(|file| file.is_absolute() && std::fs::symlink_metadata(file).is_ok_and(|meta| !meta.is_dir()))
        .unwrap_or_else(|| {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
        })
}

/// The command travels as base64, so no quoting of it can be lost on the way.
/// `-Command`, not `-EncodedCommand`: the latter reports errors as XML.
#[cfg(windows)]
fn shell_command(command: &str, path: &str) -> Command {
    use base64::Engine;
    let packed = base64::engine::general_purpose::STANDARD.encode(command);
    // No double quotes in here: they would have to survive the command line.
    let script = [
        "$ProgressPreference='SilentlyContinue'",
        "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)",
        "$OutputEncoding=[Console]::OutputEncoding",
        &format!("$apexText=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{packed}'))"),
        // A block that does not parse must not fall through to "Exit 0".
        "try{$null=[ScriptBlock]::Create($apexText)}catch{[Console]::Error.WriteLine($_.Exception.InnerException.Message);exit 1}",
        // `$?` is read inside the block; outside it only says the block ran.
        "$global:apexOk=$true",
        "& ([ScriptBlock]::Create($apexText + [char]10 + '$global:apexOk=$?'))",
        "if($global:apexOk){exit 0}",
        "if($LASTEXITCODE){exit $LASTEXITCODE}",
        "exit 1",
    ]
    .join("\n");
    let mut shell = Command::new(powershell(path));
    shell.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]).arg(script).env("PATH", path);
    shell
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Seen {
        output: Arc<Mutex<String>>,
        exit: std::sync::mpsc::Receiver<Option<i32>>,
    }

    impl Seen {
        fn end(&self) -> (Option<i32>, String) {
            let code = self.exit.recv_timeout(Duration::from_secs(60)).expect("the run never ended");
            (code, self.output.lock().unwrap().clone())
        }
    }

    fn start(runs: &CodeRuns, runtime: &tokio::runtime::Runtime, id: &str, command: &str) -> Seen {
        let output = Arc::new(Mutex::new(String::new()));
        let sink = Arc::clone(&output);
        let (ended, exit) = std::sync::mpsc::channel();
        runs.start(
            runtime.handle(),
            id,
            command,
            None,
            Box::new(move |text| sink.lock().unwrap().push_str(text)),
            Box::new(move |code| ended.send(code).unwrap()),
        )
        .unwrap();
        Seen { output, exit }
    }

    fn run(command: &str) -> (Option<i32>, String) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        start(&CodeRuns::default(), &runtime, "run", command).end()
    }

    #[test]
    fn the_real_exit_code_comes_back() {
        let (code, output) = run("echo before; exit 42");
        assert_eq!(code, Some(42), "{output}");
        assert!(output.contains("before"), "{output}");
        // A program's own code, without the block calling `exit`.
        let native = if cfg!(windows) { "cmd /c exit 7" } else { "sh -c 'exit 7'" };
        assert_eq!(run(native).0, Some(7));
    }

    #[test]
    fn a_run_that_ends_at_once_still_reports_its_output_and_end() {
        for _ in 0..3 {
            let (code, output) = run("echo hi");
            assert_eq!(code, Some(0), "{output}");
            assert_eq!(output.trim(), "hi");
        }
    }

    #[test]
    fn accents_arrive_whole_from_output_and_errors() {
        let command = if cfg!(windows) {
            "Write-Output 'héllo ✓'; [Console]::Error.WriteLine('août')"
        } else {
            "echo 'héllo ✓'; echo 'août' >&2"
        };
        let (code, output) = run(command);
        assert_eq!(code, Some(0), "{output}");
        assert!(output.contains("héllo ✓") && output.contains("août"), "{output}");
    }

    #[test]
    fn bad_syntax_is_a_readable_error_not_a_success() {
        let (code, output) = run("echo 'unfinished");
        assert!(code.is_some_and(|code| code != 0), "{code:?} {output}");
        assert!(!output.trim().is_empty() && !output.contains("CLIXML"), "{output}");
    }

    #[test]
    fn a_failing_last_command_is_not_a_success() {
        let (code, output) = run("no-such-program-apex");
        assert!(code.is_some_and(|code| code != 0), "{code:?} {output}");
        assert!(output.contains("no-such-program-apex"), "{output}");
    }

    #[test]
    fn nothing_waits_for_typing() {
        let command = if cfg!(windows) { "$name = Read-Host 'name'; echo done" } else { "read name; echo done" };
        let (code, output) = run(command);
        assert!(code.is_some(), "{output}");
    }

    /// Starts a child program that writes `file` after a while.
    fn leaves_a_child(file: &std::path::Path, then: &str) -> String {
        let file = file.display();
        if cfg!(windows) {
            format!(
                "Start-Process -NoNewWindow cmd -ArgumentList '/c ping -n 5 127.0.0.1 >nul & echo late > \"{file}\"'\n\
                 echo started\n{then}"
            )
        } else {
            format!("(sleep 4; echo late > '{file}') &\necho started\n{then}")
        }
    }

    fn wait_for_output(seen: &Seen, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !seen.output.lock().unwrap().contains(text) {
            assert!(Instant::now() < deadline, "no output");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn stop_ends_the_command_and_what_it_started() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("late.txt");
        let runs = CodeRuns::default();
        let seen = start(&runs, &runtime, "run", &leaves_a_child(&file, "sleep 30"));
        wait_for_output(&seen, "started");
        assert!(runs.stop("run"));
        assert_eq!(seen.end().0, None);
        std::thread::sleep(Duration::from_secs(6));
        assert!(!file.exists(), "the child program outlived Stop");
        assert!(!runs.stop("run"), "nothing is left to stop");
        assert!(!runs.running());
    }

    #[test]
    fn a_background_program_stops_when_the_run_ends() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("late.txt");
        let seen = start(&CodeRuns::default(), &runtime, "run", &leaves_a_child(&file, ""));
        assert_eq!(seen.end().0, Some(0));
        std::thread::sleep(Duration::from_secs(6));
        assert!(!file.exists(), "the background program outlived its run");
    }

    #[test]
    fn quitting_ends_every_run() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("late.txt");
        let runs = CodeRuns::default();
        let seen = start(&runs, &runtime, "run", &leaves_a_child(&file, "sleep 30"));
        wait_for_output(&seen, "started");
        // From inside a runtime, as the daemon's shutdown is.
        runtime.block_on(async { runs.kill_all() });
        std::thread::sleep(Duration::from_secs(6));
        assert!(!file.exists(), "the child program outlived the host");
        assert!(!runs.running());
    }
}
