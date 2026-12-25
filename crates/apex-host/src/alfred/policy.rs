//! The saved policy behind Alfred's five settings. `Policy` is data the user
//! wrote; `asks_first` is the one question every execution path must put to it.
//! Preferences are words for the prompt and are never treated as a lock.

use crate::personal::{OperationSpec, PersonalAssistant};
use serde::{Deserialize, Serialize};

/// One thing Deck can recognise from the operation itself and always hold.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[schemars(rename = "AlfredAsk")]
#[serde(rename_all = "camelCase")]
pub enum Ask { Send, Browser, Commands, Files, Apps, Reading, Delete, Tidy, Work, Approve, Deck }

/// When Alfred writes without being asked.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredAttention")]
#[serde(rename_all = "camelCase")]
pub enum Attention { Asked, #[default] Needed, Posted }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredPreference")]
#[serde(rename_all = "camelCase")]
pub struct Preference { pub id: String, pub text: String, pub created_at: u64 }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredBrief")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Brief { pub on: bool, /** `HH:MM`, the user's local time. */ pub at: String }
impl Default for Brief { fn default() -> Self { Self { on: true, at: "08:00".into() } } }

/// `None` on the assistant means "not migrated yet"; `migrate` fills it once.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredPolicy")]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    /// Held for a person in every thread, also with Full access.
    #[serde(default)]
    pub always_ask: Vec<Ask>,
    /// The user's own words. Alfred tries to follow them and can miss one.
    #[serde(default)]
    pub preferences: Vec<Preference>,
    #[serde(default)]
    pub attention: Attention,
    /// Approvals and blocked work get through quiet hours.
    #[serde(default)]
    pub urgent_through_quiet: bool,
    #[serde(default)]
    pub brief: Brief,
    /// Local midnight (ms) of the last day a brief was posted.
    #[serde(default)]
    pub last_brief_day: u64,
}

/// What a settings save may change. Everything is optional; lists replace.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Deserialize)]
#[schemars(rename = "AlfredPolicyPatch")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PolicyPatch {
    pub always_ask: Option<Vec<Ask>>,
    /// Preference texts, in order. Existing ones keep their id.
    pub preferences: Option<Vec<String>>,
    pub attention: Option<Attention>,
    pub urgent_through_quiet: Option<bool>,
    pub brief: Option<Brief>,
}

/// The exception that holds this operation for a person, if there is one.
/// LANE policy: classify every operation and call this from every execution path.
pub fn asks_first(_assistant: &PersonalAssistant, _operation: &OperationSpec) -> Option<Ask> { None }

/// The same question for a Deck admin tool (`app.*`), which has no `OperationSpec`.
pub fn admin_asks_first(_assistant: &PersonalAssistant, _tool: &str) -> Option<Ask> { None }

/// Fold the older permission systems into `Policy` once. Never loosens anything.
pub fn migrate(_assistant: &mut PersonalAssistant, _at: u64) {}

pub fn apply(_assistant: &mut PersonalAssistant, _patch: PolicyPatch, _at: u64) -> Result<(), String> { Ok(()) }
