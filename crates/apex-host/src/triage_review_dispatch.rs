//! Resolve configured agents on the owning host and deliver a commit-bound,
//! single-recipient PR request using each agent's own granted access.
use crate::agents;
use crate::thread_git::{Workflow, WorkflowKey};
use crate::triage_review_ledger::{ReviewKey, ReviewRequest};
use crate::Host;
use apex_core::{Access, Backend, GeneratedUiCapability, ParticipantConfig, ParticipantId, RoomKind, RoomOptions};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path, sync::Arc};

const CHANGED: &str = "The pull request, agent, or destination changed. Refresh Code Review.";
const PATCH_LIMIT: usize = 200_000;

struct LinkedThread {
    room: String,
    workflow: Workflow,
    builder_profile: String,
}

#[derive(Serialize)]
struct Reviewer {
    id: String,
    name: String,
    provider: String,
    model: String,
    access: Access,
    destination: String,
    linked: bool,
    eligible: bool,
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip)]
    can_pass_review: bool,
    #[serde(skip)]
    config: ParticipantConfig,
}

// A picker option names the exact configuration (including granted access)
// the user saw. A rename, access change, provider switch, or changed API
// destination requires a fresh selection.
pub(crate) fn option_id(room: Option<&str>, config: &ParticipantConfig) -> String {
    let bytes = serde_json::to_vec(&(room, RoomKind::Work, config))
        .expect("serializable participant");
    format!("reviewer-{:x}", Sha256::digest(bytes))
}

fn body_hash(body: &str) -> String {
    format!("{:x}", Sha256::digest(body.trim().as_bytes()))
}

fn model(config: &ParticipantConfig) -> &str {
    match &config.backend {
        Backend::Agent { model, .. } => model.as_deref().unwrap_or(""),
        Backend::OpenAiCompatible { model, .. } => model,
        _ => "",
    }
}

fn provider(config: &ParticipantConfig) -> &str {
    match &config.backend {
        Backend::Agent { tool, .. } => agents::KNOWN_AGENTS
            .iter()
            .find(|agent| agent.key == tool.prefix())
            .map_or(tool.prefix(), |agent| agent.label),
        Backend::OpenAiCompatible { .. } => "OpenAI-compatible",
        Backend::Cli { .. } => "Custom CLI",
        Backend::Scripted { .. } => "Scripted",
    }
}

// Keep these keys aligned with the agent picker in src/providers.ts.
fn provider_enabled(config: &ParticipantConfig, disabled: &[String]) -> bool {
    let key = match &config.backend {
        Backend::Agent { tool, .. } => tool.prefix(),
        Backend::OpenAiCompatible { base_url, .. } => {
            let url = base_url.trim().trim_end_matches('/');
            if url == "http://localhost:11434/v1" {
                "ollama"
            } else if reqwest::Url::parse(url)
                .ok()
                .is_some_and(|url| url.host_str() == Some("api.deepseek.com"))
            {
                "deepseek"
            } else {
                "api"
            }
        }
        Backend::Cli { .. } => "command",
        Backend::Scripted { .. } => "scripted",
    };
    !disabled
        .iter()
        .any(|name| name == key || (key == "gemini" && name == "antigravity"))
}

fn capability(
    config: &ParticipantConfig,
    detected: &[agents::AgentInfo],
    disabled: &[String],
) -> Result<(), String> {
    if !provider_enabled(config, disabled) {
        return Err("This provider is disabled in the host’s settings.".into());
    }
    if config.media.is_some() {
        return Err("This agent generates media. Choose a text agent.".into());
    }
    match &config.backend {
        Backend::Cli { .. } | Backend::Scripted { .. } => {
            return Err("This agent has no supported text model.".into())
        }
        Backend::Agent { tool, .. } => {
            if !detected
                .iter()
                .any(|agent| agent.key == tool.prefix() && agent.found)
            {
                return Err(format!("{} is unavailable on this host.", provider(config)));
            }
            if agents::needs_sign_in(*tool) {
                return Err(format!("Sign in to {} on this host.", provider(config)));
            }
        }
        Backend::OpenAiCompatible {
            base_url,
            api_key_env,
            model,
        } => {
            if model.trim().is_empty() {
                return Err("Choose a text model in this agent’s settings.".into());
            }
            if apex_adapters::cached_model_kind(base_url, api_key_env.as_deref(), model)
                .is_some_and(|kind| kind != apex_adapters::ModelKind::Text)
            {
                return Err("This agent generates media. Choose a text agent.".into());
            }
            if api_key_env
                .as_deref()
                .filter(|name| !name.is_empty())
                .is_some_and(|name| !apex_adapters::keys::present(name))
            {
                return Err("This agent needs an API key on this host.".into());
            }
        }
    }
    Ok(())
}

impl Reviewer {
    #[allow(clippy::too_many_arguments)]
    fn new(
        config: ParticipantConfig,
        profile_id: &str,
        source: Option<&str>,
        destination: String,
        linked: Option<&LinkedThread>,
        held: bool,
        detected: &[agents::AgentInfo],
        disabled: &[String],
    ) -> Self {
        let note = linked.and_then(|link| {
            if config.id.as_str() == link.workflow.builder || profile_id == link.builder_profile {
                Some("Built this PR".to_owned())
            } else if !link.workflow.builder_model.is_empty()
                && model(&config)
                    .trim()
                    .eq_ignore_ascii_case(&link.workflow.builder_model)
            {
                Some("Same model as builder".to_owned())
            } else {
                None
            }
        });
        let can_pass_review = note.is_none();
        let unavailable = if held {
            Some("This agent is paused in the linked thread.".to_owned())
        } else {
            capability(&config, detected, disabled).err()
        };
        let name = config.display_name.clone();
        let access = config.access;
        let model = model(&config).to_owned();
        Self {
            id: option_id(source, &config),
            name,
            provider: provider(&config).into(),
            model: if model.is_empty() {
                "Provider default".into()
            } else {
                model
            },
            access,
            destination,
            linked: source.is_some(),
            eligible: unavailable.is_none(),
            reason: unavailable,
            note,
            can_pass_review,
            config,
        }
    }
}

fn dedicated_reviewer(
    config: ParticipantConfig,
    number: u64,
    linked: Option<&LinkedThread>,
    detected: &[agents::AgentInfo],
    disabled: &[String],
) -> Reviewer {
    let title = format!("PR #{number} · {}", config.display_name);
    let id = config.id.to_string();
    Reviewer::new(config, &id, None, title, linked, false, detected, disabled)
}

const AUDITOR: &str = "Auditor";

/// Within the linked thread and within the saved agents, Auditors who can be
/// picked come first. Everyone else keeps their order.
fn auditors_first(reviewers: &mut [Reviewer], auditors: &HashSet<(bool, ParticipantId)>) {
    reviewers.sort_by_key(|reviewer| {
        let first = reviewer.eligible && auditors.contains(&(reviewer.linked, reviewer.config.id.clone()));
        (!reviewer.linked, !first)
    });
}

fn saved_profiles(host: &Host) -> Result<Vec<ParticipantConfig>, String> {
    Ok(host
        .session()?
        .and_then(|session| session.profiles)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|profile| serde_json::from_value(profile).ok())
        .collect())
}

fn prompt(
    request: &ReviewRequest,
    branch: &str,
    base: &str,
    patch: &str,
    truncated: bool,
) -> String {
    let key = &request.key;
    let refs = if !branch.is_empty() && !base.is_empty() {
        format!(" ({branch} → {base}, base {} to head {})", key.base_head, key.head)
    } else {
        format!(" (base {} to head {})", key.base_head, key.head)
    };
    let mut out = if request.focus.is_empty() {
        format!(
            "Please review {} PR #{}{refs}.\nReport concrete issues with file and line references.",
            key.repository, key.number
        )
    } else {
        format!(
            "Regarding {} PR #{}{refs}:\n\n{}",
            key.repository, key.number, request.focus
        )
    };
    if request.can_pass_review {
        if request.focus.is_empty() {
            out.push_str(&format!(
                "\n\nIf the review passes, end your reply with this exact line: Deck review passed {}",
                key.head
            ));
        } else {
            out.push_str(&format!(
                "\n\nIf this is a code review and it passes, end your reply with this exact line: Deck review passed {}",
                key.head
            ));
        }
    }
    if truncated {
        out.push_str(&format!(
            "\n\nPinned GitHub patch (truncated at 200 KB; inspect the full diff in git or GitHub):\n{patch}"
        ));
    } else if !patch.trim().is_empty() {
        out.push_str(&format!("\n\nPinned GitHub patch:\n{patch}"));
    } else {
        out.push_str("\n\n(GitHub returned an empty diff for this revision.)");
    }
    out
}

struct TargetAgents {
    linked: Option<LinkedThread>,
    branch: String,
    base: String,
    reviewers: Vec<Reviewer>,
}

impl Host {
    async fn reviewers_for_target(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base: &str,
        head: &str,
    ) -> Result<TargetAgents, String> {
        // Use the queue's unique room match (including fork, branch and project checks).
        let queue = self.triage_queue(path).await?;
        let row = queue["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["number"] == number))
            .filter(|row| {
                queue["repository"]
                    .as_str()
                    .is_some_and(|r| r.eq_ignore_ascii_case(repo))
                    && row["baseHead"] == base
                    && row["head"] == head
            })
            .ok_or(CHANGED)?;
        let branch = row["branch"].as_str().unwrap_or("").to_owned();
        let base_branch = row["base"].as_str().unwrap_or("").to_owned();
        let detected = tokio::task::spawn_blocking(agents::detect)
            .await
            .map_err(|e| e.to_string())?;
        let disabled = self
            .settings()?
            .and_then(|s| s.disabled_providers)
            .unwrap_or_default();
        let saved_profiles = saved_profiles(self)?;
        let mut reviewers = Vec::new();
        let mut members = HashSet::new();
        let mut link = None;
        // (in the linked thread, participant id) of every agent with the Auditor role.
        let roles = self.agent_roles("", saved_profiles.iter().map(|p| &p.id), &Default::default(), &Default::default());
        let mut auditors: HashSet<(bool, ParticipantId)> = roles.into_iter().filter(|(_, held)| held.contains(&AUDITOR)).map(|(id, _)| (false, id)).collect();
        if let Some(room) = row["roomId"].as_str() {
            let workflow: Workflow =
                serde_json::from_value(row["workflow"].clone()).map_err(|_| CHANGED)?;
            let saved = self.store.room(room)?.ok_or(CHANGED)?;
            let mut profiles = self.store.chat_meta(room)?.unwrap_or_default().profiles;
            profiles.extend(saved.snapshot.import_profiles);
            let title = self
                .thread_title(room)
                .unwrap_or_else(|| "Linked thread".into());
            let linked = LinkedThread {
                room: room.into(),
                builder_profile: profiles
                    .get(&workflow.builder)
                    .cloned()
                    .unwrap_or_else(|| workflow.builder.clone()),
                workflow,
            };
            let holds = &saved.snapshot.participant_holds;
            // `profiles` already holds the thread's saved profile names.
            let roles = self.agent_roles(
                room,
                saved.snapshot.participants.iter().map(|p| &p.id),
                &saved.snapshot.agent_copies,
                &profiles.clone().into_iter().collect(),
            );
            auditors.extend(roles.into_iter().filter(|(_, held)| held.contains(&AUDITOR)).map(|(id, _)| (true, id)));
            for config in saved.snapshot.participants {
                let profile = profiles
                    .get(config.id.as_str())
                    .cloned()
                    .unwrap_or_else(|| config.id.to_string());
                members.insert(profile.clone());
                members.insert(config.id.to_string());
                let held = holds.get(&config.id).is_some();
                let member = Reviewer::new(
                    config,
                    &profile,
                    Some(room),
                    title.clone(),
                    Some(&linked),
                    held,
                    &detected,
                    &disabled,
                );
                reviewers.push(member);
            }
            link = Some(linked);
        }
        for config in saved_profiles {
            if members.insert(config.id.to_string()) {
                reviewers.push(dedicated_reviewer(
                    config,
                    number,
                    link.as_ref(),
                    &detected,
                    &disabled,
                ));
            }
        }
        auditors_first(&mut reviewers, &auditors);
        Ok(TargetAgents {
            linked: link,
            branch,
            base: base_branch,
            reviewers,
        })
    }

    pub(crate) async fn triage_reviewers(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base: &str,
        head: &str,
    ) -> Result<Value, String> {
        let target = self
            .reviewers_for_target(path, repo, number, base, head)
            .await?;
        Ok(json!({ "reviewers": target.reviewers }))
    }

    pub(crate) async fn record_linked_review_pass(
        self: &Arc<Self>,
        room: &str,
        client_id: &str,
    ) -> Result<(), String> {
        let Some(request) = self.review_requests.passed_linked(client_id, room)? else {
            return Ok(());
        };
        let key = &request.key;
        let queue = self.triage_queue(&key.project).await?;
        let current = queue["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["number"] == key.number));
        if !queue["repository"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case(&key.repository))
            || !current.is_some_and(|row| {
                row["roomId"] == room && row["baseHead"] == key.base_head && row["head"] == key.head
            })
        {
            return Ok(());
        }
        let Some(saved) = self.store.room(room)? else {
            return Ok(());
        };
        let Some(by) = saved.snapshot.participants.into_iter().find(|p| {
            p.id.as_str() == request.participant && option_id(Some(room), p) == key.reviewer_id
        }) else {
            return Ok(());
        };
        let Some(workflow) = self.thread_git.get(room)? else {
            return Ok(());
        };
        if workflow.head != key.head
            || !workflow.repo.eq_ignore_ascii_case(&key.repository)
            || workflow.pr.is_some_and(|pr| pr != key.number)
        {
            return Ok(());
        }
        let host = Arc::clone(self);
        let room = room.to_owned();
        tokio::task::spawn_blocking(move || {
            host.thread_git.record(
                &room,
                host.data_dir(),
                Path::new(&workflow.root),
                &by,
                &format!("Deck review passed {}", workflow.head),
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        Ok(())
    }

    fn prepare_review_room(
        self: &Arc<Self>,
        request: &ReviewRequest,
        reviewer: &Reviewer,
    ) -> Result<(), String> {
        let existing = self.store.room(&request.room_id)?.is_some();
        self.require_not_trashed(&request.room_id)?;
        let config = reviewer.config.clone();
        let snapshot = self.room_open_with_kind(
            request.room_id.clone(),
            RoomKind::Work,
            vec![config.clone()],
            RoomOptions::default(),
            Some(request.key.project.clone()),
            existing,
            !existing,
            None,
        )?;
        if snapshot.participants.as_slice() != [config] || snapshot.kind != RoomKind::Work {
            return Err("The dedicated PR thread’s agent or access changed. Restore it or delete the thread before continuing.".into());
        }
        if self.store.chat_meta(&request.room_id)?.is_none() {
            self.chat_update_meta(
                request.room_id.clone(),
                Some(reviewer.destination.clone()),
                None,
                None,
            )?;
        }
        Ok(())
    }

    pub(crate) async fn triage_dispatch_review(
        self: &Arc<Self>,
        path: &str,
        repo: &str,
        number: u64,
        base: &str,
        head: &str,
        reviewer_id: &str,
        body: &str,
    ) -> Result<Value, String> {
        if body.len() > 65_536 {
            return Err("Keep the instructions under 64 KiB.".into());
        }
        let root = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
        // Serialize both creating a dedicated thread and accepting a request for it.
        let project = root.to_string_lossy().into_owned();
        let _guard = self
            .triage
            .lock_room(&format!("review/{project}/{repo}/{number}"))
            .await;
        let TargetAgents {
            linked,
            branch,
            base: base_branch,
            reviewers,
        } = self
            .reviewers_for_target(&project, repo, number, base, head)
            .await?;
        let reviewer = reviewers
            .into_iter()
            .find(|r| r.id == reviewer_id)
            .ok_or(CHANGED)?;
        if let Some(reason) = reviewer.reason.as_ref() {
            return Err(reason.clone());
        }
        let source = linked
            .as_ref()
            .filter(|_| reviewer.linked)
            .map(|link| link.room.as_str());
        let key = ReviewKey {
            project: project.clone(),
            repository: repo.into(),
            number,
            base_head: base.into(),
            head: head.into(),
            reviewer_id: reviewer_id.into(),
            body_hash: body_hash(body),
        };
        if let Some(known) = self.review_requests.get(&key)? {
            if let Some(summary) = known.summary() {
                if self.store.room_deleted(&known.room_id)? {
                    return Err("This request was already sent. Its thread was permanently deleted.".into());
                }
                self.require_not_trashed(&known.room_id)?;
                return Ok(json!(summary));
            }
        }
        if let Backend::OpenAiCompatible { base_url, api_key_env, model } = &reviewer.config.backend {
            apex_adapters::check_review_model(base_url, api_key_env.as_deref(), model).await?;
        }
        let endpoint = format!("repos/{repo}/compare/{base}...{head}");
        let (patch, truncated) = self
            .github_output(
                &root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    &endpoint,
                    "-H",
                    "Accept: application/vnd.github.diff",
                ],
                PATCH_LIMIT,
            )
            .await?;
        self.triage_target(&project, repo, number, Some(base), head)
            .await?;
        let request = self.review_requests.reserve(
            key,
            source,
            reviewer.config.id.as_str(),
            &reviewer.name,
            body,
            reviewer.can_pass_review,
            &self.store.deleted_threads()?.into_iter().collect(),
        )?;
        if request.dedicated {
            self.prepare_review_room(&request, &reviewer)?;
        }
        self.open_saved_room(&request.room_id)?;
        let check = || {
            self.require_not_trashed(&request.room_id)?;
            if !provider_enabled(
                &reviewer.config,
                &self
                    .settings()?
                    .and_then(|s| s.disabled_providers)
                    .unwrap_or_default(),
            ) {
                return Err(CHANGED.into());
            }
            if let Some(link) = &linked {
                let current = self.thread_git.get(&link.room)?.ok_or(CHANGED)?;
                if !WorkflowKey::of(&link.workflow).matches(&current)
                    || current.builder != link.workflow.builder
                    || current.builder_model != link.workflow.builder_model
                {
                    return Err(CHANGED.into());
                }
            }
            let saved = self.store.room(&request.room_id)?.ok_or(CHANGED)?;
            let target = saved
                .snapshot
                .participants
                .iter()
                .find(|p| p.id == reviewer.config.id)
                .ok_or(CHANGED)?;
            if option_id(source, target) != reviewer_id
                || saved
                    .snapshot
                    .participant_holds
                    .get(&reviewer.config.id)
                    .is_some()
                || (request.dedicated
                    && (saved.snapshot.kind != RoomKind::Work
                        || target.access != reviewer.config.access
                        || saved.cwd.as_deref() != Some(&project)
                        || saved.snapshot.participants.len() != 1
                        || !saved_profiles(self)?
                            .iter()
                            .any(|p| option_id(None, p) == reviewer_id)))
            {
                return Err(CHANGED.into());
            }
            Ok(())
        };
        self.review_requests.begin_delivery(&request.client_id)?;
        self.room_client_post_keeping_default(
            request.room_id.clone(),
            prompt(&request, &branch, &base_branch, &patch, truncated),
            Some(vec![reviewer.config.id.clone()]),
            request.client_id.clone(),
            false,
            true,
            Some(0),
            None,
            GeneratedUiCapability::Unsupported,
            true,
            crate::host::ClientTurn::Decision,
            &check,
        )
        .await?;
        let accepted = self.review_requests.accepted(&request.client_id)?;
        Ok(json!(accepted
            .summary()
            .ok_or("Request was not accepted.")?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eligible_auditors_lead_each_group_without_changing_option_ids_or_self_review() {
        let workflow = Workflow::draft("/repo".into(), "topic".into(), "o/r".into(), "a".repeat(40), "built".into());
        let link = LinkedThread { room: "linked".into(), workflow, builder_profile: "built".into() };
        let rows = || -> Vec<Reviewer> {
            [("plain", true, false), ("held", true, true), ("built", true, false), ("checker", true, false),
             ("spare", false, false), ("blocked", false, true), ("outside", false, false)]
                .into_iter()
                .map(|(name, linked, held)| {
                    let config: ParticipantConfig = serde_json::from_value(json!({
                        "id": name, "display_name": name, "access": "full",
                        "backend": {"kind":"open_ai_compatible","base_url":"https://api.deepseek.com","model":"model-b"}
                    })).unwrap();
                    Reviewer::new(config, name, linked.then_some("linked"), "Thread".into(), Some(&link), held, &[], &[])
                })
                .collect()
        };
        let names = |rows: &[Reviewer]| rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        let ids = |rows: &[Reviewer]| rows.iter().map(|r| r.id.clone()).collect::<std::collections::BTreeSet<_>>();

        let mut unchanged = rows();
        auditors_first(&mut unchanged, &HashSet::new());
        assert_eq!(names(&unchanged), names(&rows()));

        let auditors = [(true, "held"), (true, "built"), (true, "checker"), (false, "blocked"), (false, "outside")]
            .into_iter().map(|(linked, id)| (linked, ParticipantId::new(id))).collect();
        let mut sorted = rows();
        auditors_first(&mut sorted, &auditors);
        assert_eq!(names(&sorted), ["built", "checker", "plain", "held", "outside", "spare", "blocked"]);
        assert_eq!(ids(&sorted), ids(&rows()));
        assert!(!sorted[0].can_pass_review, "an Auditor that built the work still can't pass it");
        assert_eq!(sorted[0].note.as_deref(), Some("Built this PR"));
    }

    #[test]
    fn picker_keeps_builder_selectable_with_note_tracks_access_and_rejects_disabled_providers() {
        let mut workflow = Workflow::draft(
            "/repo".into(),
            "topic".into(),
            "o/r".into(),
            "a".repeat(40),
            "builder".into(),
        );
        workflow.builder_model = "model-a".into();
        let link = LinkedThread {
            room: "linked".into(),
            workflow,
            builder_profile: "author-profile".into(),
        };
        let api = |name: &str, model: &str, access: &str| {
            serde_json::from_value::<ParticipantConfig>(json!({
                "id": name, "display_name": name, "access": access,
                "backend": {"kind":"open_ai_compatible","base_url":"https://api.deepseek.com","model":model}
            }))
            .unwrap()
        };
        let pick = |config, profile_id, held, disabled: &[String]| {
            Reviewer::new(
                config,
                profile_id,
                Some("linked"),
                "Thread".into(),
                Some(&link),
                held,
                &[],
                disabled,
            )
        };
        let builder = pick(api("alias", "model-b", "full"), "author-profile", false, &[]);
        assert!(builder.eligible);
        assert_eq!(builder.note.as_deref(), Some("Built this PR"));
        assert!(!builder.can_pass_review);
        assert_eq!(builder.access, Access::Full);

        let same_model = pick(api("reviewer", "Model-A", "edits"), "reviewer", false, &[]);
        assert!(same_model.eligible);
        assert_eq!(same_model.note.as_deref(), Some("Same model as builder"));
        assert!(!same_model.can_pass_review);
        assert_eq!(same_model.access, Access::Edits);

        assert!(!pick(api("reviewer", "model-b", "full"), "reviewer", false, &["deepseek".into()]).eligible);
        assert!(!pick(api("reviewer", "model-b", "full"), "reviewer", true, &[]).eligible);

        let selected = pick(api("reviewer", "model-b", "full"), "reviewer", false, &[]);
        assert!(selected.eligible);
        assert!(selected.can_pass_review);
        assert_eq!(selected.note, None);
        assert_ne!(
            selected.id,
            pick(api("reviewer", "model-c", "full"), "reviewer", false, &[]).id
        );
        assert_ne!(
            selected.id,
            pick(api("reviewer", "model-b", "read"), "reviewer", false, &[]).id
        );
        let public = json!(selected).to_string();
        assert!(!public.contains("api.deepseek.com") && !public.contains("base_url"));
        assert!(public.contains(r#""access":"full""#));
    }
}
