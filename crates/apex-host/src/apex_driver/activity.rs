//! Diagnostic trail: one JSON line per step of every ApexDriver goal, appended
//! to `<data dir>/driver-activity.jsonl` so a failure report can be answered
//! from the file afterwards. Codes and enums only: never screenshots, AX
//! values or titles, typed text, prompts or keys. Callers pass fixed strings,
//! counts and flags; free-form strings go through `code()` first.
//!
//! This is a plain diagnostic log, not an authority ledger, so it is a direct
//! append (like the other host logs), not a protected-file write. Each event is
//! one small append under a lock; any failure is ignored and never fails a goal.
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub(super) const FILE: &str = "driver-activity.jsonl";
const MAX_BYTES: u64 = 5 * 1024 * 1024;

struct Sink {
    path: PathBuf,
    started: Instant,
    lock: Mutex<()>,
}

#[derive(Clone)]
pub(super) struct Activity {
    sink: Option<Arc<Sink>>,
    session: Option<Arc<str>>,
}

/// A short, log-safe token: lowercase ASCII letters, digits, `_`, `-`, `:`, `.`, at most 48 chars.
pub(super) fn code(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
        .take(48)
        .collect()
}

impl Activity {
    pub(super) fn off() -> Self {
        Self { sink: None, session: None }
    }

    pub(super) fn new(data: &Path) -> Self {
        Self::at(data.join(FILE))
    }

    pub(super) fn at(path: PathBuf) -> Self {
        Self {
            sink: Some(Arc::new(Sink { path, started: Instant::now(), lock: Mutex::new(()) })),
            session: None,
        }
    }

    /// The same sink, tagged with a session id (the first 12 hex chars are plenty to correlate).
    pub(super) fn for_session(&self, session: &str) -> Self {
        Self { sink: self.sink.clone(), session: Some(code(&session.chars().take(12).collect::<String>()).into()) }
    }

    /// Never blocks on anything but one small append; never panics, never errors.
    pub(super) fn log(&self, event: &str, fields: Value) {
        let Some(sink) = &self.sink else { return };
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let mut line = Map::new();
        line.insert("t".into(), json!(wall));
        line.insert("mono".into(), json!(sink.started.elapsed().as_millis() as u64));
        line.insert("session".into(), self.session.as_deref().map_or(Value::Null, |s| json!(s)));
        line.insert("event".into(), json!(event));
        if let Value::Object(map) = fields {
            for (key, value) in map {
                line.entry(key).or_insert(value);
            }
        }
        let Ok(mut text) = serde_json::to_string(&Value::Object(line)) else { return };
        text.push('\n');
        let Ok(_guard) = sink.lock.lock() else { return };
        if std::fs::metadata(&sink.path).is_ok_and(|m| m.len() >= MAX_BYTES) {
            let mut rotated = sink.path.clone().into_os_string();
            rotated.push(".1");
            let _ = std::fs::rename(&sink.path, rotated);
        }
        let opened = std::fs::OpenOptions::new().create(true).append(true).open(&sink.path);
        if let Ok(mut file) = opened {
            let _ = file.write_all(text.as_bytes());
        }
    }
}
