//! Host wiring for `merged_task_folders`: every few minutes, close the task
//! folders whose pull request merged while no workflow was watching them.
use super::*;

use crate::merged_task_folders::{self, Merge};
use crate::task_branches::{Close, Closed, TaskFolder};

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

    /// Whether `agent` has a turn running in `thread` right now.
    fn working_in(&self, thread: &str, agent: &str) -> bool {
        self.handle(thread).is_ok_and(|handle| handle.live.lock().unwrap().view.active.contains(agent))
    }

    async fn sweep_merged_folders(self: &Arc<Self>) {
        // Without the workflows, every folder would look unwatched.
        let (Ok(folders), Ok(watched)) = (self.task_branches.all(), self.thread_git.workflows()) else { return };
        for folder in merged_task_folders::unwatched(folders, &watched) {
            if self.working_in(&folder.thread, &folder.agent) {
                continue;
            }
            match self.folder_merge(&folder).await {
                Ok(Some(merge)) => self.close_merged_folder(folder, merge).await,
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

    async fn close_merged_folder(&self, folder: TaskFolder, merge: Merge) {
        // A turn may have started while GitHub answered.
        if self.working_in(&folder.thread, &folder.agent) {
            return;
        }
        let (branches, data) = (Arc::clone(&self.task_branches), self.paths.data.clone());
        let (thread, agent, branch) = (folder.thread, folder.agent, folder.branch);
        let why = Close::Merged { head: merge.head, result_oid: Some(merge.oid) };
        let closed = tokio::task::spawn_blocking(move || branches.close(&data, &thread, &agent, why)).await;
        match closed.map_err(|e| e.to_string()).and_then(|closed| closed) {
            Ok(Closed::Removed) => eprintln!("[apex-deck] removed the merged task folder for {branch}"),
            Ok(Closed::Kept { path, why }) => eprintln!("[apex-deck] kept the merged task folder {} without its build output: {why}", path.display()),
            Err(why) => eprintln!("[apex-deck] could not close the merged task folder for {branch}: {why}"),
        }
    }
}
