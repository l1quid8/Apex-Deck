use super::{Plan, Result, Summary};
use crate::{
    alfred::policy::{self, Attention, Brief, Policy, Preference},
    personal::{
        now, Budget, CostEntry, CostSource, Counters, DecisionStatus, EventSource, EventState,
        Fact, OpPhase, PersonalAssistant, PersonalEvent, PersonalMessage, QuietHours,
        ScheduleStatus,
    },
    Host,
};
use apex_core::ParticipantConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Copy {
    name: String,
    style: String,
    timezone: String,
    utc_offset_minutes: i32,
    quiet_hours: Option<QuietHours>,
    preferences: Vec<Preference>,
    attention: Attention,
    urgent_through_quiet: bool,
    brief: Brief,
    last_brief_day: u64,
    context_budget_chars: u64,
    budget: Budget,
    // Older, fixed routes sign a different snapshot. Never change its digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    charges: Option<Vec<Charge>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    workers: WorkerSpend,
    conversation_from: u64,
    counters: Counters,
    messages: Vec<PersonalMessage>,
    events: Vec<PersonalEvent>,
    facts: Vec<Fact>,
    history: BTreeMap<String, History>,
    receipts: super::Receipts,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Charge {
    at: u64,
    micros: Option<u64>,
    source: CostSource,
}

// The task ledger stays on its machine. Remember the committed amount
// for each previous owner without exporting task identities or prompts.
const WORKERS: &str = "ownerTransferWorkerSpend";
type WorkerSpend = BTreeMap<String, WorkerDay>;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerDay {
    day: u64,
    micros: u64,
}

fn owner(a: &PersonalAssistant) -> Result<String> {
    super::digest(&(&a.host_id, &a.id))
}

fn saved_workers(a: &PersonalAssistant) -> Result<WorkerSpend> {
    a.extra
        .get(WORKERS)
        .map(WorkerSpend::deserialize)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|_| super::INVALID.into())
}

pub(crate) fn carried_worker_cost(a: &PersonalAssistant, day: u64) -> u64 {
    if !a.extra.contains_key(WORKERS) {
        return 0;
    }
    let (Ok(here), Ok(entries)) = (owner(a), saved_workers(a)) else {
        return u64::MAX;
    };
    entries
        .iter()
        .filter(|(id, cost)| **id != here && cost.day == day)
        .fold(0u64, |total, (_, cost)| total.saturating_add(cost.micros))
}

impl Charge {
    fn from_cost(entry: &CostEntry) -> Self {
        Self {
            at: entry.at,
            micros: entry.micros,
            source: entry.source.clone(),
        }
    }

    fn portable(&self) -> CostEntry {
        CostEntry {
            at: self.at,
            purpose: "prior use".into(),
            kind: "text".into(),
            source: self.source.clone(),
            micros: self.micros,
            input_tokens: None,
            output_tokens: None,
            bytes_out: 0,
            endpoint: super::PREVIOUS_MACHINE.into(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct History {
    schedules: BTreeMap<String, Occurrence>,
    effects: Vec<Effect>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Occurrence {
    daily_at: Option<String>,
    every_ms: Option<u64>,
    runs: u32,
    next_at: Option<u64>,
    last_task: Option<String>,
    status: ScheduleStatus,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Effect {
    task: Option<String>,
    id: String,
    finished: u64,
    ok: bool,
}

pub(super) fn check_drain(host: &Host, a: &PersonalAssistant) -> Result<()> {
    if a.archived_at.is_some() {
        return Err("Restore the archived assistant before starting a move.".into());
    }
    if crate::one_alfred::handoff::quiet(a) || crate::one_alfred::handoff::has_history(a) {
        return Err(
            "This agent is part of a shared Alfred session. Resolve sharing before moving it."
                .into(),
        );
    }
    if a.privacy.local_only || !a.privacy.allowed_endpoints.is_empty() {
        return Err(
            "This assistant restricts where its data may go. Keep it on this machine.".into(),
        );
    }
    host.require_personal_drain(a)?;
    if a.extra.contains_key("sendblue") {
        return Err("Disconnect iMessage and wait for deliveries to finish first.".into());
    }
    if a.admin_receipts.iter().any(|r| !r.ok && r.error.is_none()) {
        return Err("An action has no confirmed outcome yet. Keep using the current machine until it is reconciled.".into());
    }
    if a.tasks.iter().any(|t| {
        t.receipts
            .iter()
            .any(|r| matches!(r.phase, OpPhase::Attempted | OpPhase::Uncertain))
            || t.decision
                .as_ref()
                .is_some_and(|d| d.status == DecisionStatus::Open)
    }) {
        return Err("Resolve outstanding decisions and check uncertain operations first.".into());
    }
    if !a.pending_handoffs.is_empty()
        || a.extra
            .get("handoffControlConfirmations")
            .is_some_and(|value| value.as_array().is_none_or(|items| !items.is_empty()))
        || a.responsibility_draft.is_some()
        || a.responsibilities
            .iter()
            .any(|w| w.live() || w.decision.is_some())
        || a.schedules
            .iter()
            .any(|s| s.status == ScheduleStatus::Proposed && !s.paused)
        || crate::alfred::proposals::waiting(a).is_some()
    {
        return Err("Finish pending handoffs and proposals, and stop active watches first.".into());
    }
    Ok(())
}

fn ids<'a>(
    values: impl Iterator<Item = &'a str>,
    prefix: &str,
    counter: u64,
) -> Result<BTreeSet<&'a str>> {
    let mut result = BTreeSet::new();
    for value in values {
        if value.is_empty()
            || !result.insert(value)
            || value
                .strip_prefix(prefix)
                .and_then(|s| s.parse::<u64>().ok())
                .is_some_and(|n| n > counter)
        {
            return Err("A history ID is missing, duplicated or ahead of its counter.".into());
        }
    }
    Ok(result)
}

fn attachment(line: &str) -> bool {
    ["image", "file", "video", "audio", "folder"]
        .iter()
        .any(|kind| {
            line.strip_prefix("Attached ")
                .and_then(|rest| rest.strip_prefix(kind))
                .is_some_and(|rest| rest.starts_with(": "))
        })
}

pub(super) fn local_artifacts(a: &PersonalAssistant) -> usize {
    let attached = a
        .messages
        .iter()
        .flat_map(|message| message.text.lines())
        .filter(|line| attachment(line))
        .collect::<BTreeSet<_>>()
        .len();
    let designs = a
        .events
        .iter()
        .filter_map(|e| match &e.source {
            EventSource::Human {
                view_context: Some(view),
                ..
            } => view.design.as_ref(),
            _ => None,
        })
        .map(|d| d.attachments.len() + d.files.len())
        .sum::<usize>();
    attached + designs + usize::from(a.look.as_ref().is_some_and(|l| l.image.is_some()))
}

fn transcript(text: &str) -> String {
    if !text.lines().any(attachment) {
        return text.to_owned();
    }
    text.split('\n')
        .map(|line| {
            if attachment(line) {
                super::files::KEPT
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Copy {
    pub(super) fn portable_history(a: &PersonalAssistant) -> Result<String> {
        let copy = Self::read(a, true)?;
        super::digest(&(&copy.messages, &copy.events, &copy.facts))
    }

    pub(super) fn capture(host: &Host, a: &PersonalAssistant, paired: bool) -> Result<Self> {
        let mut copy = Self::read(a, paired)?;
        // A stopped owner must reproduce its signed digest even after midnight.
        if paired && a.archived_at.is_none() {
            let id = owner(a)?;
            let day = a.local_day_start(now());
            let reference = crate::personal_workspace::AssistantRef {
                host_id: a.host_id.clone(),
                assistant_id: a.id.clone(),
            };
            let micros = host
                .assistant_tasks
                .standing_spent_or_reserved(&reference, day);
            copy.workers.remove(&id);
            if micros > 0 {
                copy.workers.insert(id, WorkerDay { day, micros });
            }
        }
        Ok(copy)
    }

    pub(super) fn save_workers(&self, a: &mut PersonalAssistant) -> Result<()> {
        if self.charges.is_some() {
            if self.workers.is_empty() {
                a.extra.remove(WORKERS);
            } else {
                a.extra.insert(
                    WORKERS.into(),
                    serde_json::to_value(&self.workers).map_err(|_| super::INVALID)?,
                );
            }
        }
        Ok(())
    }

    fn read(a: &PersonalAssistant, paired: bool) -> Result<Self> {
        let policy = a.policy.clone().unwrap_or_default();
        let events = a
            .events
            .iter()
            .map(|event| {
                let mut clean = event.clone();
                clean.source = match &event.source {
                    EventSource::Human { text, .. } => EventSource::Human {
                        text: transcript(text),
                        view_context: None,
                    },
                    _ => EventSource::Internal {
                        what: "completed on previous machine".into(),
                    },
                };
                clean.error = None;
                clean.spend_approved = false;
                clean.computer_started = false;
                clean.admin_started = false;
                clean.saved_reply = None;
                clean
            })
            .collect::<Vec<_>>();
        let event_ids = events
            .iter()
            .map(|e| e.id.as_str())
            .collect::<BTreeSet<_>>();
        let messages = a
            .messages
            .iter()
            .cloned()
            .map(|mut m| {
                m.text = transcript(&m.text);
                m.task_id = None;
                m.event_id = m.event_id.filter(|id| event_ids.contains(id.as_str()));
                m.card = None;
                m.next_steps.clear();
                if m.kind == "approval" {
                    m.kind = "update".into();
                    m.text = "An approval stayed on the original machine.".into();
                }
                m
            })
            .collect::<Vec<_>>();
        let message_ids = messages
            .iter()
            .map(|m| m.id.as_str())
            .collect::<BTreeSet<_>>();
        let facts = a
            .facts
            .iter()
            .cloned()
            .map(|mut fact| {
                fact.source.task_id = None;
                fact.source.message_id = fact
                    .source
                    .message_id
                    .filter(|id| message_ids.contains(id.as_str()));
                if fact.deleted_at.is_some() || fact.superseded_by.is_some() {
                    fact.text.clear();
                }
                fact
            })
            .collect();
        let schedules = a
            .schedules
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    Occurrence {
                        daily_at: s.daily_at.clone(),
                        every_ms: s.every_ms,
                        runs: s.runs,
                        next_at: s.next_at,
                        last_task: s.last_task_id.clone(),
                        status: s.status,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        if schedules.len() != a.schedules.len() {
            return Err("A schedule ID appears more than once.".into());
        }
        let effects = a
            .tasks
            .iter()
            .flat_map(|t| {
                t.receipts.iter().filter_map(|r| {
                    Some(Effect {
                        task: Some(t.id.clone()),
                        id: r.op_id.clone(),
                        finished: r.finished_at?,
                        ok: r.phase == OpPhase::Verified,
                    })
                })
            })
            .chain(a.admin_receipts.iter().map(|r| Effect {
                task: r.task_id.clone(),
                id: r.id.clone(),
                finished: r.at,
                ok: r.ok,
            }))
            .collect();
        let mut history = match a.extra.get("previousMachineHistory") {
            Some(value) => BTreeMap::<String, History>::deserialize(value)
                .map_err(|_| "The previous machine history is unreadable.")?,
            None => BTreeMap::new(),
        };
        let current = History { schedules, effects };
        if !current.schedules.is_empty() || !current.effects.is_empty() {
            let owner = serde_json::to_string(&(&a.host_id, &a.id))
                .map_err(|_| "Invalid history owner.")?;
            history.insert(owner, current);
        }
        let copy = Self {
            receipts: super::receipts(a)?,
            name: a.name.clone(),
            style: a.style.clone(),
            timezone: a.timezone.clone(),
            utc_offset_minutes: a.utc_offset_minutes,
            quiet_hours: a.quiet_hours.clone(),
            preferences: policy.preferences,
            attention: policy.attention,
            urgent_through_quiet: policy.urgent_through_quiet,
            brief: policy.brief,
            last_brief_day: policy.last_brief_day,
            context_budget_chars: a.context_budget_chars,
            budget: a.budget.clone(),
            charges: paired.then(|| a.costs.iter().map(Charge::from_cost).collect()),
            workers: if paired {
                saved_workers(a)?
            } else {
                WorkerSpend::new()
            },
            conversation_from: a.conversation_from,
            counters: a.counters.clone(),
            messages,
            events,
            facts,
            history,
        };
        copy.verify()?;
        Ok(copy)
    }

    pub(super) fn verify(&self) -> Result<()> {
        if self.charges.is_none() && !self.workers.is_empty() {
            return Err(super::INVALID.into());
        }
        if let Some(charges) = &self.charges {
            // Avatar reservations may legitimately extend beyond MAX_COSTS.
            // The framed document and transfer limits still apply.
            if charges
                .iter()
                .filter_map(|c| c.micros)
                .try_fold(0u64, u64::checked_add)
                .is_none()
            {
                return Err("Could not verify prior spending.".into());
            }
        }
        let messages = ids(
            self.messages.iter().map(|m| m.id.as_str()),
            "pm-",
            self.counters.message,
        )?;
        let events = ids(
            self.events.iter().map(|e| e.id.as_str()),
            "pe-",
            self.counters.event,
        )?;
        ids(
            self.events.iter().map(|e| e.request_id.as_str()),
            "",
            u64::MAX,
        )?;
        let facts = ids(
            self.facts.iter().map(|f| f.id.as_str()),
            "f-",
            self.counters.fact,
        )?;
        if self.messages.iter().any(|m| {
            m.card.is_some()
                || m.task_id.is_some()
                || m.kind == "approval"
                || m.event_id
                    .as_ref()
                    .is_some_and(|id| !events.contains(id.as_str()))
        }) || self.events.iter().any(|e| {
            !matches!(e.state, EventState::Done | EventState::Failed)
                || !matches!(
                    e.source,
                    EventSource::Human {
                        view_context: None,
                        ..
                    } | EventSource::Internal { .. }
                )
                || e.saved_reply.is_some()
                || e.spend_approved
                || e.admin_started
                || e.computer_started
                || e.error.is_some()
        }) || self.facts.iter().any(|f| {
            f.source.task_id.is_some()
                || f.source
                    .message_id
                    .as_ref()
                    .is_some_and(|id| !messages.contains(id.as_str()))
                || f.superseded_by
                    .as_ref()
                    .is_some_and(|id| !facts.contains(id.as_str()) || *id == f.id)
                || ((f.deleted_at.is_some() || f.superseded_by.is_some()) && !f.text.is_empty())
        }) {
            return Err(
                "The saved history, event links or memory changes could not be verified.".into(),
            );
        }
        Ok(())
    }

    pub(super) fn summary(&self) -> Summary {
        Summary {
            messages: self.messages.len(),
            events: self.events.len(),
            memories: self.facts.len(),
            corrections: self
                .facts
                .iter()
                .filter(|f| f.superseded_by.is_some())
                .count(),
            deletions: self.facts.iter().filter(|f| f.deleted_at.is_some()).count(),
            preferences: self.preferences.len(),
            schedules: self.history.values().map(|h| h.schedules.len()).sum(),
            occurrences: self
                .history
                .values()
                .flat_map(|h| h.schedules.values())
                .map(|s| u64::from(s.runs))
                .sum(),
            completed_effects: self.history.values().map(|h| h.effects.len()).sum(),
        }
    }

    fn apply(&self, a: &mut PersonalAssistant) {
        a.name = self.name.clone();
        a.style = self.style.clone();
        a.timezone = self.timezone.clone();
        a.utc_offset_minutes = self.utc_offset_minutes;
        a.quiet_hours = self.quiet_hours.clone();
        a.budget = self.budget.clone();
        a.context_budget_chars = self.context_budget_chars;
        a.conversation_from = self.conversation_from;
        a.counters = self.counters.clone();
        a.messages = self.messages.clone();
        a.events = self.events.clone();
        a.facts = self.facts.clone();
        let policy = a.policy.get_or_insert_with(|| Policy {
            always_ask: policy::EVERY.to_vec(),
            ..Default::default()
        });
        policy.preferences = self.preferences.clone();
        policy.attention = self.attention;
        policy.urgent_through_quiet = self.urgent_through_quiet;
        policy.brief = self.brief.clone();
        policy.last_brief_day = self.last_brief_day;
    }

    pub(super) fn candidate(
        &self,
        plan: &Plan,
        mut profile: ParticipantConfig,
    ) -> Result<PersonalAssistant> {
        self.verify()?;
        if self.charges.is_some() != plan.paired {
            return Err(super::INVALID.into());
        }
        profile.access = apex_core::Access::Read;
        profile.persona.clear();
        apex_adapters::assistant_profile_ok(&profile)?;
        let mut a: PersonalAssistant = serde_json::from_value(serde_json::json!({
            "id":plan.target_id(),"hostId":plan.route.destination_host_id,"name":"","style":"",
            "allowedFolders":[],"paused":plan.source_paused,"revision":1,"createdAt":now(),
            "counters":self.counters,"messages":[],"events":[],"tasks":[]
        }))
        .map_err(|_| "Could not prepare a fresh assistant.")?;
        a.profile = Some(profile);
        self.apply(&mut a);
        super::save_receipts(&mut a, &self.receipts)?;
        a.extra.insert(
            "previousMachineHistory".into(),
            serde_json::to_value(&self.history).map_err(|_| "Could not save the prior history.")?,
        );
        if let Some(charges) = &self.charges {
            a.costs = charges.iter().map(Charge::portable).collect();
        }
        self.save_workers(&mut a)?;
        let checked = Self::read(&a, plan.paired)?;
        if checked != *self {
            return Err("The copy differs from the original.".into());
        }
        Ok(a)
    }

    // The destination committed this exact portable snapshot. Keep enriched
    // local rows, event/request receipts, fact links and deletion markers.
    pub(super) fn fold_history(&self, a: &mut PersonalAssistant) {
        let mut portable = self.messages.iter();
        a.messages.retain(|m| portable.next() != Some(m));
        for (event, saved) in a.events.iter_mut().zip(&self.events) {
            if event == saved {
                if let EventSource::Human { text, .. } = &mut event.source {
                    text.clear();
                }
            }
        }
        for (fact, saved) in a.facts.iter_mut().zip(&self.facts) {
            if fact.text == saved.text {
                fact.text.clear();
            }
        }
    }

    pub(super) fn restore(
        &self,
        a: &mut PersonalAssistant,
        paired: bool,
        folded: bool,
    ) -> Result<()> {
        self.verify()?;
        if self.charges.is_some() != paired {
            return Err(super::INVALID.into());
        }
        let old = Self::read(a, paired)?;
        if old
            .history
            .iter()
            .any(|(owner, h)| self.history.get(owner) != Some(h))
        {
            return Err("The original schedule or operation history is missing. Both copies remain read-only.".into());
        }
        let current = &self.counters;
        let previous = &old.counters;
        if current.message < previous.message
            || current.event < previous.event
            || current.task < previous.task
            || current.decision < previous.decision
            || current.fact < previous.fact
            || current.schedule < previous.schedule
            || current.notice < previous.notice
            || current.rule < previous.rule
            || current.admin_receipt < previous.admin_receipt
            || old.facts.iter().any(|f| {
                !self.facts.iter().any(|next| {
                    next.id == f.id
                        && (f.deleted_at.is_none() || next.deleted_at.is_some())
                        && (f.superseded_by.is_none() || next.superseded_by == f.superseded_by)
                })
            })
        {
            return Err(
                "A counter or a memory change is missing. Both copies remain read-only.".into(),
            );
        }
        if old
            .workers
            .iter()
            .any(|(id, value)| self.workers.get(id) != Some(value))
        {
            return Err("The returned worker spending history is incomplete.".into());
        }
        let mut merged = a.clone();
        self.apply(&mut merged);
        self.save_workers(&mut merged)?;
        if let (Some(before), Some(after)) = (&old.charges, &self.charges) {
            // Preserve local detail, append only new spending. The normal cost
            // ledger may have rotated through MAX_COSTS while away.
            let overlap = (0..=before.len().min(after.len()))
                .rev()
                .find(|&n| before[before.len() - n..] == after[..n])
                .unwrap_or(0);
            if overlap < before.len() && after.len() < crate::personal::MAX_COSTS {
                return Err("The returned spending history is incomplete.".into());
            }
            merged.costs.drain(..before.len() - overlap);
            merged
                .costs
                .extend(after[overlap..].iter().map(Charge::portable));
        }
        if old
            .receipts
            .files
            .iter()
            .any(|r| !self.receipts.files.contains(r))
            || old
                .receipts
                .bindings
                .iter()
                .any(|r| !self.receipts.bindings.contains(r))
        {
            return Err(super::INVALID.into());
        }
        super::save_receipts(&mut merged, &self.receipts)?;
        for event in &a.events {
            let receipt_only = folded
                && matches!(&event.source, EventSource::Human { text, view_context: None } if text.is_empty());
            if let Some(other) = merged
                .events
                .iter_mut()
                .find(|e| e.id == event.id || e.request_id == event.request_id)
            {
                if other.id != event.id || other.request_id != event.request_id {
                    return Err("The machines disagree about a saved message receipt.".into());
                }
                if !receipt_only {
                    *other = event.clone();
                }
            } else {
                let mut retained = event.clone();
                if receipt_only {
                    // A settled event can age out while away. Keep its request
                    // identity without recreating an empty human prompt.
                    retained.source = EventSource::Internal {
                        what: "completed on previous machine".into(),
                    };
                }
                merged.events.push(retained);
            }
        }
        for message in &mut merged.messages {
            if let Some(original) = a.messages.iter().find(|m| m.id == message.id) {
                let reactions = std::mem::take(&mut message.reactions);
                *message = original.clone();
                message.reactions = reactions;
            }
        }
        for fact in &mut merged.facts {
            if let Some(original) = a.facts.iter().find(|f| f.id == fact.id) {
                fact.source = original.source.clone();
            }
        }
        for schedule in &mut merged.schedules {
            if schedule.status == ScheduleStatus::Active {
                schedule.status = ScheduleStatus::Proposed;
                schedule.paused = true;
                schedule.next_at = None;
                schedule.decision = None;
            }
        }
        merged.extra.insert(
            "previousMachineHistory".into(),
            serde_json::to_value(&self.history)
                .map_err(|_| "Could not reconcile the returned history.")?,
        );
        *a = merged;
        Ok(())
    }
}
