//! Long commands an agent hands Deck with `"$APEX_DECK_BIN" task run`. Deck,
//! not the agent's process, runs the command, so it keeps going after the
//! agent's turn ends. When it exits, Host wakes the same agent in the same
//! thread with the result (see `host/command_wake_runtime.rs`).
//!
//! State: one JSON record per command in `<data>/command-wake/`, next to its
//! log. A record stays until its result has been delivered, so a daemon
//! restart can still tell the agent what happened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The hard ceiling for one command. Stop cancels it sooner.
pub const TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// How much of the log's end goes into the wake note.
pub const TAIL_LINES: usize = 40;
pub const TAIL_BYTES: usize = 8 * 1024;
/// How often undelivered results are retried while the thread is busy.
pub const RETRY_EVERY: Duration = Duration::from_secs(15);
/// After this many failed wake attempts, Deck posts the result as a plain note.
pub const MAX_ATTEMPTS: u32 = 20;
/// The variable that lets a process call the daemon. A background command
/// must not keep it after the agent's turn ends.
pub const SOCKET_VAR: &str = "APEX_DECK_PHONE_SOCKET";
const MAX_ARGV_BYTES: usize = 32 * 1024;
const MAX_ENV_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Exited { code: i32 },
    /// Ended by a signal, with no exit code.
    Killed,
    TimedOut,
    /// The person pressed Stop, or the thread was deleted or archived.
    Stopped,
    /// The command could not start or be watched.
    Failed { error: String },
    /// Deck restarted while it ran.
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finished {
    pub outcome: Outcome,
    pub duration_ms: u64,
    pub tail: String,
    #[serde(default)]
    pub attempts: u32,
    /// Stop was pressed after the command ended but before its result was
    /// delivered: post it as a plain note and don't wake the agent.
    #[serde(default)]
    pub silenced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundCommandStatus {
    Running,
    Delivering,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundCommandView {
    pub id: String,
    pub bot: String,
    pub command: String,
    pub started_ms: u64,
    pub status: BackgroundCommandStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub room: String,
    pub bot: String,
    pub command: String,
    pub cwd: PathBuf,
    pub log: PathBuf,
    pub started_ms: u64,
    #[serde(default)]
    pub finished: Option<Finished>,
}

pub struct Request {
    pub room: String,
    pub bot: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

struct Running {
    room: String,
    bot: String,
    command: String,
    stop: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
}

pub struct CommandWake {
    dir: PathBuf,
    timeout: Duration,
    registry: apex_adapters::OwnedProcessRegistry,
    records: Mutex<HashMap<String, Record>>,
    running: Mutex<HashMap<String, Running>>,
    delivering: Mutex<HashSet<String>>,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn view_of(record: &Record, running: &HashMap<String, Running>) -> Option<BackgroundCommandView> {
    if let Some(run) = running.get(&record.id) {
        if run.stop.load(Ordering::SeqCst) {
            return None;
        }
        return Some(BackgroundCommandView {
            id: record.id.clone(),
            bot: record.bot.clone(),
            command: record.command.clone(),
            started_ms: record.started_ms,
            status: BackgroundCommandStatus::Running,
        });
    }
    match &record.finished {
        Some(finished) if finished.outcome == Outcome::Stopped || finished.silenced => None,
        Some(_) => Some(BackgroundCommandView {
            id: record.id.clone(),
            bot: record.bot.clone(),
            command: record.command.clone(),
            started_ms: record.started_ms,
            status: BackgroundCommandStatus::Delivering,
        }),
        None => Some(BackgroundCommandView {
            id: record.id.clone(),
            bot: record.bot.clone(),
            command: record.command.clone(),
            started_ms: record.started_ms,
            status: BackgroundCommandStatus::Running,
        }),
    }
}

/// Shell-style display of `argv` for notes and logs.
pub fn display(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The last `TAIL_LINES` lines of `log`, capped at `TAIL_BYTES` so one long
/// minified line can't bloat the thread.
pub fn tail(log: &Path) -> String {
    let Ok(mut file) = std::fs::File::open(log) else { return String::new() };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub((TAIL_BYTES * 4) as u64);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    tail_of(&String::from_utf8_lossy(&bytes))
}

fn tail_of(text: &str) -> String {
    let text = text.trim_end_matches(['\n', '\r']);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    if out.len() > TAIL_BYTES {
        let mut cut = out.len() - TAIL_BYTES;
        while !out.is_char_boundary(cut) {
            cut += 1;
        }
        out = format!("…{}", &out[cut..]);
    }
    out
}

impl CommandWake {
    /// Load saved records. A command still marked running was cut off by a
    /// restart: its leftover processes are stopped and it becomes `Lost`.
    pub fn load(data: &Path) -> Self {
        Self::load_with_timeout(data, TIMEOUT)
    }

    pub fn load_with_timeout(data: &Path, timeout: Duration) -> Self {
        let dir = data.join("command-wake");
        let processes = dir.join("processes");
        let _ = std::fs::create_dir_all(&processes);
        let registry_dir = processes.canonicalize().ok();
        if let Some(Err(why)) = registry_dir.as_deref().map(apex_adapters::recover_owned_processes) {
            eprintln!("[apex-deck] background commands left from the last run: {why}");
        }
        let this = Self {
            registry: apex_adapters::OwnedProcessRegistry::new(registry_dir),
            timeout,
            records: Mutex::default(),
            running: Mutex::default(),
            delivering: Mutex::default(),
            dir,
        };
        let mut records = HashMap::new();
        for entry in std::fs::read_dir(&this.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(mut record) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Record>(&b).ok()) else {
                continue;
            };
            if record.finished.is_none() {
                record.finished = Some(Finished {
                    outcome: Outcome::Lost,
                    duration_ms: now_ms().saturating_sub(record.started_ms),
                    tail: tail(&record.log),
                    attempts: 0,
                    silenced: false,
                });
                let _ = this.save(&record);
            }
            records.insert(record.id.clone(), record);
        }
        *this.records.lock().unwrap() = records;
        this
    }

    fn save(&self, record: &Record) -> Result<(), String> {
        let path = self.dir.join(format!("{}.json", record.id));
        let temp = self.dir.join(format!("{}.json.tmp", record.id));
        let bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
        std::fs::write(&temp, bytes).map_err(|e| format!("Could not save the command record: {e}"))?;
        std::fs::rename(&temp, &path).map_err(|e| format!("Could not save the command record: {e}"))
    }

    pub fn get(&self, id: &str) -> Option<Record> {
        self.records.lock().unwrap().get(id).cloned()
    }

    /// Finished results not yet delivered, oldest first.
    pub fn pending(&self) -> Vec<Record> {
        let mut out: Vec<Record> = self.records.lock().unwrap().values().filter(|r| r.finished.is_some()).cloned().collect();
        out.sort_by_key(|r| r.started_ms);
        out
    }

    pub fn running_for(&self, room: &str, bot: &str) -> Option<String> {
        self.running.lock().unwrap().values().find(|r| r.room == room && r.bot == bot).map(|r| r.command.clone())
    }

    /// Whether `bot` in `room` has a command running or a result not yet
    /// delivered. `start` and `delivered` keep this true with no gap between.
    pub fn has_for(&self, room: &str, bot: &str) -> bool {
        self.records.lock().unwrap().values().any(|r| r.room == room && r.bot == bot)
    }

    /// Active background commands for one thread, oldest first. Cancelled or
    /// silenced commands are omitted immediately so Stop clears UI state at once.
    pub fn views_for_room(&self, room: &str) -> Vec<BackgroundCommandView> {
        let running = self.running.lock().unwrap();
        let records = self.records.lock().unwrap();
        let mut views: Vec<BackgroundCommandView> = records
            .values()
            .filter(|r| r.room == room)
            .filter_map(|r| view_of(r, &running))
            .collect();
        views.sort_by(|a, b| a.started_ms.cmp(&b.started_ms).then_with(|| a.id.cmp(&b.id)));
        views
    }

    /// Every thread's active background commands, keyed by room id.
    pub fn views_all(&self) -> BTreeMap<String, Vec<BackgroundCommandView>> {
        let running = self.running.lock().unwrap();
        let records = self.records.lock().unwrap();
        let mut by_room: BTreeMap<String, Vec<BackgroundCommandView>> = BTreeMap::new();
        for record in records.values() {
            if let Some(view) = view_of(record, &running) {
                by_room.entry(record.room.clone()).or_default().push(view);
            }
        }
        for views in by_room.values_mut() {
            views.sort_by(|a, b| a.started_ms.cmp(&b.started_ms).then_with(|| a.id.cmp(&b.id)));
        }
        by_room
    }

    /// Only one delivery attempt per result at a time.
    pub fn claim(&self, id: &str) -> Option<Claim<'_>> {
        self.delivering.lock().unwrap().insert(id.to_owned()).then(|| Claim { owner: self, id: id.to_owned() })
    }

    /// The result reached the thread: forget the record and keep the log.
    pub fn delivered(&self, id: &str) {
        self.records.lock().unwrap().remove(id);
        let _ = std::fs::remove_file(self.dir.join(format!("{id}.json")));
    }

    /// Count a failed wake. Returns the new count.
    pub fn failed_attempt(&self, id: &str) -> u32 {
        let mut records = self.records.lock().unwrap();
        let Some(record) = records.get_mut(id) else { return 0 };
        let Some(finished) = record.finished.as_mut() else { return 0 };
        finished.attempts += 1;
        let attempts = finished.attempts;
        let record = record.clone();
        drop(records);
        let _ = self.save(&record);
        attempts
    }

    /// Stop `bot`'s command in `room`, or every command there when `bot` is
    /// `None`. A result that already came in but hasn't been delivered is
    /// silenced, so it can't wake the agent after Stop. Returns how many
    /// commands or results were affected.
    pub fn cancel(&self, room: &str, bot: Option<&str>) -> usize {
        // Same lock order as `finish`: a command is either still running here
        // or already has its result in `records`.
        let running = self.running.lock().unwrap();
        let mut records = self.records.lock().unwrap();
        let mine = |r: &str, b: &str| r == room && bot.is_none_or(|bot| b == bot);
        let mut count = 0;
        for run in running.values().filter(|r| mine(&r.room, &r.bot)) {
            run.stop.store(true, Ordering::SeqCst);
            run.wake.notify_one();
            count += 1;
        }
        for record in records.values_mut().filter(|r| mine(&r.room, &r.bot)) {
            let Some(finished) = record.finished.as_mut() else { continue };
            if !finished.silenced {
                finished.silenced = true;
                let _ = self.save(record);
                count += 1;
            }
        }
        count
    }

    /// The thread is gone: stop its commands and drop every record for it,
    /// running or finished, so nothing is posted there afterwards. Returns how
    /// many records were dropped.
    pub fn forget_room(&self, room: &str) -> usize {
        // Both locks at once, in `start`'s order, so a command starting right
        // now is either stopped and dropped here or refused afterwards.
        let running = self.running.lock().unwrap();
        let mut records = self.records.lock().unwrap();
        for run in running.values().filter(|r| r.room == room) {
            run.stop.store(true, Ordering::SeqCst);
            run.wake.notify_one();
        }
        let ids: Vec<String> = records.values().filter(|r| r.room == room).map(|r| r.id.clone()).collect();
        let count = ids.len();
        for id in &ids {
            records.remove(id);
        }
        drop(records);
        drop(running);
        for id in ids {
            let _ = std::fs::remove_file(self.dir.join(format!("{id}.json")));
        }
        count
    }

    /// Validate and start one command. `done` runs once with the record's id
    /// after the result is saved. One command per agent per thread.
    pub fn start(
        self: &Arc<Self>,
        request: Request,
        done: impl FnOnce(String) + Send + 'static,
    ) -> Result<Record, String> {
        let Request { room, bot, argv, cwd, env } = request;
        if argv.is_empty() || argv[0].trim().is_empty() {
            return Err("Name the command after --, for example: task run --turn <turn-id> -- npm run build".into());
        }
        if argv.iter().map(String::len).sum::<usize>() > MAX_ARGV_BYTES {
            return Err("That command is too long.".into());
        }
        if env.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > MAX_ENV_BYTES {
            return Err("The command's environment is too large.".into());
        }
        let command = display(&argv);
        let mut running = self.running.lock().unwrap();
        if let Some(other) = running.values().find(|r| r.room == room && r.bot == bot) {
            return Err(format!("You already have a command running in this thread: {}. Wait for its result.", other.command));
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = format!("{}-{}-{}", now_ms(), std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst));
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let log = self.dir.join(format!("{id}.log"));
        let file = std::fs::File::create(&log).map_err(|e| format!("Could not create the log: {e}"))?;
        let err_file = file.try_clone().map_err(|e| e.to_string())?;
        let record = Record { id: id.clone(), room: room.clone(), bot: bot.clone(), command: command.clone(), cwd: cwd.clone(), log, started_ms: now_ms(), finished: None };
        self.save(&record)?;

        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.args(&argv[1..]).current_dir(&cwd).stdin(std::process::Stdio::null()).stdout(file).stderr(err_file).kill_on_drop(true);
        // The agent's environment when it sent one, else Deck's; never the socket.
        let env: Vec<(String, String)> = if env.is_empty() { std::env::vars().collect() } else { env };
        // Windows variable names ignore case.
        cmd.envs(env.iter().filter(|(k, _)| !k.eq_ignore_ascii_case(SOCKET_VAR)).map(|(k, v)| (k, v)));
        let child = match self.registry.spawn_cleared(&mut cmd) {
            Ok(child) => child,
            Err(why) => {
                let _ = std::fs::remove_file(self.dir.join(format!("{id}.json")));
                return Err(format!("Could not start {command}: {why}"));
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(tokio::sync::Notify::new());
        // Insert into both maps under both locks, like `finish` and
        // `forget_room`, so neither can see one without the other.
        let mut records = self.records.lock().unwrap();
        running.insert(id.clone(), Running { room, bot, command, stop: stop.clone(), wake: wake.clone() });
        records.insert(id.clone(), record.clone());
        drop(records);
        drop(running);

        let this = Arc::clone(self);
        let timeout = self.timeout;
        let log_id = id;
        tokio::spawn(async move {
            let started = Instant::now();
            let mut child = child;
            let outcome = tokio::select! {
                status = child.wait() => match status {
                    Ok(status) => match status.code() {
                        Some(code) => Outcome::Exited { code },
                        None => Outcome::Killed,
                    },
                    Err(why) => Outcome::Failed { error: why.to_string() },
                },
                _ = async { while !stop.load(Ordering::SeqCst) { wake.notified().await } } => Outcome::Stopped,
                _ = tokio::time::sleep(timeout) => Outcome::TimedOut,
            };
            if let Err(why) = child.terminate_tree().await {
                eprintln!("[apex-deck] could not stop background command {log_id}: {why}");
            }
            let _ = child.wait().await;
            this.finish(&log_id, outcome, started.elapsed());
            done(log_id);
        });
        Ok(record)
    }

    fn finish(&self, id: &str, outcome: Outcome, elapsed: Duration) {
        let mut running = self.running.lock().unwrap();
        // Stop pressed as the command exited on its own still counts as Stop.
        let silenced = running.remove(id).is_some_and(|run| run.stop.load(Ordering::SeqCst));
        let mut records = self.records.lock().unwrap();
        drop(running);
        // Forgotten with its thread: nothing to record.
        let Some(record) = records.get_mut(id) else { return };
        record.finished = Some(Finished { outcome, duration_ms: elapsed.as_millis() as u64, tail: tail(&record.log), attempts: 0, silenced });
        let record = record.clone();
        drop(records);
        if let Err(why) = self.save(&record) {
            eprintln!("[apex-deck] {why}");
        }
    }
}

pub struct Claim<'a> {
    owner: &'a CommandWake,
    id: String,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.owner.delivering.lock().unwrap().remove(&self.id);
    }
}

fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, (secs % 3600) / 60),
    }
}

/// The note Deck posts for `record`. `woken` is false for a passive note no
/// agent turn follows.
pub fn note(record: &Record, woken: bool) -> String {
    use crate::deck_notes::{DONE, FAILED, STOPPED, WARN};
    let Some(finished) = &record.finished else { return String::new() };
    let took = duration(finished.duration_ms);
    let (mark, what) = match &finished.outcome {
        Outcome::Exited { code: 0 } => (DONE, format!("finished: exit 0 after {took}.")),
        Outcome::Exited { code } => (FAILED, format!("failed: exit {code} after {took}.")),
        Outcome::Killed => (FAILED, format!("was killed by a signal after {took}.")),
        Outcome::TimedOut => (STOPPED, format!("hit the {}-hour limit, so I stopped it.", TIMEOUT.as_secs() / 3600)),
        Outcome::Stopped => (STOPPED, format!("was stopped after {took}.")),
        Outcome::Failed { error } => (FAILED, format!("could not be watched: {error}")),
        Outcome::Lost => (WARN, "was cut off when Deck restarted, so the command result was lost.".to_owned()),
    };
    let mut text = format!("{mark} **Your background command {what}**\n\n`{}` in {}\nLog: {}", record.command, record.cwd.display(), record.log.display());
    if !finished.tail.trim().is_empty() {
        text.push_str(&format!("\nLast lines:\n```\n{}\n```", finished.tail.replace("```", "``\u{200b}`")));
    }
    if woken {
        text.push_str("\nCarry on from here.");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("command-wake-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn sh(script: &str) -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }

    async fn run(wake: &Arc<CommandWake>, room: &str, argv: Vec<String>, env: Vec<(String, String)>) -> (Record, tokio::sync::oneshot::Receiver<String>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let cwd = std::env::temp_dir().canonicalize().unwrap();
        let record = wake.start(Request { room: room.into(), bot: "jig".into(), argv, cwd, env }, move |id| { let _ = tx.send(id); }).unwrap();
        (record, rx)
    }

    #[test]
    fn the_tail_keeps_the_last_lines_within_the_byte_cap() {
        let text: String = (1..=100).map(|n| format!("line {n}\n")).collect();
        let tail = tail_of(&text);
        assert_eq!(tail.lines().count(), TAIL_LINES);
        assert!(tail.starts_with("line 61") && tail.ends_with("line 100"));
        let long = "x".repeat(20_000);
        let capped = tail_of(&long);
        assert!(capped.len() <= TAIL_BYTES + "…".len() && capped.starts_with('…'));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exit_codes_and_output_are_recorded_and_the_socket_is_stripped() {
        let data = temp();
        let wake = Arc::new(CommandWake::load(&data));
        let env = vec![("PATH".into(), std::env::var("PATH").unwrap()), (SOCKET_VAR.into(), "/tmp/daemon.sock".into())];
        let (record, done) = run(&wake, "r", sh("echo start; echo \"socket=${APEX_DECK_PHONE_SOCKET:-none}\"; exit 3"), env).await;
        assert_eq!(done.await.unwrap(), record.id);
        let finished = wake.get(&record.id).unwrap().finished.unwrap();
        assert_eq!(finished.outcome, Outcome::Exited { code: 3 });
        assert_eq!(finished.tail, "start\nsocket=none");
        assert!(note(&wake.get(&record.id).unwrap(), true).contains("failed: exit 3"));
        let (ok, done) = run(&wake, "r", sh("echo fine"), vec![]).await;
        done.await.unwrap();
        assert_eq!(wake.get(&ok.id).unwrap().finished.unwrap().outcome, Outcome::Exited { code: 0 });
        assert_eq!(wake.pending().len(), 2);
        wake.delivered(&record.id);
        assert_eq!(wake.pending().len(), 1);
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_second_command_is_refused_while_one_runs_and_stop_cancels_it() {
        let data = temp();
        let wake = Arc::new(CommandWake::load(&data));
        let (record, done) = run(&wake, "r", sh("sleep 30"), vec![]).await;
        let again = wake.start(Request { room: "r".into(), bot: "jig".into(), argv: sh("true"), cwd: data.clone(), env: vec![] }, |_| {});
        assert!(again.unwrap_err().contains("already have a command running"));
        assert_eq!(wake.cancel("other", None), 0);
        assert_eq!(wake.cancel("r", Some("someone-else")), 0);
        assert_eq!(wake.cancel("r", Some("jig")), 1);
        tokio::time::timeout(Duration::from_secs(10), done).await.unwrap().unwrap();
        assert_eq!(wake.get(&record.id).unwrap().finished.unwrap().outcome, Outcome::Stopped);
        assert!(wake.running_for("r", "jig").is_none());
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_time_limit_kills_the_command() {
        let data = temp();
        let wake = Arc::new(CommandWake::load_with_timeout(&data, Duration::from_millis(300)));
        let (record, done) = run(&wake, "r", sh("echo begun; sleep 30"), vec![]).await;
        tokio::time::timeout(Duration::from_secs(10), done).await.unwrap().unwrap();
        let finished = wake.get(&record.id).unwrap().finished.unwrap();
        assert_eq!(finished.outcome, Outcome::TimedOut);
        assert_eq!(finished.tail, "begun");
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stop_silences_a_result_that_is_waiting_to_be_delivered() {
        let data = temp();
        let wake = Arc::new(CommandWake::load(&data));
        let (record, done) = run(&wake, "r", sh("echo built"), vec![]).await;
        done.await.unwrap();
        assert!(!wake.get(&record.id).unwrap().finished.unwrap().silenced);
        assert_eq!(wake.cancel("r", Some("someone-else")), 0);
        assert_eq!(wake.cancel("r", Some("jig")), 1);
        assert!(wake.get(&record.id).unwrap().finished.unwrap().silenced);
        assert!(CommandWake::load(&data).get(&record.id).unwrap().finished.unwrap().silenced, "kept across a restart");
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn forgetting_a_room_drops_running_commands_too() {
        let data = temp();
        let wake = Arc::new(CommandWake::load(&data));
        let (record, done) = run(&wake, "r", sh("sleep 30"), vec![]).await;
        wake.forget_room("r");
        assert!(wake.get(&record.id).is_none());
        tokio::time::timeout(Duration::from_secs(10), done).await.unwrap().unwrap();
        assert!(wake.get(&record.id).is_none(), "finish records nothing for a forgotten room");
        assert!(wake.pending().is_empty());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_restart_turns_a_running_command_into_a_lost_result() {
        let data = temp();
        let dir = data.join("command-wake");
        std::fs::create_dir_all(&dir).unwrap();
        let record = Record { id: "1-ab".into(), room: "r".into(), bot: "jig".into(), command: "npm run build".into(), cwd: data.clone(), log: dir.join("1-ab.log"), started_ms: 1, finished: None };
        std::fs::write(&record.log, "compiling\n").unwrap();
        std::fs::write(dir.join("1-ab.json"), serde_json::to_vec(&record).unwrap()).unwrap();
        let wake = CommandWake::load(&data);
        let loaded = wake.get("1-ab").unwrap();
        assert_eq!(loaded.finished.as_ref().unwrap().outcome, Outcome::Lost);
        assert!(note(&loaded, true).contains("Deck restarted, so the command result was lost"));
        let reloaded = CommandWake::load(&data);
        assert_eq!(reloaded.pending().len(), 1, "the lost result is kept until delivered");
        reloaded.forget_room("r");
        assert!(CommandWake::load(&data).pending().is_empty());
        let _ = std::fs::remove_dir_all(data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn views_track_running_delivering_and_immediate_cancel() {
        let data = temp();
        let wake = Arc::new(CommandWake::load(&data));
        let (record, done) = run(&wake, "r1", sh("echo hi"), vec![]).await;
        assert_eq!(done.await.unwrap(), record.id);
        let delivering = wake.views_for_room("r1");
        assert_eq!(delivering.len(), 1);
        assert_eq!(delivering[0].id, record.id);
        assert_eq!(delivering[0].bot, "jig");
        assert_eq!(delivering[0].status, BackgroundCommandStatus::Delivering);
        assert_eq!(wake.views_all().get("r1"), Some(&delivering));
        wake.delivered(&record.id);
        assert!(wake.views_for_room("r1").is_empty());
        assert!(wake.views_all().is_empty());

        let (long, done) = run(&wake, "r2", sh("sleep 30"), vec![]).await;
        let running = wake.views_for_room("r2");
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].id, long.id);
        assert_eq!(running[0].status, BackgroundCommandStatus::Running);
        assert_eq!(wake.cancel("r2", Some("jig")), 1);
        // Cancelled commands disappear immediately, even before the child exits.
        assert!(wake.views_for_room("r2").is_empty());
        assert!(wake.views_all().is_empty());
        tokio::time::timeout(Duration::from_secs(10), done).await.unwrap().unwrap();
        assert!(wake.views_for_room("r2").is_empty());
        let _ = std::fs::remove_dir_all(data);
    }
}
