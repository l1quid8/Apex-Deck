use async_trait::async_trait;

use crate::approval::{Approver, FileChange};
use crate::types::{ContextUse, Message, ParticipantConfig, PlanUsage};
use crate::view::ViewTurn;

#[derive(Clone)]
pub struct AdminTurn(std::sync::Arc<dyn for<'a> Fn(Progress<'a>) + Send + Sync>);
impl AdminTurn {
    pub fn new(listener:impl for<'a> Fn(Progress<'a>) + Send + Sync + 'static)->Self {Self(std::sync::Arc::new(listener))}
    pub fn report(&self,update:Progress<'_>){(self.0)(update);}
}
impl PartialEq for AdminTurn {fn eq(&self,other:&Self)->bool{std::sync::Arc::ptr_eq(&self.0,&other.0)}}
impl Eq for AdminTurn {}
impl std::fmt::Debug for AdminTurn {fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("AdminTurn")}}

/// What a participant is given when it is asked to speak.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TurnRequest {
    /// Host-issued capability for this turn only. Never serialized or included
    /// in a prompt. Its helper control connection owns the actual authority.
    pub computer: Option<ComputerTurn>,
    /// Opaque authority to assign one-turn work to peers during this live room turn.
    pub delegation_turn: Option<String>,
    /// Opaque authority to hand Deck one background command during this turn.
    pub command_turn: Option<String>,
    /// Host-local progress listener for this assistant conversation.
    pub admin: Option<AdminTurn>,
    /// Effective workspace access for this turn, enforced by coding adapters.
    pub access: Option<crate::Access>,
    /// A validated level for this reply only; absent means use saved settings.
    pub effort_override: Option<String>,
    /// Instructions that tell the model who it is and who else is present.
    pub system: String,
    /// Instructions derived from this turn alone, such as an explicit MCP request.
    pub notes: String,
    /// Only a normal room reply may contribute to a retained conversation.
    pub room_reply: bool,
    /// The whole transcript from this participant's point of view.
    pub turns: Vec<ViewTurn>,
    /// Messages from other speakers added since this participant last spoke.
    /// Backends that keep their own session history (command-line tools with
    /// a resume option) can send only these instead of the full transcript.
    pub unseen: Vec<Message>,
    /// The thread's Plan switch is on: the bot plans and changes nothing.
    /// Agents with a planning mode of their own use it.
    pub plan: bool,
    /// Working folder override for this turn. When absent, adapters use the
    /// room's default workspace folder.
    pub cwd: Option<std::path::PathBuf>,
    /// Automatically trim/compact overflowing context mid-turn instead of failing.
    pub auto_compact: bool,
}

impl TurnRequest {
    /// Instructions for a backend receiving the full prompt in a single turn.
    pub fn system_with_notes(&self) -> std::borrow::Cow<'_, str> {
        if self.notes.is_empty() {
            std::borrow::Cow::Borrowed(&self.system)
        } else {
            std::borrow::Cow::Owned(format!("{}{}", self.system, self.notes))
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ComputerTurn {
    pub relay: std::path::PathBuf,
    pub thread_id: String,
    pub participant_id: String,
    pub token: String,
}
impl std::fmt::Debug for ComputerTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ComputerTurn([private host capability])")
    }
}

/// A finished reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reply {
    pub text: String,
    /// Token counts, when the backend reports them.
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    /// What the turn cost in millionths of a US dollar, when known.
    pub cost_micros: Option<u64>,
    /// True when `cost_micros` is an estimate (such as a price quote), not a figure the provider reported.
    pub cost_estimated: bool,
    /// Set when the provider ended the reply before the model had finished.
    pub cut_off: Option<CutOff>,
}

impl Reply {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    /// The text a chat saves: a cut-off reply says so at its end, after
    /// closing any code block it stopped inside, so the note isn't read as code.
    pub fn saved_text(&self) -> String {
        let Some(cut_off) = self.cut_off else { return self.text.clone() };
        let mut text = self.text.trim().to_string();
        if let Some(fence) = open_fence(&text) {
            text.push('\n');
            text.push_str(&fence);
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(cut_off.note());
        text
    }
}

/// Why a provider ended a reply early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutOff {
    /// The model reached its output limit.
    Length,
    /// The provider's content filter stopped it.
    ContentFilter,
}

impl CutOff {
    /// What the chat shows at the end of the reply.
    pub fn note(self) -> &'static str {
        match self {
            Self::Length => "*[The reply was cut off at the model's output limit. Say continue to keep going.]*",
            Self::ContentFilter => "*[The reply was cut off by the provider's content filter.]*",
        }
    }

    /// The error for work that is no use unfinished, such as a summary.
    pub fn error(self) -> &'static str {
        match self {
            Self::Length => "The answer was cut off at the model's output limit, so it wasn't used.",
            Self::ContentFilter => "The answer was cut off by the provider's content filter, so it wasn't used.",
        }
    }
}

/// The line that closes the Markdown code block `text` ends inside, if any.
fn open_fence(text: &str) -> Option<String> {
    let mut open: Option<(usize, char, usize)> = None;
    for line in text.lines() {
        let mut rest = line.trim_start();
        let mut indent = line.len() - rest.len();
        if open.is_none() {
            // A block can open on a list item's own line.
            let number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            let item = if number.len() < rest.len() {
                number.strip_prefix(". ").or_else(|| number.strip_prefix(") "))
            } else {
                ["- ", "* ", "+ "].iter().find_map(|marker| rest.strip_prefix(marker))
            };
            if let Some(item) = item {
                indent += rest.len() - item.len();
                rest = item;
            }
        }
        let Some(mark) = rest.chars().next().filter(|c| matches!(c, '`' | '~')) else { continue };
        let after = rest.trim_start_matches(mark);
        let length = rest.len() - after.len();
        if length < 3 {
            continue;
        }
        match open {
            None if mark == '~' || !after.contains('`') => open = Some((indent, mark, length)),
            Some((at, opened, needed)) if mark == opened && length >= needed && indent <= at + 3 && after.trim().is_empty() => open = None,
            _ => {}
        }
    }
    open.map(|(indent, mark, length)| format!("{}{}", " ".repeat(indent), mark.to_string().repeat(length)))
}

/// Why a participant could not reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParticipantError {
    /// The backend is not set up (missing key, program not found).
    NotConfigured(String),
    /// The backend was reached but the turn failed.
    Failed(String),
    /// Owned external work may still be running after cancellation.
    CleanupIncomplete(String),
}

impl std::fmt::Display for ParticipantError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured(m) => write!(f, "not configured: {m}"),
            Self::Failed(m) => write!(f, "{m}"),
            Self::CleanupIncomplete(m) => write!(f, "worker cleanup incomplete: {m}"),
        }
    }
}

impl std::error::Error for ParticipantError {}

/// Receives pieces of a reply while it is being written.
pub type DeltaSink<'a> = &'a (dyn for<'s> Fn(&'s str) + Send + Sync);

/// Something a participant reports while it works on a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress<'a> {
    ToolServers(&'a [crate::server_request::ToolServer]),
    /// A piece of the reply.
    Text(&'a str),
    /// What the participant is doing right now, such as reading a file or
    /// running a command. It is shown while the turn runs and is not part
    /// of the reply.
    Activity(&'a str),
    /// A file the participant has just changed.
    Change(&'a FileChange),
    /// How full the participant's context window is, as the backend reports it.
    Context(ContextUse),
    /// How much of the provider account's plan is used.
    Plan(&'a PlanUsage),
    /// A remote account report, isolated by endpoint, credential reference and model.
    RemotePlan { plan: &'a PlanUsage, model: &'a str },
    /// A step of the work behind the reply, new or updated by key.
    Work(&'a crate::work_steps::WorkStep),
    /// The participant's to-do list, whole.
    Todo(&'a [crate::work_steps::TodoItem]),
}

/// Receives progress while a reply is being worked on.
pub type ProgressSink<'a> = &'a (dyn for<'s> Fn(Progress<'s>) + Send + Sync);

/// One model in a room. Implement this to add a new backend.
#[async_trait]
pub trait Participant: Send + Sync {
    fn config(&self) -> &ParticipantConfig;

    /// Answers only a person's message that names it by `@handle`, as a
    /// bot whose every reply costs money does. Such a bot is left out when
    /// a message names nobody, when the whole room is addressed, and when
    /// another bot mentions it.
    fn named_only(&self) -> bool {
        false
    }

    /// Produce one reply. Call `on_delta` with each piece of text as it
    /// arrives so the room can show the reply while it is being written.
    /// The returned `Reply::text` must be the complete reply.
    async fn respond(
        &self,
        request: TurnRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<Reply, ParticipantError>;

    /// Produce one reply and also report what is being done along the way.
    /// The room calls this. Backends that can say more than the text of
    /// the reply (which tool they are using, for example) override it; the
    /// rest get it for free from `respond`.
    async fn respond_with_progress(
        &self,
        request: TurnRequest,
        on_progress: ProgressSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        self.respond(request, &|text: &str| on_progress(Progress::Text(text))).await
    }

    /// Produce one reply, asking `approver` before each edit or command
    /// when this participant's access level says to ask first. The room
    /// calls this. Backends that cannot ask get it for free from
    /// `respond_with_progress`, and never call the approver.
    async fn respond_with_approvals(
        &self,
        request: TurnRequest,
        on_progress: ProgressSink<'_>,
        _approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        self.respond_with_progress(request, on_progress).await
    }

    /// Stop any active external work and wait for its cleanup. The room
    /// calls this before dropping a response future on Stop. Implementations
    /// must bound cleanup and report a failure when owned work may remain.
    async fn cancel_active_turn(&self) -> Result<bool, String> { Ok(false) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(text: &str, cut_off: CutOff) -> String {
        Reply { cut_off: Some(cut_off), ..Reply::text(text) }.saved_text()
    }

    #[test]
    fn a_finished_reply_is_saved_as_it_is() {
        assert_eq!(Reply::text("```\nopen").saved_text(), "```\nopen");
    }

    #[test]
    fn the_note_says_why_and_stands_alone_when_nothing_was_written() {
        for cut_off in [CutOff::Length, CutOff::ContentFilter] {
            assert_eq!(saved("Half", cut_off), format!("Half\n\n{}", cut_off.note()));
            assert_eq!(saved("  ", cut_off), cut_off.note());
        }
        assert_ne!(CutOff::Length.note(), CutOff::ContentFilter.note());
    }

    #[test]
    fn an_open_code_block_is_closed_before_the_note() {
        let note = CutOff::Length.note();
        for (text, fence) in [
            ("```rust\nfn main() {", "```"),
            ("~~~~\n~~~\nstill inside", "~~~~"),
            ("````md\n```\nstill inside", "````"),
            ("1. Run:\n\n    ```sh\n    ls", "    ```"),
            ("- ```sh\n  ls", "  ```"),
        ] {
            assert_eq!(saved(text, CutOff::Length), format!("{text}\n{fence}\n\n{note}"), "{text:?}");
        }
        for text in ["```\ndone\n```\nand th", "Use ``` to fence", "```inline``` then", "- ```\n  x\n  ```"] {
            assert_eq!(saved(text, CutOff::Length), format!("{text}\n\n{note}"), "{text:?}");
        }
    }
}
