//! Runtime scheduling, separate from the durable room. A slot serializes one
//! participant; the transcript lock is held only for request/settle phases.
mod command_turns;
mod delegation;
use command_turns::CommandTurns;
use delegation::{AssignedWorkers, DelegatedAssignment, Delegations};
pub use delegation::{AssignedWorkersHandle, DelegationCompletion, MakeCopy};
use crate::room::{progress_event, RoomApprover};
use crate::{
    Access, ApprovalDesk, ChangeRecord, Participant, ParticipantId, Progress, Room, RoomEvent, Speaker,
    GeneratedUiCapability, TurnPolicy, TurnRequest,
};
use futures::lock::Mutex as AsyncMutex;
use futures::{
    channel::oneshot,
    future::{BoxFuture, Shared},
    FutureExt,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub const DECK_ASKS: &str = "When the user has a genuine optional coding decision, you may end your reply with exactly one plain-text line: Deck asks: <question>? | <label>. For example: Deck asks: Add a timestamp to diagnose the delay? | Add diagnostic logging. When you need the person to choose between 2 to 4 options for one decision that is theirs (scope, design, their devices or accounts, or spending money), put the options in that line instead of prose: Deck asks: <question>? | <label> | <label>. For example: Deck asks: Which layout should the phone card use? | Stacked rows (Recommended) | Two columns. You may mark one label (Recommended). Decide everything else yourself and say what you chose. Never list next steps or suggestions as labels. Use 8–160 characters for the question and 2–40 for each label, and keep the labels different. The answer is sent back to you as a one-turn request. Use no backticks, extra pipes, or Git/Host actions such as push, merge, ship, pull request or cancel. Place this line immediately before any Deck built, Deck ship or Deck review passed receipt. Omit it for ordinary answers.";
pub const DECK_ASKS_FULL: &str = "When the person must make a decision that belongs to them (scope, design, their devices or accounts, spending money, or deleting their data), you may end your reply with exactly one plain-text line: Deck asks: <question>? | <label>. For example: Deck asks: Show the new setting on the phone too? | Show it on the phone. When you need them to choose between 2 to 4 options for one such decision, put the options in that line instead of prose: Deck asks: <question>? | <label> | <label>. For example: Deck asks: Which layout should the phone card use? | Stacked rows (Recommended) | Two columns. You may mark one label (Recommended). Decide everything else yourself and say what you chose. Never list next steps or suggestions as labels. Never use it to ask whether to do the next step of the task; at Full access, do that step. Use 8–160 characters for the question and 2–40 for each label, and keep the labels different. The answer is sent back to you as a one-turn request. Use no backticks, extra pipes, or Git/Host actions such as push, merge, ship, pull request or cancel. Place this line immediately before any Deck built, Deck ship or Deck review passed receipt. Omit it for ordinary answers.";

type Prepared = (Arc<dyn Participant>, TurnRequest, usize, Arc<ApprovalDesk>);

type Sink<'a> = &'a (dyn Fn(RoomEvent) + Send + Sync);
type Ready = Shared<BoxFuture<'static, ()>>;
static NEXT_WRITE_OWNER: AtomicU64 = AtomicU64::new(1);
struct Slot {
    tail: Mutex<Ready>,
    // Ordinary room Stop must also reach a turn with its own cancellation flag.
    active_stop: Mutex<std::sync::Weak<PostState>>,
    stop: Arc<AtomicBool>,
    generation: AtomicU64,
    /// Workers replaced by an access change while a turn was reserved. Each
    /// must be stopped before this participant's next turn may start.
    retiring: Mutex<Vec<Arc<dyn Participant>>>,
    /// One retirement at a time, so a turn never starts while another task is
    /// still stopping the old worker.
    retire_lock: AsyncMutex<()>,
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            active_stop: Mutex::default(),
            tail: Mutex::new(futures::future::ready(()).boxed().shared()),
            stop: Arc::default(),
            generation: AtomicU64::default(),
            retiring: Mutex::default(),
            retire_lock: AsyncMutex::new(()),
        }
    }
}
struct GrantedPrint {
    scope: crate::PrintScope,
    profile: crate::ParticipantConfig,
    prompt: String,
}

impl GrantedPrint {
    fn matches(&self, config: &crate::ParticipantConfig) -> bool {
        let mut config = config.clone();
        // The room has independent saved access. The grant ceiling belongs to the profile.
        config.access = self.profile.access;
        config == self.profile && self.scope.supports(&config.backend) && self.scope.within_profile(config.access)
    }
}

/// Hold the shared editor across admission. Cancellation releases it before
/// any provider operation runs.
struct ReservedEditor {
    editor: Arc<Mutex<Option<ParticipantId>>>,
    held: bool,
}
impl Drop for ReservedEditor {
    fn drop(&mut self) {
        if self.held { *self.editor.lock().unwrap() = None; }
    }
}

/// A one-way stop for the original recipients of a single post. Never
/// touches the participant slot or later posts, even in the same room.
#[derive(Clone)]
pub struct PostStop(Arc<PostState>);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOutcome {
    Succeeded,
    Failed,
    Stopped,
    CleanupIncomplete,
}
struct PostState {
    expected: crate::ParticipantConfig,
    stop: Arc<AtomicBool>,
    // A successful turn can also be a deliberate pass with no message.
    result: Mutex<Option<PostOutcome>>,
}
impl PostStop {
    pub fn cancel(&self) {
        let result = self.0.result.lock().unwrap();
        if result.is_none() { self.0.stop.store(true, Ordering::SeqCst); }
    }

    pub fn outcome(&self) -> Option<PostOutcome> { *self.0.result.lock().unwrap() }

    fn finish(&self, succeeded: bool, cleanup_incomplete: bool) {
        let mut result = self.0.result.lock().unwrap();
        if result.is_some() { return; }
        *result = Some(if cleanup_incomplete {
            PostOutcome::CleanupIncomplete
        } else if self.0.stop.load(Ordering::SeqCst) {
            PostOutcome::Stopped
        } else if succeeded {
            PostOutcome::Succeeded
        } else {
            PostOutcome::Failed
        });
    }
}

struct Ticket {
    post_stop: Option<PostStop>,
    review_profile: Option<crate::ParticipantConfig>,
    grant: Option<GrantedPrint>,
    reserved_editor: Option<ReservedEditor>,
    id: ParticipantId,
    slot: Arc<Slot>,
    generation: u64,
    previous: Ready,
    finished: Ready,
    release: Option<oneshot::Sender<()>>,
    origin: Option<(String, Arc<AtomicBool>, bool)>,
    copy_preflight: Option<Result<PathBuf, String>>,
}
impl Ticket {
    fn scoped_stop(&self) -> Option<&Arc<AtomicBool>> {
        self.post_stop.as_ref().map(|token| &token.0.stop).or_else(|| self.origin.as_ref().map(|(_, stop, _)| stop))
    }
    // Caller holds the slots lock. A scoped cancellation can never be
    // cleared by a later start on the same participant.
    fn activate(&self) {
        *self.slot.active_stop.lock().unwrap() = self.post_stop.as_ref()
            .map(|token| Arc::downgrade(&token.0)).unwrap_or_default();
        self.slot.stop.store(false, Ordering::SeqCst);
    }

    /// Copy creation and the room's device grants belong to ordinary room turns.
    fn uses_room_capabilities(&self) -> bool {
        self.review_profile.is_none() && self.grant.is_none()
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(token) = &self.post_stop {
            token.finish(false, false);
        }
        if let Some(release) = self.release.take() {
            let _ = release.send(());
        }
    }
}
/// The participant stop generations at the start of a goal turn. A mention
/// in its reply is still part of that turn, even though it runs in a new batch.
pub struct HelperScope(HashMap<ParticipantId, u64>);

impl HelperScope {
    /// Compare generations captured at reservation, under the same slots lock
    /// as Stop. A later Stop still invalidates the ticket at execution time.
    pub fn admit(&self, mut batch: TurnBatch, capacity: usize) -> Option<TurnBatch> {
        batch.tickets.retain(|ticket| self.0.get(&ticket.id) == Some(&ticket.generation));
        batch.tickets.truncate(capacity);
        (!batch.tickets.is_empty()).then_some(batch)
    }
}

/// A chain owns its reservation from human-message acceptance until all hops
/// finish. Dropping a chain also releases the room-wide busy reservation.
pub struct TurnBatch {
    client_message_id: Option<String>,
    tickets: Vec<Ticket>,
    /// Isolated children keep the checkout reserved through their own fold/cleanup.
    checkout: Arc<Mutex<Option<crate::WriteLease>>>,
    /// Serializes this batch's write-gate acquisitions; see `acquire_write`.
    write_admission: Arc<AsyncMutex<()>>,
    human_dispatch: bool,
    assignment: Option<DelegatedAssignment>,
    assigned_workers: AssignedWorkers,
    hop_targets: Option<Vec<ParticipantId>>,
    sequential: bool,
    limit: Option<usize>,
    pending: Arc<AtomicUsize>,
    generations: HashMap<ParticipantId, u64>,
    /// Room-wide Stop count when this chain began. An agent added after the
    /// chain began may still be reached by a hop, unless Stop came between.
    stop_all: u64,
    write_owner: String,
    retained_owner: bool,
    answers: bool,
    generated_ui: GeneratedUiCapability,
    reply_decisions: bool,
    telemetry_layer: crate::telemetry_layer::TelemetryLayerMode,
    agents_open_pull_requests: bool,
    auto_compact: bool,
    runner_context: Option<(String, bool)>,
    runner_delegation: bool,
    /// Per-batch cancel flag so cancelling a helper batch never interrupts
    /// an unrelated user turn sharing the same participant slot.
    cancel: Arc<AtomicBool>,
    /// A sole human request may get one private follow-up if the reply
    /// explicitly leaves work unfinished. Kept separate from runner context.
    direct_request: Option<(ParticipantId, String, usize)>,
    /// Per-turn access clamp (used by `apex -p` print mode); never mutates saved participant access.
    access_override: Option<Access>,
    /// Upper transcript sequence bound captured when this batch was accepted,
    /// isolating queued turns from prompts appended after them.
    input_cutoff: Option<usize>,
    /// Transcript sequences of bot replies produced by earlier steps/waves in
    /// this same batch so sequential turns and bot hops still see them.
    hop_seqs: Vec<usize>,
}
impl TurnBatch {
    /// Reserve a cancellation handle for each named worker. Do not let
    /// an unattended request grow a second set of recipients via hops.
    pub fn bind_post_stops(&mut self, profiles: &[crate::ParticipantConfig]) -> Result<Vec<PostStop>, String> {
        if self.tickets.len() != profiles.len() || self.tickets.iter().zip(profiles)
            .any(|(ticket, profile)| ticket.id != profile.id || ticket.origin.is_some() || ticket.post_stop.is_some()) {
            return Err("Changed recipients for this post".into());
        }
        self.limit = Some(0);
        Ok(self.tickets.iter_mut().zip(profiles).map(|(ticket, profile)| {
            let token = PostStop(Arc::new(PostState {
                expected: profile.clone(),
                stop: Arc::default(),
                result: Mutex::new(None),
            }));
            ticket.post_stop = Some(token.clone());
            token
        }).collect())
    }

    pub fn input_cutoff(&self) -> Option<usize> { self.input_cutoff }

    pub fn limit_hops_to_recipients(mut self) -> Self {
        self.hop_targets = Some(self.recipients());
        self
    }

    /// A client capability belongs to this chain, including queued turns and
    /// bot-to-bot hops. A concurrent client cannot overwrite it.
    pub fn with_answer_guidance(mut self, answers: Option<bool>, generated_ui: GeneratedUiCapability) -> Self {
        self.answers = answers.unwrap_or(true);
        self.generated_ui = generated_ui;
        self
    }
    fn request_for(&self, room: &Room, id: &ParticipantId) -> Option<(Arc<dyn Participant>, TurnRequest, usize)> {
        room.request_for_turn(id, self.answers, self.generated_ui, self.access_override,
            self.input_cutoff, &self.hop_seqs, self.assignment.is_some())
    }
    /// Per-turn clamp, independent of the saved participant config.
    pub fn access_override(&self) -> Option<Access> {
        self.access_override
    }
    /// Honor an explicit one-turn decision, including private continuation attempts.
    pub fn single_reply(mut self) -> Self {
        self.limit = Some(0);
        self.direct_request = None;
        self
    }
    /// Bind the selected reviewer's exact configuration across the FIFO wait.
    pub fn read_only_review(mut self, profile: crate::ParticipantConfig, instructions: &str) -> Self {
        for ticket in &mut self.tickets {
            ticket.review_profile = Some(profile.clone());
        }
        self.single_reply().with_runner_context(instructions.into(), false)
    }
    pub fn with_reply_decisions(mut self, enabled: bool) -> Self {
        self.reply_decisions = enabled;
        self
    }
    /// The Emoji Telemetry & Simplification layer for this chain. Off adds nothing.
    pub fn with_telemetry_layer(mut self, mode: crate::telemetry_layer::TelemetryLayerMode) -> Self {
        self.telemetry_layer = mode;
        self
    }
    /// Whether Full-access agents are told to open pull requests themselves.
    pub fn with_agents_open_pull_requests(mut self, enabled: bool) -> Self {
        self.agents_open_pull_requests = enabled;
        self
    }
    /// Whether to automatically compact overflowing context and retry once mid-turn.
    pub fn with_auto_compact(mut self, enabled: bool) -> Self {
        self.auto_compact = enabled;
        self
    }
    /// Private host-supplied continuation context, bound to this batch only.
    pub fn with_runner_context(mut self, context: String, read_only: bool) -> Self {
        self.runner_context = Some((context, read_only));
        self.limit = Some(0);
        self.sequential = true;
        self
    }
    /// Allow this runner turn to delegate subtasks to teammates via `task delegate`.
    pub fn with_runner_delegation(mut self) -> Self {
        self.runner_delegation = true;
        self
    }
    pub fn helper_scope(&self) -> HelperScope {
        HelperScope(self.generations.clone())
    }
    /// Handle for stopping only still-running delegated children of this batch.
    pub fn assigned_workers_handle(&self) -> AssignedWorkersHandle {
        self.assigned_workers.handle()
    }
    /// Cancel only this batch without affecting earlier or later turns on its participants.
    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
    /// Whether this chain asked for interactive-answer guidance.
    pub fn answers(&self) -> bool { self.answers }
    /// Only the original post owns finalization of the client's receipt.
    /// Worker replies use the same ID internally for transcript correlation.
    pub fn client_message_id(&self) -> Option<&str> {
        if self.is_delegated() { None } else { self.client_message_id.as_deref() }
    }
    pub fn is_delegated(&self) -> bool { self.assignment.is_some() }
    /// Who this batch runs, in order (one id for an assignment).
    pub fn recipients(&self) -> Vec<ParticipantId> { self.tickets.iter().map(|t| t.id.clone()).collect() }
    /// Host takes this acknowledgment before running a child and sends its
    /// persistence result. Direct core callers acknowledge on provider settlement.
    pub fn take_delegation_completion(&mut self) -> Option<DelegationCompletion> {
        self.assignment.as_mut()?.completion.take()
    }
}
impl Drop for TurnBatch {
    fn drop(&mut self) {
        self.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

pub enum HeldWorkPost {
    Ready(TurnBatch),
    Busy,
    Stale,
}

/// Host work that must finish before a participant starts, such as the file
/// checkpoint its Retry goes back to. The turn awaits it: work that blocks
/// belongs on another thread, so the one polling the turn stays free.
pub trait TurnStartHook: Send + Sync {
    fn before_turn<'a>(&'a self, id: &'a ParticipantId) -> BoxFuture<'a, ()>;
}
/// Paired host lifecycle work after the scheduler decides effective access.
/// The returned lease is dropped on every completion, error or cancellation.
pub trait TurnLifecycleHook: Send + Sync {
    fn revoke(&self, _id: Option<&ParticipantId>) {}
    fn on_retired(&self, _id: &ParticipantId) {}
    fn start<'a>(&'a self, id: &'a ParticipantId, request: &'a mut TurnRequest, access: Access) -> BoxFuture<'a, Option<Box<dyn Send>>>;
}
/// Supplies read-only summarizer candidates when auto-compact triggers mid-turn.
pub trait AutoCompactHook: Send + Sync {
    fn summarizers(&self, room: &Room) -> Vec<Arc<dyn Participant>>;
}
/// Where an agent's turn runs instead of the shared folder: its copy, or its
/// task folder when `task_branch` names the branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyGrant {
    pub path: PathBuf,
    pub task_branch: Option<String>,
}
pub trait CopyProvider: Send + Sync {
    fn copy_for<'a>(&'a self, id: &'a ParticipantId) -> BoxFuture<'a, Result<PathBuf, String>>;
    fn turn_finished<'a>(&'a self, id: &'a ParticipantId, cancelled: bool, stop: Arc<AtomicBool>) -> BoxFuture<'a, ()>;
    fn active_copy<'a>(&'a self, _id: &'a ParticipantId) -> BoxFuture<'a, Option<CopyGrant>> {
        Box::pin(async move { None })
    }
}
#[derive(Clone)]
pub struct ConcurrentRoom {
    retired: Arc<AtomicBool>,
    room: Arc<AsyncMutex<Room>>,
    slots: Arc<Mutex<HashMap<ParticipantId, Arc<Slot>>>>,
    /// Bumped by a room-wide Stop, under the `slots` lock.
    stop_all: Arc<AtomicU64>,
    pending: Arc<AtomicUsize>,
    editor: Arc<Mutex<Option<ParticipantId>>>,
    write_gate: Option<crate::CheckoutWriteGate>,
    write_owner: Option<String>,
    cleanup_holds: Arc<Mutex<HashMap<ParticipantId, (String, bool)>>>,
    turn_start: Option<Arc<dyn TurnStartHook>>,
    turn_lifecycle: Option<Arc<dyn TurnLifecycleHook>>,
    auto_compact_hook: Option<Arc<dyn AutoCompactHook>>,
    copies: Option<Arc<dyn CopyProvider>>,
    delegations: Delegations,
    command_turns: CommandTurns,
    voice_requests: VoiceRequests,
}
/// Request-scoped turns (voice and print mode): who asked, the words, and
/// their stop, active, and done flags. `active` is true only while this turn
/// owns the participant slot so cancelling a queued request never revokes an
/// earlier active turn's lifecycle lease.
struct RequestEntry {
    participant: ParticipantId,
    text: String,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}
type VoiceRequests = Arc<Mutex<HashMap<String, RequestEntry>>>;

impl ConcurrentRoom {
    pub fn new(room: Room) -> Self {
        Self {
            room: Arc::new(AsyncMutex::new(room)),
            slots: Arc::default(),
            stop_all: Arc::default(),
            pending: Arc::default(),
            retired: Arc::default(),
            editor: Arc::default(),
            write_gate: None,
            write_owner: None,
            cleanup_holds: Arc::default(),
            turn_start: None,
            turn_lifecycle: None,
            auto_compact_hook: None,
            copies: None,
            delegations: Delegations::default(),
            command_turns: CommandTurns::default(),
            voice_requests: Arc::default(),
        }
    }
    /// Attach a provider for per-bot workspace copies.
    pub fn with_copies(mut self, copies: Arc<dyn CopyProvider>) -> Self {
        self.copies = Some(copies);
        self
    }
    /// Access the editor slot reservation.
    pub fn editor_handle(&self) -> Arc<Mutex<Option<ParticipantId>>> {
        Arc::clone(&self.editor)
    }
    /// Await `hook` before each participant starts a turn.
    pub fn with_turn_start(mut self, hook: Arc<dyn TurnStartHook>) -> Self {
        self.turn_start = Some(hook);
        self
    }
    pub fn with_turn_lifecycle(mut self, hook: Arc<dyn TurnLifecycleHook>) -> Self {
        self.turn_lifecycle = Some(hook);
        self
    }
    pub fn with_auto_compact_hook(mut self, hook: Arc<dyn AutoCompactHook>) -> Self {
        self.auto_compact_hook = Some(hook);
        self
    }
    /// Attach the host's checkout-wide gate. `owner` is a stable task id;
    /// omit it for ordinary manual batches, which get unique transient owners.
    pub fn with_write_gate(mut self, gate: crate::CheckoutWriteGate, owner: Option<String>) -> Self {
        self.write_gate = Some(gate);
        self.write_owner = owner;
        self
    }
    pub fn room(&self) -> Arc<AsyncMutex<Room>> {
        self.room.clone()
    }
    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::SeqCst) != 0
    }
    pub fn has_cleanup_holds(&self) -> bool { !self.cleanup_holds.lock().unwrap().is_empty() }
    /// Retire only between turns, with persistence under the admission lock.
    /// A stale handle cannot admit another post after this succeeds.
    pub fn retire_if_idle<T>(&self, persist: impl FnOnce(&Room) -> Result<T, String>) -> Result<T, String> {
        let room = self.room.try_lock().ok_or("room-busy: Wait for the current turn to finish.")?;
        if self.busy() || !self.cleanup_holds.lock().unwrap().is_empty() { return Err("room-busy: Wait for the current turn to finish.".into()); }
        if self.retired.load(Ordering::SeqCst) { return Err("The chat folder changed. Reopen the chat.".into()); }
        let result = persist(&room)?;
        self.retired.store(true, Ordering::SeqCst);
        Ok(result)
    }
    fn check_open(&self) -> Result<(), String> {
        if self.retired.load(Ordering::SeqCst) { Err("The chat folder changed. Reopen the chat.".into()) } else { Ok(()) }
    }
    /// Release a cleanup hold only after the caller has verified that every
    /// process owned by this participant has stopped. Durable task owners are
    /// left to the host task lifecycle; transient manual owners are released.
    pub fn release_cleanup_hold(&self, id: &ParticipantId) -> bool {
        if self.busy() { return false; }
        let mut holds = self.cleanup_holds.lock().unwrap();
        let Some((owner, durable)) = holds.remove(id) else { return false; };
        let owner_still_held = holds.values().any(|(other, _)| other == &owner);
        drop(holds);
        {
            let mut editor = self.editor.lock().unwrap();
            if editor.as_ref() == Some(id) { *editor = None; }
        }
        if !durable && !owner_still_held {
            if let Some(gate) = &self.write_gate { gate.release(&owner); }
        }
        true
    }
    pub async fn targets(&self, text: &str) -> Vec<ParticipantId> {
        self.room.lock().await.resolve_targets(text)
    }
    fn slot(&self, id: &ParticipantId) -> Arc<Slot> {
        self.slots
            .lock()
            .unwrap()
            .entry(id.clone())
            .or_default()
            .clone()
    }
    pub fn participant_slot_busy(&self, id: &ParticipantId) -> bool {
        let slot = self.slot(id);
        let tail = slot.tail.lock().unwrap().clone();
        tail.now_or_never().is_none()
    }
    /// Wait outside the room mutex. Admission rechecks the pause and the slot
    /// after the currently reserved turns finish.
    pub async fn wait_for_participant_slot(&self, id: &ParticipantId) {
        let tail = self.slot(id).tail.lock().unwrap().clone();
        tail.await;
    }
    /// Queue `old` to stop once this participant's reserved turns let go of
    /// it. Returns false when no turn is reserved; the caller retires it now.
    /// The running turn keeps `old`; the next turn waits for it to stop.
    pub fn retire_after_turn(&self, id: &ParticipantId, old: Arc<dyn Participant>) -> bool {
        let slot = self.slot(id);
        let mut retiring = slot.retiring.lock().unwrap();
        let reserved = slot.tail.lock().unwrap().clone().now_or_never().is_none();
        if !reserved && retiring.is_empty() { return false; }
        if !retiring.iter().any(|queued| Arc::ptr_eq(queued, &old)) { retiring.push(old); }
        true
    }
    pub fn retirement_pending(&self, id: &ParticipantId) -> bool {
        !self.slot(id).retiring.lock().unwrap().is_empty()
    }
    /// Stop every queued old worker at a turn boundary. The cleanup takes its
    /// own place in this participant's queue, so no turn is running or can
    /// start while it stops workers. A turn queued ahead of it retires them
    /// itself before it starts.
    pub async fn retire_when_idle(&self, id: &ParticipantId) -> Result<bool, String> {
        let slot = self.slot(id);
        let boundary = {
            let _slots = self.slots.lock().unwrap();
            let generation = slot.generation.load(Ordering::SeqCst);
            Self::reserve(id.clone(), slot.clone(), generation)
        };
        boundary.previous.clone().await;
        let result = self.retire_pending(id, &slot).await;
        drop(boundary);
        result
    }
    async fn retire_pending(&self, id: &ParticipantId, slot: &Slot) -> Result<bool, String> {
        let _serial = slot.retire_lock.lock().await;
        let mut retired = false;
        loop {
            let Some(old) = slot.retiring.lock().unwrap().first().cloned() else { break; };
            if let Some(hook) = &self.turn_lifecycle {
                hook.revoke(Some(id));
            }
            if let Err(why) = old.cancel_active_turn().await {
                return Err(format!("Could not stop the old process tree for {}: {why}", old.config().display_name));
            }
            slot.retiring.lock().unwrap().retain(|queued| !Arc::ptr_eq(queued, &old));
            retired = true;
        }
        if retired {
            if let Some(hook) = &self.turn_lifecycle {
                hook.on_retired(id);
            }
        }
        Ok(retired)
    }
    fn reserve(id: ParticipantId, slot: Arc<Slot>, generation: u64) -> Ticket {
        let (release, done) = oneshot::channel();
        let finished = async move { let _ = done.await; }.boxed().shared();
        let previous = {
            let mut tail = slot.tail.lock().unwrap();
            let previous = tail.clone();
            let predecessor = previous.clone();
            let release = finished.clone();
            // Even a dropped/unstarted ticket must wait for its predecessor
            // before allowing the following ticket through.
            *tail = async move {
                predecessor.await;
                release.await;
            }
            .boxed()
            .shared();
            previous
        };
        Ticket {
            post_stop: None,
            id,
            slot,
            generation,
            previous,
            finished,
            release: Some(release),
            origin: None,
            grant: None,
            reserved_editor: None,
            review_profile: None,
            copy_preflight: None,
        }
    }
    pub async fn begin_post(
        &self,
        text: &str,
        targets: Option<Vec<ParticipantId>>,
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        self.begin_post_with_speaker(Speaker::Human, text, targets, sink).await
    }

    /// The room mutex arbitrates posts and fencing. Commit saves both the
    /// human message and its running claim before a provider can be scheduled.
    pub async fn begin_client_post(
        &self, text: &str, targets: Option<Vec<ParticipantId>>, request_id: String,
        voice: bool, hops: Option<usize>,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<(Option<TurnBatch>, crate::ClientMessageRecord), String> {
        self.begin_client_post_keeping_default(text, targets, request_id, voice, hops, false, commit, sink).await
    }

    pub async fn begin_client_post_keeping_default(
        &self, text: &str, targets: Option<Vec<ParticipantId>>, request_id: String,
        voice: bool, hops: Option<usize>, keep_default: bool,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<(Option<TurnBatch>, crate::ClientMessageRecord), String> {
        self.begin_client_post_with_skills(text, vec![], targets, request_id, voice, hops, keep_default, commit, sink).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn begin_client_post_with_skills(
        &self, text: &str, skills: Vec<String>, targets: Option<Vec<ParticipantId>>, request_id: String,
        voice: bool, hops: Option<usize>, keep_default: bool,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<(Option<TurnBatch>, crate::ClientMessageRecord), String> {
        let mut room = self.room.lock().await;
        self.check_open()?;
        // Check the tombstone before resolving recipients: removed bots and
        // later roster edits cannot make an old request executable again.
        if let Some(record) = room.client_message(&request_id) {
            if record.state == crate::ClientMessageState::Fenced { return Err("this message moved to another machine".into()); }
            if record.request.as_ref().is_some_and(|prior| !prior.matches_text(text) || prior.voice != voice || !prior.matches_skills(&skills) || targets.as_ref().is_some_and(|ids| ids != &prior.targets)) { return Err("client message ID reused with different content".into()); }
            return Ok((None, record.clone()));
        }
        let targets = targets.unwrap_or_else(|| room.resolve_targets(text));
        if targets.iter().any(|id| !room.has(id)) { return Err("a message recipient is no longer in this room".into()); }
        let mut unique = Vec::new();
        for id in targets { if !unique.contains(&id) { unique.push(id); } }
        if voice && unique.len() != 1 { return Err("voice requires one recipient".into()); }
        let message = room.accept_client_message_with_skills(&request_id, text, skills, unique.clone(), voice, keep_default, commit)?.expect("new request accepted");
        let record = room.client_message(&request_id).unwrap().clone();
        let mut batch = self.client_post_batch(&room, &message, unique.clone(), request_id.clone(), voice, hops);
        if voice {
            let stop = Arc::new(AtomicBool::new(false));
            self.voice_requests.lock().unwrap().insert(request_id.clone(), RequestEntry {
                participant: unique[0].clone(),
                text: text.into(),
                stop: stop.clone(),
                active: Arc::new(AtomicBool::new(false)),
                done: Arc::new(AtomicBool::new(false)),
            });
            batch.tickets[0].origin = Some((request_id, stop, true));
        }
        sink(RoomEvent::MessageAdded { message });
        Ok((Some(batch), record))
    }

    /// Commit the held head and its running receipt together under the room lock.
    /// A previous ticket can still be settling after Stop; leave the draft on
    /// disk until this participant can accept it.
    pub async fn begin_held_work_post(
        &self,
        participant: &ParticipantId,
        pause_id: &str,
        held_id: &str,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<HeldWorkPost, String> {
        let mut room = self.room.lock().await;
        self.check_open()?;
        let is_head = room.participant_holds().get(participant)
            .is_some_and(|hold| hold.pause_id == pause_id && hold.draining
                && hold.queue.first().is_some_and(|item| item.id == held_id));
        if !is_head { return Ok(HeldWorkPost::Stale); }
        if !room.kind().is_work() || !room.has(participant) {
            return Err("The held message's recipient is no longer in this Work thread".into());
        }
        if self.participant_slot_busy(participant) { return Ok(HeldWorkPost::Busy); }
        if self.cleanup_holds.lock().unwrap().contains_key(participant) {
            return Err("The recipient's previous turn still needs cleanup".into());
        }
        let Some(message) = room.accept_held_message(participant, pause_id, held_id, commit)? else {
            return Ok(HeldWorkPost::Stale);
        };
        let batch = self.client_post_batch(&room, &message, vec![participant.clone()], held_id.to_owned(), false, None);
        sink(RoomEvent::MessageAdded { message });
        Ok(HeldWorkPost::Ready(batch))
    }

    fn client_post_batch(&self, room: &Room, message: &crate::Message, targets: Vec<ParticipantId>, request_id: String, voice: bool, hops: Option<usize>) -> TurnBatch {
        let mut batch = self.batch(
            targets,
            !voice && room.options().policy == TurnPolicy::RoundRobin,
            if voice { Some(0) } else { hops.or(room.options().max_bot_hops) },
            room.configs().into_iter().map(|c| c.id).collect(),
            !voice && room.answers_handle().load(Ordering::SeqCst),
        );
        batch.human_dispatch = !voice;
        batch.client_message_id = Some(request_id);
        batch.input_cutoff = Some(message.seq);
        if room.kind().is_work() && !voice && batch.tickets.len() == 1 {
            batch.direct_request = Some((batch.tickets[0].id.clone(), message.text.clone(), message.seq));
        }
        batch
    }

    pub async fn begin_post_with_speaker(
        &self,
        speaker: Speaker,
        text: &str,
        targets: Option<Vec<ParticipantId>>,
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        self.begin_post_with_commit(speaker, text, targets, &|_| Ok(()), sink).await
    }

    /// Commit the complete routing/transcript revision before publishing its
    /// human event, without releasing the room lock to another running chain.
    pub async fn begin_post_with_commit(
        &self,
        speaker: Speaker,
        text: &str,
        targets: Option<Vec<ParticipantId>>,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        self.begin_post_with_commit_keeping_default(speaker, text, targets, false, commit, sink).await
    }

    pub async fn begin_post_with_commit_keeping_default(
        &self, speaker: Speaker, text: &str, targets: Option<Vec<ParticipantId>>, keep_default: bool,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        self.begin_post_with_skills(speaker, text, vec![], targets, keep_default, commit, sink).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn begin_post_with_skills(
        &self, speaker: Speaker, text: &str, skills: Vec<String>, targets: Option<Vec<ParticipantId>>, keep_default: bool,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        let mut room = self.room.lock().await;
        self.check_open()?;
        let resolved = room.resolve_targets(text);
        let targets = targets.unwrap_or(resolved.clone());
        if targets.iter().any(|id| !room.has(id)) {
            return Err("a message recipient is no longer in this room".into());
        }
        let mut unique = Vec::new();
        for id in targets { if !unique.contains(&id) { unique.push(id); } }
        let targets = unique;
        let is_human = speaker == Speaker::Human;
        let message = room.accept_post_with_skills(speaker, text, skills, targets.clone(), keep_default, commit)?;
        let human_seq = message.seq;
        sink(RoomEvent::MessageAdded { message });
        let mut batch = self.batch(
            targets,
            room.options().policy == TurnPolicy::RoundRobin,
            room.options().max_bot_hops,
            room.configs().into_iter().map(|c| c.id).collect(),
            room.answers_handle().load(Ordering::SeqCst),
        );
        batch.human_dispatch = is_human;
        batch.input_cutoff = Some(human_seq);
        if room.kind().is_work() && is_human && batch.tickets.len() == 1 {
            batch.direct_request = Some((batch.tickets[0].id.clone(), text.to_string(), human_seq));
        }
        Ok(batch)
    }
    /// Reservation, transcript append, correlation and deduplication are atomic
    /// under the room lock. IDs are retained for this process lifetime (bounded).
    pub async fn begin_voice_post(&self, text: &str, id: ParticipantId, request_id: String, sink: Sink<'_>) -> Result<Option<TurnBatch>, String> {
        let mut room = self.room.lock().await;
        self.check_open()?;
        if !room.has(&id) { return Err("voice recipient no longer exists".into()); }
        if request_id.is_empty() || request_id.len() > 128 || text.trim().is_empty() || text.len() > 32_000 { return Err("invalid voice request".into()); }
        let mut requests = self.voice_requests.lock().unwrap();
        if let Some(prior) = requests.get(&request_id) {
            return if prior.participant == id && prior.text == text { Ok(None) } else { Err("voice request ID reused with different content".into()) };
        }
        // Do not evict an old ID and accidentally allow a replay to execute.
        if requests.len() >= 4096 { return Err("voice request limit reached; restart host before another call".into()); }
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        requests.insert(request_id.clone(), RequestEntry {
            participant: id.clone(),
            text: text.to_string(),
            stop: stop.clone(),
            active,
            done,
        });
        room.remember_targets(vec![id.clone()]);
        room.push(Speaker::Human, text.to_string(), sink);
        let cutoff = room.transcript().last().map(|m| m.seq);
        let mut batch = self.batch(vec![id], false, Some(0), room.configs().into_iter().map(|c| c.id).collect(), false);
        batch.tickets[0].origin = Some((request_id, stop, true));
        batch.input_cutoff = cutoff;
        Ok(Some(batch))
    }
    /// One print-mode (`apex -p`) turn: commits the human prompt, keeps default
    /// routing intact, tags events with `request_id` without injecting voice
    /// instructions, and clamps the turn to `access`.
    pub async fn begin_print_post(
        &self,
        text: &str,
        id: ParticipantId,
        request_id: String,
        access: Access,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        if access != Access::Read {
            return Err("Elevated print turns require a signed grant.".into());
        }
        self.begin_print(text, id, request_id, None, &|| Ok(()), commit, sink).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn begin_granted_print_post(
        &self, text: &str, id: ParticipantId, request_id: String, scope: crate::PrintScope,
        expected_profile: &crate::ParticipantConfig,
        consume: &(dyn Fn() -> Result<(), String> + Send + Sync),
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        let grant = GrantedPrint { scope, profile: expected_profile.clone(), prompt: text.to_owned() };
        self.begin_print(text, id, request_id, Some(grant), consume, commit, sink).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn begin_print(
        &self, text: &str, id: ParticipantId, request_id: String, grant: Option<GrantedPrint>,
        consume: &(dyn Fn() -> Result<(), String> + Send + Sync),
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<TurnBatch, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut room = self.room.lock().await;
        self.check_open()?;
        if request_id.is_empty() || request_id.len() > 128 || text.trim().is_empty() {
            return Err("invalid print request".into());
        }
        if !room.has(&id) { return Err("print recipient no longer exists".into()); }
        let roster = room.configs().into_iter().map(|cfg| cfg.id).collect();
        let mut batch = self.batch(vec![id.clone()], false, Some(0), roster, false);
        if grant.is_some() {
            drop(room);
            let ticket = &mut batch.tickets[0];
            ticket.previous.clone().await;
            if let Some(gate) = &self.write_gate {
                let acquired = if batch.retained_owner {
                    gate.acquire_retained(batch.write_owner.clone(), stop.clone()).await
                } else {
                    gate.acquire(batch.write_owner.clone(), stop.clone()).await
                };
                *batch.checkout.lock().unwrap() = Some(acquired.map_err(|_| "Print grant admission cancelled.")?);
            }
            loop {
                if ticket.generation != ticket.slot.generation.load(Ordering::SeqCst) {
                    return Err("Print grant admission cancelled.".into());
                }
                {
                    let mut held = self.editor.lock().unwrap();
                    if held.is_none() {
                        *held = Some(id.clone());
                        ticket.reserved_editor = Some(ReservedEditor { editor: self.editor.clone(), held: true });
                        break;
                    }
                }
                futures_timer::Delay::new(std::time::Duration::from_millis(10)).await;
            }
            room = self.room.lock().await;
            self.check_open()?;
        }
        let cfg = room.configs().into_iter().find(|c| c.id == id).ok_or("print recipient no longer exists")?;
        let access = if let Some(grant) = &grant {
            if !grant.scope.folder().is_some_and(std::path::Path::is_absolute) || !grant.matches(&cfg) || room.plan_handle().load(Ordering::SeqCst) {
                return Err("Agent profile or Plan mode cannot enforce the print grant.".into());
            }
            grant.scope.access()
        } else {
            if !cfg.backend.enforces_print_read() {
                return Err(format!("Agent '{}' cannot enforce Read access in print mode.", cfg.display_name));
            }
            Access::Read
        };
        let active = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let message = {
            let requests = self.voice_requests.lock().unwrap();
            let message_id = format!("apex-print:{request_id}");
            if requests.contains_key(&request_id) || room.client_message(&message_id).is_some()
                || room.transcript().iter().any(|m| m.client_message_id.as_ref() == Some(&message_id)) {
                return Err("print request ID reused".into());
            }
            if requests.len() >= 4096 {
                return Err("print request limit reached; restart host before another run".into());
            }
            drop(requests);
            let message = if grant.is_some() {
                room.accept_granted_print(text, message_id, commit, consume)?
            } else {
                room.accept_post_with_id(Speaker::Human, text, vec![id.clone()], true,
                    Some(message_id), commit)?
            };
            self.voice_requests.lock().unwrap().insert(request_id.clone(), RequestEntry {
                participant: id.clone(),
                text: text.to_string(),
                stop: stop.clone(),
                active,
                done,
            });
            message
        };
        let print_seq = message.seq;
        sink(RoomEvent::MessageAdded { message });
        batch.tickets[0].grant = grant;
        batch.tickets[0].origin = Some((request_id, stop, false));
        batch.access_override = Some(access);
        batch.input_cutoff = Some(print_seq);
        Ok(batch)
    }
    pub fn finish_print_request(&self, request_id: &str) -> bool {
        self.voice_requests.lock().unwrap().remove(request_id)
            .is_some_and(|entry| entry.stop.load(Ordering::SeqCst))
    }

    /// Only this request's flag changes; a subsequent same-agent turn is safe,
    /// and cancelling a queued request never revokes an earlier active turn's
    /// lifecycle lease.
    pub fn stop_request(&self, id: &ParticipantId, request_id: &str) -> &'static str {
        let requests = self.voice_requests.lock().unwrap();
        match requests.get(request_id) {
            Some(entry) if &entry.participant != id => "mismatch",
            Some(entry) if entry.done.load(Ordering::SeqCst) => "already-ended",
            Some(entry) => {
                entry.stop.store(true, Ordering::SeqCst);
                if entry.active.load(Ordering::SeqCst) {
                    if let Some(hook) = &self.turn_lifecycle {
                        hook.revoke(Some(id));
                    }
                }
                "stopped"
            }
            None => "mismatch",
        }
    }
    /// Turns on the transcript as it is; nothing is posted. Several
    /// participants answer one after another, each seeing the replies before
    /// it. `hops` caps the rounds of bots answering bots that may follow:
    /// `None` keeps the room's limit (which itself may be unlimited),
    /// `Some(0)` buys exactly one reply each.
    pub async fn begin_turn(&self, ids: Vec<ParticipantId>, hops: Option<usize>) -> Result<TurnBatch, String> {
        let room = self.room.lock().await;
        self.check_open()?;
        if ids.is_empty() {
            return Err("no one was named to answer".into());
        }
        if ids.iter().any(|id| !room.has(id)) {
            return Err("that participant is no longer in this room".into());
        }
        let mut unique = Vec::new();
        for id in ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        let mut batch = self.batch(
            unique,
            true,
            hops.or(room.options().max_bot_hops),
            room.configs().into_iter().map(|c| c.id).collect(),
            room.answers_handle().load(Ordering::SeqCst),
        );
        batch.input_cutoff = Some(room.transcript().last().map(|m| m.seq).unwrap_or(0));
        Ok(batch)
    }
    fn batch(
        &self,
        ids: Vec<ParticipantId>,
        sequential: bool,
        limit: Option<usize>,
        roster: Vec<ParticipantId>,
        answers: bool,
    ) -> TurnBatch {
        let mut slots = self.slots.lock().unwrap();
        self.pending.fetch_add(1, Ordering::SeqCst);
        let generations: HashMap<_, _> = roster
            .into_iter()
            .map(|id| {
                let slot = slots.entry(id.clone()).or_default();
                (id, slot.generation.load(Ordering::SeqCst))
            })
            .collect();
        let tickets = ids
            .into_iter()
            .map(|id| {
                let slot = slots
                    .get(&id)
                    .expect("resolved recipient belongs to roster")
                    .clone();
                let generation = generations[&id];
                Self::reserve(id, slot, generation)
            })
            .collect();
        TurnBatch {
            client_message_id: None,
            tickets,
            checkout: Arc::default(),
            write_admission: Arc::new(AsyncMutex::new(())),
            human_dispatch: false,
            assignment: None,
            assigned_workers: AssignedWorkers::default(),
            hop_targets: None,
            sequential,
            limit,
            pending: self.pending.clone(),
            generations,
            stop_all: self.stop_all.load(Ordering::SeqCst),
            write_owner: self.write_owner.clone().unwrap_or_else(|| format!("manual-{}", NEXT_WRITE_OWNER.fetch_add(1, Ordering::Relaxed))),
            retained_owner: self.write_owner.is_some(),
            answers,
            generated_ui: GeneratedUiCapability::Unsupported,
            reply_decisions: false,
            telemetry_layer: crate::telemetry_layer::TelemetryLayerMode::Off,
            agents_open_pull_requests: false,
            auto_compact: false,
            runner_context: None,
            runner_delegation: false,
            cancel: Arc::new(AtomicBool::new(false)),
            direct_request: None,
            access_override: None,
            input_cutoff: None,
            hop_seqs: Vec::new(),
        }
    }
    pub fn stop(&self, id: Option<&ParticipantId>) {
        self.delegations.revoke(id);
        self.command_turns.revoke(id);
        if let Some(hook)=&self.turn_lifecycle {hook.revoke(id);}
        for entry in self.voice_requests.lock().unwrap().values() {
            if (id.is_none() || id == Some(&entry.participant)) && !entry.done.load(Ordering::SeqCst) {
                entry.stop.store(true, Ordering::SeqCst);
            }
        }
        let slots = self.slots.lock().unwrap();
        if id.is_none() { self.stop_all.fetch_add(1, Ordering::SeqCst); }
        for (by, slot) in slots.iter() {
            if id.is_none() || id == Some(by) {
                slot.generation.fetch_add(1, Ordering::SeqCst);
                slot.stop.store(true, Ordering::SeqCst);
                if let Some(stop) = slot.active_stop.lock().unwrap().upgrade() {
                    PostStop(stop).cancel();
                }
            }
        }
    }
    pub async fn run(&self, batch: TurnBatch, sink: Sink<'_>) {
        if let Err(error) = self.run_with_delegations(batch, sink).await {
            sink(RoomEvent::Failed { id: ParticipantId::new("deck"), error });
        }
    }

    pub async fn run_with_delegations(&self, mut batch: TurnBatch, sink: Sink<'_>) -> Result<(), String> {
        let mut assigned_request = self.prepare_delegated_request(&mut batch).await;
        let mut hops = 0;
        loop {
            let tickets = std::mem::take(&mut batch.tickets);
            let mut next = Vec::new();
            if batch.sequential {
                for ticket in tickets {
                    let prepared = self.admit_writer(&ticket, &batch, assigned_request.take()).await;
                    let (ids, produced) = self.run_one(ticket, prepared, sink, &batch).await;
                    next.extend(ids);
                    batch.hop_seqs.extend(produced);
                }
            } else {
                // Freeze idle participants' views before any reply in this
                // wave is produced. Busy participants rebuild after waiting.
                let prepared: Vec<_> = {
                    let room = self.room.lock().await;
                    tickets
                        .iter()
                        .map(|ticket| {
                            // A queued bot can change access before its previous turn ends.
                            // Resolve its execution snapshot only after that FIFO wait.
                            ticket.previous.clone().now_or_never()?;
                            batch.request_for(&room, &ticket.id).map(|(p, r, shown)| {
                                (p, r, shown, room.approvals_handle())
                            })
                        })
                        .collect()
                };
                let mut wave_produced = Vec::new();
                if self.write_gate.is_some() {
                    // Readers must not wait behind checkout admission. Writers
                    // keep roster order and share this batch's lease, without
                    // competing for the room-local editor reservation.
                    let (writers, readers): (Vec<_>, Vec<_>) = tickets.into_iter().zip(prepared).enumerate()
                        .partition(|(_, (ticket, prepared))| ticket.review_profile.is_none() && prepared.as_ref().is_none_or(|(participant, request, _, _)| {
                            request.access != Some(Access::Read)
                                || (request.plan && batch.access_override != Some(Access::Read) && participant.config().access != Access::Read)
                        }));
                    // Acquire the checkout once for this batch, then let writers
                    // work in their isolated copies together. A writer that cannot
                    // get a copy still uses the room editor reservation/read-only
                    // fallback inside `run_one`.
                    let write_turns = async {
                        let mut admitted = Vec::with_capacity(writers.len());
                        for (index, (mut ticket, prepared)) in writers {
                            let prepared = self.admit_writer(&ticket, &batch, prepared).await;
                            if ticket.uses_room_capabilities()
                                && self.room.lock().await.configs().len() > 1
                                && prepared.as_ref().is_some_and(|(participant, request, _, _)| {
                                    !request.plan
                                        && request.access != Some(Access::Read)
                                        && participant.config().access != Access::Read
                                })
                            {
                                if let Some(provider) = &self.copies {
                                    if provider.active_copy(&ticket.id).await.is_none() {
                                        ticket.copy_preflight = Some(provider.copy_for(&ticket.id).await);
                                    }
                                }
                            }
                            admitted.push((index, ticket, prepared));
                        }
                        let has_fallback_writer = admitted.iter().any(|(_, ticket, _)| {
                            ticket.copy_preflight.as_ref().is_some_and(Result::is_err)
                        });
                        if has_fallback_writer {
                            let mut results = Vec::with_capacity(admitted.len());
                            for (index, ticket, prepared) in admitted {
                                results.push((index, self.run_one(ticket, prepared, sink, &batch).await));
                            }
                            results
                        } else {
                            futures::future::join_all(admitted.into_iter().map(|(index, ticket, prepared)| {
                                let batch = &batch;
                                async move { (index, self.run_one(ticket, prepared, sink, batch).await) }
                            })).await
                        }
                    };
                    let read_turns = futures::future::join_all(readers.into_iter().map(|(index, (ticket, prepared))| {
                        let batch = &batch;
                        async move { (index, self.run_one(ticket, prepared, sink, batch).await) }
                    }));
                    let (mut results, readers) = futures::join!(write_turns, read_turns);
                    results.extend(readers);
                    // Preserve roster order when scheduling subsequent bot hops.
                    results.sort_by_key(|(index, _)| *index);
                    for (_, (ids, produced)) in results {
                        next.extend(ids);
                        wave_produced.extend(produced);
                    }
                } else {
                    let mut scheduled: Vec<_> = tickets.into_iter().zip(prepared).collect();
                    for (ticket, prepared) in &mut scheduled {
                        if ticket.uses_room_capabilities()
                            && self.room.lock().await.configs().len() > 1
                            && prepared.as_ref().is_some_and(|(participant, request, _, _)| {
                                !request.plan
                                    && request.access != Some(Access::Read)
                                    && participant.config().access != Access::Read
                            })
                        {
                            if let Some(provider) = &self.copies {
                                if provider.active_copy(&ticket.id).await.is_none() {
                                    ticket.copy_preflight = Some(provider.copy_for(&ticket.id).await);
                                }
                            }
                        }
                    }
                    let has_fallback_writer = scheduled.iter().any(|(ticket, _)| {
                        ticket.copy_preflight.as_ref().is_some_and(Result::is_err)
                    });
                    if has_fallback_writer {
                        // A failed copy means at least one writer will use the
                        // shared editor; serialize the whole set to preserve Full access.
                        for (ticket, prepared) in scheduled {
                            let (ids, produced) = self.run_one(ticket, prepared, sink, &batch).await;
                            next.extend(ids);
                            wave_produced.extend(produced);
                        }
                    } else {
                    for (ids, produced) in futures::future::join_all(
                        scheduled
                            .into_iter()
                            .map(|(t, p)| self.run_one(t, p, sink, &batch)),
                    )
                    .await
                    {
                        next.extend(ids);
                        wave_produced.extend(produced);
                    }
                    }
                }
                batch.hop_seqs.extend(wave_produced);
            }
            batch.human_dispatch = false;
            batch.direct_request = None;
            let mut unique = Vec::new();
            for id in next {
                if batch.hop_targets.as_ref().is_some_and(|allowed| !allowed.contains(&id)) {
                    continue;
                }
                if !unique.contains(&id) {
                    unique.push(id);
                }
            }
            if unique.is_empty() {
                break;
            }
            if let Some(limit) = batch.limit {
                if hops >= limit {
                    sink(RoomEvent::HopLimitReached { limit, next: unique });
                    break;
                }
            }
            hops += 1;
            // Keep the caller's scheduling policy for mentioned hops. In
            // particular, Everyone fan-out stays concurrent while RoundRobin
            // and explicit sequential batches retain their ordering.
            batch.tickets = {
                let mut slots = self.slots.lock().unwrap();
                let stopped = self.stop_all.load(Ordering::SeqCst) != batch.stop_all;
                let mut tickets = Vec::new();
                for id in unique {
                    let slot = slots.entry(id.clone()).or_default().clone();
                    let generation = match batch.generations.get(&id) {
                        Some(generation) => *generation,
                        // Joined after this chain began: it starts from its
                        // current generation, unless the whole room was stopped.
                        None if !stopped => {
                            let generation = slot.generation.load(Ordering::SeqCst);
                            batch.generations.insert(id.clone(), generation);
                            generation
                        }
                        None => continue,
                    };
                    tickets.push(Self::reserve(id, slot, generation));
                }
                tickets
            };
        }
        // All source tickets have settled, so no more children may be added.
        // Keep this batch busy until their checkpoints finish. Release the
        // checkout first, and take the transcript mutex only after the wait.
        batch.checkout = Arc::default();
        let finished = batch.assigned_workers.finish().await;
        let completion = batch.take_delegation_completion();
        let _room = self.room.lock().await;
        drop(batch);
        if !self.busy() {
            sink(RoomEvent::Idle);
        }
        if let Some(completion) = completion { let _ = completion.send(finished.clone()); }
        finished
    }
    async fn admit_writer(&self, ticket: &Ticket, batch: &TurnBatch, prepared: Option<Prepared>) -> Option<Prepared> {
        if self.write_gate.is_none() { return prepared; }
        let prev = ticket.previous.clone().fuse();
        let cancelled = async {
            while !batch.cancel.load(Ordering::SeqCst) {
                futures_timer::Delay::new(std::time::Duration::from_millis(25)).await;
            }
        }
        .fuse();
        futures::pin_mut!(prev, cancelled);
        futures::select_biased! {
            _ = prev => {},
            _ = cancelled => return prepared,
        }
        {
            let _slots = self.slots.lock().unwrap();
            if batch.cancel.load(Ordering::SeqCst)
                || ticket.generation != ticket.slot.generation.load(Ordering::SeqCst)
                || ticket.scoped_stop().is_some_and(|stop| stop.load(Ordering::SeqCst))
            {
                return prepared;
            }
            ticket.activate();
        }
        // Admission uses this snapshot. `run_one` rechecks it after the gate
        // wait: an access change made meanwhile applies to this turn.
        let prepared = match prepared {
            Some(prepared) => Some(prepared),
            None => {
                let room = self.room.lock().await;
                batch.request_for(&room, &ticket.id)
                    .map(|(p, r, shown)| (p, r, shown, room.approvals_handle()))
            }
        };
        if let Some((participant, request, _, _)) = &prepared {
            self.acquire_write(ticket, batch, participant, request).await;
        }
        prepared
    }
    /// Hold the shared-folder write gate for a turn that may write. No-op when
    /// the room has no gate, the batch already holds it, or the turn is Read.
    /// Turns of one batch acquire one at a time: the first stores the batch's
    /// lease and the rest find it, so two branches never queue for the same
    /// gate under the same owner. Returns true when it had to wait.
    async fn acquire_write(&self, ticket: &Ticket, batch: &TurnBatch, participant: &Arc<dyn Participant>, request: &TurnRequest) -> bool {
        let Some(gate) = &self.write_gate else { return false; };
        let should_admit = request.access != Some(Access::Read)
            || (request.plan && batch.access_override != Some(Access::Read) && participant.config().access != Access::Read);
        if ticket.review_profile.is_some() || batch.checkout.lock().unwrap().is_some() || !should_admit { return false; }
        let _admission = batch.write_admission.lock().await;
        if batch.checkout.lock().unwrap().is_some() { return true; }
        if batch.cancel.load(Ordering::SeqCst) { return true; }
        let stop = ticket.scoped_stop().cloned().unwrap_or_else(|| ticket.slot.stop.clone());
        // Cancellation while queued removes the waiter; never reduce access to Read.
        let acquire_fut = async {
            if batch.retained_owner {
                gate.acquire_retained(batch.write_owner.clone(), stop).await
            } else {
                gate.acquire(batch.write_owner.clone(), stop).await
            }
        }
        .fuse();
        let cancelled = async {
            while !batch.cancel.load(Ordering::SeqCst) {
                futures_timer::Delay::new(std::time::Duration::from_millis(25)).await;
            }
        }
        .fuse();
        futures::pin_mut!(acquire_fut, cancelled);
        let acquired = futures::select_biased! {
            res = acquire_fut => res,
            _ = cancelled => Err(crate::WriteWaitError::Cancelled),
        };
        match acquired {
            Ok(guard) => *batch.checkout.lock().unwrap() = Some(guard),
            Err(crate::WriteWaitError::Cancelled) => {},
            Err(crate::WriteWaitError::Occupied(_)) => unreachable!("acquisition queues behind its owner"),
        }
        true
    }
    async fn run_one(
        &self,
        mut ticket: Ticket,
        prepared: Option<Prepared>,
        sink: Sink<'_>,
        batch: &TurnBatch,
    ) -> (Vec<ParticipantId>, Vec<usize>) {
        let answers = batch.answers;
        let generated_ui = batch.generated_ui;
        let runner_context = batch.runner_context.as_ref();
        let access_override = batch.access_override;
        let request_stop = ticket.scoped_stop().cloned().unwrap_or_else(|| ticket.slot.stop.clone());
        let tagged = |event: RoomEvent| {
            sink(event.clone());
            if let Some((request_id, _, _)) = &ticket.origin {
                sink(RoomEvent::VoiceEvent { client_turn_id: request_id.clone(), id: ticket.id.clone(), event: Box::new(event) });
            }
        };
        let sink: Sink<'_> = &tagged;
        struct Completed(Option<(Arc<AtomicBool>, Arc<AtomicBool>)>);
        impl Drop for Completed {
            fn drop(&mut self) {
                if let Some((active, done)) = &self.0 {
                    active.store(false, Ordering::SeqCst);
                    done.store(true, Ordering::SeqCst);
                }
            }
        }
        let request_flags = ticket.origin.as_ref().and_then(|(key, _, _)| {
            self.voice_requests
                .lock()
                .unwrap()
                .get(key)
                .map(|entry| (entry.active.clone(), entry.done.clone()))
        });
        let request_active = request_flags.as_ref().map(|(active, _)| active.clone());
        let _completed = Completed(request_flags);
        let ready = ticket.previous.clone().now_or_never().is_some();
        let prepared = if ready {
            prepared
        } else {
            let prev = ticket.previous.clone().fuse();
            let cancelled = async {
                while !batch.cancel.load(Ordering::SeqCst) {
                    futures_timer::Delay::new(std::time::Duration::from_millis(25)).await;
                }
            }
            .fuse();
            futures::pin_mut!(prev, cancelled);
            futures::select_biased! {
                _ = prev => None,
                _ = cancelled => {
                    // The predecessor turn still owns this slot, so do not emit
                    // ParticipantIdle (which would falsely mark that turn idle).
                    return (Vec::new(), Vec::new());
                }
            }
        };
        // Admit the turn as the participant now in the roster. Every await in
        // this loop is a window for an access change, so after any wait the
        // loop retires old workers and rechecks the snapshot again.
        let mut prepared = prepared;
        let mut refreshed = false;
        let (participant, mut request, shown, desk) = loop {
            // An access change during the previous reply left its old worker
            // for this point: stop it before anything runs at the new level.
            // If it will not stop, this turn does not run.
            if let Err(error) = self.retire_pending(&ticket.id, &ticket.slot).await {
                sink(RoomEvent::Failed { id: ticket.id.clone(), error });
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
            let cancelled = {
                // Start and stop share this short critical section; a start cannot
                // accidentally clear cancellation arriving between its checks.
                let _slots = self.slots.lock().unwrap();
                if batch.cancel.load(Ordering::SeqCst)
                    || ticket.generation != ticket.slot.generation.load(Ordering::SeqCst)
                    || (ticket.scoped_stop().is_some() && request_stop.load(Ordering::SeqCst))
                {
                    true
                } else {
                    ticket.activate();
                    false
                }
            };
            if cancelled {
                // Notify outside the slot lock, while this ticket still owns FIFO.
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
            // A snapshot taken before this turn reached the front of its
            // queue, or before a write-gate wait, can predate an access change.
            // The host queues an old worker and swaps in its replacement under
            // the room lock, so check both under it: a worker queued since the
            // drain above must be stopped before this snapshot is accepted.
            let room = self.room.lock().await;
            if !ticket.slot.retiring.lock().unwrap().is_empty() {
                drop(room);
                continue;
            }
            let current = match prepared.take() {
                Some(snapshot) if ticket.review_profile.is_some() => Some(snapshot),
                Some(snapshot) => {
                    let current = room.participant(&ticket.id);
                    if current.is_some_and(|current| Arc::ptr_eq(&current, &snapshot.0)) {
                        Some(snapshot)
                    } else {
                        refreshed = true;
                        None
                    }
                }
                None => None,
            };
            let current = match current {
                Some(current) => current,
                None => {
                    let Some((participant, request, shown)) = batch.request_for(&room, &ticket.id) else {
                        // Even a canceled/removed turn owns a recipient reservation.
                        // Release it before dropping the ticket, so clients can safely
                        // dispatch the next turn without relying on unversioned Idle.
                        sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                        return (Vec::new(), Vec::new());
                    };
                    (participant, request, shown, room.approvals_handle())
                }
            };
            drop(room);
            // A level raised after the snapshot may need the write gate the
            // snapshot did not. Waiting for it is another window: check again.
            if refreshed && self.acquire_write(&ticket, batch, &current.0, &current.1).await {
                prepared = Some(current);
                continue;
            }
            break current;
        };
        if ticket.post_stop.as_ref().is_some_and(|token| &token.0.expected != participant.config()) {
            sink(RoomEvent::Failed { id: ticket.id.clone(), error: "The selected worker changed before starting.".into() });
            sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
            return (Vec::new(), Vec::new());
        }
        if access_override == Some(Access::Read)
            && !participant.config().backend.enforces_print_read()
        {
            sink(RoomEvent::Failed {
                id: ticket.id.clone(),
                error: format!(
                    "Agent '{}' cannot enforce Read access in print mode.",
                    participant.config().display_name
                ),
            });
            sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
            return (Vec::new(), Vec::new());
        }
        if let Some(expected) = &ticket.review_profile {
            if participant.config() != expected {
                sink(RoomEvent::Failed { id: ticket.id.clone(), error: "The reviewer changed while this review was queued.".into() });
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
            // Plan mode can request an upgrade to the saved profile's access.
            // The review has a fixed Read ceiling for its entire lifetime.
            request.access = Some(Access::Read);
            request.plan = false;
            request.computer = None;
            let mut profile = expected.clone();
            profile.access = Access::Read;
            request.system = self.room.lock().await.turn_system(&profile, answers, generated_ui, false, access_override.is_some());
        }
        if let Some(grant) = &ticket.grant {
            if !grant.matches(participant.config()) || request.plan {
                sink(RoomEvent::Failed { id: ticket.id.clone(), error: "print_exit:10:Agent profile or Plan mode changed before the print grant could run.".into() });
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
            // A grant authorizes just this prompt. Pins, summaries, checklists and
            // earlier prompts can have been supplied by a less privileged caller.
            request.system = grant.profile.persona.clone();
            request.notes.clear();
            request.cwd = grant.scope.folder().map(std::path::Path::to_owned);
            request.turns = vec![crate::ViewTurn { role: crate::Role::User, content: grant.prompt.clone() }];
            request.unseen.clear();
            request.room_reply = false;
        }
        if let Some((context, read_only)) = runner_context {
            request.system.push_str("\n\n");
            request.system.push_str(context);
            if *read_only { request.access = Some(Access::Read); request.plan = true; }
        }
        let existing_active_copy = if ticket.uses_room_capabilities() && !request.plan && request.access != Some(Access::Read) {
            if let Some(provider) = &self.copies {
                provider.active_copy(&ticket.id).await
            } else {
                None
            }
        } else {
            None
        };

        // With another agent in the thread, every editing turn starts in the
        // agent's own copy, so no one waits for the folder or goes read-only.
        // The shared folder is the fallback when a copy can't be made.
        let mut copy_refused: Option<String> = None;
        let existing_active_copy = match existing_active_copy {
            Some(grant) => Some(grant),
            None if ticket.uses_room_capabilities() && !request.plan && request.access != Some(Access::Read) => match &self.copies {
                Some(provider) if self.room.lock().await.configs().len() > 1 => {
                    let copy_result = match ticket.copy_preflight.take() {
                        Some(result) => result,
                        None => provider.copy_for(&ticket.id).await,
                    };
                    match copy_result {
                        Ok(path) => Some(CopyGrant { path, task_branch: None }),
                        Err(reason) => { copy_refused = Some(reason); None }
                    }
                }
                _ => None,
            },
            None => None,
        };
        // Only an agent that can run the Deck command line, at Full, is told
        // how its work leaves the copy for a pull request.
        let task_start = participant.config().has_deck_cli()
            && request.access.unwrap_or(participant.config().access) == Access::Full;

        if let Some(assignment) = &batch.assignment {
            if existing_active_copy.is_none() && request.access != Some(Access::Read) && !request.plan {
                // The source may still be writing or folding. Once it finishes,
                // reserve the shared editor without reducing the worker's access.
                match self.reserve_assignment_editor(&ticket, assignment, &batch.cancel).await {
                    Ok(reservation) => ticket.reserved_editor = Some(reservation),
                    Err(reason) => {
                        if let Some(error) = reason {
                            sink(RoomEvent::Failed { id: ticket.id.clone(), error });
                        }
                        sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                        return (Vec::new(), Vec::new());
                    }
                }
            }
        }
        let (mut editor, held_by, mut is_copy_turn) = if let Some(mut reservation) = ticket.reserved_editor.take() {
            // Move this reservation into the running editor guard without unlocking.
            reservation.held = false;
            sink(RoomEvent::EditorChanged { id: Some(ticket.id.clone()) });
            (Some(EditorGuard { editor: self.editor.clone(), sink, retained: false }), None, false)
        } else if let Some(grant) = existing_active_copy {
            request.cwd = Some(grant.path.clone());
            let line = match &grant.task_branch {
                Some(branch) => task_turn_line(&grant.path, branch, batch.agents_open_pull_requests),
                None => copy_turn_line(&grant.path, task_start),
            };
            request.system.push_str("\n\n");
            request.system.push_str(&line);
            (None, None, grant.task_branch.is_none())
        } else {
            let (editor, held_by) = {
                let mut held = self.editor.lock().unwrap();
                if request.access != Some(Access::Read) {
                    if held.is_none() {
                        *held = Some(ticket.id.clone());
                        sink(RoomEvent::EditorChanged { id: held.clone() });
                        (Some(EditorGuard { editor: self.editor.clone(), sink, retained: false }), None)
                    } else {
                        (None, held.clone())
                    }
                } else {
                    (None, None)
                }
            };
            (editor, held_by, false)
        };
        if editor.is_some() {
            if let Some(reason) = copy_refused.take() {
                // Working in the shared folder without saying so hides why an
                // agent's turn could clash with the others'.
                // A real message, numbered under the room's lock, so it is saved
                // with the rest of the thread instead of shown once and dropped.
                // Said once: a folder that is not a Git checkout stays that way,
                // so the same line for the same agent is not repeated on every
                // turn. A new reason, or another agent, is still news.
                let mut room = self.room.lock().await;
                let name = room.configs().iter().find(|c| c.id == ticket.id).map(|c| c.display_name.clone()).unwrap_or_else(|| ticket.id.to_string());
                let line = shared_folder_line(&name, &reason);
                let deck = Speaker::Bot(ParticipantId::new("deck"));
                let already_said = room.transcript().iter().any(|m| m.speaker == deck && m.text == line);
                if !already_said {
                    room.append_deck_note(line, sink);
                }
            }
        }
        if let Some(held_by) = held_by {
            let mut copy_granted = false;
            let mut read_only_reason = copy_refused.take();
            if !request.plan && read_only_reason.is_none() {
                if let Some(provider) = &self.copies {
                    match provider.copy_for(&ticket.id).await {
                        Ok(copy_path) => {
                            request.cwd = Some(copy_path.clone());
                            let copy_line = copy_turn_line(&copy_path, task_start);
                            request.system.push_str("\n\n");
                            request.system.push_str(&copy_line);
                            copy_granted = true;
                            is_copy_turn = true;
                        }
                        Err(reason) => {
                            read_only_reason = Some(reason);
                        }
                    }
                }
            }
            if !copy_granted {
                let reason = read_only_reason.unwrap_or_else(|| "no copy available".to_string());
                request.access = Some(Access::Read);
                let mut config = participant.config().clone();
                config.access = Access::Read;
                let room = self.room.lock().await;
                let (bot_name, editor_name) = {
                    let configs = room.configs();
                    let b = configs.iter().find(|c| c.id == ticket.id).map(|c| c.display_name.clone()).unwrap_or_else(|| ticket.id.to_string());
                    let e = configs.iter().find(|c| c.id == held_by).map(|c| c.display_name.clone()).unwrap_or_else(|| held_by.to_string());
                    (b, e)
                };
                request.system = room.turn_system(&config, answers, generated_ui, request.plan, access_override.is_some());
                let line = read_only_line(&bot_name, &editor_name, &reason);
                request.system.push_str("\n\n");
                request.system.push_str(&line);
                sink(RoomEvent::ReadOnlyTurn {
                    id: ticket.id.clone(),
                    editor: held_by,
                    reason,
                    line,
                });
            }
        }
        if let Some(hook) = &self.turn_start {
            hook.before_turn(&ticket.id).await;
            // Stopped while the host worked: the turn never starts.
            if batch.cancel.load(Ordering::SeqCst)
                || ticket.generation != ticket.slot.generation.load(Ordering::SeqCst)
                || (ticket.scoped_stop().is_some() && request_stop.load(Ordering::SeqCst))
            {
                drop(editor);
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
        }
        if let Some(active) = &request_active {
            active.store(true, Ordering::SeqCst);
            if request_stop.load(Ordering::SeqCst) {
                drop(editor);
                sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
                return (Vec::new(), Vec::new());
            }
        }
        let effective_access = if request.plan { Access::Read } else { request.access.unwrap_or(participant.config().access) };
        let _turn_lease = if !ticket.uses_room_capabilities() { None } else if let Some(hook) = &self.turn_lifecycle {
            hook.start(&ticket.id, &mut request, effective_access).await
        } else { None };
        if batch.cancel.load(Ordering::SeqCst)
            || ticket.generation != ticket.slot.generation.load(Ordering::SeqCst)
            || (ticket.scoped_stop().is_some() && request_stop.load(Ordering::SeqCst))
        {
            sink(RoomEvent::ParticipantIdle { id: ticket.id.clone() });
            return (Vec::new(), Vec::new());
        }
        let is_voice = ticket.origin.as_ref().is_some_and(|(_, _, is_voice)| *is_voice);
        // Apply the machine's Git pull-request setting to Full-access instructions.
        crate::view::apply_agents_open_pull_requests(&mut request.system, batch.agents_open_pull_requests);
        // A native Deck layer: after the persona, once per turn, and never
        // spoken aloud. Off leaves the instructions exactly as before.
        if !is_voice {
            if let Some(layer) = crate::telemetry_layer::get_telemetry_layer_prompt(batch.telemetry_layer) {
                // The layer asks for emojis; the thread's older "no status emojis" line would forbid them.
                request.system = request.system.replacen(crate::view::STATUS_EMOJIS_OFF_SYSTEM, "", 1);
                request.system.push_str("\n\n");
                request.system.push_str(layer);
                request.system.push('\n');
            }
        }
        if is_voice { request.system.push_str("\nThis is a voice call. Begin with a concise speakable sentence. End with a short plain-language result. Keep code in the thread.\n"); }
        if batch.reply_decisions && ticket.origin.is_none() && runner_context.is_none() {
            request.system.push('\n');
            request.system.push_str(if effective_access == Access::Full {
                DECK_ASKS_FULL
            } else {
                DECK_ASKS
            });
            request.system.push('\n');
        }
        let delegation = self.open_delegation(batch, &ticket, participant.config(), &mut request, effective_access).await;
        let _command_turn = self.open_command_turn(&ticket, participant.config(), &mut request, effective_access, runner_context.is_some()).await;
        let direct = batch.direct_request.as_ref().filter(|(id, _, _)| {
            id == &ticket.id && !request.plan && runner_context.is_none() && participant.config().media.is_none()
        });
        let retry_request = direct.map(|_| request.clone());
        sink(RoomEvent::TurnStarted {
            id: ticket.id.clone(),
        });
        let checklists = self.room.lock().await.checklists_handle();
        let changes = Mutex::new(Vec::new());
        // An opaque tool or command may already have performed the promised operation.
        let saw_operation = AtomicBool::new(false);
        let saw_edit = AtomicBool::new(false);
        let progress = |update: Progress<'_>| {
            if let Progress::Change(change) = update {
                saw_edit.store(true, Ordering::Relaxed);
                changes.lock().unwrap().push(ChangeRecord {
                    by: ticket.id.clone(),
                    path: change.path.clone(),
                    added: change.added,
                    removed: change.removed,
                    seq: shown,
                });
            }
            if let Progress::Work(step) = update {
                use crate::work_steps::{StepKind, StepStatus};
                match (step.kind, step.status) {
                    (StepKind::Thinking, _) => {}
                    (_, StepStatus::Running | StepStatus::Failed | StepStatus::Stopped) |
                    (StepKind::Command | StepKind::Tool | StepKind::Helper | StepKind::Other | StepKind::Web, _) => saw_operation.store(true, Ordering::Relaxed),
                    (StepKind::Edit, _) => saw_edit.store(true, Ordering::Relaxed),
                    _ => {}
                }
            }
            if !matches!(ticket.origin, Some((_, _, false))) {
                crate::room::remember_checklist(&checklists, &ticket.id, shown, update);
            }
            sink(progress_event(&ticket.id, update));
        };
        let interacted = AtomicBool::new(false);
        let approval_events = |event| {
            interacted.store(true, Ordering::Relaxed);
            sink(event);
        };
        let interactive = RoomApprover { desk: &desk, id: &ticket.id, on_event: &approval_events };
        let unattended = crate::approval::PrintApprover { review: ticket.review_profile.is_some(), scope: ticket.grant.as_ref().map(|grant| &grant.scope), stop: &request_stop, action: Mutex::default() };
        let approver: &dyn crate::Approver = if ticket.review_profile.is_some() || matches!(ticket.origin, Some((_, _, false))) {
            &unattended
        } else {
            &interactive
        };
        request.auto_compact = batch.auto_compact;
        let overflow_retry = batch.auto_compact.then(|| (
            request.system.clone(),
            request.notes.clone(),
            request.cwd.clone(),
            request.access,
            request.computer.clone(),
            request.delegation_turn.clone(),
            request.command_turn.clone(),
            request.effort_override.clone(),
            request.plan,
            request.room_reply,
        ));
        let mut outcome = Room::interruptible_with(
            participant.as_ref(),
            request,
            request_stop.clone(),
            Some(batch.cancel.clone()),
            &progress,
            approver,
        )
        .await;
        if let (Some((system, notes, cwd, access, computer, delegation_turn, command_turn, effort_override, plan, room_reply)), Err(crate::ParticipantError::Failed(error))) = (overflow_retry, &outcome) {
            if crate::auto_compact::is_context_overflow(error)
                && !request_stop.load(Ordering::SeqCst)
                && !batch.cancel.load(Ordering::SeqCst)
                && !self.retirement_pending(&ticket.id)
                && self.auto_compact_hook.is_some()
            {
                let hook = self.auto_compact_hook.as_ref().unwrap();
                let mut room = self.room.lock().await;
                let mut compacted = false;
                let mut cleanup_fail = None;
                if room.has_uncompacted() {
                    sink(RoomEvent::Activity {
                        id: ticket.id.clone(),
                        text: "Context limit reached — auto-compacting…".into(),
                    });
                    let mut candidates = hook.summarizers(&room);
                    // Prefer a different participant so the overflowing model doesn't summarize itself first.
                    candidates.sort_by_key(|p| usize::from(p.config().id == ticket.id));
                    for summarizer in candidates {
                        match room.compact(summarizer.as_ref(), sink).await {
                            Ok(()) => {
                                compacted = !request_stop.load(Ordering::SeqCst);
                                break;
                            }
                            Err(err) if err.starts_with("worker cleanup incomplete:") => {
                                cleanup_fail = Some(err);
                                break;
                            }
                            Err(_) => {}
                        }
                    }
                }
                let rebuilt = if compacted && cleanup_fail.is_none() {
                    batch.request_for(&room, &ticket.id).map(|(_, mut next, _)| {
                        next.system = system;
                        if saw_operation.load(Ordering::Relaxed) || saw_edit.load(Ordering::Relaxed) {
                            next.system.push_str("\n\n[Auto-compact] Your previous attempt hit the context limit after running tools. Check the current state before repeating any action.\n");
                        }
                        next.notes = notes;
                        next.cwd = cwd;
                        next.access = access;
                        next.computer = computer;
                        next.delegation_turn = delegation_turn;
                        next.command_turn = command_turn;
                        next.effort_override = effort_override;
                        next.plan = plan;
                        next.room_reply = room_reply;
                        next.auto_compact = true;
                        next
                    })
                } else {
                    None
                };
                drop(room);
                if let Some(err) = cleanup_fail {
                    outcome = Err(crate::ParticipantError::CleanupIncomplete(err));
                } else if let Some(retry_req) = rebuilt {
                    sink(RoomEvent::Activity {
                        id: ticket.id.clone(),
                        text: "Auto-compacted context — retrying…".into(),
                    });
                    outcome = Room::interruptible_with(
                        participant.as_ref(),
                        retry_req,
                        request_stop.clone(),
                        Some(batch.cancel.clone()),
                        &progress,
                        approver,
                    )
                    .await;
                }
            }
        }
        let assigned = delegation.map(|guard| guard.finish()).unwrap_or_default();
        if let (Some((_, original, source_seq)), Some(mut retry), Ok(first)) = (direct, retry_request, &outcome) {
            let step = crate::continuation::unfinished_step(original, &first.text);
            if let Some(step) = step.filter(|step| {
                first.cut_off.is_none()
                    && !saw_operation.load(Ordering::Relaxed)
                    && (!saw_edit.load(Ordering::Relaxed) || step.to_ascii_lowercase().starts_with("run "))
                    && !interacted.load(Ordering::Relaxed)
            }) {
                let mut room = self.room.lock().await;
                // After an access change, the old worker must not take
                // another step: the continuation would run at the old level.
                let current = !room.plan_handle().load(Ordering::SeqCst)
                    && !request_stop.load(Ordering::SeqCst)
                    && !self.retirement_pending(&ticket.id)
                    && !room.transcript().iter().rev().take_while(|m| m.seq > *source_seq).any(|m| m.speaker == Speaker::Human)
                    && desk.waiting() == 0 && desk.questions_waiting() == 0;
                if current {
                    room.record_usage(&ticket.id, first, sink);
                    drop(room);
                    // The private continuation is never saved in the room transcript.
                    retry.room_reply = false;
                    retry.delegation_turn = None;
                    retry.turns.push(crate::ViewTurn { role: crate::Role::Assistant, content: first.text.clone() });
                    retry.turns.push(crate::ViewTurn { role: crate::Role::User, content: format!(
                        "[Apex continuation] Carry out only the already requested step ({step}) using the original request's exact arguments and restrictions. Report the result or the blocker. Do not repeat completed work."
                    ) });
                    sink(RoomEvent::Activity { id: ticket.id.clone(), text: format!("Continuing: {step}") });
                    outcome = Room::interruptible(participant.as_ref(), retry, request_stop.clone(), &progress, approver).await;
                    if let Some(reply) = outcome.as_mut().ok().filter(|reply| reply.cut_off.is_none()) {
                        if let Some(remaining) = crate::continuation::unfinished_step(original, &reply.text) {
                            reply.text.push_str(&format!("\n\nApex stopped after one continuation. Still outstanding: {remaining}."));
                        }
                    }
                }
            }
        }
        drop(_turn_lease);
        let cleanup_error = match &outcome {
            Err(crate::ParticipantError::CleanupIncomplete(error)) => Some(error.clone()),
            _ => None,
        };
        if let Some(error) = &cleanup_error {
            if let Some(lease) = batch.checkout.lock().unwrap().as_mut() { lease.retain(); }
            self.cleanup_holds.lock().unwrap().insert(ticket.id.clone(), (batch.write_owner.clone(), batch.retained_owner));
            sink(RoomEvent::Failed { id: ticket.id.clone(), error: format!("worker cleanup incomplete: {error}") });
            if let Some(editor) = editor.as_mut() { editor.retain(); }
        }
        let mut room = self.room.lock().await;
        let cancelled = request_stop.load(Ordering::SeqCst) || batch.cancel.load(Ordering::SeqCst);
        desk.reject_for(&ticket.id);
        room.record_changes(changes.into_inner().unwrap());
        let reply_id = match &ticket.origin {
            Some((id, _, false)) => Some(format!("apex-print:{id}")),
            _ => batch.client_message_id.clone(),
        };
        room.set_reply_client_message(reply_id);
        room.set_reply_model(Some((ticket.id.clone(), participant.config().backend.model_setting())));
        let before_len = room.transcript().len();
        let approval = unattended.action.into_inner().unwrap();
        let succeeded = approval.is_none() && outcome.is_ok();
        let next = if let Some(action) = approval {
            if ticket.review_profile.is_some() {
                sink(RoomEvent::Failed { id: ticket.id.clone(), error: format!("Read-only review stopped when the provider requested approval: {}", action.title) });
            } else {
                room.append_deck_note(format!("Stopped: approval needed, no one to ask\n{}\n{}", action.title, action.detail), sink);
                sink(RoomEvent::PrintApprovalRequired { action });
            }
            Vec::new()
        } else if cancelled {
            desk.reject_for(&ticket.id);
            if let Ok(reply) = outcome {
                let text = reply.saved_text();
                if !text.trim().is_empty() && text.trim() != "[Interrupted]" {
                    room.push(Speaker::Bot(ticket.id.clone()), text, sink);
                }
            }
            Vec::new()
        } else {
            room.settle(&ticket.id, shown, outcome, sink)
                .into_iter()
                .filter(|id| {
                    let root = room.copy_of(id).unwrap_or(id);
                    !assigned
                        .keys()
                        .any(|other| room.copy_of(other).unwrap_or(other) == root)
                })
                .collect()
        };
        let produced = room.transcript()[before_len..].iter().map(|m| m.seq).collect();
        room.set_reply_client_message(None);
        room.set_reply_model(None);
        drop(editor);
        drop(room);
        // Mentions are returned only after this turn's copy has finished
        // folding, so the next worker snapshots the latest main folder.
        if is_copy_turn {
            if let Some(copies) = &self.copies {
                let fold_stop = if batch.cancel.load(Ordering::SeqCst) {
                    batch.cancel.clone()
                } else {
                    request_stop.clone()
                };
                copies.turn_finished(&ticket.id, cancelled, fold_stop).await;
            }
        }
        if let Some(token) = &ticket.post_stop {
            token.finish(succeeded, cleanup_error.is_some());
        }
        sink(RoomEvent::ParticipantIdle {
            id: ticket.id.clone(),
        });
        (next, produced)
    }
}

pub fn read_only_line(bot: &str, editor: &str, reason: &str) -> String {
    let reason = reason.trim_end().trim_end_matches('.');
    format!("{bot} is read-only this turn: {editor} is editing and Deck couldn't make a separate copy ({reason}).")
}

pub fn shared_folder_line(bot: &str, reason: &str) -> String {
    let reason = reason.trim_end().trim_end_matches('.');
    format!("{bot} is working in the thread's folder this turn, not its own copy: Deck couldn't make one ({reason}).")
}

/// `open_pr`: the Git setting lets agents open pull requests themselves.
pub fn task_turn_line(path: &Path, branch: &str, open_pr: bool) -> String {
    let publish = if open_pr { "Commit, push and open the pull request from here." } else { "Commit from here; the person opens the pull request, as described above." };
    format!(
        "You are working on task branch {branch} in {}. {publish} Deck does not fold this folder into the main folder; it removes it after the pull request merges.",
        path.display()
    )
}

/// `task_start`: the agent can run `"$APEX_DECK_BIN" task start` (it has the
/// Deck command line and Full access), so it is told how its work leaves the copy.
pub fn copy_turn_line(path: &Path, task_start: bool) -> String {
    if task_start {
        format!(
            "You are working in your own copy of the project at {}. Deck folds your file changes back into the main folder when your turn ends. Don't commit, push or switch branches here. When the work should become a pull request, run \"$APEX_DECK_BIN\" task start <type>/<name> (for example fix/paste-images) and carry on in the folder it prints; your changes go with you. Don't build installers here.",
            path.display()
        )
    } else {
        format!(
            "You are working in your own copy of the project at {}. Deck folds your file changes back into the main folder when your turn ends. Don't commit, push, switch branches, or build installers here.",
            path.display()
        )
    }
}

// Cancellation or a dropped task releases the reservation as well.
struct EditorGuard<'a> {
    editor: Arc<Mutex<Option<ParticipantId>>>,
    sink: Sink<'a>,
    retained: bool,
}
impl EditorGuard<'_> { fn retain(&mut self) { self.retained = true; } }
impl Drop for EditorGuard<'_> {
    fn drop(&mut self) {
        if self.retained { return; }
        let mut editor = self.editor.lock().unwrap();
        *editor = None;
        (self.sink)(RoomEvent::EditorChanged { id: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RoomOptions;

    #[test]
    fn a_role_change_reaches_the_next_turn_including_goal_turns_but_never_chats() {
        futures::executor::block_on(async {
            let bot = Arc::new(crate::testing::ScriptedParticipant::new("coder", &["one", "two", "three"]));
            let id = bot.config().id.clone();
            let held = Arc::new(Mutex::new(crate::AgentRoles::new()));
            let lookup: crate::RoleLookup = { let held = held.clone(); Arc::new(move |_: &Room| held.lock().unwrap().clone()) };
            let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()).with_role_lookup(lookup.clone()));
            let turn = || async { runtime.begin_turn(vec![id.clone()], Some(0)).await.unwrap().with_runner_context("Goal".into(), false) };
            runtime.run(turn().await, &|_| {}).await;
            held.lock().unwrap().insert(id.clone(), vec!["Worker"]);
            runtime.run(turn().await, &|_| {}).await;
            let requests = bot.requests();
            assert!(!requests[0].system.contains("Roles the person gave"));
            assert!(requests[1].system.contains("only model in the room right now.\nRoles the person gave agents here: coder (@coder, you): Worker. "), "{}", requests[1].system);
            let chat = Room::new(vec![bot.clone()], RoomOptions::default()).with_kind(crate::RoomKind::Chat).with_role_lookup(lookup);
            assert!(!chat.next_steps_request(&id).unwrap().1.system.contains("Roles the person gave"));
        });
    }

    #[test]
    fn post_stop_cancels_only_the_original_turn() {
        futures::executor::block_on(async {
            let bot = Arc::new(crate::testing::ScriptedParticipant::new("coder", &["Done"]));
            let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
            let next = || runtime.begin_turn(vec![bot.config().id.clone()], Some(0));
            let mut first = next().await.unwrap();
            let stops = first.bind_post_stops(std::slice::from_ref(bot.config())).unwrap();
            stops[0].cancel();
            runtime.run(first, &|_| {}).await;
            assert_eq!(stops[0].outcome(), Some(PostOutcome::Stopped));
            assert!(bot.requests().is_empty());
            let mut second = next().await.unwrap();
            let later = second.bind_post_stops(std::slice::from_ref(bot.config())).unwrap();
            stops[0].cancel();
            runtime.run(second, &|_| {}).await;
            assert_eq!(bot.requests().len(), 1);
            later[0].cancel();
            assert_eq!(later[0].outcome(), Some(PostOutcome::Succeeded), "a late Stop cannot rewrite a finished turn");
        });
    }

    #[test]
    fn stale_mentions_skip_stopped_helpers_without_consuming_capacity_or_cancelling_a_new_post() {
        futures::executor::block_on(async {
            let worker = Arc::new(crate::testing::ScriptedParticipant::new("worker", &["ok"]));
            let a = Arc::new(crate::testing::ScriptedParticipant::new("a", &["fresh"]));
            let b = Arc::new(crate::testing::ScriptedParticipant::new("b", &["help"]));
            let runtime = ConcurrentRoom::new(Room::new(vec![worker, a.clone(), b.clone()], RoomOptions::default()));
            let turn = runtime.begin_turn(vec![ParticipantId::new("worker")], Some(0)).await.unwrap();
            let scope = turn.helper_scope();
            let aid = ParticipantId::new("a");
            let bid = ParticipantId::new("b");
            runtime.stop(Some(&aid));
            let fresh = runtime.begin_post("new request", Some(vec![aid.clone()]), &|_| {}).await.unwrap();
            let late = runtime.begin_turn(vec![aid.clone(), bid.clone()], Some(0)).await.unwrap();
            let helpers = scope.admit(late, 1).unwrap();
            assert_eq!(helpers.recipients(), vec![bid.clone()]);
            runtime.run(helpers, &|_| {}).await;
            runtime.run(fresh, &|_| {}).await;
            assert_eq!(a.requests().len(), 1);
            assert_eq!(b.requests().len(), 1);
            let next = runtime.begin_turn(vec![aid.clone()], Some(0)).await.unwrap();
            assert!(scope.admit(next, 1).is_none());
            let later = runtime.begin_turn(vec![aid.clone()], Some(0)).await.unwrap();
            let current = later.helper_scope();
            let follow_up = runtime.begin_turn(vec![aid.clone(), bid], Some(0)).await.unwrap();
            let allowed = current.admit(follow_up, 1).unwrap();
            assert_eq!(allowed.recipients(), vec![aid.clone()]);
            drop(later);
            runtime.stop(Some(&aid));
            runtime.run(allowed, &|_| {}).await;
            assert_eq!(a.requests().len(), 1);
        });
    }

    #[test]
    fn review_turn_keeps_read_access_and_rejects_a_replaced_reviewer() {
        futures::executor::block_on(async {
            let mut profile = crate::testing::ScriptedParticipant::new("reviewer", &["Checked"]).config().clone();
            profile.access = Access::Full;
            let bot = Arc::new(crate::testing::ScriptedParticipant::from_config(profile.clone()));
            let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
            runtime.room.lock().await.plan_handle().store(true, Ordering::SeqCst);
            let batch = runtime.begin_turn(vec![profile.id.clone()], Some(0)).await.unwrap()
                .read_only_review(profile.clone(), "Only review the patch");
            runtime.run(batch, &|_| {}).await;
            let sent = bot.requests();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].access, Some(Access::Read));
            assert!(!sent[0].plan);
            assert!(sent[0].system.contains("Only review the patch"));
            assert_eq!(bot.config().access, Access::Full);
            assert!(runtime.room.lock().await.plan_handle().load(Ordering::SeqCst));

            let batch = runtime.begin_turn(vec![profile.id.clone()], Some(0)).await.unwrap()
                .read_only_review(profile.clone(), "Only review the patch");
            profile.persona = "Changed after selection".into();
            let replacement = Arc::new(crate::testing::ScriptedParticipant::from_config(profile));
            assert!(runtime.room.lock().await.replace_participant(replacement.clone()));
            let failure = AtomicBool::new(false);
            runtime.run(batch, &|event| {
                if matches!(event, RoomEvent::Failed { .. }) { failure.store(true, Ordering::SeqCst); }
            }).await;
            assert!(failure.load(Ordering::SeqCst));
            assert!(replacement.requests().is_empty());
        });
    }

    #[test]
    fn review_never_enters_copy_preflight_or_registers_a_device_lease() {
        struct RoomCapabilities;
        impl CopyProvider for RoomCapabilities {
            fn copy_for<'a>(&'a self, _: &'a ParticipantId) -> BoxFuture<'a, Result<PathBuf, String>> {
                panic!("read-only review requested a writable copy")
            }
            fn active_copy<'a>(&'a self, _: &'a ParticipantId) -> BoxFuture<'a, Option<CopyGrant>> {
                panic!("read-only review inspected writable copies")
            }
            fn turn_finished<'a>(&'a self, _: &'a ParticipantId, _: bool, _: Arc<AtomicBool>) -> BoxFuture<'a, ()> {
                panic!("read-only review finished a writable copy")
            }
        }
        impl TurnLifecycleHook for RoomCapabilities {
            fn start<'a>(&'a self, _: &'a ParticipantId, _: &'a mut TurnRequest, _: Access) -> BoxFuture<'a, Option<Box<dyn Send>>> {
                panic!("read-only review entered the device lifecycle")
            }
        }

        futures::executor::block_on(async {
            for (shared_gate, sequential) in [(false, false), (true, false), (true, true)] {
                let mut profile = crate::testing::ScriptedParticipant::new("reviewer", &["Checked"]).config().clone();
                profile.access = Access::Full;
                let bot = Arc::new(crate::testing::ScriptedParticipant::from_config(profile.clone()));
                let builder = Arc::new(crate::testing::ScriptedParticipant::new("builder", &[]));
                let room = Room::new(vec![bot.clone(), builder], RoomOptions::default());
                let mut runtime = ConcurrentRoom::new(room)
                    .with_copies(Arc::new(RoomCapabilities))
                    .with_turn_lifecycle(Arc::new(RoomCapabilities));
                if shared_gate {
                    runtime = runtime.with_write_gate(crate::CheckoutWriteGate::new(), None);
                }
                let mut batch = runtime.begin_turn(vec![profile.id.clone()], Some(0)).await.unwrap()
                    .read_only_review(profile, "Review the patch");
                batch.sequential = sequential;
                runtime.run(batch, &|_| {}).await;
                let requests = bot.requests();
                assert_eq!(requests.len(), 1);
                assert_eq!(requests[0].access, Some(Access::Read));
                assert!(requests[0].computer.is_none());
            }
        });
    }

    #[test]
    fn held_post_waits_for_previous_ticket_and_commits_before_notifying() {
        futures::executor::block_on(async {
            let agent = ParticipantId::new("luna");
            let bot = Arc::new(crate::testing::ScriptedParticipant::new("luna", &["Done"]));
            let runtime = ConcurrentRoom::new(Room::new(vec![bot], RoomOptions::default()));
            let prior = runtime.begin_turn(vec![agent.clone()], Some(0)).await.unwrap();
            {
                let mut room = runtime.room.lock().await;
                room.update_participant_holds(|holds| {
                    holds.pause(agent.clone(), "pause-1".into());
                    Ok(())
                }, &|_| Ok(())).unwrap();
                room.enqueue_held_message(&agent, "pause-1", crate::HeldMessage {
                    id: "message-1".into(), text: "Please follow up".into(),
                    interactive_answers: None, keep_default: false, skills: vec![],
                }, &|_| Ok(())).unwrap();
                room.update_participant_holds(|holds| {
                    assert!(holds.resume(&agent, "pause-1"));
                    Ok(())
                }, &|_| Ok(())).unwrap();
            }
            assert!(matches!(runtime.begin_held_work_post(&agent, "pause-1", "message-1",
                &|_| panic!("saved while the previous ticket still owned the slot"), &|_| panic!("published before saving"),
            ).await.unwrap(), HeldWorkPost::Busy));
            drop(prior);

            let saved = AtomicBool::new(false);
            let result = runtime.begin_held_work_post(&agent, "pause-1", "message-1", &|snapshot| {
                assert!(snapshot.participant_holds.get(&agent).unwrap().queue.is_empty());
                assert_eq!(snapshot.client_messages["message-1"].state, crate::ClientMessageState::Running);
                assert_eq!(snapshot.transcript[0].text, "Please follow up");
                saved.store(true, Ordering::SeqCst);
                Ok(())
            }, &|event| {
                assert!(saved.load(Ordering::SeqCst));
                assert!(matches!(event, RoomEvent::MessageAdded { .. }));
            }).await.unwrap();
            let HeldWorkPost::Ready(batch) = result else { panic!("the free slot should accept the held head"); };
            assert_eq!(batch.client_message_id(), Some("message-1"));
            runtime.run(batch, &|_| {}).await;
            assert_eq!(runtime.room.lock().await.transcript()[1].text, "Done");
        });
    }
}
