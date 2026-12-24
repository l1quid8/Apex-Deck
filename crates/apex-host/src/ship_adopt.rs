//! `Deck ship <sha>` for a commit Deck isn't merging from a task folder: the
//! branch and pull request an agent made by hand. Deck finds the open pull
//! request whose head is that exact commit and takes it on, so the merge worker
//! sees its checks and merges it by SHA once the person has said "ship it" and
//! another agent has reviewed it. Every refusal says exactly why nothing was
//! merged and what to do next: a ship line is never a dead end.

use crate::host::Host;
use crate::thread_git::ship;
use crate::thread_git::AdoptedPull;
use apex_core::{Access, ParticipantConfig, ParticipantId};
use serde::Deserialize;
use std::path::Path;

/// An open pull request, as `gh pr list` reports it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenPull {
    number: u64,
    state: String,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
    is_cross_repository: bool,
}

#[cfg(test)]
static FAKE_OPEN_PULLS: std::sync::Mutex<Vec<(String, serde_json::Value)>> = std::sync::Mutex::new(Vec::new());
/// Tests: one open pull request GitHub would list for `repo`. Tests never reach
/// GitHub, so a repository with none registered has none. Entries are matched
/// by exact head, so tests running at once don't see each other's.
#[cfg(test)]
pub(crate) fn fake_open_pull(repo: &str, pull: serde_json::Value) {
    FAKE_OPEN_PULLS.lock().unwrap().push((repo.to_owned(), pull));
}

impl Host {
    /// A `Deck ship <sha>` line that the tracked merge request didn't take.
    /// The standing checks happen here, while the turn's state is current; the
    /// GitHub lookup and the adoption run off the turn, so a slow `gh` never
    /// holds the reply. Whatever happens, the thread hears it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ship_later(
        &self,
        room: &str,
        handle: &crate::host::RoomHandle,
        cwd: std::path::PathBuf,
        by: &ParticipantConfig,
        plan_at_start: bool,
        plan_now: bool,
        written: &str,
        seq: Option<u64>,
    ) {
        let short = written.get(..8).unwrap_or(written).to_ascii_lowercase();
        let access_now = handle.checkpoint.lock().unwrap().snapshot.participants.iter().find(|p| p.id == by.id).map_or(Access::Read, |p| p.access);
        if !ship::may_merge(by.access, access_now, plan_at_start, plan_now) {
            self.deck_note_later(room, ship::no_merge(&short, &ship::needs_full(&by.display_name), ""));
            return;
        }
        let armed = {
            let saved = handle.checkpoint.lock().unwrap();
            ship::ship_armed(&saved.snapshot.transcript, saved.snapshot.compaction.as_ref())
        };
        if !armed {
            self.deck_note_later(room, ship::not_said());
            return;
        }
        let Some(host) = self.me.get().and_then(std::sync::Weak::upgrade) else { return };
        let (room, by, written) = (room.to_owned(), by.clone(), written.to_owned());
        self.runtime().spawn(async move {
            let note = host.adopt_or_explain(&room, &by, &written, &cwd, seq).await;
            if let Err(why) = host.deck_note(&room, note).await {
                eprintln!("[apex-deck] could not post Deck's ship note in {room}: {why}");
            }
        });
    }

    /// Take on the open pull request whose head is `written`, or say exactly why
    /// nothing was merged. Always returns the note to post.
    pub(crate) async fn adopt_or_explain(&self, room: &str, by: &ParticipantConfig, written: &str, cwd: &Path, seq: Option<u64>) -> String {
        let short = written.get(..8).unwrap_or(written).to_ascii_lowercase();
        // Only the full id: a pull request's head is matched exactly, never by
        // prefix, so a short id could take on a commit nobody reviewed.
        if !ship::full_id(written) {
            return ship::no_merge(&short, ship::need_full_id(), &ship::name_the_full_id());
        }
        let (data, folder) = (self.data_dir().to_path_buf(), cwd.to_path_buf());
        // The thread as it stands now: one that closed while Deck looks must
        // merge nothing unseen.
        let (transcript, compaction, participants, copies, tracked) = match self.handle(room) {
            Ok(handle) => {
                let saved = handle.checkpoint.lock().unwrap();
                (saved.snapshot.transcript.clone(), saved.snapshot.compaction.clone(), saved.snapshot.participants.clone(), saved.snapshot.agent_copies.clone(), self.thread_git.get(room).ok().flatten())
            }
            Err(_) => return ship::no_merge(&short, "this thread is no longer open", ""),
        };
        // A commit this thread already tracks is its builder's to ship: Deck
        // takes on pull requests nobody here is merging, never someone else's.
        if let Some(w) = tracked.filter(|w| w.head.eq_ignore_ascii_case(written) && w.builder != by.id.as_str()) {
            let name = participants.iter().find(|p| p.id.as_str() == w.builder).map(|p| p.display_name.clone()).unwrap_or_else(|| w.builder.clone());
            return ship::no_merge(&short, &ship::not_yours(&name), ship::let_them_ship());
        }
        // Every GitHub checkout in the thread's folder: the one repo it is, or
        // the several it holds.
        let repos = tokio::task::spawn_blocking(move || crate::task_branches::github_repos(&data, &folder)).await.unwrap_or_default();
        if repos.is_empty() {
            return ship::no_merge(&short, crate::task_branches::NOT_GITHUB, "Start the work in a GitHub checkout, or open the branch's pull request by hand and push the commit there.");
        }
        let mut matched: Vec<(String, std::path::PathBuf, OpenPull)> = Vec::new();
        for (dir, slug) in &repos {
            match self.open_pulls(dir, slug).await {
                Ok(pulls) => {
                    for pull in pulls.into_iter().filter(|pull| is_candidate(pull, written)) {
                        matched.push((slug.clone(), dir.clone(), pull));
                    }
                }
                Err(why) => {
                    let why = format!("GitHub couldn't be read for {slug} ({})", why.trim().trim_end_matches('.'));
                    return ship::no_merge(&short, &why, "Check that the GitHub CLI is signed in, then end a reply with Deck ship <commit> again.");
                }
            }
        }
        let names: Vec<String> = repos.iter().map(|(_, slug)| slug.clone()).collect();
        let (repo, dir, pull) = match matched.len() {
            0 => return ship::no_merge(&short, &ship::no_open_pull(&names), &ship::open_a_pull_request(written)),
            1 => matched.pop().expect("one match"),
            _ => {
                let found: Vec<String> = matched.iter().map(|(repo, _, pull)| format!("{repo}#{}", pull.number)).collect();
                return ship::no_merge(&short, &ship::several_open_pulls(&found), ship::close_the_extra_pull());
            }
        };
        let head = pull.head_ref_oid.to_ascii_lowercase();
        let family = |id: &str| copies.get(&ParticipantId::new(id)).map(|original| original.to_string())
            .unwrap_or_else(|| apex_core::agent_copies::original_in_copy_id(id).unwrap_or(id).to_owned());
        let model = |id: &str| participants.iter().find(|p| p.id.as_str() == id).map(crate::thread_git::model_of).unwrap_or_default();
        let reviewer = match ship::independent_review(&transcript, compaction.as_ref(), by.id.as_str(), &head, family, model) {
            Ok(reviewer) => reviewer,
            Err(why) => return ship::no_merge(&short, &why, &ship::ask_for_review(&head)),
        };
        let reviewer_name = participants.iter().find(|p| p.id.as_str() == reviewer).map(|p| p.display_name.clone()).unwrap_or_else(|| reviewer.clone());
        let adopted = AdoptedPull {
            repo: repo.clone(),
            root: dir.display().to_string(),
            branch: pull.head_ref_name.clone(),
            head: head.clone(),
            number: pull.number,
        };
        let model = crate::thread_git::model_of(by);
        match self.thread_git.adopt(room, by.id.as_str(), &model, &reviewer, &adopted, seq) {
            Ok(_) => {
                self.note_thread_pull(room, repo.clone(), pull.number, None);
                format!(
                    "Deck took on PR #{} ({} · {}), commit {}, reviewed by {}. It merges once its checks pass; a newer commit needs your go-ahead again.",
                    pull.number, repo, pull.head_ref_name, &head[..8], reviewer_name
                )
            }
            Err(why) => ship::no_merge(&short, &why, ""),
        }
    }

    /// The open pull requests into main on `repo`, from `dir`.
    async fn open_pulls(&self, dir: &Path, repo: &str) -> Result<Vec<OpenPull>, String> {
        #[cfg(test)]
        {
            let _ = dir;
            return Ok(FAKE_OPEN_PULLS
                .lock()
                .unwrap()
                .iter()
                .filter(|(seen, _)| seen.eq_ignore_ascii_case(repo))
                .filter_map(|(_, pull)| serde_json::from_value(pull.clone()).ok())
                .collect());
        }
        #[cfg(not(test))]
        {
            let raw = crate::git_changes::run(
                self.data_dir(),
                dir,
                "gh",
                &[
                    "pr", "list", "--repo", &format!("github.com/{repo}"), "--base", "main", "--state", "open",
                    "--json", "number,state,headRefName,headRefOid,baseRefName,isCrossRepository",
                ],
            )
            .await?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        }
    }
}

/// An open pull request into main, from this repository, whose head is exactly
/// the commit the ship line named: the full 40-character id, in any case. A
/// short id is refused rather than matched, because it could name another
/// commit than the one that was reviewed.
fn is_candidate(pull: &OpenPull, written: &str) -> bool {
    let head = pull.head_ref_oid.to_ascii_lowercase();
    ship::full_id(written)
        && pull.state == "OPEN"
        && !pull.is_cross_repository
        && pull.base_ref_name == "main"
        && head == written.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u64, head: &str) -> OpenPull {
        serde_json::from_value(serde_json::json!({
            "number": number, "state": "OPEN", "headRefName": "fix/by-hand", "headRefOid": head,
            "baseRefName": "main", "isCrossRepository": false,
        }))
        .unwrap()
    }

    #[test]
    fn only_an_open_same_repository_pull_request_into_main_naming_that_commit_counts() {
        let head = "0123456789abcdef0123456789abcdef01234567";
        assert!(is_candidate(&pull(7, head), head));
        assert!(is_candidate(&pull(7, head), &head.to_ascii_uppercase()), "the full id in any case");
        // A short id names no pull request: on GitHub it could be another commit.
        assert!(!is_candidate(&pull(7, head), &head[..7]), "a seven-character id");
        assert!(!is_candidate(&pull(7, head), &head[..39]), "one character short");
        for (field, value) in [
            ("baseRefName", serde_json::json!("release")),
            ("isCrossRepository", serde_json::json!(true)),
            ("state", serde_json::json!("CLOSED")),
            ("headRefOid", serde_json::json!("f".repeat(40))),
        ] {
            let mut wrong = serde_json::json!({
                "number": 7, "state": "OPEN", "headRefName": "fix/by-hand", "headRefOid": head,
                "baseRefName": "main", "isCrossRepository": false,
            });
            wrong[field.clone()] = value.clone();
            let wrong: OpenPull = serde_json::from_value(wrong).unwrap();
            assert!(!is_candidate(&wrong, head), "{field} = {value}");
        }
    }

    #[test]
    fn a_ship_line_naming_a_short_commit_id_is_refused_and_says_what_to_do() {
        assert_eq!(
            crate::thread_git::ship::no_merge("0123456", crate::thread_git::ship::need_full_id(), &crate::thread_git::ship::name_the_full_id()),
            "🔴 **I didn't merge commit 0123456.**\n\nHere's why: that is a short commit id, and taking on a pull request Deck didn't build needs the full 40-character id. Nothing was merged.\n\n👉 Copy the whole commit id from the pull request on GitHub, then end a reply with Deck ship <full commit id>."
        );
        assert!(crate::thread_git::ship::full_id(&"a".repeat(40)));
        assert!(!crate::thread_git::ship::full_id(&"a".repeat(39)));
        assert!(!crate::thread_git::ship::full_id("0123456"));
    }
}
