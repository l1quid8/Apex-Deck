//! Apex Deck core: the group chat room.
//!
//! A room is one shared transcript plus a roster of participants. Each
//! participant is a model reached through some backend (an HTTP API, a
//! command-line tool, or a scripted fake for tests). The room decides who
//! speaks next, hands each speaker its own view of the transcript, and stops
//! bots from talking to each other forever.
//!
//! This crate has no network or process code and no async runtime. Backends
//! live in `apex-adapters`.

mod approval;

pub fn is_control_or_format(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory};
    matches!(get_general_category(c), GeneralCategory::Control | GeneralCategory::Format)
}

pub mod agent_copies;
mod print_scope;
pub use print_scope::PrintScope;
pub mod auto_compact;
pub mod computer_live;
pub mod concurrent;
pub mod git_settings;
pub mod telemetry_layer;
pub mod trade;
pub mod trade_command;
mod trade_script;
mod continuation;
pub mod curation;
pub use curation::{journal_text, journal_section,Curation, CurationUndo, CurateOutcome, hidden_line, keep_valid, merge_ranges, stands};
mod mention;
mod participant;
mod participant_holds;
mod room;
mod sub_thread_seed;
pub mod testing;
mod types;
mod view;
mod write_gate;
pub mod work_steps;
pub mod plan_steps;
pub use plan_steps::{plan_steps, PlanRun, PlanRunState, PlanRunStep, PlanStep, PlanStepState};

pub use concurrent::{copy_turn_line, read_only_line, shared_folder_line, task_turn_line, AssignedWorkersHandle, AutoCompactHook, ConcurrentRoom, CopyGrant, CopyProvider, DelegationCompletion, MakeCopy, TurnBatch, TurnStartHook, TurnLifecycleHook};
pub use approval::{ActionKind, AllowedRule, ApprovalDesk, Approver, Decision, FileChange, NoApprover, PlanAnswer, ProposedAction};
pub use mention::{mention_clash, mention_for, mentioned_words, mentions_handle, names, parse_mentions, MentionTarget};
pub use participant::{
    AdminTurn, ComputerTurn, CutOff, DeltaSink, Participant, ParticipantError, Progress, ProgressSink, Reply, TurnRequest,
};
pub use participant_holds::{HeldMessage, ParticipantHold, ParticipantHolds};
pub use sub_thread_seed::{quote, SeedMessage, SubThreadSeed, MAX_SEED_CHARS};
pub use room::{decide_room_action, ChangeRecord, ClientMessageRecord, ClientMessageRequest, ClientMessageState, Compaction, Room, RoleLookup, RoomEvent, RoomKind, RoomOptions, RoomSnapshot, TurnPolicy};
pub use write_gate::{CheckoutWriteGate, WriteLease, WriteWaitError};
pub use types::{
    Access, AgentAppearance, AgentTool, Backend, ContextUse, FormerParticipant, MediaSettings, Message, MessageOrigin, ModelChoice, ParticipantConfig, ParticipantId, PlanUsage, Speed,
    PlanWindow, ResetCredit, ResetCredits, Speaker, TokenTotals,
};
pub use view::{render_conversation, render_follow_up, render_prompt, render_view, render_view_after, set_user_identity, system_prompt, user_identity, Role, ViewTurn, ANTIGRAVITY_PROGRESS_INSTRUCTIONS, PASS_TOKEN};
pub use view::{agent_label, AgentRoles, ClientCapabilities, GeneratedUiClientCapability, GeneratedUiCapability};

pub mod deck_skills;
pub mod server_request;

pub mod next_steps;
pub mod question;
pub use next_steps::NextStep;
pub use question::{Answer, Question, QuestionEnd, QuestionOption};
pub mod folder_trust;
