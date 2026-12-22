//! Task folders whose pull request merged while no workflow watched it.
//!
//! The PR watcher follows one workflow per thread. When a second task starts
//! in the same thread, or the person merges on GitHub after the thread moved
//! on, the earlier task's folder is never closed and its build output stays
//! on disk. This sweep finds those folders and closes them as merged, which
//! removes the folder when nothing in it is missing from the merge.

use crate::task_branches::{Closed, TaskFolder};
use crate::thread_git::Workflow;
use serde::Deserialize;
use std::time::Duration;

pub const EVERY: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, PartialEq, Eq)]
pub struct Merge {
    pub number: u64,
    pub head: String,
    pub oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    number: u64,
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
pub const FIELDS: &str = "number,state,headRefOid,isCrossRepository,mergeCommit";

/// The `gh` arguments that list the pull requests on `folder`'s branch. The
/// record is a plain file and `gh` runs with the person's login, so the names
/// are checked again here: neither can be a flag or reach another host.
pub fn listing(folder: &TaskFolder) -> Result<Vec<String>, String> {
    if !crate::task_branches::valid_branch(&folder.branch) {
        return Err("Invalid saved task branch name.".into());
    }
    if !valid_repo(&folder.repo) {
        return Err("Invalid saved task repository name.".into());
    }
    let repo = format!("github.com/{}", folder.repo);
    let args = ["pr", "list", "--repo", &repo, "--base", "main", "--head", &folder.branch, "--state", "all", "--json", FIELDS];
    Ok(args.map(str::to_owned).into())
}

/// `owner/name` in GitHub's own characters, neither starting with a dash.
pub(crate) fn valid_repo(repo: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty() && !part.starts_with('-') && part != "." && part != ".."
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    repo.split_once('/').is_some_and(|(owner, name)| part(owner) && part(name))
}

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
        .find_map(|pr| pr.merge_commit.map(|c| Merge { number: pr.number, head: pr.head_ref_oid, oid: c.oid })))
}

/// The Deck note telling the thread what the sweep did with `folder`.
pub fn note(folder: &TaskFolder, merge: &Merge, closed: &Closed) -> String {
    let (mark, did, what) = match closed {
        Closed::Removed => {
            let path = crate::assistant_git::external_path(&folder.path);
            (crate::deck_notes::DONE, "so I closed", format!("{} was removed.", path.display()))
        }
        Closed::Kept { path, why } => {
            let path = crate::assistant_git::external_path(path);
            (crate::deck_notes::KEPT, "but I kept", format!("{} was kept: {why}.", path.display()))
        }
    };
    let merged = format!("{mark} **PR #{} merged, {did} the task folder for {}.**", merge.number, folder.branch);
    format!("{merged}\n\n{what}\n\nhttps://github.com/{}/pull/{}", folder.repo, merge.number)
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
            "number": 7,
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
        assert_eq!(merged_at_head(&raw, "abc").unwrap(), Some(Merge { number: 7, head: "abc".into(), oid: "m1".into() }));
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
    fn the_listing_names_one_branch_of_one_github_repository() {
        let folder = |repo: &str, branch: &str| TaskFolder {
            thread: "t".into(),
            agent: "a".into(),
            branch: branch.into(),
            path: PathBuf::from("/w/fix-x"),
            repo: repo.into(),
            root: PathBuf::from("/r"),
        };
        assert_eq!(
            listing(&folder("l1quid8/Apex-Deck_2.0", "fix/x")).unwrap(),
            ["pr", "list", "--repo", "github.com/l1quid8/Apex-Deck_2.0", "--base", "main", "--head", "fix/x", "--state", "all", "--json", FIELDS]
        );
        for repo in ["", "o", "o/", "/r", "-o/r", "o/-r", "o/r/x", "o/..", "o/.", "evil.test/o/r", "o/r?x", "o /r", "o/r\n"] {
            assert!(listing(&folder(repo, "fix/x")).is_err(), "{repo:?}");
        }
        for branch in ["", "--web", "fix/-x", "fix/x y", "main", "fix/X", "fix/x/y"] {
            assert!(listing(&folder("o/r", branch)).is_err(), "{branch:?}");
        }
    }

    #[test]
    fn the_note_names_the_pr_and_what_happened_to_the_folder() {
        let folder = TaskFolder {
            thread: "t".into(),
            agent: "a".into(),
            branch: "fix/x".into(),
            path: PathBuf::from("/w/fix-x"),
            repo: "o/r".into(),
            root: PathBuf::from("/r"),
        };
        let merge = Merge { number: 7, head: "abc".into(), oid: "m1".into() };
        assert_eq!(
            note(&folder, &merge, &Closed::Removed),
            "✅ **PR #7 merged, so I closed the task folder for fix/x.**\n\n/w/fix-x was removed.\n\nhttps://github.com/o/r/pull/7"
        );
        let kept = Closed::Kept { path: folder.path.clone(), why: "it has unsaved changes".into() };
        assert_eq!(
            note(&folder, &merge, &kept),
            "📌 **PR #7 merged, but I kept the task folder for fix/x.**\n\n/w/fix-x was kept: it has unsaved changes.\n\nhttps://github.com/o/r/pull/7"
        );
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
