//! The pull requests a thread has sent, and what GitHub says about each: open,
//! draft, merged or closed. Clients colour the thread's PR icon by this.
//!
//! Saved with the thread's other catalog details (`ChatRoomMeta::pulls`). This is
//! display only. Merging reads GitHub again through `thread_git`.
use crate::thread_git::{Phase, Workflow};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// GitHub's own four states. A draft is an open pull request marked as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPull {
    /// `owner/name` on github.com.
    pub repo: String,
    pub number: u64,
    /// None until GitHub has answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PullState>,
}

impl ThreadPull {
    fn is(&self, repo: &str, number: u64) -> bool {
        self.number == number && self.repo.eq_ignore_ascii_case(repo)
    }
}

/// Something learned about one thread's pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) room: String,
    pub(crate) pull: ThreadPull,
}

impl Note {
    /// The pull request a merge workflow is on, merged once GitHub has it in main.
    pub(crate) fn of(room: &str, w: &Workflow) -> Option<Self> {
        let state = matches!(w.phase, Phase::Syncing | Phase::Merged).then_some(PullState::Merged);
        Some(Self { room: room.to_owned(), pull: ThreadPull { repo: w.repo.clone(), number: w.pr?, state } })
    }
}

/// Fold one note into a thread's list, oldest first. Hearing about a known pull
/// request again never moves it, so an old merge can't cover a newer one.
/// Returns whether anything changed.
pub(crate) fn fold(pulls: &mut Vec<ThreadPull>, note: &ThreadPull) -> bool {
    let Some(known) = pulls.iter_mut().find(|pull| pull.is(&note.repo, note.number)) else {
        pulls.push(note.clone());
        return true;
    };
    // A merge is final, so an answer that left GitHub before it can't undo it.
    if note.state.is_none() || known.state == note.state || known.state == Some(PullState::Merged) {
        return false;
    }
    known.state = note.state;
    true
}

/// Whether GitHub may move this one along soon. A closed one can only be reopened.
pub(crate) fn unfinished(pull: &ThreadPull) -> bool {
    !matches!(pull.state, Some(PullState::Merged | PullState::Closed))
}

/// Pull requests per call.
const BATCH: usize = 50;

/// One query for the whole batch: each pull request under its place in the list.
/// None when there is nothing in it to ask, which GitHub would refuse.
fn query(batch: &[ThreadPull]) -> Option<String> {
    let mut asks = String::new();
    for (at, pull) in batch.iter().enumerate() {
        // Saved names go inside the query text, so check them again here.
        if let Some((owner, name)) = pull.repo.split_once('/').filter(|_| crate::merged_task_folders::valid_repo(&pull.repo)) {
            asks.push_str(&format!(
                "p{at}:repository(owner:\"{owner}\",name:\"{name}\"){{pullRequest(number:{}){{state isDraft}}}}",
                pull.number
            ));
        }
    }
    (!asks.is_empty()).then(|| format!("query{{{asks}}}"))
}

/// GitHub's answer, one per pull request it could show. One that is gone, or that
/// this account can't see, is left as it was.
fn answers(batch: &[ThreadPull], raw: &str) -> Result<Vec<ThreadPull>, String> {
    let reply: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("GitHub's answer could not be read: {e}"))?;
    let data = reply["data"].as_object().ok_or("GitHub sent no pull requests.")?;
    Ok(batch
        .iter()
        .enumerate()
        .filter_map(|(at, pull)| {
            let found = &data.get(&format!("p{at}"))?["pullRequest"];
            let state = match found["state"].as_str()? {
                "OPEN" if found["isDraft"] == true => PullState::Draft,
                "OPEN" => PullState::Open,
                "MERGED" => PullState::Merged,
                "CLOSED" => PullState::Closed,
                _ => return None,
            };
            Some(ThreadPull { state: Some(state), ..pull.clone() })
        })
        .collect())
}

/// Tests never reach GitHub. Each entry is what it would say about that pull request.
#[cfg(test)]
pub(crate) static FAKE_ANSWERS: std::sync::Mutex<Vec<ThreadPull>> = std::sync::Mutex::new(Vec::new());
#[cfg(test)]
pub(crate) async fn ask(_: &Path, pulls: &[ThreadPull]) -> Result<Vec<ThreadPull>, String> {
    let known = FAKE_ANSWERS.lock().unwrap();
    Ok(pulls.iter().filter_map(|pull| known.iter().rev().find(|answer| answer.is(&pull.repo, pull.number)).cloned()).collect())
}
/// What GitHub says now about each of `pulls`.
#[cfg(not(test))]
pub(crate) async fn ask(data: &Path, pulls: &[ThreadPull]) -> Result<Vec<ThreadPull>, String> {
    let mut found = Vec::new();
    for batch in pulls.chunks(BATCH) {
        let Some(query) = query(batch) else { continue };
        let args = ["api", "graphql", "--hostname", "github.com", "-f", &format!("query={query}")].map(String::from);
        let out = crate::project_process::signed_in_gh_output(data, &args).await?;
        // `gh` fails when any one of them is missing, and still prints the rest.
        found.extend(answers(batch, &String::from_utf8_lossy(&out.stdout)).map_err(|why| {
            let said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if said.is_empty() { why } else { said }
        })?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u64, state: Option<PullState>) -> ThreadPull {
        ThreadPull { repo: "org/repo".into(), number, state }
    }

    #[test]
    fn a_new_pull_request_shows_and_news_of_an_older_one_does_not_cover_it() {
        let mut pulls = vec![];
        assert!(fold(&mut pulls, &pull(1, None)));
        assert!(fold(&mut pulls, &pull(2, None)));
        assert!(!fold(&mut pulls, &pull(1, None)), "already known");
        assert!(fold(&mut pulls, &pull(1, Some(PullState::Merged))));
        assert_eq!(pulls, [pull(1, Some(PullState::Merged)), pull(2, None)]);
        // GitHub names are case-insensitive: the same pull request, not another.
        assert!(!fold(&mut pulls, &ThreadPull { repo: "Org/Repo".into(), number: 2, state: None }));
        assert!(fold(&mut pulls, &ThreadPull { repo: "org/other".into(), number: 2, state: None }));
        assert_eq!(pulls.len(), 3);
    }

    #[test]
    fn states_follow_github_and_a_merge_is_final() {
        let mut pulls = vec![pull(1, None)];
        for state in [PullState::Draft, PullState::Open, PullState::Closed, PullState::Open, PullState::Merged] {
            assert!(fold(&mut pulls, &pull(1, Some(state))), "{state:?}");
            assert!(!fold(&mut pulls, &pull(1, Some(state))), "{state:?} again");
        }
        assert!(!fold(&mut pulls, &pull(1, Some(PullState::Open))));
        assert_eq!(pulls, [pull(1, Some(PullState::Merged))]);
    }

    #[test]
    fn a_workflow_names_its_pull_request_and_knows_only_a_merge() {
        let mut w = Workflow::draft("/r".into(), "feat/x".into(), "org/repo".into(), "a".repeat(40), "bot".into());
        assert_eq!(Note::of("room", &w), None, "no pull request yet");
        w.pr = Some(4);
        for (phase, state) in [
            (Phase::Ready, None),
            (Phase::Checks, None),
            (Phase::Blocked, None),
            (Phase::Syncing, Some(PullState::Merged)),
            (Phase::Merged, Some(PullState::Merged)),
        ] {
            w.phase = phase;
            assert_eq!(Note::of("room", &w), Some(Note { room: "room".into(), pull: pull(4, state) }));
        }
    }

    #[test]
    fn one_query_asks_for_all_and_never_carries_an_unsafe_name() {
        let hostile = ThreadPull { repo: "org/x\"){viewer{login}}#".into(), number: 3, state: None };
        assert_eq!(
            query(&[pull(1, None), hostile.clone(), pull(2, None)]).unwrap(),
            "query{p0:repository(owner:\"org\",name:\"repo\"){pullRequest(number:1){state isDraft}}\
             p2:repository(owner:\"org\",name:\"repo\"){pullRequest(number:2){state isDraft}}}"
        );
        assert_eq!(query(&[hostile]), None, "nothing left to ask");
    }

    #[test]
    fn answers_keep_what_github_could_show() {
        // GitHub's real reply shape when a pull request and a repository are missing.
        let raw = r#"{"data":{
            "p0":{"pullRequest":{"state":"MERGED","isDraft":false}},
            "p1":{"pullRequest":null},
            "p2":null,
            "p3":{"pullRequest":{"state":"OPEN","isDraft":true}},
            "p4":{"pullRequest":{"state":"OPEN","isDraft":false}},
            "p5":{"pullRequest":{"state":"CLOSED","isDraft":true}}
        },"errors":[{"type":"NOT_FOUND","path":["p2"]}]}"#;
        let asked: Vec<_> = (0..6).map(|n| pull(n, None)).collect();
        assert_eq!(answers(&asked, raw).unwrap(), [
            pull(0, Some(PullState::Merged)),
            pull(3, Some(PullState::Draft)),
            pull(4, Some(PullState::Open)),
            pull(5, Some(PullState::Closed)),
        ]);
        assert!(answers(&asked, "").is_err());
        assert!(answers(&asked, r#"{"message":"Bad credentials"}"#).is_err());
    }

    #[test]
    fn saved_and_sent_in_the_form_clients_read() {
        let json = serde_json::to_value(pull(7, Some(PullState::Merged))).unwrap();
        assert_eq!(json, serde_json::json!({"repo":"org/repo","number":7,"state":"merged"}));
        assert_eq!(serde_json::to_value(pull(7, None)).unwrap(), serde_json::json!({"repo":"org/repo","number":7}));
    }
}
