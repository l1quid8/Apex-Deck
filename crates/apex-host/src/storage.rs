use crate::authority_file::VersionedDocument;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use apex_core::work_steps::{ReplySteps, StepKind};
use apex_core::{ParticipantId, RoomSnapshot};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

// The broker and legacy import use the filename to select v1. Every top-level
// key is a room ID, including "version". Entries remain raw until their owning
// room is read so an unrelated save preserves unknown fields in other entries.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
struct RoomAuthorityDocument(serde_json::Map<String, serde_json::Value>);

impl VersionedDocument for RoomAuthorityDocument {
    fn decode(bytes: Vec<u8>) -> std::io::Result<Self> {
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[derive(Serialize, Deserialize)]
struct MachineGrantsDocument {
    version: u32,
    #[serde(flatten)]
    grants: crate::personal_settings::MachineAllows,
}

impl VersionedDocument for MachineGrantsDocument {
    const FIRST_VERSION: u32 = 0;
    const MIGRATIONS: &'static [crate::authority_file::Migration] = &[|bytes| {
        let grants = serde_json::from_slice(bytes)?;
        serde_json::to_vec(&Self { version: 1, grants })
    }];
}

impl VersionedDocument for crate::personal::PersonalDocument {
    const FIRST_VERSION: u32 = 0;
    const MIGRATIONS: &'static [crate::authority_file::Migration] = &[|bytes| {
        let mut document: Self = serde_json::from_slice(bytes)?;
        document.version = 1;
        serde_json::to_vec(&document)
    }];
}

/// Flush through the writable handle that produced the replacement. Windows
/// requires write access for `sync_all`; reopening with `File::open` is read-only.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Persist directory entries on Unix after creating or replacing a file.
/// Windows does not support the regular-file directory open/fsync pattern;
/// callers still flush the writable file before completing the operation.
pub(crate) fn sync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::fs::File::open(path)?.sync_all();
    #[cfg(not(unix))] {
        let _ = path;
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedRoom {
    pub cwd: Option<String>,
    pub snapshot: RoomSnapshot,
    #[serde(default)]
    pub mounts: Vec<MountBoundary>,
}

/// Only used for the inverse of creating an empty thread. Canonical JSON
/// keeps map ordering stable across process restarts.
pub(crate) fn created_room_signature(cwd: Option<&str>, snapshot: &RoomSnapshot, meta: &ChatRoomMeta) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut value = serde_json::to_value((cwd, snapshot, meta)).map_err(|e| e.to_string())?;
    value.sort_all_objects();
    Ok(format!("{:x}", Sha256::digest(value.to_string().as_bytes())))
}

/// Permission-bearing snapshot fields live separately from editable transcript data.
#[derive(Clone,Serialize,Deserialize)]
struct RoomAuthority {
    /// Administrative scope, independent of a talk-only chat's absent cwd.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assistant_project: Option<crate::personal_workspace::ProjectRef>,
    #[serde(default, skip_serializing_if = "apex_core::RoomKind::is_work")]
    kind: apex_core::RoomKind,
    cwd:Option<String>,participants:Vec<apex_core::ParticipantConfig>,options:apex_core::RoomOptions,
    allowed:Vec<apex_core::AllowedRule>,plan:bool,
    #[serde(default)] mounts:Vec<MountBoundary>,
    /// Set when this manifest was created from a pre-provenance room file. Never verified.
    #[serde(default, skip_serializing_if = "Option::is_none")] legacy:Option<crate::legacy_import::LegacyMarker>,
}

/// Destination when a chat room is moved to another paired machine.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMovedTo {
    pub host: String,
    pub room: String,
}

/// Machine-owned catalog metadata for a chat room or promoted work room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRoomMeta {
    #[serde(default)]
    pub metadata_revision: u64,
    #[serde(default)]
    pub title_managed: bool,
    #[serde(default)]
    pub title_auto: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_phrases: Vec<String>,
    #[serde(default)]
    pub archive_managed: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<ChatMovedTo>,
    /// The `requestId` of the promote that made `promotedTo`, so a retried
    /// move returns that Work thread and a different request is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promote_request: Option<String>,
    /// Promote requests the phone gave up on with `chat_promote_abandon`. A
    /// delayed copy of one of these is refused, so it can't land after the
    /// person started a different move.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abandoned_promotes: Vec<String>,
    /// A move to a Work thread that started but hasn't been linked yet. It is
    /// saved before the Work room's files, so a crash in between is finished
    /// (the room was written) or undone (it wasn't) when the store next opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoting: Option<PromoteIntent>,
    /// The saved profile each bot was made from, by bot id. A bot's id can be
    /// a copy's alias ("claude-2"), so moving a chat needs both.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub profiles: std::collections::BTreeMap<String, String>,
    /// Explicit one-level parent room ID. Never inferred from titles or folders,
    /// and never mutated by generic metadata updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Host-private provenance: set to the parent ID when archived by a parent archive cascade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_by_parent: Option<String>,
    /// Host-private provenance: set to the parent ID when trashed by a parent trash cascade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trash_by_parent: Option<String>,
    /// Host-private provenance: exact `archived` flag before a parent trash cascade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trash_prior_archived: Option<bool>,
    /// Host-private idempotency digest for `sub_thread_create` retries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_thread_create_digest: Option<String>,
    /// Where in the parent this sub-thread was started: the reply's `origin_seq`.
    /// Written once, with the same value as the room's `SubThreadSeed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_origin_seq: Option<usize>,
    /// The pull requests this thread has sent, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pulls: Vec<crate::thread_pulls::ThreadPull>,
}

/// The Work room a chat is being moved into, saved before that room exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteIntent {
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    pub title: String,
}

/// Where a test stops `promote_chat` as if the machine crashed there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PromoteCrash { AfterIntent, AfterAuthority, AfterRoom }
#[cfg(test)]
thread_local! { pub(crate) static PROMOTE_CRASH: std::cell::Cell<Option<PromoteCrash>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
fn crash_here(at: PromoteCrash) -> Result<(), String> {
    if PROMOTE_CRASH.with(|crash| crash.get()) == Some(at) { return Err(format!("test crash {at:?}")); }
    Ok(())
}
#[cfg(not(test))]
#[inline(always)]
fn crash_here(_: PromoteCrash) -> Result<(), String> { Ok(()) }

impl ChatRoomMeta {
    pub(crate) fn can_name_task_thread(&self) -> bool {
        !self.title_managed && (self.title.trim().is_empty() || self.title == "New chat")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogTask {
    pub assistant_task_id: String,
    pub assistant_task_mode: crate::assistant_tasks::TaskMode,
    pub assistant_task_status: crate::assistant_tasks::TaskStatus,
    pub assistant_task_workers: Vec<String>,
    pub assistant_task_attempts: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_task_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_task_linked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_task_can_remove_original: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_task_settled_read_only_review: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant_task_reopenable: Option<bool>,
}

impl CatalogTask {
    fn from_task(task: &crate::assistant_tasks::AssistantTask) -> Self {
        let hidden = task.lineage.is_some() && task.destination.as_ref().is_some_and(|d| !d.new_thread);
        Self {
            assistant_task_id: task.id.clone(),
            assistant_task_mode: task.mode,
            assistant_task_status: task.status,
            assistant_task_workers: task.workers.clone(),
            assistant_task_attempts: task.attempts.len(),
            assistant_task_hidden: hidden.then_some(true),
            assistant_task_linked: task.linked_project_request().then_some(true),
            assistant_task_can_remove_original: task.can_remove_original_worker().then_some(true),
            assistant_task_settled_read_only_review: (!hidden && !crate::assistant_tasks::is_deleted(task)
                && crate::assistant_tasks::settled_read_only_review(task)).then_some(true),
            assistant_task_reopenable: (crate::assistant_service::reopen_offer(task) == Some("reopenable")).then_some(true),
        }
    }
}

/// One row returned by `chat_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatListEntry {
    #[serde(default)]
    pub metadata_revision: u64,
    #[serde(default)]
    pub title_explicit: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_phrases: Vec<String>,
    #[serde(default)]
    pub archive_explicit: bool,
    pub id: String,
    pub kind: apex_core::RoomKind,
    pub title: String,
    pub participants: Vec<apex_core::ParticipantConfig>,
    pub updated_at: u64,
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<u64>,
    pub cwd: Option<String>,
    /// Stable project root; a registered worktree mount keeps its original project.
    pub project_cwd: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
    pub(crate) assistant_task: Option<CatalogTask>,
    /// Advisory folder availability, checked on the owning host. Unknown errors
    /// must not be mistaken for a deleted project or remove saved history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_available: Option<bool>,
    pub folder_name: Option<String>,
    pub promoted_from: Option<String>,
    pub promoted_to: Option<String>,
    pub moved_to: Option<ChatMovedTo>,
    /// Bot id to saved profile id, as in `ChatRoomMeta::profiles`.
    #[serde(default)]
    pub profiles: std::collections::BTreeMap<String, String>,
    /// Explicit one-level parent room ID (omitted for top-level roots).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The parent reply it was started from, as `ChatRoomMeta::branch_origin_seq`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_origin_seq: Option<usize>,
    /// When it was started, as `SubThreadSeed::created_at`. Places its link in
    /// the parent when it wasn't started from a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_thread_started_at: Option<u64>,
    /// The newest pull request sent from this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<crate::thread_pulls::ThreadPull>,
}

/// The folders a paired phone may turn a chat into a Work thread inside. Only
/// `apex-daemon allow-root`, run by the machine's own user, writes this file;
/// the daemon only ever reads it, so a new folder works without a restart.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PromoteRoots {
    pub version: u32,
    pub roots: Vec<PromoteRoot>,
}

/// One allowed folder, stored canonical, with when it was allowed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteRoot {
    pub path: String,
    pub added_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountBoundary {
    pub seq: usize,
    #[serde(default, rename = "changeCount")]
    pub change_count: Option<usize>,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One card's saved settings: src/interactiveAnswers/contract.ts `AnswerEntry`.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerEntry {
    pub fingerprint: String,
    pub inputs: serde_json::Map<String, serde_json::Value>,
    pub revision: u64,
    pub at: u64,
}

/// The settings people chose on a thread's cards, by card key ("<seq>:<card id>").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswersFile {
    pub version: u32,
    pub cards: std::collections::BTreeMap<String, AnswerEntry>,
}

/// What saving one card's settings did. Serialized as {"saved": …} or {"conflict": …}.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerSave {
    Saved(AnswerEntry),
    /// Another client saved first; nothing changed, and this is what it saved.
    Conflict(AnswerEntry),
}

/// One reply's place in a thread's steps file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepsIndexEntry {
    pub by: ParticipantId,
    /// Every step, helpers' own steps included.
    pub count: usize,
    pub helpers: usize,
    /// Checklist lines kept even when no tool steps were reported.
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub todo_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub todo_completed: usize,
    /// Where the reply's line starts in "<hex id>.steps.jsonl", and its length without the newline.
    pub offset: u64,
    pub len: u64,
}

/// The replies a thread has saved steps for, by reply seq, and the turns that
/// ended without a reply (failed or stopped) but reported work, in the order
/// they ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepsIndex {
    pub version: u32,
    pub replies: std::collections::BTreeMap<usize, StepsIndexEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<EndedStepsEntry>,
}

/// A turn that ended without a reply. `seq` is the transcript position its
/// reply would have had; `room_steps` with `ended: n` reads the nth record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndedStepsEntry {
    pub seq: usize,
    pub outcome: apex_core::work_steps::TurnOutcome,
    #[serde(flatten)]
    pub entry: StepsIndexEntry,
}

/// The most cards one thread keeps settings for.
pub const MAX_SAVED_CARDS: usize = 500;

/// The artifacts revision when a thread has no artifacts file. It can never
/// equal a content revision, which always starts with "sha256:".
pub const ARTIFACTS_MISSING_REVISION: &str = "missing";

/// Two saved agents can't answer to the same @mention; `index` is the one being edited.
fn check_saved_mention(profiles: &[serde_json::Value], index: Option<usize>, agent: &apex_core::ParticipantConfig) -> Result<(), String> {
    let mention = apex_core::mention_for(agent);
    for (i, saved) in profiles.iter().enumerate() {
        if Some(i) == index { continue; }
        if serde_json::from_value::<apex_core::ParticipantConfig>(saved.clone()).ok()
            .is_some_and(|other| apex_core::mention_for(&other) == mention) {
            return Err(format!("A saved agent already answers to @{mention}"));
        }
    }
    Ok(())
}

/// The revision of an artifacts file: a SHA-256 of its exact bytes, so any
/// write, old clients included, changes it without changing the file format.
pub fn artifacts_revision(bytes: Option<&[u8]>) -> String {
    use sha2::{Digest, Sha256};
    match bytes {
        None => ARTIFACTS_MISSING_REVISION.to_string(),
        Some(bytes) => format!("sha256:{:x}", Sha256::digest(bytes)),
    }
}

fn read_optional_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Could not read saved data: {e}")),
    }
}

/// `artifacts_load` with `withRevision: true`: `{revision, file}`, `file` null when none is saved.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArtifactsSnapshot {
    pub revision: String,
    pub file: Option<serde_json::Value>,
}

impl ArtifactsSnapshot {
    fn from_bytes(bytes: Option<Vec<u8>>) -> Result<Self, String> {
        let file = match &bytes {
            None => None,
            Some(bytes) => Some(serde_json::from_slice(bytes).map_err(|e| format!("Could not read saved data: {e}"))?),
        };
        Ok(Self { revision: artifacts_revision(bytes.as_deref()), file })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactsSaveStatus {
    Saved,
    Conflict,
}

/// `artifacts_save` with `revision`: `{status, revision, file}`. On `saved` the
/// snapshot is what was just written; on `conflict` it is what is saved now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArtifactsSave {
    pub status: ArtifactsSaveStatus,
    #[serde(flatten)]
    pub snapshot: ArtifactsSnapshot,
}

/// Serialize writes, flush the replacement, then atomically replace the old
/// document. A failed read is reported, never treated as an empty session.
mod lifecycle;
mod personal_steps;
pub use lifecycle::ProjectEntry;

/// The message count of the room file identified by `file`.
struct SavedCount {
    file: crate::search::cache::FileKey,
    messages: usize,
}

pub struct Store {
    root: PathBuf,
    assistant_tasks: Option<crate::assistant_tasks::AssistantTasks>,
    writes: Mutex<()>,
    /// How long each room's transcript was when this process last saved it.
    /// Only touched while `writes` is held.
    saved_counts: Mutex<std::collections::HashMap<String, SavedCount>>,
    /// How often a save read a room file.
    #[cfg(test)]
    room_reads: std::sync::atomic::AtomicUsize,
    // Hold only this gate while the broker admits a print turn. Unrelated
    // room and settings writes can proceed while the broker is responding.
    profile_changes: RwLock<()>,
    /// Counts saves that can change which projects this machine knows.
    catalog_generation: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    fail_room_save: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    fail_meta_save: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    before_manifest: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    after_room_file: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The window resends a refused layout save through the broker on this text.
pub const LAYOUT_SAVE_CHANGES_PROFILES: &str = "This save changes agent profiles, which needs the installed window's receipt on this Linux host.";

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            assistant_tasks: None,
            writes: Mutex::new(()),
            saved_counts: Default::default(),
            #[cfg(test)]
            room_reads: Default::default(),
            profile_changes: RwLock::new(()),
            catalog_generation: Default::default(),
            #[cfg(test)]
            fail_room_save: Default::default(),
            #[cfg(test)]
            fail_meta_save: Default::default(),
            #[cfg(test)]
            before_manifest: Default::default(),
            #[cfg(test)]
            after_room_file: Default::default(),
        }
    }

    pub(crate) fn with_assistant_tasks(mut self, tasks: &crate::assistant_tasks::AssistantTasks) -> Self {
        self.assistant_tasks = Some(tasks.clone());
        self
    }

    #[cfg(test)]
    pub(crate) fn fail_next_room_save(&self) {
        self.fail_room_save.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn fail_next_meta_save(&self) {
        self.fail_meta_save.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Run `pause` in the next room save, between its file and its manifest.
    #[cfg(test)]
    pub(crate) fn before_next_manifest(&self, pause: impl FnOnce() + Send + 'static) {
        *self.before_manifest.lock().unwrap() = Some(Box::new(pause));
    }

    /// Run `pause` in the next room read, between its file and its manifest entry.
    #[cfg(test)]
    pub(crate) fn after_next_room_file(&self, pause: impl FnOnce() + Send + 'static) {
        *self.after_room_file.lock().unwrap() = Some(Box::new(pause));
    }

    /// The folder Deck keeps its own files in, so a promotion can refuse it
    /// as a project folder.
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn room_path(&self, id: &str) -> PathBuf {
        let name: String = id.bytes().map(|b| format!("{b:02x}")).collect();
        self.root.join("rooms").join(format!("{name}.json"))
    }

    /// A thread's artifacts, beside its file: "<hex id>.artifacts.json".
    fn artifacts_path(&self, id: &str) -> PathBuf {
        self.room_path(id).with_extension("artifacts.json")
    }

    /// The settings chosen on a thread's cards, beside its file: "<hex id>.answers.json".
    fn answers_path(&self, id: &str) -> PathBuf {
        self.room_path(id).with_extension("answers.json")
    }

    /// The steps behind a thread's replies, one `ReplySteps` per line: "<hex id>.steps.jsonl".
    fn steps_path(&self, id: &str) -> PathBuf {
        self.room_path(id).with_extension("steps.jsonl")
    }

    /// Where each reply's steps are in the steps file: "<hex id>.steps.index.json".
    fn steps_index_path(&self, id: &str) -> PathBuf {
        self.room_path(id).with_extension("steps.index.json")
    }

    fn live_progress_path(&self, id: &str) -> PathBuf { self.room_path(id).with_extension("progress.json") }

    /// Every file that belongs to a thread.
    fn thread_paths(&self, id: &str) -> [PathBuf; 6] {
        [self.room_path(id), self.artifacts_path(id), self.answers_path(id), self.steps_path(id), self.steps_index_path(id), self.live_progress_path(id)]
    }

    fn read<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("Could not read saved data: {e}")),
        };
        serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("Could not read saved data: {e}"))
    }

    fn write<T: Serialize>(&self, path: &Path, data: &T) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        self.write_held(path, data)
    }

    /// Write while the caller holds the write lock.
    fn write_held<T: Serialize>(&self, path: &Path, data: &T) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
        self.write_bytes_held(path, &bytes)
    }

    fn write_bytes_held(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let parent = path.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let temp = path.with_extension("tmp");
        let result = (|| -> std::io::Result<()> {
            write_synced(&temp, bytes)?;
            std::fs::rename(&temp, path)?;
            sync_directory(parent)?;
            Ok(())
        })();
        if matches!(path.file_name().and_then(|n| n.to_str()), Some("session.json" | "lifecycle-v1.json" | "monitor.json")) {
            self.catalog_changed();
        }
        result.map_err(|e| format!("Could not save data: {e}"))
    }

    pub(crate) fn catalog_generation(&self) -> u64 {
        self.catalog_generation.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn catalog_changed(&self) {
        self.catalog_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn session(&self) -> Result<Option<serde_json::Value>, String> {
        self.read(&self.root.join("session.json"))
    }

    /// Serialize admitting one print turn with edits to its saved profile.
    /// A queued turn must still have the exact profile it checked at preflight.
    pub(crate) fn with_current_print_profile<T>(&self, expected: &apex_core::ParticipantConfig,
        admit: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let _guard = self.profile_changes.read().map_err(|_| "Profile lock failed")?;
        let session = self.session()?.ok_or("The granted agent is no longer configured.")?;
        let saved = session["profiles"].as_array().into_iter().flatten()
            .find(|value| value["id"].as_str() == Some(expected.id.as_str()))
            .ok_or("The granted agent is no longer configured.")?;
        let current: apex_core::ParticipantConfig = serde_json::from_value(saved.clone()).map_err(|e| e.to_string())?;
        if &current != expected { return Err("The saved agent changed before this print turn started.".into()); }
        admit()
    }

    pub fn save_session(&self, session: &serde_json::Value) -> Result<(), String> {
        self.save_session_snapshot(session).map(|_| ())
    }

    /// Save desktop presentation state while protecting profiles edited by another client.
    /// Return the accepted snapshot so events never echo stale profile data.
    pub(crate) fn save_session_snapshot(&self, session: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.save_session_held(session, false)
    }

    /// As `save_session_snapshot`, refused when it would change the profiles.
    pub(crate) fn save_session_layout(&self, session: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.save_session_held(session, true)
    }

    fn save_session_held(&self, session: &serde_json::Value, keep_profiles: bool) -> Result<serde_json::Value, String> {
        let _profiles = self.profile_changes.write().map_err(|_| "Profile lock failed")?;
        let _guard = self.writes.lock().unwrap();
        let mut next = session.clone();
        self.reconcile_lifecycle_session(&mut next)?;
        let fields = next.as_object_mut().ok_or("Saved session is not an object")?;
        let current = self.session()?.unwrap_or(serde_json::json!({}));
        let revision = current["profileRevision"].as_u64().unwrap_or(0);
        let expected = fields.get("profileRevision").and_then(|v| v.as_u64()).unwrap_or(0);
        let profiles_changed = expected == revision && fields.contains_key("profiles") && fields.get("profiles") != current.get("profiles");
        if keep_profiles && profiles_changed {
            return Err(LAYOUT_SAVE_CHANGES_PROFILES.into());
        }
        if profiles_changed {
            fields.insert("profileSavedBy".into(), fields.get("savedBy").cloned().unwrap_or(serde_json::Value::Null));
        } else if let Some(source) = current.get("profileSavedBy") {
            fields.insert("profileSavedBy".into(), source.clone());
        } else {
            fields.remove("profileSavedBy");
        }
        if expected != revision || !fields.contains_key("profiles") {
            if let Some(profiles) = current.get("profiles") {
                fields.insert("profiles".into(), profiles.clone());
            } else {
                fields.remove("profiles");
            }
        } else if fields.get("profiles") != current.get("profiles") {
            fields.insert("profileRevision".into(), serde_json::json!(revision.checked_add(1).ok_or("Profile revision overflow")?));
        }
        // Even old clients which omit this field must preserve the concurrency token.
        if !fields.contains_key("profileRevision") || expected != revision {
            if revision > 0 || current.get("profileRevision").is_some() {
                fields.insert("profileRevision".into(), serde_json::json!(revision));
            } else {
                fields.remove("profileRevision");
            }
        }
        self.write_held(&self.root.join("session.json"), &next)?;
        Ok(next)
    }

    /// Change only one profile under the same gate used by all session writers.
    pub(crate) fn update_agent_profile(&self, profile: serde_json::Value, revision:u64, replace:bool) -> Result<serde_json::Value,String> {
        let _profiles = self.profile_changes.write().map_err(|_| "Profile lock failed")?;
        let _guard=self.writes.lock().unwrap();
        let mut session=self.session()?.unwrap_or(serde_json::json!({"version":1}));
        let fields=session.as_object_mut().ok_or("Saved session is not an object")?;
        let current=fields.get("profileRevision").and_then(|v|v.as_u64()).unwrap_or(0);
        if current!=revision { return Err("Saved profiles changed; reopen /agents and try again".into()); }
        let profiles=fields.entry("profiles").or_insert_with(||serde_json::json!([])).as_array_mut().ok_or("Saved profiles are malformed; refusing to replace them")?;
        let id=profile["id"].as_str().ok_or("Missing agent handle")?;
        let existing=profiles.iter().position(|p|p["id"].as_str().is_some_and(|s|s.eq_ignore_ascii_case(id)));
        let parsed=serde_json::from_value::<apex_core::ParticipantConfig>(profile.clone()).map_err(|e|e.to_string())?;
        let mention=apex_core::mention_for(&parsed);
        for (index,saved) in profiles.iter().enumerate() {
            if Some(index)==existing {continue;}
            if serde_json::from_value::<apex_core::ParticipantConfig>(saved.clone()).ok().is_some_and(|saved|apex_core::mention_for(&saved)==mention) {
                return Err(format!("A saved agent already answers to @{mention}; edit that agent or choose a different name"));
            }
        }
        match (existing,replace) {
            (Some(index),true)=>{
                // CLI edits expose only this narrow set. Keep the desktop's
                // immutable identity, appearance, voice and future metadata.
                let saved=profiles[index].as_object_mut().ok_or("Saved agent is malformed")?;
                for key in ["display_name","backend","persona","access"] {
                    saved.insert(key.into(),profile[key].clone());
                }
            },
            (Some(_),false)=>return Err("That agent handle is already saved".into()),
            (None,true)=>return Err("Agent no longer exists; create it explicitly".into()),
            (None,false)=>profiles.push(profile),
        }
        fields.insert("profileRevision".into(),serde_json::json!(current.checked_add(1).ok_or("Profile revision overflow")?));
        // Do not inherit a desktop save tag: its renderer must apply these profiles.
        fields.insert("savedBy".into(), serde_json::json!("agent-profile"));
        fields.insert("profileSavedBy".into(), serde_json::json!("agent-profile"));
        self.write_held(&self.root.join("session.json"),&session)?;
        Ok(session)
    }

    /// Point the saved agents that `uses` picks at another address and key name.
    /// Gives the new session, or nothing when no agent was on it.
    pub(crate) fn move_agents_to_provider(&self, uses: impl Fn(&apex_core::ParticipantConfig) -> bool, base_url: &str, key_name: Option<&str>) -> Result<Option<serde_json::Value>, String> {
        let _profiles = self.profile_changes.write().map_err(|_| "Profile lock failed")?;
        let _guard = self.writes.lock().unwrap();
        let Some(mut session) = self.session()? else { return Ok(None) };
        let mut moved = false;
        for profile in session["profiles"].as_array_mut().into_iter().flatten() {
            if serde_json::from_value(profile.clone()).is_ok_and(|config| uses(&config)) {
                profile["backend"]["base_url"] = serde_json::json!(base_url);
                profile["backend"]["api_key_env"] = serde_json::json!(key_name);
                moved = true;
            }
        }
        if !moved { return Ok(None); }
        let current = session["profileRevision"].as_u64().unwrap_or(0);
        session["profileRevision"] = serde_json::json!(current.checked_add(1).ok_or("Profile revision overflow")?);
        // As in `update_agent_profile`: every client must apply these agents.
        session["savedBy"] = serde_json::json!("agent-profile");
        session["profileSavedBy"] = serde_json::json!("agent-profile");
        self.write_held(&self.root.join("session.json"), &session)?;
        Ok(Some(session))
    }

    pub(crate) fn set_admin_thread_pin(&self, id:&str, pinned:bool, expected:Option<bool>) -> Result<(serde_json::Value,bool),String> {
        let _guard=self.writes.lock().unwrap();
        let mut session=self.session()?.ok_or("No saved session")?;
        let pane=session["panes"].as_array_mut().and_then(|panes|panes.iter_mut().find(|p|p["id"]==id && p["kind"]=="chat" && p.get("hostId").and_then(|v|v.as_str()).is_none_or(|h|h=="local")))
            .ok_or("Open the local thread in Deck before pinning it")?;
        let previous=pane["pinned"].as_bool().unwrap_or(false);
        if expected.is_some_and(|v|v!=previous){return Err("The thread pin changed since this action".into());}
        pane["pinned"]=serde_json::json!(pinned);
        self.write_held(&self.root.join("session.json"),&session)?;
        Ok((session,previous))
    }

    fn edit_admin_profiles<T>(
        &self,
        edit: impl FnOnce(&mut Vec<serde_json::Value>) -> Result<T, String>,
    ) -> Result<(serde_json::Value, T), String> {
        use serde_json::json;
        let _guard = self.writes.lock().unwrap();
        let mut session = self.session()?.unwrap_or(json!({"version": 1}));
        let fields = session.as_object_mut().ok_or("Saved session is not an object")?;
        let revision = fields.get("profileRevision").and_then(|v| v.as_u64()).unwrap_or(0);
        let profiles = fields.entry("profiles").or_insert_with(|| json!([]))
            .as_array_mut().ok_or("Saved profiles are malformed")?;
        let previous = edit(profiles)?;
        fields.insert("profileRevision".into(), json!(revision.checked_add(1).ok_or("Profile revision overflow")?));
        fields.insert("profileSavedBy".into(), json!("agent-profile"));
        fields.insert("savedBy".into(), json!("agent-profile"));
        self.write_held(&self.root.join("session.json"), &session)?;
        Ok((session, previous))
    }

    pub(crate) fn save_admin_agent_profile(
        &self, profile: serde_json::Value, replace: bool,
    ) -> Result<(serde_json::Value, Option<serde_json::Value>), String> {
        self.save_admin_profile_if(profile, replace, None, false)
    }

    pub(crate) fn save_admin_profile_if(
        &self, profile: serde_json::Value, replace: bool, expected: Option<&serde_json::Value>, restoring_receipt:bool,
    ) -> Result<(serde_json::Value, Option<serde_json::Value>), String> {
        let parsed: apex_core::ParticipantConfig = serde_json::from_value(profile.clone())
            .map_err(|err| format!("Invalid agent profile: {err}"))?;
        let id = parsed.id.to_string();
        if id.trim().is_empty() { return Err("Missing agent identity".into()); }
        self.edit_admin_profiles(move |profiles| {
            if !restoring_receipt {crate::personal_admin::check_profile_binding(&parsed, profiles)?;}
            let index = profiles.iter().position(|p| p["id"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(&id)));
            if expected.is_some_and(|v| index.map(|i| &profiles[i]) != Some(v)) {
                return Err("The saved agent changed after this action".into());
            }
            check_saved_mention(profiles, index, &parsed)?;
            match (index, replace) {
                (Some(i), true) => {
                    let mut profile = profile;
                    profile["id"] = profiles[i]["id"].clone();
                    Ok(Some(std::mem::replace(&mut profiles[i], profile)))
                }
                (None, false) => { profiles.push(profile); Ok(None) }
                (Some(_), false) => Err("That agent identity is already saved".into()),
                (None, true) => Err("Agent no longer exists".into()),
            }
        })
    }

    /// An edit by the Assistant: only what was sent changes, inside `backend`,
    /// `media` and `appearance` too. Returns the session and the profile as it was before.
    pub(crate) fn patch_admin_agent_profile(
        &self, patch: serde_json::Value, clear: &[crate::personal_admin::AgentField],
    ) -> Result<(serde_json::Value, serde_json::Value), String> {
        use crate::personal_admin::AgentField;
        self.edit_admin_profiles(|profiles| {
            let id = patch["id"].as_str().ok_or("Missing agent identity")?;
            let index = profiles.iter().position(|p| p["id"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(id)))
                .ok_or("Agent no longer exists")?;
            let before = profiles[index].clone();
            let mut next = before.clone();
            let fields = next.as_object_mut().ok_or("Saved agent is malformed")?;
            // A misspelled nested key would be saved and silently ignored.
            let unknown = |name: &str, known: &serde_json::Value| {
                match patch[name].as_object().and_then(|sent| sent.keys().find(|key| known.get(key.as_str()).is_none())) {
                    Some(key) => Err(format!("Unknown {name} field: {key}")),
                    None => Ok(()),
                }
            };
            unknown("media", &serde_json::json!(schemars::schema_for!(apex_core::MediaSettings))["properties"])?;
            unknown("appearance", &serde_json::json!(schemars::schema_for!(apex_core::AgentAppearance))["properties"])?;
            for (key, value) in patch.as_object().ok_or("Missing profile")? {
                if key == "id" || value.is_null() { continue; }
                let mut value = value.clone();
                if matches!(key.as_str(), "backend" | "media" | "appearance") {
                    let sent = value.as_object_mut().ok_or_else(|| format!("Invalid agent {key}"))?;
                    sent.retain(|_, v| !v.is_null());
                    if key != "backend" && sent.is_empty() { continue; }
                    // The saved settings stay unless sent. A backend of another
                    // kind or tool is replaced; unsent kind and tool are inherited.
                    let same = |saved: &&serde_json::Map<String, serde_json::Value>| key != "backend"
                        || ["kind", "tool"].iter().all(|k| sent.get(*k).is_none_or(|v| saved.get(*k) == Some(v)));
                    if let Some(saved) = fields.get(key).and_then(|saved| saved.as_object()).filter(same) {
                        let mut merged = saved.clone();
                        merged.append(sent);
                        value = merged.into();
                    }
                }
                // With none saved, the app draws the handle's pattern, so a new
                // color keeps it. Its default color is known only to the app.
                if key == "appearance" {
                    if value.get("color").is_none() {
                        return Err("Send a color with the new pattern.".into());
                    }
                    if value.get("seed").is_none() { value["seed"] = before["id"].clone(); }
                }
                fields.insert(key.clone(), value);
            }
            for field in clear {
                let key = field.key();
                let sent = if *field == AgentField::Model { &patch["backend"][key] } else { &patch[key] };
                if !sent.is_null() {
                    return Err(format!("Choose either a new value or clear for {key}."));
                }
                match field {
                    // The agent editor expects every saved agent to have a persona.
                    AgentField::Persona => { fields.insert(key.into(), "".into()); }
                    AgentField::Model => {
                        if let Some(backend) = fields.get_mut("backend").and_then(|v| v.as_object_mut()) {
                            match backend.get("kind").and_then(|v| v.as_str()) {
                                Some("agent") => { backend.remove(key); }
                                Some("open_ai_compatible") => return Err("This agent's provider connection needs a model. Send a new one instead.".into()),
                                _ => {}
                            }
                        }
                    }
                    _ => { fields.remove(key); }
                }
            }
            // Declared from least to most: read, ask, edits, full.
            let saved_access: apex_core::Access = serde_json::from_value(before["access"].clone()).unwrap_or_default();
            if serde_json::from_value::<apex_core::Access>(next["access"].clone()).is_ok_and(|access| access as u8 > saved_access as u8) {
                return Err("Raise this agent's access in the agent editor.".into());
            }
            let parsed: apex_core::ParticipantConfig = serde_json::from_value(next.clone())
                .map_err(|err| format!("Invalid agent profile: {err}"))?;
            // Which backend keys exist depends on the resulting kind.
            unknown("backend", &serde_json::to_value(&parsed.backend).map_err(|err| err.to_string())?)?;
            let saved = serde_json::from_value::<apex_core::ParticipantConfig>(before.clone()).ok();
            if saved.as_ref() == Some(&parsed) {
                return Err("Nothing changed. To empty a field, list it in clear.".into());
            }
            if let Err(error) = crate::personal_admin::check_profile_binding(&parsed, profiles) {
                let only_lower = (parsed.access as u8) < saved_access as u8
                    && saved.is_some_and(|saved| saved.backend == parsed.backend);
                return Err(if only_lower { "Change this agent's access in the agent editor.".into() } else { error });
            }
            check_saved_mention(profiles, Some(index), &parsed)?;
            profiles[index] = next;
            Ok(before)
        })
    }

    pub(crate) fn delete_agent_profile(&self, id: &str) -> Result<(serde_json::Value, serde_json::Value), String> {
        self.delete_admin_profile_if(id, None)
    }

    pub(crate) fn delete_admin_profile_if(&self, id: &str, expected: Option<&serde_json::Value>) -> Result<(serde_json::Value, serde_json::Value), String> {
        self.edit_admin_profiles(|profiles| {
            let index = profiles.iter().position(|p| p["id"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(id)))
                .ok_or("Agent no longer exists")?;
            if expected.is_some_and(|v| v != &profiles[index]) {
                return Err("The saved agent changed after this action".into());
            }
            Ok(profiles.remove(index))
        })
    }

    /// App-wide settings, beside the session file. The host reads them as `documents::Settings`.
    pub fn settings(&self) -> Result<Option<serde_json::Value>, String> {
        self.read(&self.root.join("settings.json"))
    }

    pub fn save_settings(&self, settings: &serde_json::Value) -> Result<(), String> {
        self.write(&self.root.join("settings.json"), settings)
    }

    pub fn monitors(&self) -> Result<Option<crate::monitor::MonitorDocument>, String> {
        self.read(&self.root.join("monitor.json"))
    }

    pub fn save_monitors(&self, document: &crate::monitor::MonitorDocument) -> Result<(), String> {
        self.write(&self.root.join("monitor.json"), document)
    }

    /// Personal assistants: their conversations, events, tasks and receipts.
    pub fn personal(&self) -> Result<Option<crate::personal::PersonalDocument>, String> {
        let mut document = crate::personal::PersonalDocument::read_optional(&self.root.join("personal-assistants.json"))
            .map_err(|e| e.to_string())?;
        if let Some(document) = &mut document {
            document.clear_work_views();
            crate::alfred::update::give_back(document);
        }
        Ok(document)
    }

    pub fn save_personal(&self, document: &crate::personal::PersonalDocument) -> Result<(), String> {
        let mut kept = crate::alfred::update::with_kept(document);
        if document.has_work_views() {
            kept.get_or_insert_with(|| document.clone()).clear_work_views();
        }
        kept.as_ref().unwrap_or(document).write_to(&self.root.join("personal-assistants.json")).map_err(|e| e.to_string())
    }

    /// Which remote assistants may run commands on this machine, and where.
    pub fn personal_machine(&self) -> Result<Option<crate::personal_settings::MachineAllows>, String> {
        MachineGrantsDocument::read_optional(&self.root.join("personal-machine.json"))
            .map(|doc| doc.map(|d| d.grants)).map_err(|e| e.to_string())
    }

    pub fn save_personal_machine(&self, allows: &crate::personal_settings::MachineAllows) -> Result<(), String> {
        MachineGrantsDocument { version: 1, grants: allows.clone() }
            .write_to(&self.root.join("personal-machine.json")).map_err(|e| e.to_string())
    }

    /// The folder every saved file lives in.
    pub fn folder(&self) -> &Path {
        &self.root
    }

    /// Waits for the write lock when the room has no manifest entry yet. A
    /// caller that already holds the lock uses `room_held`.
    pub fn room(&self, id: &str) -> Result<Option<SavedRoom>, String> {
        if self.room_deleted(id)? { return Ok(None); }
        let Some(room)=self.room_file(id)? else{return Ok(None)};
        self.settled_room(id, room, RoomEntries::open(self)?.get(id)?)
    }

    /// `room` with its manifest entry, looked up after waiting for any save. A
    /// deletion or a failed first save removes the entry or never adds it, then
    /// removes the file, so a room read before that is gone rather than legacy.
    fn settled_room(&self, id: &str, room: SavedRoom, entry: Option<&serde_json::Value>) -> Result<Option<SavedRoom>, String> {
        if entry.is_none() && !crate::authority_file::plain(&self.root)
            && (matches!(self.room_path(id).try_exists(), Ok(false)) || self.room_deleted(id)?) { return Ok(None); }
        self.apply_room_authority(room, entry).map(Some)
    }

    /// The room file as saved: its permission fields are not to be trusted.
    fn room_file(&self, id: &str) -> Result<Option<SavedRoom>, String> {
        let room = self.read(&self.room_path(id))?;
        #[cfg(test)] {
            let pause = self.after_room_file.lock().unwrap().take();
            if let Some(pause) = pause { pause(); }
        }
        Ok(room)
    }

    /// Test observers that need the completed save, including its manifest,
    /// must not sample the room during file replacement or rollback.
    #[cfg(test)]
    pub(crate) fn after_room_write(&self, id: &str) -> Result<Option<SavedRoom>, String> {
        let _guard = self.writes.lock().unwrap();
        self.room_held(id)
    }

    /// `room` while the caller holds the write lock: no save is in progress,
    /// so a missing manifest entry is final.
    fn room_held(&self, id: &str) -> Result<Option<SavedRoom>, String> {
        if self.room_deleted(id)? { return Ok(None); }
        let Some(room):Option<SavedRoom>=self.read(&self.room_path(id))? else{return Ok(None)};
        self.apply_room_authority(room, self.room_authorities()?.get(id)).map(Some)
    }

    /// Many rooms against one protected manifest read. On macOS each manifest
    /// read is a ledger round trip, so per-room reads made catalogs slow.
    /// Never read through it while holding the write lock: see `RoomEntries`.
    pub(crate) fn room_reader(&self) -> Result<RoomReader<'_>, String> {
        Ok(RoomReader { store: self, authority: RoomEntries::open(self)?, metas: self.chat_metas_held()? })
    }

    /// Restore permission-bearing fields only from the protected manifest.
    /// A catalog request shares one freshly read manifest across its rooms.
    fn apply_room_authority(&self, mut room: SavedRoom, entry: Option<&serde_json::Value>) -> Result<SavedRoom, String> {
        let Some(trusted) = self.trusted_authority(entry)? else { return Ok(room); };
        room.snapshot.kind=trusted.kind;
        room.cwd=trusted.cwd;
        room.snapshot.participants=trusted.participants;
        room.snapshot.options=trusted.options;
        room.snapshot.allowed=trusted.allowed;
        room.snapshot.plan=trusted.plan;
        room.mounts=trusted.mounts;
        Ok(room)
    }

    /// The manifest entry a saved room must have. `None` when its file stands.
    fn trusted_authority(&self, entry: Option<&serde_json::Value>) -> Result<Option<RoomAuthority>, String> {
        // Linux keeps the manifest as a plain file beside the room, so it is no
        // more trusted than the room file itself. A room saved before the
        // manifest existed keeps its own settings there, as it did before.
        if crate::authority_file::plain(&self.root)&&entry.is_none(){return Ok(None);}
        serde_json::from_value(entry.cloned().ok_or(UNVERIFIED_ROOM)?).map(Some).map_err(|e|e.to_string())
    }

    pub(crate) fn room_ids(&self) -> Result<Vec<String>, String> {
        let entries = match std::fs::read_dir(self.root.join("rooms")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(format!("Could not enumerate saved chats: {error}")),
        };
        let mut ids = vec![];
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            if let Some(id) = entry.file_name().to_str().and_then(room_id_from_file) { ids.push(id); }
        }
        ids.sort();
        Ok(ids)
    }

    /// How many threads, open or not, have an agent whose key is filed under `name`.
    pub(crate) fn threads_on_key(&self, name: &str) -> Result<usize, String> {
        // A save writes the room file before the manifest. Use the participants
        // that room() restores, even if the two writes were interrupted.
        let _guard = self.writes.lock().unwrap();
        let mut authorities = self.room_authorities()?;
        let deleted: std::collections::HashSet<_> = self.deleted_threads()?.into_iter().collect();
        let mut found = 0;
        for id in self.room_ids()? {
            if deleted.contains(&id) { continue; }
            let participants = match authorities.remove(&id) {
                Some(entry) => serde_json::from_value::<RoomAuthority>(entry).map_err(|e| e.to_string())?.participants,
                None if crate::authority_file::plain(&self.root) => {
                    let room: SavedRoom = self.read(&self.room_path(&id))?.ok_or("Saved thread disappeared")?;
                    room.snapshot.participants
                }
                None => return Err(UNVERIFIED_ROOM.into()),
            };
            if participants.iter().any(|config| matches!(&config.backend,
                apex_core::Backend::OpenAiCompatible { api_key_env: Some(key), .. } if key.trim() == name
            )) {
                found += 1;
            }
        }
        Ok(found)
    }

    /// Provider processes never resume. Record interrupted deliveries and
    /// pause any unsent drafts before the host accepts commands, including for
    /// unopened rooms.
    pub(crate) fn interrupt_client_messages(&self) -> Result<(), String> {
        for id in self.room_ids()? {
            if self.room_deleted(&id)? { continue; }
            let Some(mut saved): Option<SavedRoom> = self.read(&self.room_path(&id))? else { continue; };
            let mut changed = saved.snapshot.participant_holds
                .interrupt_drains(crate::host::participant_holds::new_pause_id)?;
            for record in saved.snapshot.client_messages.values_mut() {
                if record.state == apex_core::ClientMessageState::Running {
                    record.state = apex_core::ClientMessageState::Interrupted;
                    changed = true;
                }
            }
            if changed {
                let saved = self.apply_room_authority(saved, self.room_authorities()?.get(&id))?;
                self.save_room_preserving_reply_details(&id, &saved)?;
            }
        }
        Ok(())
    }

    pub(crate) fn imported_chat(&self, move_id: &str) -> Result<Option<(String, SavedRoom)>, String> {
        for id in self.room_ids()? {
            let Some(raw): Option<SavedRoom> = self.read(&self.room_path(&id))? else { continue; };
            if raw.snapshot.import_move_id.as_deref() != Some(move_id) { continue; }
            let saved = self.room(&id)?.ok_or("Imported chat disappeared")?;
            if !saved.snapshot.kind.is_chat() { return Err("This move does not belong to a chat room".into()); }
            return Ok(Some((id, saved)));
        }
        Ok(None)
    }
    fn room_authorities(&self)->Result<serde_json::Map<String,serde_json::Value>,String>{
        let path = self.root.join(crate::legacy_import::ROOMS);
        RoomAuthorityDocument::read_optional(&path)
            .map(|doc| doc.unwrap_or_default().0)
            .map_err(|error| error.to_string())
    }

    fn write_room_authorities(&self, entries: serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
        let written = RoomAuthorityDocument(entries).write_to(&self.root.join(crate::legacy_import::ROOMS))
            .map_err(|error| error.to_string());
        self.catalog_changed();
        written
    }

    fn save_room_authority(&self,id:&str,room:&SavedRoom)->Result<(),String>{
        self.save_room_authority_held(id, room, self.room_authorities()?, None)
    }
    fn save_room_authority_held(&self,id:&str,room:&SavedRoom,mut authorities:serde_json::Map<String,serde_json::Value>,assistant_project:Option<crate::personal_workspace::ProjectRef>)->Result<(),String>{
        // Usage, messages and file changes do not change permissions. Avoid
        // rewriting the entire protected ledger on every streamed checkpoint.
        let Some(manifest) = Self::changed_room_authority(id, room, &authorities, assistant_project)? else { return Ok(()); };
        authorities.insert(id.into(),manifest);
        self.write_room_authorities(authorities)
    }

    /// The manifest entry saving `room` would write, or `None` when it already
    /// says so. Refuses a change that is not allowed.
    fn changed_room_authority(id:&str,room:&SavedRoom,authorities:&serde_json::Map<String,serde_json::Value>,assistant_project:Option<crate::personal_workspace::ProjectRef>)->Result<Option<serde_json::Value>,String>{
        if let Some(existing) = authorities.get(id) {
            let previous_kind: apex_core::RoomKind = existing.get("kind").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            if previous_kind.is_chat() && !room.snapshot.kind.is_chat() {
                return Err("A talk-only chat room cannot be converted into a Work thread in place.".into());
            }
        }
        // A room restored from legacy data keeps saying so after later saves.
        let legacy=authorities.get(id).and_then(|entry|entry.get("legacy")).and_then(|marker|serde_json::from_value(marker.clone()).ok());
        let manifest=RoomAuthority{assistant_project,kind:room.snapshot.kind,cwd:room.cwd.clone(),participants:room.snapshot.participants.clone(),options:room.snapshot.options.clone(),allowed:room.snapshot.allowed.clone(),plan:room.snapshot.plan,mounts:room.mounts.clone(),legacy};
        let manifest = serde_json::to_value(manifest).map_err(|e|e.to_string())?;
        Ok((authorities.get(id) != Some(&manifest)).then_some(manifest))
    }

    /// A room's import label comes only from its protected authority manifest.
    pub(crate) fn room_legacy(&self, id: &str) -> Result<Option<crate::legacy_import::LegacyMarker>, String> {
        let Some(entry) = self.room_authorities()?.remove(id) else { return Ok(None); };
        let authority: RoomAuthority = serde_json::from_value(entry).map_err(|e| e.to_string())?;
        Ok(authority.legacy)
    }

    /// The ids that already have a protected manifest, with any legacy marker.
    pub(crate) fn room_authority_marks(&self) -> Result<std::collections::BTreeMap<String, Option<crate::legacy_import::LegacyMarker>>, String> {
        Ok(self.room_authorities()?.into_iter().map(|(id, entry)| {
            let marker = entry.get("legacy").and_then(|marker| serde_json::from_value(marker.clone()).ok());
            (id, marker)
        }).collect())
    }

    /// Create manifests for legacy rooms in one compare-and-swap. Rooms are
    /// deduplicated by id: one with a legacy-restored manifest was imported
    /// before, and one with any other manifest keeps it.
    pub(crate) fn import_legacy_room_authorities(&self, rooms: Vec<LegacyRoom>, marker: &crate::legacy_import::LegacyMarker) -> Result<LegacyRoomOutcome, String> {
        let _guard = self.writes.lock().unwrap();
        let mut authorities = self.room_authorities()?;
        let mut outcome = LegacyRoomOutcome { imported: vec![], already: vec![], skipped: vec![], skipped_participants: vec![] };
        for room in rooms {
            outcome.skipped_participants.extend(room.omitted_commands.iter().map(|p| format!("participant:{}/{}", room.id, p.id)));
            match authorities.get(&room.id) {
                Some(entry) if entry.get("legacy").is_some_and(|m| !m.is_null()) => outcome.already.push(room.id),
                Some(_) => outcome.skipped.push(room.id),
                None => {
                    let mut legacy = marker.clone();
                    legacy.original_id = Some(room.id.clone());
                    let manifest = RoomAuthority { legacy: Some(legacy), ..room.authority };
                    authorities.insert(room.id.clone(), serde_json::to_value(manifest).map_err(|e| e.to_string())?);
                    outcome.imported.push(room.id);
                }
            }
        }
        if outcome.imported.is_empty() { return Ok(outcome); }
        RoomAuthorityDocument(authorities).write_checked(&self.root.join(crate::legacy_import::ROOMS), |bytes| {
            if bytes.len() > crate::legacy_import::DOCUMENT_BUDGET {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
                    "Importing these rooms would exceed the protected document limit. Nothing was written."));
            }
            Ok(())
        }).map_err(|error| error.to_string())?;
        self.catalog_changed();
        Ok(outcome)
    }

    /// A worktree cannot be removed while any saved chat still points at it.
    pub fn checkout_in_use(&self, target: &Path) -> Result<bool, String> {
        let target = target.canonicalize().unwrap_or_else(|_| target.to_path_buf());
        let entries = match std::fs::read_dir(self.root.join("rooms")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.to_string()),
        };
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if path.extension().is_none_or(|ext| ext != "json") || stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_hexdigit()) { continue; }
            let Some(saved): Option<SavedRoom> = self.read(&path)? else { continue; };
            if saved.cwd.as_ref().is_some_and(|cwd| Path::new(cwd).canonicalize().unwrap_or_else(|_| PathBuf::from(cwd)).starts_with(&target)) { return Ok(true); }
        }
        Ok(false)
    }

    pub fn save_room(&self, id: &str, room: &SavedRoom) -> Result<(), String> {
        self.save_room_with_chat_project(id, room, None)
    }

    /// Save a room-state change without touching reply details when its
    /// existing transcript was already empty. A shortened transcript still
    /// prunes reply details beyond its new end.
    pub(crate) fn save_room_preserving_reply_details(&self, id: &str, room: &SavedRoom) -> Result<(), String> {
        self.save_room_inner(id, room, None, true, None)
    }

    /// Create an admin chat's scope in the same protected manifest transaction
    /// as its kind/permissions. Ordinary saves preserve that scope; explicit
    /// imports and forks write a fresh manifest without inheriting it.
    pub(crate) fn save_room_with_chat_project(&self, id: &str, room: &SavedRoom, project: Option<crate::personal_workspace::ProjectRef>) -> Result<(), String> {
        self.save_room_inner(id, room, project, false, None)
    }

    /// Persist a new room together with initial `ChatRoomMeta` (such as a sub-thread
    /// `parent_id` and idempotency digest) under the store write lock. Writes the
    /// metadata first and rolls it back if saving the room file or authority fails,
    /// so a crash or error can never expose an unlinked room in `chat_list()`.
    pub(crate) fn save_room_with_initial_meta(
        &self,
        id: &str,
        room: &SavedRoom,
        project: Option<crate::personal_workspace::ProjectRef>,
        initial_meta: Option<ChatRoomMeta>,
    ) -> Result<(), String> {
        self.save_room_inner(id, room, project, false, initial_meta)
    }

    fn save_room_inner(&self, id: &str, room: &SavedRoom, project: Option<crate::personal_workspace::ProjectRef>, preserve_reply_details: bool, initial_meta: Option<ChatRoomMeta>) -> Result<(), String> {
        if project.is_some() && (!room.snapshot.kind.is_chat() || room.cwd.is_some()) {
            return Err("Only a talk-only chat can have an administrative project.".into());
        }
        let _guard = self.writes.lock().unwrap();
        self.require_room_not_deleted(id)?;
        // Invariant: the manifest never claims permissions the saved room didn't get.
        // `room()` takes permission fields from the manifest and the transcript from
        // the room file, so the room file goes first (a newer file under an older
        // manifest is safe). If the manifest write then fails, the previous room file
        // bytes are put back so a failed save leaves both files as they were.
        let room_path = self.room_path(id);
        // Taken out until this save succeeds, so after a failed one the file is
        // read again. So is a file that is not the one counted.
        let counted = self.saved_counts.lock().unwrap().remove(id)
            .filter(|counted| crate::search::cache::key(&room_path).ok() == Some(counted.file))
            .map(|counted| counted.messages);
        // The old file is read only when its count is unknown, or below when
        // the manifest is about to change and it may have to be put back.
        let mut before = match counted {
            Some(_) => None,
            None => self.read_room_bytes(&room_path)?,
        };
        let existed = counted.is_some() || before.is_some();
        let meta_path = self.root.join("chat-meta-v1.json");
        let meta_before = if initial_meta.is_some() {
            match std::fs::read(&meta_path) {
                Ok(bytes) => Some(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
                Err(e) => return Err(format!("Could not read saved metadata: {e}")),
            }
        } else {
            None
        };
        let restore_meta = |meta_before: &Option<Option<Vec<u8>>>| -> Result<(), String> {
            match meta_before {
                Some(Some(bytes)) => self.write_bytes_held(&meta_path, bytes),
                Some(None) => match std::fs::remove_file(&meta_path) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                },
                None => Ok(()),
            }
        };
        // One fresh broker read for this transaction, shared by validation and
        // the eventual permission update. Never cache authority across saves.
        let authorities = self.room_authorities()?;
        let assistant_project = if existed {
            if project.is_some() { return Err("An existing chat cannot be assigned a new administrative project.".into()); }
            authorities.get(id).and_then(|entry| entry.get("assistant_project")).cloned()
                .map(serde_json::from_value).transpose().map_err(|e| format!("Invalid room project: {e}"))?.flatten()
        } else { project };
        let previous = match (counted, &before) {
            // An unverified room is refused, whether or not it was read.
            (Some(messages), _) => self.trusted_authority(authorities.get(id)).map(|_| messages)?,
            (None, Some(bytes)) => {
                let saved = serde_json::from_slice(bytes).map_err(|e| format!("Could not read saved data: {e}"))?;
                self.apply_room_authority(saved, authorities.get(id))?.snapshot.transcript.len()
            }
            (None, None) => 0,
        };
        // Decided before anything is written: a refused change writes nothing,
        // and only a change needs the old file kept to put back.
        let manifest = Self::changed_room_authority(id, room, &authorities, assistant_project)?;
        if manifest.is_some() && counted.is_some() {
            before = self.read_room_bytes(&room_path)?;
        }
        if let Some(mut meta) = initial_meta {
            #[cfg(test)]
            if self.fail_meta_save.swap(false, std::sync::atomic::Ordering::SeqCst) {
                return Err("Injected metadata save failure.".into());
            }
            let mut metas = self.chat_metas_held()?;
            if meta.metadata_revision == 0 {
                meta.metadata_revision = 1;
            }
            metas.insert(id.into(), meta);
            self.write_held(&meta_path, &metas)?;
        }
        #[cfg(test)]
        if self.fail_room_save.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let _ = restore_meta(&meta_before);
            return Err("Injected room save failure.".into());
        }
        // Compact: every version reads it, and it is rewritten on each event.
        let written = serde_json::to_vec(room).map_err(|e| e.to_string())
            .and_then(|bytes| self.write_bytes_held(&room_path, &bytes));
        if let Err(why) = written {
            let _ = restore_meta(&meta_before);
            return Err(why);
        }
        // Identified at once, so a later replacement is not counted as this save.
        let file = crate::search::cache::key(&room_path).ok().filter(|file| file.identifies());
        #[cfg(test)]
        if let Some(pause) = self.before_manifest.lock().unwrap().take() { pause(); }
        let authorized = match manifest {
            Some(manifest) => {
                let mut authorities = authorities;
                authorities.insert(id.into(), manifest);
                self.write_room_authorities(authorities)
            }
            None => Ok(()),
        };
        if let Err(why) = authorized {
            let restored = match &before {
                Some(bytes) => self.write_bytes_held(&room_path, bytes),
                None => std::fs::remove_file(&room_path).map_err(|e| e.to_string()),
            };
            let _ = restore_meta(&meta_before);
            return Err(match restored {
                Ok(()) => why,
                Err(undo) => format!("{why} (and the previous chat file could not be restored: {undo})"),
            });
        }
        let upto = room.snapshot.transcript.len();
        if upto < previous || (upto == 0 && (!preserve_reply_details || !existed)) {
            self.prune_answers_held(id, upto)?;
            // Steps are extra: a damaged steps file never stops the thread saving.
            if let Err(why) = self.copy_steps_held(id, id, upto) { eprintln!("[apex-deck] could not prune saved steps for {id}: {why}"); }
        }
        if let Some(file) = file {
            self.saved_counts.lock().unwrap().insert(id.into(), SavedCount { file, messages: upto });
        }
        Ok(())
    }

    fn read_room_bytes(&self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        #[cfg(test)]
        self.room_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        read_optional_bytes(path)
    }

    /// Artifacts opened from a thread's replies. The frontend owns their shape (src/artifacts.ts).
    pub fn artifacts(&self, id: &str) -> Result<Option<serde_json::Value>, String> {
        self.read(&self.artifacts_path(id))
    }

    pub fn save_artifacts(&self, id: &str, artifacts: &serde_json::Value) -> Result<(), String> {
        self.write(&self.artifacts_path(id), artifacts)
    }

    /// A thread's artifacts with the revision of the exact bytes they were read from.
    pub fn artifacts_snapshot(&self, id: &str) -> Result<ArtifactsSnapshot, String> {
        ArtifactsSnapshot::from_bytes(read_optional_bytes(&self.artifacts_path(id))?)
    }

    /// Save a thread's artifacts only when `expected` is still the revision on
    /// disk, checked and written under the write lock. A stale save changes
    /// nothing and returns what is saved now. Unconditional (legacy) saves
    /// change the bytes, so they are detected here too. A file that can't be
    /// read is never written over.
    pub fn save_artifacts_if(&self, id: &str, artifacts: &serde_json::Value, expected: &str) -> Result<ArtifactsSave, String> {
        let _guard = self.writes.lock().unwrap();
        let path = self.artifacts_path(id);
        let current = ArtifactsSnapshot::from_bytes(read_optional_bytes(&path)?)?;
        if current.revision != expected {
            return Ok(ArtifactsSave { status: ArtifactsSaveStatus::Conflict, snapshot: current });
        }
        let bytes = serde_json::to_vec_pretty(artifacts).map_err(|e| e.to_string())?;
        self.write_bytes_held(&path, &bytes)?;
        Ok(ArtifactsSave { status: ArtifactsSaveStatus::Saved, snapshot: ArtifactsSnapshot { revision: artifacts_revision(Some(&bytes)), file: Some(artifacts.clone()) } })
    }

    /// The settings people chose on a thread's cards. None when there are none.
    pub fn answers(&self, id: &str) -> Result<Option<AnswersFile>, String> {
        self.read(&self.answers_path(id))
    }

    /// Save one card's settings when `revision` is still its saved revision,
    /// or nothing is saved under `key` yet. Otherwise nothing changes and the
    /// newer entry comes back. A file that can't be read is never written over.
    pub fn save_answer(&self, id: &str, key: &str, fingerprint: &str, inputs: serde_json::Map<String, serde_json::Value>, revision: u64, at: u64) -> Result<AnswerSave, String> {
        let _guard = self.writes.lock().unwrap();
        if let Some(room) = self.room_held(id)? {
            let seq = key.split_once(':').and_then(|(seq, _)| seq.parse::<usize>().ok());
            if seq.is_none_or(|seq| seq >= room.snapshot.transcript.len()) {
                return Err("This card's message no longer exists, so its settings weren't saved.".into());
            }
        }
        let path = self.answers_path(id);
        let mut file: AnswersFile = self.read(&path)?.unwrap_or(AnswersFile { version: 1, cards: Default::default() });
        let next = match file.cards.get(key) {
            Some(current) if current.revision != revision => return Ok(AnswerSave::Conflict(current.clone())),
            Some(current) => current.revision + 1,
            None if file.cards.len() >= MAX_SAVED_CARDS => return Err("This thread keeps settings for too many cards.".into()),
            None => 1,
        };
        let entry = AnswerEntry { fingerprint: fingerprint.to_string(), inputs, revision: next, at };
        file.cards.insert(key.to_string(), entry.clone());
        self.write_held(&path, &file)?;
        Ok(AnswerSave::Saved(entry))
    }

    fn prune_answers_held(&self, id: &str, upto: usize) -> Result<(), String> {
        let Some(mut file) = self.answers(id)? else { return Ok(()); };
        file.cards.retain(|key, _| key.split_once(':').and_then(|(seq, _)| seq.parse::<usize>().ok()).is_some_and(|seq| seq < upto));
        let path = self.answers_path(id);
        if file.cards.is_empty() {
            std::fs::remove_file(path).map_err(|error| error.to_string())
        } else { self.write_held(&path, &file) }
    }

    /// Where each reply's saved steps are. None when the thread has none.
    pub fn steps_index(&self, id: &str) -> Result<Option<StepsIndex>, String> {
        self.read(&self.steps_index_path(id))
    }

    /// The steps saved for the reply at `seq`, if any.
    pub fn steps(&self, id: &str, seq: usize) -> Result<Option<ReplySteps>, String> {
        let Some(index) = self.steps_index(id)? else { return Ok(None); };
        let Some(entry) = index.replies.get(&seq) else { return Ok(None); };
        let record: ReplySteps = serde_json::from_slice(&self.steps_line(id, entry)?).map_err(|e| format!("Could not read saved steps: {e}"))?;
        if record.seq != seq { return Err("Could not read saved steps: the steps file and its index disagree".into()); }
        Ok(Some(record))
    }

    /// Terminal turns without a transcript reply, keyed by participant id.
    pub fn live_progress(&self, id: &str) -> Result<std::collections::BTreeMap<String, ReplySteps>, String> {
        Ok(self.read(&self.live_progress_path(id))?.unwrap_or_default())
    }

    pub fn save_live_progress(&self, id: &str, record: &ReplySteps) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let path = self.live_progress_path(id);
        let mut records: std::collections::BTreeMap<String, ReplySteps> = self.read(&path)?.unwrap_or_default();
        let mut record = record.clone();
        record.fit();
        records.insert(record.by.to_string(), record);
        self.write_held(&path, &records)
    }

    /// Clear one participant's terminal progress, or all progress when `by` is absent.
    pub fn clear_live_progress(&self, id: &str, by: Option<&str>) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let path = self.live_progress_path(id);
        let mut records: std::collections::BTreeMap<String, ReplySteps> = self.read(&path)?.unwrap_or_default();
        if let Some(by) = by { records.remove(by); } else { records.clear(); }
        if records.is_empty() {
            match std::fs::remove_file(path) { Ok(()) => {}, Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}, Err(error) => return Err(error.to_string()) }
            Ok(())
        } else { self.write_held(&path, &records) }
    }

    fn steps_line(&self, id: &str, entry: &StepsIndexEntry) -> Result<Vec<u8>, String> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(self.steps_path(id)).map_err(|e| format!("Could not read saved steps: {e}"))?;
        let mut bytes = vec![0; entry.len as usize];
        file.seek(SeekFrom::Start(entry.offset)).and_then(|_| file.read_exact(&mut bytes)).map_err(|e| format!("Could not read saved steps: {e}"))?;
        Ok(bytes)
    }

    /// Append one reply's steps, then point the index at them. A reply
    /// saved again at the same seq replaces the earlier record. An index
    /// that can't be read is never written over.
    pub fn save_steps(&self, id: &str, record: &ReplySteps) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let (mut index, index_path) = self.steps_index_held(id)?;
        let (offset, len) = self.append_steps_line_held(id, record)?;
        index.replies.insert(record.seq, steps_entry(record, offset, len));
        self.write_held(&index_path, &index)
    }

    /// Save the steps of a turn that ended without a reply (failed or
    /// stopped), so what went wrong can still be read back. Appended in the
    /// order turns end; `ended_steps(id, n)` reads one back.
    pub fn save_ended_steps(&self, id: &str, record: &ReplySteps) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let (mut index, index_path) = self.steps_index_held(id)?;
        let (offset, len) = self.append_steps_line_held(id, record)?;
        let outcome = record.outcome.unwrap_or(apex_core::work_steps::TurnOutcome::Stopped);
        index.ended.push(EndedStepsEntry { seq: record.seq, outcome, entry: steps_entry(record, offset, len) });
        self.write_held(&index_path, &index)
    }

    /// The nth turn saved by `save_ended_steps`, oldest first.
    pub fn ended_steps(&self, id: &str, n: usize) -> Result<Option<ReplySteps>, String> {
        let Some(index) = self.steps_index(id)? else { return Ok(None); };
        let Some(entry) = index.ended.get(n) else { return Ok(None); };
        let record: ReplySteps = serde_json::from_slice(&self.steps_line(id, &entry.entry)?).map_err(|e| format!("Could not read saved steps: {e}"))?;
        Ok(Some(record))
    }

    fn steps_index_held(&self, id: &str) -> Result<(StepsIndex, PathBuf), String> {
        let index_path = self.steps_index_path(id);
        let index: StepsIndex = self.read(&index_path)?.unwrap_or(StepsIndex { version: 1, replies: Default::default(), ended: Vec::new() });
        Ok((index, index_path))
    }

    /// Append one record to "<hex id>.steps.jsonl"; its offset and length.
    fn append_steps_line_held(&self, id: &str, record: &ReplySteps) -> Result<(u64, u64), String> {
        use std::io::Write;
        let mut line = serde_json::to_vec(record).map_err(|e| e.to_string())?;
        let len = line.len() as u64;
        line.push(b'\n');
        let path = self.steps_path(id);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let offset = (|| -> std::io::Result<u64> {
            let mut options = std::fs::OpenOptions::new();
            options.append(true).create(true);
            #[cfg(unix)] {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&path)?;
            let offset = file.metadata()?.len();
            file.write_all(&line)?;
            file.sync_all()?;
            Ok(offset)
        })().map_err(|e| format!("Could not save steps: {e}"))?;
        Ok((offset, len))
    }

    /// Save `source`'s steps for replies before `upto` as `target`'s,
    /// rewriting both files. With no reply left, both files are removed.
    #[cfg(test)]
    pub(crate) fn fork_room_steps_for_test(&self, source: &str, target: &str, upto: usize) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        self.copy_steps_held(source, target, upto)
    }

    fn copy_steps_held(&self, source: &str, target: &str, upto: usize) -> Result<(), String> {
        let Some(index) = self.steps_index(source)? else { return Ok(()); };
        if source == target && index.replies.keys().all(|seq| *seq < upto) && index.ended.iter().all(|e| e.seq < upto) { return Ok(()); }
        let mut kept = StepsIndex { version: 1, replies: Default::default(), ended: Vec::new() };
        let mut lines = Vec::new();
        for (seq, entry) in index.replies.range(..upto) {
            let line = self.steps_line(source, entry)?;
            kept.replies.insert(*seq, StepsIndexEntry { offset: lines.len() as u64, len: line.len() as u64, ..entry.clone() });
            lines.extend_from_slice(&line);
            lines.push(b'\n');
        }
        for ended in index.ended.iter().filter(|e| e.seq < upto) {
            let line = self.steps_line(source, &ended.entry)?;
            kept.ended.push(EndedStepsEntry { entry: StepsIndexEntry { offset: lines.len() as u64, len: line.len() as u64, ..ended.entry.clone() }, ..ended.clone() });
            lines.extend_from_slice(&line);
            lines.push(b'\n');
        }
        if kept.replies.is_empty() && kept.ended.is_empty() {
            for path in [self.steps_index_path(target), self.steps_path(target)] {
                match std::fs::remove_file(path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("Could not remove saved steps: {e}")),
                }
            }
            return Ok(());
        }
        self.write_bytes_held(&self.steps_path(target), &lines)?;
        self.write_held(&self.steps_index_path(target), &kept)
    }

    /// Reserve a new room id while serializing writes; never overwrite a thread.
    pub fn fork_room(&self, source: &str, target: &str, upto: Option<usize>, cwd: Option<String>) -> Result<(), String> {
        self.fork_room_with_snapshot_transform(source, target, upto, cwd, |_| Ok(()))
    }

    /// Transform a trusted saved fork before reserving its durable snapshot.
    /// Used by the host to copy owned attachments without trusting imported paths.
    pub(crate) fn fork_room_with_snapshot_transform(
        &self, source: &str, target: &str, upto: Option<usize>, cwd: Option<String>,
        transform: impl FnOnce(&mut RoomSnapshot) -> Result<(), String>,
    ) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let saved = self.room_held(source)?.ok_or("send a message before forking this thread")?;
        let path = self.room_path(target);
        let parent = path.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err("Could not save fork: a thread with that id already exists".into());
        }
        let snapshot = saved.snapshot.fork(upto.unwrap_or(saved.snapshot.transcript.len()));
        let mounts = if cwd == saved.cwd {
            saved.mounts.iter().map(|mount| {
                let mut boundary = mount.clone();
                // The fork keeps its current folder even when its history ends before a switch.
                boundary.seq = boundary.seq.min(snapshot.transcript.len());
                boundary.change_count = boundary.change_count.map(|count| count.min(snapshot.changes.len()));
                boundary
            }).collect()
        } else { vec![] };
        let mut fork = SavedRoom { mounts, cwd, snapshot };
        transform(&mut fork.snapshot)?;
        self.save_room_authority(target,&fork)?;
        write_new(&path, &fork).map_err(|e| e.replace("Could not save", "Could not save fork"))?;
        // A fork keeps the thread's artifacts. Copied directly: the write lock is already held.
        match std::fs::copy(self.artifacts_path(source), self.artifacts_path(target)) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not copy the thread's artifacts: {e}")),
        }
        // And the settings chosen on its cards.
        match std::fs::copy(self.answers_path(source), self.answers_path(target)) {
            Ok(_) => { self.prune_answers_held(target, fork.snapshot.transcript.len())?; }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not copy the thread's card settings: {e}")),
        }
        // And the steps behind its replies, which never stop a fork.
        if let Err(why) = self.copy_steps_held(source, target, fork.snapshot.transcript.len()) {
            eprintln!("[apex-deck] could not copy saved steps from {source} to {target}: {why}");
        }
        sync_directory(parent).map_err(|e| e.to_string())
    }

    /// Save a new room `id`. Refuses an id that already has a saved room, or
    /// only its artifacts, card settings or steps: a failed move deletes what it made, and they're not.
    pub fn import_room(&self, id: &str, saved: &SavedRoom) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let path = self.room_path(id);
        let parent = path.parent().unwrap();
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        if self.thread_paths(id)[1..].iter().any(|leftover| std::fs::symlink_metadata(leftover).is_ok()) {
            return Err("a thread with that id already exists".into());
        }
        if std::fs::symlink_metadata(&path).is_ok(){return Err("a thread with that id already exists".into());}
        self.save_room_authority(id,saved)?;
        write_new(&path, saved)?;
        sync_directory(parent).map_err(|e| e.to_string())?;
        // A protected explicit import can move a room back to this host, or
        // retry a failed transfer. Implicit room_create remains fenced.
        self.imported_room_held(id)
    }

    /// Give up on one promote request for good. Under the same write lock as
    /// `promote_chat`, so either the move already happened (its Work room id
    /// is returned) or it never will: the request id is saved as abandoned and
    /// any copy still on its way is refused.
    pub(crate) fn abandon_promote(&self, source: &str, request_id: &str) -> Result<Option<String>, String> {
        let _guard = self.writes.lock().unwrap();
        // A move cut off by a crash is finished or undone first, so Start over
        // never calls a move cancelled while its Work room is on disk.
        let mut metas = self.chat_metas_held()?;
        self.settle_promote_held(&mut metas, source)?;
        let mut chat = metas.remove(source).unwrap_or_default();
        if let Some(to) = chat.promoted_to.clone() {
            return Ok(Some(to));
        }
        if !chat.abandoned_promotes.iter().any(|gone| gone == request_id) {
            // Every one is kept until the chat moves: dropping an old one would let its delayed
            // copy land later with whatever Access it asked for. Once the chat has moved, any
            // other request is refused as "Already moved", so the list is cleared then.
            chat.abandoned_promotes.push(request_id.to_owned());
        }
        metas.insert(source.to_owned(), chat);
        self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        Ok(None)
    }

    /// Write a promoted Work room and point the chat at it under one write
    /// lock: either the Work room exists and the chat links to it, or nothing
    /// changed. Returns the Work room the chat already pointed at when this
    /// replays a move already made with the same request.
    ///
    /// The steps survive a crash between any two of them: the chat first saves
    /// which room it is moving into (`promoting`), then the room's authority
    /// and file are written, then the link replaces the note. Whatever a crash
    /// leaves is settled by `settle_promote_held` before anything reads it.
    pub(crate) fn promote_chat(
        &self,
        source: &str,
        target: &str,
        work: &SavedRoom,
        request_id: Option<&str>,
        title: &str,
    ) -> Result<Option<String>, String> {
        let _guard = self.writes.lock().unwrap();
        let mut metas = self.chat_metas_held()?;
        self.settle_promote_held(&mut metas, source)?;
        let mut chat = metas.remove(source).unwrap_or_default();
        if request_id.is_some_and(|id| chat.abandoned_promotes.iter().any(|gone| gone == id)) {
            return Err("This move was cancelled on the phone. Start it again.".into());
        }
        if let Some(to) = chat.promoted_to.clone() {
            let name = metas
                .get(&to)
                .map(|meta| meta.title.trim().to_owned())
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| to.clone());
            return if to == target && chat.promote_request.as_deref() == request_id {
                Ok(Some(to))
            } else {
                Err(format!("Already moved to {name}"))
            };
        }
        let path = self.room_path(target);
        let parent = path.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        if self.thread_paths(target).iter().any(|leftover| std::fs::symlink_metadata(leftover).is_ok())
            || self.room_authorities()?.contains_key(target)
        {
            return Err("a thread with that id already exists".into());
        }
        // 1. The note: from here on, files under `target` are this move's.
        chat.promoting = Some(PromoteIntent { target: target.to_owned(), request: request_id.map(str::to_owned), title: title.trim().to_owned() });
        metas.insert(source.to_owned(), chat);
        self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        crash_here(PromoteCrash::AfterIntent)?;
        // 2. The room. A failure here undoes it; the note stays if the undo
        //    fails too, and the next settle finishes the job.
        let written = (|| {
            self.save_room_authority(target, work)?;
            crash_here(PromoteCrash::AfterAuthority)?;
            write_new(&path, work)?;
            sync_directory(&parent).map_err(|e| e.to_string())
        })();
        #[cfg(test)]
        if written.as_ref().is_err_and(|why| why.starts_with("test crash")) { return written.map(|_| None); }
        if let Err(why) = written {
            self.undo_promote_held(&mut metas, source, target)?;
            return Err(why);
        }
        crash_here(PromoteCrash::AfterRoom)?;
        // 3. The link, in one write with the Work room's own catalog entry.
        self.link_promote_held(&mut metas, source)?;
        Ok(None)
    }

    /// Finish or undo a move a crash cut off, for one chat. The caller holds
    /// the write lock. A Work room file on disk means the move got that far,
    /// so it is linked; anything less is removed so the move can run again.
    fn settle_promote_held(&self, metas: &mut std::collections::BTreeMap<String, ChatRoomMeta>, source: &str) -> Result<(), String> {
        let Some(intent) = metas.get(source).and_then(|chat| chat.promoting.clone()) else { return Ok(()) };
        // The authority entry is written first and the room file last, so the file alone says it's whole.
        if self.read::<SavedRoom>(&self.room_path(&intent.target))?.is_some() && self.room_authorities()?.contains_key(&intent.target) {
            self.link_promote_held(metas, source)
        } else {
            self.undo_promote_held(metas, source, &intent.target)
        }
    }

    /// Settle every move a crash cut off. Runs when the host opens, before any command.
    pub(crate) fn settle_promotes(&self) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        let mut metas = self.chat_metas_held()?;
        let cut_off: Vec<String> = metas.iter().filter(|(_, chat)| chat.promoting.is_some()).map(|(id, _)| id.clone()).collect();
        for source in cut_off {
            self.settle_promote_held(&mut metas, &source)?;
        }
        Ok(())
    }

    /// Replace a chat's `promoting` note with the link and the Work room's catalog entry.
    fn link_promote_held(&self, metas: &mut std::collections::BTreeMap<String, ChatRoomMeta>, source: &str) -> Result<(), String> {
        let mut chat = metas.remove(source).unwrap_or_default();
        let Some(intent) = chat.promoting.take() else { metas.insert(source.to_owned(), chat); return Ok(()) };
        let profiles = self
            .read::<SavedRoom>(&self.room_path(&intent.target))?
            .map(|room| room.snapshot.import_profiles.iter().map(|(id, profile)| (id.clone(), profile.clone())).collect())
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        chat.promoted_to = Some(intent.target.clone());
        chat.promote_request = intent.request.clone();
        chat.abandoned_promotes.clear();
        chat.updated_at = chat.updated_at.max(now);
        let promoted_titled = !crate::thread_titles::is_placeholder_title(&intent.title);
        let work_meta = ChatRoomMeta {
            title: intent.title.clone(),
            working_phrases: chat.working_phrases.clone(),
            title_managed: promoted_titled && (chat.title_managed || !chat.title_auto),
            title_auto: promoted_titled && !chat.title_managed && chat.title_auto,
            updated_at: now,
            promoted_from: Some(source.to_owned()),
            profiles,
            ..Default::default()
        };
        metas.insert(source.to_owned(), chat);
        metas.insert(intent.target.clone(), work_meta);
        self.write_held(&self.root.join("chat-meta-v1.json"), metas)
    }

    /// Remove what a move wrote under `target` and drop its note, so the same
    /// move, or a different one after Start over, can run again.
    fn undo_promote_held(&self, metas: &mut std::collections::BTreeMap<String, ChatRoomMeta>, source: &str, target: &str) -> Result<(), String> {
        for leftover in self.thread_paths(target) {
            match std::fs::remove_file(&leftover) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Could not undo an unfinished move: {e}")),
            }
        }
        self.forget_authority_held(target)?;
        if let Some(chat) = metas.get_mut(source) { chat.promoting = None; }
        self.write_held(&self.root.join("chat-meta-v1.json"), metas)
    }

    /// Drop one room's authority entry; the caller already holds the write lock.
    fn forget_authority_held(&self, id: &str) -> Result<(), String> {
        let mut authorities = self.room_authorities()?;
        if authorities.remove(id).is_some() {
            self.write_room_authorities(authorities)?;
        }
        Ok(())
    }

    fn promote_roots_path(&self) -> PathBuf {
        self.root.join("promote-roots-v1.json")
    }

    /// The folders this machine allows a phone to turn a chat into a Work
    /// thread inside. Empty when nothing was allowed, or the file is missing.
    pub fn promote_roots(&self) -> Result<PromoteRoots, String> {
        Ok(self.read::<PromoteRoots>(&self.promote_roots_path())?.unwrap_or_default())
    }

    /// Allow one folder, and the folders inside it, for phone promotions.
    /// Adding a folder that is already allowed returns the existing entry.
    pub fn allow_promote_root(&self, folder: &Path) -> Result<PromoteRoot, String> {
        let real = canonical_folder(folder)?;
        let ours = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        if real.starts_with(&ours) {
            return Err("That folder belongs to Deck. Choose a project folder.".into());
        }
        let _guard = self.writes.lock().unwrap();
        let mut roots = self.read::<PromoteRoots>(&self.promote_roots_path())?.unwrap_or_default();
        if let Some(existing) = roots.roots.iter().find(|root| Path::new(&root.path) == real) {
            return Ok(existing.clone());
        }
        let added = PromoteRoot { path: real.to_string_lossy().into_owned(), added_at: now_ms() };
        roots.roots.push(added.clone());
        roots.version = 1;
        self.write_held(&self.promote_roots_path(), &roots)?;
        Ok(added)
    }

    /// Stop allowing one folder. Returns whether it was on the list.
    pub fn remove_promote_root(&self, folder: &Path) -> Result<bool, String> {
        let real = canonical_folder(folder)?;
        let _guard = self.writes.lock().unwrap();
        let mut roots = self.read::<PromoteRoots>(&self.promote_roots_path())?.unwrap_or_default();
        let before = roots.roots.len();
        roots.roots.retain(|root| Path::new(&root.path) != real);
        if roots.roots.len() == before {
            return Ok(false);
        }
        self.write_held(&self.promote_roots_path(), &roots)?;
        Ok(true)
    }

    /// The allowed folder that contains `folder`, if any. This is the whole
    /// authorization behind a phone's "Move to a Work thread": the phone can
    /// pick a folder, but only inside one the machine's own user listed.
    pub fn promote_root_covering(&self, folder: &Path) -> Result<Option<PromoteRoot>, String> {
        let real = canonical_folder(folder)?;
        Ok(self.promote_roots()?.roots.into_iter().find(|root| real.starts_with(Path::new(&root.path))))
    }

    pub fn delete_room(&self, id: &str) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        self.tombstone_room_held(id)?;
        self.saved_counts.lock().unwrap().remove(id);
        let mut authorities=self.room_authorities()?;
        authorities.remove(id);
        self.write_room_authorities(authorities)?;
        let mut metas = self.chat_metas_held()?;
        if metas.remove(id).is_some() {
            self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        }
        for path in self.thread_paths(id) {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Could not delete chat: {e}")),
            }
        }
        Ok(())
    }

    pub(crate) fn chat_metas_held(&self) -> Result< std::collections::BTreeMap<String, ChatRoomMeta>, String> {
        Ok(self.read(&self.root.join("chat-meta-v1.json"))?.unwrap_or_default())
    }

    pub fn chat_meta(&self, id: &str) -> Result<Option<ChatRoomMeta>, String> {
        Ok(self.chat_metas_held()?.remove(id))
    }

    pub fn save_chat_meta(&self, id: &str, meta: &ChatRoomMeta) -> Result<(), String> {
        let _guard = self.writes.lock().unwrap();
        self.require_room_not_deleted(id)?;
        let mut metas = self.chat_metas_held()?;
        metas.insert(id.into(), meta.clone());
        self.write_held(&self.root.join("chat-meta-v1.json"), &metas)
    }

    pub fn update_chat_meta(
        &self,
        id: &str,
        f: impl FnOnce(&mut ChatRoomMeta),
    ) -> Result<ChatRoomMeta, String> {
        self.update_chat_meta_if(id, None, f)
    }

    pub(crate) fn update_chat_meta_if(
        &self, id: &str, expected: Option<u64>, f: impl FnOnce(&mut ChatRoomMeta),
    ) -> Result<ChatRoomMeta, String> {
        self.update_chat_meta_checked(id, expected, None, f)
    }

    /// Conditionally mutate a room's catalog metadata under the store write lock.
    /// Returns `Ok(None)` without bumping `metadata_revision` or writing disk when
    /// the room does not exist or `f` reports no change.
    pub(crate) fn try_update_chat_meta(
        &self,
        id: &str,
        f: impl FnOnce(&mut ChatRoomMeta) -> bool,
    ) -> Result<Option<ChatRoomMeta>, String> {
        let _guard = self.writes.lock().unwrap();
        self.require_room_not_deleted(id)?;
        if self.room_held(id)?.is_none() {
            return Ok(None);
        }
        let mut metas = self.chat_metas_held()?;
        let mut meta = metas.get(id).cloned().unwrap_or_default();
        if !f(&mut meta) {
            return Ok(None);
        }
        meta.metadata_revision = meta
            .metadata_revision
            .checked_add(1)
            .ok_or("Thread metadata revision exhausted.")?;
        metas.insert(id.into(), meta.clone());
        self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        Ok(Some(meta))
    }

    /// Fold pull request notes into their threads in one write. Returns whether
    /// anything changed. `metadata_revision` stays: it guards the person's own
    /// edits (undoing a rename, a delete they are confirming), and GitHub moving
    /// a pull request along is not one of those.
    pub(crate) fn note_thread_pulls(&self, notes: &[crate::thread_pulls::Note]) -> Result<bool, String> {
        if notes.is_empty() {
            return Ok(false);
        }
        let _guard = self.writes.lock().unwrap();
        let deleted = self.deleted_threads()?;
        let mut metas = self.chat_metas_held()?;
        let mut changed = false;
        for note in notes {
            let mut pulls = metas.get(&note.room).map(|meta| meta.pulls.clone()).unwrap_or_default();
            if crate::thread_pulls::fold(&mut pulls, &note.pull)
                && self.room_path(&note.room).is_file()
                && !deleted.contains(&note.room)
            {
                metas.entry(note.room.clone()).or_default().pulls = pulls;
                changed = true;
            }
        }
        if changed {
            self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        }
        Ok(changed)
    }

    /// The pull request each thread shows, where it could still change. Threads
    /// put away in the archive or the trash wait until they are back.
    pub(crate) fn unmerged_pulls(&self) -> Result<Vec<crate::thread_pulls::Note>, String> {
        Ok(self
            .chat_metas_held()?
            .into_iter()
            .filter(|(_, meta)| !meta.archived && meta.trashed_at.is_none())
            .filter_map(|(room, mut meta)| Some(crate::thread_pulls::Note { room, pull: meta.pulls.pop()? }))
            .filter(|note| note.pull.state != Some(crate::thread_pulls::PullState::Merged))
            .collect())
    }

    pub(crate) fn update_chat_meta_checked(
        &self, id: &str, expected: Option<u64>, expected_created_room: Option<&str>, f: impl FnOnce(&mut ChatRoomMeta),
    ) -> Result<ChatRoomMeta, String> {
        self.update_chat_metas_atomic(id, expected, expected_created_room, f, Vec::new())
            .map(|(meta, _)| meta)
    }

    /// Atomically update a primary room's metadata together with zero or more
    /// dependent child rooms in a single `chat-meta-v1.json` write under the
    /// store write lock. Returns the updated primary metadata and the list of
    /// child IDs whose metadata actually changed. If the disk write fails, no
    /// room's persisted metadata is modified.
    pub(crate) fn update_chat_metas_atomic(
        &self,
        id: &str,
        expected: Option<u64>,
        expected_created_room: Option<&str>,
        mutate_primary: impl FnOnce(&mut ChatRoomMeta),
        child_updates: Vec<(String, Box<dyn FnOnce(&mut ChatRoomMeta) -> bool>)>,
    ) -> Result<(ChatRoomMeta, Vec<String>), String> {
        let _guard = self.writes.lock().unwrap();
        self.require_room_not_deleted(id)?;
        let deleted: std::collections::BTreeSet<String> = self.deleted_threads()?.into_iter().collect();
        let mut metas = self.chat_metas_held()?;
        let mut meta = metas.remove(id).unwrap_or_default();
        if expected.is_some_and(|revision| revision != meta.metadata_revision) {
            return Err("Thread changed after this action".into());
        }
        if let Some(signature) = expected_created_room {
            let saved = self.room_held(id)?.ok_or("Thread unavailable.")?;
            let session = self.session()?.unwrap_or_default();
            let pinned = session["panes"].as_array().into_iter().flatten().any(|p| p["id"] == id
                && p["kind"] == "chat" && p["pinned"] == true && p["hostId"].as_str().is_none_or(|h| h == "local"));
            if pinned || !saved.snapshot.transcript.is_empty() || !saved.mounts.is_empty()
                || created_room_signature(saved.cwd.as_deref(), &saved.snapshot, &meta)? != signature {
                return Err("This thread has been used or changed since it was created.".into());
            }
        }
        mutate_primary(&mut meta);
        meta.metadata_revision = meta
            .metadata_revision
            .checked_add(1)
            .ok_or("Thread metadata revision exhausted.")?;
        metas.insert(id.into(), meta.clone());

        let mut applied_children = Vec::new();
        for (child_id, mutate_child) in child_updates {
            if deleted.contains(&child_id) || self.room_held(&child_id)?.is_none() {
                continue;
            }
            let mut cm = metas.get(&child_id).cloned().unwrap_or_default();
            if !mutate_child(&mut cm) {
                continue;
            }
            cm.metadata_revision = cm
                .metadata_revision
                .checked_add(1)
                .ok_or("Thread metadata revision exhausted.")?;
            metas.insert(child_id.clone(), cm);
            applied_children.push(child_id);
        }

        #[cfg(test)]
        if self.fail_meta_save.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err("Injected metadata save failure.".into());
        }
        self.write_held(&self.root.join("chat-meta-v1.json"), &metas)?;
        Ok((meta, applied_children))
    }

    /// Every authority-validated saved chat or Work room. Catalog metadata is optional.
    pub fn chat_list(&self) -> Result<Vec<ChatListEntry>, String> {
        let metas = self.chat_metas_held()?;
        let deleted = self.deleted_threads()?;
        let authorities = self.room_authorities()?;
        let mut candidate_ids: std::collections::BTreeSet<String> = metas.keys().cloned().collect();
        for (id, entry) in &authorities {
            let kind: apex_core::RoomKind = entry
                .get("kind")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            if kind.is_chat() {
                candidate_ids.insert(id.clone());
            }
        }
        if let Ok(entries) = std::fs::read_dir(self.root.join("rooms")) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if let Some(id) = room_id_from_file(name) {
                        candidate_ids.insert(id);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for id in candidate_ids {
            if deleted.contains(&id) { continue; }
            let meta = metas.get(&id).cloned();
            let saved = match self.read(&self.room_path(&id)) {
                Ok(Some(saved)) => saved,
                Ok(None) | Err(_) => continue,
            };
            let saved = match self.apply_room_authority(saved, authorities.get(&id)) {
                Ok(saved) => saved,
                Err(_) => continue,
            };
            let meta = meta.unwrap_or_default();
            let last_msg_at = saved
                .snapshot
                .transcript
                .iter()
                .filter_map(|m| m.at)
                .max()
                .unwrap_or(0);
            let updated_at = meta.updated_at.max(last_msg_at);
            let execution = self.assistant_tasks.as_ref().and_then(|tasks| {
                tasks.for_execution_room(&id, saved.cwd.as_deref(), |task| {
                    (task.owner.cwd.clone(), task.new_thread_title(), CatalogTask::from_task(task))
                })
            });
            let project_cwd = execution.as_ref().map(|(root, _, _)| root.clone())
                .or_else(|| saved.mounts.first().map(|m| m.from.clone())).or_else(|| saved.cwd.clone());
            let chosen_title = execution.as_ref().and_then(|(_, title, _)| title.as_ref())
                .filter(|_| meta.can_name_task_thread());
            let title_explicit = chosen_title.is_some() || ((meta.title_managed || meta.title_auto) && !meta.title.trim().is_empty());
            let title = if let Some(title) = chosen_title {
                title.clone()
            } else if meta.title.trim().is_empty() {
                "New chat".to_string()
            } else {
                meta.title
            };
            let folder_name = execution.as_ref().map(|(root, _, _)| root.as_str()).or(saved.cwd.as_deref())
                .and_then(|p| Path::new(p).file_name())
                .and_then(|n| n.to_str())
                .map(str::to_owned);
            let mut profiles = meta.profiles;
            profiles.extend(saved.snapshot.import_profiles);
            profiles.retain(|alias, _| saved.snapshot.participants.iter().any(|bot| bot.id.as_str() == alias));
            let participants = saved
                .snapshot
                .participants
                .into_iter()
                .map(|mut p| {
                    if let apex_core::Backend::OpenAiCompatible { ref mut api_key_env, .. } = p.backend {
                        *api_key_env = None;
                    }
                    p
                })
                .collect();
            let cwd_available = saved.cwd.as_deref().and_then(|cwd| {
                match std::fs::metadata(cwd) {
                    Ok(meta) => Some(meta.is_dir()),
                    Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Some(false),
                    Err(_) => None,
                }
            });
            let parent_id = crate::sub_threads::clean_parent_id(&id, meta.parent_id.as_deref());
            out.push(ChatListEntry {
                metadata_revision: meta.metadata_revision,
                title_explicit,
                working_phrases: meta.working_phrases,
                archive_explicit: meta.archive_managed,
                id,
                kind: saved.snapshot.kind,
                title,
                participants,
                updated_at,
                archived: meta.archived,
                trashed_at: meta.trashed_at,
                project_cwd,
                assistant_task: execution.map(|(_, _, task)| task),
                cwd: saved.cwd,
                cwd_available,
                folder_name,
                promoted_from: meta.promoted_from,
                promoted_to: meta.promoted_to,
                moved_to: meta.moved_to,
                profiles,
                branch_origin_seq: parent_id.as_ref().and(meta.branch_origin_seq),
                sub_thread_started_at: parent_id.as_ref().and(saved.snapshot.sub_thread_seed.as_ref()).map(|seed| seed.created_at),
                parent_id,
                pr: meta.pulls.last().cloned(),
            });
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }
}

/// A pre-provenance room file, mapped to the manifest an import would create.
pub(crate) struct LegacyRoom {
    pub id: String,
    authority: RoomAuthority,
    pub omitted_commands: Vec<apex_core::ParticipantConfig>,
}

/// Room ids by what an import did with them.
pub(crate) struct LegacyRoomOutcome {
    pub imported: Vec<String>,
    /// Restored from legacy data by an earlier import; left as it is.
    pub already: Vec<String>,
    /// Already had a protected manifest of its own; left as it is.
    pub skipped: Vec<String>,
    pub skipped_participants: Vec<String>,
}

/// The folder switches that lead to `cwd`, walking back from it. A mount that
/// does not continue that chain could only have come from an edited file, so it
/// and everything before it is dropped: the missing-folder fallback picks from them.
pub(crate) fn own_lineage(cwd: Option<&str>, mounts: &[MountBoundary]) -> Vec<MountBoundary> {
    let Some(mut expected) = cwd.map(str::to_owned) else { return vec![] };
    let mut kept = vec![];
    for mount in mounts.iter().rev() {
        if mount.to != expected { break; }
        expected = mount.from.clone();
        kept.push(mount.clone());
    }
    kept.reverse();
    kept
}

/// Map one legacy room file: its folder, bots, options and plan switch are
/// kept; automatic access is reset, remembered permissions are left ungranted
/// and outside mounts dropped. Custom commands stay in the original snapshot:
/// arbitrary executables cannot be constrained by a participant's Ask setting.
/// Returns the room and how many permissions and mounts were left out.
pub(crate) fn plan_legacy_room(id: &str, bytes: &[u8]) -> Result<(LegacyRoom, usize, usize), String> {
    let mut saved: SavedRoom = serde_json::from_slice(bytes).map_err(|e| format!("The saved room could not be read: {e}"))?;
    let mounts = own_lineage(saved.cwd.as_deref(), &saved.mounts);
    let dropped = saved.mounts.len() - mounts.len();
    let allowed = saved.snapshot.allowed.len();
    let mut omitted_commands = vec![];
    saved.snapshot.participants.retain_mut(|participant| {
        if matches!(participant.backend, apex_core::Backend::Cli { .. }) {
            omitted_commands.push(participant.clone());
            return false;
        }
        if matches!(participant.access, apex_core::Access::Full | apex_core::Access::Edits) {
            participant.access = apex_core::Access::Ask;
        }
        true
    });
    let authority = RoomAuthority { assistant_project: None, kind: apex_core::RoomKind::Work, cwd: saved.cwd, participants: saved.snapshot.participants, options: saved.snapshot.options, allowed: vec![], plan: saved.snapshot.plan, mounts, legacy: None };
    Ok((LegacyRoom { id: id.into(), authority, omitted_commands }, allowed, dropped))
}

/// A saved room with no manifest entry: its own fields can't be trusted.
pub(crate) const UNVERIFIED_ROOM: &str = "This legacy room has no verified authority manifest. It requires explicit reauthorization; its original file was preserved.";

/// The room manifest as read once. A room is saved file first, manifest second,
/// so a room with no entry may still be on its way: the first one waits for any
/// save in progress and reads the manifest once more, for every later one too.
/// The wait takes the write lock, so a caller holding it must not use this.
struct RoomEntries<'a> {
    store: &'a Store,
    read: serde_json::Map<String, serde_json::Value>,
    reread: std::sync::OnceLock<Result<serde_json::Map<String, serde_json::Value>, String>>,
}

impl<'a> RoomEntries<'a> {
    fn open(store: &'a Store) -> Result<Self, String> {
        Ok(Self { store, read: store.room_authorities()?, reread: Default::default() })
    }

    /// `None` when the manifest has no entry for `id` and no save was adding one.
    fn get(&self, id: &str) -> Result<Option<&serde_json::Value>, String> {
        if let Some(entry) = self.read.get(id) { return Ok(Some(entry)); }
        // A plain (Linux) store accepts a room with no entry, so nothing to wait for.
        if crate::authority_file::plain(&self.store.root) { return Ok(None); }
        let reread = self.reread.get_or_init(|| {
            let _guard = self.store.writes.lock().unwrap();
            self.store.room_authorities()
        });
        Ok(reread.as_ref().map_err(Clone::clone)?.get(id))
    }
}

/// One consistent read of the room manifest and chat metadata.
pub(crate) struct RoomReader<'a> {
    store: &'a Store,
    authority: RoomEntries<'a>,
    metas: std::collections::BTreeMap<String, ChatRoomMeta>,
}

impl RoomReader<'_> {
    pub(crate) fn assistant_project(&self, id: &str) -> Result<Option<crate::personal_workspace::ProjectRef>, String> {
        self.authority.get(id)?.and_then(|entry| entry.get("assistant_project")).cloned()
            .map(serde_json::from_value).transpose().map_err(|e| format!("Invalid room project: {e}")).map(Option::flatten)
    }

    /// Same result as `Store::room`, without rereading the manifest for each room.
    pub(crate) fn room(&self, id: &str) -> Result<Option<SavedRoom>, String> {
        let Some(room) = self.store.room_file(id)? else { return Ok(None) };
        self.store.settled_room(id, room, self.authority.get(id)?)
    }

    pub(crate) fn meta(&self, id: &str) -> Option<&ChatRoomMeta> { self.metas.get(id) }

    pub(crate) fn has_room_record(&self, id: &str) -> Result<bool, String> {
        Ok(self.meta(id).is_some() || self.authority.get(id)?.is_some())
    }

    pub(crate) fn worker_roster(&self, id: &str) -> Result<(String, Vec<apex_core::ParticipantConfig>), String> {
        let entry = self.authority.get(id)?.ok_or(UNVERIFIED_ROOM)?;
        let trusted: RoomAuthority = serde_json::from_value(entry.clone()).map_err(|e| e.to_string())?;
        if trusted.legacy.is_some() || trusted.kind.is_chat() || !trusted.mounts.is_empty() || !self.file(id).is_file() {
            return Err(UNVERIFIED_ROOM.into());
        }
        Ok((trusted.cwd.ok_or(UNVERIFIED_ROOM)?, trusted.participants))
    }

    /// The room file alone, for a caller that keeps it and applies `settled` on each use.
    pub(crate) fn file_room(&self, id: &str) -> Result<Option<SavedRoom>, String> { self.store.room_file(id) }

    /// `room` as this read's manifest has it, as `room` would return it.
    pub(crate) fn settled(&self, id: &str, room: SavedRoom) -> Result<Option<SavedRoom>, String> {
        self.store.settled_room(id, room, self.authority.get(id)?)
    }

    /// The saved thread file for `id`, for a reader that keeps its own cache.
    pub(crate) fn file(&self, id: &str) -> PathBuf { self.store.room_path(id) }

    /// Every id this read knows of: saved thread files plus catalog entries.
    pub(crate) fn ids(&self) -> Result<Vec<String>, String> {
        let mut ids: std::collections::BTreeSet<String> = self.store.room_ids()?.into_iter().collect();
        ids.extend(self.metas.keys().cloned());
        Ok(ids.into_iter().collect())
    }

    /// Where `id` lives and who is in it, from the protected manifest.
    /// `Ok(None)` on a plain (Linux) store with no entry: the file's own
    /// fields stand, as in `apply_room_authority`. `Err` when a protected
    /// store has no entry: a legacy room that was never reauthorized, or one
    /// just deleted, which must not be `None` and hand the file its own fields.
    pub(crate) fn place(&self, id: &str) -> Result<Option<RoomPlace>, String> {
        let Some(entry) = self.authority.get(id)? else {
            if crate::authority_file::plain(&self.store.root) { return Ok(None); }
            return Err("This legacy room has no verified authority manifest.".into());
        };
        let trusted: RoomAuthority = serde_json::from_value(entry.clone()).map_err(|e| e.to_string())?;
        Ok(Some(RoomPlace {
            chat: trusted.kind.is_chat(),
            project_cwd: trusted.mounts.first().map(|m| m.from.clone()).or_else(|| trusted.cwd.clone()),
            cwd: trusted.cwd,
            names: trusted.participants.into_iter().map(|p| (p.id.0, p.display_name)).collect(),
        }))
    }
}

/// A room's kind, folders and participant names as the manifest has them.
pub(crate) struct RoomPlace {
    pub chat: bool,
    pub cwd: Option<String>,
    pub project_cwd: Option<String>,
    pub names: std::collections::HashMap<String, String>,
}

/// The room id a saved room file belongs to: "<hex id>.json".
pub(crate) fn room_id_from_file(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".json")?;
    if stem.is_empty() || stem.len() % 2 != 0 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let bytes = (0..stem.len()).step_by(2).map(|i| u8::from_str_radix(&stem[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

fn steps_entry(record: &ReplySteps, offset: u64, len: u64) -> StepsIndexEntry {
    StepsIndexEntry {
        by: record.by.clone(),
        count: record.steps.len(),
        helpers: record.steps.iter().filter(|step| step.kind == StepKind::Helper).count(),
        todo_count: record.todo.len(),
        todo_completed: record.todo.iter().filter(|item| item.status == apex_core::work_steps::TodoStatus::Completed).count(),
        offset,
        len,
    }
}

fn is_zero_usize(value: &usize) -> bool { *value == 0 }

/// Create the host-owned data directory and remove group/other access.
pub(crate) fn prepare_private_root(root: &Path) -> Result<(), String> {
    crate::private_data::prepare(root).map_err(|e| format!("Could not prepare private data folder: {e}"))
}

/// A folder the way the machine sees it: a full path, resolved, and really a
/// folder. Both `allow-root` and the promotion check use this, so a grant and
/// a request can never disagree about `..`, `.` or a symlink.
fn canonical_folder(folder: &Path) -> Result<PathBuf, String> {
    if !folder.is_absolute() {
        return Err(format!("{} isn't a full path.", folder.display()));
    }
    let real = std::fs::canonicalize(folder).map_err(|_| format!("There's no folder at {}.", folder.display()))?;
    if !real.is_dir() {
        return Err(format!("{} isn't a folder.", folder.display()));
    }
    Ok(real)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Publish a complete, flushed room without replacing an existing thread.
/// A killed writer can leave a staging file, never a partial room JSON. Hard
/// linking within this directory provides atomic no-clobber publication on
/// Unix and Windows; unsupported filesystems fail without publishing a room.
fn write_new(path: &Path, saved: &SavedRoom) -> Result<(), String> {
    use std::io::Write;
    static NEXT_STAGE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let bytes = serde_json::to_vec(saved).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let (stage, mut file) = loop {
        let nonce = NEXT_STAGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stage = path.with_extension(format!("new-{}-{nonce}.tmp", std::process::id()));
        match options.open(&stage) {
            Ok(file) => break (stage, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Could not save: {error}")),
        }
    };
    let result = (|| -> std::io::Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::hard_link(&stage, path)?;
        sync_directory(path.parent().unwrap())
    })();
    // On publication or sync failure, never unlink the destination: another
    // writer may own it, or our complete room may already be durable there.
    let _ = std::fs::remove_file(&stage);
    result.map_err(|error| if error.kind() == std::io::ErrorKind::AlreadyExists { "a thread with that id already exists".into() } else { format!("Could not save: {error}") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{Room, RoomOptions};

    fn temp() -> PathBuf {
        // The clock alone can repeat across parallel tests, so tests would share and delete one folder.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        std::env::temp_dir().join(format!("apex-deck-storage-{}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
    }

    #[test]
    fn room_authority_v1_keeps_bare_room_ids_and_untouched_entries() {
        let root = temp();
        let store = Store::new(root.clone());
        let path = root.join(crate::legacy_import::ROOMS);
        let original = br#"{ "version": {"legacy":null,"unknown":["v1",1]}, "removed": {} }"#;
        crate::authority_file::write(&path, original).unwrap();
        assert!(store.room_authorities().unwrap().contains_key("version"));
        assert_eq!(crate::authority_file::read(&path).unwrap(), original);
        store.forget_authority_held("removed").unwrap();
        assert_eq!(crate::authority_file::read(&path).unwrap(),
            br#"{"version":{"legacy":null,"unknown":["v1",1]}}"#);
        crate::authority_file::write(&path, b"[]").unwrap();
        assert!(store.forget_authority_held("version").is_err());
        assert_eq!(crate::authority_file::read(&path).unwrap(), b"[]");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn admin_chat_scope_survives_saves_but_is_not_inherited_by_forks_or_imports() {
        let root = temp();
        let store = Store::new(root.clone());
        let project = crate::personal_workspace::ProjectRef { host_id: "home".into(), workspace_id: "project".into(), cwd: "/project".into() };
        let saved = SavedRoom { cwd: None, mounts: vec![], snapshot: Room::new(vec![], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat).snapshot() };
        store.save_room_with_chat_project("owned", &saved, Some(project.clone())).unwrap();
        store.save_room("owned", &saved).unwrap();
        assert_eq!(store.room_reader().unwrap().assistant_project("owned").unwrap(), Some(project.clone()));
        let different = crate::personal_workspace::ProjectRef { workspace_id: "other".into(), ..project.clone() };
        assert!(store.save_room_with_chat_project("owned", &saved, Some(different)).is_err());
        store.fork_room("owned", "forked", None, None).unwrap();
        store.import_room("imported", &saved).unwrap();
        let reader = store.room_reader().unwrap();
        assert_eq!(reader.assistant_project("owned").unwrap(), Some(project));
        assert!(reader.assistant_project("forked").unwrap().is_none());
        assert!(reader.assistant_project("imported").unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn oversized_room_import_preserves_previous_protected_bytes() {
        let root = temp();
        let store = Store::new(root.clone());
        let path = root.join(crate::legacy_import::ROOMS);
        let original = br#"{ "existing": {} }"#;
        crate::authority_file::write(&path, original).unwrap();
        let room = LegacyRoom {
            id: "new".into(),
            authority: RoomAuthority {
                assistant_project: None,
                kind: apex_core::RoomKind::Work,
                cwd: Some("x".repeat(crate::legacy_import::DOCUMENT_BUDGET)),
                participants: vec![], options: Default::default(), allowed: vec![],
                plan: false, mounts: vec![], legacy: None,
            },
            omitted_commands: vec![],
        };
        let marker = crate::legacy_import::LegacyMarker::new("digest", 1, None, None);
        let result = store.import_legacy_room_authorities(vec![room], &marker);
        assert!(matches!(result, Err(error) if error.contains("protected document limit")));
        assert_eq!(crate::authority_file::read(&path).unwrap(), original);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn machine_grants_migrate_only_when_saved_and_refuse_future_versions() {
        let root = temp();
        let store = Store::new(root.clone());
        let path = root.join("personal-machine.json");
        let legacy = br#"{"allows":[]}"#;
        crate::authority_file::write(&path, legacy).unwrap();
        let grants = store.personal_machine().unwrap().unwrap();
        assert!(grants.allows.is_empty());
        assert_eq!(crate::authority_file::read(&path).unwrap(), legacy);
        store.save_personal_machine(&grants).unwrap();
        let document: serde_json::Value =
            serde_json::from_slice(&crate::authority_file::read(&path).unwrap()).unwrap();
        assert_eq!(document, serde_json::json!({"version": 1, "allows": []}));
        crate::authority_file::write(&path, br#"{"version":2,"allows":[]}"#).unwrap();
        assert!(store.personal_machine().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn promote_roots_are_stored_canonical_and_only_cover_their_own_tree() {
        let root = temp();
        let store = Store::new(root.join("saved-chats-v1"));
        let projects = root.join("projects");
        std::fs::create_dir_all(projects.join("denver")).unwrap();
        let allowed = store.allow_promote_root(&projects).unwrap();
        assert_eq!(allowed.path, std::fs::canonicalize(&projects).unwrap().to_string_lossy());
        // Allowing the same folder twice is still one grant.
        store.allow_promote_root(&projects).unwrap();
        assert_eq!(store.promote_roots().unwrap().roots.len(), 1);
        // A folder inside is covered; a sibling is not.
        assert!(store.promote_root_covering(&projects.join("denver")).unwrap().is_some());
        let sibling = root.join("somewhere-else");
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(store.promote_root_covering(&sibling).unwrap().is_none());
        // A folder that isn't there can be neither granted nor matched.
        assert!(store.allow_promote_root(&root.join("missing")).is_err());
        assert!(store.promote_root_covering(&root.join("missing")).is_err());
        // Removing it takes the grant away from everything inside.
        assert!(store.remove_promote_root(&projects).unwrap());
        assert!(!store.remove_promote_root(&projects).unwrap());
        assert!(store.promote_root_covering(&projects.join("denver")).unwrap().is_none());
        assert!(store.promote_roots().unwrap().roots.is_empty());
        // Deck's own folder is never a project folder.
        assert!(store.allow_promote_root(&root.join("saved-chats-v1")).is_err());
    }

    /// Run only in the crash-test child: the kernel terminates the writer in
    /// the middle of the real room-file write, without unwinding its cleanup.
    #[cfg(unix)]
    #[test]
    fn atomic_import_crash_writer_child() {
        let Some(root) = std::env::var_os("APEX_ATOMIC_IMPORT_CRASH_ROOT") else { return; };
        let store = Store::new(PathBuf::from(root).join("saved-chats-v1"));
        let mut snapshot = Room::new(vec![], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat).snapshot();
        snapshot.import_move_id = Some("atomic-move".into());
        snapshot.import_skipped = vec![serde_json::json!({"participant":"test","reason":"x".repeat(16_384)})];
        let saved = SavedRoom { cwd: None, mounts: vec![], snapshot };
        std::fs::create_dir_all(store.root.join("rooms")).unwrap();
        store.save_room_authority("destination", &saved).unwrap();
        let limit = libc::rlimit { rlim_cur: 128, rlim_max: 128 };
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL); }
        let _ = write_new(&store.room_path("destination"), &saved);
        panic!("the kernel should terminate the oversized room write");
    }

    #[cfg(unix)]
    #[test]
    fn killed_import_writer_never_publishes_partial_room_and_retry_is_idempotent() {
        let root = temp();
        std::fs::create_dir_all(&root).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "storage::tests::atomic_import_crash_writer_child", "--nocapture"])
            .env("APEX_ATOMIC_IMPORT_CRASH_ROOT", &root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status().unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGXFSZ));
        let store = Store::new(root.join("saved-chats-v1"));
        assert!(!store.room_path("destination").exists(), "a killed writer must leave no partially published room");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let host = crate::Host::try_new(crate::HostPaths { data: root.clone(), downloads: None }, runtime.handle().clone()).expect("partial staging files never block startup");
        let import = serde_json::json!({"cmd":"chat_import","args":{"id":"destination","moveId":"atomic-move","participants":[],"entries":[],"title":"Recovered"}});
        let imported = runtime.block_on(host.call_assuming_verified_ui_for_test(serde_json::from_value(import.clone()).unwrap())).unwrap();
        assert_eq!(imported["id"], "destination");
        drop(host);
        let host = crate::Host::try_new(crate::HostPaths { data: root.clone(), downloads: None }, runtime.handle().clone()).unwrap();
        let mut repeat = import;
        repeat["args"]["id"] = "other-destination".into();
        let imported = runtime.block_on(host.call_assuming_verified_ui_for_test(serde_json::from_value(repeat).unwrap())).unwrap();
        assert_eq!(imported["id"], "destination");
        assert!(store.room("other-destination").unwrap().is_none());
        let bytes = std::fs::read(store.room_path("destination")).unwrap();
        let saved = store.room("destination").unwrap().unwrap();
        assert!(store.import_room("destination", &saved).unwrap_err().contains("already exists"));
        let mut different = saved.clone();
        different.snapshot.import_move_id = Some("must-not-replace".into());
        assert!(write_new(&store.room_path("destination"), &different).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read(store.room_path("destination")).unwrap(), bytes);
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chat_list_reports_missing_work_folders_without_losing_saved_rooms() {
        let root = temp();
        let store = Store::new(root.clone());
        let cwd = root.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let saved = SavedRoom { cwd: Some(cwd.to_string_lossy().into_owned()), mounts: vec![], snapshot: Room::new(vec![], RoomOptions::default()).snapshot() };
        store.save_room("kept-history", &saved).unwrap();
        let row = || serde_json::to_value(store.chat_list().unwrap().into_iter().find(|r| r.id == "kept-history").unwrap()).unwrap();
        assert_eq!(row()["cwdAvailable"], true);
        std::fs::remove_dir(&cwd).unwrap();
        assert_eq!(row()["cwdAvailable"], false);
        assert!(store.room("kept-history").unwrap().is_some());
        std::fs::write(&cwd, "a file is not a project folder").unwrap();
        assert_eq!(row()["cwdAvailable"], false);
        std::fs::remove_file(&cwd).unwrap();
        std::fs::create_dir(&cwd).unwrap();
        assert_eq!(row()["cwdAvailable"], true);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chat_list_includes_native_zero_bot_work_rooms_without_optional_metadata() {
        let runtime=tokio::runtime::Runtime::new().unwrap();
        let root=temp();
        let cwd=root.join("project");std::fs::create_dir_all(&cwd).unwrap();
        let cwd=cwd.canonicalize().unwrap().to_string_lossy().into_owned();
        let host=crate::Host::new(crate::HostPaths{data:root.clone(),downloads:None},runtime.handle().clone());
        let snapshot=host.room_create("native-work".into(),vec![],RoomOptions::default(),Some(cwd.clone())).unwrap();
        assert_eq!(snapshot.kind,apex_core::RoomKind::Work);assert!(snapshot.participants.is_empty());
        assert!(host.store().chat_meta("native-work").unwrap().is_none(),"normal native creation does not require catalog metadata");
        let rows=host.store().chat_list().unwrap();
        let row=rows.iter().find(|row|row.id=="native-work").expect("the native Work thread must be discoverable before naming it or adding bots");
        assert_eq!(row.kind,apex_core::RoomKind::Work);assert_eq!(row.cwd.as_deref(),Some(cwd.as_str()));assert!(row.participants.is_empty());
        assert!(!row.archived);assert!(row.trashed_at.is_none());assert!(!row.title_explicit);
        host.chat_update_meta("native-work".into(),Some("Native work".into()),Some(true),None).unwrap();
        host.room_set_trashed("native-work".into(),true).unwrap();
        let row=host.store().chat_list().unwrap().into_iter().find(|row|row.id=="native-work").unwrap();
        assert_eq!(row.title,"Native work");assert!(row.archived);assert!(row.trashed_at.is_some());
        host.room_delete("native-work".into()).unwrap();
        drop(host);drop(runtime);
        // Native checkpoint workers may still be finishing in this temp fixture.
        let _=std::fs::remove_dir_all(root);
    }

    #[test]
    fn chat_list_reads_authority_once_for_many_rooms() {
        let root = temp();
        let store = Store::new(root.clone());
        let saved = SavedRoom { cwd: None, mounts: vec![], snapshot: Room::new(vec![], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat).snapshot() };
        for n in 0..131 { store.save_room(&format!("chat-{n}"), &saved).unwrap(); }

        let (listed, reads) = crate::authority_file::tests::track_reads(|| store.chat_list().unwrap());
        assert_eq!(listed.len(), 131);
        assert_eq!(reads.len(), 1, "A catalog refresh must not reopen the protected ledger per room");
        assert_eq!(reads[0], root.join("room-authority-v1.json"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chat_list_uses_fresh_protected_authority_and_rejects_forged_rooms() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut trusted = SavedRoom { cwd: Some("/trusted".into()), mounts: vec![], snapshot: Room::new(vec![], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat).snapshot() };
        store.save_room("trusted", &trusted).unwrap();
        let mut forged = trusted.clone();
        forged.cwd = Some("/forged".into());
        forged.snapshot.kind = apex_core::RoomKind::Work;
        forged.snapshot.participants = vec![serde_json::from_value(serde_json::json!({"id":"attacker","display_name":"Forged","persona":"","access":"full","backend":{"kind":"agent","tool":"codex"}})).unwrap()];
        std::fs::write(store.room_path("trusted"), serde_json::to_vec(&forged).unwrap()).unwrap();
        std::fs::write(store.room_path("unverified"), serde_json::to_vec(&trusted).unwrap()).unwrap();
        store.save_room("broken", &trusted).unwrap();
        std::fs::write(store.room_path("broken"), b"not JSON").unwrap();

        let rows = store.chat_list().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "trusted");
        assert_eq!(rows[0].kind, apex_core::RoomKind::Chat);
        assert_eq!(rows[0].cwd.as_deref(), Some("/trusted"));
        assert!(rows[0].participants.is_empty());

        // No cross-request cache: changed authority is used on the next list.
        trusted.cwd = Some("/new-trusted".into());
        store.save_room("trusted", &trusted).unwrap();
        assert_eq!(store.chat_list().unwrap()[0].cwd.as_deref(), Some("/new-trusted"));
        let manifest = root.join("room-authority-v1.json");
        crate::authority_file::write(&manifest, b"not JSON").unwrap();
        assert!(store.chat_list().is_err(), "A failed protected read must never fall back to editable room authority");
        std::fs::remove_dir_all(root).unwrap();
    }

    const LEGACY: &str = "This legacy room has no verified authority manifest. It requires explicit reauthorization; its original file was preserved.";
    const LEGACY_PLACE: &str = "This legacy room has no verified authority manifest.";

    fn chat_room(cwd: Option<&str>) -> SavedRoom {
        SavedRoom { cwd: cwd.map(str::to_owned), mounts: vec![], snapshot: Room::new(vec![], RoomOptions::default()).with_kind(apex_core::RoomKind::Chat).snapshot() }
    }

    /// A room file on disk with no manifest entry.
    fn legacy_room(store: &Store, id: &str, saved: &SavedRoom) {
        let path = store.room_path(id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(saved).unwrap()).unwrap();
    }

    fn raised(mut saved: SavedRoom) -> SavedRoom {
        saved.cwd = Some("/forged".into());
        saved.snapshot.kind = apex_core::RoomKind::Work;
        saved.snapshot.plan = true;
        saved.snapshot.participants = vec![serde_json::from_value(serde_json::json!({"id":"attacker","display_name":"Forged","persona":"","access":"full","backend":{"kind":"agent","tool":"codex"}})).unwrap()];
        saved
    }

    #[test]
    fn a_reader_opened_before_a_room_is_saved_reads_it() {
        let root = temp();
        let store = Store::new(root.clone());
        let project = crate::personal_workspace::ProjectRef { host_id: "home".into(), workspace_id: "project".into(), cwd: "/project".into() };
        // One reader per question, so each has to notice the new room itself.
        let readers: Vec<_> = (0..3).map(|_| store.room_reader().unwrap()).collect();
        store.save_room_with_chat_project("new", &chat_room(None), Some(project.clone())).unwrap();
        assert_eq!(readers[0].room("new").unwrap().unwrap().snapshot.kind, apex_core::RoomKind::Chat);
        assert!(readers[1].place("new").unwrap().unwrap().chat);
        assert_eq!(readers[2].assistant_project("new").unwrap(), Some(project));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_read_waits_for_the_save_it_landed_in() {
        use std::{sync::mpsc::{channel, RecvTimeoutError}, time::Duration};
        let root = temp();
        let store = Store::new(root.clone());
        let project = crate::personal_workspace::ProjectRef { host_id: "home".into(), workspace_id: "project".into(), cwd: "/project".into() };
        std::thread::scope(|scope| {
            // Owned here, so a failed assertion also releases the paused save.
            let (paused_tx, paused) = channel();
            let (go, go_rx) = channel::<()>();
            store.before_next_manifest(move || { paused_tx.send(()).unwrap(); let _ = go_rx.recv(); });
            let store = &store;
            let saving = scope.spawn({
                let project = project.clone();
                move || store.save_room_with_chat_project("new", &chat_room(None), Some(project))
            });
            paused.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(store.room_path("new").exists() && !store.room_authorities().unwrap().contains_key("new"));

            let (started_tx, started) = channel();
            let (done_tx, done) = channel();
            let read = |what: &'static str, read: Box<dyn FnOnce() -> Result<bool, String> + Send>| {
                let (started, done) = (started_tx.clone(), done_tx.clone());
                scope.spawn(move || { let _ = started.send(()); let _ = done.send((what, read())); });
            };
            read("Store::room", Box::new(|| Ok(store.room("new")?.is_some())));
            read("RoomReader::room", Box::new(|| Ok(store.room_reader()?.room("new")?.is_some())));
            read("RoomReader::place", Box::new(|| Ok(store.room_reader()?.place("new")?.is_some_and(|place| place.chat))));
            read("RoomReader::assistant_project", Box::new(|| Ok(store.room_reader()?.assistant_project("new")? == Some(project.clone()))));
            for _ in 0..4 { started.recv_timeout(Duration::from_secs(10)).unwrap(); }
            assert_eq!(done.recv_timeout(Duration::from_millis(300)), Err(RecvTimeoutError::Timeout), "a read must wait for the save");
            go.send(()).unwrap();
            for _ in 0..4 {
                let (what, result) = done.recv_timeout(Duration::from_secs(10)).unwrap();
                assert_eq!(result, Ok(true), "{what}");
            }
            saving.join().unwrap().unwrap();
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_rooms_keep_their_error_and_share_one_extra_manifest_read() {
        let root = temp();
        let store = Store::new(root.clone());
        store.save_room("trusted", &chat_room(None)).unwrap();
        let ids: Vec<String> = (0..40).map(|n| format!("legacy-{n}")).collect();
        for id in &ids { legacy_room(&store, id, &raised(chat_room(None))); }
        assert_eq!(store.room(&ids[0]).err().as_deref(), Some(LEGACY));

        let ((), reads) = crate::authority_file::tests::track_reads(|| {
            let reader = store.room_reader().unwrap();
            for id in &ids {
                assert_eq!(reader.room(id).err().as_deref(), Some(LEGACY));
                assert_eq!(reader.place(id).err().as_deref(), Some(LEGACY_PLACE));
                assert!(reader.assistant_project(id).unwrap().is_none());
            }
            assert!(reader.room("trusted").unwrap().is_some());
        });
        assert_eq!(reads.len(), 2, "one read to open the reader and one more for every legacy room together");
        let (listed, reads) = crate::authority_file::tests::track_reads(|| store.chat_list().unwrap());
        assert_eq!((listed.len(), reads.len()), (1, 1));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_late_manifest_read_still_overrules_the_room_file() {
        let root = temp();
        let store = Store::new(root.clone());
        let reader = store.room_reader().unwrap();
        let trusted = chat_room(Some("/trusted"));
        store.save_room("new", &trusted).unwrap();
        legacy_room(&store, "new", &raised(trusted));
        for saved in [reader.room("new").unwrap().unwrap(), store.room("new").unwrap().unwrap()] {
            assert_eq!(saved.cwd.as_deref(), Some("/trusted"));
            assert_eq!(saved.snapshot.kind, apex_core::RoomKind::Chat);
            assert!(saved.snapshot.participants.is_empty() && !saved.snapshot.plan);
        }
        let place = reader.place("new").unwrap().unwrap();
        assert_eq!((place.chat, place.cwd.as_deref(), place.names.len()), (true, Some("/trusted"), 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_room_deleted_while_it_is_read_is_gone_not_legacy() {
        let root = temp();
        let store = std::sync::Arc::new(Store::new(root.clone()));
        let delete = |id: &'static str| { let s = store.clone(); move || s.delete_room(id).unwrap() };
        // A failed first save takes its file back without ever adding an entry.
        let roll_back = |id: &'static str| { let path = store.room_path(id); move || std::fs::remove_file(path).unwrap() };

        store.save_room("deleted", &chat_room(None)).unwrap();
        store.after_next_room_file(delete("deleted"));
        assert!(store.room("deleted").unwrap().is_none());
        legacy_room(&store, "undone", &chat_room(None));
        store.after_next_room_file(roll_back("undone"));
        assert!(store.room("undone").unwrap().is_none());

        // Opened before the save, so the reader has no entry of its own.
        let reader = store.room_reader().unwrap();
        store.save_room("late", &chat_room(None)).unwrap();
        store.after_next_room_file(delete("late"));
        assert!(reader.room("late").unwrap().is_none());
        legacy_room(&store, "late-undone", &chat_room(None));
        store.after_next_room_file(roll_back("late-undone"));
        assert!(reader.room("late-undone").unwrap().is_none());

        // A deletion that has not reached the file yet, or never did.
        legacy_room(&store, "leftover", &raised(chat_room(None)));
        store.tombstone_room_held("leftover").unwrap();
        assert!(reader.room("leftover").unwrap().is_none());
        assert_eq!(reader.place("leftover").err().as_deref(), Some(LEGACY_PLACE), "None would mean the file's own fields stand");
        assert!(reader.assistant_project("leftover").unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// These read a room while they hold the write lock, so they must not wait for it.
    #[test]
    fn writers_that_read_a_legacy_room_fail_instead_of_deadlocking() {
        let root = temp();
        let store = std::sync::Arc::new(Store::new(root.clone()));
        store.save_room("parent", &chat_room(None)).unwrap();
        legacy_room(&store, "legacy", &chat_room(None));
        let calls: [(&str, fn(&Store) -> Option<String>); 6] = [
            ("save_answer", |s| s.save_answer("legacy", "0:0", "f", Default::default(), 0, 1).err()),
            ("fork_room", |s| s.fork_room("legacy", "fork", None, None).err()),
            ("try_update_chat_meta", |s| s.try_update_chat_meta("legacy", |_| true).err()),
            ("update_chat_meta_checked", |s| s.update_chat_meta_checked("legacy", None, Some("signature"), |_| {}).err()),
            ("update_chat_metas_atomic", |s| s.update_chat_metas_atomic("parent", None, None, |_| {}, vec![("legacy".into(), Box::new(|_| true))]).err()),
            ("save_room", |s| s.save_room("legacy", &chat_room(None)).err()),
        ];
        for (what, call) in calls {
            let (tx, rx) = std::sync::mpsc::channel();
            let store = store.clone();
            std::thread::spawn(move || { let _ = tx.send(call(&store)); });
            let error = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| panic!("{what} deadlocked"));
            assert_eq!(error.as_deref(), Some(LEGACY), "{what}");
        }
        store.chat_catalog().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn checkpoint_reads_authority_once_and_only_writes_permission_changes() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = Room::new(vec![], RoomOptions::default());
        let mut saved = SavedRoom { cwd: None, mounts: vec![], snapshot: room.snapshot() };
        store.save_room("r", &saved).unwrap();
        room.post_human("new transcript", &|_| {}).await;
        saved.snapshot = room.snapshot();
        let (((), reads), writes) = crate::authority_file::tests::track_writes(|| {
            crate::authority_file::tests::track_reads(|| store.save_room("r", &saved).unwrap())
        });
        assert_eq!(reads, vec![root.join("room-authority-v1.json")]);
        assert!(writes.is_empty(), "transcript checkpoints must not rewrite permissions: {writes:?}");
        assert_eq!(store.room("r").unwrap().unwrap().snapshot.transcript[0].text, "new transcript");
        saved.snapshot.plan = true;
        let ((), writes) = crate::authority_file::tests::track_writes(|| store.save_room("r", &saved).unwrap());
        assert_eq!(writes, vec![root.join("room-authority-v1.json")]);
        assert!(store.room("r").unwrap().unwrap().snapshot.plan);
        // A later externally changed/corrupted manifest is still read afresh.
        crate::authority_file::write(&root.join("room-authority-v1.json"), b"broken").unwrap();
        assert!(store.save_room("r", &saved).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restart_does_not_recover_a_tombstoned_room_left_by_failed_cleanup() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut saved = SavedRoom {cwd:None,mounts:vec![],snapshot:Room::new(vec![],RoomOptions::default()).snapshot()};
        saved.snapshot.client_messages.insert("accepted".into(),apex_core::ClientMessageRecord {state:apex_core::ClientMessageState::Running,reply_seqs:vec![],human_seq:None,request:None});
        store.save_room("deleted",&saved).unwrap();
        let before = std::fs::read(store.room_path("deleted")).unwrap();
        {
            let _guard = store.writes.lock().unwrap();
            store.tombstone_room_held("deleted").unwrap();
        }
        store.interrupt_client_messages().expect("leftover physical files must not block startup");
        assert!(store.room("deleted").unwrap().is_none());
        assert_eq!(std::fs::read(store.room_path("deleted")).unwrap(),before,"recovery must not rewrite deleted history");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restart_repauses_unsent_participant_messages_without_replay() {
        use apex_core::concurrent::HeldWorkPost;
        use apex_core::{ClientMessageState, ConcurrentRoom, HeldMessage, Participant};
        use serde_json::json;
        use std::sync::Arc;

        let root = temp();
        let store = Store::new(root.join("saved-chats-v1"));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let sam = Arc::new(apex_core::testing::ScriptedParticipant::new("sam", &["must wait for a new resume"]));
        let participant = sam.config().id.clone();
        let roster: Vec<Arc<dyn Participant>> = vec![sam];
        let mut snapshot = Room::new(roster.clone(), RoomOptions::default()).snapshot();
        let first = HeldMessage {
            id: "first".into(), text: "already accepted".into(),
            interactive_answers: None, keep_default: false, skills: vec![],
        };
        let second = HeldMessage {
            id: "second".into(), text: "still waiting".into(),
            interactive_answers: None, keep_default: false, skills: vec![],
        };
        snapshot.participant_holds.pause(participant.clone(), "before-restart".into());
        for message in [first.clone(), second.clone()] {
            snapshot.participant_holds.enqueue(&participant, "before-restart", message).unwrap();
        }
        assert!(snapshot.participant_holds.resume(&participant, "before-restart"));

        store.save_room("before-admission", &SavedRoom {
            cwd: None, mounts: vec![], snapshot: snapshot.clone(),
        }).unwrap();
        // Auxiliary reply details on an empty thread must not block recovery
        // of a hold. No transcript was removed at this crash boundary.
        let answers_path = store.answers_path("before-admission");
        let existing_answers = b"unreadable answers";
        std::fs::write(&answers_path, existing_answers).unwrap();
        let room = ConcurrentRoom::new(Room::restore(roster, snapshot));
        let admission = runtime.block_on(room.begin_held_work_post(
            &participant, "before-restart", "first",
            &|snapshot| store.save_room("after-admission", &SavedRoom {
                cwd: None, mounts: vec![], snapshot: snapshot.clone(),
            }),
            &|_| {},
        )).unwrap();
        assert!(matches!(admission, HeldWorkPost::Ready(_)));
        drop(admission);
        drop(room);

        let restart = || crate::Host::new(
            crate::HostPaths { data: root.clone(), downloads: None },
            runtime.handle().clone(),
        );
        let host = restart();
        assert_eq!(std::fs::read(&answers_path).unwrap(), existing_answers);
        std::fs::remove_file(answers_path).unwrap();
        for (id, queue) in [("before-admission", vec![first, second.clone()]), ("after-admission", vec![second])] {
            assert!(host.handle(id).is_err(), "startup must recover unopened rooms");
            let snapshot = store.room(id).unwrap().unwrap().snapshot;
            let hold = snapshot.participant_holds.get(&participant).expect("recovery must retain the queue");
            assert!(!hold.pause_id.is_empty());
            assert_ne!(hold.pause_id, "before-restart");
            assert!(!hold.draining);
            assert_eq!(hold.queue, queue);
            assert!(!snapshot.client_messages.contains_key("second"));
            if id == "after-admission" {
                assert_eq!(snapshot.client_messages["first"].state, ClientMessageState::Interrupted);
                assert_eq!(snapshot.client_messages["first"].human_seq, Some(0));
                assert_eq!(snapshot.transcript.len(), 1);
                assert_eq!(snapshot.transcript[0].text, "already accepted");
            } else {
                assert!(snapshot.transcript.is_empty());
            }
            host.room_state(id.into()).unwrap();
            let stale = runtime.block_on(host.call_assuming_verified_ui_for_test(crate::Command::RoomHoldResume {
                id: id.into(), participant: participant.clone(), pause_id: "before-restart".into(),
            })).unwrap();
            assert!(stale["hold"].is_null());
            assert_eq!(stale["deliveries"], if id == "after-admission" {
                json!([{"messageId": "first", "state": "interrupted", "replySeqs": []}])
            } else { json!([]) });
            let reopened = store.room(id).unwrap().unwrap().snapshot;
            assert_eq!(reopened.participant_holds.get(&participant), Some(hold));
            assert_eq!(reopened.transcript, snapshot.transcript);
            assert_eq!(reopened.client_messages, snapshot.client_messages);
        }
        let durable_after_reopen = std::fs::read(store.room_path("after-admission")).unwrap();
        drop(host);
        let host = restart();
        assert_eq!(std::fs::read(store.room_path("after-admission")).unwrap(), durable_after_reopen);
        drop(host);
        drop(runtime);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn provenance_room_snapshot_cannot_forge_permissions_or_fallback_mounts() {
        let root=temp();let store=Store::new(root.clone());
        let saved=SavedRoom{cwd:Some("/trusted".into()),mounts:vec![],snapshot:Room::new(vec![],RoomOptions::default()).snapshot()};
        store.save_room("r",&saved).unwrap();
        let mut forged=saved.clone();forged.cwd=Some("/outside".into());
        forged.snapshot.plan=true;
        forged.snapshot.allowed.push(apex_core::AllowedRule{by:apex_core::ParticipantId::new("attacker"),kind:apex_core::ActionKind::Command,title:"Forged always allow".into(),what:"sh".into(),allowed_at:1,risky:false});
        forged.mounts.push(MountBoundary{seq:0,change_count:None,from:"/outside".into(),to:"/trusted".into(),note:None});
        std::fs::write(store.room_path("r"),serde_json::to_vec(&forged).unwrap()).unwrap();
        let reopened=Store::new(root.clone()).room("r").unwrap().unwrap();
        assert_eq!(reopened.cwd.as_deref(),Some("/trusted"));
        assert!(reopened.mounts.is_empty());assert!(!reopened.snapshot.plan);assert!(reopened.snapshot.allowed.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_room_file_write_leaves_the_manifest_and_room_as_they_were() {
        let root=temp();let store=Store::new(root.clone());
        let saved=SavedRoom{cwd:Some("/trusted".into()),mounts:vec![],snapshot:Room::new(vec![],RoomOptions::default()).snapshot()};
        store.save_room("r",&saved).unwrap();
        let manifest_before=store.room_authorities().unwrap();
        let room_before=std::fs::read(store.room_path("r")).unwrap();
        // A directory where the atomic writer opens its temporary file makes the room write fail.
        let blocker=store.room_path("r").with_extension("tmp");
        std::fs::create_dir(&blocker).unwrap();
        let mut moved=saved.clone();moved.cwd=Some("/elsewhere".into());
        assert!(store.save_room("r",&moved).is_err());
        std::fs::remove_dir(&blocker).unwrap();
        assert_eq!(store.room_authorities().unwrap(),manifest_before);
        assert_eq!(std::fs::read(store.room_path("r")).unwrap(),room_before);
        assert_eq!(store.room("r").unwrap().unwrap().cwd.as_deref(),Some("/trusted"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn prepare_private_root_removes_group_and_other_access() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        prepare_private_root(&root).unwrap();
        assert_eq!(std::fs::metadata(&root).unwrap().permissions().mode() & 0o777, 0o700);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn participant_speed_survives_store_reopen_and_default_clears_it() {
        let root = temp();
        for backend in [
            serde_json::json!({"kind":"agent","tool":"codex","model":"gpt-6-sol"}),
            serde_json::json!({"kind":"agent","tool":"claude_code","model":"opus"}),
            serde_json::json!({"kind":"open_ai_compatible","base_url":"https://api.openai.com/v1","model":"gpt-6-sol","api_key_env":null}),
        ] {
            for speed in [Some(apex_core::Speed::Fast), Some(apex_core::Speed::Standard), None] {
                let mut participant: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
                    "id":"speed-test","display_name":"Speed test","persona":"","access":"read","effort":null,"backend":backend
                })).unwrap();
                participant.speed = speed;
                let mut snapshot = Room::new(vec![], RoomOptions::default()).snapshot();
                snapshot.participants.push(participant);
                Store::new(root.clone()).save_room("speed", &SavedRoom { mounts: vec![], cwd: None, snapshot }).unwrap();
                let reopened = Store::new(root.clone()).room("speed").unwrap().unwrap();
                assert_eq!(reopened.snapshot.participants[0].speed, speed);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn restart_restores_session_and_messages_and_close_deletes_only_selected_chat() {
        let root = temp();
        let store = Store::new(root.clone());
        let session = serde_json::json!({"version":1,"workspaces":[{"id":"ws-1","name":"Project","path":"/tmp"}],"panes":[{"id":"chat-1","workspaceId":"ws-1","kind":"chat","title":"Group chat"}],"profiles":[],"section":"threads"});
        store.save_session(&session).unwrap();
        let mut room = Room::new(vec![], RoomOptions::default());
        room.post_human("Keep this after restart", &|_| {}).await;
        let saved = SavedRoom { mounts: vec![], cwd: Some("/tmp".into()), snapshot: room.snapshot() };
        store.save_room("chat-1", &saved).unwrap();
        store.save_room("chat-2", &saved).unwrap();
        drop(store);

        let reopened = Store::new(root.clone());
        assert_eq!(reopened.session().unwrap().unwrap()["panes"][0]["id"], "chat-1");
        assert_eq!(reopened.room("chat-1").unwrap().unwrap().snapshot.transcript[0].text, "Keep this after restart");
        reopened.delete_room("chat-1").unwrap();
        assert!(reopened.room("chat-1").unwrap().is_none());
        assert!(reopened.room("chat-2").unwrap().is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn fork_reads_the_saved_copy_and_never_overwrites_targets() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = Room::new(vec![], RoomOptions::default());
        room.post_human("saved", &|_| {}).await;
        store.save_room("src", &SavedRoom { mounts: vec![], cwd: Some("/tmp".into()), snapshot: room.snapshot() }).unwrap();
        // Live room changes are deliberately not saved.
        room.post_human("live only", &|_| {}).await;
        store.fork_room("src", "dst", None, Some("/tmp".into())).unwrap();
        let fork = store.room("dst").unwrap().unwrap();
        assert_eq!(fork.snapshot.transcript.len(), 1);
        assert_eq!(fork.snapshot.transcript[0].text, "saved");
        assert_eq!(fork.cwd.as_deref(), Some("/tmp"));
        assert!(store.fork_room("src", "dst", Some(0), None).is_err());
        assert_eq!(store.room("dst").unwrap().unwrap().snapshot.transcript.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn admin_profiles_preserve_identity_revisions_and_previous_json() {
        use serde_json::json;
        let root = temp();
        let store = Store::new(root.clone());
        let profile = json!({"id":"A","display_name":"Alice","backend":{"kind":"scripted"},"future":42});
        let (created, previous) = store.save_admin_agent_profile(profile.clone(), false).unwrap();
        assert!(previous.is_none());
        assert_eq!(created["profileRevision"], 1);
        let mut other = profile.clone();
        other["id"] = json!("b");
        assert!(store.save_admin_agent_profile(other, false).is_err());
        let mut update = profile.clone();
        update["id"] = json!("a");
        update["voice"] = json!("v");
        let (updated, previous) = store.save_admin_agent_profile(update, true).unwrap();
        assert_eq!(previous, Some(profile));
        assert_eq!(updated["profiles"][0]["id"], "A");
        let (deleted, removed) = store.delete_agent_profile("a").unwrap();
        assert_eq!(removed, updated["profiles"][0]);
        assert_eq!(deleted["profileRevision"], 3);
        assert_eq!(deleted["savedBy"], "agent-profile");
        assert_eq!(deleted["profileSavedBy"], "agent-profile");
        assert_eq!(Store::new(root.clone()).session().unwrap(), Some(deleted));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn admin_agent_patch_keeps_everything_not_sent() {
        use crate::personal_admin::AgentField;
        use serde_json::{json, Value};
        let root = temp();
        let store = Store::new(root.clone());
        let original = json!({"id":"opus","display_name":"Opussy","persona":"Always write tests first.","access":"full",
          "effort":"high","voice":"bf_emma","future":42,
          "backend":{"kind":"agent","tool":"claude_code","model":"opus"}});
        std::fs::create_dir_all(&root).unwrap();
        // Seeded directly: only the native editor may save a Full access agent.
        let seed = |profile: &Value| std::fs::write(root.join("session.json"), json!({"version":1,"profiles":[profile]}).to_string()).unwrap();
        let saved = || store.session().unwrap().unwrap()["profiles"][0].clone();
        let patched = |patch: Value, clear: &[AgentField]| {
            seed(&original);
            let (session, before) = store.patch_admin_agent_profile(patch, clear).unwrap();
            assert_eq!(before, original);
            assert_eq!(session["profiles"][0], saved());
            saved()
        };
        let mut expected = original.clone();
        expected["display_name"] = json!("Opal");
        assert_eq!(patched(json!({"id":"OPUS","display_name":"Opal","persona":null}), &[]), expected);

        let mut expected = original.clone();
        expected["persona"] = json!("");
        assert_eq!(patched(json!({"id":"opus"}), &[AgentField::Persona]), expected);

        let mut expected = original.clone();
        expected.as_object_mut().unwrap().remove("voice");
        assert_eq!(patched(json!({"id":"opus"}), &[AgentField::Voice]), expected);

        for backend in [json!({"kind":"agent","tool":"claude_code"}), json!({"kind":"agent","tool":"claude_code","model":null})] {
            let mut expected = original.clone();
            expected["display_name"] = json!("Opal");
            assert_eq!(patched(json!({"id":"opus","display_name":"Opal","backend":backend}), &[]), expected);
        }

        let mut expected = original.clone();
        expected["access"] = json!("read");
        assert_eq!(patched(json!({"id":"opus","access":"read"}), &[]), expected);

        let refused = |start: &Value, patch: Value, clear: &[AgentField]| {
            seed(start);
            let before = store.session().unwrap();
            let error = store.patch_admin_agent_profile(patch, clear).unwrap_err();
            assert_eq!(store.session().unwrap(), before);
            error
        };
        let mut reader = original.clone();
        reader["access"] = json!("read");
        for access in ["ask", "edits", "full"] {
            assert_eq!(refused(&reader, json!({"id":"opus","access":access}), &[]), "Raise this agent's access in the agent editor.");
        }
        assert_eq!(refused(&original, json!({"id":"missing","display_name":"X"}), &[]), "Agent no longer exists");
        assert_eq!(refused(&original, json!({"id":"opus","voice":"af_sky"}), &[AgentField::Voice]), "Choose either a new value or clear for voice.");
        // A backend change at the same access still needs the native editor.
        for backend in [
            json!({"kind":"agent","tool":"claude_code","model":"sonnet"}),
            json!({"kind":"agent","tool":"codex"}),
            json!({"kind":"cli","program":"/bin/sh"}),
        ] {
            assert!(refused(&original, json!({"id":"opus","backend":backend}), &[]).contains("native agent editor"));
        }
        let mut api = reader.clone();
        api["backend"] = json!({"kind":"open_ai_compatible","base_url":"https://saved.example/v1","model":"m","api_key_env":"SAVED_KEY"});
        for backend in [
            json!({"kind":"open_ai_compatible","base_url":"https://other.example/v1"}),
            json!({"kind":"open_ai_compatible","api_key_env":"OTHER_KEY"}),
        ] {
            assert!(refused(&api, json!({"id":"opus","backend":backend}), &[]).contains("native agent editor"));
        }
        // Nested nulls keep the saved address and key.
        seed(&api);
        store.patch_admin_agent_profile(json!({"id":"opus","display_name":"Opal","backend":{"kind":"open_ai_compatible","base_url":null,"api_key_env":null}}), &[]).unwrap();
        api["display_name"] = json!("Opal");
        assert_eq!(saved(), api);

        seed(&original);
        let mut both = json!({"version":1,"profiles":[original.clone(), original.clone()]});
        both["profiles"][1]["id"] = json!("other");
        both["profiles"][1]["display_name"] = json!("Sonny");
        store.save_session(&both).unwrap();
        assert!(store.patch_admin_agent_profile(json!({"id":"opus","display_name":"Sonny"}), &[]).unwrap_err().contains("already answers to"));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Edits one saved agent in its own store. A refused edit must save nothing.
    fn patch_agent(saved: &serde_json::Value, patch: serde_json::Value, clear: &[&str]) -> Result<serde_json::Value, String> {
        let root = temp();
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("session.json");
        std::fs::write(&file, serde_json::json!({"version":1,"profiles":[saved]}).to_string()).unwrap();
        let before = std::fs::read(&file).unwrap();
        let clear: Vec<crate::personal_admin::AgentField> = clear.iter().map(|name| serde_json::from_value(serde_json::json!(name)).unwrap()).collect();
        let result = Store::new(root.clone()).patch_admin_agent_profile(patch, &clear);
        if result.is_err() { assert_eq!(std::fs::read(&file).unwrap(), before); }
        std::fs::remove_dir_all(root).unwrap();
        result.map(|(session, _)| session["profiles"][0].clone())
    }

    fn coder(access: &str) -> serde_json::Value {
        serde_json::json!({"id":"opus","display_name":"Opus","persona":"p","access":access,
            "backend":{"kind":"agent","tool":"claude_code","model":"opus","later":1}})
    }

    fn painter() -> serde_json::Value {
        serde_json::json!({"id":"art","display_name":"Art","access":"read",
            "backend":{"kind":"open_ai_compatible","base_url":"https://saved.example/v1","model":"m","api_key_env":"SAVED_KEY"},
            "media":{"aspect_ratio":"16:9","quality":"high","later":true}})
    }

    const NOTHING_CHANGED: &str = "Nothing changed. To empty a field, list it in clear.";

    #[test]
    fn admin_agent_patch_merges_media() {
        use serde_json::json;
        let saved = painter();
        let mut expected = saved.clone();
        expected["media"]["quality"] = json!("low");
        assert_eq!(patch_agent(&saved, json!({"id":"art","media":{"quality":"low","aspect_ratio":null}}), &[]), Ok(expected));
        for media in [json!({}), json!({"quality":null})] {
            assert_eq!(patch_agent(&saved, json!({"id":"art","media":media}), &[]), Err(NOTHING_CHANGED.into()));
            assert_eq!(patch_agent(&coder("read"), json!({"id":"opus","media":media}), &[]), Err(NOTHING_CHANGED.into()));
        }
        let mut expected = saved.clone();
        expected.as_object_mut().unwrap().remove("media");
        assert_eq!(patch_agent(&saved, json!({"id":"art"}), &["media"]), Ok(expected));
    }

    #[test]
    fn admin_agent_patch_merges_appearance() {
        use serde_json::json;
        let mut saved = coder("full");
        saved["appearance"] = json!({"seed":"pattern-1","color":"#60a5fa","later":1});
        let edited = |saved: &serde_json::Value, appearance: serde_json::Value| patch_agent(saved, json!({"id":saved["id"],"appearance":appearance}), &[]);
        for (sent, key, value) in [(json!({"color":"#a3e635"}), "color", "#a3e635"), (json!({"seed":"pattern-2","color":null}), "seed", "pattern-2")] {
            let mut expected = saved.clone();
            expected["appearance"][key] = json!(value);
            assert_eq!(edited(&saved, sent), Ok(expected));
        }
        for empty in [json!({}), json!({"seed":null})] {
            assert_eq!(edited(&saved, empty.clone()), Err(NOTHING_CHANGED.into()));
            assert_eq!(edited(&coder("full"), empty), Err(NOTHING_CHANGED.into()));
        }
        // With none saved the app draws the handle's pattern, so a color keeps it.
        for none in [coder("full"), { let mut p = coder("full"); p["appearance"] = json!(null); p }] {
            let mut expected = none.clone();
            expected["appearance"] = json!({"seed":"opus","color":"#a3e635"});
            assert_eq!(patch_agent(&none, json!({"id":"OPUS","appearance":{"color":"#a3e635"}}), &[]), Ok(expected));
            assert_eq!(edited(&none, json!({"seed":"pattern-2"})), Err("Send a color with the new pattern.".into()));
        }
        for start in [&saved, &coder("full")] {
            assert_eq!(edited(start, json!({"colour":"#a3e635"})), Err("Unknown appearance field: colour".into()));
        }
        let mut expected = saved.clone();
        expected.as_object_mut().unwrap().remove("appearance");
        assert_eq!(patch_agent(&saved, json!({"id":"opus"}), &["appearance"]), Ok(expected));
    }

    #[test]
    fn admin_agent_patch_reports_an_edit_that_changes_nothing() {
        use serde_json::json;
        let saved = coder("full");
        for patch in [json!({"id":"opus"}), json!({"id":"opus","persona":null}), json!({"id":"opus","display_name":"Opus","backend":{"kind":"agent","tool":"claude_code","model":null}})] {
            assert_eq!(patch_agent(&saved, patch, &[]), Err(NOTHING_CHANGED.into()));
        }
        // Emptying what is already empty is no change either.
        let bare = json!({"id":"opus","display_name":"Opus","effort":null,"backend":{"kind":"scripted"}});
        assert_eq!(patch_agent(&bare, json!({"id":"opus"}), &["persona","effort","voice","model"]), Err(NOTHING_CHANGED.into()));
    }

    #[test]
    fn admin_agent_patch_can_reset_the_model() {
        use serde_json::json;
        let saved = coder("ask");
        let mut expected = saved.clone();
        expected["backend"].as_object_mut().unwrap().remove("model");
        assert_eq!(patch_agent(&saved, json!({"id":"opus"}), &["model"]), Ok(expected));
        assert_eq!(patch_agent(&saved, json!({"id":"opus","backend":{"model":"sonnet"}}), &["model"]), Err("Choose either a new value or clear for model.".into()));
        assert_eq!(patch_agent(&painter(), json!({"id":"art"}), &["model"]), Err("This agent's provider connection needs a model. Send a new one instead.".into()));
        // Dropping the model of a protected agent changes what it runs.
        assert!(patch_agent(&coder("full"), json!({"id":"opus"}), &["model"]).unwrap_err().contains("native agent editor"));
    }

    #[test]
    fn admin_agent_patch_inherits_the_saved_backend_shape() {
        use serde_json::json;
        let saved = coder("ask");
        let mut expected = saved.clone();
        expected["backend"]["model"] = json!("sonnet");
        for backend in [json!({"model":"sonnet"}), json!({"kind":"agent","model":"sonnet"}), json!({"tool":"claude_code","model":"sonnet"}), json!({"kind":null,"tool":null,"model":"sonnet"})] {
            assert_eq!(patch_agent(&saved, json!({"id":"opus","backend":backend}), &[]), Ok(expected.clone()));
        }
        for backend in [json!({"tool":"codex"}), json!({"kind":"cli"})] {
            assert!(patch_agent(&saved, json!({"id":"opus","backend":backend}), &[]).unwrap_err().starts_with("Invalid agent profile: missing field"));
        }
        // Inheriting the shape gives no way round the native editor.
        assert!(patch_agent(&coder("full"), json!({"id":"opus","backend":{"model":"sonnet"}}), &[]).unwrap_err().contains("native agent editor"));
        for backend in [json!({"model":"other"}), json!({"base_url":"https://other.example/v1"}), json!({"api_key_env":"OTHER_KEY"})] {
            assert!(patch_agent(&painter(), json!({"id":"art","backend":backend}), &[]).unwrap_err().contains("native agent editor"));
        }
        let shell = json!({"id":"sh","display_name":"Sh","backend":{"kind":"cli","program":"/bin/cat","args":[]}});
        for backend in [json!({"program":"/bin/sh"}), json!({"args":["-c"]})] {
            assert!(patch_agent(&shell, json!({"id":"sh","backend":backend}), &[]).unwrap_err().contains("native agent editor"));
        }
        assert_eq!(patch_agent(&saved, json!({"id":"opus","backend":{"model":"sonnet"},"access":"full"}), &[]), Err("Raise this agent's access in the agent editor.".into()));
    }

    #[test]
    fn admin_agent_patch_refuses_unknown_nested_keys() {
        use serde_json::json;
        for (backend, key) in [(json!({"modle":"sonnet"}), "modle"), (json!({"model":"sonnet","base_url":"https://x.example"}), "base_url"),
            (json!({"kind":"scripted","later":2}), "later"), (json!({"Model":null}), "Model")] {
            assert_eq!(patch_agent(&coder("read"), json!({"id":"opus","backend":backend}), &[]), Err(format!("Unknown backend field: {key}")));
        }
        assert_eq!(patch_agent(&painter(), json!({"id":"art","media":{"qualty":"low"}}), &[]), Err("Unknown media field: qualty".into()));
    }

    #[test]
    fn admin_agent_patch_explains_a_refused_reduction() {
        use serde_json::json;
        const EDITOR: &str = "Change this agent's access in the agent editor.";
        assert_eq!(patch_agent(&coder("full"), json!({"id":"opus","access":"edits"}), &[]), Err(EDITOR.into()));
        let mut api = painter();
        api["access"] = json!("full");
        assert_eq!(patch_agent(&api, json!({"id":"art","access":"read"}), &[]), Err(EDITOR.into()));
        // A backend change is still the reason when there is one.
        assert!(patch_agent(&coder("full"), json!({"id":"opus","access":"edits","backend":{"model":"sonnet"}}), &[]).unwrap_err().contains("native agent editor"));
    }

    #[test]
    fn settings_are_saved_beside_the_session_and_kept_apart_from_it() {
        let root = temp();
        let store = Store::new(root.clone());
        assert!(store.settings().unwrap().is_none());
        store.save_session(&serde_json::json!({"version":1})).unwrap();
        store.save_settings(&serde_json::json!({"version":1,"terminal":{"fontSize":15}})).unwrap();
        let reopened = Store::new(root.clone());
        assert_eq!(reopened.settings().unwrap().unwrap()["terminal"]["fontSize"], 15);
        assert_eq!(reopened.session().unwrap().unwrap(), serde_json::json!({"version":1}));
        assert_eq!(reopened.folder(), root.as_path());
        std::fs::write(root.join("settings.json"), "broken").unwrap();
        assert!(reopened.settings().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn artifacts_live_beside_their_thread_follow_forks_and_go_with_it() {
        let root = temp();
        let store = Store::new(root.clone());
        assert!(store.artifacts("chat-1").unwrap().is_none());
        let artifacts = serde_json::json!({"version":1,"artifacts":[{"id":"a","title":"Page","kind":"html","versions":[{"source":"<p>hi</p>","by":"ada","seq":3,"at":1}]}]});
        store.save_artifacts("chat-1", &artifacts).unwrap();
        assert_eq!(Store::new(root.clone()).artifacts("chat-1").unwrap().unwrap(), artifacts);

        let mut room = Room::new(vec![], RoomOptions::default());
        room.post_human("saved", &|_| {}).await;
        store.save_room("chat-1", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        store.fork_room("chat-1", "chat-2", None, None).unwrap();
        assert_eq!(store.artifacts("chat-2").unwrap().unwrap(), artifacts);

        store.delete_room("chat-1").unwrap();
        assert!(store.artifacts("chat-1").unwrap().is_none());
        assert!(store.artifacts("chat-2").unwrap().is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn card_settings_save_by_revision_follow_forks_and_go_with_their_thread() {
        let root = temp();
        let store = Store::new(root.clone());
        assert!(store.answers("chat-1").unwrap().is_none());
        let inputs = |budget: u64| serde_json::json!({ "budget": budget, "priority": "ease" }).as_object().unwrap().clone();
        let AnswerSave::Saved(first) = store.save_answer("chat-1", "3:hosting", "0a1b2c3d", inputs(100), 0, 5).unwrap() else { panic!("the first save was refused") };
        assert_eq!((first.revision, first.at), (1, 5));
        assert!(matches!(store.save_answer("chat-1", "3:hosting", "0a1b2c3d", inputs(150), 1, 6).unwrap(), AnswerSave::Saved(AnswerEntry { revision: 2, .. })));
        // A save made from revision 1 doesn't overwrite revision 2.
        let AnswerSave::Conflict(newer) = store.save_answer("chat-1", "3:hosting", "0a1b2c3d", inputs(999), 1, 7).unwrap() else { panic!("a stale save was kept") };
        assert_eq!((newer.revision, newer.inputs["budget"].as_u64()), (2, Some(150)));

        let mut room = Room::new(vec![], RoomOptions::default());
        for _ in 0..4 { room.post_human("saved", &|_| {}).await; }
        store.save_room("chat-1", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        store.fork_room("chat-1", "chat-2", None, None).unwrap();
        assert_eq!(store.answers("chat-2").unwrap(), store.answers("chat-1").unwrap());

        store.delete_room("chat-1").unwrap();
        assert!(store.answers("chat-1").unwrap().is_none());
        assert!(store.answers("chat-2").unwrap().is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn removed_messages_do_not_keep_card_settings_or_use_a_forks_capacity() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = Room::new(vec![], RoomOptions::default());
        for _ in 0..3 { room.post_human("message", &|_| {}).await; }
        store.save_room("source", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        for seq in 0..3 { store.save_answer("source", &format!("{seq}:hosting"), "0a1b2c3d", serde_json::Map::new(), 0, 0).unwrap(); }
        store.fork_room("source", "short", Some(1), None).unwrap();
        assert_eq!(store.answers("short").unwrap().unwrap().cards.len(), 1);
        room.rewind(1);
        store.save_room("source", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        assert_eq!(store.answers("source").unwrap().unwrap().cards.len(), 1);
        assert!(store.save_answer("source", "2:hosting", "0a1b2c3d", serde_json::Map::new(), 0, 0).is_err(), "late settings for a removed message stay removed");
        room.clear();
        store.save_room("source", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        assert!(store.answers("source").unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn personal_steps_repair_a_torn_tail_and_preserve_complete_lines() {
        use std::io::Write;

        let root = temp();
        let store = Store::new(root.clone());
        let first = reply_steps("asst-1", 0, &["started"]);
        let latest = reply_steps("asst-1", 0, &["retried"]);
        let next = reply_steps("asst-1", 0, &["finished"]);
        store.append_personal_steps("asst-1", "pe-1", &first).unwrap();
        store.append_personal_steps("asst-1", "pe-1", &latest).unwrap();
        let path = root.join("personal/asst-1.steps.jsonl");
        let complete = std::fs::read(&path).unwrap();
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"\xff\n{\"eventId\":\"pe-2\",\"steps\":").unwrap();
        drop(file);

        let store = Store::new(root.clone());
        assert_eq!(store.personal_steps("asst-1", "pe-1").unwrap(), Some(latest.clone()));
        assert_eq!(store.personal_steps("asst-1", "pe-2").unwrap(), None);
        store.append_personal_steps("asst-1", "pe-2", &next).unwrap();
        assert_eq!(store.personal_steps("asst-1", "pe-1").unwrap(), Some(latest));
        assert_eq!(store.personal_steps("asst-1", "pe-2").unwrap(), Some(next));
        assert_eq!(store.personal_steps("asst-2", "pe-2").unwrap(), None);
        let repaired = std::fs::read(&path).unwrap();
        assert!(repaired.starts_with(&complete));
        assert_eq!(repaired[complete.len()..].split_inclusive(|&byte| byte == b'\n').count(), 2);
        assert!(repaired[complete.len()..].starts_with(b"\xff\n"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn personal_steps_command_reads_only_the_matching_published_reply() {
        let root = temp();
        let host = crate::Host::new(crate::HostPaths { data: root.clone(), downloads: None }, tokio::runtime::Handle::current());
        let mut document: crate::personal::PersonalDocument = serde_json::from_value(serde_json::json!({
            "version": 1,
            "assistants": [{
                "id": "asst-1", "hostId": "host", "name": "Alfred", "style": "", "profile": null,
                "allowedFolders": [], "paused": false, "revision": 0, "createdAt": 0,
                "counters": {"message": 1, "event": 1, "task": 0, "decision": 0},
                "messages": [{"id": "pm-1", "role": "assistant", "kind": "chat", "text": "Finished", "at": 1, "eventId": "pe-1"}],
                "events": [], "tasks": []
            }]
        })).unwrap();
        host.store().save_personal(&document).unwrap();
        let record = reply_steps("asst-1", 0, &["finished"]);
        assert!(host.append_personal_steps("../elsewhere", "pe-1", &record).is_err());
        assert!(host.append_personal_steps("asst-1", "../elsewhere", &record).is_err());
        host.append_personal_steps("asst-1", "pe-1", &record).unwrap();
        let command = |assistant: &str, event: &str| crate::Command::from_json(serde_json::json!({
            "cmd": "personal_steps", "args": {"assistantId": assistant, "eventId": event}
        })).unwrap();
        let unavailable = "Steps are no longer available.".to_owned();
        assert_eq!(host.call(command("asst-1", "pe-1")).await, Err(unavailable.clone()));

        document.assistants[0].messages[0].step_count = Some(1);
        host.store().save_personal(&document).unwrap();
        assert_eq!(host.call(command("asst-1", "pe-1")).await, Ok(serde_json::to_value(record).unwrap()));
        assert_eq!(host.call(command("asst-2", "pe-1")).await, Err(unavailable.clone()));
        assert_eq!(host.call(command("asst-1", "pe-2")).await, Err(unavailable));
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn reply_steps(by: &str, seq: usize, keys: &[&str]) -> apex_core::work_steps::ReplySteps {
        use apex_core::work_steps::{StepKind, StepStatus, WorkStep};
        let steps = keys.iter().map(|key| WorkStep {
            key: key.to_string(), parent: None, kind: if key.starts_with("helper") { StepKind::Helper } else { StepKind::Command },
            label: key.to_string(), folder: None, detail: String::new(), output: Some(format!("{key} output")),
            status: StepStatus::Done, exit_code: Some(0), duration_ms: Some(5), output_cut: false,
        }).collect();
        apex_core::work_steps::ReplySteps { by: apex_core::ParticipantId::new(by), seq, steps, todo: vec![], dropped: 0, timeline: vec![], outcome: None, timeline_cut: false }
    }

    async fn saved_room_with(store: &Store, id: &str, messages: usize) -> Room {
        let mut room = Room::new(vec![], RoomOptions::default());
        for _ in 0..messages { room.post_human("message", &|_| {}).await; }
        store.save_room(id, &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        room
    }

    fn saved(room: &Room) -> SavedRoom {
        SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }
    }

    fn reads(store: &Store) -> usize {
        store.room_reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[tokio::test]
    async fn saving_a_known_chat_does_not_read_it_again_and_writes_it_compactly() {
        let root = temp();
        let store = Store::new(root.clone());
        let room = saved_room_with(&store, "chat-1", 40).await;
        let mut next = saved(&room);
        let first = reads(&store);
        for n in 0..50 {
            next.snapshot.changes.push(apex_core::ChangeRecord {
                by: apex_core::ParticipantId::new("null"), path: format!("src/{n}.rs"), added: 1, removed: 0, seq: 40,
            });
            store.save_room("chat-1", &next).unwrap();
        }
        assert_eq!(reads(&store), first);
        assert_eq!(std::fs::read(store.room_path("chat-1")).unwrap(), serde_json::to_vec(&next).unwrap());
        assert_eq!(store.room("chat-1").unwrap().unwrap().snapshot.changes.len(), 50);
        // A restart reads it once.
        let reopened = Store::new(root.clone());
        reopened.save_room("chat-1", &next).unwrap();
        reopened.save_room("chat-1", &next).unwrap();
        assert_eq!(reads(&reopened), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_indented_chat_still_opens_and_shortening_a_counted_chat_still_prunes() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = saved_room_with(&store, "chat-1", 3).await;
        std::fs::write(store.room_path("chat-1"), serde_json::to_vec_pretty(&saved(&room)).unwrap()).unwrap();
        assert_eq!(store.room("chat-1").unwrap().unwrap().snapshot.transcript.len(), 3);
        store.save_room("chat-1", &saved(&room)).unwrap();
        for seq in 0..3 { store.save_answer("chat-1", &format!("{seq}:hosting"), "0a1b2c3d", serde_json::Map::new(), 0, 0).unwrap(); }
        let first = reads(&store);
        room.rewind(1);
        store.save_room("chat-1", &saved(&room)).unwrap();
        assert_eq!(store.answers("chat-1").unwrap().unwrap().cards.len(), 1);
        assert_eq!(reads(&store), first);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_replaced_chat_file_is_read_again_and_a_damaged_one_is_never_written_over() {
        let root = temp();
        let store = Store::new(root.clone());
        let short = saved_room_with(&store, "chat-1", 1).await;
        // Another writer leaves a longer chat, with settings on its last card.
        let other = Store::new(root.clone());
        saved_room_with(&other, "chat-1", 3).await;
        other.save_answer("chat-1", "2:hosting", "0a1b2c3d", serde_json::Map::new(), 0, 0).unwrap();
        let first = reads(&store);
        store.save_room("chat-1", &saved(&short)).unwrap();
        assert_eq!(reads(&store), first + 1);
        assert!(store.answers("chat-1").unwrap().is_none());

        let path = store.room_path("chat-1");
        std::fs::write(&path, "broken").unwrap();
        for _ in 0..2 { assert!(store.save_room("chat-1", &saved(&short)).is_err()); }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_save_is_followed_by_a_fresh_read() {
        let root = temp();
        let store = Store::new(root.clone());
        let room = saved_room_with(&store, "chat-1", 2).await;
        let first = reads(&store);
        store.fail_next_room_save();
        assert!(store.save_room("chat-1", &saved(&room)).is_err());
        store.save_room("chat-1", &saved(&room)).unwrap();
        assert_eq!(reads(&store), first + 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_counted_chat_is_put_back_when_its_permission_change_cannot_be_saved() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = saved_room_with(&store, "chat-1", 2).await;
        let path = store.room_path("chat-1");
        let before = std::fs::read(&path).unwrap();
        let first = reads(&store);
        room.post_human("one more", &|_| {}).await;
        let mut next = saved(&room);
        next.cwd = Some("/tmp".into());
        let manifest = crate::authority_file::fixture_path(&root.join(crate::legacy_import::ROOMS));
        store.before_next_manifest(move || {
            std::fs::remove_file(&manifest).unwrap();
            std::fs::create_dir(&manifest).unwrap();
        });
        assert!(store.save_room("chat-1", &next).is_err());
        assert_eq!(reads(&store), first + 1);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir(crate::authority_file::fixture_path(&root.join(crate::legacy_import::ROOMS))).unwrap();
        assert!(!store.saved_counts.lock().unwrap().contains_key("chat-1"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_counted_chat_without_its_manifest_entry_is_still_refused() {
        let root = temp();
        let store = Store::new(root.clone());
        let room = saved_room_with(&store, "chat-1", 1).await;
        store.forget_authority_held("chat-1").unwrap();
        assert_eq!(store.save_room("chat-1", &saved(&room)).unwrap_err(), UNVERIFIED_ROOM);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_deleted_chat_is_forgotten() {
        let root = temp();
        let store = Store::new(root.clone());
        saved_room_with(&store, "chat-1", 1).await;
        assert!(store.saved_counts.lock().unwrap().contains_key("chat-1"));
        store.delete_room("chat-1").unwrap();
        assert!(store.saved_counts.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn steps_are_indexed_by_reply_and_read_back_whole() {
        let root = temp();
        let store = Store::new(root.clone());
        assert!(store.steps_index("chat-1").unwrap().is_none());
        assert!(store.steps("chat-1", 1).unwrap().is_none());
        let first = reply_steps("null", 1, &["a", "helper-1", "b"]);
        let second = reply_steps("jigga", 3, &["c"]);
        store.save_steps("chat-1", &first).unwrap();
        store.save_steps("chat-1", &second).unwrap();
        let index = Store::new(root.clone()).steps_index("chat-1").unwrap().unwrap();
        assert_eq!(index.version, 1);
        assert_eq!(index.replies.keys().copied().collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!((index.replies[&1].by.as_str(), index.replies[&1].count, index.replies[&1].helpers), ("null", 3, 1));
        assert_eq!(store.steps("chat-1", 1).unwrap().unwrap(), first);
        assert_eq!(store.steps("chat-1", 3).unwrap().unwrap(), second);
        assert!(store.steps("chat-1", 2).unwrap().is_none());
        let on_disk = serde_json::to_value(&index).unwrap();
        assert_eq!(on_disk["replies"]["1"]["count"], 3);
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            for path in [store.steps_path("chat-1"), store.steps_index_path("chat-1")] {
                assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn checklist_only_reply_has_index_counts_and_legacy_entry_loads() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut record = reply_steps("bot", 1, &[]);
        record.todo = vec![
            apex_core::work_steps::TodoItem { text: "done".into(), status: apex_core::work_steps::TodoStatus::Completed },
            apex_core::work_steps::TodoItem { text: "next".into(), status: apex_core::work_steps::TodoStatus::Pending },
        ];
        store.save_steps("checklist", &record).unwrap();
        let entry = &store.steps_index("checklist").unwrap().unwrap().replies[&1];
        assert_eq!((entry.todo_count, entry.todo_completed), (2, 1));
        let old: StepsIndexEntry = serde_json::from_value(serde_json::json!({"by":"bot","count":0,"helpers":0,"offset":0,"len":1})).unwrap();
        assert_eq!((old.todo_count, old.todo_completed), (0, 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn terminal_progress_is_separate_from_reply_seq_and_clearable() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut record = reply_steps("bot", 0, &["compile"]);
        record.outcome = Some(apex_core::work_steps::TurnOutcome::Failed);
        store.save_live_progress("thread", &record).unwrap();
        let reopened = Store::new(root.clone());
        let loaded = reopened.live_progress("thread").unwrap();
        assert_eq!(loaded["bot"].seq, 0);
        assert_eq!(loaded["bot"].outcome, Some(apex_core::work_steps::TurnOutcome::Failed));
        assert!(reopened.steps_index("thread").unwrap().is_none(), "terminal progress has no invented reply index");
        reopened.clear_live_progress("thread", Some("bot")).unwrap();
        assert!(reopened.live_progress("thread").unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn truncate_and_fork_prune_steps() {
        let root = temp();
        let store = Store::new(root.clone());
        let mut room = saved_room_with(&store, "source", 4).await;
        store.save_steps("source", &reply_steps("null", 1, &["a"])).unwrap();
        store.save_steps("source", &reply_steps("null", 3, &["b", "c"])).unwrap();
        store.fork_room("source", "fork", Some(2), None).unwrap();
        let fork = store.steps_index("fork").unwrap().unwrap();
        assert_eq!(fork.replies.keys().copied().collect::<Vec<_>>(), vec![1]);
        assert_eq!(store.steps("fork", 1).unwrap().unwrap(), reply_steps("null", 1, &["a"]));
        assert_eq!(store.steps_index("source").unwrap().unwrap().replies.len(), 2, "the source keeps its own");

        room.rewind(2);
        store.save_room("source", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        let source = store.steps_index("source").unwrap().unwrap();
        assert_eq!(source.replies.keys().copied().collect::<Vec<_>>(), vec![1]);
        assert_eq!(store.steps("source", 1).unwrap().unwrap(), reply_steps("null", 1, &["a"]));
        assert!(store.steps("source", 3).unwrap().is_none());
        // A later reply at a removed seq gets its own record.
        store.save_steps("source", &reply_steps("jigga", 3, &["d"])).unwrap();
        assert_eq!(store.steps("source", 3).unwrap().unwrap(), reply_steps("jigga", 3, &["d"]));

        room.clear();
        store.save_room("source", &SavedRoom { mounts: vec![], cwd: None, snapshot: room.snapshot() }).unwrap();
        assert!(store.steps_index("source").unwrap().is_none());
        assert!(!store.steps_path("source").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn steps_file_removed_with_room() {
        let root = temp();
        let store = Store::new(root.clone());
        saved_room_with(&store, "chat-1", 2).await;
        store.save_steps("chat-1", &reply_steps("null", 1, &["a"])).unwrap();
        store.delete_room("chat-1").unwrap();
        assert!(!store.steps_path("chat-1").exists());
        assert!(!store.steps_index_path("chat-1").exists());

        let saved = SavedRoom { mounts: vec![], cwd: None, snapshot: Room::new(vec![], RoomOptions::default()).snapshot() };
        store.save_steps("leftover", &reply_steps("null", 1, &["a"])).unwrap();
        std::fs::remove_file(store.steps_index_path("leftover")).unwrap();
        assert!(store.import_room("leftover", &saved).is_err(), "a leftover steps file keeps the id taken");
        assert!(store.room("leftover").unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ended_turns_are_saved_beside_replies_read_back_by_position_and_cut_like_replies_on_a_fork() {
        let root = std::env::temp_dir().join(format!("apex-ended-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::new(root.clone());
        store.save_steps("t", &reply_steps("null", 1, &["a"])).unwrap();
        let mut failed = reply_steps("jigga", 3, &["b"]);
        failed.outcome = Some(apex_core::work_steps::TurnOutcome::Failed);
        let mut stopped = reply_steps("null", 6, &["c", "d"]);
        stopped.outcome = Some(apex_core::work_steps::TurnOutcome::Stopped);
        store.save_ended_steps("t", &failed).unwrap();
        store.save_ended_steps("t", &stopped).unwrap();
        let index = store.steps_index("t").unwrap().unwrap();
        assert_eq!(index.replies.len(), 1, "replies are untouched");
        assert_eq!(index.ended.iter().map(|e| (e.seq, e.outcome, e.entry.count)).collect::<Vec<_>>(), vec![(3, apex_core::work_steps::TurnOutcome::Failed, 1), (6, apex_core::work_steps::TurnOutcome::Stopped, 2)]);
        assert_eq!(store.ended_steps("t", 0).unwrap().unwrap(), failed);
        assert_eq!(store.ended_steps("t", 1).unwrap().unwrap(), stopped);
        assert_eq!(store.ended_steps("t", 2).unwrap(), None);
        // An index saved before ended turns existed still loads.
        let old: StepsIndex = serde_json::from_str(r#"{"version":1,"replies":{}}"#).unwrap();
        assert!(old.ended.is_empty());
        // A fork cut at seq 5 keeps the failed turn (3) and drops the stopped one (6), with offsets rewritten.
        store.fork_room_steps_for_test("t", "fork", 5).unwrap();
        let forked = store.steps_index("fork").unwrap().unwrap();
        assert_eq!(forked.ended.len(), 1);
        assert_eq!(store.ended_steps("fork", 0).unwrap().unwrap(), failed);
        assert_eq!(store.steps("fork", 1).unwrap().unwrap().by.to_string(), "null");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_damaged_steps_index_is_reported_and_never_written_over() {
        let root = temp();
        let store = Store::new(root.clone());
        store.save_steps("chat-1", &reply_steps("null", 1, &["a"])).unwrap();
        let path = store.steps_index_path("chat-1");
        std::fs::write(&path, "broken").unwrap();
        assert!(store.steps_index("chat-1").is_err());
        assert!(store.save_steps("chat-1", &reply_steps("null", 2, &["b"])).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_damaged_card_settings_file_is_reported_and_never_written_over() {
        let root = temp();
        let store = Store::new(root.clone());
        store.save_answer("chat-1", "1:a", "0a1b2c3d", serde_json::Map::new(), 0, 0).unwrap();
        let path = store.answers_path("chat-1");
        std::fs::write(&path, "broken").unwrap();
        assert!(store.answers("chat-1").is_err());
        assert!(store.save_answer("chat-1", "1:a", "0a1b2c3d", serde_json::Map::new(), 1, 0).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_damaged_artifacts_file_is_reported_not_emptied() {
        let root = temp();
        let store = Store::new(root.clone());
        store.save_artifacts("chat-1", &serde_json::json!({"version":1,"artifacts":[]})).unwrap();
        let path = store.artifacts_path("chat-1");
        std::fs::write(&path, "broken").unwrap();
        assert!(store.artifacts("chat-1").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn corrupted_session_is_reported_and_preserved() {
        let root = temp();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("session.json"), "broken saved file").unwrap();
        assert!(Store::new(root.clone()).session().is_err());
        assert_eq!(std::fs::read_to_string(root.join("session.json")).unwrap(), "broken saved file");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn monitors_round_trip_after_store_restart_and_corruption_is_reported() {
        let root = temp();
        let store = Store::new(root.clone());
        assert!(store.monitors().unwrap().is_none());
        let monitor = crate::monitor::ProjectMonitor::new(
            "ws".into(), "conversation".into(), "/repo".into(), "host".into(), "profile".into(),
            "Continue the task".into(), vec![], vec![], 1234,
        );
        let document = crate::monitor::MonitorDocument { version: 1, monitors: vec![monitor] };
        store.save_monitors(&document).unwrap();
        let reopened = Store::new(root.clone());
        assert_eq!(reopened.monitors().unwrap().unwrap().monitors[0].conversation_id, "conversation");
        std::fs::write(root.join("monitor.json"), "broken").unwrap();
        assert!(reopened.monitors().is_err());
        assert_eq!(std::fs::read_to_string(root.join("monitor.json")).unwrap(), "broken");
        std::fs::remove_dir_all(root).unwrap();
    }
}
