//! Pull request observations, wake decisions, and their saved per-thread budget.

use crate::authority_file::VersionedDocument;
use crate::thread_git::Workflow;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const MAX_WAKES: u8 = 3;
pub const EVERY: Duration = Duration::from_secs(60);

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrWatchState {
    Watching,
    Passed,
    Failed,
    Conflict,
    GaveUp,
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrWatchSummary {
    pub pr: u64,
    pub state: PrWatchState,
    pub wakes_used: u8,
    pub max_wakes: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub pr: Option<u64>,
    pub branch: String,
    pub woken: Vec<String>,
    pub wakes: u8,
    pub gave_up_at: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Observation {
    Running,
    Passed,
    LocalCheckFailed {
        head: String,
        detail: String,
    },
    Failed {
        head: String,
        names: Vec<String>,
        url: String,
    },
    Conflict {
        head: String,
    },
    Merged {
        oid: String,
        head: String,
    },
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerState {
    Ready,
    Busy,
    CannotTurn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Wake { key: String, note: String },
    NoteOnly { key: String, note: String },
    Sync { oid: String, head: String },
    Close,
    GiveUp { note: String },
}

/// Decide what to do about one thread's PR, using its actual head from GitHub.
/// `status_emojis` is the thread's saved preference. Formatting is always the
/// cleaner one; only the emojis are optional, and every other fact is identical.
pub fn next(
    w: &Workflow,
    seen: &Seen,
    now: &Observation,
    owner: OwnerState,
    person_wrote_since: bool,
    status_emojis: bool,
) -> Act {
    match now {
        Observation::Merged { oid, head } => {
            return Act::Sync {
                oid: oid.clone(),
                head: head.clone(),
            };
        }
        Observation::Closed => return Act::Close,
        Observation::Running | Observation::Passed => return Act::Nothing,
        _ => {}
    }
    if owner == OwnerState::Busy {
        return Act::Nothing;
    }

    let (key, headline, body, link, details, failure, action) = match now {
        Observation::LocalCheckFailed { head, detail } => (
            format!("{head}:local_check"),
            "Local type check failed".to_owned(),
            format!(
                "The local type check failed on branch `{}`.\n\n{}",
                w.branch,
                detail.trim()
            ),
            None,
            format!("Head {}", short(head)),
            "local type check".to_owned(),
            format!("@{}, fix the failure and push a new commit", w.builder),
        ),
        Observation::Failed { head, names, url } => {
            let Some(pr) = w.pr else { return Act::Nothing };
            let names = names.join(", ");
            let body = if names.contains(", ") {
                format!("These checks failed on PR #{pr}: {names}.")
            } else {
                format!("The {names} check failed on PR #{pr}.")
            };
            (
                format!("{head}:failed"),
                format!("Check failed: {names}"),
                body,
                (!url.trim().is_empty()).then(|| format!("[View the failed run]({url})")),
                format!("PR #{pr} · head {}", short(head)),
                names,
                format!("@{}, fix the failure and push a new commit", w.builder),
            )
        }
        Observation::Conflict { head } => {
            let Some(pr) = w.pr else { return Act::Nothing };
            (
                format!("{head}:conflict"),
                format!("PR #{pr} conflicts with main"),
                format!("PR #{pr} now conflicts with main."),
                None,
                format!("PR #{pr} · head {}", short(head)),
                "conflicts with main".to_owned(),
                format!(
                    "@{}, merge main into `{}`, fix the conflicts and push a new commit",
                    w.builder, w.branch
                ),
            )
        }
        _ => unreachable!(),
    };
    if seen.woken.contains(&key) {
        return Act::Nothing;
    }
    if owner == OwnerState::CannotTurn {
        return Act::NoteOnly {
            key,
            note: status_block(&headline, &body, link.as_deref(), None, Some(&details), status_emojis),
        };
    }
    if seen.gave_up_at.is_some() {
        if !person_wrote_since {
            return Act::Nothing;
        }
    } else if seen.wakes >= MAX_WAKES {
        let target =
            w.pr.map_or_else(|| w.branch.clone(), |pr| format!("PR #{pr}"));
        let headline = format!("Stopped fixing {target} automatically");
        let body = format!(
            "Stopped fixing {target} automatically after {MAX_WAKES} tries. The last failure: {failure}. Over to you."
        );
        return Act::GiveUp {
            note: status_block(&headline, &body, None, None, None, status_emojis),
        };
    }

    let action = format!(
        "{action}. Then end your reply with your Deck built or Deck ship line for the new commit, as before"
    );
    Act::Wake {
        key,
        note: status_block(&headline, &body, link.as_deref(), Some(&action), Some(&details), status_emojis),
    }
}

/// One status block: headline, plain explanation, labelled link, one action,
/// and plain details last. `status_emojis` only adds one emoji at the front of
/// the status, link and action lines; it never changes the words or facts.
fn status_block(
    headline: &str,
    body: &str,
    link: Option<&str>,
    action: Option<&str>,
    details: Option<&str>,
    status_emojis: bool,
) -> String {
    let mut out = format!(
        "{}**{}**\n\n{}",
        if status_emojis { "🔴 " } else { "" },
        headline,
        body.trim()
    );
    if let Some(link) = link {
        out.push_str(&format!(
            "\n\n{}",
            if status_emojis { format!("👉 {link}") } else { link.to_owned() }
        ));
    }
    if let Some(action) = action {
        out.push_str(&format!(
            "\n\n{}",
            if status_emojis { format!("🛠️ {action}") } else { action.to_owned() }
        ));
    }
    if let Some(details) = details {
        out.push_str(&format!("\n\n_{details}_"));
    }
    out
}

fn short(head: &str) -> String {
    head.chars().take(7).collect()
}

#[derive(Serialize, Deserialize)]
struct Ledger {
    version: u32,
    rooms: BTreeMap<String, Seen>,
}

impl VersionedDocument for Ledger {}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observed {
    pr: u64,
    branch: String,
    head: String,
    state: PrWatchState,
    detail: Option<String>,
}

#[derive(Default)]
struct Cache {
    ledger: Option<Ledger>,
    unflushed: bool,
}

pub struct PrWatch {
    path: PathBuf,
    cache: Mutex<Cache>,
    observations: Mutex<BTreeMap<String, Observed>>,
}

impl PrWatch {
    pub fn load(data: &Path) -> Self {
        Self {
            path: data.join("pr-watch-v1.json"),
            cache: Mutex::new(Cache::default()),
            observations: Mutex::new(BTreeMap::new()),
        }
    }

    /// Remember the latest live poll observation for `room` in memory so
    /// `room_git_status` can report calm PR watch status without re-polling GitHub.
    pub fn note_observation(&self, room: &str, w: &Workflow, now: &Observation) {
        let mut observations = self.observations.lock().unwrap();
        let Some(pr) = w.pr else {
            observations.remove(room);
            return;
        };
        let entry = match now {
            Observation::Running => Some(Observed {
                pr,
                branch: w.branch.clone(),
                head: w.head.clone(),
                state: PrWatchState::Watching,
                detail: None,
            }),
            Observation::Passed => Some(Observed {
                pr,
                branch: w.branch.clone(),
                head: w.head.clone(),
                state: PrWatchState::Passed,
                detail: None,
            }),
            Observation::Failed { head, names, .. } => Some(Observed {
                pr,
                branch: w.branch.clone(),
                head: head.clone(),
                state: PrWatchState::Failed,
                detail: (!names.is_empty()).then(|| names.join(", ")),
            }),
            Observation::Conflict { head } => Some(Observed {
                pr,
                branch: w.branch.clone(),
                head: head.clone(),
                state: PrWatchState::Conflict,
                detail: None,
            }),
            Observation::Merged { .. } | Observation::Closed => None,
            Observation::LocalCheckFailed { .. } => return,
        };
        match entry {
            Some(observed) => {
                observations.insert(room.to_owned(), observed);
            }
            None => {
                observations.remove(room);
            }
        }
    }

    /// Read-only PR watcher summary for `room_git_status`. Never mutates the
    /// saved budget file.
    pub fn summary(&self, room: &str, w: &Workflow) -> Option<PrWatchSummary> {
        let pr = w.pr?;
        let seen = self.peek_seen(room, w);
        let observed = self
            .observations
            .lock()
            .unwrap()
            .get(room)
            .filter(|obs| obs.pr == pr && obs.branch == w.branch && obs.head == w.head)
            .cloned();
        let (state, detail) = if seen.gave_up_at.is_some() {
            (PrWatchState::GaveUp, observed.and_then(|obs| obs.detail))
        } else if let Some(obs) = observed {
            (obs.state, obs.detail)
        } else {
            (PrWatchState::Watching, None)
        };
        Some(PrWatchSummary {
            pr,
            state,
            wakes_used: seen.wakes,
            max_wakes: MAX_WAKES,
            detail,
        })
    }

    fn peek_seen(&self, room: &str, w: &Workflow) -> Seen {
        let Ok(mut cache) = self.cache.lock() else {
            return Seen::default();
        };
        let Ok(ledger) = self.ledger(&mut cache) else {
            return Seen::default();
        };
        let Some(seen) = ledger.rooms.get(room) else {
            return Seen::default();
        };
        if seen.branch != w.branch || matches!((seen.pr, w.pr), (Some(a), Some(b)) if a != b) {
            return Seen::default();
        }
        seen.clone()
    }

    pub fn seen(&self, room: &str, w: &Workflow) -> Result<Seen, String> {
        let mut cache = self.cache.lock().map_err(|e| e.to_string())?;
        self.flush(&mut cache)?;
        let ledger = self.ledger(&mut cache)?;
        let mut seen = ledger.rooms.get(room).cloned().unwrap_or_default();
        // The first PR opened for a task inherits any local typecheck wakes.
        if seen.branch != w.branch || matches!((seen.pr, w.pr), (Some(a), Some(b)) if a != b) {
            seen = Seen {
                branch: w.branch.clone(),
                ..Seen::default()
            };
        }
        seen.pr = w.pr.or(seen.pr);
        if ledger.rooms.get(room).is_some_and(|prior| prior != &seen) {
            ledger.rooms.insert(room.to_owned(), seen.clone());
            cache.unflushed = true;
            self.flush(&mut cache)?;
        }
        Ok(seen)
    }

    /// Apply the ledger change only after the corresponding effect succeeded.
    pub fn record(
        &self,
        room: &str,
        mut seen: Seen,
        act: &Act,
        person_wrote_since: bool,
        seq: usize,
    ) -> Result<(), String> {
        if person_wrote_since && seen.gave_up_at.take().is_some() {
            seen.wakes = 0;
        }
        match act {
            Act::Wake { key, .. } => {
                seen.wakes += 1;
                seen.woken.push(key.clone());
            }
            Act::NoteOnly { key, .. } => seen.woken.push(key.clone()),
            Act::GiveUp { .. } => seen.gave_up_at = Some(seq),
            Act::Nothing | Act::Sync { .. } | Act::Close => return Ok(()),
        }

        let mut cache = self.cache.lock().map_err(|e| e.to_string())?;
        let ledger = self.ledger(&mut cache)?;
        ledger.rooms.insert(room.to_owned(), seen);
        // The turn or note already happened. Keep its budget in memory if the
        // write fails, and flush it before another observation can act.
        cache.unflushed = true;
        self.flush(&mut cache)
    }

    fn ledger<'a>(&self, cache: &'a mut Cache) -> Result<&'a mut Ledger, String> {
        if cache.ledger.is_none() {
            cache.ledger = Some(
                Ledger::read_optional(&self.path)
                    .map_err(|e| e.to_string())?
                    .unwrap_or_else(|| Ledger {
                        version: 1,
                        rooms: BTreeMap::new(),
                    }),
            );
        }
        Ok(cache.ledger.as_mut().unwrap())
    }

    fn flush(&self, cache: &mut Cache) -> Result<(), String> {
        if cache.unflushed {
            cache
                .ledger
                .as_ref()
                .unwrap()
                .write_to(&self.path)
                .map_err(|e| e.to_string())?;
            cache.unflushed = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_process::TestDataDir;

    fn workflow() -> Workflow {
        serde_json::from_value(serde_json::json!({
            "root": "/work", "branch": "feat/example", "repo": "org/project",
            "head": "receipt-head", "builder": "builder", "builder_model": "model",
            "phase": "failed", "generation": 1, "pr": 7, "detail": "",
            "pushed": true, "fix_requested": false
        }))
        .unwrap()
    }

    fn failure(head: &str) -> Observation {
        Observation::Failed {
            head: head.into(),
            names: vec!["linux".into(), "windows".into()],
            url: "https://github.com/org/project/pull/7/checks".into(),
        }
    }

    #[test]
    fn a_failed_check_wakes_once_per_head_and_lists_the_failing_shards() {
        let w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let seen = state.seen("room", &w).unwrap();
        let act = next(&w, &seen, &failure("new-head"), OwnerState::Ready, false, false);
        assert!(matches!(&act, Act::Wake { key, note }
            if key == "new-head:failed"
                && note.starts_with("**Check failed: linux, windows**")
                && note.contains("[View the failed run](https://github.com/org/project/pull/7/checks)")
                && note.contains("@builder, fix the failure and push a new commit")
                && note.contains("Deck built or Deck ship line")));
        state.record("room", seen, &act, false, 1).unwrap();
        let seen = PrWatch::load(dir.path()).seen("room", &w).unwrap();
        let another_shard = Observation::Failed {
            head: "new-head".into(),
            names: vec!["mac".into()],
            url: String::new(),
        };
        assert_eq!(
            next(&w, &seen, &another_shard, OwnerState::Ready, false, false),
            Act::Nothing
        );
        assert!(
            matches!(next(&w, &seen, &failure("second-head"), OwnerState::Ready, false, false),
            Act::Wake { key, .. } if key == "second-head:failed")
        );
    }

    #[test]
    fn three_wakes_then_deck_gives_up_until_the_person_writes() {
        let w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        for head in ["first", "second", "third"] {
            let seen = state.seen("room", &w).unwrap();
            let act = next(&w, &seen, &failure(head), OwnerState::Ready, false, false);
            assert!(matches!(act, Act::Wake { .. }));
            state.record("room", seen, &act, false, 1).unwrap();
        }
        let seen = state.seen("room", &w).unwrap();
        let fourth = failure("fourth");
        let act = next(&w, &seen, &fourth, OwnerState::Ready, false, false);
        assert!(matches!(act, Act::GiveUp { .. }));
        state.record("room", seen, &act, false, 4).unwrap();
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(seen.gave_up_at, Some(4));
        assert_eq!(
            next(&w, &seen, &fourth, OwnerState::Ready, false, false),
            Act::Nothing
        );
        let act = next(&w, &seen, &fourth, OwnerState::Ready, true, false);
        assert!(matches!(act, Act::Wake { .. }));
        state.record("room", seen, &act, true, 6).unwrap();
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(seen.wakes, 1);
        assert_eq!(seen.gave_up_at, None);
    }

    #[test]
    fn local_failure_before_a_pr_keeps_its_count_when_the_pr_appears() {
        let mut w = workflow();
        w.pr = None;
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let seen = state.seen("room", &w).unwrap();
        let failure = Observation::LocalCheckFailed {
            head: w.head.clone(),
            detail: "tsc failed".into(),
        };
        let act = next(&w, &seen, &failure, OwnerState::Ready, false, false);
        assert!(matches!(&act, Act::Wake { key, note }
            if key == "receipt-head:local_check" && note.contains("tsc failed")));
        state.record("room", seen, &act, false, 1).unwrap();
        w.pr = Some(7);
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(seen.wakes, 1);
        assert_eq!(seen.pr, Some(7));
        let conflict = Observation::Conflict {
            head: w.head.clone(),
        };
        let act = next(&w, &seen, &conflict, OwnerState::Ready, false, false);
        assert!(matches!(&act, Act::Wake { key, .. } if key == "receipt-head:conflict"));
        state.record("room", seen, &act, false, 2).unwrap();
        w.pr = Some(8);
        assert_eq!(state.seen("room", &w).unwrap().wakes, 0);
    }

    #[test]
    fn a_branch_change_discards_the_previous_task_budget() {
        let mut w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let seen = state.seen("room", &w).unwrap();
        let act = next(&w, &seen, &failure("head"), OwnerState::Ready, false, false);
        state.record("room", seen, &act, false, 1).unwrap();

        w.branch = "fix/another-task".into();
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(seen.branch, w.branch);
        assert_eq!(seen.wakes, 0);
        assert!(seen.woken.is_empty());
    }

    #[test]
    fn a_failed_save_is_retried_before_another_observation_can_act() {
        let w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let seen = state.seen("room", &w).unwrap();
        let now = failure("head");
        let act = next(&w, &seen, &now, OwnerState::Ready, false, false);

        let fixture = crate::authority_file::fixture_path(&state.path);
        std::fs::create_dir(&fixture).unwrap();
        assert!(state.record("room", seen, &act, false, 1).is_err());
        assert!(state.seen("room", &w).is_err());

        std::fs::remove_dir(&fixture).unwrap();
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(
            next(&w, &seen, &now, OwnerState::Ready, false, false),
            Act::Nothing
        );
        assert_eq!(PrWatch::load(dir.path()).seen("room", &w).unwrap(), seen);
    }

    #[test]
    fn an_unreadable_saved_budget_stops_the_watcher_from_using_an_empty_budget() {
        let w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        std::fs::write(
            crate::authority_file::fixture_path(&state.path),
            b"bad json",
        )
        .unwrap();
        assert!(state.seen("room", &w).is_err());
    }

    #[test]
    fn a_passing_first_pr_binds_the_pre_pr_budget_before_the_branch_is_reused() {
        let data = TestDataDir::new();
        let state = PrWatch::load(data.path());
        let mut w = workflow();
        w.pr = None;
        let seen = state.seen("r", &w).unwrap();
        let observation = Observation::LocalCheckFailed {
            head: w.head.clone(),
            detail: "tsc".into(),
        };
        let act = next(&w, &seen, &observation, OwnerState::Ready, false, false);
        state.record("r", seen, &act, false, 0).unwrap();
        w.pr = Some(42);
        assert_eq!(state.seen("r", &w).unwrap().wakes, 1);
        w.pr = Some(43);
        assert_eq!(PrWatch::load(data.path()).seen("r", &w).unwrap().wakes, 0);
    }

    #[test]
    fn busy_owners_are_skipped_and_unavailable_owners_get_one_note() {
        let w = workflow();
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let seen = state.seen("room", &w).unwrap();
        let now = failure("head");
        assert_eq!(next(&w, &seen, &now, OwnerState::Busy, false, false), Act::Nothing);
        let act = next(&w, &seen, &now, OwnerState::CannotTurn, false, false);
        assert!(matches!(&act, Act::NoteOnly { key, note }
            if key == "head:failed" && !note.contains("@builder")));
        state.record("room", seen, &act, false, 1).unwrap();
        let seen = state.seen("room", &w).unwrap();
        assert_eq!(seen.wakes, 0);
        assert_eq!(
            next(&w, &seen, &now, OwnerState::CannotTurn, false, false),
            Act::Nothing
        );
    }

    #[test]
    fn status_emojis_only_add_one_leading_symbol_and_keep_every_fact() {
        let w = workflow();
        let seen = Seen::default();
        let plain = match next(&w, &seen, &failure("new-head"), OwnerState::Ready, false, false) {
            Act::Wake { note, .. } => note,
            other => panic!("expected wake, got {other:?}"),
        };
        let emoji = match next(&w, &seen, &failure("new-head"), OwnerState::Ready, false, true) {
            Act::Wake { note, .. } => note,
            other => panic!("expected wake, got {other:?}"),
        };
        let prefixes = ["🔴 ", "👉 ", "🛠️ "];
        let stripped = emoji.lines().map(|line| {
            assert!(prefixes.iter().filter(|prefix| line.starts_with(**prefix)).count() <= 1, "two emojis on one line: {line}");
            prefixes.iter().find_map(|prefix| line.strip_prefix(prefix)).unwrap_or(line)
        }).collect::<Vec<_>>().join("\n");
        assert_eq!(stripped, plain, "only the leading emojis may differ");
        for fact in [
            "PR #7",
            "head new-hea",
            "linux, windows",
            "[View the failed run](https://github.com/org/project/pull/7/checks)",
            "@builder, fix the failure and push a new commit",
            "Deck built or Deck ship line",
        ] {
            assert!(plain.contains(fact), "plain lost {fact}: {plain}");
            assert!(emoji.contains(fact), "emoji lost {fact}: {emoji}");
        }
        assert!(plain.lines().all(|line| !line.contains("Automatic check:")));
        assert!(plain.lines().last().is_some_and(|line| line.starts_with('_') && line.ends_with('_')), "plain details stay last: {plain}");
        assert!(plain.lines().all(|line| !line.contains("🔴") && !line.contains("👉") && !line.contains("🛠️")));
        assert!(emoji.lines().all(|line| !line.starts_with('_') || !prefixes.iter().any(|prefix| line.contains(prefix.trim()))));
        assert!(!plain.contains("Nothing else"), "never invent reassurance");
        let note_only = match next(&w, &seen, &failure("new-head"), OwnerState::CannotTurn, false, true) {
            Act::NoteOnly { note, .. } => note,
            other => panic!("expected note, got {other:?}"),
        };
        assert!(!note_only.contains("@builder"), "a note cannot turn does not ask an agent to act");
        assert!(note_only.contains("PR #7 · head new-hea"));
    }

    #[test]
    fn terminal_pr_states_win_and_stale_workflow_failure_is_ignored() {
        let w = workflow();
        let seen = Seen::default();
        let merged = Observation::Merged {
            oid: "merge".into(),
            head: "new".into(),
        };
        assert_eq!(
            next(&w, &seen, &merged, OwnerState::Busy, false, false),
            Act::Sync {
                oid: "merge".into(),
                head: "new".into()
            }
        );
        assert_eq!(
            next(&w, &seen, &Observation::Closed, OwnerState::Busy, false, false),
            Act::Close
        );
        assert_eq!(
            next(&w, &seen, &Observation::Passed, OwnerState::Ready, false, false),
            Act::Nothing
        );
    }

    #[test]
    fn summary_reflects_live_observations_wake_budget_and_ignores_stale_heads() {
        let dir = TestDataDir::new();
        let state = PrWatch::load(dir.path());
        let mut w = workflow();
        w.phase = crate::thread_git::Phase::Ready;
        w.pr = None;
        assert_eq!(state.summary("room", &w), None);

        w.pr = Some(7);
        assert_eq!(
            state.summary("room", &w),
            Some(PrWatchSummary {
                pr: 7,
                state: PrWatchState::Watching,
                wakes_used: 0,
                max_wakes: MAX_WAKES,
                detail: None,
            })
        );

        state.note_observation("room", &w, &Observation::Passed);
        assert_eq!(state.summary("room", &w).unwrap().state, PrWatchState::Passed);

        state.note_observation("room", &w, &failure(&w.head));
        let failed = state.summary("room", &w).unwrap();
        assert_eq!(failed.state, PrWatchState::Failed);
        assert_eq!(failed.detail.as_deref(), Some("linux, windows"));

        // A newer commit on the same PR must not inherit a stale observation.
        w.head = "newer-head".into();
        let fresh = state.summary("room", &w).unwrap();
        assert_eq!(fresh.state, PrWatchState::Watching);
        assert_eq!(fresh.detail, None);

        // Recording a GiveUp flips summary to GaveUp with the saved wake count.
        let seen = state.seen("room", &w).unwrap();
        state
            .record("room", seen, &Act::GiveUp { note: "stopped".into() }, false, 12)
            .unwrap();
        let given_up = state.summary("room", &w).unwrap();
        assert_eq!(given_up.state, PrWatchState::GaveUp);

        // Terminal observations clear the live cache.
        state.note_observation("room", &w, &Observation::Closed);
        assert!(state.observations.lock().unwrap().get("room").is_none());
    }
}
