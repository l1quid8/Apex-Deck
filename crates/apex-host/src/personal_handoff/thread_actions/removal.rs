use super::*;
use crate::personal::MAX_MESSAGES;
use crate::personal_task_lifecycle::{LifecycleInput, TaskRef};

pub(crate) const REMOVE_WORK: &str = "delegated.removeFromAlfred";
const NAME: &str = "Which finished request do you mean?";
const ORIGINAL: &str = "I can’t verify a single original message where you could restore that request.";

pub(crate) fn removal_subject(text: &str) -> Option<String> {
    let words = text.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let words = ["can you ", "could you ", "would you "]
        .iter()
        .find_map(|start| words.strip_prefix(*start))
        .unwrap_or(&words);
    let words = words.strip_prefix("please ").unwrap_or(words);
    let rest = ["remove ", "hide ", "delete "]
        .iter()
        .find_map(|start| words.strip_prefix(*start))?;
    let subject = rest.strip_suffix(" from alfred")?.trim();
    Some(subject.to_owned())
}

impl Host {
    pub(in crate::personal_handoff) fn resolve_alfred_removal(
        &self,
        a: &PersonalAssistant,
        event: &str,
        proposed_thread: Option<&str>,
    ) -> Result<ThreadAction, String> {
        let (text, _) = Self::handoff_human_text(a, event)?;
        let human = crate::personal_handoff::language::authored_words(&text);
        if human.is_empty() || human != text.trim() {
            return Err(NAME.into());
        }
        let direct = removal_subject(human);
        let subject = direct.as_deref().unwrap_or_default();
        let noun = subject.strip_prefix("the ").unwrap_or(subject);
        let noun = noun.strip_prefix("finished ").unwrap_or(noun);
        let title = ["request for ", "job for ", "task for ", "work on "]
            .iter()
            .find_map(|prefix| noun.strip_prefix(*prefix))
            .unwrap_or(subject)
            .trim_matches(['“', '”', '"']);
        let current = subject.strip_prefix("this ").or_else(|| subject.strip_prefix("that "));
        let referenced = if matches!(subject, "this" | "it" | "that")
            || current.is_some_and(|s| matches!(s.strip_prefix("finished ").unwrap_or(s), "request" | "task" | "job" | "work")) {
            let request = a.messages.iter().rposition(|m| m.role == "human" && m.event_id.as_deref() == Some(event)).ok_or(NAME)?;
            let prior = a.messages[..request].last().filter(|m| {
                m.at > a.conversation_from && m.role == "assistant" && m.kind == "result"
                    && m.legacy.is_none() && m.card.is_none()
            });
            Some(prior.and_then(|m| m.task_id.as_ref()).ok_or(NAME)?)
        } else {
            None
        };
        let catalog = Catalog::new(self, a)?;
        let selected = if direct.is_none() {
            let id = proposed_thread.filter(|s| !s.trim().is_empty()).ok_or(NAME)?;
            let room = catalog.get(id)?;
            Some((room.title.to_lowercase(), self.delegation_project(&room.project).to_lowercase()))
        } else {
            None
        };
        let tasks = self.assistant_tasks.list(None).map_err(|e| e.to_string())?;
        let mut choices = tasks.iter().filter_map(|task| {
            if !assistant_tasks::owned_by_assistant(task, &a.id, &a.host_id)
                || referenced.is_some_and(|id| id != &task.id) {
                return None;
            }
            let thread = task.execution_thread_id.as_ref()?;
            let room = catalog.get(thread).ok()?;
            let project = self.delegation_project(&room.project);
            let matches = match &selected {
                Some((name, workspace)) => room.title.to_lowercase() == *name && project.to_lowercase() == *workspace,
                None => referenced.is_some() || room.title.to_lowercase() == title
                    || format!("{} in {project}", room.title).to_lowercase() == title,
            };
            (room.task_id == task.id && matches).then_some((task, thread, room, project))
        });
        let (task, thread, room, project_name) = choices.next().ok_or(NAME)?;
        if proposed_thread.is_some_and(|id| id != thread) || choices.next().is_some() || project_name.chars().any(char::is_control)
            || room.title.chars().any(char::is_control) {
            return Err(NAME.into());
        }
        if !room.assigned || !permitted(a, rooms::TRASH) {
            return Err(UNAVAILABLE.into());
        }
        check_policy(a, &room.project, rooms::TRASH, std::slice::from_ref(thread))?;
        if room.revision != task.revision || !assistant_tasks::can_remove(task, self.checkout_owners().contains(&task.id)) {
            return Err("Finish or cancel the work first. I’ve left the request in Alfred.".into());
        }
        self.require_task_operation_stopped(&task.id)?;
        self.require_idle_review(task)?;
        let lineage = task.lineage.as_ref().ok_or(ORIGINAL)?;
        let source = &lineage.source_event_id;
        if source.is_empty() || tasks.iter().any(|other| other.id != task.id && other.lineage.as_ref()
            .is_some_and(|l| l.assistant == lineage.assistant && l.source_event_id == *source)) {
            return Err(ORIGINAL.into());
        }
        let mut messages = a.messages.iter().rev().filter(|m| m.at > a.conversation_from &&
            m.role == "human" && m.kind == "chat" && m.legacy.is_none() && m.card.is_none()
            && m.outside.is_none() && m.task_id.is_none() && m.event_id.as_ref() == Some(source));
        let original = messages.next().ok_or(ORIGINAL)?;
        if original.text != task.original_request || messages.next().is_some()
            || !a.messages.iter().rev().take(MAX_MESSAGES - 3).any(|m| m.id == original.id) {
            return Err(ORIGINAL.into());
        }
        Ok(ThreadAction {
            assistant_id: a.id.clone(), host_id: a.host_id.clone(), tool: REMOVE_WORK.into(),
            argv: vec![thread.clone()], task_id: task.id.clone(), task_revision: task.revision,
            metadata_revision: room.metadata_revision, title: room.title, project_name,
            agent_name: None, agent_access: None, removes_original: false,
            fingerprint: serde_json::to_string(&(source, &original.id)).map_err(|e| e.to_string())?,
        })
    }

    pub(in crate::personal_handoff) async fn remove_alfred_work(
        self: &std::sync::Arc<Self>,
        action: &ThreadAction,
        expected_revision: u64,
    ) -> Result<(), String> {
        let result = self.personal_task_lifecycle(LifecycleInput {
            expected_host_id: Some(action.host_id.clone()),
            assistant_id: action.assistant_id.clone(),
            expected_revision,
            action: "delete".into(),
            task: Some(TaskRef {source:"delegated".into(), task_id:action.task_id.clone(), revision:Some(action.task_revision)}),
            expected_deleted: vec![], tasks: vec![],
        }).await?;
        let receipt = result["assistant"]["delegatedWork"].as_array()
            .and_then(|rows| rows.iter().find(|r| r["taskId"] == action.task_id));
        if !receipt.is_some_and(|r| r["deleted"] == true && r["revision"].as_u64().is_some_and(|revision| revision > action.task_revision)) {
            return Err("Check your original message before trying again.".into());
        }
        Ok(())
    }
}
