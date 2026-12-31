//! Durable, user-requested GitHub merges. Only the worker submits a merge.
use crate::authority_file::VersionedDocument;
use crate::git_changes::{git, run, State};
use apex_core::{Backend, ParticipantConfig};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ThreadGitAction {
    /// From the thread folder's Git panel, which shows that folder's state.
    Push { expected: State },
    RequestMerge { expected: State },
    /// From the decision card: push the exact commit and open a pull request.
    OpenPullRequest { expected: Shown },
    /// From the decision card: merge only if the checks still pass right now.
    MergeReady { expected: Shown },
    /// From the decision card: send a check that failed before any merge to the builder.
    FixChecks { expected: Shown },
    CancelMerge { expected: Shown },
    AskFix { expected: Shown },
}

/// What a card action names: the merge request it showed, or (from an
/// iPhone a build behind) the Git state that carried it.
#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Shown {
    Reviewed { checkout: WorkflowKey, pr: u64 },
    Key(WorkflowKey),
    State(State),
}
impl Shown {
    pub fn key(&self) -> Result<WorkflowKey, String> {
        match self {
            Shown::Reviewed { checkout: key, .. } | Shown::Key(key) => Ok(key.clone()),
            Shown::State(state) => state.workflow.as_ref().map(WorkflowKey::of).ok_or_else(|| "Refresh the Git actions.".into()),
        }
    }
}

/// The merge request a card acts on, read from the card the person saw.
/// Its folder may be a task folder, not the thread's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkflowKey {
    pub root: String,
    pub branch: String,
    pub repo: String,
    pub head: String,
    pub generation: u64,
}
impl WorkflowKey {
    pub fn of(w: &Workflow) -> Self {
        Self { root: w.root.clone(), branch: w.branch.clone(), repo: w.repo.clone(), head: w.head.clone(), generation: w.generation }
    }
    /// The same commit, folder and repository (any merge generation).
    pub(crate) fn names_commit(&self, w: &Workflow) -> bool {
        self.head == w.head && self.repo == w.repo && self.branch == w.branch && self.root == w.root
    }
    pub(crate) fn matches(&self, w: &Workflow) -> bool {
        self.names_commit(w) && self.generation == w.generation
    }
}

/// A pull request Deck takes on as it stands: the branch an agent pushed and
/// opened by hand, its commit, and the checkout that repository lives in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdoptedPull {
    pub(crate) repo: String,
    pub(crate) root: String,
    pub(crate) branch: String,
    pub(crate) head: String,
    pub(crate) number: u64,
}

/// The model a participant's tool runs, lowercased; empty when it names none.
pub(crate) fn model_of(p: &ParticipantConfig) -> String {
    match &p.backend {
        Backend::Agent { model: Some(m), .. } | Backend::OpenAiCompatible { model: m, .. } => m.trim().to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// The receipt line ending an agent's reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    /// `Deck built <sha>`: the builder's commit, merged with the person's tap.
    Built,
    /// `Deck review passed <sha>`: another agent reviewed that commit.
    ReviewPassed,
    /// `Deck ship <sha>`: the builder's commit, merged by Deck when the person said "ship it".
    Ship,
}

/// What a receipt did to the thread's merge workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Recorded,
    /// Not this folder's commit, or not a receipt at all.
    Ignored,
    /// Another builder's merge is in flight; nothing changed.
    BusyOther { other: String },
    /// A review receipt for a commit other than the one waiting to merge.
    ReviewUnmatched,
    /// The folder's commit or branch changed after the receipt was resolved.
    Moved,
}

/// A receipt line resolved in one checkout: the full commit it names there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptCommit {
    pub kind: Marker,
    /// HEAD's full 40-character id.
    pub head: String,
    /// The checkout's top folder.
    pub root: String,
    pub branch: String,
}

/// What notes call the computer this host runs on: "your Mac", "your PC".
pub(crate) const COMPUTER: &str = if cfg!(target_os = "macos") {
    "Mac"
} else if cfg!(windows) {
    "PC"
} else {
    "computer"
};

/// Why this computer's main folder wasn't fast-forwarded after a merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deferral {
    /// Local changes (or untracked files) there that the merge also touches.
    Files(Vec<String>),
    Reason(String),
}
impl std::fmt::Display for Deferral {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Deferral::Files(files) => write!(f, "these files on your {COMPUTER} have changes the merge also touches: {}", files.join(", ")),
            Deferral::Reason(why) => write!(f, "{}", why.trim_end().trim_end_matches('.')),
        }
    }
}
impl From<String> for Deferral {
    fn from(why: String) -> Self {
        Deferral::Reason(why)
    }
}
impl From<&str> for Deferral {
    fn from(why: &str) -> Self {
        Deferral::Reason(why.into())
    }
}

/// What a Cancel tap did: `cancelled` only when this tap moved the merge into cancelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancelOutcome {
    pub detail: String,
    pub cancelled: bool,
    pub pr: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Syncing,
    Ready,
    Preparing,
    Checks,
    Submitting,
    Cancelling,
    Cancelled,
    Superseded,
    Failed,
    Blocked,
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Workflow {
    pub root: String,
    pub branch: String,
    pub repo: String,
    pub head: String,
    pub builder: String,
    pub(crate) builder_model: String,
    pub reviewer: Option<String>,
    pub phase: Phase,
    pub generation: u64,
    pub pr: Option<u64>,
    pub detail: String,
    #[serde(default)]
    pub result_oid: Option<String>,
    pub pushed: bool,
    pub fix_requested: bool,
    #[serde(default)]
    pub local_check_failed: bool,
    #[serde(default)]
    pub(crate) close_pending: bool,
    #[serde(default)]
    pub(crate) close_since: Option<usize>,
    /// Asked for from the decision card, where the checks had already passed:
    /// if they no longer do, the merge stops and nothing waits.
    #[serde(default)]
    ready_only: bool,
    /// Files with local changes in the Mac's main folder that the update after
    /// the merge left as they were.
    #[serde(default)]
    pub kept_edits: usize,
    /// The assistant the person told to ship this commit's pull request, for
    /// the merge now asked for. Its conversation hears how the merge ended.
    #[serde(default)]
    pub relayed_by: Option<String>,
    /// The reply whose receipt Deck accepted for this commit: its Git card goes there.
    #[serde(default)]
    pub receipt_seq: Option<u64>,
    /// The pull request already stood on GitHub when Deck took it on: a branch
    /// and PR an agent made by hand, not a task folder. Its checkout stays where
    /// the person left it, so the worker reads only the repository from it.
    #[serde(default)]
    pub adopted: bool,
}

/// What GitHub says about the reviewed commit before any merge is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checks {
    /// No pull request, no required checks on main, or GitHub could not be asked.
    Unknown(String),
    Running,
    Passed { pr: u64 },
    Failed { pr: u64, detail: String },
}
impl Workflow {
    /// A merge request not saved anywhere: what one for this commit would be.
    pub(crate) fn draft(root: String, branch: String, repo: String, head: String, builder: String) -> Self {
        Self {
            root,
            branch,
            repo,
            head,
            builder,
            builder_model: String::new(),
            reviewer: None,
            phase: Phase::Ready,
            generation: 0,
            pr: None,
            detail: "Waiting for checks".into(),
            result_oid: None,
            pushed: false,
            fix_requested: false,
            local_check_failed: false,
            close_pending: false,
            close_since: None,
            ready_only: false,
            kept_edits: 0,
            relayed_by: None,
            receipt_seq: None,
            adopted: false,
        }
    }
    pub(crate) fn fix_turn_id(&self) -> String {
        format!("triage-fix-{}-{}", self.head, self.generation)
    }
    fn release_fix_turn(&mut self) {
        self.fix_requested = false;
        // Expire old action cards and give subsequent feedback its own durable request ID.
        self.generation += 1;
    }
    pub(crate) fn pending(&self) -> bool {
        matches!(
            self.phase,
            Phase::Preparing
                | Phase::Checks
                | Phase::Submitting
                | Phase::Cancelling
                | Phase::Syncing
        )
    }
    /// The pull request stood on GitHub before Deck took it on, so the worker
    /// needs only the right repository in its checkout, not the commit.
    pub(crate) fn adopted_pull(&self) -> bool {
        self.adopted && self.pr.is_some()
    }
    pub(crate) fn matches(&self, state: &State) -> bool {
        self.head == state.head
            && self.root == state.root
            && state.branch.as_ref() == Some(&self.branch)
    }
    /// `retry`: the caller has just seen this commit checked out and GitHub
    /// ready for it, so a merge that was refused earlier may be asked again.
    fn request(&mut self, retry: bool) -> Result<(), String> {
        if self.pending() || self.phase == Phase::Merged {
            return Ok(());
        }
        if self.fix_requested {
            return Err("The builder is addressing feedback on this commit. Refresh after the update.".into());
        }
        if !(matches!(self.phase, Phase::Ready | Phase::Cancelled) || (retry && (self.phase == Phase::Blocked || (self.phase == Phase::Failed && !self.local_check_failed)))) {
            return Err(self.detail.clone());
        }
        self.generation += 1;
        self.relayed_by = None;
        self.phase = Phase::Preparing;
        self.local_check_failed = false;
        self.detail = "Publishing the commit…".into();
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Ledger {
    version: u32,
    rooms: BTreeMap<String, Workflow>,
}
impl VersionedDocument for Ledger {}
pub struct ThreadGit {
    path: PathBuf,
    cache: Mutex<Option<Ledger>>,
}
impl ThreadGit {
    pub fn new(data: &Path) -> Self {
        Self {
            path: data.join("thread-git-v1.json"),
            cache: Mutex::new(None),
        }
    }
    fn edit<T>(
        &self,
        f: impl FnOnce(&mut BTreeMap<String, Workflow>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut cache = self.cache.lock().map_err(|e| e.to_string())?;
        if cache.is_none() {
            *cache = Some(
                Ledger::read_optional(&self.path)
                    .map_err(|e| e.to_string())?
                    .unwrap_or_else(|| Ledger {
                        version: 1,
                        rooms: Default::default(),
                    }),
            );
        }
        let current = cache.as_ref().unwrap();
        let mut next = current.clone();
        let result = f(&mut next.rooms)?;
        if current.rooms != next.rooms {
            if let Err(e) = next.write_to(&self.path) {
                *cache = None;
                return Err(e.to_string());
            }
            *cache = Some(next);
        }
        Ok(result)
    }
    pub fn get(&self, room: &str) -> Result<Option<Workflow>, String> {
        self.edit(|r| Ok(r.get(room).cloned()))
    }
    pub(crate) fn for_rooms<'a>(&self, ids: impl Iterator<Item=&'a str>) -> Result<Vec<(String, Workflow)>, String> {
        self.edit(|rooms| Ok(ids.filter_map(|id| rooms.get(id).map(|w| (id.to_owned(), w.clone()))).collect()))
    }
    /// Every thread's pull request here, whatever its merge is doing.
    pub(crate) fn pulls(&self) -> Result<Vec<crate::thread_pulls::Note>, String> {
        self.edit(|rooms| Ok(rooms.iter().filter_map(|(room, w)| crate::thread_pulls::Note::of(room, w)).collect()))
    }
    pub fn pending(&self) -> Result<Vec<(String, Workflow)>, String> {
        self.edit(|r| {
            Ok(r.iter()
                .filter(|(_, w)| w.pending())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect())
        })
    }
    pub(crate) fn workflows(&self) -> Result<Vec<(String, Workflow)>, String> {
        self.edit(|rooms| Ok(rooms.iter()
            .filter(|(_, w)| w.close_pending || (!w.pending() && !matches!(w.phase, Phase::Merged | Phase::Blocked)))
            .map(|(room, w)| (room.clone(), w.clone()))
            .collect()))
    }

    pub(crate) fn set_pr(&self, room: &str, expected: &Workflow, pr: u64) -> Result<Workflow, String> {
        let mut next = expected.clone();
        next.pr = Some(pr);
        self.save_observation(room, expected, next.clone())?;
        Ok(next)
    }

    pub(crate) fn mark_closed(&self, room: &str, expected: &Workflow) -> Result<Workflow, String> {
        let mut next = expected.clone();
        next.phase = Phase::Blocked;
        next.close_pending = true;
        next.close_since = None;
        next.detail = "The pull request was closed without merging.".into();
        self.save_observation(room, expected, next.clone())?;
        Ok(next)
    }

    pub(crate) fn start_close_note(&self, room: &str, expected: &Workflow, first_seq: usize) -> Result<Workflow, String> {
        let mut next = expected.clone();
        next.close_since = Some(first_seq);
        self.save_observation(room, expected, next.clone())?;
        Ok(next)
    }

    pub(crate) fn finish_close(&self, room: &str, expected: &Workflow) -> Result<(), String> {
        let mut next = expected.clone();
        next.close_pending = false;
        self.save_observation(room, expected, next)
    }

    pub(crate) fn mark_observed_merge(&self, room: &str, expected: &Workflow, oid: String, head: String) -> Result<(), String> {
        let mut next = expected.clone();
        next.result_oid = Some(oid);
        next.head = head;
        next.phase = Phase::Syncing;
        next.detail = "Updating the local checkout…".into();
        self.save_observation(room, expected, next)
    }

    fn save_observation(&self, room: &str, expected: &Workflow, next: Workflow) -> Result<(), String> {
        if self.update(room, expected, |w| *w = next)? {
            Ok(())
        } else {
            Err("The workflow changed while checking the pull request.".into())
        }
    }

    // Every async result compares its complete starting state before applying.
    fn update(
        &self,
        room: &str,
        prior: &Workflow,
        f: impl FnOnce(&mut Workflow),
    ) -> Result<bool, String> {
        self.edit(|r| {
            let Some(w) = r.get_mut(room) else {
                return Ok(false);
            };
            if w != prior {
                return Ok(false);
            }
            f(w);
            Ok(true)
        })
    }
    /// A receipt line from `by`, read in `cwd`: the folder whose HEAD it names.
    pub fn record(
        &self,
        room: &str,
        data: &Path,
        cwd: &Path,
        by: &ParticipantConfig,
        text: &str,
    ) -> Result<RecordOutcome, String> {
        match resolve_receipt(data, cwd, text)? {
            Some(receipt) => self.record_commit(room, data, by, &receipt, None),
            None => Ok(RecordOutcome::Ignored),
        }
    }
    /// Record a receipt already resolved to one checkout's full commit, noting
    /// which reply (`seq`) carried it. The checkout must still be on exactly
    /// that commit and branch; otherwise nothing is recorded.
    pub fn record_commit(
        &self,
        room: &str,
        data: &Path,
        by: &ParticipantConfig,
        receipt: &ReceiptCommit,
        seq: Option<u64>,
    ) -> Result<RecordOutcome, String> {
        let builder = receipt.kind != Marker::ReviewPassed;
        // The tool's default model has no name; models are compared only when both have one.
        let model = model_of(by);
        let cwd = Path::new(&receipt.root);
        let read = |args: &[&str]| git(data, cwd, None, args).map(|s| s.trim().to_owned());
        if receipt.branch == "main" || receipt.branch == "master" {
            return Ok(RecordOutcome::Ignored);
        }
        // The folder may have moved on since the receipt was resolved.
        if read(&["rev-parse", "HEAD"])? != receipt.head || read(&["symbolic-ref", "--short", "HEAD"])? != receipt.branch {
            return Ok(RecordOutcome::Moved);
        }
        let (sha, branch) = (receipt.head.as_str(), receipt.branch.clone());
        let root = receipt.root.clone();
        let repo = repository(&read(&["remote", "get-url", "--push", "origin"])?)?;
        self.edit(|r| {
            let current = r.get(room);
            if current.is_some_and(|w| w.close_pending) {
                return Err("Deck is finishing the previous closed pull request.".into());
            }
            let same = current.is_some_and(|w| {
                w.head == sha && w.repo == repo && w.branch == branch && w.root == root
            });
            if builder {
                if let Some(w) = current {
                    // One merge per thread: another builder's waits until it lands.
                    if w.pending() && !w.builder.is_empty() && w.builder != by.id.as_str() {
                        return Ok(RecordOutcome::BusyOther { other: w.builder.clone() });
                    }
                    if same {
                        // A repeated receipt moves the card to the newest reply, unless a merge is under way.
                        if !w.pending() && seq.is_some() && w.receipt_seq != seq {
                            r.get_mut(room).unwrap().receipt_seq = seq;
                        }
                        return Ok(RecordOutcome::Recorded);
                    }
                    // While GitHub confirms a merge or a cancel, nothing replaces it.
                    if matches!(w.phase, Phase::Submitting | Phase::Cancelling | Phase::Syncing) {
                        return Err("The previous merge is still reconciling.".into());
                    }
                }
                r.insert(
                    room.into(),
                    Workflow {
                        root,
                        branch,
                        repo,
                        head: sha.into(),
                        builder: by.id.to_string(),
                        builder_model: model,
                        reviewer: None,
                        result_oid: None,
                        phase: Phase::Ready,
                        generation: 0,
                        pr: None,
                        detail: "Waiting for checks".into(),
                        pushed: false,
                        fix_requested: false,
                        local_check_failed: false,
                        close_pending: false,
                        close_since: None,
                        ready_only: false,
                        kept_edits: 0,
                        relayed_by: None,
                        receipt_seq: seq,
                        adopted: false,
                    },
                );
            } else if same {
                let w = r.get_mut(room).unwrap();
                let other_model = w.builder_model.is_empty() || model.is_empty() || w.builder_model != model;
                if !w.pending() && w.phase != Phase::Merged && w.builder != by.id.as_str() && other_model {
                    w.reviewer = Some(by.id.to_string());
                    w.detail = format!("Review passed for {}.", &sha[..8]);
                }
            } else {
                return Ok(RecordOutcome::ReviewUnmatched);
            }
            Ok(RecordOutcome::Recorded)
        })
    }
    /// From the thread folder's Git panel.
    pub fn admit(&self, room: &str, expected: &WorkflowKey) -> Result<String, String> {
        self.admit_with(room, expected, false, false, None)
    }
    /// A merge asked for from the decision card, after its checks passed.
    pub fn admit_ready(&self, room: &str, expected: &WorkflowKey) -> Result<String, String> {
        self.admit_with(room, expected, true, true, None)
    }
    /// A merge asked for from the decision card while its checks were still
    /// running, with nothing else in the way: it waits for them.
    pub fn admit_waiting(&self, room: &str, expected: &WorkflowKey) -> Result<String, String> {
        self.admit_with(room, expected, false, true, None)
    }
    pub(crate) fn admit_reviewed(&self, room: &str, expected: &WorkflowKey, ready_only: bool, pr: u64, assistant: Option<&str>) -> Result<String, String> {
        self.admit_with(room, expected, ready_only, true, Some((pr, assistant)))
    }
    fn admit_with(&self, room: &str, expected: &WorkflowKey, ready_only: bool, retry: bool, reviewed: Option<(u64, Option<&str>)>) -> Result<String, String> {
        self.edit(|rooms| {
            let w = rooms
                .get_mut(room)
                .ok_or("Waiting for the builder’s commit.")?;
            if !expected.names_commit(w) {
                return Err("The branch changed. Refresh the thread.".into());
            }
            // A second tap on a merge already in flight shares it.
            if w.generation != expected.generation && !w.pending() && w.phase != Phase::Merged {
                return Err("Refresh the current branch before merging.".into());
            }
            if let Some((pr, _)) = reviewed {
                if w.pr.is_some_and(|saved| saved != pr) || (w.pending() && w.pr != Some(pr)) {
                    return Err("The pull request changed. Refresh the card.".into());
                }
            }
            let before = w.generation;
            w.request(retry)?;
            if let Some((pr, assistant)) = reviewed {
                w.pr = Some(pr);
                if let Some(assistant) = assistant { w.relayed_by = Some(assistant.to_owned()); }
            }
            if w.generation != before {
                w.ready_only = ready_only;
            }
            Ok(w.detail.clone())
        })
    }
    /// `Deck ship`: the builder's receipt for `sha` was just recorded; ask for
    /// the merge as RequestMerge does. Never reads the folder.
    pub fn ship(&self, room: &str, builder: &str, sha: &str) -> Result<String, String> {
        self.edit(|rooms| {
            let w = rooms
                .get_mut(room)
                .filter(|w| w.head == sha && w.builder == builder)
                .ok_or("The shipped commit is no longer this thread's merge request.")?;
            let before = w.generation;
            w.request(false)?;
            if w.generation != before {
                w.ready_only = false;
            }
            Ok(w.detail.clone())
        })
    }
    /// Take on the pull request that already stands for `pr.head`: a branch an
    /// agent pushed and opened by hand, reviewed in this thread, whose merge the
    /// person asked for. The worker merges it once its checks pass.
    pub(crate) fn adopt(&self, room: &str, builder: &str, model: &str, reviewer: &str, pr: &AdoptedPull, seq: Option<u64>) -> Result<String, String> {
        self.edit(|rooms| {
            let generation = match rooms.get(room) {
                Some(w) if w.close_pending => return Err("Deck is finishing the previous closed pull request.".into()),
                Some(w) if w.pending() => {
                    let what = w.pr.map(|n| format!("PR #{n}")).unwrap_or_else(|| w.branch.clone());
                    return Err(format!("Deck is already merging {what}."));
                }
                // Same rule as `record_commit`: a finished or superseded record
                // gives way to the newly reviewed commit; only the same commit
                // claimed by another builder is refused.
                Some(w) if w.head == pr.head && w.builder != builder => {
                    let what = w.pr.map(|n| format!("PR #{n}")).unwrap_or_else(|| w.branch.clone());
                    return Err(format!("{what} at this commit belongs to {}.", w.builder));
                }
                Some(w) => w.generation + 1,
                None => 0,
            };
            let detail = format!("Waiting for checks on PR #{}…", pr.number);
            rooms.insert(room.into(), Workflow {
                root: pr.root.clone(),
                branch: pr.branch.clone(),
                repo: pr.repo.clone(),
                head: pr.head.clone(),
                builder: builder.to_owned(),
                builder_model: model.to_owned(),
                reviewer: Some(reviewer.to_owned()),
                phase: Phase::Checks,
                generation,
                pr: Some(pr.number),
                detail: detail.clone(),
                result_oid: None,
                pushed: true,
                fix_requested: false,
                local_check_failed: false,
                close_pending: false,
                close_since: None,
                ready_only: false,
                kept_edits: 0,
                relayed_by: None,
                receipt_seq: seq,
                adopted: true,
            });
            Ok(detail)
        })
    }
    /// Cancel moves a merge that is still being prepared, waiting for checks or
    /// being submitted into cancelling. A merge already landing, or a second
    /// tap, changes nothing.
    pub fn cancel(&self, room: &str, expected: &WorkflowKey) -> Result<CancelOutcome, String> {
        self.edit(|rooms| {
            let w = rooms
                .get_mut(room)
                .ok_or("Waiting for the builder’s commit.")?;
            if !expected.names_commit(w) {
                return Err("The branch changed. Refresh the thread.".into());
            }
            if w.generation != expected.generation {
                return Err("This is a different merge request.".into());
            }
            let cancelled = matches!(w.phase, Phase::Preparing | Phase::Checks | Phase::Submitting);
            if cancelled {
                w.phase = Phase::Cancelling;
                w.detail = "Confirming cancellation with GitHub…".into();
            }
            Ok(CancelOutcome { detail: w.detail.clone(), cancelled, pr: w.pr })
        })
    }
    /// Every thread whose merge request is for this branch of this repository.
    pub fn find(&self, repo: &str, branch: &str) -> Result<Vec<(String, Workflow)>, String> {
        self.edit(|rooms| Ok(rooms.iter().filter(|(_, w)| w.repo == repo && w.branch == branch).map(|(room, w)| (room.clone(), w.clone())).collect()))
    }
    #[cfg(test)]
    pub(crate) fn put(&self, room: &str, w: Workflow) -> Result<(), String> {
        self.edit(|rooms| {
            rooms.insert(room.into(), w);
            Ok(())
        })
    }
    pub fn pushed(&self, room: &str, state: &State) -> Result<(), String> {
        self.edit(|r| {
            if let Some(w) = r.get_mut(room).filter(|w| w.matches(state)) {
                w.pushed = true;
            }
            Ok(())
        })
    }
    pub fn fix(&self, room: &str, expected: &WorkflowKey) -> Result<Workflow, String> {
        self.get(room)?
            .filter(|w| expected.matches(w) && w.phase == Phase::Failed)
            .ok_or_else(|| "The failed check has changed.".into())
    }
    /// A watcher can discover the PR or update its detail during delivery.
    /// Only the exact reviewed checkout, generation and builder receive the receipt.
    pub(crate) fn mark_review_feedback(&self, room: &str, expected: &WorkflowKey, pr: u64, builder: &str, turn_finished: bool) -> Result<bool,String> {
        self.edit(|rooms| {
            let Some(w) = rooms.get_mut(room).filter(|w| expected.matches(w) && w.builder == builder
                && w.pr.is_none_or(|n| n == pr) && matches!(w.phase, Phase::Ready | Phase::Failed | Phase::Blocked | Phase::Cancelled))
                else {return Ok(false)};
            if turn_finished { w.release_fix_turn(); } else { w.fix_requested = true; }
            Ok(true)
        })
    }
    pub(crate) fn finish_fix_turn(&self, room: &str, request_id: &str) -> Result<(), String> {
        self.edit(|rooms| {
            if let Some(w) = rooms.get_mut(room).filter(|w| w.fix_requested && w.fix_turn_id() == request_id) {
                w.release_fix_turn();
            }
            Ok(())
        })
    }
    // Decision turns are never replayed across a host restart.
    pub(crate) fn recover_fix_turns(&self) -> Result<(), String> {
        self.edit(|rooms| {
            for w in rooms.values_mut().filter(|w| w.fix_requested) {
                w.release_fix_turn();
            }
            Ok(())
        })
    }
    pub fn mark_fix(&self, room: &str, w: &Workflow) -> Result<bool, String> {
        self.update(room, w, |j| j.fix_requested = true)
    }
}
/// The receipt ending a reply: its kind and commit id, 7 to 40 hex digits in
/// either case, with an optional closing period. The desktop and phone hide the
/// same line (`src/replyDecision.ts`, `RECEIPT_LINE`).
pub fn marker(text: &str) -> Option<(Marker, &str)> {
    let line = text.trim_end().lines().last()?.trim_end();
    let (kind, sha) = [("Deck built ", Marker::Built), ("Deck ship ", Marker::Ship), ("Deck review passed ", Marker::ReviewPassed)]
        .into_iter()
        .find_map(|(prefix, kind)| line.strip_prefix(prefix).map(|sha| (kind, sha)))?;
    let sha = sha.strip_suffix('.').unwrap_or(sha);
    ((7..=40).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some((kind, sha))
}
/// The full id of `cwd`'s HEAD when receipt id `id` names it: a prefix of HEAD
/// (any case) that Git resolves to no other commit in that repository.
pub(crate) fn receipt_head(data: &Path, cwd: &Path, id: &str) -> Result<Option<String>, String> {
    let head = git(data, cwd, None, &["rev-parse", "HEAD"])?.trim().to_owned();
    let id = id.to_ascii_lowercase();
    if head.len() != 40 || !head.starts_with(&id) {
        return Ok(None);
    }
    if id.len() == 40 {
        return Ok(Some(head));
    }
    // Git refuses an id that two commits share.
    let unique = git(data, cwd, None, &["rev-parse", "--verify", "--quiet", &format!("{id}^{{commit}}")])
        .is_ok_and(|full| full.trim() == head);
    Ok(unique.then_some(head))
}
/// The commit receipt line `text` names in `cwd`: None when `text` isn't a
/// receipt or its id isn't `cwd`'s HEAD.
pub fn resolve_receipt(data: &Path, cwd: &Path, text: &str) -> Result<Option<ReceiptCommit>, String> {
    let Some((kind, id)) = marker(text) else { return Ok(None) };
    let Some(head) = receipt_head(data, cwd, id)? else { return Ok(None) };
    let read = |args: &[&str]| git(data, cwd, None, args).map(|s| s.trim().to_owned());
    let branch = read(&["symbolic-ref", "--short", "HEAD"])?;
    let root = read(&["rev-parse", "--show-toplevel"])?;
    Ok(Some(ReceiptCommit { kind, head, root, branch }))
}
pub(crate) fn repository(url: &str) -> Result<String, String> {
    let slug = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .unwrap_or("");
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    if slug.split('/').count() != 2
        || !slug.split('/').all(|p| {
            !p.is_empty()
                && p != ".."
                && p != "."
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
    {
        return Err("Origin must name a GitHub repository.".into());
    }
    Ok(slug.into())
}
pub async fn push(data: &Path, state: &State) -> Result<(), String> {
    let branch = state
        .branch
        .as_deref()
        .ok_or("Check out the task branch.")?;
    if branch == "main" || branch == "master" || state.ahead == 0 {
        return Err("No task branch commits to push.".into());
    }
    let cwd = Path::new(&state.root);
    let url = run(data, cwd, "git", &["remote", "get-url", "--push", "origin"]).await?;
    if Some(repository(&url)?) != state.origin_repo {
        return Err("Origin changed. Refresh before pushing.".into());
    }
    run(
        data,
        cwd,
        "git",
        &["push", &url, &format!("{}:refs/heads/{branch}", state.head)],
    )
    .await?;
    Ok(())
}

mod github;
pub(crate) mod ship;
pub use github::checks;
pub(crate) use github::{check_state_passed, find_pr, observe_pr, FAILED_CHECK_STATES};
pub use github::preflight::{Light, Line, Readiness};
pub(crate) use github::preflight::ensure_new_pull;
pub use github::readiness;
#[cfg(test)]
pub(crate) use github::{fake_checks, fake_readiness};
#[cfg(test)]
mod tests;
