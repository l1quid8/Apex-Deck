//! Settings by conversation. The host reads the sentence, not the model, and
//! nothing changes until the user presses the card's button.

use super::policy::{Ask, Attention};
use serde::{Deserialize, Serialize};

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredProposal")]
#[serde(rename_all = "camelCase")]
pub struct Proposal { pub change: Change, /** The user's own words. */ pub words: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub accepted: Option<bool> }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredChange")]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Change { Rule { ask: Ask }, Preference { text: String }, Attention { attention: Attention } }

impl crate::Host {
    /// Recognise a settings sentence, post its card and settle the event.
    pub(crate) fn proposal_human(&self, _assistant: &crate::personal::PersonalAssistant, _event: &crate::personal::PersonalEvent, _text: &str) -> Result<bool, String> { Ok(false) }
    pub fn personal_proposal_decide(&self, _assistant_id: &str, _message_id: &str, _accept: bool) -> Result<crate::personal_settings::Changed, String> { Err("Not available yet.".into()) }
}
