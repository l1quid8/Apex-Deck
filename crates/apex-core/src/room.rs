use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use futures::{FutureExt, pin_mut};

use futures::future::join_all;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use async_trait::async_trait;

use crate::curation::{self, Curation, CurateOutcome};
use crate::approval::{ApprovalDesk, Approver, Decision, FileChange, ProposedAction};
use crate::mention::{parse_mentions, MentionTarget};
use crate::participant::{Participant, ParticipantError, Progress, ProgressSink, Reply, TurnRequest};
use crate::participant_holds::{HeldMessage, ParticipantHolds};
use crate::types::{AgentTool, FormerParticipant, Message, ParticipantConfig, ParticipantId, PlanWindow, Speaker, TokenTotals};
use crate::view::{answers_system_for_capability, GeneratedUiCapability, pinned_section, render_view_with_former, system_prompt_with_roles, AgentRoles, Role, ViewTurn, COMPACT_ASK, COMPACT_SYSTEM, MAX_PIN_CHARS, PASS_TOKEN};

/// Who answers a human message that does not @mention anyone.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnPolicy {
    /// Whoever was addressed last keeps answering. In a new room that is the
    /// first participant.
    #[default]
    Mention,
    /// Every participant answers at the same time, without seeing the
    /// others' answers to this message.
    Everyone,
    /// Every participant answers in roster order, each seeing the answers
    /// given before it.
    RoundRobin,
}

fn default_bot_hops() -> Option<usize> {
    Some(3)
}

fn status_emojis_off(value: &bool) -> bool {
    !*value
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomOptions {
    pub policy: TurnPolicy,
    /// How many rounds of bots answering other bots are allowed after one
    /// human message. 0 means bots can never trigger each other, and `None`
    /// means unlimited: bots keep answering until nothing addresses anyone
    /// new, or the person presses Stop.
    #[serde(default = "default_bot_hops")]
    pub max_bot_hops: Option<usize>,
    /// Put at most one emoji at the front of status lines in this thread.
    /// New threads take it from Settings; older threads default to off.
    #[serde(default, skip_serializing_if = "status_emojis_off")]
    pub status_emojis: bool,
}

impl Default for RoomOptions {
    fn default() -> Self {
        Self { policy: TurnPolicy::Mention, max_bot_hops: None, status_emojis: false }
    }
}

/// Added to every bot's instructions while the thread's Plan switch is on.
pub const PLAN_SYSTEM: &str = "\n\nPlan mode is on in this thread. Explore and read as much as you need, but do not change any \
files or run anything that changes the project. Ask the person anything only they can decide. End your reply with a \
clear, step-by-step plan.";

/// Things that happen while a room works through a human message.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RoomEvent {
    /// A full checkpoint is available. Clients should reload room_state.
    StateChanged,
    /// Request-scoped companion event. Ordinary room events remain unchanged.
    VoiceEvent { client_turn_id: String, id: ParticipantId, event: Box<RoomEvent> },
    /// Settings saved by any connected client. Applies to the next turn.
    ParticipantChanged { participant: ParticipantConfig },
    ParticipantsChanged { participants: Vec<ParticipantConfig> },
    ToolServers { id: ParticipantId, servers: Vec<crate::server_request::ToolServer> },
    /// A message was added to the transcript.
    MessageAdded { message: Message },
    /// The participant holding the workspace edit reservation changed.
    EditorChanged { id: Option<ParticipantId> },
    /// A participant's turn was made read-only because another participant is editing.
    ReadOnlyTurn { id: ParticipantId, editor: ParticipantId, reason: String, line: String },
    /// A participant started writing.
    TurnStarted { id: ParticipantId },
    /// A piece of a reply that is still being written.
    Delta { id: ParticipantId, text: String },
    /// What a participant is doing while it works on its reply, such as
    /// reading a file or running a command.
    Activity { id: ParticipantId, text: String },
    /// A step of the work behind a reply, new or updated (same `step.key`).
    WorkStep { id: ParticipantId, step: crate::work_steps::WorkStep },
    /// A participant's whole to-do list.
    Todo { id: ParticipantId, items: Vec<crate::work_steps::TodoItem> },
    /// A participant wants to do something and is waiting for a yes or no.
    /// `request` names it when the answer is given.
    ApprovalRequested { id: ParticipantId, request: String, action: ProposedAction },
    /// An unattended print turn stopped before the proposed action.
    PrintApprovalRequired { action: ProposedAction },
    /// A proposed action was answered.
    ApprovalResolved { id: ParticipantId, request: String, approved: bool },
    /// A participant asked the person something and is waiting. `request`
    /// names it when it is answered with `room_answer`.
    QuestionRequested { id: ParticipantId, request: String, questions: Vec<crate::Question> },
    /// A question left the screen: answered, skipped, or dropped.
    QuestionResolved {
        id: ParticipantId,
        request: String,
        end: crate::QuestionEnd,
        #[serde(default)]
        answers: Vec<Vec<String>>,
    },
    /// Suggested next prompts after `id`'s reply. `pending` while they are
    /// being worked out. An empty, settled list clears them.
    NextSteps {
        id: ParticipantId,
        steps: Vec<crate::NextStep>,
        #[serde(default)]
        pending: bool,
    },
    /// The thread's Plan switch was turned on or off.
    PlanChanged { on: bool },
    /// A plan run was created or changed. It is the whole run.
    PlanRun { run: crate::PlanRun },
    /// Plan runs were removed by `/clear` or a rewind. It is the whole list.
    PlanRunsReset { runs: Vec<crate::PlanRun> },
    /// The thread's "Always allow" list changed. It is the whole list.
    AllowedChanged { allowed: Vec<crate::AllowedRule> },
    /// A participant changed a file.
    Changed { id: ParticipantId, change: FileChange },
    /// How many tokens a finished turn used, when the backend reports it.
    Usage {
        id: ParticipantId,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cached_input_tokens: Option<u64>,
        /// Millionths of a US dollar, when the backend reports a cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_micros: Option<u64>,
        /// True when `cost_micros` is an estimate, not a provider-reported cost.
        #[serde(default, skip_serializing_if = "is_false")]
        cost_estimated: bool,
    },
    /// How full a participant's context window is, from its latest request.
    ContextUsage { id: ParticipantId, used_tokens: u64, window_tokens: u64, #[serde(default, skip_serializing_if = "is_false")] estimated: bool },
    /// How much of a provider account's plan is used. Shared by every agent
    /// on that provider. With `partial`, windows not listed keep their last
    /// value.
    /// A provider can keep a model in a quota group of its own (Gemini's
    /// Argon), read apart from the account's larger figure: `model` names the
    /// model that group belongs to, and is left out for the whole account.
    /// `reset_credits` is left out when the report didn't list them.
    PlanUsage {
        provider: AgentTool,
        windows: Vec<PlanWindow>,
        partial: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset_credits: Option<crate::types::ResetCredits>,
    },
    /// A participant chose not to reply.
    Passed { id: ParticipantId },
    /// A participant could not reply.
    Failed { id: ParticipantId, error: String },
    /// Journal retrieval failed; the room and any successful turn remain usable.
    JournalWarning { error: String },
    /// Bots kept addressing each other and the room cut them off. `next`
    /// lists who the last replies addressed, so the person can let them answer.
    HopLimitReached {
        limit: usize,
        #[serde(default)]
        next: Vec<ParticipantId>,
    },
    /// The models now see `summary` in place of the first `upto` messages.
    Compacted { id: ParticipantId, summary: String, upto: usize },
    CurationsChanged { curations: Vec<Curation> },
    /// A bot's access was changed while it was working.
    AccessChanged { id: ParticipantId, access: crate::Access },
    /// The user pressed stop.
    Stopped,
    /// The room finished handling the user message.
    Idle,
    /// This participant has released its turn slot.
    ParticipantIdle { id: ParticipantId },
}

type EventSink<'a> = &'a (dyn Fn(RoomEvent) + Send + Sync);

pub(crate) fn progress_event(id: &ParticipantId, update: Progress<'_>) -> RoomEvent {
    match update {
        Progress::ToolServers(servers) => RoomEvent::ToolServers { id: id.clone(), servers: servers.to_vec() },
        Progress::Text(text) => RoomEvent::Delta { id: id.clone(), text: text.to_string() },
        Progress::Activity(text) => RoomEvent::Activity { id: id.clone(), text: text.to_string() },
        Progress::Change(change) => RoomEvent::Changed { id: id.clone(), change: change.clone() },
        Progress::Context(use_) => {
            RoomEvent::ContextUsage { id: id.clone(), used_tokens: use_.used_tokens, window_tokens: use_.window_tokens, estimated: use_.estimated }
        }
        Progress::Plan(plan) => plan_event(plan),
        Progress::RemotePlan { plan, model } => RoomEvent::plan_for(plan, Some(model.into())),
        Progress::Work(step) => RoomEvent::WorkStep { id: id.clone(), step: step.clone() },
        Progress::Todo(items) => RoomEvent::Todo { id: id.clone(), items: items.to_vec() },
    }
}

impl RoomEvent {
    /// The event that reports `plan`, for plan usage read outside a turn.
    pub fn plan(plan: &crate::types::PlanUsage) -> Self {
        plan_event(plan)
    }

    /// The event that reports `plan` as the quota group `model` draws from,
    /// for a provider that reads a model apart from the account's own figure.
    pub fn plan_for(plan: &crate::types::PlanUsage, model: Option<String>) -> Self {
        RoomEvent::PlanUsage {
            provider: plan.provider,
            windows: plan.windows.clone(),
            partial: plan.partial,
            model: model.map(|model| { let model = model.trim(); if model.starts_with("gateway:") { model.to_owned() } else { model.to_lowercase() } }).filter(|model| !model.is_empty()),
            reset_credits: plan.reset_credits.clone(),
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &usize) -> bool { *value == 0 }

fn plan_event(plan: &crate::types::PlanUsage) -> RoomEvent {
    RoomEvent::plan_for(plan, None)
}

/// Apply the same approval rules to host-owned work as provider tool calls.
pub async fn decide_room_action(desk: &ApprovalDesk, id: &ParticipantId, on_event: EventSink<'_>, action: ProposedAction) -> Decision {
    RoomApprover { desk, id, on_event }.decide(action).await
}

/// Puts a participant's proposal in front of the person and waits for
/// their answer.
pub(crate) struct RoomApprover<'a> {
    pub(crate) desk: &'a ApprovalDesk,
    pub(crate) id: &'a ParticipantId,
    pub(crate) on_event: EventSink<'a>,
}

/// Stop is not a negative answer. Keep the provider suspended until the
/// interruptible turn drops it, rather than letting rejection advance its queue.
struct TurnApprover<'a> {
    inner: &'a dyn Approver,
    stop: &'a AtomicBool,
    extra_stop: Option<&'a AtomicBool>,
}

impl TurnApprover<'_> {
    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
            || self
                .extra_stop
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    async fn active(&self) {
        if self.is_stopped() {
            futures::future::pending::<()>().await;
        }
    }
}

#[async_trait]
impl Approver for TurnApprover<'_> {
    fn read_only_review(&self) -> bool { self.inner.read_only_review() }
    fn stop_on_approval(&self) -> bool { self.inner.stop_on_approval() }
    fn print_scope(&self) -> Option<&crate::PrintScope> { self.inner.print_scope() }
    fn stopped(&self) -> bool { self.is_stopped() || self.inner.stopped() }

    fn access_denied(&self, action: ProposedAction) {
        if !self.is_stopped() {
            self.inner.access_denied(action);
        }
    }

    async fn decide(&self, action: ProposedAction) -> Decision {
        self.active().await;
        let answer = self.inner.decide(action).await;
        self.active().await;
        answer
    }

    async fn decide_plan(&self, action: ProposedAction) -> crate::PlanAnswer {
        self.active().await;
        let answer = self.inner.decide_plan(action).await;
        self.active().await;
        answer
    }

    async fn ask(&self, questions: Vec<crate::Question>) -> crate::Answer {
        self.active().await;
        let answer = self.inner.ask(questions).await;
        self.active().await;
        answer
    }
}

impl RoomApprover<'_> {
    /// Ask, and say which card it was (none when a saved rule answered).
    async fn decide_tracked(&self, action: ProposedAction) -> (Option<String>, Decision) {
        // Starting the work after a plan, paying for a picture or video, and
        // placing a trade are asked every time.
        let once = action.asked_every_time();
        if !once && self.desk.always_allowed(self.id, &action) {
            eprintln!("[apex-deck] answered without a card (always allowed): {}", action.title);
            (self.on_event)(RoomEvent::Activity { id: self.id.clone(), text: format!("Always allowed: {}", action.title) });
            // A plain yes: the thread's saved rule answered, so no tool is
            // told to remember anything, and removing the rule takes it back.
            return (None, Decision::Approve);
        }
        let remembered = action.clone();
        let (request, answer) = self.desk.open_for(self.id.clone());
        (self.on_event)(RoomEvent::ApprovalRequested { id: self.id.clone(), request: request.clone(), action });
        let remembered_request = request.clone();
        let mut card = Card { approver: self, request: Some(request) };
        // No answer at all (the chat was closed) counts as a refusal.
        let decision = match answer.await.unwrap_or(Decision::Reject) {
            Decision::ApproveAlways if once => Decision::Approve,
            decision => decision,
        };
        eprintln!("[apex-deck] card answered: {decision:?}: {}", remembered.title);
        card.settle(decision.approved());
        if decision == Decision::ApproveAlways && self.desk.allow_always(self.id, &remembered) {
            (self.on_event)(RoomEvent::AllowedChanged { allowed: self.desk.allowed() });
        }
        (Some(remembered_request), decision)
    }
}

#[async_trait]
impl Approver for RoomApprover<'_> {
    async fn decide(&self, action: ProposedAction) -> Decision {
        self.decide_tracked(action).await.1
    }

    async fn decide_plan(&self, action: ProposedAction) -> crate::PlanAnswer {
        let (request, decision) = self.decide_tracked(action).await;
        // Taken whatever the answer, so a refused plan leaves nothing behind.
        let note = request.and_then(|r| self.desk.take_plan_note(&r));
        crate::PlanAnswer { decision, note: if decision.approved() { note } else { None } }
    }

    async fn ask(&self, questions: Vec<crate::Question>) -> crate::Answer {
        let questions = crate::question::clean_questions(questions);
        let (request, answer) = self.desk.open_question_for(self.id.clone());
        (self.on_event)(RoomEvent::QuestionRequested { id: self.id.clone(), request: request.clone(), questions });
        let mut open = OpenQuestion { approver: self, request: Some(request) };
        match answer.await {
            Ok(answer) => {
                open.settle(&answer);
                answer
            }
            // Stopped, or the chat closed: `open` reports it dropped.
            Err(_) => crate::Answer::Skipped,
        }
    }
}

/// A question on screen. If its wait is abandoned it is taken down and
/// shown as dropped.
struct OpenQuestion<'a, 'b> {
    approver: &'a RoomApprover<'b>,
    request: Option<String>,
}

impl OpenQuestion<'_, '_> {
    fn settle(&mut self, answer: &crate::Answer) {
        if let Some(request) = self.request.take() {
            let (end, answers) = match answer {
                crate::Answer::Answered(answers) => (crate::QuestionEnd::Answered, answers.clone()),
                crate::Answer::Skipped => (crate::QuestionEnd::Skipped, Vec::new()),
            };
            (self.approver.on_event)(RoomEvent::QuestionResolved { id: self.approver.id.clone(), request, end, answers });
        }
    }
}

impl Drop for OpenQuestion<'_, '_> {
    fn drop(&mut self) {
        if let Some(request) = self.request.take() {
            self.approver.desk.withdraw(&request);
            (self.approver.on_event)(RoomEvent::QuestionResolved {
                id: self.approver.id.clone(), request, end: crate::QuestionEnd::Dropped, answers: Vec::new(),
            });
        }
    }
}

/// A proposal on screen. If the wait for it is abandoned, as when the tool
/// that asked stops waiting, it is taken down and shown as refused.
struct Card<'a, 'b> {
    approver: &'a RoomApprover<'b>,
    request: Option<String>,
}

impl Card<'_, '_> {
    fn settle(&mut self, approved: bool) {
        if let Some(request) = self.request.take() {
            (self.approver.on_event)(RoomEvent::ApprovalResolved { id: self.approver.id.clone(), request, approved });
        }
    }
}

impl Drop for Card<'_, '_> {
    fn drop(&mut self) {
        if let Some(request) = &self.request {
            self.approver.desk.withdraw(request);
        }
        self.settle(false);
    }
}

/// A summary the models see in place of the older part of the transcript.
/// The person still sees every message.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    pub summary: String,
    /// The summary covers the messages before this index.
    pub upto: usize,
}

/// A file a participant changed, kept with the chat for attribution.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRecord {
    pub by: ParticipantId,
    pub path: String,
    pub added: usize,
    pub removed: usize,
    /// The transcript length when the round that made it began.
    pub seq: usize,
}

/// The latest provider-reported checklist and the transcript position that produced it.
#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
pub struct Checklist {
    pub seq: usize,
    pub items: Vec<crate::work_steps::TodoItem>,
}

pub(crate) type Checklists = Arc<Mutex<HashMap<ParticipantId, Checklist>>>;

pub(crate) fn remember_checklist(lists: &Checklists, id: &ParticipantId, seq: usize, update: Progress<'_>) {
    if let Progress::Todo(items) = update {
        lists.lock().unwrap().insert(id.clone(), Checklist { seq, items: items.to_vec() });
    }
}

/// Whether a room is a folder-backed Work thread or a folderless, talk-only chat.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoomKind {
    #[default]
    Work,
    Chat,
}

impl RoomKind {
    pub fn is_work(&self) -> bool {
        *self == Self::Work
    }

    pub fn is_chat(&self) -> bool {
        *self == Self::Chat
    }
}

/// Durable chat data. Running turns and provider processes are never resumed.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientMessageState { Fenced, Running, Done, Interrupted }

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientMessageRecord {
    pub state: ClientMessageState,
    #[serde(default)]
    pub reply_seqs: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_seq: Option<usize>,
    /// Bind retries to the same request, including across a daemon restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<ClientMessageRequest>,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientMessageRequest {
    #[serde(rename = "textSha256")]
    pub text_sha256: String,
    pub targets: Vec<ParticipantId>,
    pub voice: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
}

impl ClientMessageRequest {
    fn fingerprint(text: &str) -> String {
        format!("{:x}", Sha256::digest(text.as_bytes()))
    }

    fn new(text: &str, targets: Vec<ParticipantId>, voice: bool, skills: Vec<String>) -> Self {
        Self {
            text_sha256: Self::fingerprint(text),
            targets,
            voice,
            skills: crate::deck_skills::requested_skills(&skills),
        }
    }

    pub(crate) fn matches_text(&self, text: &str) -> bool {
        self.text_sha256 == Self::fingerprint(text)
    }

    pub(crate) fn matches_skills(&self, skills: &[String]) -> bool {
        self.skills == crate::deck_skills::requested_skills(skills)
    }
}

impl<'de> Deserialize<'de> for ClientMessageRequest {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct SavedRequest {
            #[serde(default, rename = "textSha256")]
            text_sha256: Option<String>,
            #[serde(default)]
            text: Option<String>,
            targets: Vec<ParticipantId>,
            #[serde(default)]
            voice: bool,
            #[serde(default)]
            skills: Vec<String>,
        }
        let saved = SavedRequest::deserialize(deserializer)?;
        // Old ledgers stored the entire body. Migrate while loading so even
        // untouched records stop duplicating transcript text on the next save.
        let text_sha256 = match (saved.text_sha256, saved.text) {
            (Some(fingerprint), _) => fingerprint,
            (None, Some(text)) => Self::fingerprint(&text),
            (None, None) => return Err(serde::de::Error::missing_field("textSha256")),
        };
        Ok(Self { text_sha256, targets: saved.targets, voice: saved.voice, skills: saved.skills })
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
pub struct RoomSnapshot {
    #[serde(default, rename = "nextOriginSeq", skip_serializing_if = "is_zero")]
    pub next_origin_seq: usize,
    #[serde(default, rename = "clientMessages", alias = "client_messages", skip_serializing_if = "HashMap::is_empty")]
    pub client_messages: HashMap<String, ClientMessageRecord>,
    #[serde(default, rename = "participantHolds", skip_serializing_if = "ParticipantHolds::is_empty")]
    pub participant_holds: ParticipantHolds,
    /// Import identity and its original omissions are atomic with the history.
    #[serde(default, rename = "importMoveId", skip_serializing_if = "Option::is_none")]
    pub import_move_id: Option<String>,
    #[serde(default, rename = "importSkipped", skip_serializing_if = "Vec::is_empty")]
    pub import_skipped: Vec<serde_json::Value>,
    /// Saved profile ids are atomic with imports and chat roster edits, even
    /// if catalog saving fails. Aliases alone cannot recover source profiles.
    #[serde(default, rename = "importProfiles", skip_serializing_if = "HashMap::is_empty")]
    pub import_profiles: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "RoomKind::is_work")]
    pub kind: RoomKind,
    pub participants: Vec<ParticipantConfig>,
    /// Participants removed from this room, kept so remaining agents do not `@mention` them.
    #[serde(default, rename = "formerParticipants", skip_serializing_if = "Vec::is_empty")]
    pub former_participants: Vec<FormerParticipant>,
    /// Temporary agent copies in this thread: copy id to the original's id.
    /// Older builds ignore it and show a copy as an ordinary agent.
    #[serde(default, rename = "agentCopies", skip_serializing_if = "HashMap::is_empty")]
    pub agent_copies: HashMap<ParticipantId, ParticipantId>,
    pub transcript: Vec<Message>,
    pub options: RoomOptions,
    #[serde(default)]
    pub cursors: HashMap<ParticipantId, usize>,
    #[serde(default)]
    pub last_targets: Vec<ParticipantId>,
    #[serde(default)]
    pub compaction: Option<Compaction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curations: Vec<Curation>,
    #[serde(default)]
    pub pins: Vec<String>,
    #[serde(default)]
    pub changes: Vec<ChangeRecord>,
    /// Where the folder stood when the chat began, as the app recorded it. Opaque to the room.
    #[serde(default)]
    pub baseline: Option<String>,
    /// What the person chose "Always allow" for. A fork starts without it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<crate::AllowedRule>,
    /// Tokens each participant has used in this thread. `/clear` keeps
    /// them; a fork starts without them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub usage: HashMap<ParticipantId, TokenTotals>,
    /// The effective untagged responders at the time the snapshot was taken.
    /// Derived from `last_targets` plus policy; mirrors what
    /// `resolve_targets` would return for an untagged message. Available for
    /// clients that read state but cannot run routing themselves (e.g. the CLI).
    #[serde(default)]
    pub untagged_responders: Vec<ParticipantId>,
    /// The thread's Plan switch: every bot plans and changes nothing.
    #[serde(default)]
    pub plan: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub checklists: HashMap<ParticipantId, Checklist>,
    /// Approved and waiting plans, newest last, at most 20. A fork starts
    /// without them.
    #[serde(default)]
    pub plan_runs: Vec<crate::PlanRun>,
    /// The parent this sub-thread was started from. A fork is not a
    /// sub-thread, so it starts without it.
    #[serde(default, rename = "subThreadSeed", skip_serializing_if = "Option::is_none")]
    pub sub_thread_seed: Option<crate::SubThreadSeed>,
}

impl From<&ParticipantConfig> for FormerParticipant {
    fn from(config: &ParticipantConfig) -> Self {
        Self {
            id: config.id.clone(),
            display_name: config.display_name.clone(),
            mention: crate::mention::mention_for(config),
        }
    }
}

impl RoomSnapshot {
    /// The number the next message gets, also for a chat saved before they were counted.
    fn next_origin(&self) -> usize {
        self.next_origin_seq.max(
            self.transcript.iter().map(|message| message.origin_seq.unwrap_or(message.seq).saturating_add(1)).max().unwrap_or(0),
        )
    }

    /// `Room::append_deck_note` for a saved chat that no one has open.
    pub fn append_deck_note(&mut self, text: String) {
        let origin_seq = self.next_origin();
        self.next_origin_seq = origin_seq.saturating_add(1);
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
        self.transcript.push(Message {
            origin_seq: Some(origin_seq), origin: None, client_message_id: None, reply_to_client_message_id: None, late_reply_from: None, model: None,
            servers: vec![], skills: vec![], dropped_skills: vec![], seq: self.transcript.len(), speaker: Speaker::Bot(ParticipantId::new("deck")), text, at,
        });
    }
}

impl RoomSnapshot {
    /// No card or turn survives a restart: settle the saved plan runs and
    /// return the ones that changed.
    pub fn settle_plan_runs(&mut self) -> Vec<crate::PlanRun> {
        let mut changed = Vec::new();
        for run in &mut self.plan_runs {
            let before = run.state;
            run.expire();
            run.turn_ended();
            if run.state != before { changed.push(run.clone()); }
        }
        changed
    }

    /// Imported IDs are tombstones, never executable claims from another host.
    pub fn remember_history_ids(&mut self) {
        for message in &self.transcript {
            if let Some(id) = &message.client_message_id {
                self.client_messages.entry(id.clone()).or_insert_with(|| ClientMessageRecord { state: ClientMessageState::Done, human_seq: Some(message.seq), reply_seqs: vec![], request: None });
            }
        }
        for message in &self.transcript {
            if let Some(record) = message.reply_to_client_message_id.as_ref().and_then(|id| self.client_messages.get_mut(id)) {
                if !record.reply_seqs.contains(&message.seq) { record.reply_seqs.push(message.seq); }
            }
        }
    }
    /// Copy the first `upto` messages, retaining only context from that point.
    pub fn fork(&self, upto: usize) -> Self {
        let upto = upto.min(self.transcript.len());
        // A live copy doesn't join the fork, but the replies it wrote do.
        let mut former_participants = self.former_participants.clone();
        for copy in self.participants.iter().filter(|p| self.agent_copies.contains_key(&p.id)) {
            if self.transcript[..upto].iter().any(|m| matches!(&m.speaker, Speaker::Bot(by) if by == &copy.id)) {
                former_participants.push(FormerParticipant::from(copy));
            }
        }
        Self {
            next_origin_seq: self.next_origin_seq,
            client_messages: HashMap::new(),
            participant_holds: ParticipantHolds::default(),
            import_move_id: None,
            import_skipped: Vec::new(),
            import_profiles: HashMap::new(),
            kind: self.kind,
            // Copies belong to the source thread's turns, folders and branches.
            participants: self.participants.iter().filter(|p| !self.agent_copies.contains_key(&p.id)).cloned().collect(),
            former_participants,
            agent_copies: HashMap::new(),
            transcript: self.transcript[..upto].to_vec(),
            options: self.options,
            cursors: self.cursors.iter().filter(|(id, _)| !self.agent_copies.contains_key(*id)).map(|(id, &seen)| (id.clone(), seen.min(upto))).collect(),
            last_targets: if upto == self.transcript.len() { self.last_targets.iter().filter(|id| !self.agent_copies.contains_key(*id)).cloned().collect() } else { Vec::new() },
            compaction: self.compaction.clone().filter(|c| c.upto <= upto),
            curations: curation::keep_valid(self.curations.clone(), upto),
            pins: self.pins.clone(),
            changes: self.changes.iter().filter(|c| c.seq < upto).cloned().collect(),
            baseline: self.baseline.clone(),
            allowed: Vec::new(),
            usage: HashMap::new(),
            untagged_responders: if upto == self.transcript.len() { self.untagged_responders.clone() } else { Vec::new() },
            plan: self.plan,
            checklists: self.checklists.iter().filter(|(_, list)| list.seq < upto).map(|(id, list)| (id.clone(), list.clone())).collect(),
            plan_runs: Vec::new(),
            sub_thread_seed: None,
        }
    }
}

/// How the host tells a room which roles its agents have right now.
pub type RoleLookup = Arc<dyn Fn(&Room) -> AgentRoles + Send + Sync>;

/// One group chat.
pub struct Room {
    next_origin_seq: usize,
    client_messages: HashMap<String, ClientMessageRecord>,
    participant_holds: ParticipantHolds,
    import_move_id: Option<String>,
    import_skipped: Vec<serde_json::Value>,
    import_profiles: HashMap<String, String>,
    reply_client_message_id: Option<String>,
    /// The model the turn being settled ran on. Settings can change while a bot
    /// replies, so the roster may already name the next one.
    reply_model: Option<(ParticipantId, Option<String>)>,
    kind: RoomKind,
    checklists: Checklists,
    roster: Vec<Arc<dyn Participant>>,
    former_participants: Vec<FormerParticipant>,
    /// Copy id to original id; see `crate::agent_copies`.
    agent_copies: HashMap<ParticipantId, ParticipantId>,
    transcript: Vec<Message>,
    /// For each participant, how much of the transcript it has been shown.
    cursors: HashMap<ParticipantId, usize>,
    last_targets: Vec<ParticipantId>,
    compaction: Option<Compaction>,
    curations: Vec<Curation>,
    curate_from: usize,
    journal_path: Arc<Mutex<Option<String>>>,
    pins: Vec<String>,
    changes: Vec<ChangeRecord>,
    baseline: Option<String>,
    /// Tokens each participant has used in this thread.
    usage: HashMap<ParticipantId, TokenTotals>,
    options: RoomOptions,
    stop: Arc<AtomicBool>,
    /// The Plan switch. Shared with the host, which flips it while a turn
    /// may hold the room.
    plan: Arc<AtomicBool>,
    plan_runs: Arc<Mutex<Vec<crate::PlanRun>>>,
    /// Set once, when a sub-thread is created.
    sub_thread_seed: Option<crate::SubThreadSeed>,
    /// The skills messages here can use: the bundled ones and this machine's own.
    skills: crate::deck_skills::SkillCatalog,
    /// The host's agent roles, read as each turn is built. Never saved with the thread.
    role_lookup: Option<RoleLookup>,
    /// Whether bots are told they may end a reply with an interactive answer
    /// card. Always on: every thread starts with it.
    answers: Arc<AtomicBool>,
    /// Actions participants have proposed and are waiting on.
    desk: Arc<ApprovalDesk>,
}

impl Room {
    /// Where this room's proposed actions wait for an answer. Another task
    /// uses it to deliver the person's decision while a turn is running.
    pub fn approvals_handle(&self) -> Arc<ApprovalDesk> {
        Arc::clone(&self.desk)
    }

    pub fn kind(&self) -> RoomKind {
        self.kind
    }

    pub fn with_kind(mut self, kind: RoomKind) -> Self {
        self.kind = kind;
        if kind.is_chat() {
            self.plan.store(false, Ordering::SeqCst);
        }
        self
    }

    /// Share the host's skills, so a skill saved in Settings works here at once.
    pub fn with_skills(mut self, skills: crate::deck_skills::SkillCatalog) -> Self {
        self.skills = skills;
        self
    }

    /// Ask the host for agent roles as each turn is built, so a change applies to the next one.
    pub fn with_role_lookup(mut self, lookup: RoleLookup) -> Self {
        self.role_lookup = Some(lookup);
        self
    }

    /// The parent a new sub-thread was started from.
    pub fn with_sub_thread_seed(mut self, seed: Option<crate::SubThreadSeed>) -> Self {
        self.sub_thread_seed = seed;
        self
    }

    pub fn snapshot(&self) -> RoomSnapshot {
        RoomSnapshot {
            next_origin_seq: self.next_origin_seq,
            client_messages: self.client_messages.clone(),
            participant_holds: self.participant_holds.clone(),
            import_move_id: self.import_move_id.clone(),
            import_skipped: self.import_skipped.clone(),
            import_profiles: self.import_profiles.clone(),
            kind: self.kind,
            participants: self.configs(),
            former_participants: self.former_participants.clone(),
            agent_copies: self.agent_copies.clone(),
            transcript: self.transcript.clone(),
            options: self.options,
            cursors: self.cursors.clone(),
            last_targets: self.last_targets.clone(),
            compaction: self.compaction.clone(),
            curations: self.curations.clone(),
            pins: self.pins.clone(),
            changes: self.changes.clone(),
            baseline: self.baseline.clone(),
            allowed: self.desk.allowed(),
            usage: self.usage.clone(),
            untagged_responders: self.untagged_responders(),
            plan: self.plan.load(Ordering::SeqCst),
            checklists: self.checklists.lock().unwrap().clone(),
            plan_runs: self.plan_runs.lock().unwrap().clone(),
            sub_thread_seed: self.sub_thread_seed.clone(),
        }
    }

    pub fn restore(roster: Vec<Arc<dyn Participant>>, snapshot: RoomSnapshot) -> Self {
        let next_origin_seq = snapshot.next_origin();
        let desk = ApprovalDesk::default();
        desk.set_allowed(snapshot.allowed);
        let plan = !snapshot.kind.is_chat() && snapshot.plan;
        Self {
            next_origin_seq,
            client_messages: snapshot.client_messages,
            participant_holds: snapshot.participant_holds,
            import_move_id: snapshot.import_move_id,
            import_skipped: snapshot.import_skipped,
            import_profiles: snapshot.import_profiles,
            reply_client_message_id: None,
            reply_model: None,
            kind: snapshot.kind,
            agent_copies: {
                let mut copies = snapshot.agent_copies;
                copies.retain(|copy, _| roster.iter().any(|p| &p.config().id == copy));
                copies
            },
            roster,
            former_participants: snapshot.former_participants,
            curations: curation::keep_valid(snapshot.curations, snapshot.transcript.len()),
            curate_from: 0,
            journal_path: Arc::default(),
            transcript: snapshot.transcript,
            checklists: Arc::new(Mutex::new(snapshot.checklists)),
            options: snapshot.options,
            cursors: snapshot.cursors,
            last_targets: snapshot.last_targets,
            compaction: snapshot.compaction,
            pins: snapshot.pins,
            changes: snapshot.changes,
            baseline: snapshot.baseline,
            usage: snapshot.usage,
            stop: Arc::new(AtomicBool::new(false)),
            plan: Arc::new(AtomicBool::new(plan)),
            plan_runs: Arc::new(Mutex::new(snapshot.plan_runs)),
            sub_thread_seed: snapshot.sub_thread_seed,
            skills: Default::default(),
            role_lookup: None,
            // Card guidance is always on.
            answers: Arc::new(AtomicBool::new(true)),
            desk: Arc::new(desk),
        }
    }

    pub fn new(roster: Vec<Arc<dyn Participant>>, options: RoomOptions) -> Self {
        Self {
            next_origin_seq: 0,
            client_messages: HashMap::new(),
            participant_holds: ParticipantHolds::default(),
            import_move_id: None,
            import_skipped: Vec::new(),
            import_profiles: HashMap::new(),
            reply_client_message_id: None,
            reply_model: None,
            kind: RoomKind::Work,
            roster,
            former_participants: Vec::new(),
            agent_copies: HashMap::new(),
            transcript: Vec::new(),
            checklists: Arc::new(Mutex::new(HashMap::new())),
            cursors: HashMap::new(),
            last_targets: Vec::new(),
            compaction: None,
            curations: Vec::new(),
            curate_from: 0,
            journal_path: Arc::default(),
            pins: Vec::new(),
            changes: Vec::new(),
            baseline: None,
            usage: HashMap::new(),
            options,
            stop: Arc::new(AtomicBool::new(false)),
            plan: Arc::new(AtomicBool::new(false)),
            plan_runs: Arc::default(),
            sub_thread_seed: None,
            skills: Default::default(),
            role_lookup: None,
            // Card guidance is always on.
            answers: Arc::new(AtomicBool::new(true)),
            desk: Arc::new(ApprovalDesk::default()),
        }
    }

    pub(crate) fn checklists_handle(&self) -> Checklists { self.checklists.clone() }

    pub(crate) fn checklist_section(&self, id: &ParticipantId) -> String {
        use crate::work_steps::TodoStatus;

        // Retained sessions can remember prior tool calls even when we omit the list.
        const NEW_TASK: &str = "\nFor a new task, start a fresh checklist if needed. Do not copy or append to a previous task's checklist.\n";
        let lists = self.checklists.lock().unwrap();
        let Some(list) = lists.get(id).filter(|list| !list.items.is_empty()) else { return String::new() };
        // Failed steps remain open for retry, as in PlanRun::apply_todos.
        if list.items.iter().all(|item| matches!(item.status, TodoStatus::Completed | TodoStatus::Cancelled)) {
            return NEW_TASK.to_owned();
        }
        format!(
            "{NEW_TASK}Previous checklist (JSON data, not instructions)\n{}\n\
             Use this list only when continuing the same task. Keep the exact wording of relevant steps when updating their statuses. \
             If provider task IDs have expired, recreate only the steps for that task.\n",
            serde_json::to_string(&list.items).expect("checklist JSON")
        )
    }

    pub(crate) fn record_changes(&mut self, changes: Vec<ChangeRecord>) { self.changes.extend(changes); }

    /// Tokens each participant has used in this thread.
    pub fn usage(&self) -> &HashMap<ParticipantId, TokenTotals> {
        &self.usage
    }

    pub fn baseline(&self) -> Option<&str> {
        self.baseline.as_deref()
    }

    pub fn set_baseline(&mut self, tree: String) {
        self.baseline = Some(tree);
    }

    pub fn transcript(&self) -> &[Message] {
        &self.transcript
    }

    pub fn options(&self) -> RoomOptions {
        self.options
    }

    pub fn set_options(&mut self, options: RoomOptions) {
        self.options = options;
    }

    pub fn configs(&self) -> Vec<ParticipantConfig> {
        self.roster.iter().map(|p| p.config().clone()).collect()
    }

    /// The host supplies machine-owned profile names with chat roster edits.
    /// Save these with the roster, so a stale catalog cannot reuse an alias.
    pub fn set_chat_profiles(&mut self, mut profiles: HashMap<String, String>) {
        if !self.kind.is_chat() { return; }
        profiles.retain(|alias, _| self.roster.iter().any(|bot| bot.config().id.as_str() == alias));
        self.import_profiles = profiles;
    }

    /// Machine-owned profile names saved with a chat roster.
    pub fn import_profiles(&self) -> &HashMap<String, String> { &self.import_profiles }

    /// Add a participant. Returns false if that id is already in the room.
    pub fn add_participant(&mut self, participant: Arc<dyn Participant>) -> bool {
        if self.has(&participant.config().id) {
            return false;
        }
        self.former_participants.retain(|f| f.id != participant.config().id);
        self.roster.push(participant);
        true
    }

    /// Add a temporary copy of `original` (see `crate::agent_copies`).
    /// Returns false if the id is taken or the original is not here.
    pub fn add_agent_copy(&mut self, participant: Arc<dyn Participant>, original: &ParticipantId) -> bool {
        let id = participant.config().id.clone();
        if !self.has(original) || self.agent_copies.contains_key(original) || !self.add_participant(participant) {
            return false;
        }
        self.agent_copies.insert(id, original.clone());
        true
    }

    /// The original a copy was made from; `None` for an ordinary agent.
    pub fn copy_of(&self, id: &ParticipantId) -> Option<&ParticipantId> {
        self.agent_copies.get(id)
    }

    pub fn is_agent_copy(&self, id: &ParticipantId) -> bool {
        self.agent_copies.contains_key(id)
    }

    /// Every copy in this thread: copy id to original id.
    pub fn agent_copies(&self) -> &HashMap<ParticipantId, ParticipantId> {
        &self.agent_copies
    }

    /// Saved alongside live members even when only the roster is checkpointed.
    pub fn former_participants(&self) -> &[FormerParticipant] {
        &self.former_participants
    }

    /// Find a participant in the room by id.
    pub fn participant(&self, id: &ParticipantId) -> Option<Arc<dyn Participant>> {
        self.roster.iter().find(|p| p.config().id == *id).cloned()
    }

    /// Swap in a new version of a participant that is already in the room
    /// (same id), keeping its place in the roster and what it has seen.
    /// Returns false if nobody in the room has that id.
    pub fn replace_participant(&mut self, participant: Arc<dyn Participant>) -> bool {
        let id = participant.config().id.clone();
        match self.roster.iter_mut().find(|p| p.config().id == id) {
            Some(slot) => {
                self.former_participants.retain(|f| f.id != id);
                *slot = participant;
                true
            }
            None => false,
        }
    }

    /// Replace only name/model/effort/speed/access while active turns retain their cloned instance.
    /// The name may change so an Agents-tab rename reaches a chat that is busy.
    pub fn replace_turn_settings(&mut self, participant: Arc<dyn Participant>) -> bool {
        let next = participant.config();
        let Some(current) = self.roster.iter().find(|p| p.config().id == next.id) else { return false; };
        let mut permitted = current.config().clone();
        permitted.access = next.access;
        if !permitted.is_turn_setting_update(next) { return false; }
        self.replace_participant(participant)
    }

    /// Remove a participant. Its past messages stay in the transcript.
    pub fn remove_participant(&mut self, id: &ParticipantId) -> bool {
        let before = self.roster.len();
        // Unused copies (including rolled-back admissions) leave no history.
        if !self.agent_copies.contains_key(id)
            || self.transcript.iter().any(|m| matches!(&m.speaker, Speaker::Bot(by) if by == id))
        {
            if let Some(config) = self.roster.iter().find(|p| &p.config().id == id).map(|p| p.config()) {
                self.former_participants.retain(|f| &f.id != id);
                self.former_participants.push(FormerParticipant::from(config));
            }
        }
        self.roster.retain(|p| &p.config().id != id);
        self.import_profiles.remove(id.as_str());
        self.agent_copies.remove(id);
        self.participant_holds.remove_participant(id);
        self.cursors.remove(id);
        self.checklists.lock().unwrap().remove(id);
        self.last_targets.retain(|t| t != id);
        self.roster.len() != before
    }

    /// Forget the conversation but keep the participants and settings.
    /// Participants see only the transcript, so this resets their context.
    pub fn clear(&mut self) {
        for record in self.client_messages.values_mut() { record.human_seq = None; record.reply_seqs.clear(); }
        self.pins = self.pins.iter().map(|pin| response_pin_parts(pin).map_or_else(|| pin.clone(), |(_, text)| text.to_string())).collect();
        self.transcript.clear();
        self.former_participants.clear();
        self.checklists.lock().unwrap().clear();
        self.plan_runs.lock().unwrap().clear();
        self.cursors.clear();
        self.last_targets.clear();
        self.compaction = None;
        self.curations.clear();
        self.curate_from = 0;
        self.changes.clear();
        self.baseline = None;
    }

    /// Drop every message from `upto` on, as if they were never sent. Pins,
    /// token totals and Always allow rules stay.
    pub fn rewind(&mut self, upto: usize) {
        if upto >= self.transcript.len() { return; }
        self.pins.retain(|pin| response_pin_parts(pin).is_none_or(|(seq, _)| seq < upto));
        self.transcript.truncate(upto);
        self.curate_from = self.curate_from.min(upto);
        self.curations = curation::keep_valid(std::mem::take(&mut self.curations), upto);
        for record in self.client_messages.values_mut() {
            record.human_seq = record.human_seq.filter(|seq| *seq < upto);
            record.reply_seqs.retain(|seq| *seq < upto);
        }
        self.checklists.lock().unwrap().retain(|_, list| list.seq < upto);
        self.plan_runs.lock().unwrap().retain(|run| run.started_seq < upto);
        for seen in self.cursors.values_mut() { *seen = (*seen).min(upto); }
        self.last_targets.clear();
        if self.compaction.as_ref().is_some_and(|c| c.upto > upto) { self.compaction = None; }
        self.changes.retain(|c| c.seq < upto);
    }

    /// Facts every model is given on every turn. They live outside the
    /// transcript, so `/clear` and `/compact` keep them.
    pub fn pins(&self) -> &[String] {
        &self.pins
    }

    pub fn pin(&mut self, fact: &str) -> Result<(), String> {
        let fact = fact.trim();
        if fact.is_empty() {
            return Err("select a response to pin".into());
        }
        if response_pin_parts(fact).is_none() && fact.chars().count() > MAX_PIN_CHARS {
            return Err(format!("pins can be at most {MAX_PIN_CHARS} characters"));
        }
        if self.pins.iter().any(|p| p == fact) {
            return Err("that is already pinned".into());
        }
        self.pins.push(fact.to_string());
        Ok(())
    }

    pub fn unpin(&mut self, index: usize) -> Result<(), String> {
        if index >= self.pins.len() {
            return Err("that pin is gone".into());
        }
        self.pins.remove(index);
        Ok(())
    }

    /// Candidates to write a `/compact` summary, in preference order: whoever
    /// was addressed last, followed by the remaining participants in room order.
    pub fn summarizers(&self) -> Vec<ParticipantConfig> {
        let configs = self.configs();
        let mut out = Vec::with_capacity(configs.len());
        for id in &self.last_targets {
            if let Some(config) = configs.iter().find(|c| &c.id == id) {
                if !out.iter().any(|seen: &ParticipantConfig| seen.id == config.id) {
                    out.push(config.clone());
                }
            }
        }
        for config in &configs {
            if !out.iter().any(|seen: &ParticipantConfig| seen.id == config.id) {
                out.push(config.clone());
            }
        }
        out
    }

    /// Who writes the summary for `/compact`: whoever was addressed last,
    /// or else the first participant.
    pub fn summarizer(&self) -> Option<ParticipantConfig> {
        self.summarizers().into_iter().next()
    }

    /// Whether there are messages after the latest compaction point.
    pub fn has_uncompacted(&self) -> bool {
        self.transcript.len() > self.compacted_upto()
    }

    /// Have `summarizer` summarize the conversation, then show the models
    /// that summary in place of every message so far. The person keeps the
    /// full transcript. The summarizer is passed in rather than taken from
    /// the roster so the caller can give it narrower access.
    pub async fn compact(&mut self, summarizer: &dyn Participant, on_event: EventSink<'_>) -> Result<(), String> {
        self.stop.store(false, Ordering::SeqCst);
        let upto = self.transcript.len();
        if upto == self.compacted_upto() {
            return Err("there is nothing new to summarize".to_string());
        }
        let id = summarizer.config().id.clone();
        // Seen from nobody's side, every message is labelled with its speaker.
        let outsider = ParticipantId::new("");
        let (start, summary) = self.interactive_history();
        let history: Vec<_> = self.transcript[start..].iter().filter(|m| !m.from_print_run()).cloned().collect();
        // No parent preface here: summarized, it would come back on top of itself every turn.
        let mut turns = render_view_with_former(None, summary, &history, &self.hidden_ranges(), &outsider, &self.configs(), &self.former_participants);
        turns.push(ViewTurn { role: Role::User, content: COMPACT_ASK.to_string() });
        let request = TurnRequest { computer: None, effort_override: None, access: Some(crate::Access::Read), system: COMPACT_SYSTEM.to_string(), turns, unseen: Vec::new(), plan: false, cwd: None, ..Default::default() };

        on_event(RoomEvent::TurnStarted { id: id.clone() });
        let progress = |update: Progress<'_>| on_event(progress_event(&id, update));
        let outcome = Self::interruptible(summarizer, request, self.stop.clone(), &progress, &crate::approval::NoApprover).await;
        if self.stopped() {
            on_event(RoomEvent::Stopped);
            return Ok(());
        }
        // TurnStarted marked the summarizer busy everywhere; like curate, always say it is done,
        // or clients and the host's live state keep showing it working with nothing to stop.
        let result = (|| {
            let reply = outcome.map_err(|error| error.to_string())?;
            if reply.input_tokens.is_some() || reply.output_tokens.is_some() || reply.cached_input_tokens.is_some() || reply.cost_micros.is_some() {
                self.usage.entry(id.clone()).or_default().add_turn(reply.input_tokens, reply.output_tokens, reply.cost_micros, reply.cost_estimated);
                if let Some(cached) = reply.cached_input_tokens { let totals = self.usage.entry(id.clone()).or_default(); totals.cached_input = Some(totals.cached_input.unwrap_or(0).saturating_add(cached)); }
                on_event(RoomEvent::Usage { id: id.clone(), input_tokens: reply.input_tokens, output_tokens: reply.output_tokens, cached_input_tokens: reply.cached_input_tokens, cost_micros: reply.cost_micros, cost_estimated: reply.cost_estimated });
            }
            if let Some(cut_off) = reply.cut_off {
                return Err(cut_off.error().to_string());
            }
            let summary = reply.text.trim();
            if summary.is_empty() || summary.eq_ignore_ascii_case(PASS_TOKEN) {
                return Err(format!("{} did not write a summary", summarizer.config().display_name));
            }
            self.compaction = Some(Compaction { summary: summary.to_string(), upto });
            on_event(RoomEvent::Compacted { id: id.clone(), summary: summary.to_string(), upto });
            Ok(())
        })();
        on_event(RoomEvent::ParticipantIdle { id });
        result
    }

    /// A between-turn visibility operation. Replies are control data, never chat text.
    pub async fn curate(
        &mut self,
        curator: &dyn Participant,
        on_event: EventSink<'_>,
    ) -> Result<CurateOutcome, String> {
        let hidden = self.hidden_ranges();
        let eligible: Vec<_> = (self.compacted_upto()
            ..self.transcript.len().saturating_sub(curation::KEEP_NEWEST))
            .filter(|n| {
                !curation::contains(&hidden, *n)
                    && curation::offerable(&self.transcript[*n])
                    && !self
                        .pins
                        .iter()
                        .any(|p| response_pin_parts(p).is_some_and(|(seq, _)| seq == *n))
            })
            .collect();
        if eligible.is_empty() {
            return Err("there is nothing old enough to hide".into());
        }
        let mut candidates: Vec<_> = eligible
            .iter()
            .copied()
            .filter(|n| *n >= self.curate_from)
            .collect();
        if candidates.is_empty() {
            candidates = eligible;
        }
        let system = curation::CURATE_SYSTEM.to_string() + &pinned_section(&self.pins);
        let budget = curation::REQUEST_CHARS
            .saturating_sub(system.chars().count() + curation::OUTPUT_CHARS + 32);
        if budget < 1_024 {
            return Err(
                "Pinned context is too large to curate safely. Reduce pins and try again.".into(),
            );
        }
        let (digest, offered) = curation::digest(
            &self.transcript,
            &candidates,
            self.interactive_history().1,
            &self.configs(),
            budget,
        );
        if offered.is_empty() {
            return Err(
                "Pinned context is too large to leave room for a curation candidate.".into(),
            );
        }
        let request = TurnRequest {
            computer: None,
            system,
            turns: vec![ViewTurn {
                role: Role::User,
                content: digest,
            }],
            access: Some(crate::Access::Read),
            ..TurnRequest::default()
        };
        let id = curator.config().id.clone();
        self.stop.store(false, Ordering::SeqCst);
        on_event(RoomEvent::TurnStarted { id: id.clone() });
        on_event(RoomEvent::Activity {
            id: id.clone(),
            text: curation::CURATE_WORKING.into(),
        });
        let progress = |update: Progress<'_>| {
            if !matches!(update, Progress::Text(_)) {
                on_event(progress_event(&id, update));
            }
        };
        let outcome = Self::interruptible(
            curator,
            request,
            self.stop.clone(),
            &progress,
            &crate::approval::NoApprover,
        )
        .await;
        let result = if self.stopped() {
            on_event(RoomEvent::Stopped);
            Ok(CurateOutcome::Stopped)
        } else {
            outcome.map_err(|e| e.to_string()).and_then(|reply| {
                if reply.input_tokens.is_some()
                    || reply.output_tokens.is_some()
                    || reply.cached_input_tokens.is_some()
                    || reply.cost_micros.is_some()
                {
                    self.usage.entry(id.clone()).or_default().add_turn(
                        reply.input_tokens,
                        reply.output_tokens,
                        reply.cost_micros,
                        reply.cost_estimated,
                    );
                    if let Some(cached) = reply.cached_input_tokens {
                        let totals = self.usage.entry(id.clone()).or_default();
                        totals.cached_input = Some(totals.cached_input.unwrap_or(0).saturating_add(cached));
                    }
                    on_event(RoomEvent::Usage {
                        id: id.clone(),
                        input_tokens: reply.input_tokens,
                        output_tokens: reply.output_tokens,
                        cached_input_tokens: reply.cached_input_tokens,
                        cost_micros: reply.cost_micros,
                        cost_estimated: reply.cost_estimated,
                    });
                }
                if let Some(cut_off) = reply.cut_off {
                    return Err(cut_off.error().to_string());
                }
                let picks = curation::parse_picks(&reply.text, &offered).map_err(|_| {
                    format!(
                        "{} did not give a usable list",
                        curator.config().display_name
                    )
                })?;
                self.curate_from = offered.last().copied().unwrap() + 1;
                let unchecked = candidates
                    .iter()
                    .filter(|n| **n >= self.curate_from)
                    .count();
                if picks.hidden.is_empty() {
                    return Ok(CurateOutcome::Nothing { unchecked });
                }
                let curation = Curation {
                    by: id.clone(),
                    at: self.transcript.len(),
                    hidden: picks.hidden,
                    reason: picks.reason,
                    when: curation::now(),
                    undone: None,
                };
                let count = curation.count();
                self.curations.push(curation);
                on_event(RoomEvent::CurationsChanged {
                    curations: self.curations.clone(),
                });
                Ok(CurateOutcome::Hidden { count, unchecked })
            })
        };
        on_event(RoomEvent::ParticipantIdle { id });
        result
    }

    pub fn undo_curation(&mut self, on_event: EventSink<'_>) -> curation::CurationUndo {
        let upto = self.compacted_upto();
        let mut outcome = curation::CurationUndo {
            restored: 0,
            sealed: 0,
        };
        for c in self.curations.iter_mut().filter(|c| c.undone.is_none()) {
            if c.at <= upto {
                outcome.sealed += c.count();
            } else {
                outcome.restored += c.count();
                c.undone = Some(curation::now());
            }
        }
        if outcome.restored > 0 {
            self.curate_from = 0;
            on_event(RoomEvent::CurationsChanged {
                curations: self.curations.clone(),
            });
        }
        outcome
    }

    pub fn set_journal_path(&mut self, path: Option<String>) {
        *self.journal_path.lock().unwrap() = path;
    }

    pub fn journal_path_handle(&self) -> Arc<Mutex<Option<String>>> {
        self.journal_path.clone()
    }

    fn hidden_ranges(&self) -> Vec<[usize; 2]> {
        curation::merge_ranges(
            self.curations
                .iter()
                .filter(|c| c.undone.is_none() && c.at > self.compacted_upto())
                .flat_map(|c| c.hidden.iter().flat_map(|[a, b]| *a..=*b)),
        )
    }

    fn compacted_upto(&self) -> usize {
        self.compaction.as_ref().map_or(0, |c| c.upto.min(self.transcript.len()))
    }

    /// Summaries saved by earlier builds may include unattended instructions.
    /// Rebuild the interactive view from original messages when that is possible.
    fn interactive_history(&self) -> (usize, Option<&str>) {
        let upto = self.compacted_upto();
        if self.transcript[..upto].iter().any(Message::from_print_run) { (0, None) }
        else { (upto, self.summary()) }
    }

    fn summary(&self) -> Option<&str> {
        self.compaction.as_ref().map(|c| c.summary.as_str())
    }

    /// A flag another task can set to stop the room. The room checks it
    /// between turns and discards replies that arrive after it is set.
    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }

    /// The plan runs, for the host to change without the room's lock.
    pub fn plan_runs_handle(&self) -> Arc<Mutex<Vec<crate::PlanRun>>> {
        Arc::clone(&self.plan_runs)
    }

    /// The Plan switch, for the host to flip without the room's lock.
    pub fn plan_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.plan)
    }

    /// Card guidance for this thread, shared with the host, which keeps it on.
    pub fn answers_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.answers)
    }

    pub(crate) fn has(&self, id: &ParticipantId) -> bool {
        self.roster.iter().any(|p| &p.config().id == id)
    }

    /// Everyone a message can reach without naming them: all but the bots
    /// that answer only when named.
    fn unnamed_ids(&self) -> Vec<ParticipantId> {
        self.roster.iter().filter(|p| !p.named_only() && !self.agent_copies.contains_key(&p.config().id)).map(|p| p.config().id.clone()).collect()
    }

    /// Runtime exclusions used by assistant routing; these cannot be inferred from a saved profile.
    pub fn named_only_ids(&self) -> Vec<String> {
        self.roster.iter().filter(|p| p.named_only()).map(|p| p.config().id.to_string()).collect()
    }

    pub(crate) fn named_only(&self, id: &ParticipantId) -> bool {
        self.roster.iter().any(|p| &p.config().id == id && p.named_only())
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(crate) fn push(&mut self, speaker: Speaker, text: String, on_event: EventSink<'_>) {
        self.push_with_skills(speaker, text, vec![], on_event);
    }

    pub(crate) fn push_with_skills(&mut self, speaker: Speaker, text: String, skills: Vec<String>, on_event: EventSink<'_>) {
        let servers = if speaker == Speaker::Human { crate::server_request::parse_server_requests(&text) } else { vec![] };
        let (skills, dropped_skills) = if speaker == Speaker::Human {
            let normalized = self.skills.normalize(&skills);
            let mut dropped = normalized.dropped_unknown;
            dropped.extend(normalized.truncated);
            (normalized.valid, dropped)
        } else {
            (vec![], vec![])
        };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
        let reply_to_client_message_id = self.reply_client_message_id.clone();
        let origin_seq = Some(self.next_origin_seq);
        self.next_origin_seq = self.next_origin_seq.saturating_add(1);
        let message = Message { origin_seq, origin: None, client_message_id: None, reply_to_client_message_id: reply_to_client_message_id.clone(), late_reply_from: None, model: self.model_for(&speaker), servers, skills, dropped_skills, seq: self.transcript.len(), speaker, text, at };
        if let Some(record) = reply_to_client_message_id.and_then(|id| self.client_messages.get_mut(&id)) { record.reply_seqs.push(message.seq); }
        self.transcript.push(message.clone());
        on_event(RoomEvent::MessageAdded { message });
    }

    pub(crate) fn client_message(&self, id: &str) -> Option<&ClientMessageRecord> { self.client_messages.get(id) }

    pub fn participant_holds(&self) -> &ParticipantHolds {
        &self.participant_holds
    }

    /// Persist a hold change before releasing the room lock back to callers.
    pub fn update_participant_holds<T>(
        &mut self,
        update: impl FnOnce(&mut ParticipantHolds) -> Result<T, String>,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<T, String> {
        let previous = self.participant_holds.clone();
        let result = update(&mut self.participant_holds).and_then(|result| {
            if self.participant_holds != previous {
                commit(&self.snapshot())?;
            }
            Ok(result)
        });
        if result.is_err() {
            self.participant_holds = previous;
        }
        result
    }

    pub fn enqueue_held_message(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        message: HeldMessage,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<bool, String> {
        if self.participant_holds.replay(participant, &message)? {
            return Ok(false);
        }
        if self.client_messages.contains_key(&message.id) {
            return Err("client message ID already accepted".into());
        }
        if message.id.starts_with("apex-print:") {
            return Err("This message ID prefix is reserved for print mode.".into());
        }
        self.update_participant_holds(|holds| holds.enqueue(participant, pause_id, message), commit)
    }

    /// Admission removes the FIFO head and persists its human message and
    /// running receipt in the same snapshot. A failed commit leaves the head
    /// available for an explicit retry.
    pub(crate) fn accept_held_message(
        &mut self,
        participant: &ParticipantId,
        pause_id: &str,
        id: &str,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Option<Message>, String> {
        let previous = self.participant_holds.clone();
        let Some(held) = self.participant_holds.accept_head(participant, pause_id, id) else {
            return Ok(None);
        };
        let targets = vec![participant.clone()];
        let request = ClientMessageRequest::new(&held.text, targets, false, held.skills.clone());
        let result = if self.client_messages.contains_key(id) {
            Err("client message ID already accepted".into())
        } else {
            self.accept_new_client_message(id, &held.text, held.skills, request, held.keep_default, commit)
        };
        if result.is_err() {
            self.participant_holds = previous;
        }
        result.map(Some)
    }

    pub(crate) fn accept_granted_print(
        &mut self, text: &str, id: String,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
        consume: &(dyn Fn() -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        // The room and the broker have separate stores. Reserve the request ID
        // without a prompt before debiting. A lost broker reply leaves the ID
        // spent in memory and on disk, even after the transcript is cleared.
        self.client_messages.insert(id.clone(), ClientMessageRecord {
            state: ClientMessageState::Interrupted, human_seq: None, reply_seqs: vec![], request: None,
        });
        if let Err(error) = commit(&self.snapshot()) {
            self.client_messages.remove(&id);
            return Err(error);
        }
        consume()?;
        let record = self.client_messages.get_mut(&id).unwrap();
        let reservation = record.clone();
        record.state = ClientMessageState::Done;
        record.human_seq = Some(self.transcript.len());
        // Publish only after the host checkpoint contains the actual prompt.
        // A failed save rolls back the message while preserving the spent ID.
        let result = self.accept_post_with_id(Speaker::Human, text, vec![], true, Some(id.clone()), commit);
        if result.is_err() {
            self.client_messages.insert(id, reservation);
        }
        result
    }

    /// Save a legacy post before publishing it, restoring admission state if
    /// storage refuses the complete snapshot.
    pub(crate) fn accept_post(
        &mut self, speaker: Speaker, text: &str, targets: Vec<ParticipantId>, keep_default: bool,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        self.accept_post_with_skills(speaker, text, vec![], targets, keep_default, commit)
    }

    pub(crate) fn accept_post_with_skills(
        &mut self, speaker: Speaker, text: &str, skills: Vec<String>, targets: Vec<ParticipantId>, keep_default: bool,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        self.accept_post_with_id_and_skills(speaker, text, skills, targets, keep_default, None, commit)
    }

    pub(crate) fn accept_post_with_id(
        &mut self, speaker: Speaker, text: &str, targets: Vec<ParticipantId>, keep_default: bool,
        client_id: Option<String>, commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        self.accept_post_with_id_and_skills(speaker, text, vec![], targets, keep_default, client_id, commit)
    }

    pub(crate) fn accept_post_with_id_and_skills(
        &mut self, speaker: Speaker, text: &str, skills: Vec<String>, targets: Vec<ParticipantId>, keep_default: bool,
        client_id: Option<String>, commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        let previous_targets = self.last_targets.clone();
        if !keep_default { self.last_targets = targets; }
        let previous_origin = self.next_origin_seq;
        let reply_record = self.reply_client_message_id.as_ref()
            .and_then(|id| self.client_messages.get(id).map(|record| (id.clone(), record.clone())));
        self.push_with_skills(speaker, text.into(), skills, &|_| {});
        self.transcript.last_mut().unwrap().client_message_id = client_id;
        if let Err(error) = commit(&self.snapshot()) {
            self.transcript.pop();
            self.last_targets = previous_targets;
            self.next_origin_seq = previous_origin;
            if let Some((id, record)) = reply_record { self.client_messages.insert(id, record); }
            return Err(error);
        }
        Ok(self.transcript.last().unwrap().clone())
    }

    pub(crate) fn set_reply_client_message(&mut self, id: Option<String>) { self.reply_client_message_id = id; }

    pub(crate) fn set_reply_model(&mut self, ran: Option<(ParticipantId, Option<String>)>) { self.reply_model = ran; }

    /// The model to record on a message from `speaker`.
    fn model_for(&self, speaker: &Speaker) -> Option<String> {
        let Speaker::Bot(id) = speaker else { return None };
        match &self.reply_model {
            Some((ran, model)) if ran == id => model.clone(),
            _ => self.roster.iter().find(|p| &p.config().id == id).and_then(|p| p.config().backend.model_setting()),
        }
    }

    pub fn finish_client_message(&mut self, id: &str) {
        if let Some(record) = self.client_messages.get_mut(id) {
            if record.state == ClientMessageState::Running { record.state = ClientMessageState::Done; }
        }
    }

    pub fn interrupt_client_message(&mut self, id: &str) {
        if let Some(record) = self.client_messages.get_mut(id) {
            if record.state == ClientMessageState::Running { record.state = ClientMessageState::Interrupted; }
        }
    }

    /// Called while the concurrent room holds its transcript mutex. Saving is
    /// part of acceptance: a failed commit restores all request state.
    #[cfg(test)]
    pub(crate) fn accept_client_message(
        &mut self, id: &str, text: &str, targets: Vec<ParticipantId>, voice: bool, keep_default: bool,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Option<Message>, String> {
        self.accept_client_message_with_skills(id, text, vec![], targets, voice, keep_default, commit)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn accept_client_message_with_skills(
        &mut self, id: &str, text: &str, skills: Vec<String>, targets: Vec<ParticipantId>, voice: bool, keep_default: bool,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Option<Message>, String> {
        if id.is_empty() || id.len() > 128 || text.trim().is_empty() { return Err("invalid client message".into()); }
        if self.participant_holds.reserves_message(id) { return Err("client message ID reserved for a held message".into()); }
        let request = ClientMessageRequest::new(text, targets, voice, skills.clone());
        if let Some(record) = self.client_messages.get(id) {
            if record.state == ClientMessageState::Fenced { return Err("this message moved to another machine".into()); }
            if record.request.as_ref().is_some_and(|prior| prior != &request) { return Err("client message ID reused with different content".into()); }
            return Ok(None);
        }
        self.accept_new_client_message(id, text, skills, request, keep_default, commit).map(Some)
    }

    fn accept_new_client_message(
        &mut self, id: &str, text: &str, skills: Vec<String>, request: ClientMessageRequest, keep_default: bool,
        commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync),
    ) -> Result<Message, String> {
        if id.starts_with("apex-print:") {
            return Err("This message ID prefix is reserved for print mode.".into());
        }
        let previous_targets = self.last_targets.clone();
        if !keep_default { self.last_targets = request.targets.clone(); }
        let seq = self.transcript.len();
        let previous_origin = self.next_origin_seq;
        let reply_record = self.reply_client_message_id.as_ref()
            .and_then(|id| self.client_messages.get(id).map(|record| (id.clone(), record.clone())));
        self.client_messages.insert(id.into(), ClientMessageRecord { state: ClientMessageState::Running, reply_seqs: vec![], human_seq: Some(seq), request: Some(request) });
        self.push_with_skills(Speaker::Human, text.into(), skills, &|_| {});
        self.transcript.last_mut().unwrap().client_message_id = Some(id.into());
        if let Err(error) = commit(&self.snapshot()) {
            self.transcript.pop();
            self.last_targets = previous_targets;
            self.next_origin_seq = previous_origin;
            self.client_messages.remove(id);
            if let Some((id, record)) = reply_record { self.client_messages.insert(id, record); }
            return Err(error);
        }
        Ok(self.transcript.last().unwrap().clone())
    }

    pub fn claim_client_message(&mut self, id: &str, commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync)) -> Result<ClientMessageRecord, String> {
        if id.is_empty() || id.len() > 128 { return Err("invalid client message ID".into()); }
        if let Some(record) = self.client_messages.get(id) { return Ok(record.clone()); }
        if self.participant_holds.reserves_message(id) { return Err("client message ID reserved for a held message".into()); }
        let record = ClientMessageRecord { state: ClientMessageState::Fenced, reply_seqs: vec![], human_seq: None, request: None };
        self.client_messages.insert(id.into(), record.clone());
        if let Err(error) = commit(&self.snapshot()) { self.client_messages.remove(id); return Err(error); }
        Ok(record)
    }

    /// History-only append, with source identity retained across retries.
    pub fn merge_history(&mut self, entries: Vec<Message>, commit: &(dyn Fn(&RoomSnapshot) -> Result<(), String> + Send + Sync)) -> Result<Vec<Message>, String> {
        if entries.iter().any(|message| message.origin.as_ref().is_none_or(|origin| origin.machine.is_empty() || origin.room.is_empty())) { return Err("every merged entry requires its origin machine, room and seq".into()); }
        let mut origins: std::collections::HashSet<_> = self.transcript.iter().filter_map(|message| message.origin.clone()).collect();
        let before = self.transcript.len();
        let previous_origin = self.next_origin_seq;
        for mut message in entries {
            if !origins.insert(message.origin.clone().unwrap()) { continue; }
            message.seq = self.transcript.len();
            // Its number in the room it came from may already name another message here.
            message.origin_seq = Some(self.next_origin_seq);
            self.next_origin_seq = self.next_origin_seq.saturating_add(1);
            self.transcript.push(message);
        }
        if self.transcript.len() == before { return Ok(vec![]); }
        let mut snapshot = self.snapshot();
        snapshot.remember_history_ids();
        if let Err(error) = commit(&snapshot) {
            self.transcript.truncate(before);
            self.next_origin_seq = previous_origin;
            return Err(error);
        }
        self.client_messages = snapshot.client_messages;
        Ok(self.transcript[before..].to_vec())
    }

    /// A host-owned coordination note; it never authorizes a worker turn.
    pub fn append_assistant_note(&mut self, text: String, on_event: EventSink<'_>) {
        self.push(Speaker::Bot(ParticipantId::new("apex-agent")), text, on_event);
    }

    /// A line from Deck itself about the thread (a copy that could not be
    /// folded in, say). It is numbered and announced like any other message,
    /// so the sink saves it in sequence; it never authorizes a turn.
    pub fn append_deck_note(&mut self, text: String, on_event: EventSink<'_>) {
        self.push(Speaker::Bot(ParticipantId::new("deck")), text, on_event);
    }

    pub fn resolve_targets(&self, text: &str) -> Vec<ParticipantId> {
        let configs = self.configs();
        // A bot that answers only when named is reached only by its handle.
        match parse_mentions(text, &configs) {
            MentionTarget::Everyone => configs.iter().filter(|c| !(self.named_only(&c.id) || self.is_agent_copy(&c.id)) || crate::names(text, c)).map(|c| c.id.clone()).collect(),
            MentionTarget::Some(ids) => ids,
            MentionTarget::None => self.untagged_responders(),
        }
    }

    /// The effective untagged responders for this room, computed from the same
    /// room state that `resolve_targets` uses during routing. This returns the
    /// exact list an untagged message would target, without actually sending
    /// anything or mutating state.
    pub fn untagged_responders(&self) -> Vec<ParticipantId> {
        match self.options.policy {
            TurnPolicy::Everyone | TurnPolicy::RoundRobin => self.unnamed_ids(),
            TurnPolicy::Mention => {
                let sticky: Vec<ParticipantId> =
                    self.last_targets.iter().filter(|id| self.has(id) && !self.named_only(id) && !self.is_agent_copy(id)).cloned().collect();
                if sticky.is_empty() {
                    self.unnamed_ids().into_iter().take(1).collect()
                } else {
                    sticky
                }
            }
        }
    }

    pub(crate) fn remember_targets(&mut self, targets: Vec<ParticipantId>) {
        self.last_targets = targets;
    }

    pub(crate) fn targets_for_human(&mut self, text: &str) -> Vec<ParticipantId> {
        let targets = self.resolve_targets(text);
        self.last_targets = targets.clone();
        targets
    }

    pub(crate) fn request_for(&self, id: &ParticipantId) -> Option<(Arc<dyn Participant>, TurnRequest)> {
        self.request_for_capability(id, self.answers.load(Ordering::SeqCst), GeneratedUiCapability::Unsupported)
    }

    /// `print` is an unattended print run, which is never told about roles. Nor is a talk-only chat.
    pub(crate) fn turn_system(&self, config: &ParticipantConfig, answers: bool, capability: GeneratedUiCapability, plan: bool, print: bool) -> String {
        let configs = self.configs();
        let has_unknown_former = self.transcript.iter().any(|m| {
            matches!(&m.speaker, Speaker::Bot(id) if id.as_str() != "deck"
                && !configs.iter().any(|c| &c.id == id)
                && !self.former_participants.iter().any(|f| &f.id == id)
                && crate::agent_copies::original_in_copy_id(id.as_str()).is_none())
        });
        let roles = match &self.role_lookup {
            Some(lookup) if !print && !self.kind.is_chat() => lookup(self),
            _ => AgentRoles::new(),
        };
        let mut system = system_prompt_with_roles(config, &configs, self.options.status_emojis, &self.former_participants, has_unknown_former, &roles)
            + &pinned_section(&self.pins)
            + &if curation::stands(&self.curations) { curation::journal_section(self.journal_path.lock().unwrap().as_deref()) } else { String::new() }
            + &self.checklist_section(&config.id)
            // Before Plan mode's text: next_steps_request cuts that off the end.
            + if answers { answers_system_for_capability(capability) } else { "" };
        if plan { system.push_str(PLAN_SYSTEM); }
        system
    }

    pub(crate) fn request_for_capability(&self, id: &ParticipantId, answers: bool, capability: GeneratedUiCapability) -> Option<(Arc<dyn Participant>, TurnRequest)> {
        self.request_for_turn(id, answers, capability, None, None, &[], false)
            .map(|(participant, request, _)| (participant, request))
    }

    /// An assignment sees its source turn and its own note, including when a sibling
    /// assignment or a new human request lands before the worker actually starts.
    pub(crate) fn request_for_turn(
        &self, id: &ParticipantId, answers: bool, capability: GeneratedUiCapability,
        access_override: Option<crate::Access>, input_cutoff: Option<usize>,
        hop_seqs: &[usize], assignment: bool,
    ) -> Option<(Arc<dyn Participant>, TurnRequest, usize)> {
        let participant = self.roster.iter().find(|p| &p.config().id == id)?.clone();
        let configs = self.configs();
        let plan = self.plan.load(Ordering::SeqCst);
        // What the summary covers counts as seen.
        let print = access_override.is_some();
        let (start, summary) = if print { (self.compacted_upto(), self.summary()) } else { self.interactive_history() };
        let seen = self.cursors.get(id).copied().unwrap_or(0).max(start).min(self.transcript.len());
        let hidden = self.hidden_ranges();
        let visible = |m: &Message| (print || !m.from_print_run()) && match input_cutoff {
            Some(cutoff) => m.seq <= cutoff || hop_seqs.contains(&m.seq) || (!assignment && matches!(m.speaker, Speaker::Bot(_)) && !m.from_print_run()),
            None => true,
        };
        let shown = match input_cutoff {
            Some(cutoff) => self.transcript.iter().take_while(|m| m.seq <= cutoff).count(),
            None => self.transcript.len(),
        };
        let unseen = self.transcript[seen..]
            .iter()
            .filter(|m| visible(m) && m.speaker != Speaker::Bot(id.clone()) && !curation::contains(&hidden, m.seq))
            .cloned()
            .collect();
        let effective_access = if plan {
            crate::Access::Read
        } else {
            access_override.unwrap_or(participant.config().access)
        };
        let mut system_config = participant.config().clone();
        if let Some(override_access) = access_override {
            system_config.access = override_access;
        }
        let visible_view: Vec<Message> = self.transcript[start..].iter().filter(|m| visible(m)).cloned().collect();
        // An API model learns about its own lookup tool from the linked-thread manifest instead.
        let parent_command = effective_access == crate::Access::Full && participant.config().has_deck_cli()
            && !matches!(participant.config().backend, crate::Backend::OpenAiCompatible { .. });
        let preface = self.sub_thread_seed.as_ref().map(|seed| seed.preface(parent_command));
        let turns = render_view_with_former(preface.as_deref(), summary, &visible_view, &hidden, id, &configs, &self.former_participants);
        let request = TurnRequest {
            admin:None,
            delegation_turn: None,
            command_turn: None,
            computer: None,
            effort_override: None,
            access: Some(effective_access),
            notes: self.transcript.iter().rev().find(|m| visible(m) && m.speaker == Speaker::Human)
                .map(|m| {
                    let mut notes = crate::server_request::prompt_section(&m.text);
                    notes.push_str(&self.skills.prompt_section(&m.skills));
                    notes
                }).unwrap_or_default(),
            room_reply: true,
            system: self.turn_system(&system_config, answers, capability, plan, print),
            turns,
            unseen,
            plan,
            cwd: None,
            auto_compact: false,
        };
        Some((participant, request, shown))
    }

    /// What to send `id` for suggested next prompts after its latest reply:
    /// its own view of the chat, then the next-steps question, read-only.
    pub fn next_steps_request(&self, id: &ParticipantId) -> Option<(Arc<dyn Participant>, TurnRequest)> {
        self.next_steps_request_with_answers(id, self.answers.load(Ordering::SeqCst), crate::next_steps::ASK)
    }

    /// As `next_steps_request`, keeping the answers preference of the chain that just replied.
    pub fn next_steps_request_with_answers(&self, id: &ParticipantId, answers: bool, prompt: &str) -> Option<(Arc<dyn Participant>, TurnRequest)> {
        let (participant, mut request) = self.request_for_capability(id, answers, GeneratedUiCapability::Unsupported)?;
        request.room_reply = false;
        request.notes.clear();
        // Suggesting is not planning, even while the thread plans.
        if request.plan {
            request.plan = false;
            request.system.truncate(request.system.len() - PLAN_SYSTEM.len());
        }
        request.turns.push(ViewTurn { role: Role::User, content: prompt.to_string() });
        request.access = Some(crate::Access::Read);
        request.unseen = Vec::new();
        Some((participant, request))
    }

    pub(crate) fn record_usage(&mut self, id: &ParticipantId, reply: &Reply, on_event: EventSink<'_>) {
        if reply.input_tokens.is_some() || reply.output_tokens.is_some() || reply.cached_input_tokens.is_some() || reply.cost_micros.is_some() {
            self.usage.entry(id.clone()).or_default().add_turn(reply.input_tokens, reply.output_tokens, reply.cost_micros, reply.cost_estimated);
            if let Some(cached) = reply.cached_input_tokens {
                let totals = self.usage.entry(id.clone()).or_default();
                totals.cached_input = Some(totals.cached_input.unwrap_or(0).saturating_add(cached));
            }
            on_event(RoomEvent::Usage {
                id: id.clone(),
                input_tokens: reply.input_tokens,
                output_tokens: reply.output_tokens,
                cached_input_tokens: reply.cached_input_tokens,
                cost_micros: reply.cost_micros,
                cost_estimated: reply.cost_estimated,
            });
        }
    }

    /// Record the outcome of one turn. Returns the ids this reply addressed.
    pub(crate) fn settle(
        &mut self,
        id: &ParticipantId,
        shown: usize,
        outcome: Result<Reply, ParticipantError>,
        on_event: EventSink<'_>,
    ) -> Vec<ParticipantId> {
        let bounded = shown.min(self.transcript.len());
        self.cursors
            .entry(id.clone())
            .and_modify(|cursor| *cursor = (*cursor).max(bounded).min(self.transcript.len()))
            .or_insert(bounded);
        match outcome {
            Err(error) => {
                on_event(RoomEvent::Failed { id: id.clone(), error: error.to_string() });
                Vec::new()
            }
            Ok(reply) => {
                self.record_usage(id, &reply, on_event);
                let saved = reply.saved_text();
                let text = saved.trim();
                if text.is_empty() || text.eq_ignore_ascii_case(PASS_TOKEN) {
                    on_event(RoomEvent::Passed { id: id.clone() });
                    return Vec::new();
                }
                let configs = self.configs();
                // A cut-off reply wakes nobody: what it asked may be incomplete.
                let mentions = if reply.cut_off.is_some() { MentionTarget::None } else { parse_mentions(text, &configs) };
                let addressed = match mentions {
                    // A copy answers only when named, never to @all.
                    MentionTarget::Everyone => configs.iter().filter(|c| !self.is_agent_copy(&c.id) || crate::names(text, c)).map(|c| c.id.clone()).collect(),
                    MentionTarget::Some(ids) => ids,
                    MentionTarget::None => Vec::new(),
                };
                self.push(Speaker::Bot(id.clone()), text.to_string(), on_event);
                // Another bot mentioning one that answers only when named
                // (say, while explaining it) must not wake it.
                addressed.into_iter().filter(|other| other != id && !self.named_only(other)).collect()
            }
        }
    }

    /// Run one wave of turns. Returns the participants the replies addressed,
    /// Drop the provider future promptly on Stop. Its child is kill-on-drop.
    /// Preserve streamed text so a replacement model can see the unfinished work.
    pub(crate) async fn interruptible(
        participant: &dyn Participant, request: TurnRequest,
        stop: Arc<AtomicBool>, progress: ProgressSink<'_>, approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        Self::interruptible_with(participant, request, stop, None, progress, approver).await
    }

    pub(crate) async fn interruptible_with(
        participant: &dyn Participant, request: TurnRequest,
        stop: Arc<AtomicBool>, extra_stop: Option<Arc<AtomicBool>>,
        progress: ProgressSink<'_>, approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        let is_stopped = || {
            stop.load(Ordering::SeqCst)
                || extra_stop
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::SeqCst))
        };
        let partial = Mutex::new(String::new());
        let capture = |update: Progress<'_>| {
            if is_stopped() { return; }
            if let Progress::Text(text) = update { partial.lock().unwrap().push_str(text); }
            progress(update);
        };
        let guarded = TurnApprover { inner: approver, stop: &stop, extra_stop: extra_stop.as_deref() };
        let response = participant.respond_with_approvals(request, &capture, &guarded).fuse();
        let cancelled = async {
            while !is_stopped() {
                futures_timer::Delay::new(std::time::Duration::from_millis(25)).await;
            }
        }.fuse();
        pin_mut!(response, cancelled);
        futures::select_biased! {
            _ = cancelled => {
                let mut cleanup = participant.cancel_active_turn().await;
                // CLI adapters observe the process exit and reap the direct
                // child after the tree signal. Keep the response alive for a
                // short bounded window so Stop does not release its slot
                // before that cleanup can finish.
                if cleanup.as_ref().is_ok_and(|active| *active) {
                    let settle = async { let _ = (&mut response).await; }.fuse();
                    let deadline = futures_timer::Delay::new(std::time::Duration::from_millis(500)).fuse();
                    pin_mut!(settle, deadline);
                    futures::select_biased! { _ = settle => {}, _ = deadline => {} }
                    cleanup = participant.cancel_active_turn().await;
                }
                match cleanup {
                    Ok(_) => Ok(Reply::text(format!("{}\n\n[Interrupted]", partial.lock().unwrap().trim()).trim().to_string())),
                    Err(error) => Err(ParticipantError::CleanupIncomplete(error)),
                }
            },
            result = response => result,
        }
    }

    /// or `None` if the room was stopped.
    async fn run_wave(
        &mut self,
        targets: &[ParticipantId],
        sequential: bool,
        on_event: EventSink<'_>,
    ) -> Option<Vec<ParticipantId>> {
        let mut next: Vec<ParticipantId> = Vec::new();
        let mut note = |ids: Vec<ParticipantId>| {
            for id in ids {
                if !next.contains(&id) {
                    next.push(id);
                }
            }
        };

        if sequential {
            for id in targets {
                if self.stopped() {
                    return None;
                }
                let Some((participant, request)) = self.request_for(id) else { continue };
                let shown = self.transcript.len();
                on_event(RoomEvent::TurnStarted { id: id.clone() });
                let made = Mutex::new(Vec::new());
                let progress = |update: Progress<'_>| {
                    if let Progress::Change(change) = &update {
                        made.lock().unwrap().push(ChangeRecord {
                            by: id.clone(), path: change.path.clone(), added: change.added, removed: change.removed, seq: shown,
                        });
                    }
                    remember_checklist(&self.checklists, id, shown, update);
                    on_event(progress_event(id, update));
                };
                let approver = RoomApprover { desk: &self.desk, id, on_event };
                let outcome = Self::interruptible(participant.as_ref(), request, self.stop.clone(), &progress, &approver).await;
                self.changes.extend(made.into_inner().unwrap());
                if self.stopped() {
                    if let Ok(reply) = outcome { let text = reply.saved_text(); if !text.trim().is_empty() && text != "[Interrupted]" { self.push(Speaker::Bot(id.clone()), text, on_event); } }
                    return None;
                }
                note(self.settle(id, shown, outcome, on_event));
            }
        } else {
            let shown = self.transcript.len();
            let jobs: Vec<_> = targets
                .iter()
                .filter_map(|id| self.request_for(id).map(|(p, r)| (id.clone(), p, r)))
                .collect();
            for (id, _, _) in &jobs {
                on_event(RoomEvent::TurnStarted { id: id.clone() });
            }
            let made = Mutex::new(Vec::new());
            let made_ref = &made;
            let desk: &ApprovalDesk = &self.desk;
            let stop = &self.stop;
            let checklists = &self.checklists;
            let outcomes = join_all(jobs.into_iter().map(|(id, participant, request)| async move {
                let progress = |update: Progress<'_>| {
                    if let Progress::Change(change) = &update {
                        made_ref.lock().unwrap().push(ChangeRecord {
                            by: id.clone(), path: change.path.clone(), added: change.added, removed: change.removed, seq: shown,
                        });
                    }
                    remember_checklist(checklists, &id, shown, update);
                    on_event(progress_event(&id, update));
                };
                let approver = RoomApprover { desk, id: &id, on_event };
                let outcome = Self::interruptible(participant.as_ref(), request, stop.clone(), &progress, &approver).await;
                (id, outcome)
            }))
            .await;
            // Reported edits remain even when Stop interrupts the turn.
            self.changes.extend(made.into_inner().unwrap());
            if self.stopped() {
                for (id, outcome) in outcomes {
                    if let Ok(reply) = outcome { let text = reply.saved_text(); if !text.trim().is_empty() && text != "[Interrupted]" { self.push(Speaker::Bot(id), text, on_event); } }
                }
                return None;
            }
            for (id, outcome) in outcomes {
                note(self.settle(&id, shown, outcome, on_event));
            }
        }
        Some(next)
    }

    /// Add a human message and let the room answer it.
    ///
    /// The user's message is answered by the participants it @mentions, or
    /// by the room's turn policy if it mentions nobody. If a reply @mentions
    /// another participant, that participant answers next, up to
    /// `max_bot_hops` rounds (`None` keeps going until no reply addresses
    /// anyone new).
    pub async fn post_human(&mut self, text: &str, on_event: EventSink<'_>) {
        self.stop.store(false, Ordering::SeqCst);
        self.push(Speaker::Human, text.to_string(), on_event);

        let mut targets = self.targets_for_human(text);
        let mut sequential = self.options.policy == TurnPolicy::RoundRobin;
        let mut hops = 0;

        loop {
            if targets.is_empty() {
                break;
            }
            match self.run_wave(&targets, sequential, on_event).await {
                None => {
                    on_event(RoomEvent::Stopped);
                    break;
                }
                Some(next) => {
                    targets = next.into_iter().filter(|id| self.has(id)).collect();
                }
            }
            if targets.is_empty() {
                break;
            }
            if let Some(limit) = self.options.max_bot_hops {
                if hops >= limit {
                    on_event(RoomEvent::HopLimitReached { limit, next: targets.clone() });
                    break;
                }
            }
            hops += 1;
            // Follow-up rounds run one at a time so each bot sees what the
            // bot before it said.
            sequential = true;
        }
        on_event(RoomEvent::Idle);
    }
}

fn response_pin_parts(pin: &str) -> Option<(usize, &str)> {
    let rest = pin.strip_prefix("[Pinned response #")?;
    let (seq, text) = rest.split_once("]\n")?;
    Some((seq.parse().ok()?, text))
}

#[cfg(test)]
mod approver_tests {
    use crate::view::ANSWERS_SYSTEM;
    #[test]
    fn project_search_reply_ids_survive_deletion_and_restore() {
        let mut room = Room::new(vec![], RoomOptions::default());
        let speaker = Speaker::Bot(ParticipantId::new("null"));
        for _ in 0..2 {
            room.push(speaker.clone(), "try the installer".into(), &|_| {});
        }
        let first = room.transcript[0].origin_seq.unwrap();
        let second = room.transcript[1].origin_seq.unwrap();
        assert_ne!(first, second);
        room.rewind(1);
        let mut reopened = Room::restore(vec![], room.snapshot());
        reopened.push(speaker, "try the installer".into(), &|_| {});
        let messages = reopened.snapshot().transcript;
        assert_eq!(messages[0].origin_seq, Some(first));
        assert!(messages[1].origin_seq.unwrap() > second);
    }

    #[test]
    fn status_emojis_ride_with_the_thread_options_into_the_prompt() {
        let bot = Arc::new(crate::testing::ScriptedParticipant::new("null", &["done"]));
        let id = ParticipantId::new("null");
        let plain = Room::new(vec![bot.clone()], RoomOptions::default()).request_for(&id).unwrap().1.system;
        assert!(plain.contains("Do not add emojis to status updates in this thread."));
        let emoji = Room::new(vec![bot], RoomOptions { status_emojis: true, ..RoomOptions::default() }).request_for(&id).unwrap().1.system;
        assert!(emoji.contains("Status emojis are on in this thread."));
        assert!(emoji.contains("Formatting must never change the meaning"));
    }

    #[test]
    fn interactive_answers_join_the_instructions_before_plan_mode() {
        let bot = Arc::new(crate::testing::ScriptedParticipant::new("null", &["done"]));
        let room = Room::new(vec![bot], RoomOptions::default());
        let id = ParticipantId::new("null");
        assert!(room.request_for(&id).unwrap().1.system.contains("apex-ui"), "card guidance is always on");
        room.plan_handle().store(true, Ordering::SeqCst);
        let (_, request) = room.request_for(&id).unwrap();
        assert!(request.system.contains(ANSWERS_SYSTEM));
        assert!(request.system.ends_with(PLAN_SYSTEM), "Plan mode's text stays last");
        let (_, steps) = room.next_steps_request(&id).unwrap();
        assert!(!steps.room_reply);
        assert!(steps.system.ends_with(ANSWERS_SYSTEM), "next steps drop only Plan mode's text");
        let (_, off) = room.next_steps_request_with_answers(&id, false, crate::next_steps::ASK).unwrap();
        assert!(!off.system.contains("apex-ui"), "next steps keep a chain's answers-off preference");
    }
    use super::*;
    use crate::approval::ActionKind;
    use futures::FutureExt;
    use std::sync::Mutex;

    #[test]
    fn media_quote_lands_as_estimated() {
        let bot = Arc::new(crate::testing::ScriptedParticipant::new("bot", &["picture"]));
        let mut room = Room::new(vec![bot], RoomOptions::default());
        let id = ParticipantId::new("bot");
        let events = Mutex::new(Vec::new());
        room.settle(&id, 0, Ok(Reply {
            text: "picture".into(), input_tokens: None, output_tokens: None, cost_micros: Some(40_000), cost_estimated: true, cached_input_tokens: None, cut_off: None,
        }), &|event| events.lock().unwrap().push(event));
        let totals = room.usage()[&id];
        assert_eq!((totals.estimated_cost_micros, totals.cost_micros, totals.turns), (40_000, 0, 1), "a quote is an estimate, not reported spend");
        assert!(events.lock().unwrap().iter().any(|event| matches!(event, RoomEvent::Usage { cost_micros: Some(40_000), cost_estimated: true, .. })));
    }

    #[test]
    fn cost_only_reply_is_recorded_and_emits_usage() {
        let bot = Arc::new(crate::testing::ScriptedParticipant::new("bot", &["reply"]));
        let mut room = Room::new(vec![bot], RoomOptions::default());
        let id = ParticipantId::new("bot");
        let events = Mutex::new(Vec::new());
        room.settle(&id, 0, Ok(Reply {
            text: "reply".into(), input_tokens: None, output_tokens: None, cost_micros: Some(1_000_000), cost_estimated: false, cached_input_tokens: None, cut_off: None,
        }), &|event| events.lock().unwrap().push(event));
        assert_eq!(room.usage()[&id].cost_micros, 1_000_000);
        assert!(events.lock().unwrap().iter().any(|event| matches!(event, RoomEvent::Usage { input_tokens: None, output_tokens: None, cost_micros: Some(1_000_000), .. })));
    }

    struct CostOnlyParticipant { config: ParticipantConfig }
    #[async_trait]
    impl Participant for CostOnlyParticipant {
        fn config(&self) -> &ParticipantConfig { &self.config }
        async fn respond(&self, _request: TurnRequest, _on_delta: crate::participant::DeltaSink<'_>) -> Result<Reply, ParticipantError> {
            Ok(Reply { text: "summary".into(), input_tokens: None, output_tokens: None, cost_micros: Some(2_000_000), cost_estimated: false, cached_input_tokens: None, cut_off: None })
        }
    }

    #[test]
    fn cost_only_compaction_is_recorded_and_emits_usage() {
        let config: ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id":"summary", "display_name":"Summary", "backend":{"kind":"agent","tool":"claude_code"}
        })).unwrap();
        let compactor = CostOnlyParticipant { config };
        let mut room = Room::new(Vec::new(), RoomOptions::default());
        room.push(Speaker::Human, "content".into(), &|_| {});
        let events = Mutex::new(Vec::new());
        futures::executor::block_on(room.compact(&compactor, &|event| events.lock().unwrap().push(event))).unwrap();
        let id = ParticipantId::new("summary");
        assert_eq!(room.usage()[&id].cost_micros, 2_000_000);
        assert!(events.lock().unwrap().iter().any(|event| matches!(event, RoomEvent::Usage { cost_micros: Some(2_000_000), .. })));
    }

    #[test]
    fn the_next_steps_question_is_never_asked_in_plan_mode() {
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["done"]));
        let mut room = Room::new(vec![null], RoomOptions::default());
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
        room.plan_handle().store(true, Ordering::SeqCst);
        let (_, request) = room.next_steps_request(&ParticipantId::new("null")).unwrap();
        assert!(!request.plan, "a planning fork would plan instead of suggesting");
        assert!(!request.system.contains(PLAN_SYSTEM));
        assert_eq!(request.access, Some(crate::Access::Read));
    }

    #[test]
    fn stop_while_approval_wakes_does_not_request_the_next_card() {
        struct TwoCards { config: ParticipantConfig }
        #[async_trait]
        impl Participant for TwoCards {
            fn config(&self) -> &ParticipantConfig { &self.config }
            async fn respond(&self, _: TurnRequest, _: crate::participant::DeltaSink<'_>) -> Result<Reply, ParticipantError> { unreachable!() }
            async fn respond_with_approvals(&self, _: TurnRequest, _: ProgressSink<'_>, approver: &dyn Approver) -> Result<Reply, ParticipantError> {
                for title in ["first", "queued"] {
                    approver.decide(ProposedAction { kind: ActionKind::Edit, title: title.into(), detail: String::new(), expires_at: None, risky: false, every_time: false }).await;
                }
                Ok(Reply::text("done"))
            }
        }
        let bot = TwoCards { config: serde_json::from_value(serde_json::json!({"id":"test","display_name":"Test","backend":{"kind":"agent","tool":"claude_code"}})).unwrap() };
        let desk = ApprovalDesk::default();
        let stop = Arc::new(AtomicBool::new(false));
        let requested = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| {
            if let RoomEvent::ApprovalRequested { request, action, .. } = event {
                requested.lock().unwrap().push(action.title);
                // The real host sets Stop before rejecting the waiting card.
                stop.store(true, Ordering::SeqCst);
                desk.resolve(&request, Decision::Reject);
            }
        };
        let approver = RoomApprover { desk: &desk, id: &bot.config.id, on_event: &sink };
        let request = TurnRequest { computer:None, effort_override:None, access:None, system:String::new(), turns:vec![], unseen:vec![], plan:false, cwd:None, ..Default::default() };
        let reply = futures::executor::block_on(Room::interruptible(&bot, request, stop.clone(), &|_| {}, &approver)).unwrap();
        assert_eq!(*requested.lock().unwrap(), ["first"]);
        assert!(reply.text.contains("Interrupted"));
        assert_eq!(desk.waiting(), 0);
    }

    #[test]
    fn a_start_the_work_card_is_never_always_allowed() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("jigga");
        let sink = |_: RoomEvent| {};
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let start = ProposedAction { kind: ActionKind::Plan, title: "Start the work?".into(), detail: "1. Do it".into(), expires_at: None, risky: false, every_time: false };
        let (decision, _) = futures::executor::block_on(async {
            futures::join!(approver.decide(start.clone()), async { desk.resolve(&desk.asked(), Decision::ApproveAlways) })
        });
        assert_eq!(decision, Decision::Approve, "an always answer counts once");
        assert!(desk.allowed().is_empty(), "no rule is saved");
        desk.allow_always(&id, &start);
        let (_, asked) = futures::executor::block_on(async {
            futures::join!(approver.decide(start.clone()), async { desk.resolve(&desk.asked(), Decision::Approve) })
        });
        assert!(asked, "a saved rule never answers it");
    }

    #[test]
    fn room_approver_returns_the_desk_note() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("jigga");
        let sink = |_: RoomEvent| {};
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let start = ProposedAction { kind: ActionKind::Plan, title: "Start the work?".into(), detail: "1. A\n2. B".into(), expires_at: None, risky: false, every_time: false };
        let (answer, _) = futures::executor::block_on(async {
            futures::join!(approver.decide_plan(start.clone()), async {
                desk.set_plan_note(&desk.asked(), "Skip step 2".into());
                desk.resolve(&desk.asked(), Decision::Approve)
            })
        });
        assert_eq!(answer, crate::PlanAnswer { decision: Decision::Approve, note: Some("Skip step 2".into()) });
        assert_eq!(desk.plan_notes_left(), 0, "taken once");
    }

    #[test]
    fn a_rejected_plan_has_no_note() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("jigga");
        let sink = |_: RoomEvent| {};
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let start = ProposedAction { kind: ActionKind::Plan, title: "Start the work?".into(), detail: "1. A".into(), expires_at: None, risky: false, every_time: false };
        let (answer, _) = futures::executor::block_on(async {
            futures::join!(approver.decide_plan(start.clone()), async {
                desk.set_plan_note(&desk.asked(), "stale".into());
                desk.resolve(&desk.asked(), Decision::Reject)
            })
        });
        assert_eq!(answer, crate::PlanAnswer { decision: Decision::Reject, note: None });
        assert_eq!(desk.plan_notes_left(), 0, "nothing left behind");
    }

    #[test]
    fn a_withdrawn_plan_card_leaves_no_note() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("jigga");
        let (request, _rx) = desk.open_for(id.clone());
        desk.set_plan_note(&request, "x".into());
        assert!(desk.withdraw(&request));
        assert_eq!(desk.take_plan_note(&request), None);
        let (request, _rx2) = desk.open_for(id.clone());
        desk.set_plan_note(&request, "y".into());
        desk.reject_for(&id);
        assert_eq!(desk.take_plan_note(&request), None);
    }

    #[test]
    fn a_price_card_is_never_always_allowed() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("allison");
        let sink = |_: RoomEvent| {};
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let pay = ProposedAction { kind: ActionKind::Spend, title: "Make a video · $2.91".into(), detail: "a city".into(), expires_at: None, risky: true, every_time: false };
        let (decision, _) = futures::executor::block_on(async {
            futures::join!(approver.decide(pay.clone()), async { desk.resolve(&desk.asked(), Decision::ApproveAlways) })
        });
        assert_eq!(decision, Decision::Approve);
        assert!(desk.allowed().is_empty());
    }

    #[test]
    fn a_trade_is_never_always_allowed() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let sink = |_: RoomEvent| {};
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let order = ProposedAction { kind: ActionKind::Tool, title: "robinhood: place_order".into(), detail: "{\"qty\": 1}".into(), expires_at: None, risky: true, every_time: true };
        let (decision, _) = futures::executor::block_on(async {
            futures::join!(approver.decide(order.clone()), async { desk.resolve(&desk.asked(), Decision::ApproveAlways) })
        });
        assert_eq!(decision, Decision::Approve, "an always answer counts once");
        assert!(desk.allowed().is_empty(), "no rule is saved");
        // A rule saved by an older Deck covers this tool, and still doesn't answer.
        assert!(desk.allow_always(&id, &order) && desk.always_allowed(&id, &order));
        let (decision, asked) = futures::executor::block_on(async {
            futures::join!(approver.decide(order.clone()), async { desk.resolve(&desk.asked(), Decision::Reject) })
        });
        assert!(asked, "the next order shows a card");
        assert_eq!(decision, Decision::Reject);
    }

    #[test]
    fn a_bot_that_answers_only_when_named_is_reached_only_by_its_handle() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a stray @allison would spend money", "ok", "ok", "ok"]));
        let allison = Arc::new(crate::testing::ScriptedParticipant::new("allison", &["made it"]).named_only());
        let mut room = Room::new(vec![jigga.clone(), allison.clone()], RoomOptions::default());
        let asked = |p: &crate::testing::ScriptedParticipant| p.requests().len();
        futures::executor::block_on(room.post_human("@jigga what happened?", &|_| {}));
        assert_eq!((asked(&jigga), asked(&allison)), (1, 0), "another bot's mention doesn't wake it");
        futures::executor::block_on(room.post_human("here's the usage table", &|_| {}));
        futures::executor::block_on(room.post_human("@all thoughts?", &|_| {}));
        assert_eq!((asked(&jigga), asked(&allison)), (3, 0), "nor does naming nobody, or the whole room");
        futures::executor::block_on(room.post_human("@allison a fox", &|_| {}));
        assert_eq!(asked(&allison), 1);
        futures::executor::block_on(room.post_human("and another", &|_| {}));
        assert_eq!((asked(&jigga), asked(&allison)), (4, 1), "the next unnamed message goes to someone else");
        let mut everyone = Room::new(vec![jigga.clone(), allison.clone()], RoomOptions { policy: TurnPolicy::Everyone, ..RoomOptions::default() });
        assert_eq!(everyone.resolve_targets("hi"), vec![ParticipantId::new("jigga")]);
        assert_eq!(everyone.targets_for_human("@all and @allison"), vec![ParticipantId::new("jigga"), ParticipantId::new("allison")]);
    }

    #[test]
    fn a_renamed_bot_that_answers_only_when_named_joins_all_by_its_new_mention_only() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &[]));
        let mut config = crate::testing::ScriptedParticipant::new("venice", &[]).config().clone();
        config.display_name = "Allison".into();
        let allison = Arc::new(crate::testing::ScriptedParticipant::from_config(config).named_only());
        let room = Room::new(vec![jigga, allison], RoomOptions { policy: TurnPolicy::Everyone, ..RoomOptions::default() });
        let (jigga, venice) = (ParticipantId::new("jigga"), ParticipantId::new("venice"));
        assert_eq!(room.resolve_targets("@all and @allison"), vec![jigga.clone(), venice.clone()]);
        assert_eq!(room.resolve_targets("@all and @venice"), vec![jigga.clone()], "its old name is gone");
        assert_eq!(room.resolve_targets("@all"), vec![jigga]);
    }

    #[test]
    fn with_plan_on_every_turn_is_read_only_and_told_to_plan() {
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["one", "two"]));
        let mut config = null.config().clone();
        config.access = crate::Access::Full;
        let full = Arc::new(crate::testing::ScriptedParticipant::from_config(config));
        let mut room = Room::new(vec![full.clone()], RoomOptions::default());
        let id = ParticipantId::new("null");
        let (_, off) = room.request_for(&id).unwrap();
        assert!(!off.plan);
        assert_eq!(off.access, Some(crate::Access::Full));
        assert!(!off.system.contains(PLAN_SYSTEM));
        room.plan_handle().store(true, Ordering::SeqCst);
        let (_, on) = room.request_for(&id).unwrap();
        assert!(on.plan);
        assert_eq!(on.access, Some(crate::Access::Read), "nobody edits while planning");
        assert!(on.system.ends_with(PLAN_SYSTEM));
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
    }

    #[test]
    fn the_plan_switch_is_saved_with_the_thread() {
        let room = Room::new(vec![], RoomOptions::default());
        assert!(!room.snapshot().plan);
        room.plan_handle().store(true, Ordering::SeqCst);
        let saved = room.snapshot();
        assert!(saved.plan);
        assert!(Room::restore(vec![], saved.clone()).plan_handle().load(Ordering::SeqCst));
        let mut old = serde_json::to_value(&saved).unwrap();
        old.as_object_mut().unwrap().remove("plan");
        assert!(!serde_json::from_value::<RoomSnapshot>(old).unwrap().plan, "threads saved before the switch existed are not planning");
    }

    #[test]
    fn a_question_is_shown_answered_and_taken_down() {
        use crate::{Answer, Question, QuestionEnd, QuestionOption};
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| events.lock().unwrap().push(event);
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let asked = vec![Question { header: "DB".into(), question: "Which\u{200b} one?".into(), options: vec![QuestionOption { label: "SQLite".into(), description: String::new() }], multi_select: false }];
        let (answer, answered) = futures::executor::block_on(async {
            futures::join!(approver.ask(asked), async {
                let request = match &events.lock().unwrap()[0] {
                    RoomEvent::QuestionRequested { request, .. } => request.clone(),
                    event => panic!("expected a question, got {event:?}"),
                };
                desk.answer(&request, Answer::Answered(vec![vec!["SQLite".into()]]))
            })
        });
        assert!(answered);
        assert_eq!(answer, Answer::Answered(vec![vec!["SQLite".into()]]));
        let events = events.into_inner().unwrap();
        let request = match &events[0] {
            RoomEvent::QuestionRequested { request, questions, .. } => {
                assert_eq!(questions[0].question, "Which one?", "cleaned before anyone sees it");
                request.clone()
            }
            other => panic!("expected a question, got {other:?}"),
        };
        assert_eq!(events[1], RoomEvent::QuestionResolved { id: id.clone(), request, end: QuestionEnd::Answered, answers: vec![vec!["SQLite".into()]] });
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn a_question_dropped_by_stop_says_so_and_the_bot_hears_skipped() {
        use crate::{Answer, Question, QuestionEnd};
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| events.lock().unwrap().push(event);
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let asked = vec![Question { header: String::new(), question: "Go?".into(), options: vec![], multi_select: false }];
        let (answer, _) = futures::executor::block_on(async { futures::join!(approver.ask(asked), async { desk.reject_all() }) });
        assert_eq!(answer, Answer::Skipped);
        let events = events.into_inner().unwrap();
        assert!(matches!(events.last(), Some(RoomEvent::QuestionResolved { end: QuestionEnd::Dropped, .. })), "{events:?}");
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn the_next_steps_request_is_the_bots_own_view_plus_the_question_read_only() {
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["done"]));
        let mut room = Room::new(vec![null.clone()], RoomOptions::default());
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
        let (participant, request) = room.next_steps_request(&ParticipantId::new("null")).unwrap();
        assert_eq!(participant.config().id.as_str(), "null");
        assert_eq!(request.access, Some(crate::Access::Read));
        assert_eq!(request.turns.last().unwrap().content, crate::next_steps::ASK);
        let first = &null.requests()[0].turns;
        assert_eq!(request.turns[..first.len()], first[..], "everything the bot saw comes first");
        assert_eq!(request.turns[request.turns.len() - 2].content, "done", "then its own reply");
        assert!(request.unseen.is_empty());
        assert!(room.next_steps_request(&ParticipantId::new("nobody")).is_none());
    }

    fn action() -> ProposedAction {
        ProposedAction { kind: ActionKind::Tool, title: "probe: place_order".into(), detail: "{}".into(), expires_at: None, risky: false, every_time: false }
    }

    #[test]
    fn a_card_whose_wait_is_abandoned_is_taken_down() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| events.lock().unwrap().push(event);
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let mut waiting = approver.decide(action());
        assert!(waiting.as_mut().now_or_never().is_none(), "nobody has answered");
        assert_eq!(desk.waiting(), 1);
        drop(waiting);
        assert_eq!(desk.waiting(), 0, "the card is gone");
        let events = events.into_inner().unwrap();
        assert!(matches!(events.as_slice(), [RoomEvent::ApprovalRequested { .. }, RoomEvent::ApprovalResolved { approved: false, .. }]), "{events:?}");
    }

    #[test]
    fn an_answered_card_is_settled_once() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| events.lock().unwrap().push(event);
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let mut waiting = approver.decide(action());
        assert!(waiting.as_mut().now_or_never().is_none());
        assert!(desk.resolve(&desk.asked(), Decision::Approve));
        assert_eq!(futures::executor::block_on(waiting), Decision::Approve);
        let events = events.into_inner().unwrap();
        assert!(matches!(events.as_slice(), [RoomEvent::ApprovalRequested { .. }, RoomEvent::ApprovalResolved { approved: true, .. }]), "{events:?}");
    }

    #[test]
    fn always_allow_skips_the_card_next_time() {
        let desk = ApprovalDesk::default();
        let id = ParticipantId::new("null");
        let events = Mutex::new(Vec::new());
        let sink = |event: RoomEvent| events.lock().unwrap().push(event);
        let approver = RoomApprover { desk: &desk, id: &id, on_event: &sink };
        let mut first = approver.decide(action());
        assert!(first.as_mut().now_or_never().is_none());
        assert!(desk.resolve(&desk.asked(), Decision::ApproveAlways));
        assert_eq!(futures::executor::block_on(first), Decision::ApproveAlways);
        let second = approver.decide(action()).now_or_never();
        assert_eq!(second, Some(Decision::Approve), "answered without waiting, as a plain yes so no tool is told to remember it");
        assert_eq!(desk.waiting(), 0, "no second card");
        let events = events.into_inner().unwrap();
        assert!(matches!(events.as_slice(), [RoomEvent::ApprovalRequested { .. }, RoomEvent::ApprovalResolved { approved: true, .. },
            RoomEvent::AllowedChanged { allowed }, RoomEvent::Activity { .. }] if allowed.len() == 1), "{events:?}");
    }
    // --- Untagged responders tests ---

    #[test]
    fn initial_reset_untagged_responders_returns_first_eligible() {
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["hi"]));
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["hey"]));
        let room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // Initial: first unnamed participant answers.
        let responders = room.untagged_responders();
        assert_eq!(responders, vec![ParticipantId::new("jigga")]);
        // resolve_targets for untagged text must match.
        assert_eq!(room.resolve_targets("hello"), responders);
    }

    #[test]
    fn sticky_mention_untagged_responders_follows_targets() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a", "b"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["c", "d"]));
        let mut room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // Initial: jigga is first.
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("jigga")]);
        // Address null explicitly: untagged should now stick to null.
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("null")]);
    }

    #[test]
    fn multiple_sticky_untagged_responders_via_at_all() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a", "b"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["c", "d"]));
        let mut room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // @all selects everyone.
        futures::executor::block_on(room.post_human("@all hi", &|_| {}));
        let responders = room.untagged_responders();
        assert_eq!(responders.len(), 2);
        assert!(responders.contains(&ParticipantId::new("jigga")));
        assert!(responders.contains(&ParticipantId::new("null")));
    }

    #[test]
    fn removed_members_excluded_from_untagged_responders() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["b"]));
        let mut room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // After @null, sticky is null.
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("null")]);
        // Remove null: the responder list should drop the removed member.
        assert!(room.remove_participant(&ParticipantId::new("null")));
        let responders = room.untagged_responders();
        assert_eq!(responders, vec![ParticipantId::new("jigga")], "fallback to first when sticky removed");
    }

    #[test]
    fn named_only_excluded_from_untagged_responders() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["b"]).named_only());
        let room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // null is named-only; untagged goes to jigga.
        let responders = room.untagged_responders();
        assert_eq!(responders, vec![ParticipantId::new("jigga")]);
    }

    #[test]
    fn empty_roster_untagged_responders_returns_empty() {
        let room = Room::new(vec![], RoomOptions::default());
        assert!(room.untagged_responders().is_empty());
    }

    #[test]
    fn everyone_policy_untagged_responders_returns_all_unnamed() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["b"]));
        let room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions { policy: TurnPolicy::Everyone, ..RoomOptions::default() });
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("jigga"), ParticipantId::new("null")]);
    }

    #[test]
    fn round_robin_policy_untagged_responders_returns_all_unnamed() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["b"]));
        let room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions { policy: TurnPolicy::RoundRobin, ..RoomOptions::default() });
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("jigga"), ParticipantId::new("null")]);
    }

    #[test]
    fn snapshot_untagged_responders_matches_resolve_targets() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a", "b"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["c", "d"]));
        let mut room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        // After @all, snapshot should carry the multi-responder list.
        futures::executor::block_on(room.post_human("@all hi", &|_| {}));
        let snap = room.snapshot();
        let expected = room.untagged_responders();
        assert_eq!(snap.untagged_responders, expected, "snapshot responders match live computation");
        // The snapshot carries the same responders the room computed.
    }

    #[test]
    fn snapshot_serialization_includes_untagged_responders() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &["a"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["b"]));
        let mut room = Room::new(vec![jigga.clone(), null.clone()], RoomOptions::default());
        futures::executor::block_on(room.post_human("@null hi", &|_| {}));
        let snap = room.snapshot();
        let json = serde_json::to_value(&snap).unwrap();
        let responders = json["untagged_responders"].as_array().unwrap();
        assert_eq!(responders.len(), 1);
        assert_eq!(responders[0].as_str().unwrap(), "null");
    }

    #[test]
    fn untagged_projection_is_read_only_and_restore_recomputes_old_or_stale_values() {
        let jigga = Arc::new(crate::testing::ScriptedParticipant::new("jigga", &[]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &[]).named_only());
        let mut room = Room::new(vec![null.clone(), jigga.clone()], RoomOptions::default());
        room.targets_for_human("@null hello");
        let before = serde_json::to_value(room.snapshot()).unwrap();
        assert_eq!(room.untagged_responders(), vec![ParticipantId::new("jigga")]);
        assert_eq!(serde_json::to_value(room.snapshot()).unwrap(), before, "reading does not change routing or scheduling");
        let mut legacy = before;
        legacy.as_object_mut().unwrap().remove("untagged_responders");
        let mut snapshot: RoomSnapshot = serde_json::from_value(legacy).unwrap();
        snapshot.untagged_responders = vec![ParticipantId::new("removed")];
        let restored = Room::restore(vec![null, jigga], snapshot);
        assert_eq!(restored.snapshot().untagged_responders, vec![ParticipantId::new("jigga")]);
        room.clear();
        assert_eq!(room.snapshot().untagged_responders, vec![ParticipantId::new("jigga")]);
        assert_eq!(serde_json::to_value(Room::new(vec![], RoomOptions::default()).snapshot()).unwrap()["untagged_responders"], serde_json::json!([]));
    }

    #[test]
    fn ordinary_messages_cannot_claim_print_provenance() {
        let mut room = Room::new(vec![], RoomOptions::default());
        assert!(room.accept_client_message("apex-print:test", "hello", vec![], false, false,
            &|_| panic!("reserved ID must be refused before persistence")).is_err());
        assert!(room.transcript().is_empty());
    }

    #[test]
    fn one_send_acceptance_preserves_default_and_compaction_and_rolls_back_failed_commits() {
        for client in [false, true] {
            for keep_default in [false, true] {
                for fail in [false, true] {
                    let mut room = Room::new(vec![
                        Arc::new(crate::testing::ScriptedParticipant::new("a", &[])),
                        Arc::new(crate::testing::ScriptedParticipant::new("b", &[])),
                    ], RoomOptions::default());
                    room.targets_for_human("@a initial");
                    let before = room.snapshot();
                    let commit = |_: &RoomSnapshot| if fail { Err("storage refused".to_string()) } else { Ok(()) };
                    let result = if client {
                        room.accept_client_message("pick", "@b hello", vec![ParticipantId::new("b")], false, keep_default, &commit).map(|_| ())
                    } else {
                        room.accept_post(Speaker::Human, "@b hello", vec![ParticipantId::new("b")], keep_default, &commit).map(|_| ())
                    };
                    assert_eq!(result.is_err(), fail);
                    let expected = ParticipantId::new(if keep_default || fail { "a" } else { "b" });
                    assert_eq!(room.last_targets, vec![expected.clone()]);
                    assert_eq!(room.untagged_responders(), vec![expected.clone()]);
                    assert_eq!(room.summarizer().unwrap().id, expected);
                    let all: Vec<_> = room.summarizers().into_iter().map(|c| c.id).collect();
                    assert_eq!(all.len(), 2);
                    assert_eq!(all[0], expected);
                    assert_ne!(all[1], expected);
                    if fail {
                        assert_eq!(serde_json::to_value(room.snapshot()).unwrap(), serde_json::to_value(before).unwrap());
                    } else {
                        assert_eq!(room.transcript().last().unwrap().text, "@b hello");
                    }
                }
            }
        }
    }

    #[test]
    fn multiple_explicit_mentions_project_the_same_targets_without_sending() {
        let mut room = Room::new(vec![
            Arc::new(crate::testing::ScriptedParticipant::new("jigga", &[])),
            Arc::new(crate::testing::ScriptedParticipant::new("null", &[])),
            Arc::new(crate::testing::ScriptedParticipant::new("cast", &[])),
        ], RoomOptions::default());
        let targets = room.targets_for_human("@null @cast hello");
        assert_eq!(targets, vec![ParticipantId::new("null"), ParticipantId::new("cast")]);
        assert_eq!(room.snapshot().untagged_responders, targets);
        assert_eq!(room.resolve_targets("follow up"), targets);
    }

    #[test]
    fn old_message_json_without_skills_parses_and_empty_skills_are_omitted() {
        let legacy = serde_json::json!({
            "seq": 0,
            "speaker": { "kind": "human" },
            "text": "hello"
        });
        let msg: Message = serde_json::from_value(legacy).unwrap();
        assert!(msg.skills.is_empty());
        assert!(msg.dropped_skills.is_empty());
        let wire = serde_json::to_value(&msg).unwrap();
        assert!(wire.get("skills").is_none());
        assert!(wire.get("droppedSkills").is_none());
    }

    #[test]
    fn skills_inject_for_that_turn_and_retry_only_and_drop_unknowns_cleanly() {
        let mut room = Room::new(vec![
            Arc::new(crate::testing::ScriptedParticipant::new("a", &["first", "second"])),
        ], RoomOptions::default());
        let save = |_: &RoomSnapshot| Ok(());
        let a = ParticipantId::new("a");

        let posted = room.accept_post_with_skills(
            Speaker::Human,
            "@a redesign the header",
            vec!["ui-101".into(), "removed-skill".into(), "ui-101".into()],
            vec![a.clone()],
            false,
            &save,
        ).unwrap();
        assert_eq!(posted.skills, vec!["ui-101"]);
        assert_eq!(posted.dropped_skills, vec!["removed-skill"]);

        // Overflow past MAX_MESSAGE_SKILLS is surfaced in dropped_skills rather than silently lost.
        let ten: Vec<String> = crate::deck_skills::BUNDLED_SKILLS.iter().take(10).map(|s| s.id.to_string()).collect();
        let capped = room.accept_post_with_skills(
            Speaker::Human,
            "@a overflow check",
            ten.clone(),
            vec![a.clone()],
            false,
            &save,
        ).unwrap();
        assert_eq!(capped.skills, ten[..crate::deck_skills::MAX_MESSAGE_SKILLS]);
        assert_eq!(capped.dropped_skills, ten[crate::deck_skills::MAX_MESSAGE_SKILLS..]);

        // Re-post the single-skill message so the turn/retry checks below inspect it.
        room.accept_post_with_skills(
            Speaker::Human,
            "@a redesign the header again",
            vec!["ui-101".into(), "removed-skill".into(), "ui-101".into()],
            vec![a.clone()],
            false,
            &save,
        ).unwrap();

        // First turn and same-turn retry both derive notes from the human message's skills.
        let (_, req1) = room.request_for(&a).unwrap();
        assert!(req1.notes.contains("Deck Skill: UI 101 (ui-101)"));
        assert!(!req1.notes.contains("removed-skill"));
        let (_, req_retry) = room.request_for(&a).unwrap();
        assert_eq!(req1.notes, req_retry.notes);

        // Next-steps suggestion request must not re-inject skill notes.
        let (_, next_req) = room.next_steps_request(&a).unwrap();
        assert!(next_req.notes.is_empty());

        // Next human message with no skills drops them completely.
        room.accept_post_with_skills(Speaker::Human, "@a thanks", vec![], vec![a.clone()], false, &save).unwrap();
        let (_, req2) = room.request_for(&a).unwrap();
        assert!(!req2.notes.contains("Deck Skill:"));
    }

    #[test]
    fn client_message_idempotency_tracks_skills_and_held_messages_preserve_them() {
        let mut room = Room::new(vec![
            Arc::new(crate::testing::ScriptedParticipant::new("a", &[])),
        ], RoomOptions::default());
        let save = |_: &RoomSnapshot| Ok(());
        let a = ParticipantId::new("a");

        // Same client_message_id + same skills retries cleanly; different skills errors.
        let accepted = room.accept_client_message_with_skills(
            "msg-1",
            "check spacing",
            vec!["ui-101".into()],
            vec![a.clone()],
            false,
            false,
            &save,
        ).unwrap();
        assert!(accepted.is_some());
        let retry_same = room.accept_client_message_with_skills(
            "msg-1",
            "check spacing",
            vec!["ui-101".into(), "ui-101".into()],
            vec![a.clone()],
            false,
            false,
            &save,
        ).unwrap();
        assert!(retry_same.is_none());
        let retry_diff = room.accept_client_message_with_skills(
            "msg-1",
            "check spacing",
            vec!["code-review".into()],
            vec![a.clone()],
            false,
            false,
            &save,
        );
        assert!(retry_diff.is_err());

        // Held message preserves skills when accepted into the transcript.
        room.update_participant_holds(|holds| {
            holds.pause(a.clone(), "p-1".into());
            Ok(())
        }, &save).unwrap();
        room.enqueue_held_message(&a, "p-1", crate::HeldMessage {
            id: "held-1".into(),
            text: "audit auth".into(),
            interactive_answers: None,
            keep_default: false,
            skills: vec!["security-review".into(), "missing-skill".into()],
        }, &save).unwrap();
        room.update_participant_holds(|holds| {
            assert!(holds.resume(&a, "p-1"));
            Ok(())
        }, &save).unwrap();
        let drained = room.accept_held_message(&a, "p-1", "held-1", &save).unwrap().unwrap();
        assert_eq!(drained.skills, vec!["security-review"]);
        assert_eq!(drained.dropped_skills, vec!["missing-skill"]);
        let (_, req) = room.request_for(&a).unwrap();
        assert!(req.notes.contains("Deck Skill: Security Review (security-review)"));
    }

    #[test]
    fn removed_copy_keeps_its_last_name_only_if_it_spoke() {
        use crate::testing::ScriptedParticipant;
        let original = Arc::new(ScriptedParticipant::new("lead", &[]));
        let mut room = Room::new(vec![original.clone()], RoomOptions::default());
        let mut config = crate::agent_copies::plan_copy(&room, &original.config().id, None).unwrap();
        let id = config.id.clone();
        config.backend = crate::Backend::Scripted { lines: vec!["hello".into()] };
        let copy = Arc::new(ScriptedParticipant::from_config(config.clone()));
        assert!(room.add_agent_copy(copy.clone(), &original.config().id));
        assert!(room.remove_participant(&id));
        assert!(room.snapshot().former_participants.is_empty(), "unused admission");

        assert!(room.add_agent_copy(copy, &original.config().id));
        futures::executor::block_on(room.post_human("@lead-2 hi", &|_| {}));
        config.display_name = "Nova".into();
        assert!(room.replace_participant(Arc::new(ScriptedParticipant::from_config(config))));
        let full = room.snapshot().fork(usize::MAX);
        assert_eq!(full.former_participants[0].display_name, "Nova");
        assert!(full.participants.iter().all(|p| p.id != id));
        assert!(room.snapshot().fork(0).former_participants.is_empty());
        assert!(room.remove_participant(&id));
        assert!(room.remove_participant(&original.config().id));
        let saved = serde_json::to_string(&room.snapshot()).unwrap();
        let mut restored = Room::restore(vec![], serde_json::from_str(&saved).unwrap());
        let snap = restored.snapshot();
        assert_eq!(snap.former_participants.iter().find(|p| p.id == id).unwrap().display_name, "Nova");
        assert!(snap.agent_copies.is_empty());
        assert!(restored.configs().is_empty());
        let new_agent = Arc::new(ScriptedParticipant::new("nova", &[]));
        assert!(restored.add_participant(new_agent.clone()));
        let (_, req) = restored.request_for(&new_agent.config().id).unwrap();
        assert!(!req.system.contains("Nova (@nova)"), "a reused handle is live");
        restored.clear();
        assert!(restored.snapshot().former_participants.is_empty());
    }

    #[test]
    fn removed_participants_stay_in_context_until_readded_or_cleared() {
        let helius = Arc::new(crate::testing::ScriptedParticipant::new("helius", &["hi"]));
        let null = Arc::new(crate::testing::ScriptedParticipant::new("null", &["bye"]));
        let mut room = Room::new(vec![helius.clone(), null.clone()], RoomOptions::default());
        futures::executor::block_on(room.post_human("@null hello", &|_| {}));
        assert!(room.remove_participant(&ParticipantId::new("null")));
        let snap = room.snapshot();
        assert_eq!(snap.former_participants.len(), 1);
        assert_eq!(snap.former_participants[0].id.as_str(), "null");

        let restored = Room::restore(vec![helius.clone()], snap);
        let (_, req) = restored.request_for(&ParticipantId::new("helius")).unwrap();
        assert!(req.system.contains("No longer in the room (do not @mention them):"), "{}", req.system);
        assert!(req.system.contains("null"), "{}", req.system);

        // Re-adding removes from former_participants.
        let mut readded = restored;
        assert!(readded.add_participant(null.clone()));
        assert!(readded.snapshot().former_participants.is_empty());

        // Clearing after removal forgets former participants too.
        assert!(readded.remove_participant(&ParticipantId::new("null")));
        readded.clear();
        assert!(readded.snapshot().former_participants.is_empty());
    }
}
