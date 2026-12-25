//! The thread board: what every thread is doing right now, held in memory and
//! refreshed per thread, so an answer never waits for a full disk sweep.
//! Facts Deck observed (state, who, since, counts) are trusted. `now`,
//! `latest` and need titles are agents' words: quoted evidence only.

use crate::{personal::PersonalAssistant, personal_workspace::ProjectRef};
use serde::Serialize;

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredThreadState")]
#[serde(rename_all = "camelCase")]
pub enum ThreadState { NeedsYou, Working, Finished, Failed, Idle }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredThreadNeed")]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Need {
    /// Answer with `room_decide`, exactly as the thread's own card does.
    Approval { request: String, participant: String, who: String, title: String, detail: String, risky: bool },
    /// Answer with `room_answer`. `payload` is the thread's own question view.
    Question { request: String, participant: String, who: String, title: String, payload: serde_json::Value },
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredThreadStatus")]
#[serde(rename_all = "camelCase")]
pub struct ThreadStatus {
    pub thread_id: String,
    pub title: String,
    pub project: Option<ProjectRef>,
    pub project_name: String,
    pub state: ThreadState,
    /// When it entered this state, ms.
    pub since: u64,
    /// Names of the agents working now.
    pub working: Vec<String>,
    /// To-dos done and in total for the running turn.
    pub progress: Option<(usize, usize)>,
    /// The step or to-do being worked on. Agents' words.
    pub now: Option<String>,
    /// First line of the newest reply. Agents' words.
    pub latest: Option<String>,
    pub latest_by: Option<String>,
    pub needs: Vec<Need>,
}

impl crate::Host {
    /// Every thread this assistant may read, newest activity first.
    pub(crate) fn thread_board(&self, _assistant: &PersonalAssistant) -> Result<Vec<ThreadStatus>, String> { Ok(vec![]) }

    /// The board as prompt text within `limit` characters, and whether it holds agents' words.
    /// With `words` false only facts Deck observed are included, so it never taints the turn.
    pub(crate) fn thread_board_prompt(&self, _assistant: &PersonalAssistant, _asked: &str, _words: bool, _limit: usize) -> Result<(String, bool), String> { Ok((String::new(), false)) }

    /// One thread changed; drop what is remembered about it.
    pub(crate) fn thread_board_changed(&self, _thread: &str) {}
}

/// The message only asks how things stand, so agents' words may join the prompt.
pub(crate) fn asks_for_status(_text: &str) -> bool { false }
