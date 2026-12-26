//! Source supplied by the design editor is inert evidence. Nothing here opens
//! the submitted filenames, resolves a machine, or selects a worker.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesignContext {
    pub host: String,
    pub cwd: String,
    pub design_path: String,
    pub page_id: String,
    pub artboard_id: Option<String>,
    pub selection: Option<Value>,
    pub dirty: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicitly_attached: bool,
    pub files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attachments: BTreeMap<String, DesignAttachment>,
}

#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesignAttachment {
    pub name: String,
    pub sha256: String,
}

impl DesignContext {
    pub(crate) fn available_to(&self, assistant: &crate::personal::PersonalAssistant) -> bool {
        self.host == assistant.host_id && (self.explicitly_attached || assistant.projects.iter().any(|binding|
            binding.tools != crate::personal_workspace::ProjectTools::Off
                && binding.project.host_id == self.host && binding.project.cwd == self.cwd
        ))
    }

    pub(crate) fn validate(&self, host_id: &str, dir: &Path) -> Result<(), String> {
        if self.host != host_id
            || self.cwd.is_empty()
            || self.design_path.is_empty()
            || !self.files.contains_key(&self.design_path)
        {
            return Err(
                "The design snapshot is missing its source machine, folder or manifest.".into(),
            );
        }
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > 4 * 1024 * 1024 {
            return Err("The design snapshot index exceeds 4 MiB.".into());
        }
        for (path, attachment) in &self.attachments {
            if !self.files.contains_key(path)
                || crate::export::safe_file_name(&attachment.name)? != attachment.name
                || attachment.sha256.len() != 64
                || !attachment.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("The design attachment index is invalid.".into());
            }
            attachment.read(dir)?;
        }
        Ok(())
    }

    /// Alfred reads the selection first. A large design uses the remaining
    /// context budget for its selected board; the worker still gets every file.
    pub(crate) fn preview(&self, max_chars: usize, dir: &Path) -> String {
        let mut header = json!({
            "designPath":self.design_path, "cwd": self.cwd, "pageId": self.page_id,
            "artboardId": self.artboard_id, "selection": self.selection, "dirty": self.dirty,
        })
        .to_string();
        let source_for = |path: &String| {
            self.attachments
                .get(path)
                .and_then(|a| a.read(dir).ok())
                .and_then(|bytes| String::from_utf8(bytes).ok())
        };
        let manifest = source_for(&self.design_path);
        let board_file = manifest
            .as_ref()
            .or_else(|| self.files.get(&self.design_path))
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|manifest| {
                manifest["artboards"]
                    .as_array()?
                    .iter()
                    .find(|board| board["id"].as_str() == self.artboard_id.as_deref())?
                    .get("file")?
                    .as_str()
                    .map(str::to_owned)
            });
        let board_path = board_file.map(|name| {
            self.design_path
                .rsplit_once('/')
                .map_or_else(|| name.clone(), |(folder, _)| format!("{folder}/{name}"))
        });
        let mut files = self.files.iter().collect::<Vec<_>>();
        files.sort_by_key(|(path, _)| {
            (
                Some(path.as_str()) != board_path.as_deref(),
                **path != self.design_path,
            )
        });
        for (path, source) in files {
            header.push_str(&format!("\nFile {path}\n"));
            let remaining = max_chars.saturating_sub(header.chars().count());
            let pinned = source_for(path);
            header.extend(pinned.as_ref().unwrap_or(source).chars().take(remaining));
            if header.chars().count() >= max_chars {
                return format!(
                    "{}\n[Preview limited to the assistant context budget.]",
                    header.chars().take(max_chars).collect::<String>()
                );
            }
        }
        header
    }

    pub(crate) fn evidence(&self) -> Value {
        let mut evidence = json!(self);
        let hashes: BTreeMap<_, _> = self
            .files
            .iter()
            .map(|(path, source)| {
                (
                    path,
                    self.attachments.get(path).map_or_else(
                        || format!("{:x}", Sha256::digest(source.as_bytes())),
                        |a| a.sha256.clone(),
                    ),
                )
            })
            .collect();
        evidence["revision"] = json!(format!("{:x}", Sha256::digest(json!(hashes).to_string())));
        evidence["sha256"] = json!(hashes);
        evidence
    }
}

/// Recheck saved evidence at delivery as tasks can predate explicit attachments.
pub(crate) fn worker_can_read(snapshot: &Value, host: &str, cwd: &str) -> bool {
    snapshot["host"].as_str() == Some(host)
        && (snapshot["cwd"].as_str() == Some(cwd) || snapshot["explicitlyAttached"] == true)
}

pub(crate) fn task_can_read(snapshot: &Value, task: &crate::assistant_tasks::AssistantTask) -> bool {
    let Some(lineage) = &task.lineage else { return false };
    let project = &lineage.project;
    // A coordinator can store the local route alias. The delegation lineage
    // carries the authenticated machine identity captured during preparation.
    project.workspace_id == task.owner.workspace_id && project.cwd == task.owner.cwd
        && (task.owner.host_id == "local" || task.owner.host_id == project.host_id)
        && worker_can_read(snapshot, &project.host_id, &project.cwd)
}

impl DesignAttachment {
    pub(crate) fn read(&self, dir: &Path) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let name = crate::export::safe_file_name(&self.name)?;
        let path = dir.join(name);
        let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > crate::host::MAX_ATTACHMENT as u64 {
            return Err("Design attachment is not a bounded regular file.".into());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| {
                f.take(crate::host::MAX_ATTACHMENT as u64 + 1)
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| e.to_string())?;
        if format!("{:x}", Sha256::digest(&bytes)) != self.sha256 {
            return Err("The saved design attachment no longer matches its revision.".into());
        }
        Ok(bytes)
    }
}

impl crate::host::Host {
    /// Copy only attachments from the owning assistant's verified event. The
    /// destination room can read its own attachments in an isolated checkout.
    pub(crate) fn design_worker_files(
        &self,
        task: &crate::assistant_tasks::AssistantTask,
        room: &str,
    ) -> Result<String, String> {
        let Some(context) = task
            .result_data
            .as_ref()
            .and_then(|d| d["delegationContext"].as_array())
            .and_then(|entries| entries.iter().find_map(|e| e.get("designSnapshot")))
            .filter(|e| e.get("attachments").is_some() && task_can_read(e, task))
        else {
            return Ok(String::new());
        };
        let lineage = task
            .lineage
            .as_ref()
            .ok_or("Missing design handoff owner.")?;
        let assistant = match self.resolve_task_owner_in(None, task).map_err(|b| b.message())? {
            crate::personal_remote::DelegatedOwner::Local(assistant) => assistant,
            crate::personal_remote::DelegatedOwner::Remote(_) => {
                return Err("Design attachments require the owning assistant on this machine.".into());
            }
        };
        let source = assistant
            .events
            .iter()
            .find(|e| e.id == lineage.source_event_id)
            .and_then(|e| match &e.source {
                crate::personal::EventSource::Human { view_context, .. } => {
                    view_context.as_ref()?.design.as_ref()
                }
                _ => None,
            })
            .ok_or("The original design handoff event is unavailable.")?;
        if source.evidence() != *context {
            return Err("The design handoff revision changed.".into());
        }
        let from = self.attachment_dir(&assistant.id)?;
        let to = self.attachment_dir(room)?;
        let mut paths = BTreeMap::new();
        for (file, attachment) in &source.attachments {
            let bytes = attachment.read(&from)?;
            let name = format!("design-{}.txt", attachment.sha256);
            let existing = DesignAttachment {
                name: name.clone(),
                sha256: attachment.sha256.clone(),
            };
            let saved = if existing.read(&to).is_ok() {
                to.join(name)
            } else {
                crate::export::write_new(&to, &name, &bytes)?
            };
            paths.insert(file, saved);
        }
        Ok(format!("\n\nRead the frozen design files from these thread attachments (original filename to absolute path):\n{}", json!(paths)))
    }
}
