//! Bridge verified human conversation into durable project work. Ask retains a
//! proposal; authenticated saved Full may queue within the existing grants.
//!
//! The validation lives in [`plan_delegation`], a pure function, so the rules
//! about which assistant may delegate what are testable without a host.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use serde_json::{json, Value};

use crate::personal::{PersonalEvent, EventSource};
use crate::assistant_tasks::{
    AssistantLineage, HandoffPreparation, TaskDestination, TaskMode, TaskOwner,
};
use crate::personal::PersonalAssistant;
use crate::personal_remote::{DelegatedOwner, DelegationBlock, WaitReason};
use crate::personal_workspace::{AssistantRef, ProjectRef, ProjectTools};

/// Matches the handoff preparation limits so a delegation is never rejected
/// further down for a bound already checked here.
const MAX_BRIEF: usize = 16_000;
const MAX_CRITERIA: usize = 20;
const MAX_CRITERION: usize = 2_000;
const MAX_ID: usize = 200;

#[derive(schemars::JsonSchema, Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationInput {
    pub assistant_id: String,
    pub project: ProjectRef,
    pub source_event_id: String,
    pub delegation_id: String,
    pub brief: String,
    pub destination: TaskDestination,
    pub mode: TaskMode,
    #[serde(default)]
    pub review_criteria: Vec<String>,
    pub expected_revision: u64,
}

/// Everything a delegation needs once its inputs are validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationPlan {
    pub owner: TaskOwner,
    pub lineage: AssistantLineage,
    pub preparation: HandoffPreparation,
}

/// The durable request key for one delegation.
///
/// Retries reuse the key, so `prepare_handoff` returns the original proposal
/// rather than a second one. The assistant is part of the key: two assistants
/// delegating inside one project stay distinguishable.
pub fn delegation_request_id(assistant: &AssistantRef, delegation_id: &str) -> String {
    format!("delegation:{:x}", Sha256::digest(serde_json::to_vec(&(assistant, delegation_id)).expect("serializable identity")))
}

fn same_project_path(left: &str, right: &str) -> bool {
    left == right || std::path::Path::new(left).canonicalize().ok().zip(std::path::Path::new(right).canonicalize().ok()).is_some_and(|(a,b)| a == b)
}

fn bounded_identifier(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed == value
        && value.len() <= MAX_ID
        && !value.chars().any(char::is_control)
}

/// A human restriction can only reduce access. Outside context and model
/// summaries never supply this text. This is a cap, not work authorization.
pub(crate) fn human_handoff_mode(text: &str, proposed: TaskMode) -> TaskMode {
    let words = text.to_lowercase().replace(['-', '‐', '‑', '–', '—'], " ").replace('’', "'");
    let words = words.split(|c:char| !c.is_alphanumeric() && c!='\'').filter(|s|!s.is_empty()).collect::<Vec<_>>();
    let constrained = words.windows(2).any(|w|w==["read","only"])
        || words.windows(3).any(|w|w==["do","not","edit"] || w==["do","not","modify"] || w==["do","not","write"])
        || words.windows(2).any(|w|w==["don't","edit"] || w==["don't","modify"] || w==["don't","write"])
        || words.windows(3).any(|w|matches!(w,["no","file","changes"]|["no","code","changes"]))
        || words.windows(2).any(|w|matches!(w,["without","editing"]|["without","modifying"]|["without","writing"]));
    if constrained { TaskMode::ReadOnly } else { proposed }
}

/// Conservative shared boundary for model-proposed work and routing drafts.
/// A question phrased as an action request ("Can you fix ...?") can authorize
/// work; requests for explanation/status and quoted instructions cannot.
pub(crate) fn human_requests_work(text: &str) -> bool {
    let normalized = crate::assistant_conversation::strip_leading_scope(text).trim().to_lowercase();
    if !crate::assistant_conversation::direct_imperative(text)
        && !["research ","perform ","inspect ","delegate "].iter().any(|prefix|normalized.starts_with(prefix)) { return false; }
    let mut action = normalized.as_str();
    loop {
        let next = ["please ", "can you ", "i need you to ", "help me ", "help "]
            .into_iter().find_map(|prefix| action.strip_prefix(prefix));
        match next { Some(next) => action = next.trim_start(), None => break }
    }
    if action.is_empty() || action.starts_with(['"', '\'', '`', '“', '‘', '>']) { return false; }
    if ["tell me ", "explain ", "summarize ", "describe ", "what ", "why ", "how ",
        "is ", "are ", "did ", "does ", "do you ", "have you ", "if ", "suppose ",
        "imagine ", "don't ", "do not ", "never ", "wait ", "stop", "cancel", "update me "]
        .iter().any(|prefix| action.starts_with(prefix)) { return false; }
    ["clean up ", "check ", "do ", "handle ", "take ", "work ", "fix ", "review ",
        "build ", "implement ", "run ", "investigate ", "make ", "ask ", "assign ", "send ",
        "inspect ", "research ", "perform ", "create ", "finish ", "repair ", "edit ", "change ", "update ",
        "add ", "remove ", "delete ", "write ", "design ", "test ", "delegate ",
        "start ", "open ", "launch ", "spin up ", "have ", "tell "]
        .iter().any(|prefix|action.starts_with(prefix))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StandingMachine<'a> {
    host_id: &'a str,
    name: &'a str,
    folder: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_seen: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    carrier_id: Option<&'a str>,
}

/// The linked machines as the standing hash sees them. A machine linked for commands only is
/// written exactly as before, so jobs queued by an earlier Deck keep their start. One linked for
/// threads reports in all the time, and what it reports takes nothing away from a job here.
fn standing_machines(assistant: &PersonalAssistant) -> Vec<StandingMachine<'_>> {
    assistant.machines.iter().map(|m| StandingMachine {
        host_id: &m.host_id,
        name: &m.name,
        folder: &m.folder,
        last_seen: m.last_seen.filter(|_| m.link_id.is_none()),
        link_id: m.link_id.as_deref(),
        carrier_id: m.carrier_id.as_deref(),
    }).collect()
}

fn standing_policy_hash(assistant: &PersonalAssistant, project: &ProjectRef) -> String {
    format!("{:x}",Sha256::digest(serde_json::to_vec(&(
        assistant.workspace_config_version,&assistant.profile,crate::alfred::projects::bindings_at(assistant,&project.host_id,&project.cwd),
        &assistant.allowed_folders,standing_machines(assistant),&assistant.privacy,assistant.policy.as_ref().map(|p| &p.always_ask),
        assistant.utc_offset_minutes,
    )).expect("serializable assistant policy")))
}

/// What `standing_policy_hash` covered before the Always ask list.
fn earlier_standing_policy_hash(assistant: &PersonalAssistant) -> String {
    format!("{:x}",Sha256::digest(serde_json::to_vec(&(
        assistant.workspace_config_version,&assistant.profile,&assistant.projects,
        &assistant.allowed_folders,standing_machines(assistant),&assistant.privacy,&assistant.budget,
        assistant.utc_offset_minutes,
    )).expect("serializable assistant policy")))
}

pub(crate) fn standing_worker_hash(profiles: &[apex_core::ParticipantConfig], mode: TaskMode) -> String {
    let mut effective=profiles.to_vec();
    effective.sort_by_key(|profile|profile.id.to_string());
    for profile in &mut effective {profile.access=if mode==TaskMode::ReadOnly {apex_core::Access::Read} else {apex_core::Access::Full};}
    format!("{:x}",Sha256::digest(serde_json::to_vec(&effective).expect("serializable worker profiles")))
}

/// A model call whose cost isn't in the ledger yet.
pub(crate) fn personal_cost_inflight(assistant: &PersonalAssistant, returned_event: Option<&str>) -> bool {
    assistant.events.iter().any(|event|event.state==crate::personal::EventState::Processing&&Some(event.id.as_str())!=returned_event)
        || assistant.tasks.iter().any(|task|task.kind==crate::personal::TaskKind::Helper&&task.status==crate::personal::TaskStatus::Running)
}

/// A saved daily limit is judged here from the live record, not from the policy
/// hash, so changing it doesn't cancel queued work that still fits.
fn standing_authority(assistant: &PersonalAssistant, project: &ProjectRef, profiles: &[apex_core::ParticipantConfig], mode: TaskMode, returned_event: Option<&str>) -> Result<Option<crate::assistant_tasks::StandingHandoffAuthority>,String> {
    standing_authority_typed(assistant, project, profiles, mode, returned_event).map_err(|block| block.message())
}

fn standing_authority_typed(assistant: &PersonalAssistant, project: &ProjectRef, profiles: &[apex_core::ParticipantConfig], mode: TaskMode, returned_event: Option<&str>) -> Result<Option<crate::assistant_tasks::StandingHandoffAuthority>,DelegationBlock> {
    if !crate::personal::permissions::full_access(assistant)
        || !assistant.projects.iter().any(|binding|binding.project==*project&&binding.tools==ProjectTools::Full) {return Ok(None)}
    // Starting work on the Always ask list stays a proposal for the user to start.
    if crate::alfred::policy::holds(assistant,crate::alfred::policy::Ask::Work) {return Ok(None)}
    if assistant.archived_at.is_some() {return Err(DelegationBlock::Denied("The owning assistant is archived.".into()))}
    if assistant.paused {return Err(DelegationBlock::Wait(WaitReason::AssistantPaused))}
    let limited=assistant.budget.daily_limit_micros.is_some();
    if limited && personal_cost_inflight(assistant,returned_event) {
        return Err(DelegationBlock::Wait(WaitReason::CostInFlight))
    }
    for profile in profiles {
        if let Some(reason)=crate::personal_worker::endpoint_refusal(assistant,profile) {return Err(DelegationBlock::Denied(reason))}
        if limited && !assistant.budget.unknown_cost_ok && matches!(profile.backend,apex_core::Backend::OpenAiCompatible{..}) {
            return Err(DelegationBlock::Denied("This worker may not report its cost, so it can't keep to the daily spending limit. Allow unknown costs in Settings, Advanced first.".into()))
        }
    }
    let now=crate::personal::now();
    let day=assistant.local_day_start(now);
    let used=assistant.spent_today(now).saturating_add(crate::personal_remote::remote_budget_committed(assistant,day,None));
    let remaining=assistant.budget.daily_limit_micros.map(|limit|limit.saturating_sub(used));
    if remaining==Some(0) {return Err(DelegationBlock::Denied("Today's daily spending limit is used up. Change it in Settings, Advanced before starting more work.".into()))}
    Ok(Some(crate::assistant_tasks::StandingHandoffAuthority {
        policy_hash:standing_policy_hash(assistant,project),worker_hash:standing_worker_hash(profiles,mode),
        budget_day:day,remaining_budget_micros:remaining,
        unknown_cost_accepted:assistant.budget.unknown_cost_ok,
        always_ask:crate::alfred::policy::worker_asks(assistant),
    }))
}

fn check_standing_delegation_local(host: &crate::host::Host, assistant: &PersonalAssistant, task: &crate::assistant_tasks::AssistantTask, profiles: &[apex_core::ParticipantConfig]) -> Result<(),DelegationBlock> {
    let Some(data)=task.result_data.as_ref().filter(|data|data["standingTrust"]==true) else {return Ok(())};
    let lineage=task.lineage.as_ref().ok_or_else(||DelegationBlock::Denied("Standing delegation lineage is unavailable.".into()))?;
    let authority=standing_authority_typed(assistant,&lineage.project,profiles,task.mode,None)?
        .ok_or_else(||DelegationBlock::Denied("The saved Full authority for this delegated task is no longer active.".into()))?;
    let binding=assistant.projects.iter().find(|binding|binding.project==lineage.project)
        .ok_or_else(||DelegationBlock::Denied("Project delegation is no longer enabled.".into()))?;
    if host.validate_project_binding(assistant,binding.clone()).map_err(DelegationBlock::Denied)?.project!=lineage.project {
        return Err(DelegationBlock::Denied("Project identity changed.".into()))
    }
    if assistant.events.iter().any(|event|event.id==lineage.source_event_id&&event.state==crate::personal::EventState::Failed) {
        return Err(DelegationBlock::Denied("The originating conversation request was stopped or failed.".into()))
    }
    if data["standingTrustPolicy"].as_str()!=Some(authority.policy_hash.as_str()) || data["standingWorkerHash"].as_str()!=Some(authority.worker_hash.as_str()) {
        return Err(DelegationBlock::Denied("The saved authority or worker configuration changed. This queued delegation is no longer authorized.".into()))
    }
    if let Some(available)=authority.remaining_budget_micros {
        if data["budgetDay"].as_u64()!=Some(authority.budget_day) || !host.assistant_tasks.standing_budget_available(task,authority.budget_day,available) {
            return Err(DelegationBlock::Denied("This delegated task no longer fits the current daily budget.".into()))
        }
    }
    Ok(())
}

/// What must hold for a delegated task to start an attempt. Call under
/// `PERSONAL` for a local owner or under `machine_lock` for a remote owner.
pub(crate) fn check_delegated_attempt(host: &crate::host::Host, assistants: Option<&[PersonalAssistant]>, task: &crate::assistant_tasks::AssistantTask, profiles: &[apex_core::ParticipantConfig]) -> Result<(),DelegationBlock> {
    let lineage = task.lineage.as_ref().ok_or_else(|| DelegationBlock::Denied("Missing task lineage.".into()))?;
    match host.resolve_task_owner_in(assistants, task)? {
        DelegatedOwner::Local(assistant) => {
            if assistant.archived_at.is_some(){return Err(DelegationBlock::Denied("The owning assistant is archived.".into()));}
            if assistant.paused { return Err(DelegationBlock::Wait(WaitReason::AssistantPaused)); }
            check_handoff_source(&assistant,task).map_err(DelegationBlock::Denied)?;
            if assistant.workspace_config_version.is_some() && assistant.profile.as_ref().is_some_and(|p| p.access == apex_core::Access::Read) && task.mode != TaskMode::ReadOnly {
                return Err(DelegationBlock::Denied("This assistant now has read-only Project tools access.".into()));
            }
            if !assistant.projects.iter().any(|b|b.project == lineage.project && b.tools != ProjectTools::Off) {
                return Err(DelegationBlock::Denied("Project tools are disabled for this assistant.".into()));
            }
            crate::alfred::projects::may_work_in(&assistant, &lineage.project).map_err(DelegationBlock::Denied)?;
            for profile in profiles {
                if let Some(reason) = crate::personal_worker::endpoint_refusal(&assistant, profile) {
                    return Err(DelegationBlock::Denied(reason));
                }
            }
            check_standing_delegation_local(host,&assistant,task,profiles)
        }
        DelegatedOwner::Remote(remote) => {
            host.check_remote_task_allowed_locked(&remote, task, task.mode, profiles, true, true, crate::personal::now())
        }
    }
}

fn check_handoff_source(assistant:&PersonalAssistant, task:&crate::assistant_tasks::AssistantTask) -> Result<(),String> {
    let Some(lineage)=&task.lineage else {return Ok(())};
    let stopped=format!("reply-stop:{}",lineage.source_event_id);
    if assistant.events.iter().any(|event|matches!(&event.source,EventSource::Internal {what} if what==&stopped)) {
        return Err("The originating assistant reply was stopped.".into());
    }
    let source=assistant.events.iter().find(|event|event.id==lineage.source_event_id);
    if source.is_some_and(|event|event.state==crate::personal::EventState::Failed) {
        return Err("The originating assistant reply stopped or failed.".into());
    }
    if let Some(gate)=&task.announcement_gate {
        let source=source.ok_or("The saved handoff source is unavailable.")?;
        let receipt=assistant.announcement_receipts.get(&gate.announcement_id).ok_or("The handoff announcement is not published.")?;
        if source.state!=crate::personal::EventState::Done
            || gate.assistant_id!=assistant.id || gate.source_event_id!=source.id
            || gate.released_at_ms.is_none() || receipt.task_id!=task.id
            || gate.message_id.as_deref()!=Some(receipt.message_id.as_str())
            || !matches!(&source.source,EventSource::Human {text,..} if text==&task.original_request)
            || !source.saved_reply.as_ref().is_some_and(|reply|reply.delegations.iter().any(|saved| saved.announcement_id==gate.announcement_id && saved.delegation_id==lineage.delegation_id)) {
            return Err("The task no longer matches its published handoff source.".into());
        }
    }
    Ok(())
}

/// Validate a delegation and turn it into a handoff preparation.
///
/// `event` is the assistant's own record of the user plan this work came from.
/// It is the only proof of origin, so it is checked field by field: the same
/// project, the same host, not imported history, and not a request this
/// machine never answered.
pub fn plan_delegation(
    assistant: &PersonalAssistant,
    input: &DelegationInput,
    event: &PersonalEvent,
    owner: TaskOwner,
    monitor_revision: u64,
) -> Result<DelegationPlan, String> {
    plan_delegation_internal(assistant,input,event,owner,monitor_revision,false)
}

fn plan_delegation_internal(assistant:&PersonalAssistant,input:&DelegationInput,event:&PersonalEvent,owner:TaskOwner,monitor_revision:u64,explicit_ui:bool) -> Result<DelegationPlan,String> {
    if assistant.archived_at.is_some(){return Err("This assistant is archived. Restore it before proposing work.".into());}
    if !bounded_identifier(&input.delegation_id) {
        return Err("A delegation needs an ID of up to 200 characters.".into());
    }
    if !bounded_identifier(&input.source_event_id) {
        return Err("A delegation needs a source event ID of up to 200 characters.".into());
    }
    if !matches!(input.mode, TaskMode::Isolated | TaskMode::ReadOnly) {
        return Err("Proposed work starts isolated or read-only.".into());
    }
    if assistant.workspace_config_version.is_some() && assistant.profile.as_ref().is_some_and(|p| p.access == apex_core::Access::Read) && input.mode != TaskMode::ReadOnly {
        return Err("This assistant's saved Project tools access is read-only.".into());
    }
    if input.brief.trim().is_empty() || input.brief.len() > MAX_BRIEF {
        return Err("Give the proposal a brief of up to 16,000 characters.".into());
    }
    if input.review_criteria.len() > MAX_CRITERIA
        || input.review_criteria.iter().any(|line| line.trim().is_empty() || line.len() > MAX_CRITERION)
    {
        return Err("Review criteria must be up to 20 non-empty lines of 2,000 characters.".into());
    }

    // The assistant must still be the one the plan belongs to.
    if input.expected_revision != assistant.revision {
        return Err("This assistant changed since the plan was read. Open it again.".into());
    }
    if input.project.host_id != assistant.host_id {
        return Err("An assistant can only delegate to projects on its own machine.".into());
    }
    let binding = assistant
        .projects
        .iter()
        .find(|binding| binding.project == input.project)
        .ok_or("That project is not connected to this assistant.")?;
    if binding.tools == ProjectTools::Off {
        return Err("Project tools are off for this assistant, so it cannot propose work there.".into());
    }
    crate::alfred::projects::may_work_in(assistant, &input.project)?;

    if input.assistant_id != assistant.id || !assistant.events.iter().any(|own| own == event) {
        return Err("That source event belongs to another assistant.".into());
    }
    if event.id != input.source_event_id {
        return Err("That source event does not match the delegation.".into());
    }
    if event.state == crate::personal::EventState::Failed { return Err("A stopped or failed reply cannot propose project work.".into()); }
    let EventSource::Human { text, .. } = &event.source else {
        return Err("Only a human conversation event may propose work.".into());
    };
    if !explicit_ui && !crate::personal_handoff::intent::requests_work(text) { return Err("Only an explicit human action request may delegate new work.".into()); }
    if !assistant.messages.iter().any(|m| m.role == "human" && m.event_id.as_deref() == Some(event.id.as_str()) && m.legacy.is_none() && m.text == *text) {
        return Err("Only a verified human conversation message may propose new project work.".into());
    }
    if text.trim().is_empty() || owner.workspace_id != input.project.workspace_id || !same_project_path(&owner.cwd, &input.project.cwd) {
        return Err("That plan event belongs to a different project.".into());
    }
    let reference = AssistantRef { host_id: assistant.host_id.clone(), assistant_id: assistant.id.clone() };
    let lineage = AssistantLineage {
        assistant: reference.clone(),
        project: input.project.clone(),
        source_event_id: input.source_event_id.clone(),
        delegation_id: input.delegation_id.clone(),
    };
    // The owner tuple is the event's own, so the task keeps the user context
    // it came from. It is verified above, not constructed speculatively.

    let preparation = HandoffPreparation {
        request_id: delegation_request_id(&reference, &input.delegation_id),
        batch_id: input.delegation_id.clone(),
        owner: owner.clone(),
        revision: monitor_revision,
        // The user's words, kept verbatim. The brief is the assistant's
        // restatement and never replaces it.
        original_request: text.clone(),
        brief: input.brief.clone(),
        destination: input.destination.clone(),
        mode: human_handoff_mode(text,input.mode),
        review_criteria: input.review_criteria.clone(),
        lineage: Some(lineage.clone()),
        context: None,
    };
    Ok(DelegationPlan { owner, lineage, preparation })
}

impl crate::host::Host {
    pub(crate) fn saved_handoff_profiles(&self) -> Result<Vec<apex_core::ParticipantConfig>, String> {
        Ok(self.session()?.and_then(|session| session.profiles).unwrap_or_default().into_iter()
            .filter_map(|value| serde_json::from_value::<apex_core::ParticipantConfig>(value).ok())
            .filter(crate::assistant_service::task_worker_eligible).collect())
    }

    /// Resolve only host-saved workers, in the user's selected order. Profile
    /// library order must never silently choose another lead.
    pub(crate) fn selected_handoff_profiles(&self, destination: &TaskDestination, owner: &TaskOwner) -> Result<Vec<apex_core::ParticipantConfig>, String> {
        if destination.workers.is_empty() || destination.workers.len() > 10
            || destination.workers.iter().any(|id| !bounded_identifier(id))
            || destination.workers.iter().collect::<std::collections::HashSet<_>>().len() != destination.workers.len() {
            return Err("Choose between 1 and 10 distinct saved workers.".into());
        }
        let available = if destination.new_thread {
            if destination.thread_id.is_some() { return Err("A new thread cannot also select an existing chat.".into()); }
            if destination.new_thread_title.as_ref().is_some_and(|title| title.trim().is_empty() || title.len() > 200 || title.chars().any(char::is_control)) {
                return Err("Give the new thread a title of up to 200 characters.".into());
            }
            self.saved_handoff_profiles()?
        } else {
            if destination.new_thread_title.is_some() { return Err("A saved destination cannot have a new-thread title.".into()); }
            let id = destination.thread_id.as_deref().filter(|id| bounded_identifier(id)).ok_or("Choose a saved project chat.")?;
            let room = self.store().room(id)?.ok_or("The destination chat is unavailable.")?;
            if !room.cwd.as_deref().is_some_and(|cwd| same_project_path(cwd, &owner.cwd)) {
                return Err("Handoff destination is outside the assigned project.".into());
            }
            room.snapshot.participants
        };
        destination.workers.iter().map(|id| {
            let mut matches = available.iter().filter(|profile| profile.id.to_string() == *id);
            let selected = matches.next().cloned().ok_or_else(|| format!("Saved worker `{id}` is unavailable."))?;
            if matches.next().is_some() { return Err(format!("Saved worker `{id}` is ambiguous.")); }
            Ok(selected)
        }).collect()
    }

    /// Admission includes outstanding delegated reservations and settled worker
    /// usage without copying it into the assistant's own provider-cost ledger.
    pub(crate) fn effective_personal_spent_today(&self, assistant: &PersonalAssistant, at: u64) -> u64 {
        let reference=AssistantRef {host_id:assistant.host_id.clone(),assistant_id:assistant.id.clone()};
        let day=assistant.local_day_start(at);
        assistant.spent_today(at)
            .saturating_add(self.assistant_tasks.standing_spent_or_reserved(&reference,day))
            .saturating_add(crate::personal_remote::remote_budget_committed(assistant,day,None))
    }

    /// Queued handoffs that an older Deck started under the same Full access keep
    /// it after the update, and take the Always ask list with them.
    pub(crate) fn carry_standing_handoffs(&self, before: &PersonalAssistant, now: &PersonalAssistant) -> Result<(),String> {
        if !crate::personal::permissions::full_access(now) {return Ok(())}
        let reference=AssistantRef {host_id:now.host_id.clone(),assistant_id:now.id.clone()};
        self.assistant_tasks.carry_standing(&reference,&earlier_standing_policy_hash(before),|project|standing_policy_hash(now,project),&crate::alfred::policy::worker_asks(now))
            .map_err(|e|e.to_string())
    }

    /// Queued handoffs don't keep a permission for unknown costs that was taken back.
    pub(crate) fn withdraw_unknown_costs(&self, assistant: &PersonalAssistant) {
        if assistant.budget.unknown_cost_ok {return}
        let reference=AssistantRef {host_id:assistant.host_id.clone(),assistant_id:assistant.id.clone()};
        if let Err(why)=self.assistant_tasks.withdraw_unknown_cost(&reference) {eprintln!("Personal assistant handoffs: {why}");}
    }

    pub(crate) fn validate_standing_delegation(&self, task: &crate::assistant_tasks::AssistantTask) -> Result<(),String> {
        self.validate_standing_delegation_typed(task).map_err(|block| block.message())
    }

    pub(crate) fn validate_standing_delegation_typed(&self, task: &crate::assistant_tasks::AssistantTask) -> Result<(),DelegationBlock> {
        if task.result_data.as_ref().is_none_or(|data|data["standingTrust"]!=true) {return Ok(())}
        if task.lineage.is_none() {return Err(DelegationBlock::Denied("Standing delegation lineage is unavailable.".into()))}
        let profiles=self.delegated_worker_profiles(task).map_err(DelegationBlock::Denied)?;
        if self.is_remote_owned_task(task) {
            return self.with_machine_lock(|| {
                let DelegatedOwner::Remote(remote) = self.resolve_task_owner_in(None, task)? else {
                    return Err(DelegationBlock::Denied("The owning remote assistant is unavailable.".into()));
                };
                self.check_remote_task_allowed_locked(&remote, task, task.mode, &profiles, true, true, crate::personal::now())
            });
        }
        self.change_personal(|assistants| {
            Ok(match self.resolve_task_owner_in(Some(assistants), task) {
                Ok(DelegatedOwner::Local(assistant)) => check_standing_delegation_local(self, &assistant, task, &profiles),
                Ok(DelegatedOwner::Remote(_)) => Err(DelegationBlock::Denied("The owning assistant is unavailable.".into())),
                Err(block) => Err(block),
            })
        }).map_err(DelegationBlock::Denied)?
    }

    /// Says whether it cancelled the job and saved why.
    pub(crate) fn cancel_invalid_standing_queue(&self, task: &crate::assistant_tasks::AssistantTask, reason: &str) -> Result<bool,String> {
        if task.result_data.as_ref().is_none_or(|data|data["standingTrust"]!=true) {return Ok(false)}
        let profiles=self.delegated_worker_profiles(task).unwrap_or_default();
        if self.is_remote_owned_task(task) {
            enum RemoteQueueOutcome {
                Unchanged,
                Demoted(crate::assistant_tasks::AssistantTask),
                Cancelled(crate::assistant_tasks::AssistantTask),
            }
            let outcome = self.with_machine_lock(|| -> Result<RemoteQueueOutcome, String> {
                let current = self.assistant_tasks.get(&task.id).map_err(|e|e.to_string())?.ok_or("Task unavailable.")?;
                if current.status!=crate::assistant_tasks::TaskStatus::Queued || !current.attempts.is_empty() || current.control.desired_state!=crate::assistant_tasks::DesiredState::Running {
                    return Ok(RemoteQueueOutcome::Unchanged);
                }
                match self.resolve_task_owner_in(None, &current) {
                    Ok(DelegatedOwner::Remote(remote)) => {
                        match self.check_remote_task_allowed_locked(&remote, &current, current.mode, &profiles, true, true, crate::personal::now()) {
                            Ok(()) | Err(DelegationBlock::Wait(_)) => return Ok(RemoteQueueOutcome::Unchanged),
                            Err(DelegationBlock::DowngradeToProposal(msg)) => {
                                let demoted = self.assistant_tasks.demote_queued_remote_to_proposal(&current.id, current.revision, &current.owner, &msg).map_err(|e|e.to_string())?;
                                return Ok(RemoteQueueOutcome::Demoted(demoted));
                            }
                            Err(DelegationBlock::Denied(_)) => {}
                        }
                    }
                    Ok(DelegatedOwner::Local(_)) | Err(DelegationBlock::Wait(_)) => return Ok(RemoteQueueOutcome::Unchanged),
                    Err(DelegationBlock::DowngradeToProposal(msg)) => {
                        let demoted = self.assistant_tasks.demote_queued_remote_to_proposal(&current.id, current.revision, &current.owner, &msg).map_err(|e|e.to_string())?;
                        return Ok(RemoteQueueOutcome::Demoted(demoted));
                    }
                    Err(DelegationBlock::Denied(_)) => {}
                }
                #[cfg(test)]
                crate::assistant_service::dispatch_step(self.data_dir(), "cancel");
                let marked=crate::personal_worker::delegation_reports::with_start_problem(current.result_data.clone(),reason);
                let current=self.assistant_tasks.set_result_data(&current.id,current.revision,&current.owner,Some(marked)).map_err(|e|e.to_string())?;
                let cancelled=self.assistant_tasks.transition(&current.id,current.revision,&current.owner,crate::assistant_tasks::TaskStatus::Cancelled,Some(format!("Delegation cancelled before launch: {reason}"))).map_err(|e|e.to_string())?;
                Ok(RemoteQueueOutcome::Cancelled(cancelled))
            });
            return match outcome {
                Ok(RemoteQueueOutcome::Unchanged) => Ok(false),
                Ok(RemoteQueueOutcome::Demoted(demoted)) => {
                    let _ = self.sync_remote_task_status_to_inbox(&demoted);
                    self.assistant_changed(&demoted.owner.workspace_id);
                    Ok(false)
                }
                Ok(RemoteQueueOutcome::Cancelled(cancelled)) => {
                    let _ = self.sync_remote_task_status_to_inbox(&cancelled);
                    self.assistant_changed(&cancelled.owner.workspace_id);
                    Ok(true)
                }
                Err(error) if error==crate::assistant_tasks::TASK_CHANGED => Ok(false),
                Err(error) => Err(error),
            };
        }
        let cancelled=self.change_personal(|assistants| {
            let current=self.assistant_tasks.get(&task.id).map_err(|e|e.to_string())?.ok_or("Task unavailable.")?;
            if current.status!=crate::assistant_tasks::TaskStatus::Queued || !current.attempts.is_empty() || current.control.desired_state!=crate::assistant_tasks::DesiredState::Running {return Ok(false)}
            if let Ok(DelegatedOwner::Local(assistant))=self.resolve_task_owner_in(Some(assistants), &current) {
                if assistant.paused {return Ok(false)}
                if assistant.budget.daily_limit_micros.is_some() && personal_cost_inflight(&assistant,None) {
                    self.assistant_tasks.hold_standing_queue(&current,"Waiting for the current assistant reply or helper to finish and record its cost before launch.").map_err(|e|e.to_string())?;
                    return Ok(false)
                }
                if check_standing_delegation_local(self,&assistant,&current,&profiles).is_ok() {return Ok(false)}
            }
            #[cfg(test)]
            crate::assistant_service::dispatch_step(self.data_dir(), "cancel");
            let marked=crate::personal_worker::delegation_reports::with_start_problem(current.result_data.clone(),reason);
            let current=self.assistant_tasks.set_result_data(&current.id,current.revision,&current.owner,Some(marked)).map_err(|e|e.to_string())?;
            self.assistant_tasks.transition(&current.id,current.revision,&current.owner,crate::assistant_tasks::TaskStatus::Cancelled,Some(format!("Delegation cancelled before launch: {reason}"))).map_err(|e|e.to_string())?;
            Ok(true)
        });
        match cancelled {
            // Something else saved the job; the next pass looks again, and
            // the other jobs in this one still get their turn.
            Err(error) if error==crate::assistant_tasks::TASK_CHANGED => Ok(false),
            other => other,
        }
    }

    /// Save why a waiting job may not start, so the person is told. Standing
    /// jobs are cancelled instead. `judged` is the copy the refusal was made
    /// on: nothing is saved if the job or the refusal has changed since. Says
    /// whether anything was saved.
    pub(crate) fn save_start_refusal(&self, judged: &crate::assistant_tasks::AssistantTask, reason: &str) -> Result<bool,String> {
        if judged.lineage.is_none() {return Ok(false)}
        // A dispatch in flight owns the job, and may still start it.
        let dispatching=||self.assistant_runs.lock().unwrap().contains_key(&judged.id);
        if dispatching() {return Ok(false)}
        let profiles=self.delegated_worker_profiles(judged);
        if self.is_remote_owned_task(judged) {
            return self.with_machine_lock(|| {
                if dispatching() {return Ok(false)}
                let Some(task)=self.assistant_tasks.get(&judged.id).map_err(|e|e.to_string())? else {return Ok(false)};
                if task.revision!=judged.revision
                    || task.status!=crate::assistant_tasks::TaskStatus::Queued || !task.attempts.is_empty() || task.control.desired_state!=crate::assistant_tasks::DesiredState::Running
                    || task.announcement_gate.as_ref().is_some_and(|gate|gate.released_at_ms.is_none())
                    || task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true || data["deletedAtMs"].is_number() || data["startProblem"]["reason"]==reason) {return Ok(false)}
                let still=self.check_delegated_start_in(None,&task,profiles).and_then(|()|match task.destination {
                    Some(_) => Ok(()),
                    None => Err(DelegationBlock::Denied(crate::assistant_service::NO_DESTINATION.into())),
                });
                let Err(DelegationBlock::Denied(current_reason)) = still else {return Ok(false)};
                if current_reason != reason {return Ok(false)}
                let marked=crate::personal_worker::delegation_reports::with_start_problem(task.result_data.clone(),reason);
                match self.assistant_tasks.set_result_data(&task.id,task.revision,&task.owner,Some(marked)) {
                    Ok(_) => Ok(true),
                    Err(error) if error.kind==crate::assistant_tasks::TaskErrorKind::StaleRevision => Ok(false),
                    Err(error) => Err(error.to_string()),
                }
            });
        }
        self.change_personal(|assistants| {
            if dispatching() {return Ok(false)}
            let Some(task)=self.assistant_tasks.get(&judged.id).map_err(|e|e.to_string())? else {return Ok(false)};
            if task.revision!=judged.revision
                || task.status!=crate::assistant_tasks::TaskStatus::Queued || !task.attempts.is_empty() || task.control.desired_state!=crate::assistant_tasks::DesiredState::Running
                || task.announcement_gate.as_ref().is_some_and(|gate|gate.released_at_ms.is_none())
                || task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true || data["deletedAtMs"].is_number() || data["startProblem"]["reason"]==reason) {return Ok(false)}
            if !matches!(self.resolve_task_owner_in(Some(assistants), &task), Ok(DelegatedOwner::Local(a)) if !a.paused) {return Ok(false)}
            // Assistant settings can change without touching the job.
            let still=self.check_delegated_start_in(Some(assistants),&task,profiles).and_then(|()|match task.destination {
                Some(_) => Ok(()),
                None => Err(DelegationBlock::Denied(crate::assistant_service::NO_DESTINATION.into())),
            });
            let Err(DelegationBlock::Denied(current_reason)) = still else {return Ok(false)};
            if current_reason != reason {return Ok(false)}
            let marked=crate::personal_worker::delegation_reports::with_start_problem(task.result_data.clone(),reason);
            match self.assistant_tasks.set_result_data(&task.id,task.revision,&task.owner,Some(marked)) {
                Ok(_) => Ok(true),
                // Something else saved the job; the next pass looks again.
                Err(error) if error.kind==crate::assistant_tasks::TaskErrorKind::StaleRevision => Ok(false),
                Err(error) => Err(error.to_string()),
            }
        })
    }

    /// Save and report that a job is waiting for the checkout. Says whether that
    /// is settled: told now or before, or not this person's to hear.
    pub(crate) fn save_checkout_wait(&self, id: &str) -> Result<bool,String> {
        use crate::{assistant_service::CHECKOUT_BUSY,assistant_tasks::{DesiredState,TaskErrorKind,TaskStatus}};
        let read=||self.assistant_tasks.get(id).map_err(|e|e.to_string());
        // A job no assistant handed out must not need the personal file.
        let Some(snapshot)=read()? else {return Ok(true)};
        let Some(lineage)=snapshot.lineage.clone() else {return Ok(true)};
        let saved=if self.is_remote_owned_task(&snapshot) {
            self.with_machine_lock(|| {
                let Some(task)=read()? else {return Ok(None)};
                if task.status!=TaskStatus::Queued || !task.attempts.is_empty()
                    || task.result_data.as_ref().is_some_and(|data|data["deletedAtMs"].is_number() || data["startProblem"]["reason"]==CHECKOUT_BUSY) {return Ok(None)}
                let active = matches!(
                    self.resolve_task_owner_in(None, &task),
                    Ok(DelegatedOwner::Remote(remote)) if !remote.alfred_paused && !remote.inbox_entry.held_until_fresh_sync
                );
                if task.control.desired_state!=DesiredState::Running || !active {return Ok(Some(false))}
                let mut marked=crate::personal_worker::delegation_reports::with_start_problem(task.result_data.clone(),CHECKOUT_BUSY);
                if marked["checkoutWaitAtMs"].is_u64() {marked["startProblem"]["atMs"]=marked["checkoutWaitAtMs"].clone();}
                else {marked["checkoutWaitAtMs"]=marked["startProblem"]["atMs"].clone();}
                match self.assistant_tasks.set_result_data(&task.id,task.revision,&task.owner,Some(marked)) {
                    Ok(_) => Ok(Some(true)),
                    Err(error) if error.kind==TaskErrorKind::StaleRevision => Ok(Some(false)),
                    Err(error) => Err(error.to_string()),
                }
            })?
        } else {
            self.change_personal(|assistants| {
                let Some(task)=read()? else {return Ok(None)};
                if task.status!=TaskStatus::Queued || !task.attempts.is_empty()
                    || task.result_data.as_ref().is_some_and(|data|data["deletedAtMs"].is_number() || data["startProblem"]["reason"]==CHECKOUT_BUSY) {return Ok(None)}
                let active = matches!(
                    self.resolve_task_owner_in(Some(assistants), &task),
                    Ok(DelegatedOwner::Local(a)) if !a.paused
                );
                if task.control.desired_state!=DesiredState::Running || !active {return Ok(Some(false))}
                let mut marked=crate::personal_worker::delegation_reports::with_start_problem(task.result_data.clone(),CHECKOUT_BUSY);
                // A wait is reported once by its time. That is also kept on its own,
                // because another start problem can replace this one meanwhile.
                if marked["checkoutWaitAtMs"].is_u64() {marked["startProblem"]["atMs"]=marked["checkoutWaitAtMs"].clone();}
                else {marked["checkoutWaitAtMs"]=marked["startProblem"]["atMs"].clone();}
                match self.assistant_tasks.set_result_data(&task.id,task.revision,&task.owner,Some(marked)) {
                    Ok(_) => Ok(Some(true)),
                    Err(error) if error.kind==TaskErrorKind::StaleRevision => Ok(Some(false)),
                    Err(error) => Err(error.to_string()),
                }
            })?
        };
        // This also posts the report.
        if saved==Some(true) {self.assistant_changed(&lineage.project.workspace_id);}
        Ok(saved!=Some(false))
    }

    pub(crate) fn delegated_worker_profiles(&self, task: &crate::assistant_tasks::AssistantTask) -> Result<Vec<apex_core::ParticipantConfig>, String> {
        if task.attempts.is_empty() && task.destination.as_ref().is_some_and(|destination| destination.new_thread) {
            return self.selected_handoff_profiles(task.destination.as_ref().unwrap(), &task.owner);
        }
        let id = task.execution_thread_id.as_deref().or_else(|| task.destination.as_ref().and_then(|d|d.thread_id.as_deref())).ok_or("Delegated worker destination is unavailable.")?;
        let profiles = match self.handle(id) {
            Ok(handle) => handle.checkpoint.lock().unwrap().snapshot.participants.clone(),
            Err(_) => self.store().room(id)?.ok_or("Delegated worker destination is unavailable.")?.snapshot.participants,
        };
        task.workers.iter().map(|id| profiles.iter().find(|profile|profile.id.to_string()==*id).cloned().ok_or_else(||"A delegated worker is no longer available.".to_owned())).collect()
    }

    pub(crate) fn validate_delegated_worker_profiles(&self, task: &crate::assistant_tasks::AssistantTask, profiles: &[apex_core::ParticipantConfig]) -> Result<(), String> {
        let Some(lineage) = &task.lineage else { return Ok(()); };
        let req_id = task.result_data.as_ref().and_then(|d| d["requestId"].as_str());
        let detached = task.result_data.as_ref().is_some_and(|d| d["remoteDetached"] == true);
        self.validate_delegated_worker_profiles_for(lineage, task.remote_origin.as_ref(), req_id, detached, profiles)
    }

    pub(crate) fn validate_delegated_worker_profiles_for(
        &self,
        lineage: &AssistantLineage,
        remote_origin: Option<&crate::assistant_tasks::RemoteTaskOrigin>,
        task_request_id: Option<&str>,
        detached: bool,
        profiles: &[apex_core::ParticipantConfig],
    ) -> Result<(), String> {
        match self.resolve_delegated_owner_in(None, lineage, remote_origin, task_request_id, detached).map_err(|b| b.message())? {
            DelegatedOwner::Local(assistant) => {
                for profile in profiles {
                    if let Some(reason) = crate::personal_worker::endpoint_refusal(&assistant, profile) { return Err(reason); }
                }
                Ok(())
            }
            DelegatedOwner::Remote(remote) => {
                let worker_ids: Vec<String> = profiles.iter().map(|p| p.id.to_string()).collect();
                remote.ceiling.check_workers(&worker_ids)?;
                for profile in profiles {
                    remote.ceiling.check_worker_profile(profile)?;
                }
                Ok(())
            }
        }
    }

    pub(crate) fn validate_delegated_task(&self, task: &crate::assistant_tasks::AssistantTask, require_running: bool) -> Result<(), String> {
        self.validate_delegated_task_typed(task, require_running).map_err(|b| b.message())
    }

    /// `validate_delegated_task` for a job from another machine, by a caller that holds
    /// `machine_lock` and keeps it until the change it checked for is saved.
    pub(crate) fn validate_remote_task_held(&self, task: &crate::assistant_tasks::AssistantTask) -> Result<(), String> {
        let Some(lineage) = &task.lineage else { return Ok(()); };
        self.resolve_task_owner_in(None, task)
            .and_then(|owner| self.check_delegated_task(&owner, lineage, Some(task), true))
            .map_err(|b| b.message())
    }

    pub(crate) fn validate_delegated_task_typed(&self, task: &crate::assistant_tasks::AssistantTask, require_running: bool) -> Result<(), DelegationBlock> {
        let Some(lineage) = &task.lineage else { return Ok(()); };
        if self.is_remote_owned_task(task) {
            return self.with_machine_lock(|| {
                let owner = self.resolve_task_owner_in(None, task)?;
                self.check_delegated_task(&owner, lineage, Some(task), require_running)
            });
        }
        self.change_personal(|assistants| {
            Ok(self.resolve_task_owner_in(Some(assistants), task).and_then(|owner| {
                self.check_delegated_task(&owner, lineage, Some(task), require_running)
            }))
        }).map_err(DelegationBlock::Denied)?
    }

    pub(crate) fn validate_delegated_lineage(
        &self,
        lineage: &AssistantLineage,
        remote_origin: Option<&crate::assistant_tasks::RemoteTaskOrigin>,
        task_request_id: Option<&str>,
        require_running: bool,
    ) -> Result<(), String> {
        let local = self.local_host_id()?;
        if lineage.assistant.host_id != local {
            return self.with_machine_lock(|| {
                let owner = self.resolve_delegated_owner_in(None, lineage, remote_origin, task_request_id, false)?;
                self.check_delegated_task(&owner, lineage, None, require_running)
            }).map_err(|b| b.message());
        }
        self.change_personal(|assistants| {
            let owner = self.resolve_delegated_owner_in(Some(assistants), lineage, remote_origin, task_request_id, false).map_err(|b| b.message())?;
            self.check_delegated_task(&owner, lineage, None, require_running).map_err(|b| b.message())
        })
    }

    fn check_delegated_task(&self, owner: &DelegatedOwner, lineage: &AssistantLineage, task: Option<&crate::assistant_tasks::AssistantTask>, require_running: bool) -> Result<(), DelegationBlock> {
        match owner {
            DelegatedOwner::Local(assistant) => {
                if assistant.archived_at.is_some(){return Err(DelegationBlock::Denied("The owning assistant is archived.".into()));}
                if require_running && assistant.paused { return Err(DelegationBlock::Wait(WaitReason::AssistantPaused)); }
                let binding = assistant.projects.iter().find(|b| b.project == lineage.project && b.tools != ProjectTools::Off)
                    .ok_or_else(|| DelegationBlock::Denied("Project delegation is no longer enabled.".into()))?;
                let checked = self.validate_project_binding(assistant, binding.clone()).map_err(DelegationBlock::Denied)?;
                if checked.project != lineage.project { return Err(DelegationBlock::Denied("Project identity changed.".into())); }
                if require_running { crate::alfred::projects::may_work_in(assistant, &lineage.project).map_err(DelegationBlock::Denied)?; }
                Ok(())
            }
            DelegatedOwner::Remote(remote) => {
                let checked = self.validate_project_identity(lineage.project.clone()).map_err(DelegationBlock::Denied)?;
                if checked != lineage.project { return Err(DelegationBlock::Denied("Project identity changed.".into())); }
                if require_running {
                    if remote.inbox_entry.held_until_fresh_sync {
                        return Err(DelegationBlock::Wait(WaitReason::HeldUntilFreshSync));
                    }
                    if remote.alfred_paused {
                        return Err(DelegationBlock::Wait(WaitReason::AlfredPaused));
                    }
                }
                if let Some(t) = task {
                    let never_started = t.attempts.is_empty() && !remote.inbox_entry.started && remote.inbox_entry.run_id.is_none();
                    // Only a job that starts itself has a deadline; an accepted proposal waits for a person.
                    let starts_itself = t.result_data.as_ref().is_some_and(|d| d["standingTrust"] == true && d["humanApproved"] != true);
                    if never_started && starts_itself && (remote.inbox_entry.expires_at == 0 || crate::personal::now() >= remote.inbox_entry.expires_at) {
                        return Err(DelegationBlock::Denied("This remote job expired before starting.".into()));
                    }
                    remote.ceiling.check_mode(t.mode).map_err(DelegationBlock::Denied)?;
                }
                Ok(())
            }
        }
    }

    /// What must still hold for an assistant's job to start, for a caller that
    /// holds `PERSONAL` (local) or `machine_lock` (remote). None of it may take
    /// that lock again.
    pub(crate) fn check_delegated_start_in(&self, assistants: Option<&[PersonalAssistant]>, task: &crate::assistant_tasks::AssistantTask, profiles: Result<Vec<apex_core::ParticipantConfig>, String>) -> Result<(), DelegationBlock> {
        let Some(lineage)=&task.lineage else {return Ok(())};
        match self.resolve_task_owner_in(assistants, task)? {
            DelegatedOwner::Local(assistant) => {
                check_handoff_source(&assistant,task).map_err(DelegationBlock::Denied)?;
                let owner = DelegatedOwner::Local(assistant.clone());
                self.check_delegated_task(&owner, lineage, Some(task), true)?;
                for profile in &profiles.map_err(DelegationBlock::Denied)? {
                    if let Some(reason) = crate::personal_worker::endpoint_refusal(&assistant, profile) {
                        return Err(DelegationBlock::Denied(reason));
                    }
                }
                Ok(())
            }
            DelegatedOwner::Remote(remote) => {
                let profiles = profiles.map_err(DelegationBlock::Denied)?;
                self.check_remote_task_allowed_locked(&remote, task, task.mode, &profiles, true, true, crate::personal::now())
            }
        }
    }

    pub(crate) fn check_delegated_start_typed(&self, task: &crate::assistant_tasks::AssistantTask, profiles: Result<Vec<apex_core::ParticipantConfig>, String>) -> Result<(), DelegationBlock> {
        if task.lineage.is_none() { return Ok(()); }
        if self.is_remote_owned_task(task) {
            return self.with_machine_lock(|| self.check_delegated_start_in(None, task, profiles));
        }
        self.change_personal(|assistants| Ok(self.check_delegated_start_in(Some(assistants), task, profiles)))
            .map_err(DelegationBlock::Denied)?
    }

    /// Whether `begin_delegated_attempt` would refuse, without claiming anything.
    pub(crate) fn validate_delegated_attempt(&self, task: &crate::assistant_tasks::AssistantTask) -> Result<(), String> {
        if task.lineage.is_none() { return Ok(()); }
        let profiles = self.delegated_worker_profiles(task)?;
        if self.is_remote_owned_task(task) {
            return self.with_machine_lock(|| check_delegated_attempt(self, None, task, &profiles).map_err(|b| b.message()));
        }
        self.change_personal(|assistants| check_delegated_attempt(self, Some(assistants), task, &profiles).map_err(|b| b.message()))
    }

    /// Shares the personal pause lock (local) or `machine_lock` (remote) with
    /// the durable attempt claim. A saved pause, stop, or disallow cannot slip
    /// between the last owner check and a new worker start.
    pub(crate) fn begin_delegated_attempt(&self, task: &crate::assistant_tasks::AssistantTask, owner: &TaskOwner) -> Result<(crate::assistant_tasks::AssistantTask, String), String> {
        if task.lineage.is_none() {
            return self.assistant_tasks.begin_attempt(&task.id, task.revision, owner).map_err(|e| e.to_string());
        }
        let profiles = self.delegated_worker_profiles(task)?;
        if self.is_remote_owned_task(task) {
            #[cfg(test)]
            self.run_remote_test_hook("before_remote_claim_lock");
            let (claimed, run_id) = self.with_machine_lock(|| {
                check_delegated_attempt(self, None, task, &profiles).map_err(|b| b.message())?;
                self.assistant_tasks.begin_attempt(&task.id, task.revision, owner).map_err(|e| e.to_string())
            })?;
            #[cfg(test)]
            self.run_remote_test_hook("after_remote_claim_before_inbox_save");
            #[cfg(test)]
            let skip_save = self.personal_remote.skip_inbox_save_after_claim.swap(false, std::sync::atomic::Ordering::SeqCst);
            #[cfg(not(test))]
            let skip_save = false;
            if !skip_save {
                let _ = self.sync_remote_task_status_to_inbox(&claimed);
            }
            return Ok((claimed, run_id));
        }
        self.change_personal(|assistants| {
            check_delegated_attempt(self, Some(assistants), task, &profiles).map_err(|b| b.message())?;
            self.assistant_tasks.begin_attempt(&task.id, task.revision, owner).map_err(|e| e.to_string())
        })
    }

    /// `begin_delegated_attempt` for the job's own thread, saving in the same
    /// step what the attempt starts from. `reopening` is the person coming back
    /// to a job that was stopped or finished: its folder, its permission and its
    /// project's coordinator can all have changed since, so they are asked
    /// again, as they are when a job first starts. Personal lock (or
    /// `machine_lock` for remote), then monitors, then task lock.
    pub(crate) fn begin_thread_attempt(&self, task: &crate::assistant_tasks::AssistantTask, reopening: bool, start: impl FnOnce(&mut serde_json::Value)) -> Result<(crate::assistant_tasks::AssistantTask, String), String> {
        let claim = || {
            let claim = || self.assistant_tasks.claim_attempt(&task.id, task.revision, &task.owner, reopening, start).map_err(|e| e.to_string());
            if !reopening { return claim(); }
            self.holding_monitors(|monitors| {
                crate::assistant_service::require_assigned(monitors, task)?;
                claim()
            })
        };
        let Some(lineage) = &task.lineage else { return claim() };
        let profiles = self.delegated_worker_profiles(task)?;
        if self.is_remote_owned_task(task) {
            #[cfg(test)]
            self.run_remote_test_hook("before_remote_claim_lock");
            let (claimed, run_id) = self.with_machine_lock(|| {
                check_delegated_attempt(self, None, task, &profiles).map_err(|b| b.message())?;
                claim()
            })?;
            #[cfg(test)]
            self.run_remote_test_hook("after_remote_claim_before_inbox_save");
            #[cfg(test)]
            let skip_save = self.personal_remote.skip_inbox_save_after_claim.swap(false, std::sync::atomic::Ordering::SeqCst);
            #[cfg(not(test))]
            let skip_save = false;
            if !skip_save {
                let _ = self.sync_remote_task_status_to_inbox(&claimed);
            }
            return Ok((claimed, run_id));
        }
        self.change_personal(|assistants| {
            check_delegated_attempt(self, Some(assistants), task, &profiles).map_err(|b| b.message())?;
            if reopening {
                let owner = self.resolve_task_owner_in(Some(assistants), task).map_err(|b| b.message())?;
                self.check_delegated_task(&owner, lineage, Some(task), true).map_err(|b| b.message())?;
            }
            claim()
        })
    }

    /// Result and permanent receipt share one atomic personal-store save.
    /// Remote-owned tasks queue sanitized receipts in the project machine's
    /// inbox after `PERSONAL` is released (preserving lock order).
    pub(crate) fn reconcile_delegation_results(&self) -> Result<(), String> {
        let tasks = self.assistant_tasks.list(None).map_err(|e|e.to_string())?;
        self.change_personal(|assistants| {
            for snapshot in &tasks {
                // Recheck under the personal lock so a deletion/purge that won
                // the race cannot leak a stale worker update back into Chat.
                let Some(task) = self.assistant_tasks.get(&snapshot.id).map_err(|e|e.to_string())? else { continue };
                if task.result_data.as_ref().is_some_and(|data|data["deletedAtMs"].is_number()) { continue; }
                let Some(lineage) = &task.lineage else { continue };
                let Ok(DelegatedOwner::Local(local_owner)) = self.resolve_task_owner_in(Some(assistants), &task) else { continue };
                let Some(assistant) = assistants.iter_mut().find(|a| a.id == local_owner.id && a.host_id == local_owner.host_id) else { continue };
                for attempt in task.attempts.iter().filter(|a| a.finished_at_ms.is_some()) {
                    let receipt = serde_json::to_string(&(&lineage.project, &task.id, &attempt.run_id)).map_err(|e| e.to_string())?;
                    if !assistant.delegated_result_receipts.insert(receipt.clone()) { continue; }
                    if attempt.status==crate::assistant_tasks::TaskStatus::ReadyForReview {
                        crate::personal_worker::delegation_reports::queue(assistant, &task, attempt, crate::personal::now());
                    } else {
                        // Interventions and failures are timely factual updates;
                        // final findings alone use optional model synthesis.
                        let text=crate::personal_worker::delegation_reports::factual(&task,attempt);
                        crate::personal_worker::delegation_reports::post(assistant,text,task.id.clone(),lineage.source_event_id.clone(),crate::personal::now());
                    }
                    assistant.revision += 1;
                }
                if let Some(reason)=crate::personal_worker::delegation_reports::start_problem(&task) {
                    let at=task.result_data.as_ref().and_then(|data|data["startProblem"]["atMs"].as_u64());
                    let receipt = serde_json::to_string(&(&lineage.project, &task.id, "start", at)).map_err(|e| e.to_string())?;
                    if assistant.delegated_result_receipts.insert(receipt) {
                        let text=crate::personal_worker::delegation_reports::start_report(&task,&reason);
                        crate::personal_worker::delegation_reports::post(assistant,text,task.id.clone(),lineage.source_event_id.clone(),crate::personal::now());
                        assistant.revision += 1;
                    }
                }
            }
            Ok(())
        })?;
        self.reconcile_remote_delegation_results(&tasks);
        Ok(())
    }

    /// Delegated tasks belong to a project's coordinator. A project without one
    /// is connected here at the folder its receipted binding validated.
    pub(crate) fn project_coordinator(&self, project: &ProjectRef) -> Result<crate::monitor::ProjectMonitor, String> {
        if let Some(monitor) = self.monitor_get(&project.workspace_id)? { return Ok(monitor); }
        let host = self.coordinator_host_for(project)?;
        self.monitor_connect(project.workspace_id.clone(), project.cwd.clone(), host)
    }

    /// The coordinator host for an already validated `project`, from one read
    /// of the session. The saved workspace must still name the validated
    /// folder on this machine: the session can be rewritten between the
    /// binding check and this read, and must not move the coordinator.
    pub(crate) fn coordinator_host_for(&self, project: &ProjectRef) -> Result<String, String> {
        let local = self.local_host_id()?;
        let workspaces = self.session()?.and_then(|session| session.workspaces).unwrap_or_default();
        let saved = workspaces.iter().find(|ws| ws["id"].as_str() == Some(&project.workspace_id)).ok_or("Project assignment is unavailable.")?;
        let host = saved["hostId"].as_str().unwrap_or("local");
        let path = saved["path"].as_str().and_then(|path| std::path::Path::new(path).canonicalize().ok());
        if !(host == "local" || host == local) || path.as_deref() != Some(std::path::Path::new(&project.cwd)) {
            return Err("The project's saved folder changed. Reopen the project and try again.".into());
        }
        Ok(host.to_owned())
    }

    /// The explicit delegation form supplies its own human authorization. Keep
    /// that event Done so the personal model never also processes the brief.
    /// Retries keep the same event and the ordinary delegation receipt.
    pub(crate) fn personal_project_delegate_ui(self: &std::sync::Arc<Self>, input: DelegationInput) -> Result<Value, String> {
        self.personal_project_ui_internal(input, false)
    }

    /// Quick task entry always leaves a durable proposal for separate approval.
    pub(crate) fn personal_project_propose_ui(self: &std::sync::Arc<Self>, input: DelegationInput) -> Result<Value, String> {
        self.personal_project_ui_internal(input, true)
    }

    fn personal_project_ui_internal(self: &std::sync::Arc<Self>, mut input: DelegationInput, force_proposal: bool) -> Result<Value, String> {
        if !input.source_event_id.is_empty() { return Err("UI delegation records its own human request.".into()); }
        let assistant = self.personal_get(&input.assistant_id)?;
        let binding = assistant.projects.iter().find(|b| b.project == input.project).ok_or("Project is not assigned.")?;
        if self.validate_project_binding(&assistant, binding.clone())?.project != input.project { return Err("Project path is no longer canonical.".into()); }
        let monitor = self.project_coordinator(&input.project)?;
        let owner = TaskOwner { workspace_id:monitor.workspace_id.clone(),cwd:monitor.cwd.clone(),host_id:monitor.host_id.clone(),conversation_id:monitor.conversation_id.clone() };
        let request_id = format!("ui-delegation:{}", input.delegation_id);
        let event_id = self.change_assistant(&input.assistant_id, |current| {
            if let Some(event) = current.events.iter().find(|event| event.request_id == request_id) {
                if event.source != (EventSource::Human {text:input.brief.clone(), view_context:None}) || event.state != crate::personal::EventState::Done { return Err("Delegation ID already belongs to another human request.".into()); }
                return Ok(event.id.clone());
            }
            if current.revision != input.expected_revision { return Err("This assistant changed since the plan was read. Open it again.".into()); }
            let mut draft = current.clone();
            draft.counters.event += 1;
            let event_id = format!("pe-{}", draft.counters.event);
            let event = PersonalEvent { id:event_id.clone(),request_id:request_id.clone(),source:EventSource::Human {text:input.brief.clone(), view_context:None},received_at:crate::personal::now(),state:crate::personal::EventState::Done,attempts:0,error:None,spend_approved:false,computer_started:false, admin_started:false, saved_reply: None };
            draft.post("human", "chat", input.brief.clone(), None, Some(event_id.clone()), event.received_at);
            draft.events.push(event.clone());
            let mut checked = input.clone(); checked.source_event_id=event_id.clone();
            plan_delegation_internal(&draft, &checked, &event, owner.clone(), monitor.revision, true)?;
            *current = draft;
            Ok(event_id)
        })?;
        input.source_event_id=event_id;
        input.expected_revision=self.personal_get(&input.assistant_id)?.revision;
        let receipt=self.prepare_personal_delegation_scoped(input,None,force_proposal,None,true)?;
        if !force_proposal && receipt["standingTrust"]==true {self.redispatch_recovered_queued()?;}
        Ok(receipt)
    }

    /// A saved Full handoff can start immediately; Ask keeps its proposal.
    pub async fn personal_project_delegate(
        self: &std::sync::Arc<Self>,
        input: DelegationInput,
    ) -> Result<Value, String> {
        let receipt=self.prepare_personal_delegation(input)?;
        if receipt["standingTrust"]==true {self.redispatch_recovered_queued()?;}
        Ok(receipt)
    }

    pub(crate) fn prepare_personal_delegation(&self, input: DelegationInput) -> Result<Value, String> {
        self.prepare_personal_delegation_internal(input,None,false,None)
    }

    /// A model reply's actual cost is recorded once with the completed reply.
    /// Reserve after that pending debit without inserting a duplicate cost or
    /// changing the user's saved daily limit before the reply is committed.
    pub(crate) fn prepare_personal_delegation_with_reply_cost(&self, input: DelegationInput, pending_actual_micros: u64) -> Result<Value, String> {
        self.prepare_personal_delegation_internal(input,Some(pending_actual_micros),false,None)
    }

    /// Recovery must use the private source record's captured coordinator
    /// identity, including a crash before the first project child was saved.
    /// `human_confirmed` is set only on a plan the human started themselves.
    pub(crate) fn prepare_personal_delegation_with_preparation(&self, input: DelegationInput, pending_cost: Option<u64>, owner: TaskOwner, revision: u64, human_confirmed: bool) -> Result<Value, String> {
        self.prepare_personal_delegation_scoped(input,pending_cost,false,Some((owner,revision)),human_confirmed)
    }

    fn prepare_personal_delegation_internal(&self, input: DelegationInput, returned_reply_cost: Option<u64>, force_proposal: bool, preparation: Option<(TaskOwner,u64)>) -> Result<Value, String> {
        self.prepare_personal_delegation_scoped(input,returned_reply_cost,force_proposal,preparation,false)
    }

    fn prepare_personal_delegation_scoped(&self, mut input: DelegationInput, returned_reply_cost: Option<u64>, force_proposal: bool, preparation: Option<(TaskOwner,u64)>, explicit_ui: bool) -> Result<Value, String> {
        let assistants = self.store().personal()?.unwrap_or_default().assistants;
        let assistant = assistants
            .iter()
            .find(|assistant| assistant.id == input.assistant_id)
            .ok_or("That assistant is not on this machine.")?;
        if let Some(PersonalEvent { source: EventSource::Human { text, .. }, .. }) = assistant.events.iter().find(|event|event.id==input.source_event_id) {
            input.mode=human_handoff_mode(text,input.mode);
        }
        let binding = assistant.projects.iter().find(|b| b.project == input.project).ok_or("Project is not assigned.")?;
        let checked = self.validate_project_binding(assistant, binding.clone())?;
        if checked.project != input.project { return Err("Project path is no longer canonical.".into()); }
        let reference = AssistantRef {host_id:assistant.host_id.clone(),assistant_id:assistant.id.clone()};
        if let Some((saved, task)) = self.assistant_tasks.handoff_for_request(&delegation_request_id(&reference, &input.delegation_id)).map_err(|e|e.to_string())? {
            let lineage = AssistantLineage {assistant:reference.clone(),project:input.project.clone(),source_event_id:input.source_event_id.clone(),delegation_id:input.delegation_id.clone()};
            if saved.lineage.as_ref() != Some(&lineage) || saved.brief != input.brief || saved.destination != input.destination || saved.mode != input.mode || saved.review_criteria != input.review_criteria {
                return Err("Delegation ID already belongs to a different proposal.".into());
            }
            if preparation.as_ref().is_some_and(|(owner,revision)| owner != &saved.owner || *revision != saved.revision) {
                return Err("Delegation retry cannot replace its captured preparation owner or revision.".into());
            }
            if force_proposal && task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true) {
                return Err("This delegation ID already belongs to executable standing-authority work. Use a new proposal ID.".into());
            }
            return Ok(json!({"taskId":task.id,"project":lineage.project,"lineage":lineage,"status":task.status,"receiptId":saved.request_id,"standingTrust":task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true)}));
        }
        let event = assistant.events.iter().find(|e| e.id == input.source_event_id).ok_or("That source event is not owned by this assistant.")?;
        let frozen = event.saved_reply.as_ref().and_then(|reply| reply.delegations.iter().find(|saved| saved.delegation_id == input.delegation_id));
        if let Some(saved) = frozen {
            if saved.request_id != delegation_request_id(&reference, &input.delegation_id)
                || saved.project != input.project || saved.brief != input.brief || saved.destination != input.destination
                || saved.mode != input.mode || saved.review_criteria != input.review_criteria
                || preparation.as_ref().is_some_and(|(owner,revision)| owner != &saved.owner || *revision != saved.revision) {
                return Err("Delegation no longer matches its saved preparation.".into());
            }
        } else if preparation.is_some() {
            return Err("The frozen delegation preparation is unavailable.".into());
        }
        let force_proposal = force_proposal || frozen.is_some_and(|saved| !saved.standing_allowed);
        // Validate the original human authorization before connecting anything.
        // A frozen new coordinator reserves its identity in the private source
        // record; no project metadata exists before that durable save.
        let preflight_owner = frozen.map(|saved|saved.owner.clone()).unwrap_or(TaskOwner {
            workspace_id:input.project.workspace_id.clone(),cwd:input.project.cwd.clone(),host_id:input.project.host_id.clone(),conversation_id:"pending".into(),
        });
        plan_delegation_internal(assistant,&input,event,preflight_owner,frozen.map(|saved|saved.revision).unwrap_or(1),explicit_ui)?;
        let monitor = if let Some(existing)=self.monitor_get(&input.project.workspace_id)? { existing }
        else if let Some(saved)=frozen {
            if saved.owner.conversation_id!=format!("apex-agent-{}-{}",input.project.workspace_id,input.source_event_id) || saved.revision!=1 {
                return Err("The saved project coordinator is unavailable. Reconfirm the handoff.".into());
            }
            self.change_monitors(|monitors| {
                if let Some(existing)=monitors.iter().find(|monitor|monitor.workspace_id==input.project.workspace_id) {return Ok(existing.clone());}
                let monitor=crate::monitor::ProjectMonitor::connected(saved.owner.workspace_id.clone(),saved.owner.conversation_id.clone(),saved.owner.cwd.clone(),saved.owner.host_id.clone(),crate::personal::now());
                monitors.push(monitor.clone());
                Ok(monitor)
            })?
        } else { self.project_coordinator(&input.project)? };
        let live_owner = TaskOwner { workspace_id:monitor.workspace_id.clone(), cwd:monitor.cwd.clone(), host_id:monitor.host_id.clone(), conversation_id:monitor.conversation_id.clone() };
        let (owner,revision) = frozen.map(|saved|(saved.owner.clone(),saved.revision)).unwrap_or((live_owner.clone(),monitor.revision));
        if owner != live_owner { return Err("The saved project coordinator was replaced. Reconfirm the handoff.".into()); }
        let mut plan = plan_delegation_internal(assistant, &input, event, owner, revision, explicit_ui)?;
        let gate = frozen.map(|saved| crate::assistant_tasks::AnnouncementGate {
            announcement_id:saved.announcement_id.clone(), assistant_id:assistant.id.clone(),
            source_event_id:event.id.clone(), message_id:None, released_at_ms:None,
        });
        let profiles = self.selected_handoff_profiles(&input.destination, &plan.owner)?;
        let mut contexts = Vec::new();
        for profile in profiles.iter().take(1) {
            let mut context = self.assemble_delegation_context(&reference, &input.project, &input.brief, profile)?;
            // A shared worker prompt contains only project evidence, not private assistant facts.
            context.notes.retain(|note| note.scope != "assistant");
            contexts.push(serde_json::to_value(context).map_err(|e|e.to_string())?);
        }
        if let EventSource::Human { view_context: Some(view), .. } = &event.source {
            if let Some(design) = view.design.as_ref().filter(|d| d.available_to(assistant)) {
                let evidence = design.evidence();
                if crate::personal_design::worker_can_read(&evidence, &input.project.host_id, &input.project.cwd) {
                    contexts.push(json!({"designSnapshot": evidence}));
                }
            }
        }
        plan.preparation.context = Some(json!(contexts));
        let response = self.change_personal(|assistants| {
            let current = assistants.iter().find(|a| a.id == input.assistant_id && a.host_id == reference.host_id).ok_or("Assistant is unavailable.")?;
            let source = current.events.iter().find(|e| e.id == input.source_event_id).ok_or("Source event is no longer available.")?;
            // Hold the personal pause/configuration lock through proposal save.
            plan_delegation_internal(current, &input, source, plan.owner.clone(), plan.preparation.revision, explicit_ui)?;
            // A concurrent normal delegation may have saved this receipt while context loaded.
            // Recheck while holding the shared admission lock before proposal-only preparation.
            if force_proposal && self.assistant_tasks.handoff_for_request(&plan.preparation.request_id).map_err(|e|e.to_string())?.is_some_and(|(_, task)|task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true)) {
                return Err("This delegation ID already belongs to executable standing-authority work. Use a new proposal ID.".into());
            }
            let returned_event=returned_reply_cost.map(|_|input.source_event_id.as_str());
            let mut authority=if force_proposal {None} else {standing_authority(current,&input.project,&profiles,input.mode,returned_event)?};
            if let Some(authority)=authority.as_mut() {
                authority.remaining_budget_micros=authority.remaining_budget_micros.map(|remaining|remaining.saturating_sub(returned_reply_cost.unwrap_or(0)));
            }
            self.prepare_project_handoff_authorized_gated(plan.preparation.clone(),authority,gate.clone())
        })?;
        let task: crate::assistant_tasks::AssistantTask = serde_json::from_value(response["task"].clone()).map_err(|e|e.to_string())?;
        // A retry with the same delegation ID returns the original proposal, so
        // this is safe to emit again and does not depend on being first.
        self.assistant_changed(&plan.owner.workspace_id);
        Ok(json!({
            "taskId": task.id,
            "project": plan.lineage.project,
            "lineage": plan.lineage,
            "status": task.status,
            "receiptId": plan.preparation.request_id,
            "standingTrust":task.result_data.as_ref().is_some_and(|data|data["standingTrust"]==true),
        }))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PersonalAssistant, DelegationInput, TaskOwner) {
        // Project admission checks the real directory and its explicit grant.
        let project = tempfile::tempdir().unwrap();
        let cwd = project.path().canonicalize().unwrap().to_string_lossy().into_owned();
        let mut assistant: PersonalAssistant = serde_json::from_value(json!({
            "id":"a", "name":"Ada", "style":"", "hostId":"h", "profile":null,
            "projects":[{"project":{"hostId":"h","workspaceId":"w","cwd":cwd},"tools":"full"}],
            "allowedFolders":[cwd], "paused":false, "revision":4,"createdAt":1,
            "counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]
        })).unwrap();
        assistant.events.push(serde_json::from_value(json!({"id":"e","requestId":"human-request","source":{"kind":"human","text":"Please fix login"},"receivedAt":1,"state":"done"})).unwrap());
        assistant.post("human", "chat", "Please fix login".into(), None, Some("e".into()), 1);
        let input = DelegationInput { assistant_id:"a".into(), project:assistant.projects[0].project.clone(),source_event_id:"e".into(), delegation_id:"d".into(),brief:"Fix login".into(),destination:TaskDestination {thread_id:Some("chat".into()),workers:vec!["coder".into()],new_thread: false, new_thread_title: None},mode:TaskMode::Isolated,review_criteria:vec![],expected_revision:4 };
        let owner = TaskOwner {workspace_id:"w".into(),cwd,host_id:"h".into(),conversation_id:"monitor".into()};
        (project,assistant,input,owner)
    }
    #[test]
    fn verified_read_only_request_caps_direct_admission_and_preserves_editing_default() {
        let (_project,mut assistant,input,owner)=fixture();
        let text="Delegate a read-only task to inspect README.md. Do not edit files.";
        assistant.events[0].source=EventSource::Human{text:text.into(),view_context:None};
        assistant.messages.iter_mut().find(|m|m.role=="human").unwrap().text=text.into();
        assert_eq!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).unwrap().preparation.mode,TaskMode::ReadOnly);
        for request in ["Delegate a read only task", "Inspect it; do not modify files", "Inspect it; don't edit files", "Inspect it; don’t write files"] {
            assert_eq!(human_handoff_mode(request,TaskMode::Isolated),TaskMode::ReadOnly, "{request}");
        }
        for request in ["Have Negron reply pong. No file changes.","do it without editing anything","no code changes please"] {
            assert_eq!(human_handoff_mode(request,TaskMode::Isolated),TaskMode::ReadOnly, "{request}");
        }
        assert_eq!(human_handoff_mode("Fix the login flow",TaskMode::Isolated),TaskMode::Isolated);
    }

    #[test]
    fn natural_create_and_scoped_requests_count_as_work_but_questions_and_quotes_do_not() {
        for text in ["In apex-deck, start a new thread called 'WDA Alfred probe' and have Negron reply with only the word pong. No file changes.",
            "create 'apex agent reply UI', and use negron", "For apex-deck: open a thread and have Negron check the logs", "Spin up a thread for Negron"] {
            assert!(human_requests_work(text), "{text}");
        }
        for text in ["In apex-deck, what is Negron doing?", "In apex-deck, don't start anything", "If I asked you to create a thread, what would happen?",
            "\"create a thread\"", "In \"apex-deck\", start a thread", "In the end it was fine, thanks", "Tell me about the build", "On second thought. start it"] {
            assert!(!human_requests_work(text), "{text}");
        }
        for question in ["Have you talked to Negron?", "In apex-deck, have you talked to Negron?", "Tell me about Negron", "Do you know Negron?"] {
            assert!(!crate::assistant_conversation::direct_imperative(question), "{question}");
            assert!(!human_requests_work(question), "{question}");
        }
    }

    #[test]
    fn archived_assistant_cannot_prepare_a_new_project_task() {
        let (_project,mut assistant,input,owner)=fixture();assistant.archived_at=Some(10);
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).is_err());
    }
    #[test]
    fn model_delegation_cannot_turn_a_status_question_into_work() {
        for text in ["What is the worker doing?", "Please explain the previous result", "Can you tell me whether the build passed?", "Please give me a status update", "Please update me on progress", "Please show me the current status", "\"Please fix login\"", "If I asked you to fix login, what would happen?"] {
            let (_project,mut assistant,input,owner)=fixture();
            assistant.events[0].source=EventSource::Human {text:text.into(),view_context:None};
            assistant.messages[0].text=text.into();
            assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).is_err(), "{text}");
        }
    }
    #[test]
    fn a_human_event_without_verified_personal_message_cannot_delegate() {
        let (_project,mut assistant,input,owner)=fixture();
        assistant.messages.clear();
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).is_err());
    }

    #[test]
    fn personal_human_origin_and_exact_assistant_are_required() {
        let (_project, assistant, mut input, owner) = fixture();
        let plan = plan_delegation(&assistant,&input,&assistant.events[0],owner.clone(),9).unwrap();
        assert_eq!(plan.preparation.original_request,"Please fix login");
        assert_eq!(plan.preparation.revision,9);
        input.assistant_id="someone-else".into();
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).is_err());
    }
    #[test]
    fn internal_source_stale_revision_off_and_wrong_project_are_rejected() {
        let (_project, mut assistant, input, owner) = fixture();
        assistant.events[0].source=EventSource::Internal {what:"model text".into()};
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner.clone(),9).is_err());
        let (_project, mut assistant, input, owner) = fixture();
        let mut wrong_owner = owner.clone();
        wrong_owner.workspace_id = "another-workspace".into();
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],wrong_owner,9).is_err());
        assistant.revision+=1;
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner.clone(),9).is_err());
        assistant.revision=4;
        assistant.projects[0].tools=ProjectTools::Off;
        assert!(plan_delegation(&assistant,&input,&assistant.events[0],owner,9).is_err());
    }
    #[test]
    fn a_project_binding_without_a_folder_grant_cannot_delegate() {
        let (_project, mut assistant, input, owner) = fixture();
        assert!(plan_delegation(&assistant, &input, &assistant.events[0], owner.clone(), 9).is_ok());
        assistant.allowed_folders.clear();
        assert!(plan_delegation(&assistant, &input, &assistant.events[0], owner, 9).is_err());
    }
    #[test]
    fn proposal_receipt_survives_restart_and_binds_lineage() {
        let (project, assistant, input, owner)=fixture();
        let plan=plan_delegation(&assistant,&input,&assistant.events[0],owner,9).unwrap();
        let ledger=project.path().join("tasks.json");
        let store=crate::assistant_tasks::AssistantTasks::open(&ledger).unwrap();
        let task=store.prepare_handoff(plan.preparation.clone()).unwrap();
        assert_eq!(task.status,crate::assistant_tasks::TaskStatus::Proposed);
        let reopened=crate::assistant_tasks::AssistantTasks::open(&ledger).unwrap();
        assert_eq!(reopened.prepare_handoff(plan.preparation.clone()).unwrap(),task);
        let mut changed=plan.preparation;
        changed.lineage.as_mut().unwrap().assistant.assistant_id="other".into();
        assert!(reopened.prepare_handoff(changed).is_err());
        assert!(reopened.begin_attempt(&task.id,task.revision,&task.owner).is_err());
    }
}

#[cfg(test)]
#[path = "assistant_delegation/standing_tests.rs"]
mod standing_tests;
