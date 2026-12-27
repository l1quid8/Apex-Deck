//! The saved policy behind Alfred's five settings. `Policy` is data the user
//! wrote; `asks_first` is the one question every execution path must put to it.
//! Preferences are words for the prompt and are never treated as a lock.

use crate::personal::permissions::{authorization_is_human_once, Capability, GrantMode};
use crate::personal::{ActionMode, OperationSpec, PersonalAssistant, PersonalTask, ToolClass};
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod admin;
mod command;
#[cfg(test)]
mod tests;

/// One thing Deck can recognise from the operation itself and always hold.
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[schemars(rename = "AlfredAsk")]
#[serde(rename_all = "camelCase")]
pub enum Ask { Send, Browser, Commands, Files, Apps, Reading, Delete, Tidy, Work, Approve, Deck }

/// Every exception, most telling first: the first one on the list is the reason given.
pub(crate) const EVERY: [Ask; 11] = [Ask::Send, Ask::Delete, Ask::Approve, Ask::Deck, Ask::Browser, Ask::Apps, Ask::Tidy, Ask::Work, Ask::Files, Ask::Reading, Ask::Commands];
const DEFAULT_ASKS: [Ask; 2] = [Ask::Send, Ask::Delete];
const MAX_PREFERENCES: usize = 40;
const MAX_PREFERENCE_CHARS: usize = 300;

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

fn label(ask: Ask) -> &'static str {
    match ask {
        Ask::Send => "Sending or publishing",
        Ask::Browser => "Using the browser",
        Ask::Commands => "Running commands",
        Ask::Files => "Editing files",
        Ask::Apps => "Using apps on your Mac",
        Ask::Reading => "Reading files",
        Ask::Delete => "Deleting for good",
        Ask::Tidy => "Archiving or renaming threads",
        Ask::Work => "Starting or stopping work",
        Ask::Approve => "Approving other agents' requests",
        Ask::Deck => "Changing Deck's settings or agents",
    }
}

/// The list in words, for a worker's brief.
pub(crate) fn labels(asks: &[Ask]) -> String { asks.iter().copied().map(label).collect::<Vec<_>>().join(", ") }

/// The exceptions that also reach work handed to another agent. The rest only
/// name things Alfred does inside Deck.
pub(crate) fn worker_asks(assistant: &PersonalAssistant) -> Vec<Ask> {
    use Ask::*;
    let list = list(assistant);
    EVERY.into_iter().filter(|ask| list.contains(ask) && matches!(ask, Send | Delete | Browser | Apps | Files | Reading | Commands)).collect()
}

/// What an agent with Full access is told along with a message from Alfred.
pub(crate) fn note_for_agents(assistant: &PersonalAssistant) -> String {
    let asks = worker_asks(assistant);
    if asks.is_empty() { return String::new(); }
    format!("\n\nAsk the user in this thread before any of these: {}.", labels(&asks))
}

fn reason(ask: Ask) -> String { format!("\"{}\" is on your Always ask list.", label(ask)) }

/// An assistant not migrated yet is held to what `migrate` would give it.
fn list(assistant: &PersonalAssistant) -> Vec<Ask> {
    assistant.policy.as_ref().map_or_else(|| carried_over(assistant), |policy| policy.always_ask.clone())
}

pub(crate) fn holds(assistant: &PersonalAssistant, ask: Ask) -> bool { list(assistant).contains(&ask) }

fn first(assistant: &PersonalAssistant, touched: &[Ask]) -> Option<Ask> {
    let list = list(assistant);
    EVERY.into_iter().find(|ask| touched.contains(ask) && list.contains(ask))
}

fn touched(op: &OperationSpec) -> Vec<Ask> {
    use Ask::*;
    let tool = op.tool.as_str();
    if tool.starts_with("app.") { return admin::touched(tool); }
    if tool.starts_with("model.") { return vec![]; }
    // A click can send, delete, edit or run something, and nothing here can see which.
    if tool.starts_with("computer.") { return vec![Send, Delete, Browser, Apps, Files, Commands]; }
    match tool {
        crate::personal_worker::COMMAND_TOOL => command::operation(op),
        "browser.open" | "document.read" => vec![Browser, Send],
        "sandbox.draft" | "sandbox.send" => vec![Apps, Send],
        "room.status" | "room.read" | "room.search" => vec![],
        "room.readFile" | "github.get" | "gmail.search" | "gmail.read" | "gmail.thread"
        | "drive.search" | "drive.read" | "drive.metadata" | "file.read" | "machine.read" | "machine.search" => vec![Reading],
        "room.editFile" => vec![Files],
        "room.send" | "room.assign" | "room.resume" | "room.stop" | "room.create" | "room.addParticipant" | "room.removeParticipant" => vec![Work],
        "room.rename" | "room.organize" | "room.archive" | "room.trash" | "room.restore" => vec![Tidy],
        "room.delete" | "room.deleteMany" => vec![Delete],
        "room.approve" | "room.delegateSpend" => vec![Approve],
        "room.delegateEdit" => vec![Approve, Files],
        "room.delegatePublish" => vec![Approve, Send],
        _ if tool.ends_with(".delete") => vec![Delete, Send],
        _ if tool.ends_with(".send") || tool.ends_with(".publish") || tool.starts_with("github.") || tool.starts_with("gmail.") || tool.starts_with("drive.") => vec![Send],
        _ if tool.starts_with("file.") => vec![Files],
        // Including a delegated command, whose words aren't in the operation.
        _ => EVERY.to_vec(),
    }
}

/// The exception that holds this operation for a person, if there is one.
pub fn asks_first(assistant: &PersonalAssistant, operation: &OperationSpec) -> Option<Ask> {
    first(assistant, &touched(operation))
}

/// The same question for a Deck admin tool (`app.*`), which has no `OperationSpec`.
pub fn admin_asks_first(assistant: &PersonalAssistant, tool: &str) -> Option<Ask> {
    first(assistant, &admin::touched(tool))
}

/// Why this operation waits for a person; empty when it doesn't.
pub(crate) fn why(assistant: &PersonalAssistant, operation: &OperationSpec) -> String {
    asks_first(assistant, operation).map(reason).unwrap_or_default()
}

/// Why something no person approved must still be asked about.
pub(crate) fn needs_person(assistant: &PersonalAssistant, operation: &OperationSpec, marker: &str) -> Option<String> {
    if authorization_is_human_once(marker) { return None; }
    asks_first(assistant, operation).map(reason)
}

/// Another agent's request, judged by what it would do once the assistant says yes.
pub(crate) fn approval_gate(assistant: &PersonalAssistant, task: &PersonalTask, action: &Value) -> Result<(), String> {
    crate::personal::permissions::check_every_time(action)?;
    // A third party's spending request is separate from Alfred's own model calls, and
    // a yes to his card doesn't cover it, because the card doesn't show the price.
    if action["kind"] == "spend" { return Err("Only you can approve another agent's spending. Answer it in the thread.".into()); }
    let marker = task.decision.as_ref().and_then(|decision| decision.decided_by_event.as_deref()).unwrap_or_default();
    if authorization_is_human_once(marker) { return Ok(()); }
    let text = |key: &str| action[key].as_str().unwrap_or_default();
    let mut touched = match text("kind") {
        "command" => command::line(text("detail")),
        // "Edit files" is all an agent says when it hasn't said which, or how.
        "edit" => if text("title").starts_with("Delete ") || text("title") == "Edit files" { vec![Ask::Delete, Ask::Files] } else { vec![Ask::Files] },
        _ => EVERY.to_vec(),
    };
    // The agent's own tool marked it as able to spend or publish.
    if action["risky"] == true { touched.push(Ask::Send); }
    touched.push(Ask::Approve);
    match first(assistant, &touched) {
        Some(ask) => Err(format!("{} Answer it in the thread.", reason(ask))),
        None => Ok(()),
    }
}

/// The exceptions as the model is told them, with the user's own wishes.
pub(crate) fn prompt(assistant: &PersonalAssistant) -> String {
    let mut out = String::new();
    let list = list(assistant);
    let held: Vec<&str> = EVERY.into_iter().filter(|ask| list.contains(ask)).map(label).collect();
    if !held.is_empty() {
        out.push_str(&format!("Always ask first: {}. The app holds these for the user's approval, also with Full access, so don't say one is done until its result shows it.\n", held.join(", ")));
        if list.iter().any(|ask| matches!(ask, Ask::Send | Ask::Delete | Ask::Browser | Ask::Apps | Ask::Files | Ask::Commands)) {
            out.push_str("Before you can click or type on the computer, the user has to allow it: ask them to start a message with \"Use my computer to\".\n");
        }
    }
    let wishes = assistant.policy.as_ref().map(|policy| policy.preferences.as_slice()).unwrap_or_default();
    if !wishes.is_empty() {
        out.push_str("The user's wishes (try to follow; not a lock):\n");
        for wish in wishes { out.push_str(&format!("- {}\n", wish.text.replace('\n', " "))); }
    }
    if !out.is_empty() { out.push('\n'); }
    out
}

/// What the older rules, modes and grants asked about, on top of the defaults.
fn carried_over(assistant: &PersonalAssistant) -> Vec<Ask> {
    use Ask::*;
    let of_class = |class: ToolClass| -> &'static [Ask] {
        match class {
            ToolClass::Read => &[Reading],
            ToolClass::Write => &[Commands, Files, Apps, Delete, Tidy, Work, Approve, Deck],
            ToolClass::Send => &[Send, Work, Browser],
            // Not an exception: a saved daily limit is enforced where models are called.
            ToolClass::Spend => &[],
        }
    };
    let of_capability = |capability: Capability| -> &'static [Ask] {
        match capability {
            Capability::ConversationRead | Capability::StatusRead | Capability::Spend => &[],
            Capability::FileRead => &[Reading],
            Capability::ThreadCreate | Capability::ParticipantAdd | Capability::ParticipantRemove | Capability::AgentAssign
            | Capability::AgentMessage | Capability::WorkPause | Capability::WorkResume => &[Work],
            Capability::ThreadOrganize | Capability::ThreadArchive | Capability::ThreadTrash => &[Tidy],
            Capability::ThreadDelete => &[Delete],
            Capability::FileEdit => &[Files],
            Capability::CommandRun => &[Commands],
            Capability::BrowserUse => &[Browser],
            Capability::ComputerUse => &[Apps],
            Capability::Publish => &[Send],
            Capability::ApprovalDelegate => &[Approve],
        }
    };
    let mut out = DEFAULT_ASKS.to_vec();
    let mut add = |asks: &[Ask]| for ask in asks { if !out.contains(ask) { out.push(*ask); } };
    let strict = |mode: ActionMode| matches!(mode, ActionMode::Ask | ActionMode::HandOff);
    for rule in assistant.rules.iter().filter(|rule| strict(rule.mode)) { add(of_class(rule.class)); }
    // "Ask" for changing and sending is the untouched default, not a choice.
    if strict(assistant.modes.read) { add(of_class(ToolClass::Read)); }
    if assistant.modes.write == ActionMode::HandOff { add(of_class(ToolClass::Write)); }
    if assistant.modes.send == ActionMode::HandOff { add(of_class(ToolClass::Send)); }
    for grant in assistant.permissions.grants.iter().filter(|grant| grant.revoked || grant.mode == GrantMode::Ask) { add(of_capability(grant.capability)); }
    // App management had its own setting, which the one access level replaced.
    if assistant.admin_trust == crate::personal_admin::AdminTrustTier::ReadOnly { add(MANAGING_DECK); }
    out
}

/// What app management on Read only kept Alfred from changing.
const MANAGING_DECK: &[Ask] = &[Ask::Deck, Ask::Tidy];

/// An older app can still set app management to Read only. Hold the same things.
pub(crate) fn hold_deck(assistant: &mut PersonalAssistant, at: u64) -> Result<(), String> {
    let mut always_ask = list(assistant);
    for ask in MANAGING_DECK { if !always_ask.contains(ask) { always_ask.push(*ask); } }
    apply(assistant, PolicyPatch { always_ask: Some(always_ask), ..PolicyPatch::default() }, at)
}

/// An older rule's words as they show among the preferences.
fn rule_words(text: &str) -> String { text.trim().chars().take(MAX_PREFERENCE_CHARS).collect() }

/// A rule added in an older app shows among the preferences, so it can be removed there.
pub(crate) fn rule_added(assistant: &mut PersonalAssistant, text: &str, at: u64) {
    let text = rule_words(text);
    let id = assistant.next_rule_id();
    let Some(policy) = assistant.policy.as_mut() else { return };
    if text.is_empty() || policy.preferences.len() >= MAX_PREFERENCES || policy.preferences.iter().any(|kept| kept.text == text) { return; }
    policy.preferences.push(Preference { id, text, created_at: at });
}

/// A rule removed in an older app takes its copy among the preferences with it.
pub(crate) fn rule_removed(assistant: &mut PersonalAssistant, text: &str) {
    let text = rule_words(text);
    if assistant.rules.iter().any(|rule| rule_words(&rule.text) == text) { return; }
    if let Some(policy) = assistant.policy.as_mut() { policy.preferences.retain(|kept| kept.text != text); }
}

/// Fold the older permission systems into `Policy` once. Never loosens anything.
pub fn migrate(assistant: &mut PersonalAssistant, _at: u64) {
    if assistant.policy.is_some() { return; }
    super::projects::keep_limits(assistant);
    let mut policy = Policy { always_ask: carried_over(assistant), ..Policy::default() };
    let rules: Vec<(String, u64)> = assistant.rules.iter()
        .map(|rule| (rule_words(&rule.text), rule.created_at))
        .collect();
    for (text, created_at) in rules {
        if text.is_empty() || policy.preferences.len() >= MAX_PREFERENCES || policy.preferences.iter().any(|kept| kept.text == text) { continue; }
        policy.preferences.push(Preference { id: assistant.next_rule_id(), text, created_at });
    }
    assistant.policy = Some(policy);
}

pub fn apply(assistant: &mut PersonalAssistant, patch: PolicyPatch, at: u64) -> Result<(), String> {
    if let Some(brief) = &patch.brief {
        let time = brief.at.split_once(':').is_some_and(|(h, m)| {
            let two = |part: &str, limit: u32| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u32>().is_ok_and(|n| n < limit);
            two(h, 24) && two(m, 60)
        });
        if !time { return Err("Give the brief a time like 08:00.".into()); }
    }
    let texts = match patch.preferences {
        Some(preferences) => {
            let mut texts: Vec<String> = Vec::new();
            for text in preferences.iter().map(|text| text.trim()).filter(|text| !text.is_empty()) {
                if text.chars().count() > MAX_PREFERENCE_CHARS { return Err(format!("Keep each preference to {MAX_PREFERENCE_CHARS} characters or less.")); }
                if !texts.iter().any(|kept| kept == text) { texts.push(text.to_owned()); }
            }
            if texts.len() > MAX_PREFERENCES { return Err(format!("You can keep up to {MAX_PREFERENCES} preferences.")); }
            Some(texts)
        }
        None => None,
    };
    migrate(assistant, at);
    let mut policy = assistant.policy.clone().unwrap_or_default();
    if let Some(asks) = patch.always_ask {
        policy.always_ask = Vec::new();
        for ask in asks { if !policy.always_ask.contains(&ask) { policy.always_ask.push(ask); } }
    }
    if let Some(texts) = texts {
        // A preference that came from an older rule was still enforced as one.
        let dropped: Vec<String> = policy.preferences.iter().map(|kept| kept.text.clone()).filter(|text| !texts.contains(text)).collect();
        assistant.rules.retain(|rule| !dropped.contains(&rule_words(&rule.text)));
        policy.preferences = texts.into_iter().map(|text| {
            policy.preferences.iter().find(|kept| kept.text == text).cloned()
                .unwrap_or_else(|| Preference { id: assistant.next_rule_id(), text, created_at: at })
        }).collect();
    }
    if let Some(attention) = patch.attention { policy.attention = attention; }
    if let Some(urgent) = patch.urgent_through_quiet { policy.urgent_through_quiet = urgent; }
    if let Some(brief) = patch.brief { policy.brief = brief; }
    if assistant.policy.as_ref().is_some_and(|old| old.always_ask != policy.always_ask) {
        // One-time decisions are bound to this revision, including computer replies.
        assistant.permissions.revision = assistant.permissions.revision.checked_add(1)
            .ok_or("Permission revision exhausted.")?;
        crate::personal::permissions::refresh_held_computer_replies(assistant);
    }
    assistant.policy = Some(policy);
    Ok(())
}
