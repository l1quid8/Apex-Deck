//! Typed operations and persisted receipts for personal assistant administration.
mod projects;
mod settings;
mod threads;
mod undo_check;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub(crate) use threads::ASSIGN_PROJECT;

pub const MAX_ADMIN_RECEIPTS: usize = 200;

#[derive(JsonSchema, Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AdminTrustTier {
    ReadOnly,
    #[default]
    Copilot,
    FullAdmin,
}

#[derive(JsonSchema, Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AdminToolRisk {
    Read,
    Write,
    Destructive,
}

/// Executables, credential destinations, and elevated agents are configured by
/// the user in the native editor. The Assistant may select an existing binding.
pub(crate) fn check_profile_binding(
    profile: &apex_core::ParticipantConfig,
    saved: &[Value],
) -> Result<(), String> {
    use apex_core::{Access, Backend, ParticipantConfig};
    let sensitive = matches!(
        &profile.backend,
        Backend::Cli { .. } | Backend::OpenAiCompatible { .. }
    ) || matches!(profile.access, Access::Edits | Access::Full);
    if let Backend::Agent {
        model: Some(model), ..
    } = &profile.backend
    {
        if model.is_empty()
            || model.starts_with('-')
            || model.len() > 200
            || model.chars().any(char::is_control)
        {
            return Err("Invalid provider model".into());
        }
    }
    if !sensitive {
        return Ok(());
    }
    if saved
        .iter()
        .filter_map(|v| serde_json::from_value::<ParticipantConfig>(v.clone()).ok())
        .any(|existing| {
            existing.backend == profile.backend
                && existing.access == profile.access
                && existing.id == profile.id
        })
    {
        return Ok(());
    }
    Err("Configure this agent’s executable, provider connection, or elevated access in the native agent editor first.".into())
}

impl AdminTrustTier {
    pub fn allows(self, risk: AdminToolRisk) -> bool {
        match self {
            Self::ReadOnly => risk == AdminToolRisk::Read,
            Self::Copilot => risk != AdminToolRisk::Destructive,
            Self::FullAdmin => true,
        }
    }
}

/// Versioned profiles have one access setting. Older assistants still use
/// their saved admin tier until they adopt a versioned profile.
pub(crate) fn effective_trust(a: &crate::personal::PersonalAssistant) -> AdminTrustTier {
    use apex_core::Access;
    if a.workspace_config_version != Some(4) {
        return a.admin_trust;
    }
    match a.profile.as_ref().map(|profile| profile.access) {
        Some(Access::Full) => AdminTrustTier::FullAdmin,
        Some(Access::Ask | Access::Edits) => AdminTrustTier::Copilot,
        Some(Access::Read) | None => AdminTrustTier::ReadOnly,
    }
}

pub(crate) fn ask_admin(a: &crate::personal::PersonalAssistant) -> bool {
    a.workspace_config_version == Some(4) && effective_trust(a) == AdminTrustTier::Copilot
}

/// Eligibility to *request* an action. Ask still requires a native room
/// decision or a one-time approval for the exact admin operation.
pub(crate) fn may_request_admin(a: &crate::personal::PersonalAssistant, risk: AdminToolRisk) -> bool {
    effective_trust(a).allows(risk) || ask_admin(a)
}

#[derive(JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UiTarget {
    AssignProjects { assistant_id: String },
    Thread { thread_id: String },
    Project { path: String },
    Settings { hub: Option<String> },
    Agents { agent_id: Option<String> },
}

#[derive(JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UndoPatch {
    Available,
    RestoreThreadPin {
        id: String,
        previous: bool,
        applied: bool,
    },
    DeleteAgent {
        id: String,
        expected: Value,
    },
    RestoreAgent {
        profile: Value,
        replace: bool,
        expected: Option<Value>,
    },
    RestoreThreadMeta {
        id: String,
        title: String,
        archived: bool,
        trashed: bool,
        expected_revision: u64,
    },
    RestoreThreadOptions {
        id: String,
        options: apex_core::RoomOptions,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        applied: Option<apex_core::RoomOptions>,
    },
    DeleteThread {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_room: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<u64>,
    },
    RestoreSettings {
        changes: Vec<settings::SettingChange>,
    },
    RestoreCodeMode {
        enabled: bool,
    },
    RestoreReplySuggestions {
        mode: crate::reply_suggestions::Mode,
    },
    RemoveProject {
        path: String,
    },
    AddProject {
        path: String,
        name: String,
    },
    RenameProject {
        path: String,
        name: String,
    },
    RestoreProject {
        path: String,
        name: Option<String>,
        removed: bool,
        expected_revision: u64,
    },
}

impl UndoPatch {
    fn has_conflict_check(&self) -> bool {
        !matches!(self, Self::RemoveProject { .. } | Self::AddProject { .. } | Self::RenameProject { .. }
            | Self::RestoreThreadOptions { applied: None, .. } | Self::DeleteThread { expected_revision: None, .. }
            | Self::DeleteThread { expected_room: None, .. })
    }
}

#[derive(JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdminReceipt {
    pub id: String,
    pub tool: String,
    pub summary: String,
    pub ok: bool,
    pub at: u64,
    pub event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub error: Option<String>,
    pub ui_target: Option<UiTarget>,
    pub undo: Option<UndoPatch>,
    pub undone_at: Option<u64>,
}

impl AdminReceipt {
    pub(crate) fn for_client(&self) -> Self {
        let mut receipt = self.clone();
        receipt.undo = receipt.undo.filter(UndoPatch::has_conflict_check).map(|_| UndoPatch::Available);
        receipt
    }
}

#[derive(JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminToolCall {
    pub tool: String,
    pub args: Value,
}

#[derive(JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminToolResult {
    pub ok: bool,
    pub data: Value,
    pub receipt: AdminReceipt,
}

mod catalog;
pub(crate) use catalog::{validate_call, AgentField};
pub use catalog::{admin_tool_schemas, tool_risk};

#[derive(Default)]
pub(crate) struct AdminState {
    pub(crate) admission: tokio::sync::Mutex<()>,
    inline_read_tasks: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Full text of an inline read for the model. The task receipt keeps only
    /// its short excerpt, so the model's copy waits here until it is taken.
    inline_read_outputs: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl AdminState {
    fn inline_read_key(assistant_id: &str, task_id: &str) -> String {
        format!("{assistant_id}:{task_id}")
    }

    pub(crate) fn begin_inline_read(&self, assistant_id: &str, task_id: &str) {
        self.inline_read_tasks
            .lock()
            .unwrap()
            .insert(Self::inline_read_key(assistant_id, task_id));
    }

    pub(crate) fn end_inline_read(&self, assistant_id: &str, task_id: &str) {
        let key = Self::inline_read_key(assistant_id, task_id);
        self.inline_read_tasks.lock().unwrap().remove(&key);
        self.inline_read_outputs.lock().unwrap().remove(&key);
    }

    pub(crate) fn put_inline_output(&self, assistant_id: &str, task_id: &str, output: String) {
        self.inline_read_outputs.lock().unwrap().insert(Self::inline_read_key(assistant_id, task_id), output);
    }

    pub(crate) fn take_inline_output(&self, assistant_id: &str, task_id: &str) -> Option<String> {
        self.inline_read_outputs.lock().unwrap().remove(&Self::inline_read_key(assistant_id, task_id))
    }

    pub(crate) fn is_inline_read(&self, assistant_id: &str, task_id: &str) -> bool {
        self.inline_read_tasks
            .lock()
            .unwrap()
            .contains(&Self::inline_read_key(assistant_id, task_id))
    }
}

use crate::events::HostEvent;
use crate::personal::{now, PersonalAssistantView};
use crate::Host;
use serde_json::json;
use std::sync::Arc;

fn check_admin_approval(
    assistant: &crate::personal::PersonalAssistant,
    task_id: &str,
    op_id: &str,
    event_id: Option<&str>,
    call: &AdminToolCall,
) -> Result<(), String> {
    use crate::personal::{permissions, DecisionKind, DecisionStatus, OpPhase, TaskStatus};
    let invalid = "This admin action no longer matches the approved request.";
    let task = assistant.tasks.iter().find(|task| task.id == task_id).ok_or(invalid)?;
    let operation = task.operation.as_ref().ok_or(invalid)?;
    let decision = task.decision.as_ref().ok_or(invalid)?;
    let marker = decision.decided_by_event.as_deref().ok_or(invalid)?;
    let args = serde_json::to_string(&call.args).map_err(|e| e.to_string())?;
    if task.status != TaskStatus::Running || task.deleted_at.is_some()
        || Some(task.from_event.as_str()) != event_id
        || operation.host != assistant.host_id || operation.tool != call.tool
        || !operation.cwd.is_empty() || operation.plan.is_some() || operation.argv != [args]
        || decision.kind != DecisionKind::Approve || decision.status != DecisionStatus::Approved
        || decision.params_hash != operation.hash() || !permissions::authorization_is_human_once(marker)
        || !task.receipts.last().is_some_and(|r| r.op_id == op_id
            && r.phase == OpPhase::Attempted && r.params_hash == decision.params_hash)
    {
        return Err(invalid.into());
    }
    permissions::validate_marker(assistant, task, marker)
}

impl Host {
    pub(crate) fn admin_assignment_offer(
        &self,
        owner: &str,
        event_id: &str,
        tool: &str,
    ) -> Result<(), String> {
        let receipt = self.change_assistant(owner, |a| {
            let r = AdminReceipt {
                id: a.next_admin_receipt_id()?,
                tool: tool.into(),
                summary: ASSIGN_PROJECT.into(),
                ok: false,
                at: now(),
                event_id: Some(event_id.into()),
                task_id: None,
                error: Some(ASSIGN_PROJECT.into()),
                ui_target: Some(UiTarget::AssignProjects {
                    assistant_id: owner.into(),
                }),
                undo: None,
                undone_at: None,
            };
            a.admin_receipts.push(r.clone());
            let excess = a.admin_receipts.len().saturating_sub(MAX_ADMIN_RECEIPTS);
            a.admin_receipts.drain(..excess);
            Ok(r)
        })?;
        self.emit(HostEvent::PersonalStream {
            assistant_id: owner.into(),
            event_id: event_id.into(),
            kind: "receipt".into(),
            text: None,
            receipt: Some(receipt),
        });
        Ok(())
    }

    pub async fn personal_admin_set_trust(
        &self,
        id: &str,
        trust: AdminTrustTier,
    ) -> Result<PersonalAssistantView, String> {
        let _guard = self.personal_admin.admission.lock().await;
        self.change_assistant(id, |assistant| {
            assistant.admin_trust = trust;
            // The access level decides here, so an older app's Read only becomes exceptions to it.
            if assistant.workspace_config_version == Some(4) && trust == AdminTrustTier::ReadOnly {
                crate::alfred::policy::hold_deck(assistant, now())?;
            }
            Ok(())
        })?;
        Ok(PersonalAssistantView::from(&self.personal_get(id)?))
    }

    pub async fn personal_admin_execute(
        self: &Arc<Self>,
        id: &str,
        event_id: Option<String>,
        call: AdminToolCall,
    ) -> Result<AdminToolResult, String> {
        self.execute_admin_call(id, event_id, call, None).await
    }

    /// Only the worker can supply a claimed task. An event id from the
    /// public command is for display and never counts as permission.
    pub(crate) async fn execute_admin_call(
        self: &Arc<Self>,
        id: &str,
        event_id: Option<String>,
        call: AdminToolCall,
        claim: Option<(&str, &str)>,
    ) -> Result<AdminToolResult, String> {
        let _guard = self.personal_admin.admission.lock().await;
        // Persist the attempt before any side effect. A crash leaves an uncertain
        // receipt, so recovery does not silently claim success or replay a mutation.
        let mut receipt = self.change_assistant(id, |a| {
            if let Some((task_id, op_id)) = claim {
                check_admin_approval(a, task_id, op_id, event_id.as_deref(), &call)?;
                if a.admin_receipts.iter().any(|r| r.task_id.as_deref() == Some(task_id)) {
                    return Err("This approval has already been used.".into());
                }
            }
            let receipt = AdminReceipt {
                id: a.next_admin_receipt_id()?,
                tool: call.tool.clone(),
                event_id: event_id.clone(),
                task_id: claim.map(|(task_id, _)| task_id.to_owned()),
                summary: "Action started; outcome unconfirmed".into(),
                ok: false,
                at: now(),
                error: None,
                ui_target: None,
                undo: None,
                undone_at: None,
            };
            a.admin_receipts.push(receipt.clone());
            let excess = a.admin_receipts.len().saturating_sub(MAX_ADMIN_RECEIPTS);
            a.admin_receipts.drain(..excess);
            Ok(receipt)
        })?;
        let assistant = self.personal_get(id)?;
        let inactive = assistant.paused || assistant.archived_at.is_some();
        let outcome = match tool_risk(&call.tool) {
            Some(risk) if inactive && risk != AdminToolRisk::Read => {
                Err("This assistant is paused or archived".into())
            }
            Some(risk) if !may_request_admin(&assistant, risk) => {
                Err("The assistant's current access does not allow this action.".into())
            }
            Some(_) if claim.is_none() && call.approval_reason(&assistant).is_some() => {
                Err("This action needs your approval in the assistant conversation.".into())
            }
            Some(_) => self.run_admin_tool(id, &receipt.id, &call).await,
            None => Err("Unknown admin tool".into()),
        };
        let data = match outcome {
            Ok((data, summary, target, undo)) => {
                receipt.ok = true;
                receipt.summary = summary;
                receipt.ui_target = target;
                receipt.undo = undo;
                data
            }
            Err(error) => {
                if error == ASSIGN_PROJECT {
                    receipt.ui_target = Some(UiTarget::AssignProjects {
                        assistant_id: id.into(),
                    });
                }
                receipt.error = Some(error.clone());
                receipt.summary = error;
                Value::Null
            }
        };
        self.change_assistant(id, |a| {
            let saved = a
                .admin_receipts
                .iter_mut()
                .find(|r| r.id == receipt.id)
                .ok_or("Missing pending receipt")?;
            *saved = receipt.clone();
            Ok(())
        })?;
        if let Some(event_id) = event_id {
            self.emit(HostEvent::PersonalStream {
                assistant_id: id.into(),
                event_id,
                kind: "receipt".into(),
                text: None,
                receipt: Some(receipt.for_client()),
            });
        }
        Ok(AdminToolResult {
            ok: receipt.ok,
            data,
            receipt: receipt.for_client(),
        })
    }
}

type Outcome = (Value, String, Option<UiTarget>, Option<UndoPatch>);

/// The profile fields an edit changed, compared as Deck reads them.
fn changed_fields(before: &Value, after: &Value) -> String {
    let read = |saved: &Value| {
        serde_json::from_value::<apex_core::ParticipantConfig>(saved.clone())
            .and_then(serde_json::to_value)
            .unwrap_or_else(|_| saved.clone())
    };
    let (before, after) = (read(before), read(after));
    let keys: std::collections::BTreeSet<&String> = [&before, &after]
        .iter()
        .filter_map(|profile| profile.as_object())
        .flat_map(|fields| fields.keys())
        .collect();
    let changed: Vec<&str> = keys
        .into_iter()
        .filter(|key| before[key.as_str()] != after[key.as_str()])
        .map(String::as_str)
        .collect();
    changed.join(", ")
}

fn string(args: &Value, name: &str) -> Result<String, String> {
    args[name]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("Missing or invalid {name}"))
}

impl Host {
    async fn run_admin_tool(
        self: &Arc<Self>,
        owner: &str,
        receipt: &str,
        call: &AdminToolCall,
    ) -> Result<Outcome, String> {
        catalog::validate_call(call)?;
        let args = &call.args;
        let simple = |data, summary: &str| Ok((data, summary.into(), None, None));
        match call.tool.as_str() {
            "app.agent.list" => simple(self.agent_profile_list()?, "Listed saved agents"),
            "app.thread.list" => {
                let assistant = self.personal_get(owner)?;
                let rows = self.personal_visible_rooms(&assistant)?.into_iter()
                    .map(|target| json!({"id":target.thread,"title":target.title,"project":target.bound_project(),"readOnly":target.read_only(&assistant)})).collect();
                simple(Value::Array(rows), "Listed active threads")
            }
            "app.project.list" => simple(self.project_list()?, "Listed projects"),
            "app.thread.read" => {
                use crate::personal_worker::rooms::{can_auto_read_context, READ, STATUS};
                let id = string(args, "id")?;
                let assistant = self.personal_get(owner)?;
                let target = self.personal_room_operation_target(&assistant, &id, READ)?;
                // This direct adapter returns live status and the transcript.
                // Only the task-based adapter can request an approval.
                if ![READ, STATUS].into_iter().all(|tool| can_auto_read_context(&assistant, &target, tool, "")) {
                    return Err("Reading this thread requires permission.".into());
                }
                simple(self.room_state(id)?, "Read thread")
            }
            "app.settings.update" => self.admin_settings(&args["patch"]),
            "app.settings.code_mode" => {
                let enabled = args["enabled"].as_bool().ok_or("Missing enabled flag")?;
                self.admin_settings(&json!({"apexCodeMode":if enabled {"auto"}else{"off"}}))
            }
            "app.settings.reply_suggestions" => {
                let mode: crate::reply_suggestions::Mode =
                    serde_json::from_value(args["mode"].clone()).map_err(|e| e.to_string())?;
                self.admin_settings(&json!({(crate::reply_suggestions::SETTING):mode}))
            }
            "app.settings.get" => {
                simple(self.settings_load()?.unwrap_or(json!({})), "Read settings")
            }
            "app.assistant.list" => {
                let assistants = self
                    .personal_list()?
                    .into_iter()
                    .map(|a| json!({"id":a.id,"name":a.name,"paused":a.paused}))
                    .collect();
                simple(Value::Array(assistants), "Listed assistants")
            }
            "app.assistant.schedule_list" => {
                let a = self.personal_get(args["assistantId"].as_str().unwrap_or(owner))?;
                simple(json!(a.schedules), "Listed schedules")
            }
            "app.agent.create" | "app.agent.update" => {
                let profile = args.get("profile").ok_or("Missing profile")?.clone();
                let id = string(&profile, "id")?;
                let update = call.tool == "app.agent.update";
                let (session, before) = if update {
                    let clear: Option<Vec<AgentField>> =
                        serde_json::from_value(args["clear"].clone()).map_err(|e| e.to_string())?;
                    let (session, before) = self
                        .store()
                        .patch_admin_agent_profile(profile, &clear.unwrap_or_default())?;
                    (session, Some(before))
                } else {
                    self.store().save_admin_agent_profile(profile, false)?
                };
                let actual = session["profiles"]
                    .as_array()
                    .and_then(|rows| {
                        rows.iter().find(|p| {
                            p["id"]
                                .as_str()
                                .is_some_and(|key| key.eq_ignore_ascii_case(&id))
                        })
                    })
                    .cloned()
                    .ok_or("Missing saved agent")?;
                self.emit(HostEvent::SessionChanged(session));
                let target = UiTarget::Agents {
                    agent_id: Some(id.clone()),
                };
                let summary = match &before {
                    Some(before) => format!("Updated saved agent: {}", changed_fields(before, &actual)),
                    None => "Created saved agent".into(),
                };
                let undo = match before {
                    Some(profile) => UndoPatch::RestoreAgent {
                        profile,
                        replace: true,
                        expected: Some(actual.clone()),
                    },
                    None => UndoPatch::DeleteAgent {
                        id,
                        expected: actual.clone(),
                    },
                };
                Ok((actual, summary, Some(target), Some(undo)))
            }
            "app.agent.delete" => {
                let (session, profile) = self.store().delete_agent_profile(&string(args, "id")?)?;
                self.emit(HostEvent::SessionChanged(session));
                Ok((
                    Value::Null,
                    "Deleted saved agent".into(),
                    Some(UiTarget::Agents { agent_id: None }),
                    Some(UndoPatch::RestoreAgent {
                        profile,
                        replace: false,
                        expected: None,
                    }),
                ))
            }
            "app.assistant.pause" => {
                let target = args["assistantId"].as_str().unwrap_or(owner);
                let paused = args["paused"].as_bool().ok_or("Missing paused flag")?;
                let ack =
                    self.personal_pause(target, &format!("admin-{owner}-{receipt}"), paused)?;
                simple(json!(ack), "Updated assistant pause state")
            }
            "app.assistant.schedule_cancel" => {
                let target = args["assistantId"].as_str().unwrap_or(owner);
                let ack = self.personal_schedule_cancel(
                    target,
                    &format!("admin-{owner}-{receipt}"),
                    &string(args, "scheduleId")?,
                )?;
                simple(json!(ack), "Cancelled schedule")
            }
            "app.ui.focus_thread" | "app.ui.open_project" | "app.ui.open_settings" => {
                let target = match call.tool.as_str() {
                    "app.ui.focus_thread" => {
                        let thread_id = string(args, "id")?;
                        self.require_admin_thread(owner, &thread_id)?;
                        UiTarget::Thread { thread_id }
                    }
                    "app.ui.open_project" => UiTarget::Project {
                        path: string(args, "path")?,
                    },
                    _ => UiTarget::Settings {
                        hub: args["hub"].as_str().map(str::to_owned),
                    },
                };
                self.emit(HostEvent::UiNavigate {
                    target: target.clone(),
                    assistant_id: Some(owner.into()),
                });
                Ok((
                    Value::Null,
                    "Requested navigation".into(),
                    Some(target),
                    None,
                ))
            }
            tool if tool.starts_with("app.project.") => self.admin_project(owner, call),
            tool if tool.starts_with("app.thread.") => {
                self.admin_thread(owner, receipt, call).await
            }
            _ => Err("This operation is unavailable".into()),
        }
    }

    pub async fn personal_admin_undo(
        self: &Arc<Self>,
        owner: &str,
        id: &str,
    ) -> Result<AdminReceipt, String> {
        let _guard = self.personal_admin.admission.lock().await;
        let assistant = self.personal_get(owner)?;
        let receipt = assistant
            .admin_receipts
            .iter()
            .find(|r| r.id == id)
            .ok_or("Unknown receipt")?;
        if receipt.undone_at.is_some() {
            return Ok(receipt.for_client());
        }
        if !receipt.ok || effective_trust(&assistant) == AdminTrustTier::ReadOnly
            || assistant.paused || assistant.archived_at.is_some() {
            return Err("Cannot undo this action at the current trust tier".into());
        }
        if receipt.tool.starts_with("app.thread.") {
            if let Some(UiTarget::Thread { thread_id }) = &receipt.ui_target {
                self.require_admin_thread_write(owner, thread_id, receipt.tool == "app.thread.archive")?;
            }
        }
        let inverse = receipt.undo.as_ref().ok_or("This action has no undo")?;
        if !inverse.has_conflict_check() { return Err("This older receipt cannot verify the current state safely.".into()); }
        match inverse {
            UndoPatch::DeleteAgent { id, expected } => {
                let (session, _) = self.store().delete_admin_profile_if(id, Some(expected))?;
                self.emit(HostEvent::SessionChanged(session));
            }
            UndoPatch::RestoreAgent {
                profile,
                replace,
                expected,
            } => {
                let (session, _) = self.store().save_admin_profile_if(
                    profile.clone(),
                    *replace,
                    expected.as_ref(),
                    true,
                )?;
                self.emit(HostEvent::SessionChanged(session));
            }
            UndoPatch::RestoreThreadPin {
                id,
                previous,
                applied,
            } => {
                let (session, _) =
                    self.store()
                        .set_admin_thread_pin(id, *previous, Some(*applied))?;
                self.emit(HostEvent::SessionChanged(session));
            }
            UndoPatch::RestoreSettings { changes } => self.undo_settings(changes)?,
            UndoPatch::DeleteThread { id, expected_room: Some(room), expected_revision: Some(revision) } => {
                self.trash_unchanged_created_thread(id, room, *revision)?;
            }
            UndoPatch::RestoreThreadOptions { id, options, applied: Some(applied) } => {
                self.room_state(id.clone())?;
                self.change_room_options(id, |current| {
                    let policy_changed = options.policy != applied.policy;
                    let hops_changed = options.max_bot_hops != applied.max_bot_hops;
                    let emojis_changed = options.status_emojis != applied.status_emojis;
                    if (policy_changed && current.policy != applied.policy) || (hops_changed && current.max_bot_hops != applied.max_bot_hops) || (emojis_changed && current.status_emojis != applied.status_emojis) {
                        return Err("Thread options changed after this action".into());
                    }
                    Ok(apex_core::RoomOptions {
                        policy: if policy_changed { options.policy } else { current.policy },
                        max_bot_hops: if hops_changed { options.max_bot_hops } else { current.max_bot_hops },
                        status_emojis: if emojis_changed { options.status_emojis } else { current.status_emojis },
                    })
                }).await?;
            }
            UndoPatch::RestoreThreadMeta {
                id,
                title,
                archived,
                trashed,
                expected_revision,
            } => {
                let expected = Some(*expected_revision);
                if matches!(
                    receipt.tool.as_str(),
                    "app.thread.trash" | "app.thread.restore"
                ) {
                    self.room_set_trashed_if(id.clone(), *trashed, expected)?;
                } else if receipt.tool == "app.thread.rename" {
                    self.chat_update_meta_if(id.clone(), Some(title.clone()), None, None, expected)?;
                } else {
                    self.chat_update_meta_if(id.clone(), None, Some(*archived), None, expected)?;
                }
            }
            UndoPatch::RestoreProject { path, name, removed, expected_revision } => {
                let action = if *removed { "remove" } else if receipt.tool == "app.project.remove" { "add" } else { "rename" };
                self.store().change_project_checked(path.clone(), name.clone(), action, true, Some(*expected_revision))?;
                self.emit(HostEvent::ThreadCatalogChanged {});
            }
            _ => return Err("Unknown undo operation".into()),
        }
        self.change_assistant(owner, |a| {
            let r = a
                .admin_receipts
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or("Missing receipt")?;
            r.undone_at = Some(now());
            Ok(r.for_client())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::{PersonalAssistant, PersonalDocument};
    fn fixture(name: &str) -> (Arc<Host>, std::path::PathBuf) {
        let root =
            std::env::temp_dir().join(format!("admin-{name}-{}-{}", std::process::id(), now()));
        let host = Host::new(
            crate::HostPaths {
                data: root.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        let assistant:PersonalAssistant=serde_json::from_value(json!({"id":"a","name":"A","style":"","hostId":"h","profile":null,"allowedFolders":[],"paused":false,"revision":1,"createdAt":0,"counters":{"message":0,"event":0,"task":0,"decision":0},"messages":[],"events":[],"tasks":[]})).unwrap();
        assert_eq!(assistant.admin_trust, AdminTrustTier::Copilot);
        host.store()
            .save_personal(&PersonalDocument {
                version: 1,
                assistants: vec![assistant],
                extra: Default::default(),
            })
            .unwrap();
        (host, root)
    }

    #[tokio::test]
    async fn trust_tiers_gate_read_write_and_destructive_tools() {
        let (host, root) = fixture("profiles");
        // Isolate the legacy tier from Alfred's separate default Delete hold.
        host.change_assistant("a", |a| { a.policy = Some(Default::default()); Ok(()) }).unwrap();
        let run = |tool: &str, args: Value| {
            host.personal_admin_execute(
                "a",
                None,
                AdminToolCall {
                    tool: tool.into(),
                    args,
                },
            )
        };
        let profile =
            json!({"profile":{"id":"alpha","display_name":"Alpha","backend":{"kind":"scripted"}}});
        host.personal_admin_set_trust("a", AdminTrustTier::ReadOnly)
            .await
            .unwrap();
        assert!(!run("app.agent.create", profile.clone()).await.unwrap().ok);
        host.personal_admin_set_trust("a", AdminTrustTier::Copilot)
            .await
            .unwrap();
        let created = run("app.agent.create", profile.clone()).await.unwrap();
        assert!(created.ok);
        assert!(
            !run("app.agent.delete", json!({"id":"alpha"}))
                .await
                .unwrap()
                .ok
        );
        host.personal_admin_set_trust("a", AdminTrustTier::FullAdmin)
            .await
            .unwrap();
        let deleted = run("app.agent.delete", json!({"id":"alpha"}))
            .await
            .unwrap();
        assert!(deleted.ok);
        host.personal_admin_undo("a", &deleted.receipt.id)
            .await
            .unwrap();
        assert_eq!(
            host.agent_profile_list().unwrap()["profiles"][0],
            profile["profile"]
        );
        assert_eq!(host.personal_get("a").unwrap().admin_receipts.len(), 4);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn approve_and_claim(host: &Arc<Host>) -> crate::personal::PersonalTask {
        host.change_assistant("a", |a| {
            let decision = a.tasks.last().unwrap().decision.clone().unwrap();
            crate::personal_worker::decide(a, &decision.id, &decision.params_hash, true, "pe-2", "h", now())?;
            let task = a.tasks.last_mut().unwrap();
            task.status = crate::personal::TaskStatus::Running;
            task.receipts.push(serde_json::from_value(json!({
                "opId":"op", "paramsHash":decision.params_hash, "phase":"attempted", "startedAt":now()
            })).unwrap());
            Ok(task.clone())
        }).unwrap()
    }

    #[tokio::test]
    async fn versioned_admin_access_respects_exceptions_and_checks_one_exact_claim() {
        use crate::alfred::policy::{Ask, Policy};
        use crate::personal::{OpPhase, TaskStatus};
        let (host, root) = fixture("versioned-admin");
        host.change_assistant("a", |a| {
            a.workspace_config_version = Some(4);
            a.profile = Some(serde_json::from_value(json!({
                "id":"helper","display_name":"Helper","backend":{"kind":"scripted"},"access":"full"
            })).unwrap());
            a.admin_trust = AdminTrustTier::ReadOnly;
            a.policy = Some(Policy { always_ask: vec![Ask::Delete], ..Default::default() });
            Ok(())
        }).unwrap();
        let profile = json!({"profile":{"id":"alpha","display_name":"Alpha","backend":{"kind":"scripted"}}});
        assert!(call(&host, "app.agent.create", profile).await.ok);
        let delete = AdminToolCall { tool: "app.agent.delete".into(), args: json!({"id":"alpha"}) };
        assert!(!call(&host, &delete.tool, delete.args.clone()).await.ok);
        assert!(host.hold_admin_call("a", "pe-1", &delete).unwrap().is_some());
        let task = approve_and_claim(&host);
        assert!(task.decision.as_ref().unwrap().prompt.contains("Always ask"));
        let claim = Some((task.id.as_str(), "op"));
        let wrong = AdminToolCall { args: json!({"id":"other"}), ..delete.clone() };
        assert!(host.execute_admin_call("a", Some("pe-1".into()), wrong, claim).await.is_err());
        assert!(!call(&host, &delete.tool, delete.args.clone()).await.ok);
        assert_eq!(host.agent_profile_list().unwrap()["profiles"][0]["id"], "alpha");
        host.run_held_admin("a", &task.id, "op", task.operation.as_ref().unwrap()).await.unwrap();
        let settled = host.personal_get("a").unwrap();
        assert_eq!(settled.tasks[0].status, TaskStatus::Done);
        assert_eq!(settled.tasks[0].receipts[0].phase, OpPhase::Verified);
        assert!(host.agent_profile_list().unwrap()["profiles"].as_array().unwrap().is_empty());
        assert!(host.execute_admin_call("a", Some("pe-1".into()), delete, claim).await.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn ask_admin_holds_writes_and_read_only_rejects_them_even_with_old_full_trust() {
        let (host, root) = fixture("ask-admin");
        host.change_assistant("a", |a| {
            a.workspace_config_version = Some(4);
            a.profile = Some(serde_json::from_value(json!({
                "id":"helper","display_name":"Helper","backend":{"kind":"scripted"},"access":"ask"
            })).unwrap());
            a.admin_trust = AdminTrustTier::FullAdmin;
            a.policy = Some(Default::default());
            Ok(())
        }).unwrap();
        let write = AdminToolCall { tool: "app.settings.update".into(), args: json!({"patch":{"terminal":{"fontSize":18}}}) };
        assert!(call(&host, "app.settings.get", json!({})).await.ok);
        assert!(!call(&host, &write.tool, write.args.clone()).await.ok);
        assert!(host.hold_admin_call("a", "pe-1", &write).unwrap().unwrap().contains("Ask first"));
        let task = approve_and_claim(&host);
        let before = host.settings_load().unwrap();
        host.change_assistant("a", |a| {
            a.profile.as_mut().unwrap().access = apex_core::Access::Read;
            Ok(())
        }).unwrap();
        assert!(host.hold_admin_call("a", "pe-1", &write).is_err());
        assert!(!call(&host, &write.tool, write.args).await.ok);
        host.run_held_admin("a", &task.id, "op", task.operation.as_ref().unwrap()).await.unwrap();
        assert_eq!(host.personal_get("a").unwrap().tasks[0].status, crate::personal::TaskStatus::Failed);
        assert_eq!(host.settings_load().unwrap(), before);
        std::fs::remove_dir_all(root).unwrap();
    }

    async fn call(host: &Arc<Host>, tool: &str, args: Value) -> AdminToolResult {
        host.personal_admin_execute(
            "a",
            Some("pe-1".into()),
            AdminToolCall {
                tool: tool.into(),
                args,
            },
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn project_undo_respects_newer_edits_and_restores_removed_project_name() {
        let (host, root) = fixture("project-undo");
        host.personal_admin_set_trust("a", AdminTrustTier::FullAdmin).await.unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        let path = root.join("project").canonicalize().unwrap().to_string_lossy().into_owned();
        let add = call(&host, "app.project.add", json!({"path": path, "name":"Original"})).await;
        assert!(add.ok, "{:?}", add.receipt.error);
        let rename = call(&host, "app.project.rename", json!({"path":path, "name":"Apex"})).await;
        assert!(rename.ok);
        assert!(host.personal_admin_undo("a", &add.receipt.id).await.is_err());
        host.personal_admin_undo("a", &rename.receipt.id).await.unwrap();
        assert_eq!(host.store().project_list().unwrap()[0].name, "Original");
        assert!(!call(&host, "app.project.remove", json!({"path":path})).await.ok, "removing waits for the user under the default list");
        assert!(!host.store().project_list().unwrap()[0].removed);
        host.change_assistant("a", |a| { a.policy = Some(crate::alfred::policy::Policy { always_ask: vec![], ..Default::default() }); Ok(()) }).unwrap();
        let removed = call(&host, "app.project.remove", json!({"path":path})).await;
        let restored = call(&host, "app.project.add", json!({"path":path,"name":"New name"})).await;
        assert!(removed.ok && restored.ok);
        assert!(host.personal_admin_undo("a", &removed.receipt.id).await.is_err());
        host.personal_admin_undo("a", &restored.receipt.id).await.unwrap();
        let entry = host.store().project_list().unwrap().remove(0);
        assert_eq!(entry.name, "Original");
        assert!(entry.removed);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_thread_and_project_receipts_load_without_offering_an_unguarded_undo() {
        for value in [json!({"kind":"deleteThread","id":"q"}),
            json!({"kind":"restoreThreadOptions","id":"q","options":{"policy":"mention","max_bot_hops":0}}),
            json!({"kind":"renameProject","path":"/project","name":"old"})] {
            let patch: UndoPatch = serde_json::from_value(value).unwrap();
            assert!(!patch.has_conflict_check());
        }
    }

    #[tokio::test]
    async fn guarded_thread_undo_preserves_later_options_and_messages() {
        use apex_core::{RoomOptions, TurnPolicy};
        let (host, root) = fixture("thread-undo");
        std::fs::write(root.join("host-id"), "h").unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        let project = root.join("project").canonicalize().unwrap();
        host.store().save_session(&json!({"version":1,"workspaces":[{"id":"w","path":project}]})).unwrap();
        host.change_assistant("a", |a| {
            a.projects = serde_json::from_value(json!([{"project":{"workspaceId":"w","hostId":"h","cwd":project},"tools":"full"}])).unwrap();
            a.allowed_folders = vec![project.to_string_lossy().into_owned()];
            Ok(())
        }).unwrap();
        let create = |id: &'static str| call(&host, "app.thread.create", json!({"id":id,"cwd":project,"options":{"policy":"mention","max_bot_hops":0}}));
        let unused = create("unused").await;
        assert!(unused.ok, "{:?}", unused.receipt.error);
        host.personal_admin_undo("a", &unused.receipt.id).await.unwrap();
        assert!(host.store().chat_meta("unused").unwrap().unwrap().trashed_at.is_some());

        let used = create("used").await;
        let configure = || call(&host, "app.thread.configure", json!({"id":"used","options":{"policy":"everyone","max_bot_hops":0}}));
        let options = configure().await;
        assert!(options.ok, "{:?}", options.receipt.error);
        assert!(host.personal_admin_undo("a", &used.receipt.id).await.is_err(), "the empty room has been reconfigured");
        host.room_set_options("used".into(), RoomOptions { policy: TurnPolicy::Everyone, max_bot_hops: Some(3), ..Default::default() }).await.unwrap();
        host.personal_admin_undo("a", &options.receipt.id).await.unwrap();
        let latest = host.store().room("used").unwrap().unwrap().snapshot.options;
        assert_eq!(latest, RoomOptions { policy: TurnPolicy::Mention, max_bot_hops: Some(3), ..Default::default() });
        let again = configure().await;
        host.room_set_options("used".into(), latest).await.unwrap();
        assert!(host.personal_admin_undo("a", &again.receipt.id).await.is_err());
        assert_eq!(host.store().room("used").unwrap().unwrap().snapshot.options, latest);

        let conversation = create("conversation").await;
        host.room_post("conversation".into(), "A later message to retain".into()).await.unwrap();
        assert!(host.personal_admin_undo("a", &conversation.receipt.id).await.is_err());
        assert!(host.store().chat_meta("conversation").unwrap().unwrap().trashed_at.is_none());
        assert_eq!(host.store().room("conversation").unwrap().unwrap().snapshot.transcript[0].text, "A later message to retain");
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while host.maintenance.try_begin("teardown".into(),60_000,0,||Ok(())).is_err() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn settings_deep_merge_and_undo_preserve_sibling_fields() {
        let (host, root) = fixture("settings");
        host.settings_save(json!({"terminal":{"fontSize":12,"scrollback":100}}))
            .unwrap();
        let result = call(
            &host,
            "app.settings.update",
            json!({"patch":{"terminal":{"fontSize":18}}}),
        )
        .await;
        assert!(result.ok);
        assert_eq!(
            host.settings_load().unwrap().unwrap()["terminal"],
            json!({"fontSize":18,"scrollback":100})
        );
        host.settings_save(json!({"terminal":{"fontSize":18,"scrollback":250}}))
            .unwrap();
        host.personal_admin_undo("a", &result.receipt.id)
            .await
            .unwrap();
        assert_eq!(
            host.settings_load().unwrap().unwrap()["terminal"],
            json!({"fontSize":12,"scrollback":250})
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn chat_creation_keeps_project_scope_without_an_execution_folder() {
        let (host, root) = fixture("chat-create");
        std::fs::write(root.join("host-id"), "h").unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        let project = root.join("project").canonicalize().unwrap();
        host.store().save_session(&json!({"workspaces":[{"id":"w","path":project}]})).unwrap();
        host.change_assistant("a", |a| {
            a.projects = serde_json::from_value(json!([{"project":{"workspaceId":"w","hostId":"h","cwd":project},"tools":"full"}])).unwrap();
            a.allowed_folders = vec![project.to_string_lossy().into_owned()];
            Ok(())
        }).unwrap();
        let created = call(&host, "app.thread.create", json!({"id":"chat","kind":"chat","title":"Chat QA"})).await;
        assert!(created.ok, "{:?}", created.receipt.error);
        let saved = host.store().room("chat").unwrap().unwrap();
        assert!(saved.snapshot.kind.is_chat());
        assert!(saved.cwd.is_none());
        assert!(call(&host, "app.thread.read", json!({"id":"chat"})).await.ok);
        // Native chats can be read. A pane's workspace ID cannot grant write authority.
        host.chat_create("unbound".into(), None, vec![], Default::default()).unwrap();
        host.store().save_session(&json!({"workspaces":[{"id":"w","path":project},{"id":"alias","path":project}],"panes":[{"kind":"chat","id":"unbound","workspaceId":"w"}]})).unwrap();
        assert!(call(&host, "app.thread.read", json!({"id":"unbound"})).await.ok);
        assert!(!call(&host, "app.thread.rename", json!({"id":"unbound","title":"Denied"})).await.ok);
        // Matching folder text under a different exact project is insufficient.
        host.change_assistant("a", |a| { a.projects[0].project.workspace_id = "alias".into(); Ok(()) }).unwrap();
        assert!(!call(&host, "app.thread.read", json!({"id":"chat"})).await.ok);
        host.change_assistant("a", |a| { a.projects[0].project.workspace_id = "w".into(); Ok(()) }).unwrap();
        let listed = call(&host, "app.thread.list", json!({})).await;
        assert!(listed.data.as_array().unwrap().iter().any(|row| row["id"] == "chat" && row["readOnly"] == false));
        assert!(listed.data.as_array().unwrap().iter().any(|row| row["id"] == "unbound" && row["readOnly"] == true && row["project"].is_null()));
        let renamed = call(&host, "app.thread.rename", json!({"id":"chat","title":"Renamed"})).await;
        assert!(renamed.ok, "{:?}", renamed.receipt.error);
        let mut preview = host.personal_get("a").unwrap();
        // The client receipt only advertises availability. Recent Actions checks the stored patch.
        let receipt = preview.admin_receipts.iter().find(|r| r.id == renamed.receipt.id).unwrap().clone();
        preview.workspace_config_version = Some(4);
        preview.profile = Some(serde_json::from_value(json!({
            "id":"helper","display_name":"Helper","backend":{"kind":"scripted"},"access":"ask"
        })).unwrap());
        preview.projects[0].tools = crate::personal_workspace::ProjectTools::Ask;
        assert_eq!(host.admin_undo_refusal(&preview, &receipt), None);
        preview.profile.as_mut().unwrap().access = apex_core::Access::Full;
        preview.projects[0].tools = crate::personal_workspace::ProjectTools::Full;
        preview.allowed_folders.clear();
        assert!(host.admin_undo_refusal(&preview, &receipt).is_some());
        host.personal_admin_undo("a", &renamed.receipt.id).await.unwrap();
        assert!(host.personal_admin_undo("a", &created.receipt.id).await.is_err(), "a later metadata revision invalidates the original undo");
        let unused = call(&host, "app.thread.create", json!({"id":"unused-chat","kind":"chat"})).await;
        assert!(unused.ok, "{:?}", unused.receipt.error);
        host.personal_admin_undo("a", &unused.receipt.id).await.unwrap();
        assert!(host.store().chat_meta("unused-chat").unwrap().unwrap().trashed_at.is_some());

        let rejected = call(&host, "app.thread.create", json!({"id":"chat-cwd","kind":"chat","cwd":project})).await;
        assert!(!rejected.ok);
        assert!(host.store().room("chat-cwd").unwrap().is_none());
        host.store().fail_next_room_save();
        let failed = call(&host, "app.thread.create", json!({"id":"interrupted","kind":"chat"})).await;
        assert!(!failed.ok);
        assert!(host.store().room("interrupted").unwrap().is_none());
        host.chat_create("interrupted".into(), None, vec![], Default::default()).unwrap();
        assert!(call(&host, "app.thread.read", json!({"id":"interrupted"})).await.ok);
        assert!(!call(&host, "app.thread.rename", json!({"id":"interrupted","title":"Denied"})).await.ok);
        // Editable catalog metadata cannot opt a native chat into scope.
        let path = host.store().root().join("chat-meta-v1.json");
        let mut metadata: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        metadata["unbound"] = json!({"assistantProject":{"hostId":"h","workspaceId":"w","cwd":project}});
        std::fs::write(path, serde_json::to_vec(&metadata).unwrap()).unwrap();
        assert!(!call(&host, "app.thread.rename", json!({"id":"unbound","title":"Denied"})).await.ok);
        let scoped = call(&host, "app.thread.create", json!({"id":"scoped","kind":"chat"})).await;
        assert!(scoped.ok, "{:?}", scoped.receipt.error);
        host.change_assistant("a", |a| { a.projects[0].tools = crate::personal_workspace::ProjectTools::Ask; Ok(()) }).unwrap();
        assert!(!call(&host, "app.thread.rename", json!({"id":"scoped","title":"Denied"})).await.ok);
        host.change_assistant("a", |a| { a.allowed_folders.clear(); Ok(()) }).unwrap();
        assert!(call(&host, "app.thread.read", json!({"id":"scoped"})).await.ok);
        let listed = call(&host, "app.thread.list", json!({})).await;
        assert!(listed.data.as_array().unwrap().iter().any(|row| {
            row["id"] == "chat" && row["project"]["workspaceId"] == "w" && row["readOnly"] == true
        }), "revoking the folder keeps the thread visible and removes write access");
        host.change_assistant("a", |a| { a.projects.clear(); Ok(()) }).unwrap();
        assert!(!call(&host, "app.thread.read", json!({"id":"scoped"})).await.ok);
        assert!(!call(&host, "app.thread.create", json!({"id":"unassigned","kind":"chat"})).await.ok);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn agent_rename_undo_restores_the_whole_profile() {
        let (host, root) = fixture("agent-rename");
        let original = json!({"id":"opus","display_name":"Opussy","persona":"Always write tests first.","access":"full",
            "effort":"high","voice":"bf_emma","future":42,
            "appearance":{"seed":"pattern-1","color":"#60a5fa","later":1},"media":{"quality":"high","later":true},
            "backend":{"kind":"agent","tool":"claude_code","model":"opus"}});
        // Seeded directly: only the native editor may save a Full access agent.
        host.store().save_session(&json!({"version":1,"profiles":[original]})).unwrap();
        let saved = || host.store().session().unwrap().unwrap()["profiles"][0].clone();
        let renamed = call(&host, "app.agent.update", json!({"profile":{"id":"opus","display_name":"Opal"}})).await;
        assert!(renamed.ok, "{:?}", renamed.receipt.error);
        let mut expected = original.clone();
        expected["display_name"] = json!("Opal");
        assert_eq!(saved(), expected);
        host.personal_admin_undo("a", &renamed.receipt.id).await.unwrap();
        assert_eq!(saved(), original);

        let cleared = call(&host, "app.agent.update", json!({"profile":{"id":"opus"},"clear":["voice","effort"]})).await;
        assert!(cleared.ok, "{:?}", cleared.receipt.error);
        assert!(saved().get("voice").is_none() && saved().get("effort").is_none());
        host.personal_admin_undo("a", &cleared.receipt.id).await.unwrap();
        assert_eq!(saved(), original);
        for (name, key, value) in [("appearance", "color", "#a3e635"), ("media", "quality", "low")] {
            let mut profile = json!({"id":"opus"});
            profile[name][key] = json!(value);
            let edited = call(&host, "app.agent.update", json!({"profile":profile})).await;
            assert!(edited.ok, "{:?}", edited.receipt.error);
            let mut expected = original.clone();
            expected[name][key] = json!(value);
            assert_eq!(saved(), expected);
            host.personal_admin_undo("a", &edited.receipt.id).await.unwrap();
            assert_eq!(saved(), original);
        }
        for args in [
            json!({"profile":{"id":"opus","future":1}}),
            json!({"profile":{"id":"opus"},"clear":["access"]}),
            json!({"profile":{"display_name":"Opal"}}),
        ] {
            assert!(!call(&host, "app.agent.update", args).await.ok);
        }
        assert_eq!(saved(), original);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn agent_edit_summary_names_what_changed() {
        let (host, root) = fixture("agent-summary");
        assert!(call(&host, "app.agent.create", json!({"profile":{"id":"maya","display_name":"Maya","persona":"p","backend":{"kind":"scripted"}}})).await.ok);
        let edited = call(&host, "app.agent.update", json!({"profile":{"id":"maya","display_name":"May","effort":"high","persona":null}})).await;
        assert!(edited.ok, "{:?}", edited.receipt.error);
        assert_eq!(edited.receipt.summary, "Updated saved agent: display_name, effort");
        let same = call(&host, "app.agent.update", json!({"profile":{"id":"maya","persona":null}})).await;
        assert!(!same.ok);
        assert_eq!(same.receipt.summary, "Nothing changed. To empty a field, list it in clear.");
        assert!(same.receipt.undo.is_none());
        assert!(host.personal_admin_undo("a", &same.receipt.id).await.is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn chat_creation_selects_an_exact_project_and_delivers_its_initial_message() {
        let (host, root) = fixture("chat-project-selector");
        std::fs::write(root.join("host-id"), "h").unwrap();
        let mut projects = Vec::new();
        for id in ["one", "two"] {
            std::fs::create_dir(root.join(id)).unwrap();
            projects.push(json!({"project":{"hostId":"h","workspaceId":id,"cwd":root.join(id).canonicalize().unwrap()},"tools":"full"}));
        }
        host.store().save_session(&json!({"workspaces":projects.iter().map(|p| json!({"id":p["project"]["workspaceId"],"path":p["project"]["cwd"]})).collect::<Vec<_>>()})).unwrap();
        host.change_assistant("a", |a| {
            a.projects = serde_json::from_value(json!(projects)).unwrap();
            a.allowed_folders = projects.iter().map(|p| p["project"]["cwd"].as_str().unwrap().into()).collect();
            Ok(())
        }).unwrap();
        assert!(call(&host, "app.agent.create", json!({"profile":{"id":"maya","display_name":"Maya","backend":{"kind":"scripted"}}})).await.ok);
        assert!(!call(&host, "app.thread.create", json!({"id":"ambiguous-chat","kind":"chat"})).await.ok);
        let created = call(&host, "app.thread.create", json!({"id":"chat-two","kind":"chat","project":projects[1]["project"],"agents":["@maya"],"initialMessage":"@maya Please check the release."})).await;
        assert!(created.ok, "{:?}", created.receipt.error);
        assert!(created.data.get("sendError").is_none(), "{:?}", created.data);
        let saved = host.store().room("chat-two").unwrap().unwrap();
        assert!(saved.cwd.is_none());
        assert_eq!(saved.snapshot.transcript.iter().filter(|m| m.text == "@maya Please check the release.").count(), 1);
        let target = host.personal_room_target(&host.personal_get("a").unwrap(), "chat-two").unwrap();
        assert_eq!(target.project.workspace_id, "two");
        let duplicate = call(&host, "app.thread.create", json!({"id":"chat-two","kind":"chat","project":projects[0]["project"]})).await;
        assert!(!duplicate.ok);
        assert_eq!(host.personal_room_target(&host.personal_get("a").unwrap(), "chat-two").unwrap().project.workspace_id, "two");
        host.room_stop("chat-two".into(), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn thread_lifecycle_emits_ui_navigate_and_supports_undo() {
        let (host, root) = fixture("threads");
        std::fs::write(root.join("host-id"), "h").unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        let project = root.join("project").canonicalize().unwrap();
        host.store()
            .save_session(&json!({"version":1,"workspaces":[{"id":"w","path":project}]}))
            .unwrap();
        let denied = call(&host, "app.thread.create", json!({"id":"qa","cwd":project})).await;
        assert!(!denied.ok);
        assert!(matches!(
            denied.receipt.ui_target,
            Some(UiTarget::AssignProjects { .. })
        ));
        assert!(host.store().room("qa").unwrap().is_none());
        host.change_assistant("a", |a| {
            a.projects = serde_json::from_value(
                json!([{"project":{"workspaceId":"w","hostId":"h","cwd":project},"tools":"full"}]),
            )
            .unwrap();
            a.allowed_folders = vec![project.to_string_lossy().into_owned()];
            Ok(())
        })
        .unwrap();
        host.personal_admin_set_trust("a", AdminTrustTier::FullAdmin)
            .await
            .unwrap();
        assert!(
            call(
                &host,
                "app.agent.create",
                json!({"profile":{"id":"maya","display_name":"Maya","backend":{"kind":"scripted"}}})
            )
            .await
            .ok
        );
        let mut events = host.events().subscribe();
        let result = call(
            &host,
            "app.thread.create",
            json!({"id":"qa","title":"QA","cwd":project,"agents":["@maya"]}),
        )
        .await;
        assert!(result.ok, "{:?}", result.receipt.error);
        assert_eq!(
            host.store()
                .room("qa")
                .unwrap()
                .unwrap()
                .snapshot
                .participants[0]
                .id
                .as_str(),
            "maya"
        );
        let mut navigation = false;
        let mut stream = false;
        while let Ok(e) = events.try_recv() {
            match e.event {
                HostEvent::UiNavigate {
                    target: UiTarget::Thread { thread_id },
                    ..
                } => navigation |= thread_id == "qa",
                HostEvent::PersonalStream { event_id, .. } => stream |= event_id == "pe-1",
                _ => {}
            }
        }
        assert!(navigation && stream);
        let renamed = call(
            &host,
            "app.thread.rename",
            json!({"id":"qa","title":"QA 2"}),
        )
        .await;
        host.personal_admin_undo("a", &renamed.receipt.id)
            .await
            .unwrap();
        assert_eq!(host.store().chat_meta("qa").unwrap().unwrap().title, "QA");
        let archived = call(&host, "app.thread.archive", json!({"id":"qa"})).await;
        assert!(archived.ok);
        host.personal_admin_undo("a", &archived.receipt.id).await.unwrap();
        assert!(!host.store().chat_meta("qa").unwrap().unwrap().archived);
        let trashed = call(&host, "app.thread.trash", json!({"id":"qa"})).await;
        host.personal_admin_undo("a", &trashed.receipt.id)
            .await
            .unwrap();
        assert!(host
            .store()
            .chat_meta("qa")
            .unwrap()
            .unwrap()
            .trashed_at
            .is_none());
        let sam = serde_json::from_value(json!({"id":"sam","display_name":"Sam","backend":{"kind":"scripted"}})).unwrap();
        host.room_add_participant("qa".into(), sam).await.unwrap();
        let recipients = host.admin_recipients("a", "qa", "@sam please check", &Value::Null).unwrap();
        assert_eq!(recipients, vec![apex_core::ParticipantId::new("sam")]);
        assert!(host.admin_recipients("a", "qa", "please check", &Value::Null).is_err());
        assert!(host.admin_recipients("a", "qa", "please check", &json!(["unassigned"])).is_err());
        assert!(validate_call(&AdminToolCall {
            tool: "app.thread.send".into(),
            args: json!({"id":"qa","text":"please check","agentId":"sam"}),
        }).is_err());
        host.change_assistant("a", |a| { a.projects.clear(); Ok(()) }).unwrap();
        let denied = call(&host, "app.ui.focus_thread", json!({"id":"qa"})).await;
        assert!(!denied.ok);
        assert!(matches!(denied.receipt.ui_target, Some(UiTarget::AssignProjects { .. })));
        // Opening a work thread takes its first checkpoint in the background.
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while host.maintenance.try_begin("teardown".into(), 60_000, 0, || Ok(())).is_err() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("checkpoint writer did not finish");
        std::fs::remove_dir_all(root).unwrap();
    }
}
