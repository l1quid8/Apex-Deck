//! Host wiring for `merged_task_folders`: every few minutes, close the task
//! folders whose pull request merged while no workflow was watching them, then
//! free build output if the disk is still low.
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
                host.free_low_disk(crate::low_disk::is_low, std::time::SystemTime::now()).await;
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
        let raw = crate::project_process::signed_in_gh(data, &merged_task_folders::listing(folder)?).await?;
        merged_task_folders::merged_at_head(&raw, head.trim())
    }

    /// While a task folder's disk is `low`, remove build output from folders
    /// nobody is working in, asking again before each one.
    async fn free_low_disk(self: &Arc<Self>, low: impl Fn(&std::path::Path) -> bool, now: std::time::SystemTime) {
        let Ok(folders) = self.task_branches.all() else { return };
        for folder in folders {
            if !low(&folder.path) || !crate::low_disk::settled(&folder.path, now) {
                continue;
            }
            let (data, path) = (self.paths.data.clone(), folder.path.clone());
            match self.while_idle(&folder, move || crate::task_branches::drop_build_output(&data, &path)).await {
                Ok(Some(true)) => eprintln!("[apex-deck] the disk is low, so the build output in {} was removed", folder.path.display()),
                Ok(_) => {}
                Err(why) => eprintln!("[apex-deck] could not free space in {}: {why}", folder.path.display()),
            }
        }
    }

    /// Run `work` on the folder under the same guard the closed-PR path uses:
    /// the thread's checkout held exclusively and nothing running in the
    /// thread. None when anything is busy, for the next sweep to try again.
    async fn while_idle<T: Send + 'static>(self: &Arc<Self>, folder: &TaskFolder, work: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, String> {
        let thread = &folder.thread;
        // Cheap early exits only. On a closed thread the room isn't loaded
        // yet, so these two can't see its state. The real guarantee is the
        // exclusive checkout lock and the busy checks below, taken after the
        // room is open. finish_closed_pr uses the same order.
        if self.refuse_moved_chat(thread).is_err() || self.active_runner(thread)? {
            return Ok(None);
        }
        if !self.rooms.lock().unwrap().contains_key(thread) {
            self.open_saved_room(thread)?;
        }
        let handle = self.handle(thread)?;
        let Ok(_checkout) = handle.checkout_action.try_write() else { return Ok(None) };
        if handle.runtime.busy() || self.command_wake.has_for(thread, &folder.agent) {
            return Ok(None);
        }
        tokio::task::spawn_blocking(work).await.map(Some).map_err(|e| e.to_string())
    }

    /// Close the folder while its thread is idle. The thread hears what
    /// happened in a Deck note, as it does after a watched merge.
    async fn close_merged_folder(self: &Arc<Self>, folder: TaskFolder, merge: Merge) -> Result<(), String> {
        let (branches, data) = (Arc::clone(&self.task_branches), self.paths.data.clone());
        let (thread, agent) = (folder.thread.clone(), folder.agent.clone());
        let why = Close::Merged { head: merge.head.clone(), result_oid: Some(merge.oid.clone()) };
        let Some(closed) = self.while_idle(&folder, move || branches.close(&data, &thread, &agent, why)).await? else { return Ok(()) };
        let note = merged_task_folders::note(&folder, &merge, &closed?);
        self.deck_note(&folder.thread, note).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_branches::fixture::{git, Repo};
    use crate::HostPaths;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_low_disk_takes_build_output_only_from_idle_settled_folders() {
        let repo = Repo::new();
        let exclude = std::path::PathBuf::from(repo.root()).join(".git/info/exclude");
        std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        std::fs::write(&exclude, "target\n").unwrap();
        let host = crate::test_support::isolated_host_assuming_verified_ui(
            HostPaths { data: repo.data.path().into(), downloads: None },
            tokio::runtime::Handle::current(),
        );
        let bot = serde_json::from_value(serde_json::json!({
            "id": "a", "display_name": "a", "access": "read",
            "backend": {"kind": "open_ai_compatible", "base_url": "http://127.0.0.1:9/v1", "model": "m"}
        }))
        .unwrap();
        host.room_create("t".into(), vec![bot], RoomOptions::default(), Some(repo.root().to_str().unwrap().into())).unwrap();
        let folder = host.task_branches.start(repo.data.path(), repo.root(), None, "t", "a", "fix/built", None).unwrap().folder.path;
        std::fs::create_dir_all(folder.join("target/debug")).unwrap();
        std::fs::write(folder.join("target/debug/apex-daemon"), "binary").unwrap();
        std::fs::write(folder.join("unsaved.txt"), "work in progress").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(2 * 60 * 60);

        host.free_low_disk(|_| false, later).await;
        assert!(folder.join("target").is_dir(), "there is room");
        host.free_low_disk(|_| true, std::time::SystemTime::now()).await;
        assert!(folder.join("target").is_dir(), "built just now");
        {
            let handle = host.handle("t").unwrap();
            let _turn = handle.checkout_action.read().await;
            host.free_low_disk(|_| true, later).await;
            assert!(folder.join("target").is_dir(), "a turn holds the checkout");
        }
        host.free_low_disk(|_| true, later).await;
        assert!(!folder.join("target").exists());
        assert!(folder.join("unsaved.txt").is_file());
        assert_eq!(git(&folder, &["rev-parse", "--abbrev-ref", "HEAD"]), "fix/built");
        assert!(host.task_branches.get("t", "a").unwrap().is_some(), "the task goes on");
    }
}
