//! The user's direct controls for a personal assistant: identity and
//! style, rules, budget, privacy, memory, notices, push devices, linked
//! machines, connected apps and the browser's Take over. Each one is a
//! client command from a Full-access device, never something text can do.

use serde::{Deserialize, Serialize};

use crate::personal::{
    now, ActionMode, ActionModes, Budget, Fact, FactKind, FactSource, Look, MachineLink, PersonalAssistant, Privacy, PushDevice,
    QuietHours, StandingRule, ToolClass, MAX_FACTS,
};
use crate::personal_worker::{browser, connectors};

fn validated_push_topic(topic: Option<&str>) -> Result<Option<String>, String> {
    match topic.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) if matches!(t, "dev.apexdeck.phone" | "dev.apexdeck.phone.nightly") => Ok(Some(t.to_owned())),
        Some(_) => Err("That isn't a recognized Apple push topic.".into()),
        None => Ok(None),
    }
}

/// Privacy patch for settings updates. Omitting `pushPreviews` preserves the
/// saved value so older clients don't accidentally clear it.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyPatch {
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub allowed_endpoints: Vec<String>,
    #[serde(default, deserialize_with = "some")]
    pub push_previews: Option<bool>,
}

/// Only what's given changes.
#[derive(schemars::JsonSchema, Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub name: Option<String>,
    pub style: Option<String>,
    pub look: Option<Look>,
    pub timezone: Option<String>,
    pub utc_offset_minutes: Option<i32>,
    /// `null` turns quiet hours off.
    #[serde(default, deserialize_with = "some")]
    pub quiet_hours: Option<Option<QuietHours>>,
    pub modes: Option<ActionModes>,
    pub budget: Option<Budget>,
    pub privacy: Option<PrivacyPatch>,
    pub context_budget_chars: Option<u64>,
    pub policy: Option<crate::alfred::policy::PolicyPatch>,
}

fn some<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn hhmm(text: &str) -> bool {
    text.split_once(':').is_some_and(|(h, m)| h.len() <= 2 && m.len() == 2 && h.parse::<u32>().is_ok_and(|h| h < 24) && m.parse::<u32>().is_ok_and(|m| m < 60))
}

/// What a settings command answers: the assistant as it is now.
#[derive(schemars::JsonSchema, Serialize)]
pub struct Changed {
    #[serde(serialize_with="serialize_assistant_view")]
    pub assistant: PersonalAssistant,
}

fn serialize_assistant_view<S: serde::Serializer>(assistant: &PersonalAssistant, serializer: S) -> Result<S::Ok,S::Error> {
    crate::personal::PersonalAssistantView::from(assistant).serialize(serializer)
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RemoteProjectTools {
    #[default]
    Ask,
    Full,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowedRemoteProject {
    pub workspace_id: String,
    pub cwd: String,
    pub tools: RemoteProjectTools,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MachineAllow {
    /// This machine's id, to link it on the assistant's host.
    #[serde(default)]
    pub host_id: String,
    pub assistant_id: String,
    /// The machine the assistant lives on.
    pub assistant_host_id: String,
    pub folder: String,
    /// Random link identifier minted by this machine when linked for threads.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub link_id: String,
    /// Alfred's host endpoint id, used by this machine's daemon carrier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alfred_endpoint_id: Option<String>,
    /// Direct address hints for reaching Alfred's host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alfred_addrs: Vec<String>,
    /// Projects on this machine that this assistant may start threads in.
    /// Empty for legacy single-command allows, granting no right to start threads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<AllowedRemoteProject>,
}

impl MachineAllow {
    pub fn has_thread_link(&self) -> bool {
        !self.link_id.is_empty()
            || self.alfred_endpoint_id.is_some()
            || !self.alfred_addrs.is_empty()
            || !self.projects.is_empty()
    }
}

fn read_linux_trust_epoch(data_dir: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(data_dir.join("host-trust.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if value["trusted"].as_bool() != Some(true) {
        return None;
    }
    value["epoch"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn clean_alfred_addrs(addrs: Vec<String>) -> Result<Vec<String>, String> {
    if addrs.len() > 32 {
        return Err("Too many Alfred addresses.".into());
    }
    let mut cleaned = Vec::with_capacity(addrs.len());
    for addr in addrs {
        let trimmed = addr.trim();
        if trimmed.is_empty() || trimmed.len() > 256 || trimmed.chars().any(char::is_control) {
            return Err("Invalid Alfred address.".into());
        }
        if !cleaned.iter().any(|existing| existing == trimmed) {
            cleaned.push(trimmed.to_owned());
        }
    }
    Ok(cleaned)
}

pub(crate) fn expand_local_folder(folder: &str) -> Result<String, String> {
    let folder = match folder.trim().strip_prefix("~/") {
        Some(rest) => {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .ok_or("This machine has no home folder set.")?;
            std::path::PathBuf::from(home).join(rest)
        }
        None => std::path::PathBuf::from(folder.trim()),
    };
    if !folder.is_absolute() {
        return Err("The folder must be a full path on this machine.".into());
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("Could not make the folder: {e}"))?;
    Ok(folder
        .canonicalize()
        .map_err(|e| format!("Could not open the folder: {e}"))?
        .to_string_lossy()
        .into_owned())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MachineAllows {
    pub allows: Vec<MachineAllow>,
}

pub(crate) fn validate_settings(settings: &Settings) -> Result<(), String> {
    if let Some(name) = &settings.name {
        if name.trim().is_empty() || name.trim().len() > 64 { return Err("Give the assistant a name of up to 64 characters.".into()); }
    }
    if settings.style.as_ref().is_some_and(|s| s.len() > 2_000) { return Err("That style is too long.".into()); }
    if let Some(Some(quiet)) = &settings.quiet_hours {
        if !hhmm(&quiet.start) || !hhmm(&quiet.end) { return Err("Quiet hours need times like 22:00.".into()); }
    }
    if settings.utc_offset_minutes.is_some_and(|m| !(-14 * 60..=14 * 60).contains(&m)) { return Err("That time zone offset isn't real.".into()); }
    if let Some(modes) = &settings.modes {
        // Spending without asking needs a budget to stay inside.
        let budget = settings.budget.as_ref().map(|b| b.daily_limit_micros);
        if modes.spend == ActionMode::Auto && budget.flatten().is_none() && budget.is_some() {
            return Err("Spending can only run without asking when there's a daily limit.".into());
        }
    }
    if let Some(privacy) = &settings.privacy {
        if privacy.allowed_endpoints.len() > 20 || privacy.allowed_endpoints.iter().any(|e| e.len() > 200) { return Err("That endpoint list is too long.".into()); }
    }
    Ok(())
}


pub(crate) fn apply_settings(assistant: &mut PersonalAssistant, settings: Settings) -> Result<(), String> {
    let zone = (assistant.timezone.clone(), assistant.utc_offset_minutes);

    if let Some(name) = settings.name { assistant.name = name.trim().to_owned(); }
    if let Some(style) = settings.style { assistant.style = style.trim().to_owned(); }
    if let Some(look) = settings.look { assistant.look = Some(look); }
    if let Some(zone) = settings.timezone { assistant.timezone = zone.trim().chars().take(64).collect(); }
    if let Some(offset) = settings.utc_offset_minutes { assistant.utc_offset_minutes = offset; }
    if zone != (assistant.timezone.clone(), assistant.utc_offset_minutes) { crate::personal_worker::retime_schedules(assistant, now()); }
    if let Some(quiet) = settings.quiet_hours { assistant.quiet_hours = quiet; }
    if let Some(budget) = settings.budget { assistant.budget = budget; }
    if let Some(modes) = settings.modes {
        if modes.spend == ActionMode::Auto && assistant.budget.daily_limit_micros.is_none() {
            return Err("Spending can only run without asking when there's a daily limit.".into());
        }
        assistant.modes = modes;
    }
    if let Some(privacy) = settings.privacy {
        assistant.privacy = Privacy {
            local_only: privacy.local_only,
            allowed_endpoints: privacy.allowed_endpoints.into_iter().map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).collect(),
            push_previews: privacy.push_previews.unwrap_or(assistant.privacy.push_previews),
        };
    }
    if let Some(patch) = settings.policy { crate::alfred::policy::apply(assistant, patch, now())?; }
    if let Some(chars) = settings.context_budget_chars { assistant.context_budget_chars = chars.clamp(4_000, 400_000); }
    Ok(())
}


impl crate::Host {
    fn changed(&self, id: &str, change: impl FnOnce(&mut PersonalAssistant) -> Result<(), String>) -> Result<Changed, String> {
        self.change_assistant(id, change)?;
        Ok(Changed { assistant: self.personal_get(id)? })
    }

    pub fn personal_configure(&self, id: &str, settings: Settings) -> Result<Changed, String> {
        validate_settings(&settings)?;
        self.changed(id, |assistant| {
            if let Some(look) = &settings.look {
                let saved = assistant.look.as_ref().and_then(|look|look.image.as_ref());
                if look.image.as_ref().is_some_and(|image|Some(image)!=saved)
                    || (look.kind==Some(crate::personal_workspace::AvatarKind::Image) && saved.is_none()) {
                    return Err("New image selection requires the owner-checked avatar asset service.".into());
                }
            }
            apply_settings(assistant, settings)
        }).inspect(|changed| self.withdraw_unknown_costs(&changed.assistant)).inspect(|_| self.computer.revoke(Some(&crate::personal_worker::computer_thread(id)), None))
    }

    pub fn personal_conversation_new(&self, id: &str) -> Result<Changed, String> {
        self.changed(id, |assistant| {
            assistant.conversation_from = now();
            // New-conversation clears unresolved routing drafts without deleting task history.
            assistant.pending_handoffs.clear();
            Ok(())
        })
            .inspect(|_| self.computer.revoke(Some(&crate::personal_worker::computer_thread(id)), None))
    }

    /// A standing rule only ever makes the assistant more careful.
    pub fn personal_rule_add(&self, id: &str, text: &str, class: ToolClass, mode: ActionMode) -> Result<Changed, String> {
        let text = text.trim();
        if text.is_empty() || text.len() > 300 { return Err("Describe the rule in up to 300 characters.".into()); }
        if !matches!(mode, ActionMode::Ask | ActionMode::HandOff) { return Err("A rule can only make the assistant ask first or hand things to you.".into()); }
        self.changed(id, |assistant| {
            if assistant.rules.len() >= 50 { return Err("That's the most rules an assistant can have.".into()); }
            let rule_id = assistant.next_rule_id();
            assistant.rules.push(StandingRule { id: rule_id, text: text.to_owned(), class, mode, created_at: now() });
            crate::alfred::policy::rule_added(assistant, text, now());
            Ok(())
        }).inspect(|_| self.computer.revoke(Some(&crate::personal_worker::computer_thread(id)), None))
    }

    pub fn personal_rule_remove(&self, id: &str, rule_id: &str) -> Result<Changed, String> {
        self.changed(id, |assistant| {
            let at = assistant.rules.iter().position(|r| r.id == rule_id).ok_or("That rule doesn't exist.")?;
            let removed = assistant.rules.remove(at);
            crate::alfred::policy::rule_removed(assistant, &removed.text);
            Ok(())
        })
    }

    fn memory_changed(&self, id: &str, expected_revision: Option<u64>, change: impl FnOnce(&mut PersonalAssistant) -> Result<(), String>) -> Result<Changed, String> {
        self.change_personal(|assistants| {
            let assistant = assistants.iter_mut().find(|a| a.id == id).ok_or("That assistant doesn't exist on this machine.")?;
            if expected_revision.is_some_and(|version| version != assistant.revision) {
                return Err("This assistant changed. Refresh memory before saving again.".into());
            }
            let before = assistant.clone();
            change(assistant)?;
            if *assistant != before { assistant.revision += 1; }
            Ok(Changed { assistant: assistant.clone() })
        })
    }

    /// Something the user tells it to remember, so it's explicit.
    pub fn personal_memory_add(&self, id: &str, text: &str) -> Result<Changed, String> {
        self.personal_memory_add_at_revision(id, text, None)
    }

    pub fn personal_memory_add_at_revision(&self, id: &str, text: &str, expected_revision: Option<u64>) -> Result<Changed, String> {
        let text = text.trim();
        if text.is_empty() || text.len() > 500 { return Err("Say what to remember in up to 500 characters.".into()); }
        self.memory_changed(id, expected_revision, |assistant| {
            let at = now();
            if assistant.facts.iter().filter(|f| f.current(at)).count() >= MAX_FACTS { return Err("Memory is full; forget something first.".into()); }
            let fact_id = assistant.next_fact_id();
            assistant.facts.push(Fact { id: fact_id, text: text.to_owned(), kind: FactKind::Fact, explicit: true, confidence: 100, source: FactSource::default(), created_at: at, expires_at: None, superseded_by: None, deleted_at: None, legacy: None });
            Ok(())
        })
    }

    /// A correction is a new fact; the old one stays as history, superseded.
    pub fn personal_memory_correct(&self, id: &str, fact_id: &str, text: &str) -> Result<Changed, String> {
        self.personal_memory_correct_at_revision(id, fact_id, text, None)
    }

    pub fn personal_memory_correct_at_revision(&self, id: &str, fact_id: &str, text: &str, expected_revision: Option<u64>) -> Result<Changed, String> {
        let text = text.trim();
        if text.is_empty() || text.len() > 500 { return Err("Say what it should remember in up to 500 characters.".into()); }
        self.memory_changed(id, expected_revision, |assistant| {
            let at = now();
            let new_id = assistant.next_fact_id();
            let old = assistant.facts.iter_mut().find(|f| f.id == fact_id && f.current(at)).ok_or("That memory isn't current any more.")?;
            old.superseded_by = Some(new_id.clone());
            let kind = old.kind;
            assistant.facts.push(Fact { id: new_id, text: text.to_owned(), kind, explicit: true, confidence: 100, source: FactSource::default(), created_at: at, expires_at: None, superseded_by: None, deleted_at: None, legacy: None });
            Ok(())
        })
    }

    /// Forgetting removes the words, and every older version of them.
    pub fn personal_memory_forget(&self, id: &str, fact_id: &str) -> Result<Changed, String> {
        self.personal_memory_forget_at_revision(id, fact_id, None)
    }

    pub fn personal_memory_forget_at_revision(&self, id: &str, fact_id: &str, expected_revision: Option<u64>) -> Result<Changed, String> {
        self.memory_changed(id, expected_revision, |assistant| {
            let at = now();
            let chain = crate::memory_lifecycle::correction_chain(fact_id,
                assistant.facts.iter().map(|f| (f.id.as_str(), f.superseded_by.as_deref())));
            let mut found = false;
            for fact in assistant.facts.iter_mut().filter(|f| chain.contains(&f.id)) {
                found = true;
                fact.deleted_at = Some(at);
                fact.text.clear();
            }
            if !found { return Err("That memory doesn't exist.".into()); }
            Ok(())
        })
    }

    pub fn personal_notices_seen(&self, id: &str, up_to: u64) -> Result<Changed, String> {
        self.changed(id, |assistant| {
            let at = now();
            for notice in assistant.notices.iter_mut().filter(|n| n.delivered_at.is_some() && n.seen_at.is_none() && n.at <= up_to) {
                notice.seen_at = Some(at);
            }
            Ok(())
        })
    }

    pub fn personal_push_register(&self, id: &str, token: &str, topic: Option<&str>, receipt: Option<&str>) -> Result<Changed, String> {
        let token = token.trim();
        if token.len() < 32 || token.len() > 200 || !token.chars().all(|c| c.is_ascii_hexdigit()) { return Err("That isn't an Apple push token.".into()); }
        let token_lower = token.to_ascii_lowercase();
        let topic = validated_push_topic(topic)?;
        let validated_receipt = match receipt.map(str::trim).filter(|r| !r.is_empty()) {
            Some(raw) => {
                let (_, host_key) = crate::personal_worker::push::load_or_create_host_key(self.data_dir())?;
                Some(crate::personal_worker::push::validate_gateway_receipt(
                    raw,
                    &host_key,
                    &token_lower,
                    topic.as_deref(),
                    now() / 1000,
                )?)
            }
            None => None,
        };
        self.changed(id, |assistant| {
            if let Some(existing) = assistant.push_devices.iter_mut().find(|d| d.token.eq_ignore_ascii_case(&token_lower)) {
                existing.token = token_lower.clone();
                if let Some((raw_receipt, resolved_topic, expires_at)) = validated_receipt {
                    existing.topic = Some(resolved_topic);
                    existing.receipt = Some(raw_receipt);
                    existing.receipt_expires_at = Some(expires_at);
                } else if let Some(new_topic) = topic {
                    if existing.topic.as_deref() != Some(new_topic.as_str()) {
                        existing.receipt = None;
                        existing.receipt_expires_at = None;
                    }
                    existing.topic = Some(new_topic);
                }
            } else {
                let (stored_topic, stored_receipt, stored_exp) = match validated_receipt {
                    Some((raw_receipt, resolved_topic, expires_at)) => (Some(resolved_topic), Some(raw_receipt), Some(expires_at)),
                    None => (topic, None, None),
                };
                assistant.push_devices.push(PushDevice {
                    token: token_lower,
                    added_at: now(),
                    topic: stored_topic,
                    receipt: stored_receipt,
                    receipt_expires_at: stored_exp,
                });
                if assistant.push_devices.len() > 10 { assistant.push_devices.remove(0); }
            }
            Ok(())
        })
    }

    /// Let the assistant use another machine, in one folder there, only
    /// while that machine is connected.
    pub fn personal_machine_link(&self, id: &str, host_id: &str, name: &str, folder: &str) -> Result<Changed, String> {
        self.personal_machine_link_with(id, host_id, name, folder, None, None, None)
    }

    pub fn personal_machine_link_with(
        &self,
        id: &str,
        host_id: &str,
        name: &str,
        folder: &str,
        link_id: Option<&str>,
        carrier_id: Option<&str>,
        os: Option<&str>,
    ) -> Result<Changed, String> {
        let (host_id, name, folder) = (host_id.trim(), name.trim(), folder.trim());
        if host_id.is_empty()
            || !crate::personal_remote::bounded_id(host_id)
            || name.is_empty()
            || name.len() > 64
            || name.chars().any(char::is_control)
            || !crate::personal_remote::is_valid_remote_absolute_path(folder)
        {
            return Err("Linking a machine needs its id, a name and a full folder path.".into());
        }
        let link_id = match link_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => {
                if !crate::personal_remote::is_valid_link_id(value) {
                    return Err("That machine link id is invalid.".into());
                }
                Some(value.to_owned())
            }
            None => None,
        };
        let carrier_id = match carrier_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => {
                if !crate::personal_remote::is_valid_endpoint_id(value) {
                    return Err("That machine carrier id is invalid.".into());
                }
                if link_id.is_none() {
                    return Err("A machine carrier id requires a link id.".into());
                }
                self.check_carrier_not_device(value)?;
                Some(value.to_owned())
            }
            None => None,
        };
        let os = match os.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()) {
            Some(value) if matches!(value.as_str(), "macos" | "windows" | "linux") => Some(value),
            Some(_) => return Err("Machine OS must be macos, windows, or linux.".into()),
            None => None,
        };
        let confined_epoch = link_id
            .as_ref()
            .and_then(|_| read_linux_trust_epoch(self.data_dir()));
        let threads_capable = link_id.is_some() && carrier_id.is_some();
        let (updated, revoked_old) = {
            let mut lock_state = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cid) = carrier_id.as_deref() {
                self.check_carrier_not_device(cid)?;
            }
            let mut replaced: Vec<(String, Option<String>)> = Vec::new();
            let updated = self.change_personal(|assistants| {
                // Ensure carrier_id and link_id are never shared across two different links.
                if let Some(cid) = carrier_id.as_deref() {
                    if assistants.iter().any(|a| {
                        a.machines.iter().any(|m| {
                            !(a.id == id && m.host_id == host_id)
                                && m.carrier_id.as_deref() == Some(cid)
                        })
                    }) {
                        return Err("That machine carrier key is already linked elsewhere.".into());
                    }
                }
                if let Some(lid) = link_id.as_deref() {
                    if assistants.iter().any(|a| {
                        a.machines.iter().any(|m| {
                            !(a.id == id && m.host_id == host_id)
                                && m.link_id.as_deref() == Some(lid)
                        })
                    }) {
                        return Err("That machine link id is already in use.".into());
                    }
                }
                let assistant = assistants
                    .iter_mut()
                    .find(|a| a.id == id)
                    .ok_or("That assistant doesn't exist on this machine.")?;
                if assistant.archived_at.is_some() {
                    return Err("This assistant is archived. Restore it before changing linked machines.".into());
                }
                if host_id == assistant.host_id {
                    return Err("The assistant already lives on this machine.".into());
                }
                let before = assistant.clone();
                for old in assistant.machines.iter().filter(|m| m.host_id == host_id) {
                    if let Some(old_lid) = old.link_id.as_ref() {
                        // Jobs waiting under a link belong to the key that link was made with.
                        if link_id.as_deref() == Some(old_lid.as_str())
                            && old.carrier_id.is_some()
                            && old.carrier_id != carrier_id
                        {
                            return Err("That link was made with another key. Link the machine again to get a new one.".into());
                        }
                        if link_id.as_deref() != Some(old_lid.as_str())
                            || old.carrier_id != carrier_id
                            || old.confined_epoch != confined_epoch
                        {
                            replaced.push((old_lid.clone(), old.carrier_id.clone()));
                        }
                    }
                }
                crate::personal_remote::settle_remote_jobs_for_unlinked_host(
                    assistant,
                    host_id,
                    // A link made again starts clean, even under the same id.
                    link_id.as_deref().filter(|_| replaced.is_empty()),
                    now(),
                );
                // The same link sent twice keeps what that machine told: it sends its projects
                // again only when they change.
                let same = assistant
                    .machines
                    .iter()
                    .find(|m| m.host_id == host_id && m.link_id.is_some() && m.link_id == link_id && replaced.is_empty())
                    .cloned();
                assistant.machines.retain(|m| m.host_id != host_id);
                assistant.machines.push(MachineLink {
                    host_id: host_id.to_owned(),
                    name: name.to_owned(),
                    folder: folder.to_owned(),
                    last_seen: same.as_ref().and_then(|m| m.last_seen),
                    link_id,
                    carrier_id,
                    os,
                    confined_epoch,
                    projects: same.map(|m| m.projects).unwrap_or_default(),
                    threads_capable,
                });
                if *assistant != before {
                    assistant.revision += 1;
                }
                Ok(assistant.clone())
            })?;
            for (old_lid, _) in &replaced {
                lock_state.active_generations.remove(old_lid);
                lock_state.last_seen_saved.remove(old_lid);
            }
            if !replaced.is_empty() {
                let mut seen = self.personal_remote.last_seen.lock().unwrap_or_else(|p| p.into_inner());
                for (old_lid, _) in &replaced {
                    seen.remove(old_lid);
                }
            }
            (updated, replaced)
        };
        for (old_lid, old_cid) in revoked_old {
            self.notify_machine_change(crate::personal_remote::MachineChange::LinkRevoked {
                link_id: old_lid,
                carrier_id: old_cid,
            });
        }
        Ok(Changed { assistant: updated })
    }

    pub fn personal_machine_unlink(&self, id: &str, host_id: &str) -> Result<Changed, String> {
        self.personal_machine_unlink_link(id, host_id, None)
    }

    /// With `link_id`, only that link is removed: undoing a failed link never takes a newer one with it.
    pub fn personal_machine_unlink_link(&self, id: &str, host_id: &str, link_id: Option<&str>) -> Result<Changed, String> {
        let removed_links = {
            let mut lock_state = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut removed: Vec<(String, Option<String>)> = Vec::new();
            self.change_assistant(id, |assistant| {
                let before = assistant.machines.len();
                if link_id.is_some_and(|only| !assistant.machines.iter().any(|m| m.host_id == host_id && m.link_id.as_deref() == Some(only))) {
                    return Err("That link was already replaced or removed.".into());
                }
                for m in assistant.machines.iter().filter(|m| m.host_id == host_id) {
                    if let Some(lid) = m.link_id.as_ref() {
                        removed.push((lid.clone(), m.carrier_id.clone()));
                    }
                }
                assistant.machines.retain(|m| m.host_id != host_id);
                if before == assistant.machines.len() { return Err("That machine isn't linked.".into()); }
                crate::personal_remote::settle_remote_jobs_for_unlinked_host(assistant, host_id, None, now());
                Ok(())
            })?;
            for (lid, _) in &removed {
                lock_state.active_generations.remove(lid);
                lock_state.last_seen_saved.remove(lid);
            }
            if !removed.is_empty() {
                let mut seen = self.personal_remote.last_seen.lock().unwrap_or_else(|p| p.into_inner());
                for (lid, _) in &removed {
                    seen.remove(lid);
                }
            }
            removed
        };
        for (lid, cid) in removed_links {
            self.notify_machine_change(crate::personal_remote::MachineChange::LinkRevoked {
                link_id: lid,
                carrier_id: cid,
            });
        }
        Ok(Changed { assistant: self.personal_get(id)? })
    }

    fn machine_allows(&self) -> Result<MachineAllows, String> {
        Ok(self.store().personal_machine()?.unwrap_or_default())
    }

    /// On this machine: let a remote assistant run commands here, in one
    /// folder. The remote host's approval is necessary but not enough.
    pub fn personal_machine_allow(&self, assistant_id: &str, assistant_host_id: &str, folder: &str) -> Result<MachineAllow, String> {
        self.personal_machine_allow_with_link(assistant_id, assistant_host_id, folder, None, None, Vec::new())
    }

    /// Local protected call: save either a legacy single-command allow (when no
    /// thread-link fields are provided) or a thread-capable link (activating a
    /// per-link key and starting with an empty project list).
    pub fn personal_machine_allow_with_link(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
        folder: &str,
        link_id: Option<&str>,
        alfred_endpoint_id: Option<&str>,
        alfred_addrs: Vec<String>,
    ) -> Result<MachineAllow, String> {
        let assistant_id = assistant_id.trim();
        let assistant_host_id = assistant_host_id.trim();
        if !crate::personal_remote::bounded_id(assistant_id)
            || !crate::personal_remote::bounded_id(assistant_host_id)
        {
            return Err("Allowing an assistant needs its id and host id.".into());
        }
        let local_host_id = self.local_host_id()?;
        let folder = expand_local_folder(folder)?;
        let link_id = link_id.map(str::trim).filter(|s| !s.is_empty());
        let alfred_endpoint_id = alfred_endpoint_id.map(str::trim).filter(|s| !s.is_empty());
        let has_link_fields = link_id.is_some() || alfred_endpoint_id.is_some() || !alfred_addrs.is_empty();
        let allow = {
            let mut lock_state = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(id) = link_id {
                if self.store().revoked_links()?.contains(id) {
                    return Err("That link was turned off on this machine. Link it again to get a new one.".into());
                }
            }
            let (final_link_id, final_endpoint, final_addrs) = if has_link_fields {
                let endpoint = alfred_endpoint_id
                    .filter(|id| crate::personal_remote::is_valid_endpoint_id(id))
                    .ok_or("Linking for threads requires Alfred's valid endpoint id.")?
                    .to_owned();
                let addrs = clean_alfred_addrs(alfred_addrs)?;
                let activated = self.activate_link_key_locked(assistant_id, assistant_host_id, link_id)?;
                (activated, Some(endpoint), addrs)
            } else {
                self.remove_link_keys_locked(assistant_id, assistant_host_id)?;
                (String::new(), None, Vec::new())
            };
            let mut allows = self.machine_allows()?;
            // Sent twice, the same link stays as it is, with its projects.
            let same_link = allows.allows.iter().find(|a| {
                !a.link_id.is_empty() && a.link_id == final_link_id && a.assistant_id == assistant_id && a.assistant_host_id == assistant_host_id
            });
            if same_link.is_some_and(|a| a.folder != folder || a.alfred_endpoint_id != final_endpoint) {
                return Err("That link is already on with other settings. Turn it off on this machine, then link it again.".into());
            }
            let projects = same_link.map(|a| a.projects.clone()).unwrap_or_default();
            let allow = MachineAllow {
                host_id: local_host_id,
                assistant_id: assistant_id.into(),
                assistant_host_id: assistant_host_id.into(),
                folder,
                link_id: final_link_id,
                alfred_endpoint_id: final_endpoint,
                alfred_addrs: final_addrs,
                projects,
            };
            let ended: Vec<String> = allows
                .allows
                .iter()
                .filter(|a| a.assistant_id == allow.assistant_id && a.assistant_host_id == allow.assistant_host_id)
                .filter(|a| !a.link_id.is_empty() && a.link_id != allow.link_id)
                .map(|a| a.link_id.clone())
                .collect();
            self.store().revoke_links(&ended)?;
            for old in allows.allows.iter().filter(|a| a.assistant_id == allow.assistant_id && a.assistant_host_id == allow.assistant_host_id) {
                if !old.link_id.is_empty() && old.link_id != allow.link_id {
                    lock_state.projects_cache.remove(&old.link_id);
                    lock_state.report_last_sent_seq.retain(|(k, _), _| k != &old.link_id);
                }
            }
            allows.allows.retain(|a| !(a.assistant_id == allow.assistant_id && a.assistant_host_id == allow.assistant_host_id));
            allows.allows.push(allow.clone());
            self.store().save_personal_machine(&allows)?;
            self.bump_allow_version();
            allow
        };
        self.notify_machine_change(crate::personal_remote::MachineChange::LocalAllowChanged);
        Ok(allow)
    }

    /// Paired-device path for `personal_machine_allow`: keeps ONLY the legacy
    /// single-command folder setting. Never lets another device add, keep alive
    /// or widen projects or a thread link on this machine.
    pub(crate) fn personal_machine_allow_from_device(
        &self,
        assistant_id: &str,
        assistant_host_id: &str,
        folder: &str,
        link_id: Option<&str>,
        alfred_endpoint_id: Option<&str>,
        alfred_addrs: &[String],
    ) -> Result<MachineAllow, String> {
        if link_id.is_some_and(|s| !s.trim().is_empty())
            || alfred_endpoint_id.is_some_and(|s| !s.trim().is_empty())
            || !alfred_addrs.is_empty()
        {
            return Err("Another device cannot add or change a thread link on this machine.".into());
        }
        let assistant_id = assistant_id.trim();
        let assistant_host_id = assistant_host_id.trim();
        if !crate::personal_remote::bounded_id(assistant_id)
            || !crate::personal_remote::bounded_id(assistant_host_id)
        {
            return Err("Allowing an assistant needs its id and host id.".into());
        }
        let local_host_id = self.local_host_id()?;
        let folder = expand_local_folder(folder)?;
        let _guard = self.personal_remote.machine_lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut allows = self.machine_allows()?;
        if allows.allows.iter().any(|a| {
            a.assistant_id == assistant_id
                && a.assistant_host_id == assistant_host_id
                && a.has_thread_link()
        }) {
            return Err(
                "A paired device cannot modify or keep alive an existing thread link or project permission on this machine."
                    .into(),
            );
        }
        let ledger = self.store().personal_link_keys()?.unwrap_or_default();
        if ledger.keys.iter().any(|k| {
            k.active && k.assistant_id == assistant_id && k.assistant_host_id == assistant_host_id
        }) {
            return Err(
                "A paired device cannot modify an assistant with an active thread link key on this machine."
                    .into(),
            );
        }
        let allow = MachineAllow {
            host_id: local_host_id,
            assistant_id: assistant_id.into(),
            assistant_host_id: assistant_host_id.into(),
            folder,
            link_id: String::new(),
            alfred_endpoint_id: None,
            alfred_addrs: Vec::new(),
            projects: Vec::new(),
        };
        allows.allows.retain(|a| !(a.assistant_id == allow.assistant_id && a.assistant_host_id == allow.assistant_host_id));
        allows.allows.push(allow.clone());
        self.store().save_personal_machine(&allows)?;
        self.bump_allow_version();
        Ok(allow)
    }

    pub fn personal_machine_allowed(&self) -> Result<MachineAllows, String> {
        self.machine_allows()
    }

    pub fn personal_connectors(&self) -> Vec<connectors::Connector> {
        connectors::status()
    }

    pub async fn personal_browser_view(&self) -> Result<browser::View, String> {
        browser::view().await
    }

    pub async fn personal_browser_take_over(&self, on: bool) -> Result<browser::View, String> {
        browser::take_over(on).await
    }

    pub async fn personal_browser_input(&self, input: browser::Input) -> Result<browser::View, String> {
        browser::input(input).await
    }

    pub async fn browser_tabs(&self) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_list().await
    }

    pub async fn browser_tab_open(&self, url: Option<String>) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_open(url).await
    }

    pub async fn browser_tab_close(&self, tab: String) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_close(&tab).await
    }

    pub async fn browser_tab_control(&self, tab: String, take: bool) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_control(&tab, take).await
    }

    pub async fn browser_tab_share(&self, tab: String, thread: String, share: bool) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        self.handle(&thread)?;
        browser::tab_share(&tab, &thread, share).await
    }

    pub async fn browser_tab_frame(&self, tab: String, after: u64) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_frame(&tab, after).await
    }

    pub async fn browser_tab_input(&self, tab: String, events: Vec<browser::Event>) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_input(&tab, events).await
    }

    pub async fn browser_tab_resize(&self, tab: String, width: u32, height: u32, scale: f64) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        browser::tab_resize(&tab, width, height, scale).await
    }

    pub async fn browser_tab_upload(&self, tab: String, name: String, data: String) -> Result<serde_json::Value, String> {
        use base64::Engine;
        self.use_assistant_browser();
        let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "That file couldn't be read.".to_owned())?;
        browser::tab_upload(&tab, &name, &bytes).await
    }

    /// Stops only the bot holding this tab; other tabs and rooms keep working.
    pub async fn browser_tab_stop(&self, tab: String) -> Result<serde_json::Value, String> {
        self.use_assistant_browser();
        if let Some((thread, participant)) = browser::tab_holder(&tab)? {
            self.room_stop(thread, Some(apex_core::ParticipantId::new(participant)));
        }
        browser::tab_control(&tab, false).await
    }
}


#[cfg(test)]
mod personal_workspace_tests {
    use crate::{Command, Host, HostPaths};
    use serde_json::{json, Value};
    use std::sync::Arc;

    static FIXTURE: std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);

    #[test]
    fn production_push_topic_validation_rejects_vpstest_and_unknown_topics() {
        assert_eq!(super::validated_push_topic(Some("dev.apexdeck.phone")).unwrap().as_deref(), Some("dev.apexdeck.phone"));
        assert_eq!(super::validated_push_topic(Some("dev.apexdeck.phone.nightly")).unwrap().as_deref(), Some("dev.apexdeck.phone.nightly"));
        assert!(super::validated_push_topic(Some("dev.apexdeck.phone.vpstest")).is_err());
        assert!(super::validated_push_topic(Some("com.example.other")).is_err());
    }

    async fn fixture() -> (std::path::PathBuf, Arc<Host>, Value) {
        let root = std::env::temp_dir().join(format!("personal-workspace-{}-{}-{}", std::process::id(), FIXTURE.fetch_add(1,std::sync::atomic::Ordering::SeqCst), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let host = Host::new(HostPaths { data: root.join("data"), downloads: None }, tokio::runtime::Handle::current());
        std::fs::write(root.join("data/host-id"), "owner").unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = [0;4096]; let _ = socket.read(&mut request).await;
                let body = r#"{"data":[{"id":"known","effort":{"supported_levels":["low","high"]}},{"id":"unknown"},{"id":"none","effort":{"supported_levels":[]}}]}"#;
                let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        let profile = json!({"id":"reusable","display_name":"Worker","backend":{"kind":"open_ai_compatible","base_url":address,"model":"known","api_key_env":null},"effort":null,"access":"full"});
        let assistant = host.personal_create(serde_json::from_value(json!({"name":"Original","style":"legacy","folder":root.join("project"),"profile":profile})).unwrap()).unwrap();
        host.session_save(json!({"version":1,"profiles":[profile],"workspaces":[{"id":"project","path":root.join("project"),"hostId":"owner"}]})).unwrap();
        host.personal_configure(&assistant.id, serde_json::from_value(json!({"look":{"color":"#123456","shape":"old"}})).unwrap()).unwrap();
        host.personal_memory_add(&assistant.id,"retain this memory").unwrap();
        (root, host, profile)
    }

    fn pending_task(cwd: &std::path::Path) -> Value {
        json!({"id":"pt-1","goal":"Pending original","completionCriteria":[],"targetHost":"owner","status":"needsYou","operation":{"tool":"host.command","host":"owner","cwd":cwd,"argv":["touch","file"]},"decision":{"id":"pd-1","kind":"approve","paramsHash":"sha256:unchanged-original","prompt":"Approve original?","status":"open","openedAt":0},"fromEvent":"pe-1","maxAttempts":3,"createdAt":0,"updatedAt":0})
    }

    async fn configure(host: &Arc<Host>, args: Value) -> Result<Value,String> {
        host.call_assuming_verified_ui_for_test(Command::from_json(json!({"cmd":"personal_workspace_configure","args":args}))?).await
    }

    #[tokio::test]
    async fn personal_workspace_transaction_preserves_legacy_and_rolls_back_all_invalid_fields() {
        let (root, host, profile) = fixture().await;
        let original=host.personal_get("asst-1").unwrap().facts[0].id.clone();
        host.personal_memory_correct("asst-1",&original,"corrected memory").unwrap();
        let corrected=host.personal_get("asst-1").unwrap().facts.last().unwrap().id.clone();
        host.personal_memory_forget("asst-1",&corrected).unwrap();
        host.personal_rule_add("asst-1","keep asking",crate::personal::ToolClass::Write,crate::personal::ActionMode::Ask).unwrap();
        let mut stored = serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap();
        stored["typeLabel"] = json!("legacy helper"); stored["metadata"] = json!({"source":"original"});
        stored["tasks"]=json!([pending_task(&root.join("project"))]);
        stored["look"]["legacyDecoration"]=json!("keep");
        host.store().save_personal(&serde_json::from_value(json!({"version":1,"assistants":[stored],"legacyDocumentMetadata":{"keep":true}})).unwrap()).unwrap();
        let before = serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap();
        let revision = before["revision"].as_u64().unwrap();
        assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":revision-1,"settings":{"name":"Changed"}})).await.is_err());
        assert_eq!(serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap(), before);
        assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":revision,"settings":{"name":"Changed"},"profile":{"backend":{"kind":"scripted"}}})).await.is_err());
        assert_eq!(serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap(), before);
        assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":revision,"settings":{"name":"Changed","look":{"color":"#xyz"}}})).await.is_err());
        assert_eq!(serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap(),before);
        let updated = configure(&host,json!({"assistantId":"asst-1","expectedRevision":revision,"settings":{"name":" Updated "}})).await.unwrap();
        assert_eq!(updated["assistant"]["look"]["seed"],r#"["owner","asst-1"]"#);
        assert_eq!(updated["assistant"]["look"]["color"], "#123456");
        assert_eq!(updated["assistant"]["look"]["shape"], "old");
        assert_eq!(updated["assistant"]["typeLabel"], "legacy helper");
        assert_eq!(updated["assistant"]["metadata"], json!({"source":"original"}));
        assert_eq!(updated["assistant"]["revision"],revision+1);
        assert_eq!(serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap(),updated["assistant"]);
        assert_eq!(updated["assistant"]["rules"],before["rules"]);
        assert_eq!(updated["assistant"]["facts"], before["facts"]);
        assert_eq!(updated["assistant"]["tasks"],before["tasks"]);
        assert_eq!(updated["assistant"]["look"]["legacyDecoration"],"keep");
        assert_eq!(host.store().personal().unwrap().unwrap().extra["legacyDocumentMetadata"],json!({"keep":true}));
        assert!(host.personal_get("asst-1").unwrap().workspace_config_version.is_none(),"a rename cannot change legacy runtime permissions");
        host.personal_configure("asst-1",serde_json::from_value(json!({"look":{"color":"#abcdef"}})).unwrap()).unwrap();
        let legacy=serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap();
        assert_eq!(legacy["look"],json!({"color":"#abcdef"}),"legacy look replacement stays unchanged");
        assert_eq!(host.session_load().unwrap().unwrap()["profiles"][0],profile);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn personal_workspace_runtime_profile_uses_real_discovery_and_preserves_original_agents() {
        let (root,host, mut profile) = fixture().await;
        let before = host.personal_get("asst-1").unwrap();
        profile["effort"] = json!("invalid");
        assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":before.revision,"settings":{"name":"Changed"},"profile":profile})).await.is_err());
        assert_eq!(host.personal_get("asst-1").unwrap(), before);
        profile["effort"] = json!("high");
        let result = configure(&host,json!({"assistantId":"asst-1","expectedRevision":before.revision,"profile":profile})).await.unwrap();
        assert_eq!(result["assistant"]["profile"]["effort"],"high");
        assert_eq!(result["assistant"]["profile"]["access"],"full");
        profile["backend"]["model"] = json!("unknown");
        let result = configure(&host,json!({"assistantId":"asst-1","expectedRevision":result["assistant"]["revision"],"profile":profile})).await.unwrap();
        assert!(result["assistant"]["profile"]["effort"].is_null());
        assert!(host.session_load().unwrap().unwrap()["profiles"][0]["effort"].is_null());
        assert_eq!(serde_json::to_value(host.personal_get("asst-1").unwrap()).unwrap()["profile"], result["assistant"]["profile"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn personal_workspace_projects_follow_the_host_catalog_despite_legacy_assignments() {
        let (root,host,_) = fixture().await;
        let before = host.personal_get("asst-1").unwrap();
        let project = root.join("project").canonicalize().unwrap();
        let expected = json!([{
            "project":{"hostId":"owner","workspaceId":"project","cwd":project},
            "tools":"ask"
        }]);
        // Older clients can still send project lists. They cannot invent a binding,
        // substitute another machine or change the assistant's access level.
        let saved_too = json!({"project":expected[0]["project"],"tools":"full"});
        for (host_id,workspace,cwd) in [("other","project",root.join("project")),("owner","invented",root.join("project")),("owner","project",root.clone())] {
            let current = host.personal_get("asst-1").unwrap();
            let result = configure(&host,json!({
                "assistantId":current.id,"expectedRevision":current.revision,
                "projects":[saved_too,{"project":{"hostId":host_id,"workspaceId":workspace,"cwd":cwd},"tools":"full"}]
            })).await.unwrap();
            assert_eq!(result["assistant"]["projects"], expected);
            let saved = host.personal_get("asst-1").unwrap();
            assert_eq!(json!(host.live_project_bindings(&saved).unwrap()), expected);
            assert_eq!(saved.allowed_folders, before.allowed_folders);
        }
        host.session_save(json!({"version":1,"workspaces":[{"id":"project","path":root.join("project/../project"),"hostId":"local"}]})).unwrap();
        host.change_assistant("asst-1",|assistant| { assistant.tasks.push(serde_json::from_value(pending_task(&project)).unwrap()); Ok(()) }).unwrap();
        let active=host.personal_get("asst-1").unwrap();
        // Leaving a project out used to take it away. That can't be done now, so it is said, not ignored.
        let error=configure(&host,json!({"assistantId":"asst-1","expectedRevision":active.revision,"projects":[],"settings":{"name":"Renamed"}})).await.unwrap_err();
        assert!(error.contains("can't be taken off the list"),"{error}");
        assert_eq!(host.personal_get("asst-1").unwrap(),active);
        // Turning its tools off still works, and so does turning them on again.
        let off=configure(&host,json!({"assistantId":"asst-1","expectedRevision":active.revision,"projects":[{"project":expected[0]["project"],"tools":"off"}]})).await.unwrap();
        assert_eq!(off["assistant"]["projects"][0]["tools"],"off");
        configure(&host,json!({"assistantId":"asst-1","expectedRevision":off["assistant"]["revision"],"projects":[saved_too],"settings":{"name":"Renamed"}})).await.unwrap();
        let saved=host.personal_get("asst-1").unwrap();
        assert_eq!(saved.name, "Renamed");
        assert_eq!(json!(saved.projects), expected);
        assert_eq!(saved.tasks, active.tasks);
        assert_eq!(saved.allowed_folders, before.allowed_folders);
        let _ = std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn personal_workspace_folder_grant_is_explicit_scoped_and_revision_checked() {
        let (root,host,profile) = fixture().await;
        let outside = root.join("other-project");
        std::fs::create_dir_all(&outside).unwrap();
        host.session_save(json!({"version":1,"profiles":[profile],"workspaces":[{"id":"other","path":outside,"hostId":"owner"}]})).unwrap();
        let original = host.personal_get("asst-1").unwrap();
        let project=json!({"hostId":"owner","workspaceId":"other","cwd":outside});
        configure(&host,json!({
            "assistantId":original.id,"expectedRevision":original.revision,"profile":profile,
            "projects":[{"project":project,"tools":"full"}]
        })).await.unwrap();
        let before = host.personal_get("asst-1").unwrap();
        let bindings = host.live_project_bindings(&before).unwrap();
        let binding = bindings.iter().find(|b| b.project.workspace_id == "other").unwrap();
        assert_eq!(binding.tools, crate::personal_workspace::ProjectTools::Full);
        assert_eq!(before.allowed_folders, original.allowed_folders);
        assert!(crate::alfred::projects::may_work_in(&before, &binding.project).is_err());
        for request in [
            json!({"assistantId":before.id,"expectedRevision":before.revision-1,"folderGrant":project}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":{"hostId":"other-host","workspaceId":"other","cwd":outside}}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":{"hostId":"owner","workspaceId":"invented","cwd":outside}}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":{"hostId":"owner","workspaceId":"other","cwd":root}}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":project,"settings":{"name":"Overwrite"}}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":{"hostId":"owner","workspaceId":"other","cwd":root.join("missing")}}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":project,"projects":[]}),
            json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":project,"avatar":{"kind":"pixel"}}),
        ] {
            assert!(configure(&host,request).await.is_err());
            assert_eq!(host.personal_get("asst-1").unwrap(),before);
        }
        // Raw model/daemon commands cannot approve a folder, even at a valid revision.
        let untrusted=host.call(Command::from_json(json!({"cmd":"personal_workspace_configure","args":{"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":project}})).unwrap()).await.unwrap_err();
        assert!(untrusted.to_lowercase().contains("provenance"),"{untrusted}");
        assert_eq!(host.personal_get("asst-1").unwrap(),before);
        let result=configure(&host,json!({"assistantId":before.id,"expectedRevision":before.revision,"folderGrant":project})).await.unwrap();
        let mut expected=before.clone();
        expected.allowed_folders.push(outside.canonicalize().unwrap().to_string_lossy().into_owned());
        expected.revision+=1;
        assert_eq!(host.personal_get("asst-1").unwrap(),expected);
        crate::alfred::projects::may_work_in(&expected, &binding.project).unwrap();
        assert_eq!(result["assistant"]["revision"],expected.revision);
        configure(&host,json!({"assistantId":before.id,"expectedRevision":expected.revision,"folderGrant":project})).await.unwrap();
        assert_eq!(host.personal_get("asst-1").unwrap(),expected,"duplicate grant does not broaden access or change revision");
        configure(&host,json!({"assistantId":before.id,"expectedRevision":expected.revision,"projects":[{"project":project,"tools":"full"}]})).await.unwrap();
        assert_eq!(host.personal_get("asst-1").unwrap().allowed_folders,expected.allowed_folders);
        let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn personal_workspace_rejects_credentials_unknown_fields_and_outbound_privacy_before_discovery() {
        let (root,host,profile)=fixture().await;
        let before=host.personal_get("asst-1").unwrap();
        for patch in [json!({"api_key":"secret"}),json!({"backend":{"kind":"open_ai_compatible","base_url":"https://user:secret@example.com","model":"known"}}),json!({"auto_effort":true})] {
            let mut draft=profile.clone();
            for (key,value) in patch.as_object().unwrap() { draft[key]=value.clone(); }
            assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":before.revision,"profile":draft,"settings":{"name":"Wrong"}})).await.is_err());
            assert_eq!(host.personal_get("asst-1").unwrap(),before);
        }
        assert!(configure(&host,json!({"assistantId":"asst-1","settings":{"name":"Wrong"}})).await.is_err());
        assert!(configure(&host,json!({"assistantId":"asst-1","expectedRevision":before.revision,"settings":{"budget":{"unknownField":true}}})).await.is_err());
        host.change_assistant("asst-1",|assistant| {
            if let apex_core::Backend::OpenAiCompatible {base_url,..}=&mut assistant.profile.as_mut().unwrap().backend { *base_url="https://unapproved.example.invalid/v1".into(); }
            Ok(())
        }).unwrap();
        let before=host.personal_get("asst-1").unwrap();
        let error=configure(&host,json!({"assistantId":"asst-1","expectedRevision":before.revision,"settings":{"name":"Wrong","privacy":{"localOnly":true,"allowedEndpoints":[]}},"profile":before.profile})).await.unwrap_err();
        assert!(error.contains("nothing was sent"),"{error}");
        assert_eq!(host.personal_get("asst-1").unwrap(),before);
        let _=std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn personal_push_register_stores_validated_channel_topics_and_rejects_unknown_ones() {
        let (root, host, _) = fixture().await;
        let stable_token = "a".repeat(64);
        let nightly_token = "b".repeat(64);
        let legacy_token = "c".repeat(64);

        host.personal_push_register("asst-1", &legacy_token, None, None).unwrap();
        host.personal_push_register("asst-1", &stable_token, Some("dev.apexdeck.phone"), None).unwrap();
        host.personal_push_register("asst-1", &nightly_token, Some("dev.apexdeck.phone.nightly"), None).unwrap();
        let vpstest_token = "d".repeat(64);
        assert!(host.personal_push_register("asst-1", &vpstest_token, Some("dev.apexdeck.phone.vpstest"), None).is_err());
        assert!(host.personal_push_register("asst-1", &nightly_token, Some("com.example.other"), None).is_err());

        let devices = host.personal_get("asst-1").unwrap().push_devices;
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].topic, None);
        assert_eq!(devices[1].topic.as_deref(), Some("dev.apexdeck.phone"));
        assert_eq!(devices[2].topic.as_deref(), Some("dev.apexdeck.phone.nightly"));
        assert!(!devices.iter().any(|device| device.token == vpstest_token));

        // Re-registering an existing token with a topic updates it in place.
        host.personal_push_register("asst-1", &legacy_token, Some("dev.apexdeck.phone.nightly"), None).unwrap();
        let updated = host.personal_get("asst-1").unwrap().push_devices;
        assert_eq!(updated.len(), 3);
        assert_eq!(updated[0].topic.as_deref(), Some("dev.apexdeck.phone.nightly"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn personal_push_register_validates_receipt_binding_and_redacts_receipt_from_view() {
        let (root, host, _) = fixture().await;
        let info = host.personal_push_info().unwrap();
        assert_eq!(info.host_key.len(), 64);
        assert!(!info.local_apns);

        let token = "A".repeat(64);
        let now_secs = crate::personal::now() / 1000;
        let exp = now_secs + 86_400;
        let make_receipt = |host_key: &str, tok: &str, topic: &str, iat: u64, exp: u64| {
            use base64::Engine;
            let payload = serde_json::to_vec(&json!({
                "v": 1,
                "hostKey": host_key,
                "token": tok,
                "topic": topic,
                "sandbox": false,
                "iat": iat,
                "exp": exp,
            })).unwrap();
            let p_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload);
            let s_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8; 64]);
            format!("v1.{p_b64}.{s_b64}")
        };

        // Wrong hostKey, wrong token, wrong topic, and expired receipts are all rejected.
        let wrong_host = make_receipt(&"0".repeat(64), &"a".repeat(64), "dev.apexdeck.phone.nightly", now_secs, exp);
        assert!(host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone.nightly"), Some(&wrong_host)).is_err());
        let wrong_token = make_receipt(&info.host_key, &"b".repeat(64), "dev.apexdeck.phone.nightly", now_secs, exp);
        assert!(host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone.nightly"), Some(&wrong_token)).is_err());
        let wrong_topic = make_receipt(&info.host_key, &"a".repeat(64), "dev.apexdeck.phone", now_secs, exp);
        assert!(host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone.nightly"), Some(&wrong_topic)).is_err());
        let expired = make_receipt(&info.host_key, &"a".repeat(64), "dev.apexdeck.phone.nightly", now_secs.saturating_sub(120), now_secs.saturating_sub(60));
        assert!(host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone.nightly"), Some(&expired)).is_err());

        // Valid receipt stores normalized lowercase token + receipt on disk, and redacts receipt in client view.
        let valid = make_receipt(&info.host_key, &"a".repeat(64), "dev.apexdeck.phone.nightly", now_secs, exp);
        let changed = host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone.nightly"), Some(&valid)).unwrap();
        let stored = &host.personal_get("asst-1").unwrap().push_devices;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].token, "a".repeat(64));
        assert_eq!(stored[0].topic.as_deref(), Some("dev.apexdeck.phone.nightly"));
        assert_eq!(stored[0].receipt.as_deref(), Some(valid.as_str()));
        assert_eq!(stored[0].receipt_expires_at, Some(exp));

        let view = serde_json::to_value(&changed).unwrap();
        let view_device = &view["assistant"]["pushDevices"][0];
        assert_eq!(view_device["token"], "a".repeat(64));
        assert_eq!(view_device["receiptExpiresAt"], exp);
        assert!(view_device.get("receipt").is_none(), "client view must not leak raw signed receipt");

        // Switching topic without a new receipt clears the stale topic-bound receipt.
        host.personal_push_register("asst-1", &token, Some("dev.apexdeck.phone"), None).unwrap();
        let after_topic_change = &host.personal_get("asst-1").unwrap().push_devices[0];
        assert_eq!(after_topic_change.topic.as_deref(), Some("dev.apexdeck.phone"));
        assert_eq!(after_topic_change.receipt, None);
        assert_eq!(after_topic_change.receipt_expires_at, None);

        // Privacy pushPreviews defaults to false, updates explicitly, and survives legacy privacy patches that omit it.
        assert!(!host.personal_get("asst-1").unwrap().privacy.push_previews);
        let rev = host.personal_get("asst-1").unwrap().revision;
        configure(&host, json!({"assistantId": "asst-1", "expectedRevision": rev, "settings": {"privacy": {"localOnly": false, "allowedEndpoints": [], "pushPreviews": true}}})).await.unwrap();
        assert!(host.personal_get("asst-1").unwrap().privacy.push_previews);
        let rev = host.personal_get("asst-1").unwrap().revision;
        configure(&host, json!({"assistantId": "asst-1", "expectedRevision": rev, "settings": {"privacy": {"localOnly": false, "allowedEndpoints": ["127.0.0.1"]}}})).await.unwrap();
        assert!(host.personal_get("asst-1").unwrap().privacy.push_previews, "omitting pushPreviews must preserve existing setting");
        let rev = host.personal_get("asst-1").unwrap().revision;
        assert!(configure(&host, json!({"assistantId": "asst-1", "expectedRevision": rev, "settings": {"privacy": {"localOnly": false, "allowedEndpoints": [], "pushPreviews": null}}})).await.is_err());
        assert!(serde_json::from_value::<super::PrivacyPatch>(json!({"localOnly": false, "allowedEndpoints": [], "pushPreviews": null})).is_err());
        assert_eq!(serde_json::from_value::<super::PrivacyPatch>(json!({"localOnly": false, "allowedEndpoints": []})).unwrap().push_previews, None);

        let _ = std::fs::remove_dir_all(root);
    }

}
