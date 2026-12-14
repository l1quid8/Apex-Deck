//! Host wiring for `merged_task_folders`: every few minutes, close the task
//! folders whose pull request merged while no workflow was watching them.
use super::*;

use crate::merged_task_folders::{self, Merge};
use crate::task_branches::{Close, TaskFolder};

impl Host {
    pub(super) fn start_merged_folder_sweep(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(merged_task_folders::EVERY).await;
                let Some(host) = weak.upgrade() else { break };
                let Ok(_maintenance) = host.maintenance.enter() else { continue };
                host.sweep_merged_folders().await;
            }
        });
    }

    async fn sweep_merged_folders(self: &Arc<Self>) {
        // Without the workflows, every folder would look unwatched.
        let (Ok(folders), Ok(watched)) = (self.task_branches.all(), self.thread_git.workflows()) else { return };
        for folder in merged_task_folders::unwatched(folders, &watched) {
            // A background command may be building in it with no turn running.
            if self.command_wake.has_for(&folder.thread, &folder.agent) {
                continue;
            }
            match self.folder_merge(&folder).await {
                Ok(Some(merge)) => {
                    if let Err(why) = self.close_merged_folder(folder.clone(), merge).await {
                        eprintln!("[apex-deck] could not close the merged task folder for {}: {why}", folder.branch);
                    }
                }
                Ok(None) => {}
                Err(why) => eprintln!("[apex-deck] could not check {} for a merge: {why}", folder.branch),
            }
        }
    }

    /// The merged pull request at the folder's current commit, if there is one.
    async fn folder_merge(&self, folder: &TaskFolder) -> Result<Option<Merge>, String> {
        let data = &self.paths.data;
        let head = crate::git_changes::run(data, &folder.path, "git", &["rev-parse", "HEAD"]).await?;
        let repo = format!("github.com/{}", folder.repo);
        let raw = crate::git_changes::run(
            data,
            &folder.root,
            "gh",
            &["pr", "list", "--repo", &repo, "--base", "main", "--head", &folder.branch, "--state", "all", "--json", merged_task_folders::FIELDS],
        )
        .await?;
        merged_task_folders::merged_at_head(&raw, head.trim())
    }

    /// Close the folder under the same guard the closed-PR path uses: the
    /// thread's checkout held exclusively and nothing running in the thread.
    /// Anything busy leaves the folder for the next sweep. The thread hears
    /// what happened in a Deck note, as it does after a watched merge.
    async fn close_merged_folder(self: &Arc<Self>, folder: TaskFolder, merge: Merge) -> Result<(), String> {
        let thread = folder.thread.clone();
        // Cheap early exits only. On a closed thread the room isn't loaded
        // yet, so these two can't see its state. The real guarantee is the
        // exclusive checkout lock and the busy checks below, taken after the
        // room is open. finish_closed_pr uses the same order.
        if self.refuse_moved_chat(&thread).is_err() || self.active_runner(&thread)? {
            return Ok(());
        }
        if !self.rooms.lock().unwrap().contains_key(&thread) {
            self.open_saved_room(&thread)?;
        }
        let handle = self.handle(&thread)?;
        let closed = {
            let Ok(_checkout) = handle.checkout_action.try_write() else { return Ok(()) };
            if handle.runtime.busy() || self.command_wake.has_for(&thread, &folder.agent) {
                return Ok(());
            }
            let (branches, data, agent) = (Arc::clone(&self.task_branches), self.paths.data.clone(), folder.agent.clone());
            let (thread, why) = (thread.clone(), Close::Merged { head: merge.head.clone(), result_oid: Some(merge.oid.clone()) });
            tokio::task::spawn_blocking(move || branches.close(&data, &thread, &agent, why)).await.map_err(|e| e.to_string())??
        };
        let note = merged_task_folders::note(&folder, &merge, &closed);
        self.deck_note(&thread, note).await
    }
}
