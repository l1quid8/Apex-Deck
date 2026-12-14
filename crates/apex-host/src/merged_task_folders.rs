//! Task folders whose pull request merged while no workflow watched it.
//!
//! The PR watcher follows one workflow per thread. When a second task starts
//! in the same thread, or the person merges on GitHub after the thread moved
//! on, the earlier task's folder is never closed and its build output stays
//! on disk. This sweep finds those folders and closes them as merged, which
//! removes the folder when nothing in it is missing from the merge.

use crate::task_branches::TaskFolder;
use crate::thread_git::Workflow;
use serde::Deserialize;
use std::time::Duration;

pub const EVERY: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, PartialEq, Eq)]
pub struct Merge {
    pub head: String,
    pub oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    state: String,
    head_ref_oid: String,
    is_cross_repository: bool,
    merge_commit: Option<Oid>,
}
#[derive(Deserialize)]
struct Oid {
    oid: String,
}

/// The fields `gh pr list --json` must return for [`merged_at_head`].
pub const FIELDS: &str = "state,headRefOid,isCrossRepository,mergeCommit";

/// The merged pull request whose head is the folder's own `head`. None while
/// any same-repository pull request on the branch is still open, so a branch
/// whose name was reused is never closed against its older merge.
pub fn merged_at_head(raw: &str, head: &str) -> Result<Option<Merge>, String> {
    let pulls: Vec<Listed> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let pulls: Vec<Listed> = pulls.into_iter().filter(|pr| !pr.is_cross_repository).collect();
    if pulls.iter().any(|pr| pr.state == "OPEN") {
        return Ok(None);
    }
    Ok(pulls
        .into_iter()
        .filter(|pr| pr.state == "MERGED" && pr.head_ref_oid == head)
        .find_map(|pr| pr.merge_commit.map(|c| Merge { head: pr.head_ref_oid, oid: c.oid })))
}

/// Folders no active workflow follows. The PR watcher closes the others.
pub fn unwatched(folders: Vec<TaskFolder>, watched: &[(String, Workflow)]) -> Vec<TaskFolder> {
    let keys: Vec<(&str, &str, &str)> = watched.iter().map(|(room, w)| (room.as_str(), w.branch.as_str(), w.repo.as_str())).collect();
    unwatched_by(folders, &keys)
}

fn unwatched_by(folders: Vec<TaskFolder>, watched: &[(&str, &str, &str)]) -> Vec<TaskFolder> {
    let follows = |f: &TaskFolder| watched.iter().any(|&(room, branch, repo)| room == f.thread && branch == f.branch && repo == f.repo);
    folders.into_iter().filter(|f| !follows(f)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn pr(state: &str, head: &str, cross: bool, merge: Option<&str>) -> serde_json::Value {
        serde_json::json!({
            "state": state,
            "headRefOid": head,
            "isCrossRepository": cross,
            "mergeCommit": merge.map(|oid| serde_json::json!({ "oid": oid })),
        })
    }
    fn list(pulls: &[serde_json::Value]) -> String {
        serde_json::Value::Array(pulls.to_vec()).to_string()
    }

    #[test]
    fn a_merge_at_the_folders_head_is_found() {
        let raw = list(&[pr("CLOSED", "old", false, None), pr("MERGED", "abc", false, Some("m1"))]);
        assert_eq!(merged_at_head(&raw, "abc").unwrap(), Some(Merge { head: "abc".into(), oid: "m1".into() }));
    }

    #[test]
    fn new_commits_an_open_pr_or_a_fork_leave_the_folder_alone() {
        let merged = pr("MERGED", "abc", false, Some("m1"));
        assert_eq!(merged_at_head(&list(std::slice::from_ref(&merged)), "later").unwrap(), None, "committed after the merge");
        assert_eq!(merged_at_head(&list(&[merged, pr("OPEN", "later", false, None)]), "abc").unwrap(), None, "a newer PR is open");
        assert_eq!(merged_at_head(&list(&[pr("MERGED", "abc", true, Some("m1"))]), "abc").unwrap(), None, "a fork's PR");
        assert_eq!(merged_at_head(&list(&[pr("MERGED", "abc", false, None)]), "abc").unwrap(), None, "no merge commit yet");
        assert_eq!(merged_at_head("[]", "abc").unwrap(), None);
        assert!(merged_at_head("not json", "abc").is_err());
    }

    #[test]
    fn only_folders_without_a_matching_workflow_are_swept() {
        let folder = |thread: &str, branch: &str| TaskFolder {
            thread: thread.into(),
            agent: "a".into(),
            branch: branch.into(),
            path: PathBuf::from("/w").join(branch.replace('/', "-")),
            repo: "o/r".into(),
            root: PathBuf::from("/r"),
        };
        let watched = [("t1", "fix/current", "o/r")];
        let left = unwatched_by(
            vec![folder("t1", "fix/current"), folder("t1", "fix/earlier"), folder("t2", "fix/current")],
            &watched,
        );
        assert_eq!(left.iter().map(|f| (f.thread.as_str(), f.branch.as_str())).collect::<Vec<_>>(), [("t1", "fix/earlier"), ("t2", "fix/current")]);
    }
}
