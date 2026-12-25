//! Alfred's chat home: the brief, watches and recent actions, computed by the
//! host from facts. No model call, so it is ready the moment it is asked for.

use super::board::Need;
use crate::personal::PersonalAssistant;
use serde::{Deserialize, Serialize};

/// A message Deck draws as more than text. Written by the host only.
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredCard")]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Card {
    Brief,
    #[serde(rename_all = "camelCase")]
    Watch { watch_id: String },
    Proposal { proposal: super::proposals::Proposal },
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeNeed")]
#[serde(rename_all = "camelCase")]
pub struct HomeNeed {
    pub id: String,
    pub thread_id: Option<String>,
    pub thread_title: String,
    pub project_name: String,
    /// Why it is asking, in plain words.
    pub why: String,
    pub since: u64,
    #[serde(flatten)]
    pub need: NeedKind,
}
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeNeedKind")]
#[serde(rename_all = "camelCase", tag = "from")]
pub enum NeedKind {
    /// Something an agent asked in its thread.
    Thread { need: Need },
    /// One of Alfred's own held actions. Answer with `personal_decide`.
    #[serde(rename_all = "camelCase")]
    Alfred { decision_id: String, params_hash: String, title: String, detail: String },
}
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeWork")]
#[serde(rename_all = "camelCase")]
pub struct HomeWork { pub thread_id: String, pub title: String, pub who: Vec<String>, pub project_name: String, pub at: u64, pub progress: Option<(usize, usize)>, pub now: Option<String>, pub failed: bool }
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeWatch")]
#[serde(rename_all = "camelCase")]
pub struct HomeWatch { pub id: String, pub title: String, pub note: String, pub on: bool, pub repeats: bool, pub thread_id: Option<String> }
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHomeAction")]
#[serde(rename_all = "camelCase")]
pub struct HomeAction { pub id: String, pub text: String, pub place: String, pub at: u64, /** Undo with `personal_admin_undo` and this receipt id. */ pub undo: Option<String>, pub undone: bool, /** Why it can't be undone. */ pub fixed: Option<String> }
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, PartialEq, Eq)]
#[schemars(rename = "AlfredHome")]
#[serde(rename_all = "camelCase")]
pub struct Home { pub at: u64, pub needs: Vec<HomeNeed>, pub finished: Vec<HomeWork>, pub running: Vec<HomeWork>, pub watches: Vec<HomeWatch>, pub actions: Vec<HomeAction> }

impl crate::Host {
    pub fn personal_home(&self, assistant_id: &str) -> Result<Home, String> {
        self.personal_get(assistant_id)?;
        Ok(Home { at: crate::personal::now(), needs: vec![], finished: vec![], running: vec![], watches: vec![], actions: vec![] })
    }
    /// Turn a watch or schedule on or off.
    pub fn personal_watch_set(&self, _assistant_id: &str, _request_id: &str, _watch_id: &str, _on: bool) -> Result<crate::personal_settings::Changed, String> { Err("Not available yet.".into()) }
    /// "Catch me up": post a brief card and settle the event without a model call.
    pub(crate) fn home_human(&self, _assistant: &PersonalAssistant, _event: &crate::personal::PersonalEvent, _text: &str) -> Result<bool, String> { Ok(false) }
    /// Post the daily brief when it is due. Returns the next time to look.
    pub(crate) fn tick_brief(&self, _assistant: &mut PersonalAssistant, _at: u64) -> Option<u64> { None }
    /// The brief as short plain text, for texting and voice.
    pub(crate) fn brief_text(&self, _assistant: &PersonalAssistant) -> Result<String, String> { Ok(String::new()) }
}
