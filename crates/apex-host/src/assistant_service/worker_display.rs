use super::{task_start_prompt, AssistantTask};
use crate::assistant_tasks::{owned_by_assistant, ExecutionEntry};
use apex_core::{Message, Speaker};

impl AssistantTask {
    pub(crate) fn worker_opening_request(
        &self,
        entry: &ExecutionEntry,
        room: &str,
        cwd: Option<&str>,
        message: &Message,
    ) -> Option<String> {
        let lineage = self.lineage.as_ref()?;
        if message.seq != 0
            || message.speaker != Speaker::Human
            || message.origin.is_some()
            || message.client_message_id.is_some()
            || message.reply_to_client_message_id.is_some()
            || lineage.source_event_id.is_empty()
            || self.attempts.is_empty()
            || self.original_request.trim().is_empty()
            || !entry.matches_room(self, room, cwd)
            || !owned_by_assistant(
                self,
                &lineage.assistant.assistant_id,
                &lineage.assistant.host_id,
            )
            || lineage.project.cwd != self.owner.cwd
            || self.linked_project_request()
            || message.text != task_start_prompt(self)
        {
            return None;
        }
        Some(self.original_request.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant_tasks::TaskMode;
    use crate::personal_handoff::thread_actions::tests::{fixture_with_attempt, teardown};
    use serde_json::json;

    #[tokio::test]
    async fn worker_opening_requires_exact_prompt_and_verified_room() {
        let (host, root, _, task) = fixture_with_attempt("worker-display", TaskMode::ReadOnly);
        let entry = host.assistant_tasks.execution("thread").unwrap().unwrap();
        let request = |job: &AssistantTask, message: &Message| {
            job.worker_opening_request(&entry, "thread", Some(&task.owner.cwd), message)
        };
        let opening: Message = serde_json::from_value(json!({
            "seq":0,"originSeq":0,"speaker":{"kind":"human"},"text":task_start_prompt(&task)
        }))
        .unwrap();
        assert_eq!(request(&task, &opening).as_deref(), Some("Private request"));
        let mut copy = opening.clone();
        copy.seq = 2;
        assert_eq!(request(&task, &copy), None);
        copy.seq = 0;
        copy.client_message_id = Some("human-followup".into());
        assert_eq!(request(&task, &copy), None);
        let mut attachment = opening.clone();
        attachment.text.push_str("\n[Attached file: proposal.txt]");
        assert_eq!(request(&task, &attachment), None);
        let mut changed = task.clone();
        changed.execution_thread_id = Some("another".into());
        assert_eq!(request(&changed, &opening), None);
        changed = task.clone();
        changed.lineage = None;
        assert_eq!(request(&changed, &opening), None);
        changed = task.clone();
        changed.result_data.as_mut().unwrap()["delegationContext"] =
            json!([{"source":"projectRequest"}]);
        let mut linked = opening;
        linked.text = task_start_prompt(&changed);
        assert_eq!(request(&changed, &linked), None);
        teardown(host, root).await;
    }
}
