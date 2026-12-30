//! Settings by conversation. The host reads the sentence, not the model, and
//! nothing changes until the user says yes, in words or with the card's button.

use super::home::Card;
use super::policy::{Ask, Attention, Policy, PolicyPatch};
use crate::personal::{now, EventSource, EventState, PersonalAssistant, PersonalMessage};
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
const SAY_YES: &str = "Say “yes” to save it.";

/// The offer still waiting for an answer. Saying anything else moves on from
/// it, so an offer nobody answered can't hold up a later yes.
pub(crate) fn waiting(a: &PersonalAssistant) -> Option<usize> {
    waiting_in(&a.messages, a.conversation_from)
}

fn waiting_in(messages: &[PersonalMessage], from: u64) -> Option<usize> {
    let open = |m: &PersonalMessage| matches!(&m.card, Some(Card::Proposal { proposal }) if proposal.accepted.is_none());
    let index = messages.iter().rposition(|m| m.role == "human" || open(m))?;
    let last = &messages[index];
    (last.role != "human" && last.legacy.is_none() && last.at > from).then_some(index)
}

/// The offer that the message at `said` answers. A note may come between them,
/// but after another question or reply a yes could mean something else.
fn answered_by(a: &PersonalAssistant, said: usize) -> Option<usize> {
    let index = waiting_in(&a.messages[..said], a.conversation_from)?;
    let note = |m: &PersonalMessage| m.role == "system" && matches!(m.kind.as_str(), "update" | "progress" | "notice" | "result");
    a.messages[index + 1..said].iter().all(note).then_some(index)
}

/// Settle the offer at `index`. True when that changed a setting.
fn settle(a: &mut PersonalAssistant, index: usize, change: &Change, accept: bool) -> Result<bool, String> {
    let mut applied = false;
    if accept {
        // Lists are replaced, so build on the migrated policy or older rules are lost.
        super::policy::migrate(a, now());
        let policy = a.policy.clone().unwrap_or_default();
        if let Some(patch) = patch_for(&policy, change) {
            super::policy::apply(a, patch, now())?;
            applied = true;
        }
    }
    if let Some(Card::Proposal { proposal }) = &mut a.messages[index].card {
        proposal.accepted = Some(accept);
    }
    Ok(applied)
}

impl crate::Host {
    /// Recognise a settings sentence or the answer to one, and settle the event.
    pub(crate) fn proposal_human(&self, assistant: &PersonalAssistant, event: &crate::personal::PersonalEvent, text: &str) -> Result<bool, String> {
        let answer = words::answer(text);
        if event.saved_reply.is_some()
            || !matches!(&event.source, EventSource::Human { text: typed, .. } if typed == text)
            || (answer.is_none() && words::recognise(text, &assistant.name, false).is_none())
        {
            return Ok(false);
        }
        let mut applied = false;
        let settled = self.change_assistant(&assistant.id, |a| {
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
            let (line, card) = if let Some(accept) = answer {
                let Some(index) = answered_by(a, said) else { return Ok(false) };
                let Some(Card::Proposal { proposal: Proposal { change, .. } }) = a.messages[index].card.clone() else { return Ok(false) };
                let line = match settle(a, index, &change, accept) {
                    Ok(changed) => {
                        applied = changed;
                        if accept { saved(&change) } else { "Okay, I left it as it was.".into() }
                    }
                    Err(why) => format!("I couldn't save that. {why}"),
                };
                (line, None)
            } else {
                let after_reply = a.messages[..said].last().is_some_and(|m| m.role == "assistant");
                let Some(change) = words::recognise(text, &a.name, after_reply) else {
                    return Ok(false);
                };
                let new = a.policy.as_ref().is_none_or(|policy| patch_for(policy, &change).is_some());
                let proposal = Proposal { change, words: text.trim().to_owned(), accepted: (!new).then_some(true) };
                (offer(&proposal.change, new), Some(Card::Proposal { proposal }))
            };
            a.post("assistant", "chat", line, None, Some(event.id.clone()), now());
            if let Some(message) = a.messages.last_mut() {
                message.card = card;
            }
            if let Some(e) = a.events.iter_mut().find(|e| e.id == event.id) {
                e.state = EventState::Done;
            }
            Ok(true)
        })?;
        if applied {
            self.recheck_computer(&assistant.id);
        }
        Ok(settled)
    }

    /// A turn that already has the computer asks again under the new settings.
    fn recheck_computer(&self, assistant_id: &str) {
        self.computer.revoke(Some(&crate::personal_worker::computer_thread(assistant_id)), None);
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
            settle(a, index, &proposal.change, accept)
        })?;
        if applied {
            self.recheck_computer(assistant_id);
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

fn act(ask: Ask) -> &'static str {
    match ask {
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
    }
}

/// What is true once `change` is saved.
fn effect(change: &Change) -> String {
    match change {
        Change::Rule { ask } => format!("Deck will ask you before I {}, in every thread, even with Full access.", act(*ask)),
        Change::Preference { .. } => "It isn't a lock, so I could miss one.".into(),
        Change::Attention { attention } => match attention {
            Attention::Asked => "I'll only write to you when you ask.",
            Attention::Needed => "I'll only write to you when I need you.",
            Attention::Posted => "I'll keep you posted as work starts and finishes.",
        }
        .into(),
    }
}

/// The offer, or that it is already so. Nothing is saved yet, so a new one says how.
fn offer(change: &Change, new: bool) -> String {
    let effect = effect(change);
    match (change, new) {
        (Change::Rule { .. }, true) => format!("I can lock that in. {effect} {SAY_YES}"),
        (Change::Rule { ask }, false) => format!("That's already locked in. Deck asks you before I {}, in every thread, even with Full access.", act(*ask)),
        (Change::Preference { .. }, true) => format!("I can keep that in mind, but it won't be a lock. {SAY_YES}"),
        (Change::Preference { .. }, false) => "I already have that saved as a preference. It isn't a lock.".into(),
        (Change::Attention { .. }, true) => format!("I can do that. {effect} {SAY_YES}"),
        (Change::Attention { .. }, false) => format!("That's how it's set now. {effect}"),
    }
}

fn saved(change: &Change) -> String {
    let lead = match change {
        Change::Rule { .. } => "Locked in.",
        Change::Preference { .. } => "Saved as a preference.",
        Change::Attention { .. } => "Done.",
    };
    format!("{lead} {}", effect(change))
}
