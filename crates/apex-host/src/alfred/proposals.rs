//! Settings by conversation. The host reads the sentence, not the model, and
//! nothing changes until the user presses the card's button.

use super::home::Card;
use super::policy::{Ask, Attention, Policy, PolicyPatch};
use crate::personal::{now, EventSource, EventState};
use serde::{Deserialize, Serialize};

mod words;
#[cfg(test)]
mod tests;

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredProposal")]
#[serde(rename_all = "camelCase")]
pub struct Proposal { pub change: Change, /** The user's own words. */ pub words: String, #[serde(default, skip_serializing_if = "Option::is_none")] pub accepted: Option<bool> }

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[schemars(rename = "AlfredChange")]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Change { Rule { ask: Ask }, Preference { text: String }, Attention { attention: Attention } }

const GONE: &str = "That suggestion is no longer here.";

impl crate::Host {
    /// Recognise a settings sentence, post its card and settle the event.
    pub(crate) fn proposal_human(&self, assistant: &crate::personal::PersonalAssistant, event: &crate::personal::PersonalEvent, text: &str) -> Result<bool, String> {
        if event.saved_reply.is_some()
            || !matches!(&event.source, EventSource::Human { text: typed, .. } if typed == text)
            || words::recognise(text, &assistant.name, false).is_none()
        {
            return Ok(false);
        }
        self.change_assistant(&assistant.id, |a| {
            if a.archived_at.is_some()
                || !a.events.iter().any(|e| e.id == event.id && e.state == EventState::Processing && e.source == event.source)
            {
                return Ok(false);
            }
            let Some(said) = a.messages.iter().position(|m| {
                m.role == "human" && m.event_id.as_deref() == Some(&event.id) && m.text == text && m.legacy.is_none()
            }) else {
                return Ok(false);
            };
            let after_reply = a.messages[..said].last().is_some_and(|m| m.role == "assistant");
            let Some(change) = words::recognise(text, &a.name, after_reply) else {
                return Ok(false);
            };
            let line = explain(&change, a.policy.as_ref());
            a.post("assistant", "chat", line, None, Some(event.id.clone()), now());
            if let Some(message) = a.messages.last_mut() {
                message.card = Some(Card::Proposal { proposal: Proposal { change, words: text.trim().to_owned(), accepted: None } });
            }
            if let Some(e) = a.events.iter_mut().find(|e| e.id == event.id) {
                e.state = EventState::Done;
            }
            Ok(true)
        })
    }

    pub fn personal_proposal_decide(&self, assistant_id: &str, message_id: &str, accept: bool) -> Result<crate::personal_settings::Changed, String> {
        let applied = self.change_assistant(assistant_id, |a| {
            if a.archived_at.is_some() {
                return Err("This assistant is archived. Restore it before changing its settings.".into());
            }
            let (index, proposal, at) = a
                .messages
                .iter()
                .enumerate()
                .find_map(|(index, m)| match &m.card {
                    Some(Card::Proposal { proposal }) if m.id == message_id && m.role == "assistant" && m.legacy.is_none() => {
                        Some((index, proposal.clone(), m.at))
                    }
                    _ => None,
                })
                .ok_or(GONE)?;
            match proposal.accepted {
                Some(answered) if answered == accept => return Ok(false),
                Some(_) => return Err("You already answered that one.".into()),
                None if at < a.conversation_from => return Err(GONE.into()),
                None => {}
            }
            let mut applied = false;
            if accept {
                // Lists are replaced, so build on the migrated policy or older rules are lost.
                crate::alfred::policy::migrate(a, now());
                let policy = a.policy.clone().unwrap_or_default();
                if let Some(patch) = patch_for(&policy, &proposal.change) {
                    crate::alfred::policy::apply(a, patch, now())?;
                    applied = true;
                }
            }
            if let Some(Card::Proposal { proposal }) = &mut a.messages[index].card {
                proposal.accepted = Some(accept);
            }
            Ok(applied)
        })?;
        if applied {
            self.computer.revoke(Some(&crate::personal_worker::computer_thread(assistant_id)), None);
        }
        Ok(crate::personal_settings::Changed { assistant: self.personal_get(assistant_id)? })
    }
}

/// The settings save that makes `change` true, or `None` when it already is.
fn patch_for(policy: &Policy, change: &Change) -> Option<PolicyPatch> {
    let mut patch = PolicyPatch::default();
    match change {
        Change::Rule { ask } => {
            if policy.always_ask.contains(ask) {
                return None;
            }
            let mut always = policy.always_ask.clone();
            always.push(*ask);
            patch.always_ask = Some(always);
        }
        Change::Preference { text } => {
            if policy.preferences.iter().any(|p| p.text.eq_ignore_ascii_case(text)) {
                return None;
            }
            let mut texts: Vec<_> = policy.preferences.iter().map(|p| p.text.clone()).collect();
            texts.push(text.clone());
            patch.preferences = Some(texts);
        }
        Change::Attention { attention } => {
            if policy.attention == *attention {
                return None;
            }
            patch.attention = Some(*attention);
        }
    }
    Some(patch)
}

fn explain(change: &Change, policy: Option<&Policy>) -> String {
    match change {
        Change::Rule { ask } => {
            let act = match ask {
                Ask::Send => "send or publish anything",
                Ask::Browser => "use the browser",
                Ask::Commands => "run commands",
                Ask::Files => "edit files",
                Ask::Apps => "use apps on your computer",
                Ask::Reading => "read files",
                Ask::Delete => "delete anything",
                Ask::Tidy => "archive or rename threads",
                Ask::Work => "start or stop work",
                Ask::Approve => "approve other agents' requests",
                Ask::Deck => "change settings or agents",
            };
            if policy.is_some_and(|p| p.always_ask.contains(ask)) {
                format!("That's already locked in. Deck asks you before I {act}, in every thread, even with Full access.")
            } else {
                format!("I can lock that in. Deck will ask you before I {act}, in every thread, even with Full access.")
            }
        }
        Change::Preference { .. } => "I can keep that in mind, but it won't be a lock.".into(),
        Change::Attention { attention } => match attention {
            Attention::Asked => "I can do that. I'll only write to you when you ask.",
            Attention::Needed => "I can do that. I'll only write to you when I need you.",
            Attention::Posted => "I can do that. I'll keep you posted as work starts and finishes.",
        }
        .into(),
    }
}
