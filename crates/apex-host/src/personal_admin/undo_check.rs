//! Whether `personal_admin_undo` would accept a receipt right now. It mirrors
//! the checks there without applying anything.

use super::*;
use crate::personal::PersonalAssistant;
use crate::Host;

impl Host {
    /// `None` when undo would go through, else why not, in plain words.
    pub(crate) fn admin_undo_refusal(&self, assistant: &PersonalAssistant, receipt: &AdminReceipt) -> Option<String> {
        if assistant.paused || assistant.archived_at.is_some() {
            return Some(format!("{} is paused", assistant.name));
        }
        if crate::personal_admin::effective_trust(assistant) == AdminTrustTier::ReadOnly
            || (assistant.workspace_config_version == Some(4)
                && assistant.profile.as_ref().is_none_or(|p| p.access == apex_core::Access::Read))
        {
            return Some("Access is Read only".into());
        }
        let Some(patch) = receipt.undo.as_ref().filter(|p| p.has_conflict_check()) else {
            return Some(match receipt.tool.as_str() {
                "app.thread.send" => "Already sent",
                "app.thread.stop" => "Already ran",
                _ => "Can't be undone",
            }.into());
        };
        if let (true, Some(UiTarget::Thread { thread_id })) = (receipt.tool.starts_with("app.thread."), &receipt.ui_target) {
            let writable = self.personal_scoped_room(assistant, thread_id, receipt.tool == "app.thread.archive")
                .is_ok_and(|(room, _)| room.tools == crate::personal_workspace::ProjectTools::Full);
            if !writable {
                return Some("Can't be undone from here".into());
            }
        }
        (!self.admin_undo_unchanged(patch).unwrap_or(false)).then(|| "Changed since".into())
    }

    /// Whether what the action left behind is still as it left it.
    fn admin_undo_unchanged(&self, patch: &UndoPatch) -> Result<bool, String> {
        let session = || Ok::<_, String>(self.store().session()?.unwrap_or_default());
        let profile = |id: &str| -> Result<Option<Value>, String> {
            Ok(session()?["profiles"].as_array().and_then(|rows| {
                rows.iter().find(|p| p["id"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(id))).cloned()
            }))
        };
        let meta = |id: &str| self.store().chat_meta(id);
        Ok(match patch {
            UndoPatch::DeleteAgent { id, expected } => profile(id)?.as_ref() == Some(expected),
            UndoPatch::RestoreAgent { profile: saved, replace, expected } => {
                let current = profile(saved["id"].as_str().unwrap_or_default())?;
                current.is_some() == *replace && expected.as_ref().is_none_or(|e| current.as_ref() == Some(e))
            }
            UndoPatch::RestoreThreadPin { id, applied, .. } => session()?["panes"].as_array().is_some_and(|panes| {
                panes.iter().any(|p| p["id"] == id.as_str() && p["kind"] == "chat"
                    && p["hostId"].as_str().is_none_or(|h| h == "local")
                    && p["pinned"].as_bool().unwrap_or(false) == *applied)
            }),
            UndoPatch::RestoreSettings { changes } => {
                let settings = self.settings_load()?.unwrap_or_else(|| serde_json::json!({}));
                changes.iter().all(|change| change.still_applied(&settings))
            }
            UndoPatch::DeleteThread { id, expected_room: Some(signature), expected_revision: Some(revision) } => {
                match (meta(id)?, self.store().room(id)?) {
                    (Some(meta), Some(saved)) => meta.metadata_revision == *revision
                        && crate::storage::created_room_signature(saved.cwd.as_deref(), &saved.snapshot, &meta)? == *signature,
                    _ => false,
                }
            }
            UndoPatch::RestoreThreadOptions { id, options, applied: Some(applied) } => {
                self.store().room(id)?.is_some_and(|saved| {
                    let current = saved.snapshot.options;
                    (options.policy == applied.policy || current.policy == applied.policy)
                        && (options.max_bot_hops == applied.max_bot_hops || current.max_bot_hops == applied.max_bot_hops)
                        && (options.status_emojis == applied.status_emojis || current.status_emojis == applied.status_emojis)
                })
            }
            UndoPatch::RestoreThreadMeta { id, expected_revision, .. } => {
                meta(id)?.is_some_and(|m| m.metadata_revision == *expected_revision)
            }
            UndoPatch::RestoreProject { path, expected_revision, .. } => {
                self.store().project_list()?.iter().any(|p| &p.path == path && p.revision == *expected_revision)
            }
            _ => false,
        })
    }
}
