use super::{
    can_remove, can_stop, is_deleted, owned_by_assistant, AssistantTasks, Document, TaskStatus,
};
use crate::personal::PersonalAssistant;
use crate::personal_workspace::AssistantRef;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DelegatedWork<'a> {
    task_id: &'a str,
    source_event_id: &'a str,
    revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    execution_thread_id: Option<&'a str>,
    status: TaskStatus,
    can_stop: bool,
    can_remove: bool,
    deleted: bool,
}

impl AssistantTasks {
    pub(crate) fn attach_personal_work(
        &self,
        assistants: &mut [PersonalAssistant],
        host: Option<&str>,
        active: &HashSet<String>,
    ) -> Result<(), String> {
        let document = self.inner.document.lock().unwrap();
        for assistant in assistants {
            document.attach_work(assistant, host, active)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn purged_for_assistant(&self, assistant: &AssistantRef) -> Vec<String> {
        self.inner
            .document
            .lock()
            .unwrap()
            .purged_for_assistant(assistant)
    }
}

impl Document {
    fn purged_for_assistant(&self, assistant: &AssistantRef) -> Vec<String> {
        self.purged_tasks
            .iter()
            .filter(|(_, lineage)| &lineage.assistant == assistant)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn attach_work(
        &self,
        assistant: &mut PersonalAssistant,
        host: Option<&str>,
        active: &HashSet<String>,
    ) -> Result<(), String> {
        let owner = AssistantRef {
            assistant_id: assistant.id.clone(),
            host_id: assistant.host_id.clone(),
        };
        let purged = self.purged_for_assistant(&owner);
        let mut snapshot =
            !purged.is_empty() || assistant.extra.contains_key("taskLifecycleRevision");
        let mut requests = HashMap::new();
        let mut reports = HashSet::new();
        for m in &assistant.messages {
            if m.at <= assistant.conversation_from || m.legacy.is_some() || m.card.is_some() {
                continue;
            }
            if m.role == "human" && m.kind == "chat" && m.task_id.is_none() && m.outside.is_none() {
                if let Some(id) = m.event_id.as_deref() {
                    requests.insert(id, m.text.as_str());
                }
            } else if let Some(id) = m.task_id.as_deref() {
                reports.insert(id);
            }
        }

        let mut deleted = Vec::new();
        let mut links = Vec::new();
        for (id, task) in &self.tasks {
            let Some(lineage) = task.lineage.as_ref() else {
                continue;
            };
            if lineage.assistant != owner || id != &task.id {
                continue;
            }
            snapshot = true;
            if is_deleted(task) {
                let mut summary = task.clone();
                if let Some(data) = summary.result_data.as_mut().and_then(Value::as_object_mut) {
                    data.remove("diff");
                    data.remove("reviewDiff");
                }
                deleted.push(summary);
            }

            let source = lineage.source_event_id.as_str();
            if host != Some(assistant.host_id.as_str())
                || !owned_by_assistant(task, &assistant.id, &assistant.host_id)
                || source.is_empty()
                || task.announcement_gate.as_ref().is_some_and(|gate| {
                    gate.released_at_ms.is_none()
                        || gate.source_event_id != source
                        || gate.assistant_id != assistant.id
                })
                || (requests.get(source).copied() != Some(task.original_request.as_str())
                    && !reports.contains(id.as_str()))
            {
                continue;
            }
            let execution_thread_id = task.execution_thread_id.as_deref().filter(|thread| {
                self.executions
                    .get(*thread)
                    .is_some_and(|entry| entry.matches_task(task, thread))
            });
            links.push(DelegatedWork {
                task_id: id,
                source_event_id: source,
                revision: task.revision,
                execution_thread_id,
                status: task.status,
                can_stop: can_stop(task),
                can_remove: can_remove(task, active.contains(id)),
                deleted: is_deleted(task),
            });
        }
        if snapshot {
            assistant
                .extra
                .insert("taskLifecycleSnapshotRevision".into(), json!(self.revision));
        }
        if !links.is_empty() {
            assistant.extra.insert(
                "delegatedWork".into(),
                serde_json::to_value(links).map_err(|e| e.to_string())?,
            );
        }
        if !deleted.is_empty() {
            assistant.extra.insert(
                "deletedDelegatedTasks".into(),
                serde_json::to_value(deleted).map_err(|e| e.to_string())?,
            );
        }
        if !purged.is_empty() {
            assistant
                .extra
                .insert("purgedDelegatedTaskIds".into(), json!(purged));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant_tasks::{
        AssistantLineage, AssistantTask, HandoffPreparation, TaskDestination, TaskMode, TaskOwner,
    };
    use crate::authority_file::VersionedDocument;
    use crate::personal::{
        tests::delivery_machine, OutsideSource, PersonalAssistantView, PersonalDocument,
    };
    use crate::personal_workspace::ProjectRef;
    use std::{path::PathBuf, sync::Arc};

    fn delegation(label: &str) -> (Arc<crate::Host>, PathBuf, String, AssistantTask) {
        let (host, root, id) = delivery_machine(label);
        let source = host
            .personal_send(&id, "mac:inspect", "Inspect this")
            .unwrap()
            .event_id;
        let project = ProjectRef {
            host_id: "original".into(),
            workspace_id: "w".into(),
            cwd: root.to_string_lossy().into_owned(),
        };
        let owner = TaskOwner {
            host_id: "local".into(),
            workspace_id: project.workspace_id.clone(),
            cwd: project.cwd.clone(),
            conversation_id: "parent".into(),
        };
        let input = HandoffPreparation {
            request_id: "inspect".into(),
            batch_id: "batch".into(),
            owner,
            revision: 1,
            original_request: "Inspect this".into(),
            brief: "Private brief".into(),
            destination: TaskDestination {
                thread_id: Some("parent".into()),
                workers: vec!["worker".into()],
                new_thread: false,
                new_thread_title: None,
            },
            mode: TaskMode::ReadOnly,
            review_criteria: vec![],
            context: None,
            lineage: Some(AssistantLineage {
                assistant: AssistantRef {
                    host_id: "original".into(),
                    assistant_id: id.clone(),
                },
                project,
                source_event_id: source,
                delegation_id: "d".into(),
            }),
        };
        let task = host.assistant_tasks.prepare_handoff(input).unwrap();
        (host, root, id, task)
    }

    #[tokio::test]
    async fn live_work_and_deleted_summaries_share_one_ephemeral_ledger_revision() {
        let (host, root, id, task) = delegation("linked-lifecycle");
        let tasks = &host.assistant_tasks;
        let listed = || {
            let record = host.personal_get(&id).unwrap();
            let view = serde_json::to_value(PersonalAssistantView::from(&record)).unwrap();
            assert_eq!(
                view["taskLifecycleSnapshotRevision"],
                tasks.snapshot_revision()
            );
            view
        };
        let lineage = task.lineage.as_ref().unwrap();
        assert_eq!(
            listed()["delegatedWork"],
            json!([{
                "taskId":task.id, "sourceEventId":lineage.source_event_id, "revision":task.revision,
                "status":"proposed", "canStop":true, "canRemove":false, "deleted":false
            }])
        );
        let bound = tasks
            .bind_execution(
                &task.id,
                task.revision,
                &task.owner,
                "child".into(),
                task.mode,
                Some(
                    json!({"diff":"private","reviewDiff":"secret","executionPath":task.owner.cwd}),
                ),
            )
            .unwrap();
        assert_eq!(listed()["delegatedWork"][0]["executionThreadId"], "child");
        tasks.tombstone_execution("child").unwrap();
        assert!(listed()["delegatedWork"][0]
            .get("executionThreadId")
            .is_none());
        let settled = tasks
            .transition(
                &task.id,
                bound.revision,
                &task.owner,
                TaskStatus::Cancelled,
                None,
            )
            .unwrap();
        let run = Arc::new(crate::assistant_service::AssistantRun::new());
        host.assistant_runs
            .lock()
            .unwrap()
            .insert(task.id.clone(), Arc::clone(&run));
        assert_eq!(listed()["delegatedWork"][0]["canRemove"], false);
        run.finished
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let gate = host.checkout_gate(&root);
        gate.restore_hold(task.id.clone()).unwrap();
        assert_eq!(listed()["delegatedWork"][0]["canRemove"], false);
        gate.release(&task.id);
        assert_eq!(listed()["delegatedWork"][0]["canRemove"], true);
        let deleted = tasks
            .lifecycle(&task.id, settled.revision, &task.owner, false)
            .unwrap();
        let view = listed();
        assert_eq!(view["delegatedWork"][0]["revision"], deleted.revision);
        assert_eq!(
            view["deletedDelegatedTasks"][0]["revision"],
            deleted.revision
        );
        assert_eq!(view["delegatedWork"][0]["deleted"], true);
        assert_eq!(view["delegatedWork"][0]["canStop"], false);
        assert_eq!(view["delegatedWork"][0]["canRemove"], false);
        let mut document = host.store().personal().unwrap().unwrap();
        document.assistants = host.personal_list().unwrap();
        document.assistants[0]
            .extra
            .insert("taskLifecycleRevision".into(), json!(12));
        host.store().save_personal(&document).unwrap();
        let saved =
            PersonalDocument::read_from(&host.store().root().join("personal-assistants.json"))
                .unwrap();
        assert!(!saved.has_work_views());
        assert_eq!(saved.assistants[0].extra["taskLifecycleRevision"], 12);
        tasks
            .purge_deleted(&lineage.assistant, std::slice::from_ref(&task.id))
            .unwrap();
        let view = listed();
        assert_eq!(view["purgedDelegatedTaskIds"], json!([task.id]));
        assert!(view.get("delegatedWork").is_none() && view.get("deletedDelegatedTasks").is_none());
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn only_current_verified_source_or_direct_report_can_link_a_local_job() {
        let (host, root, id, task) = delegation("linked-source");
        let shown = || {
            host.personal_get(&id)
                .unwrap()
                .extra
                .contains_key("delegatedWork")
        };
        assert!(shown());
        let source = task.lineage.as_ref().unwrap().source_event_id.clone();
        host.change_assistant(&id, |a| {
            a.conversation_from = a.messages.last().unwrap().at;
            a.post(
                "assistant",
                "chat",
                task.original_request.clone(),
                None,
                Some(source.clone()),
                a.conversation_from + 1,
            );
            Ok(())
        })
        .unwrap();
        assert!(!shown());
        host.change_assistant(&id, |a| {
            a.post_outside(
                OutsideSource::Report,
                "Finished".into(),
                Some(source),
                a.conversation_from + 2,
            );
            let report = a.messages.last_mut().unwrap();
            report.kind = "result".into();
            report.task_id = Some(task.id.clone());
            Ok(())
        })
        .unwrap();
        assert!(shown());
        std::fs::write(root.join("host-id"), "different").unwrap();
        assert!(!shown());
        std::fs::write(root.join("host-id"), "original").unwrap();
        let mutate = |alter: fn(&mut AssistantTask)| {
            let mut document = host.assistant_tasks.inner.document.lock().unwrap();
            let row = document.tasks.get_mut(&task.id).unwrap();
            *row = task.clone();
            alter(row);
        };
        mutate(|t| t.owner.host_id = "other".into());
        assert!(!shown());
        mutate(|t| t.lineage.as_mut().unwrap().assistant.assistant_id = "other".into());
        assert!(!shown());
        mutate(|t| t.lineage.as_mut().unwrap().project.workspace_id = "other".into());
        assert!(!shown());
        mutate(|t| t.lineage.as_mut().unwrap().project.host_id = "other".into());
        assert!(!shown());
        mutate(|_| {});
        assert!(shown());
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }
}
