//! Terminal sessions. Each pane in the UI owns one pseudo-terminal here.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::{Arc, Condvar, Mutex, atomic::{AtomicU64, Ordering}};
use std::time::{SystemTime, UNIX_EPOCH};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};

/// Called with terminal output as it arrives.
pub type OutputSink = Box<dyn Fn(u64, &str) + Send>;
/// Called once when the program in the terminal exits, unless another program
/// has started under its id: that exit isn't the new one's.
pub type ExitSink = Box<dyn FnOnce(Option<u32>) + Send>;

struct Session {
    generation: u64,
    lane: Arc<Lane>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

impl Session {
    /// Give a terminal its helpers: one sends typing, one resizes. Each owns
    /// its side of the terminal and drops it when the session is gone, so a
    /// terminal that blocks holds up nothing but its own helpers.
    fn open(
        generation: u64,
        writer: Box<dyn Write + Send>,
        resize: impl FnMut(PtySize) + Send + 'static,
        killer: Box<dyn ChildKiller + Send + Sync>,
    ) -> Self {
        let lane = Arc::new(Lane::default());
        let typing = Arc::clone(&lane);
        std::thread::spawn(move || typing.send_input(writer));
        let sizing = Arc::clone(&lane);
        std::thread::spawn(move || sizing.send_sizes(resize));
        Session { generation, lane, killer }
    }
}

impl Drop for Session {
    /// Only tells the helpers to finish; never waits for them.
    fn drop(&mut self) {
        self.lane.close();
    }
}

/// Most bytes of typing one terminal holds, counting what is being sent. The
/// same as the daemon's largest message, so any paste that arrives fits.
const INPUT_LIMIT: usize = 32 * 1024 * 1024;

/// What is waiting to reach one terminal.
#[derive(Default)]
struct Lane {
    state: Mutex<LaneState>,
    changed: Condvar,
}

#[derive(Default)]
struct LaneState {
    /// Typing in order, each with the resize request it has to follow.
    input: VecDeque<(u64, Vec<u8>)>,
    /// Bytes waiting or being sent.
    pending: usize,
    /// The newest size not yet applied.
    size: Option<PtySize>,
    resize_requested: u64,
    resize_done: u64,
    /// Why sending failed. Nothing more is accepted afterwards.
    failed: Option<String>,
    closed: bool,
}

impl Lane {
    /// Queue typing. `false` if the terminal was closed.
    fn type_in(&self, data: &str) -> Result<bool, String> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Ok(false);
        }
        if let Some(why) = &state.failed {
            return Err(why.clone());
        }
        if data.len() > INPUT_LIMIT - state.pending {
            return Err("the terminal is not accepting input, so this text was not sent".into());
        }
        if !data.is_empty() {
            state.pending += data.len();
            let after = state.resize_requested;
            state.input.push_back((after, data.as_bytes().to_vec()));
            self.changed.notify_all();
        }
        Ok(true)
    }

    /// Ask for a new size. `false` if the terminal was closed.
    fn resize_to(&self, size: PtySize) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return false;
        }
        state.size = Some(size);
        state.resize_requested += 1;
        self.changed.notify_all();
        true
    }

    /// Discard what is waiting and let the helpers finish.
    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.size = None;
        state.input.clear();
        self.changed.notify_all();
    }

    fn send_input(&self, mut writer: Box<dyn Write + Send>) {
        let mut state = self.state.lock().unwrap();
        loop {
            state = self
                .changed
                .wait_while(state, |s| !s.closed && s.input.front().is_none_or(|(after, _)| *after > s.resize_done))
                .unwrap();
            if state.closed {
                break;
            }
            let Some((_, data)) = state.input.pop_front() else { continue };
            drop(state);
            let sent = writer.write_all(&data).and_then(|()| writer.flush());
            state = self.state.lock().unwrap();
            state.pending -= data.len();
            if let Err(why) = sent {
                state.failed = Some(format!("the terminal stopped accepting input: {why}"));
                state.input.clear();
            }
        }
        // Dropping the writer can block, so do it without the lock.
        drop(state);
        drop(writer);
    }

    fn send_sizes(&self, mut resize: impl FnMut(PtySize)) {
        let mut state = self.state.lock().unwrap();
        loop {
            state = self.changed.wait_while(state, |s| !s.closed && s.size.is_none()).unwrap();
            if state.closed {
                break;
            }
            let Some(size) = state.size.take() else { continue };
            let request = state.resize_requested;
            drop(state);
            resize(size);
            state = self.state.lock().unwrap();
            state.resize_done = request;
            self.changed.notify_all();
        }
        // The same for the side of the terminal that `resize` owns.
        drop(state);
        drop(resize);
    }
}

/// All open terminal sessions, keyed by pane id.
#[derive(Default, Clone)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    records: Arc<Mutex<HashMap<String, PtyRecord>>>,
    generation: Arc<AtomicU64>,
}

const HISTORY_LIMIT: usize = 256 * 1024;
const EXIT_RETENTION_MS: u64 = 5 * 60 * 1000;
const DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtySummary { pub id: String, pub name: String, pub project: Option<String>, pub cwd: Option<String>, pub tail: String, #[serde(skip_serializing_if = "Option::is_none")] pub matched: Option<String>, pub state: String, pub exit_code: Option<u32>, pub last_activity: u64, pub cursor: u64 }

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PtySnapshot { pub id: String, pub output: String, pub cursor: u64, pub state: String, pub exit_code: Option<u32> }

struct PtyRecord { generation: u64, name: String, project: Option<String>, cwd: Option<String>, state: String, exit_code: Option<u32>, last_activity: u64, cursor: u64, history: VecDeque<u8>, exited_at: Option<u64> }

const TAIL_LIMIT: usize = 4096;

pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes(); let mut out = Vec::with_capacity(bytes.len()); let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != 0x1b { out.push(bytes[i]); i += 1; continue; }
        i += 1; if i >= bytes.len() { break; }
        match bytes[i] {
            b'[' => { i += 1; while i < bytes.len() { let b = bytes[i]; i += 1; if (0x40..=0x7e).contains(&b) { break; } } }
            b']' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == 0x07 { i += 1; break; }
                    if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'\\') { i += 2; break; }
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    String::from_utf8_lossy(&out).lines().map(|line| line.rsplit('\r').next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

fn history_text(history: &VecDeque<u8>, limit: usize) -> String {
    let start = history.len().saturating_sub(limit);
    let bytes: Vec<_> = history.iter().skip(start).copied().skip_while(|byte| byte & 0xC0 == 0x80).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

/// Forget terminals that ended more than `EXIT_RETENTION_MS` ago.
fn prune(records: &mut HashMap<String, PtyRecord>, now: u64) {
    records.retain(|_, record| record.exited_at.is_none_or(|at| now.saturating_sub(at) <= EXIT_RETENTION_MS));
}

pub struct SpawnOptions {
    pub name: Option<String>,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 }
}

fn clean_name(name: &str) -> String {
    let cleaned: String = name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
    if cleaned.is_empty() { "shell".into() } else { cleaned }
}

/// Holds back the bytes of a character that has only partly arrived.
#[derive(Default)]
pub(crate) struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        match std::str::from_utf8(&self.pending) {
            Ok(_) => String::from_utf8(std::mem::take(&mut self.pending)).unwrap_or_default(),
            Err(e) if e.error_len().is_none() => {
                let rest = self.pending.split_off(e.valid_up_to());
                let text = String::from_utf8(std::mem::replace(&mut self.pending, rest));
                text.unwrap_or_default()
            }
            Err(_) => {
                let text = String::from_utf8_lossy(&self.pending).into_owned();
                self.pending.clear();
                text
            }
        }
    }
}

impl PtyManager {
    /// Start a program in a new terminal. Replaces any session already
    /// using `id`.
    pub fn spawn(
        &self,
        id: &str,
        options: SpawnOptions,
        on_output: OutputSink,
        on_exit: ExitSink,
    ) -> Result<(), String> {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        // From here the old program's output and exit no longer count for this id.
        let mut replaced = false;
        if let Some(record) = self.records.lock().unwrap().get_mut(id) {
            replaced = record.state == "running";
            record.generation = generation;
            record.state = "exited".into();
            record.exit_code = None;
            record.exited_at = Some(now_ms());
        }
        self.kill(id);

        let (master, mut child, mut reader, writer) = match Self::start(&options) {
            Ok(started) => started,
            Err(why) => {
                // Nothing runs under this id now, and the old program's own exit is not reported any more.
                if replaced { on_exit(None); }
                return Err(why);
            }
        };
        let killer = child.clone_killer();

        let project = options.cwd.as_deref().filter(|c| !c.is_empty()).and_then(|c| {
            std::path::Path::new(c).file_name().map(|name| name.to_string_lossy().into_owned())
        });
        let resize = move |size| {
            let _ = master.resize(size);
        };
        let session = Session::open(generation, writer, resize, killer);
        let previous = self.sessions.lock().unwrap().insert(id.to_string(), session);
        drop(previous);

        {
            let now = now_ms();
            let mut records = self.records.lock().unwrap();
            prune(&mut records, now);
            // A pane that starts again under the same id keeps counting, so a
            // phone already attached to it doesn't drop the new output as old.
            let cursor = records.get(id).map_or(0, |old| old.cursor);
            records.insert(id.to_string(), PtyRecord {
                generation, name: clean_name(options.name.as_deref().unwrap_or("shell")), project, cwd: options.cwd.clone(), state: "running".into(), exit_code: None,
                last_activity: now, cursor, history: VecDeque::new(), exited_at: None,
            });
        }

        let records = Arc::clone(&self.records);
        let output_id = id.to_string();
        let output_generation = generation;
        // Dropped when the reader thread ends, which tells the exit thread
        // that all output has been read.
        let (drained_tx, drained_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _drained = drained_tx;
            let mut decoder = Utf8Stream::default();
            let mut buffer = [0u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        let text = decoder.push(&buffer[..read]);
                        if !text.is_empty() {
                            let cursor = {
                                let mut records = records.lock().unwrap();
                                let Some(record) = records.get_mut(&output_id).filter(|r| r.generation == output_generation) else { continue };
                                record.cursor = record.cursor.saturating_add(1);
                                record.last_activity = now_ms();
                                record.history.extend(text.as_bytes());
                                while record.history.len() > HISTORY_LIMIT { record.history.pop_front(); }
                                record.cursor
                            };
                            on_output(cursor, &text);
                        }
                    }
                }
            }
        });

        let sessions = Arc::clone(&self.sessions);
        let records = Arc::clone(&self.records);
        let id = id.to_string();
        let exit_generation = generation;
        std::thread::spawn(move || {
            let code = child.wait().ok().map(|status| status.exit_code());
            // Read all output before closing the session. Dropping its writer
            // sends a newline and EOF, which Linux echoes back as output, and
            // watchers should see the last output before the exit. A
            // background job can keep the terminal open, so don't wait long.
            let _ = drained_rx.recv_timeout(DRAIN_TIMEOUT);
            let mut sessions = sessions.lock().unwrap();
            let ended = if sessions.get(&id).is_some_and(|session| session.generation == exit_generation) {
                sessions.remove(&id)
            } else {
                None
            };
            drop(sessions);
            drop(ended);
            let mut records = records.lock().unwrap();
            if records.get(&id).is_some_and(|record| record.generation != exit_generation) { return; }
            if let Some(record) = records.get_mut(&id) {
                record.state = "exited".into();
                record.exit_code = code;
                record.last_activity = now_ms();
                record.exited_at = Some(record.last_activity);
            }
            drop(records);
            on_exit(code);
        });

        Ok(())
    }

    /// Open a terminal and start the program in it.
    #[allow(clippy::type_complexity)]
    fn start(options: &SpawnOptions) -> Result<(Box<dyn MasterPty + Send>, Box<dyn portable_pty::Child + Send + Sync>, Box<dyn Read + Send>, Box<dyn Write + Send>), String> {
        #[cfg(target_os = "macos")]
        apex_adapters::ready_to_fork();
        let pair = native_pty_system()
            .openpty(size(options.cols, options.rows))
            .map_err(|e| format!("could not open a terminal: {e}"))?;

        let mut command = CommandBuilder::new(&options.program);
        command.args(&options.args);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        if let Some(cwd) = options.cwd.as_deref().filter(|c| !c.is_empty()) {
            command.cwd(cwd);
        }

        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| format!("could not start `{}`: {e}", options.program))?;
        // The child holds its own copy of the slave side. Dropping ours lets
        // the reader see end-of-file when the child exits.
        drop(pair.slave);

        let reader =
            pair.master.try_clone_reader().map_err(|e| format!("could not read the terminal: {e}"))?;
        let writer =
            pair.master.take_writer().map_err(|e| format!("could not write to the terminal: {e}"))?;
        Ok((pair.master, child, reader, writer))
    }

    /// Queue keystrokes for a terminal. Returns once they are accepted, not
    /// sent: a failure to send shows on the next call.
    pub fn write(&self, id: &str, data: &str) -> Result<(), String> {
        match self.lane(id) {
            Some(lane) if lane.type_in(data)? => Ok(()),
            _ => Err(format!("no terminal with id {id}")),
        }
    }

    /// Queue a new size for a terminal. Typing queued after it waits for it.
    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        match self.lane(id) {
            Some(lane) if lane.resize_to(size(cols, rows)) => Ok(()),
            _ => Err(format!("no terminal with id {id}")),
        }
    }

    /// One terminal's queue, without keeping the shared list locked.
    fn lane(&self, id: &str) -> Option<Arc<Lane>> {
        self.sessions.lock().unwrap().get(id).map(|session| Arc::clone(&session.lane))
    }

    /// Stop the program in a terminal. Does nothing if it already ended.
    pub fn kill(&self, id: &str) {
        let removed = self.sessions.lock().unwrap().remove(id);
        if let Some(mut session) = removed {
            // Stop the program first; dropping the session then discards its typing.
            let _ = session.killer.kill();
        }
    }

    pub fn kill_all(&self) {
        let mut all: Vec<Session> = self.sessions.lock().unwrap().drain().map(|(_, session)| session).collect();
        // Signal every program before any cleanup starts.
        for session in &mut all {
            let _ = session.killer.kill();
        }
    }

    pub fn list(&self, query: Option<&str>) -> Vec<PtySummary> {
        let now = now_ms();
        let mut records_guard = self.records.lock().unwrap();
        prune(&mut records_guard, now);
        let records: Vec<_> = records_guard.iter().map(|(id, r)| (id.clone(), r.name.clone(), r.project.clone(), r.cwd.clone(), r.state.clone(), r.exit_code, r.last_activity, r.cursor, r.history.clone())).collect();
        drop(records_guard);
        let query = query.map(str::trim).filter(|q| !q.is_empty()).map(|q| q.chars().take(100).collect::<String>());
        let mut items: Vec<_> = records.into_iter().filter_map(|(id, name, project, cwd, state, exit_code, last_activity, cursor, history)| {
            let tail = history_text(&history, TAIL_LIMIT);
            let matched = query.as_ref().and_then(|q| {
                if name.to_lowercase().contains(&q.to_lowercase()) { return Some(name.clone()); }
                let clean = strip_ansi(&history_text(&history, HISTORY_LIMIT));
                clean.lines().rev().find(|line| line.to_lowercase().contains(&q.to_lowercase())).map(|line| line.trim().chars().take(160).collect())
            });
            if query.is_some() && matched.is_none() { return None; }
            Some(PtySummary { id, name, project, cwd, tail, matched, state, exit_code, last_activity, cursor })
        }).collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.last_activity));
        items
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<String, String> {
        let name = clean_name(name);
        let mut records = self.records.lock().unwrap();
        let record = records.get_mut(id).ok_or_else(|| format!("no retained terminal with id {id}"))?;
        record.name = name.clone();
        Ok(name)
    }

    pub fn snapshot(&self, id: &str) -> Result<PtySnapshot, String> {
        let now = now_ms();
        let mut records = self.records.lock().unwrap();
        prune(&mut records, now);
        let record = records.get(id).ok_or_else(|| format!("no retained terminal with id {id}"))?;
        let cursor = record.cursor;
        let state = record.state.clone();
        let exit_code = record.exit_code;
        // The byte limit can cut a character in two; skip its leftover tail.
        let history: Vec<_> = record.history.iter().copied().skip_while(|byte| byte & 0xC0 == 0x80).collect();
        drop(records);
        let output = String::from_utf8_lossy(&history).into_owned();
        Ok(PtySnapshot { id: id.into(), output, cursor, state, exit_code })
    }

    #[cfg(test)]
    pub fn is_open(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(id)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn spawn_sh(
        manager: &PtyManager,
        id: &str,
        script: &str,
    ) -> (mpsc::Receiver<String>, mpsc::Receiver<Option<u32>>) {
        let (out_tx, out_rx) = mpsc::channel();
        let (exit_tx, exit_rx) = mpsc::channel();
        manager
            .spawn(
                id,
                SpawnOptions {
                    name: Some("shell".into()),
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), script.into()],
                    cwd: None,
                    cols: 80,
                    rows: 24,
                },
                Box::new(move |_, text| {
                    let _ = out_tx.send(text.to_string());
                }),
                Box::new(move |code| {
                    let _ = exit_tx.send(code);
                }),
            )
            .unwrap();
        (out_rx, exit_rx)
    }

    /// Collect output until `needle` shows up or five seconds pass.
    fn read_until(rx: &mpsc::Receiver<String>, needle: &str) -> String {
        let mut all = String::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !all.contains(needle) && std::time::Instant::now() < deadline {
            if let Ok(text) = rx.recv_timeout(Duration::from_millis(100)) {
                all.push_str(&text);
            }
        }
        all
    }

    /// Poll a snapshot until `pred` holds or `timeout` passes. Exit waits for
    /// the output to drain only up to `DRAIN_TIMEOUT`, so a loaded machine can
    /// still report the exit first.
    fn wait_for_snapshot(
        manager: &PtyManager,
        id: &str,
        timeout: Duration,
        mut pred: impl FnMut(&PtySnapshot) -> bool,
    ) -> PtySnapshot {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let snapshot = manager.snapshot(id).unwrap();
            if pred(&snapshot) {
                return snapshot;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for pty output in `{id}`"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn output_and_exit_code_are_reported() {
        let manager = PtyManager::default();
        let (out, exit) = spawn_sh(&manager, "a", "echo hello-from-pty; exit 7");
        assert!(read_until(&out, "hello-from-pty").contains("hello-from-pty"));
        assert_eq!(exit.recv_timeout(Duration::from_secs(5)).unwrap(), Some(7));
        assert!(!manager.is_open("a"));
        let snapshot = manager.snapshot("a").unwrap();
        assert!(snapshot.output.contains("hello-from-pty"));
        assert_eq!(snapshot.state, "exited");
        assert_eq!(snapshot.exit_code, Some(7));
        assert!(snapshot.cursor > 0);
        assert_eq!(manager.list(None)[0].id, "a");
    }

    #[test]
    fn list_has_folder_tail_and_searches_ansi_stripped_old_output() {
        assert_eq!(strip_ansi("\x1b[31mfoo\x1b[0mbar\rprogress\rDone\n"), "Done");
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "findme", "printf '\\033[31mfoo\\033[0mbar\\n'; sleep 0.1; printf 'latest\\n'");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        let all = manager.list(None);
        assert!(all[0].tail.trim_end().ends_with("latest"));
        assert_eq!(all[0].cwd, None);
        let found = manager.list(Some("FOOBAR"));
        assert_eq!(found.len(), 1);
        assert!(found[0].matched.as_deref().unwrap().contains("foobar"));
    }

    #[test]
    fn rename_changes_name_and_missing_terminal_errors() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "rename", "true");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(manager.rename("rename", " new\nname ").unwrap(), "newname");
        assert_eq!(manager.list(None)[0].name, "newname");
        assert!(manager.rename("missing", "x").unwrap_err().contains("no retained terminal"));
    }

    #[test]
    fn listed_tail_is_byte_bounded_and_starts_on_a_utf8_boundary() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "tail-cut", "true");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut records = manager.records.lock().unwrap();
        let history = &mut records.get_mut("tail-cut").unwrap().history;
        history.clear();
        history.extend("💥".as_bytes());
        history.extend(std::iter::repeat_n(b'x', TAIL_LIMIT - 3));
        drop(records);
        let record = manager.list(None).remove(0);
        assert!(record.tail.len() <= TAIL_LIMIT);
        assert!(!record.tail.contains('\u{FFFD}'));
        assert!(record.tail.is_char_boundary(0));
    }

    #[test]
    fn history_is_bounded_and_snapshot_remains_valid_utf8() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "bounded", "head -c 300000 /dev/zero | tr '\\000' x");
        exit.recv_timeout(Duration::from_secs(10)).unwrap();
        let snapshot = manager.snapshot("bounded").unwrap();
        assert!(snapshot.output.len() <= HISTORY_LIMIT);
        assert!(snapshot.output.len() >= HISTORY_LIMIT - 4);
        assert!(snapshot.output.chars().all(|ch| ch == 'x' || ch == '\n' || ch == '\r'));
    }

    #[test]
    fn a_cut_character_at_the_start_of_the_history_is_dropped() {
        let manager = PtyManager::default();
        // 'é' is two bytes. With one more byte at the end, an odd number of
        // bytes is dropped, so the kept history starts on the second byte of one.
        let (_out, exit) = spawn_sh(&manager, "accents", "awk 'BEGIN { for (i = 0; i < 150000; i++) printf \"\\303\\251\"; printf \"x\" }'");
        exit.recv_timeout(Duration::from_secs(10)).unwrap();
        // Ends in "x", not "x\r\n": the writer's closing newline must not be
        // echoed into the history (it was on Linux).
        let snapshot = wait_for_snapshot(&manager, "accents", Duration::from_secs(10), |snapshot| snapshot.output.ends_with('x'));
        assert!(!snapshot.output.contains('\u{FFFD}'));
        assert!(snapshot.output.starts_with('é') && snapshot.output.ends_with("éx"));
    }

    #[test]
    fn a_terminal_started_again_under_its_id_keeps_counting() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "again", "echo first");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        let before = wait_for_snapshot(&manager, "again", Duration::from_secs(5), |snapshot| snapshot.cursor > 0).cursor;
        let (_out, exit) = spawn_sh(&manager, "again", "echo second");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        // The cursor keeps counting across the restart: wait for the second
        // run's output to be drained, which also proves the counter advanced.
        let after = wait_for_snapshot(&manager, "again", Duration::from_secs(5), |snapshot| snapshot.cursor > before);
        assert!(after.output.contains("second") && !after.output.contains("first"));
    }

    #[test]
    fn the_program_a_restart_replaced_does_not_report_the_new_one_as_ended() {
        let manager = PtyManager::default();
        let (_out, replaced) = spawn_sh(&manager, "again", "sleep 30");
        let (_out, exit) = spawn_sh(&manager, "again", "sleep 30");
        // Its exit is told to nobody: the sender is dropped without an answer.
        assert_eq!(replaced.recv_timeout(Duration::from_secs(10)), Err(mpsc::RecvTimeoutError::Disconnected));
        assert!(manager.is_open("again"));
        assert_eq!(manager.snapshot("again").unwrap().state, "running");
        manager.kill("again");
        exit.recv_timeout(Duration::from_secs(10)).expect("ending the new one is reported");
        assert_eq!(manager.snapshot("again").unwrap().state, "exited");
    }

    #[test]
    fn a_restart_that_fails_reports_the_replaced_program_as_ended() {
        let manager = PtyManager::default();
        let (_out, _replaced) = spawn_sh(&manager, "gone", "sleep 30");
        let failing = |exit: mpsc::Sender<Option<u32>>| manager.spawn(
            "gone",
            SpawnOptions { name: None, program: "/no/such/program".into(), args: vec![], cwd: None, cols: 80, rows: 24 },
            Box::new(|_, _| {}),
            Box::new(move |code| { let _ = exit.send(code); }),
        );
        let (tx, exit) = mpsc::channel();
        assert!(failing(tx).is_err());
        assert_eq!(exit.recv_timeout(Duration::from_secs(5)), Ok(None), "other devices hear that it is over");
        assert_eq!(manager.snapshot("gone").unwrap().state, "exited");
        let (tx, exit) = mpsc::channel();
        assert!(failing(tx).is_err());
        assert_eq!(exit.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected), "nothing was running this time");
    }

    #[test]
    fn starting_a_terminal_forgets_ones_that_ended_long_ago() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "old", "true");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        manager.records.lock().unwrap().get_mut("old").unwrap().exited_at = Some(now_ms() - EXIT_RETENTION_MS - 1);
        let (_out, exit) = spawn_sh(&manager, "new", "true");
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
        let records = manager.records.lock().unwrap();
        assert!(!records.contains_key("old") && records.contains_key("new"));
    }

    #[test]
    fn input_reaches_the_program() {
        let manager = PtyManager::default();
        let (out, exit) = spawn_sh(&manager, "b", "read line; echo \"got:$line\"");
        manager.write("b", "ping\n").unwrap();
        assert!(read_until(&out, "got:ping").contains("got:ping"));
        exit.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_program_that_never_reads_does_not_hold_up_other_terminals() {
        let manager = PtyManager::default();
        let (stuck_out, stuck_exit) = spawn_sh(&manager, "stuck", "stty raw -echo; echo ready; exec sleep 60");
        assert!(read_until(&stuck_out, "ready").contains("ready"));
        let (done_tx, done) = mpsc::channel();
        let other = manager.clone();
        std::thread::spawn(move || {
            // Far more than the kernel holds for a terminal.
            other.write("stuck", &"x".repeat(4 * 1024 * 1024)).unwrap();
            let (out, exit) = spawn_sh(&other, "free", "read line; echo \"got:$line\"");
            other.resize("free", 100, 30).unwrap();
            other.write("free", "ping\n").unwrap();
            assert!(read_until(&out, "got:ping").contains("got:ping"));
            exit.recv_timeout(Duration::from_secs(5)).unwrap();
            other.kill("stuck");
            done_tx.send(()).unwrap();
        });
        done.recv_timeout(Duration::from_secs(20)).expect("the stuck terminal held up the others");
        stuck_exit.recv_timeout(Duration::from_secs(5)).expect("the stuck terminal closes");
    }

    #[test]
    fn the_program_sees_the_size_and_a_resize() {
        let manager = PtyManager::default();
        let (out, _exit) = spawn_sh(&manager, "c", "stty size; read go; stty size; read done");
        assert!(read_until(&out, "24 80").contains("24 80"));
        manager.resize("c", 132, 43).unwrap();
        manager.write("c", "\n").unwrap();
        assert!(read_until(&out, "43 132").contains("43 132"));
        manager.kill("c");
    }

    #[test]
    fn kill_stops_a_running_program() {
        let manager = PtyManager::default();
        let (_out, exit) = spawn_sh(&manager, "d", "sleep 60");
        assert!(manager.is_open("d"));
        manager.kill("d");
        assert!(exit.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(manager.write("d", "x").is_err());
    }

    #[test]
    fn the_working_directory_is_honoured() {
        let manager = PtyManager::default();
        let (out_tx, out_rx) = mpsc::channel();
        manager
            .spawn(
                "e",
                SpawnOptions {
                    name: Some("shell".into()),
                    program: "/bin/sh".into(),
                    args: vec!["-c".into(), "pwd".into()],
                    cwd: Some("/tmp".into()),
                    cols: 80,
                    rows: 24,
                },
                Box::new(move |_, text| {
                    let _ = out_tx.send(text.to_string());
                }),
                Box::new(|_| {}),
            )
            .unwrap();
        assert!(read_until(&out_rx, "/tmp").contains("/tmp"));
    }
}

/// Fake terminals that block, so these also run on Windows.
#[cfg(test)]
mod stuck_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);

    /// Blocks whoever waits on it until opened.
    #[derive(Clone, Default)]
    struct Gate(Arc<(Mutex<bool>, Condvar)>);

    impl Gate {
        fn open(&self) {
            *self.0 .0.lock().unwrap() = true;
            self.0 .1.notify_all();
        }

        fn wait(&self) {
            let open = self.0 .0.lock().unwrap();
            // Gives up eventually, so a failing test doesn't leave threads for good.
            drop(self.0 .1.wait_timeout_while(open, Duration::from_secs(30), |open| !*open).unwrap());
        }
    }

    #[derive(Debug, PartialEq)]
    enum Event {
        Writing(usize),
        Wrote(Vec<u8>),
        Resizing(u16),
        Resized(u16),
        Killed,
        WriterDropped,
        MasterDropped,
    }

    #[derive(Clone)]
    struct Fake {
        events: mpsc::Sender<Event>,
        write: Gate,
        resize: Gate,
        cleanup: Gate,
        fail: Arc<AtomicBool>,
    }

    impl Fake {
        fn tell(&self, event: Event) {
            let _ = self.events.send(event);
        }
    }

    struct Writer(Fake);

    impl Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.tell(Event::Writing(data.len()));
            self.0.write.wait();
            if self.0.fail.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("broken"));
            }
            self.0.tell(Event::Wrote(data.to_vec()));
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Drop for Writer {
        fn drop(&mut self) {
            self.0.cleanup.wait();
            self.0.tell(Event::WriterDropped);
        }
    }

    struct Master(Fake);

    impl Master {
        fn resize(&self, cols: u16) {
            self.0.tell(Event::Resizing(cols));
            self.0.resize.wait();
            self.0.tell(Event::Resized(cols));
        }
    }

    impl Drop for Master {
        fn drop(&mut self) {
            self.0.cleanup.wait();
            self.0.tell(Event::MasterDropped);
        }
    }

    #[derive(Debug)]
    struct Killer(mpsc::Sender<Event>);

    impl ChildKiller for Killer {
        fn kill(&mut self) -> std::io::Result<()> {
            let _ = self.0.send(Event::Killed);
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            Box::new(Killer(self.0.clone()))
        }
    }

    /// A terminal whose typing, resizing and cleanup all block until opened.
    fn stuck(manager: &PtyManager, id: &str) -> (Fake, mpsc::Receiver<Event>) {
        let (events, seen) = mpsc::channel();
        let fake = Fake {
            events: events.clone(),
            write: Gate::default(),
            resize: Gate::default(),
            cleanup: Gate::default(),
            fail: Arc::default(),
        };
        let master = Master(fake.clone());
        let session = Session::open(
            1,
            Box::new(Writer(fake.clone())),
            move |size: PtySize| master.resize(size.cols),
            Box::new(Killer(events)),
        );
        let previous = manager.sessions.lock().unwrap().insert(id.into(), session);
        drop(previous);
        (fake, seen)
    }

    /// A terminal that blocks nothing.
    fn free(manager: &PtyManager, id: &str) -> (Fake, mpsc::Receiver<Event>) {
        let (fake, seen) = stuck(manager, id);
        fake.write.open();
        fake.resize.open();
        fake.cleanup.open();
        (fake, seen)
    }

    fn next(seen: &mpsc::Receiver<Event>) -> Event {
        seen.recv_timeout(WAIT).expect("nothing happened in time")
    }

    /// Fail, rather than hang, if `work` blocks.
    fn within<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        rx.recv_timeout(WAIT).expect("blocked by a stuck terminal")
    }

    /// The events left once both helpers have cleaned up.
    fn until_cleaned_up(seen: &mpsc::Receiver<Event>) -> Vec<Event> {
        let mut events = Vec::new();
        while !(events.contains(&Event::WriterDropped) && events.contains(&Event::MasterDropped)) {
            events.push(next(seen));
        }
        events
    }

    #[test]
    fn a_terminal_stuck_on_typing_or_resizing_leaves_the_others_working() {
        let manager = PtyManager::default();
        let (typing, typing_seen) = stuck(&manager, "typing");
        let (sizing, sizing_seen) = stuck(&manager, "sizing");
        let m = manager.clone();
        within(move || {
            m.write("typing", "abc").unwrap();
            m.resize("sizing", 10, 10).unwrap();
        });
        assert_eq!(next(&typing_seen), Event::Writing(3));
        assert_eq!(next(&sizing_seen), Event::Resizing(10));

        let (_other, other_seen) = free(&manager, "other");
        let m = manager.clone();
        within(move || {
            m.write("other", "hi").unwrap();
            m.resize("other", 20, 20).unwrap();
            // The stuck ones still take requests, and can be closed.
            m.write("typing", "more").unwrap();
            m.resize("typing", 30, 30).unwrap();
            m.kill("typing");
            m.kill("sizing");
            assert!(m.write("typing", "x").is_err());
            assert!(m.resize("sizing", 1, 1).is_err());
        });
        // The two helpers run independently: wait for both, in either order.
        let mut events = Vec::new();
        while !(events.contains(&Event::Wrote(b"hi".to_vec())) && events.contains(&Event::Resized(20))) {
            events.push(next(&other_seen));
        }
        for (fake, seen) in [(typing, typing_seen), (sizing, sizing_seen)] {
            fake.write.open();
            fake.resize.open();
            fake.cleanup.open();
            let left = until_cleaned_up(&seen);
            assert!(left.contains(&Event::Killed));
            assert!(!left.contains(&Event::Writing(4)), "waiting text is discarded");
        }
    }

    #[test]
    fn closing_every_terminal_signals_them_all_without_waiting_for_cleanup() {
        let manager = PtyManager::default();
        let terminals: Vec<_> = ["a", "b", "c"].iter().map(|id| stuck(&manager, id)).collect();
        let m = manager.clone();
        within(move || {
            for id in ["a", "b", "c"] {
                m.write(id, "abc").unwrap();
            }
            m.kill_all();
        });
        assert!(manager.sessions.lock().unwrap().is_empty());
        for (fake, seen) in terminals {
            // Cleanup is still blocked, yet every program has been signalled.
            while next(&seen) != Event::Killed {}
            fake.write.open();
            fake.cleanup.open();
            until_cleaned_up(&seen);
        }
    }

    #[test]
    fn typing_keeps_its_order_and_follows_the_newest_size() {
        let manager = PtyManager::default();
        let (fake, seen) = stuck(&manager, "a");
        fake.write.open();
        manager.resize("a", 10, 10).unwrap();
        assert_eq!(next(&seen), Event::Resizing(10));
        manager.resize("a", 20, 10).unwrap();
        manager.resize("a", 30, 10).unwrap();
        manager.write("a", "one").unwrap();
        manager.write("a", "two").unwrap();
        assert!(seen.recv_timeout(Duration::from_millis(100)).is_err(), "typing waits for the resize");
        fake.resize.open();
        let events: Vec<_> = (0..7).map(|_| next(&seen)).collect();
        assert_eq!(
            events,
            [
                Event::Resized(10),
                Event::Resizing(30),
                Event::Resized(30),
                Event::Writing(3),
                Event::Wrote(b"one".to_vec()),
                Event::Writing(3),
                Event::Wrote(b"two".to_vec()),
            ]
        );
        fake.cleanup.open();
        manager.kill("a");
    }

    #[test]
    fn a_full_line_refuses_the_whole_new_paste() {
        let manager = PtyManager::default();
        let (fake, seen) = stuck(&manager, "a");
        assert!(manager.write("a", &"x".repeat(INPUT_LIMIT + 1)).is_err());
        manager.write("a", &"x".repeat(INPUT_LIMIT - 2)).unwrap();
        assert_eq!(next(&seen), Event::Writing(INPUT_LIMIT - 2));
        assert!(manager.write("a", "abc").is_err(), "text being sent counts");
        manager.write("a", "ab").unwrap();
        assert!(manager.write("a", "c").is_err());
        fake.write.open();
        assert!(matches!(next(&seen), Event::Wrote(data) if data.len() == INPUT_LIMIT - 2));
        assert_eq!(next(&seen), Event::Writing(2));
        assert_eq!(next(&seen), Event::Wrote(b"ab".to_vec()));
        manager.write("a", "c").unwrap();
        assert_eq!(next(&seen), Event::Writing(1), "nothing of a refused paste was kept");
        fake.cleanup.open();
        manager.kill("a");
    }

    #[test]
    fn a_failed_send_discards_waiting_text_and_refuses_more() {
        let manager = PtyManager::default();
        let (fake, seen) = stuck(&manager, "a");
        manager.write("a", "abc").unwrap();
        manager.write("a", "later").unwrap();
        assert_eq!(next(&seen), Event::Writing(3));
        fake.fail.store(true, Ordering::SeqCst);
        fake.write.open();
        let deadline = std::time::Instant::now() + WAIT;
        let why = loop {
            if let Err(why) = manager.write("a", "") {
                break why;
            }
            assert!(std::time::Instant::now() < deadline, "the failure never showed");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(why.contains("broken"));
        assert!(manager.lane("a").unwrap().state.lock().unwrap().input.is_empty());
        fake.resize.open();
        fake.cleanup.open();
        manager.kill("a");
        assert!(!until_cleaned_up(&seen).iter().any(|event| matches!(event, Event::Writing(_))));
    }

    #[test]
    fn repeated_closes_and_restarts_leave_no_helpers_behind() {
        let manager = PtyManager::default();
        for _ in 0..50 {
            let (_first, replaced) = free(&manager, "a");
            let first = Arc::downgrade(&manager.lane("a").unwrap());
            // A second session under the same id cleans up the first.
            let (_second, seen) = free(&manager, "a");
            let second = Arc::downgrade(&manager.lane("a").unwrap());
            until_cleaned_up(&replaced);
            manager.kill("a");
            manager.kill("a");
            until_cleaned_up(&seen);
            let deadline = std::time::Instant::now() + WAIT;
            while first.strong_count() + second.strong_count() > 0 {
                assert!(std::time::Instant::now() < deadline, "a helper is still running");
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn other_work_runs_on_one_worker_while_a_terminal_is_stuck() {
        let manager = PtyManager::default();
        let (fake, seen) = stuck(&manager, "a");
        let m = manager.clone();
        within(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).build().unwrap();
            runtime.block_on(async move {
                let first = m.clone();
                tokio::spawn(async move {
                    first.write("a", "abc").unwrap();
                    first.resize("a", 10, 10).unwrap();
                    first.write("a", "d").unwrap();
                })
                .await
                .unwrap();
                tokio::spawn(async move { m.list(None) }).await.unwrap();
            });
        });
        // The two helpers run independently, so these arrive in either order.
        // Read both before opening a gate, or one could get ahead with more.
        let first = [next(&seen), next(&seen)];
        assert!(first.contains(&Event::Writing(3)) && first.contains(&Event::Resizing(10)));
        fake.write.open();
        fake.resize.open();
        fake.cleanup.open();
        manager.kill("a");
        until_cleaned_up(&seen);
    }
}
