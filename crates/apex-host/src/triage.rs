//! Project-scoped GitHub reads and commit-bound review submissions.
use crate::git_changes::git;
use crate::thread_git::{check_state_passed, repository, Phase, Workflow, FAILED_CHECK_STATES};
use crate::Host;
use futures::{stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

/// Code Review runs under the host's GitHub sign-in, so it needs the app's
/// receipt or a paired device. An SSH connection reaches the host as a plain
/// socket session and can prove neither; the app matches this wording.
pub const TRIAGE_NEEDS_PAIRING: &str =
    "Code Review needs this machine paired. This connection cannot prove the Apex Deck app is asking.";

/// Serialize project review decisions before acquiring either checkout or room locks.
#[derive(Default)]
pub(crate) struct TriageState {
    rooms: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    merges: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    #[cfg(test)]
    github_fixture: std::sync::OnceLock<dispatch_tests::Github>,
}
impl TriageState {
    async fn lock_map(
        map: &Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
        key: &str,
    ) -> OwnedMutexGuard<()> {
        let gate = {
            let mut entries = map.lock().unwrap();
            entries.retain(|_, gate| gate.strong_count() > 0);
            if let Some(gate) = entries.get(key).and_then(Weak::upgrade) {
                gate
            } else {
                let gate = Arc::new(AsyncMutex::new(()));
                entries.insert(key.to_owned(), Arc::downgrade(&gate));
                gate
            }
        };
        gate.lock_owned().await
    }
    pub(crate) async fn lock_room(&self, room: &str) -> OwnedMutexGuard<()> {
        Self::lock_map(&self.rooms, room).await
    }
    pub(crate) async fn lock_merge(&self, repo: &str, number: u64) -> OwnedMutexGuard<()> {
        let key = format!("{}#{number}", repo.to_ascii_lowercase());
        Self::lock_map(&self.merges, &key).await
    }
}

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Feedback {
    root: String,
    repository: String,
    number: u64,
    base_head: String,
    room: String,
    expected: crate::thread_git::WorkflowKey,
    body: String,
}

const QUERY: &str = r#"query($owner:String!, $name:String!, $requested:String!) {
  repository(owner:$owner,name:$name) {
    defaultBranchRef { name }
    viewerPermission
    pullRequests(states:OPEN,first:100,orderBy:{field:UPDATED_AT,direction:DESC}) {
      pageInfo { hasNextPage }
      nodes {
        number title bodyText url headRefName headRefOid baseRefName baseRefOid isCrossRepository
        author { login } viewerDidAuthor isDraft reviewDecision mergeStateStatus updatedAt
        comments { totalCount } additions deletions
        commits(last:1) { nodes { commit { statusCheckRollup {
          id state
          contexts(first:100) {
            totalCount checkRunCountsByState { state count } statusContextCountsByState { state count }
            pageInfo { hasNextPage endCursor }
            nodes { ... on CheckRun { name conclusion } ... on StatusContext { context state } }
          }
        } } } }
      }
    }
  }
  search(query:$requested,type:ISSUE,first:100) {
    nodes { ... on PullRequest { number } }
  }
}"#;

const CHECK_PAGE_QUERY: &str = r#"query($id:ID!, $cursor:String!) {
  node(id:$id) { ... on StatusCheckRollup { contexts(first:100,after:$cursor) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on CheckRun { name conclusion } ... on StatusContext { context state } }
  } } }
}"#;

// Keep one failure name per page before the CLI's output reaches the host limit.
const PROJECT_CHECK_PAGE: &str = r#".firstFailedName = (
    first(.nodes[] | (.conclusion // .state) as $state |
      select($failed | index($state)) | (.name // .context)) // null
  ) | del(.nodes)"#;

fn queue_projection() -> String {
    format!(r#"{failed} as $failed |
      .data.repository.pullRequests.nodes[] |= (
        .bodyText |= .[:512] |
        (.commits.nodes[].commit.statusCheckRollup | select(. != null) | .contexts) |= ({PROJECT_CHECK_PAGE})
      )"#, failed = json!(FAILED_CHECK_STATES))
}

fn next_cursor(page: &Value) -> Option<&str> {
    let info = &page["pageInfo"];
    if info["hasNextPage"] == true { info["endCursor"].as_str() } else { None }
}

async fn later_failure_name<F, Fut>(rollup: &Value, mut read_page: F) -> Option<String>
where
    F: FnMut(String, String) -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let contexts = &rollup["contexts"];
    let mut cursor = next_cursor(contexts)?.to_owned();
    if contexts["firstFailedName"].is_string() || check_details(rollup)?["failed"] == 0 {
        return None;
    }
    let id = rollup["id"].as_str()?;
    // The ID pins every follow-up to the original commit. Limit the scan to
    // the number of pages in the original reading if runs change meanwhile.
    for _ in 1..contexts["totalCount"].as_u64()?.div_ceil(100) {
        let page = read_page(id.to_owned(), cursor).await?;
        if let Some(name) = page["firstFailedName"].as_str() {
            return Some(name.to_owned());
        }
        cursor = next_cursor(&page)?.to_owned();
    }
    None
}

fn check_details(rollup: &Value) -> Option<Value> {
    let contexts = &rollup["contexts"];
    let total = contexts["totalCount"].as_u64()?;
    // GitHub counts all contexts, including those beyond the sampled names.
    let check_runs = contexts["checkRunCountsByState"].as_array()?;
    let statuses = contexts["statusContextCountsByState"].as_array()?;
    let (mut reported, mut passed, mut failed) = (0, 0, 0);
    for bucket in check_runs.iter().chain(statuses) {
        let state = bucket["state"].as_str()?;
        let count = bucket["count"].as_u64()?;
        reported += count;
        if check_state_passed(state) {
            passed += count;
        } else if FAILED_CHECK_STATES.contains(&state) {
            failed += count;
        }
    }
    (reported == total).then(|| json!({
        "total": total, "passed": passed, "failed": failed,
        "firstFailedName": contexts["firstFailedName"].as_str(),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u64,
    title: String,
    body_text: String,
    url: String,
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
    base_ref_oid: String,
    is_cross_repository: bool,
    author: Option<Author>,
    viewer_did_author: bool,
    is_draft: bool,
    review_decision: Option<String>,
    merge_state_status: String,
    updated_at: String,
    comments: Count,
    additions: u64,
    deletions: u64,
    commits: Value,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Count {
    total_count: u64,
}

fn summary(
    pr: Pull,
    repo: &str,
    default_branch: Option<&str>,
    viewer_permission: Option<&str>,
    workflows: &[(String, Workflow)],
    requested: &HashSet<u64>,
    rooms: &[crate::storage::ChatListEntry],
) -> Value {
    let mut candidates = workflows.iter().filter(|(_, w)| {
        !pr.is_cross_repository
            && Some(pr.base_ref_name.as_str()) == default_branch
            && w.repo.eq_ignore_ascii_case(repo)
            && w.branch == pr.head_ref_name
            && w.head == pr.head_ref_oid
            && w.pr.is_none_or(|number| number == pr.number)
    });
    let first = candidates.next();
    let linked = first.filter(|_| candidates.next().is_none());
    let builder_name = linked.and_then(|(room_id, workflow)| {
        let room = rooms.iter().find(|room| &room.id == room_id)?;
        room.participants.iter().find(|p| p.id.as_str() == workflow.builder)
            .map(|p| p.display_name.as_str())
    });
    let commit = &pr.commits["nodes"][0]["commit"];
    let rollup = &commit["statusCheckRollup"];
    let checks = match rollup["state"].as_str() {
        Some("SUCCESS") => "passed",
        Some("FAILURE" | "ERROR") => "failed",
        Some("PENDING" | "EXPECTED") => "pending",
        // No check has reported on this commit, and GitHub calls the PR CLEAN:
        // main requires none, so there is nothing to wait for. Otherwise the
        // checks main requires may simply not have reported yet.
        None if commit.is_object() && rollup.is_null() && pr.merge_state_status == "CLEAN" => "none",
        _ => "unknown",
    };
    let review = pr.review_decision.as_deref().unwrap_or("");
    let needs_fix =
        checks == "failed" || review == "CHANGES_REQUESTED" || pr.merge_state_status == "DIRTY";
    // A linked workflow already records whether a builder was asked to fix
    // this commit, or a merge is running. GitHub authorship must not reopen it.
    let github_ready = !pr.is_draft
        && matches!(checks, "passed" | "none")
        && pr.merge_state_status == "CLEAN"
        && !matches!(review, "REVIEW_REQUIRED" | "CHANGES_REQUESTED");
    let workflow_available = linked.is_none_or(|(_, w)| {
        !w.fix_requested && matches!(
            w.phase,
            Phase::Ready | Phase::Cancelled | Phase::Failed | Phase::Blocked
        )
    });
    let merge_ready = github_ready && workflow_available
        && linked.is_none_or(|(_, w)| !w.local_check_failed);
    let requested_here = requested.contains(&pr.number);
    let needs_attention = match linked {
        Some((_, w)) => {
            workflow_available
                && !pr.is_draft
                && (requested_here
                    || github_ready
                    || needs_fix
                    || (w.phase == Phase::Failed && w.local_check_failed))
        }
        None => requested_here || (pr.viewer_did_author && (needs_fix || merge_ready)),
    };
    let can_merge = match viewer_permission {
        Some(perm) => matches!(perm, "ADMIN" | "MAINTAIN" | "WRITE"),
        None => pr.viewer_did_author,
    };
    json!({
        "builderName": builder_name, "description": pr.body_text.trim(), "mergeReady": merge_ready,
        "number": pr.number, "title": pr.title, "url": pr.url, "branch": pr.head_ref_name,
        "workflow": linked.map(|(_,w)|w), "baseHead": pr.base_ref_oid, "base": pr.base_ref_name, "head": pr.head_ref_oid, "author": pr.author.map(|a|a.login).unwrap_or_else(||"ghost".to_owned()),
        "draft": pr.is_draft, "checks": checks, "checkDetails": check_details(rollup),
        "review": review, "reviewRequested": requested_here, "canMerge": can_merge, "mergeState": pr.merge_state_status,
        "updatedAt": pr.updated_at, "roomId": linked.map(|(id, _)| id), "additions": pr.additions,
        "deletions": pr.deletions, "needsAttention": needs_attention, "viewerIsAuthor": pr.viewer_did_author,
        "commentCount": pr.comments.total_count
    })
}

impl Host {
    pub(crate) async fn github_output(
        &self,
        root: &Path,
        args: &[&str],
        limit: usize,
    ) -> Result<(String, bool), String> {
        #[cfg(test)]
        if let Some(github) = self.triage.github_fixture.get() {
            return github.output(args, limit);
        }
        let mut cmd = crate::project_process::command_in(self.data_dir(), "gh", root)?;
        if let Some(path) = crate::agents::login_path() {
            cmd.env("PATH", path);
        }
        cmd.env("GH_PROMPT_DISABLED", "1").args(args);
        let result = tokio::task::spawn_blocking(move || {
            cmd.output_bounded(std::time::Duration::from_secs(30), limit, 8192)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("GitHub CLI: {e}"))?;
        if !result.output.status.success() {
            return Err(format!(
                "GitHub CLI: {}",
                String::from_utf8_lossy(&result.output.stderr).trim()
            ));
        }
        Ok((
            String::from_utf8_lossy(&result.output.stdout).into_owned(),
            result.stdout_truncated,
        ))
    }

    async fn github(&self, root: &Path, args: &[&str]) -> Result<String, String> {
        let (text, truncated) = self.github_output(root, args, 1024 * 1024).await?;
        if truncated {
            return Err("GitHub response exceeded the size limit.".into());
        }
        Ok(text)
    }

    async fn triage_check_page(&self, root: &Path, id: String, cursor: String) -> Option<Value> {
        let projection = format!("{} as $failed | .data.node.contexts | {PROJECT_CHECK_PAGE}", json!(FAILED_CHECK_STATES));
        let page = self.github(root, &[
            "api", "--hostname", "github.com", "graphql", "-f", &format!("query={CHECK_PAGE_QUERY}"),
            "-f", &format!("id={id}"), "-f", &format!("cursor={cursor}"), "--jq", &projection,
        ]).await.ok()?;
        serde_json::from_str(&page).ok()
    }

    async fn triage_comments(
        &self,
        root: &Path,
        repo: &str,
        number: u64,
    ) -> Result<Vec<Value>, String> {
        let (owner, name) = repo.split_once('/').ok_or("Invalid repository")?;
        let query = r#"query($owner:String!, $name:String!, $number:Int!){
            repository(owner:$owner,name:$name){ pullRequest(number:$number){
                timelineItems(last:10,itemTypes:[ISSUE_COMMENT,PULL_REQUEST_REVIEW]){ nodes {
                    ... on IssueComment { body author { login } }
                    ... on PullRequestReview { body author { login } }
                } } } } }"#;
        let output=self.github(root,&["api","--hostname","github.com","graphql","-f",&format!("query={query}"),
            "-f",&format!("owner={owner}"),"-f",&format!("name={name}"),"-F",&format!("number={number}"),
            "--jq",r#"[.data.repository.pullRequest.timelineItems.nodes[] | select(.body != null and .body != "") | {author:(.author.login // "ghost"),body:(.body[0:4000])}]"#]).await?;
        serde_json::from_str(&output).map_err(|e| e.to_string())
    }

    fn triage_project(
        &self,
        path: &str,
    ) -> Result<(PathBuf, Vec<crate::storage::ChatListEntry>), String> {
        let root = Path::new(path)
            .canonicalize()
            .map_err(|e| format!("Project folder unavailable: {e}"))?;
        let rooms = self.store.chat_list()?;
        if !self
            .store
            .project_list_with_rooms(&rooms)?
            .iter()
            .any(|p| !p.removed && crate::host::same_folder(Path::new(&p.path), &root))
        {
            return Err("Open this project on its host first.".into());
        }
        Ok((root, rooms))
    }

    async fn triage_repo(&self, root: &Path) -> Result<String, String> {
        let data = self.data_dir().to_owned();
        let root = root.to_owned();
        tokio::task::spawn_blocking(move || {
            repository(git(&data, &root, None, &["remote", "get-url", "origin"])?.trim())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    pub(crate) async fn triage_queue(&self, path: &str) -> Result<Value, String> {
        let (root, rooms) = self.triage_project(path)?;
        let repo = self.triage_repo(&root).await?;
        let (owner, name) = repo.split_once('/').ok_or("Invalid GitHub repository")?;
        let result = self
            .github(
                &root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "graphql",
                    "-f",
                    &format!("query={QUERY}"),
                    "--jq",
                    &queue_projection(),
                    "-f",
                    &format!("owner={owner}"),
                    "-f",
                    &format!("name={name}"),
                    "-f",
                    &format!(
                    "requested=repo:{repo} is:open is:pr review-requested:@me sort:updated-desc"
                ),
                ],
            )
            .await?;
        let response: Value = serde_json::from_str(&result).map_err(|e| e.to_string())?;
        let connection = &response["data"]["repository"]["pullRequests"];
        let mut pulls: Vec<Pull> = serde_json::from_value(connection["nodes"].clone())
            .map_err(|e| format!("Invalid pull request response: {e}"))?;
        let checkout = root.as_path();
        let names = stream::iter(&mut pulls).for_each_concurrent(4, |pr| async move {
            if let Some(rollup) = pr.commits.pointer_mut("/nodes/0/commit/statusCheckRollup") {
                if let Some(name) = later_failure_name(rollup, |id, cursor| self.triage_check_page(checkout, id, cursor)).await {
                    rollup["contexts"]["firstFailedName"] = Value::String(name);
                }
            }
        });
        // Follow-up failures and slow responses must leave the complete counts available.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(8), names).await;
        let requested = response["data"]["search"]["nodes"]
            .as_array()
            .ok_or("Missing review requests")?
            .iter()
            .filter_map(|pr| pr["number"].as_u64())
            .collect();
        let room_ids = rooms
            .iter()
            .filter(|room| {
                room.trashed_at.is_none()
                    && room
                        .project_cwd
                        .as_deref()
                        .or(room.cwd.as_deref())
                        .is_some_and(|path| {
                            let project = Path::new(path);
                            let is = |folder: &Path| project == folder || project.canonicalize().as_ref().is_ok_and(|p| p == folder);
                            // The folder itself, or the folder of checkouts one of
                            // which this repository is: its task branches are here.
                            is(&root) || root.parent().is_some_and(is)
                        })
            })
            .map(|room| room.id.as_str());
        let workflows = self.thread_git.for_rooms(room_ids)?;
        // Older brokers can still serve GitHub triage while awaiting the
        // broker update that admits the review request document.
        let mut reviews = self.review_requests.for_project(&root.to_string_lossy(), &repo)
            .inspect_err(|why| eprintln!("[apex-deck] {why}")).ok();
        let default_branch = response["data"]["repository"]["defaultBranchRef"]["name"].as_str();
        let viewer_permission = response["data"]["repository"]["viewerPermission"].as_str();
        let items: Vec<_> = pulls
            .into_iter()
            .map(|p| {
                let requests = reviews.as_mut().map(|reviews| {
                    reviews.remove(&(p.number, p.base_ref_oid.clone(), p.head_ref_oid.clone())).unwrap_or_default()
                });
                let mut item = summary(p, &repo, default_branch, viewer_permission, &workflows, &requested, &rooms);
                if let Some(requests) = requests {
                    item["reviewRequests"] = json!(requests);
                }
                item
            })
            .collect();
        Ok(
            json!({"repository":repo,"items":items,"truncated":connection["pageInfo"]["hasNextPage"]}),
        )
    }

    pub(crate) async fn triage_target(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base_head: Option<&str>,
        head: &str,
    ) -> Result<(PathBuf, String), String> {
        let (root, _) = self.triage_project(path)?;
        if number == 0
            || head.len() != 40
            || !head.bytes().all(|c| c.is_ascii_hexdigit())
            || self.triage_repo(&root).await? != repo
        {
            return Err("The repository or pull request changed. Refresh Triage Deck.".into());
        }
        let endpoint = format!("repos/{repo}/pulls/{number}");
        let base = self.triage_base(&root, &endpoint, head).await?;
        if base_head.is_some_and(|shown| shown != base) {
            return Err("The base commit changed. Refresh Triage Deck.".into());
        }
        Ok((root, base))
    }

    async fn triage_base(&self, root: &Path, endpoint: &str, head: &str) -> Result<String, String> {
        let output = self
            .github(
                root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    endpoint,
                    "--jq",
                    r#"[.state,.head.sha,.base.sha] | @tsv"#,
                ],
            )
            .await?;
        let fields: Vec<_> = output.trim().split('\t').collect();
        if let ["open", current, base] = fields.as_slice() {
            if *current == head && base.len() == 40 && base.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Ok(base.to_string());
            }
        }
        Err("This pull request changed. Refresh Triage Deck before continuing.".into())
    }

    pub(crate) async fn triage_diff(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base_head: Option<&str>,
        head: &str,
    ) -> Result<Value, String> {
        let (root, base) = self
            .triage_target(path, repo, number, base_head, head)
            .await?;
        // Compare immutable commits, including the base observed for this PR.
        let target = format!("repos/{repo}/compare/{base}...{head}");
        let patch = self
            .github_output(
                &root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    &target,
                    "-H",
                    "Accept: application/vnd.github.diff",
                ],
                200_000,
            )
            .await?;
        let mut result = json!({"text":patch.0,"truncated":patch.1});
        if let Ok(comments) = self.triage_comments(&root, repo, number).await {
            result["comments"] = Value::Array(comments);
        }
        Ok(result)
    }

    pub(crate) async fn triage_feedback(
        self: &std::sync::Arc<Self>,
        feedback: Feedback,
    ) -> Result<(), String> {
        let Feedback {
            root,
            repository,
            number,
            base_head,
            room,
            expected,
            body,
        } = feedback;
        let body = body.trim();
        if body.is_empty() || body.len() > 65536 {
            return Err("Enter feedback of up to 64 KiB.".into());
        }
        let changed = "The pull request or builder changed. Refresh Triage Deck.";
        let _decision = self.triage.lock_room(&room).await;
        let queue = self.triage_queue(&root).await?;
        let row = queue["items"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["number"] == number))
            .ok_or(changed)?;
        if queue["repository"] != repository
            || row["roomId"] != room
            || row["baseHead"] != base_head
            || row["head"] != expected.head
            || row["draft"] != false
        {
            return Err(changed.into());
        }
        let w = self
            .thread_git
            .get(&room)?
            .filter(|w| expected.matches(w))
            .ok_or(changed)?;
        let check = || {
            let current = self.thread_git.get(&room)?.ok_or(changed)?;
            if expected.matches(&current)
                && current.builder == w.builder
                && matches!(
                    current.phase,
                    Phase::Ready | Phase::Failed | Phase::Blocked | Phase::Cancelled
                )
            {
                Ok(())
            } else {
                Err(changed.to_owned())
            }
        };
        check()?;
        if w.fix_requested {
            return Err("The builder has already been asked for a fix at this commit.".into());
        }
        let data = self.data_dir().to_owned();
        let checkout = PathBuf::from(&w.root);
        let current = tokio::task::spawn_blocking(move || {
            git(&data, &checkout, None, &["rev-parse", "HEAD"])
        })
        .await
        .map_err(|e| e.to_string())??;
        if current.trim() != expected.head {
            return Err(changed.into());
        }
        // One durable client-message receipt per commit and generation. A retry
        // after acceptance can finish marking this workflow without a second turn.
        let key = w.fix_turn_id();
        let text = format!(
            "Please address my review feedback on {repository} PR #{number} at {}:\n{body}",
            expected.head
        );
        let receipt = self.post_decision_turn(
            &room,
            text,
            apex_core::ParticipantId::new(&w.builder),
            key,
            apex_core::GeneratedUiCapability::Unsupported,
            &check,
        )
        .await?;
        if !self
            .thread_git
            .mark_review_feedback(&room, &expected, number, &w.builder,
                matches!(receipt["state"].as_str(), Some("done" | "interrupted")))?
        {
            return Err(
                "Feedback reached the builder, but the workflow changed. Refresh Triage Deck."
                    .into(),
            );
        }
        Ok(())
    }

    pub(crate) async fn triage_review(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base_head: Option<&str>,
        head: &str,
        event: ReviewEvent,
        body: &str,
    ) -> Result<(), String> {
        if body.len() > 65536 || (!matches!(event, ReviewEvent::Approve) && body.trim().is_empty())
        {
            return Err("Add review feedback of up to 64 KiB.".into());
        }
        let (root, _) = self
            .triage_target(path, repo, number, base_head, head)
            .await?;
        let event = match event {
            ReviewEvent::Comment => "COMMENT",
            ReviewEvent::Approve => "APPROVE",
            ReviewEvent::RequestChanges => "REQUEST_CHANGES",
        };
        let target = format!("repos/{repo}/pulls/{number}/reviews");
        self.github(
            &root,
            &[
                "api",
                "--hostname",
                "github.com",
                "--method",
                "POST",
                &target,
                "--silent",
                "-f",
                &format!("event={event}"),
                "-f",
                &format!("commit_id={head}"),
                "-f",
                &format!("body={body}"),
            ],
        )
        .await?;
        Ok(())
    }

    /// Take a draft pull request out of draft. Pinned to the revision the
    /// person saw, like a review; GitHub decides who may do it.
    pub(crate) async fn triage_ready(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base_head: &str,
        head: &str,
    ) -> Result<Value, String> {
        let (root, _) = self
            .triage_target(path, repo, number, Some(base_head), head)
            .await?;
        let number_arg = number.to_string();
        self.github(&root, &["pr", "ready", &number_arg, "--repo", repo])
            .await?;
        Ok(json!({ "number": number, "message": format!("PR #{number} is ready for review.") }))
    }

    pub(crate) async fn triage_merge(
        &self,
        path: &str,
        repo: &str,
        number: u64,
        base_head: &str,
        head: &str,
    ) -> Result<Value, String> {
        let (root, rooms) = self.triage_project(path)?;
        let valid_oid = |oid: &str| oid.len() == 40 && oid.bytes().all(|c| c.is_ascii_hexdigit());
        let origin_repo = self.triage_repo(&root).await?;
        if number == 0
            || !valid_oid(head)
            || !valid_oid(base_head)
            || !origin_repo.eq_ignore_ascii_case(repo)
        {
            return Err("The repository or pull request changed. Refresh Code Review.".into());
        }
        let _guard = self.triage.lock_merge(&origin_repo, number).await;
        let room_ids = rooms
            .iter()
            .filter(|room| {
                room.trashed_at.is_none()
                    && room
                        .project_cwd
                        .as_deref()
                        .or(room.cwd.as_deref())
                        .is_some_and(|folder| {
                            let project = Path::new(folder);
                            project == root
                                || project.canonicalize().as_ref().is_ok_and(|p| p == &root)
                        })
            })
            .map(|room| room.id.as_str());
        if self.thread_git.for_rooms(room_ids)?.iter().any(|(_, w)| {
            w.repo.eq_ignore_ascii_case(&origin_repo)
                && w.pr == Some(number)
                && matches!(
                    w.phase,
                    Phase::Preparing | Phase::Checks | Phase::Submitting | Phase::Syncing
                )
        }) {
            return Err("A merge is already in progress for this pull request.".into());
        }
        let (owner, name) = origin_repo.split_once('/').ok_or("Invalid GitHub repository")?;
        const MERGE_QUERY: &str = r#"query($owner:String!, $name:String!, $number:Int!) {
          repository(owner:$owner, name:$name) {
            viewerPermission
            mergeCommitAllowed
            squashMergeAllowed
            rebaseMergeAllowed
            pullRequest(number:$number) {
              number state isDraft headRefOid baseRefName baseRefOid
              mergeable mergeStateStatus reviewDecision
              commits(last:1) { nodes { commit { statusCheckRollup { state } } } }
            }
          }
        }"#;
        let raw = self
            .github(
                &root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "graphql",
                    "-f",
                    &format!("query={MERGE_QUERY}"),
                    "-f",
                    &format!("owner={owner}"),
                    "-f",
                    &format!("name={name}"),
                    "-F",
                    &format!("number={number}"),
                ],
            )
            .await?;
        let response: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let repo_node = &response["data"]["repository"];
        if let Some(perm) = repo_node["viewerPermission"].as_str() {
            if !matches!(perm, "ADMIN" | "MAINTAIN" | "WRITE") {
                return Err("Your GitHub account does not have permission to merge in this repository.".into());
            }
        }
        let pr = &repo_node["pullRequest"];
        if pr.is_null() {
            return Err("Pull request not found. Refresh Code Review.".into());
        }
        match pr["state"].as_str() {
            Some("MERGED") => return Err(format!("PR #{number} is already merged.")),
            Some("CLOSED") => return Err(format!("PR #{number} is closed.")),
            Some("OPEN") => {}
            _ => return Err("This pull request changed. Refresh Code Review before merging.".into()),
        }
        if pr["headRefOid"].as_str() != Some(head) {
            return Err("This pull request changed. Refresh Code Review before merging.".into());
        }
        if pr["baseRefOid"].as_str() != Some(base_head) {
            return Err("The base commit changed. Refresh Code Review before merging.".into());
        }
        if pr["isDraft"].as_bool() == Some(true) {
            return Err("Draft pull requests cannot be merged.".into());
        }
        let mergeable = pr["mergeable"].as_str().unwrap_or("");
        let merge_state = pr["mergeStateStatus"].as_str().unwrap_or("");
        if mergeable == "CONFLICTING" || merge_state == "DIRTY" {
            return Err("This pull request has merge conflicts.".into());
        }
        match pr["reviewDecision"].as_str() {
            Some("CHANGES_REQUESTED") => {
                return Err("A review requested changes on this pull request.".into());
            }
            Some("REVIEW_REQUIRED") => {
                return Err("GitHub requires an approving review before merging.".into());
            }
            _ => {}
        }
        let commit = &pr["commits"]["nodes"][0]["commit"];
        match commit["statusCheckRollup"]["state"].as_str() {
            Some("SUCCESS") => {}
            // No check has reported. CLEAN, required below, means main requires none.
            None if commit.is_object() && commit["statusCheckRollup"].is_null() => {}
            Some("PENDING" | "EXPECTED") => return Err("Checks are still running.".into()),
            _ => return Err("Merge requires passing checks.".into()),
        }
        let base_ref = pr["baseRefName"].as_str().unwrap_or("main");
        match merge_state {
            "CLEAN" => {}
            "BEHIND" => {
                return Err(format!("This branch is behind {base_ref}. Update it before merging."));
            }
            "UNKNOWN" => {
                return Err("GitHub is still checking mergeability. Try again in a moment.".into());
            }
            _ => return Err("GitHub is blocking this merge.".into()),
        }
        let method = if repo_node["mergeCommitAllowed"].as_bool() != Some(false) {
            "merge"
        } else if repo_node["squashMergeAllowed"].as_bool() == Some(true) {
            "squash"
        } else if repo_node["rebaseMergeAllowed"].as_bool() == Some(true) {
            "rebase"
        } else {
            return Err("This repository has no allowed merge method.".into());
        };
        let endpoint = format!("repos/{origin_repo}/pulls/{number}/merge");
        let merged_raw = self
            .github(
                &root,
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "PUT",
                    &endpoint,
                    "-f",
                    &format!("sha={head}"),
                    "-f",
                    &format!("merge_method={method}"),
                ],
            )
            .await?;
        let merged: Value = serde_json::from_str(&merged_raw).unwrap_or_else(|_| json!({}));
        if merged["merged"].as_bool() == Some(false) {
            let reason = merged["message"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("GitHub refused to merge this pull request.");
            return Err(reason.to_owned());
        }
        let sha = merged["sha"].as_str().unwrap_or("");
        let short = sha.get(..8).unwrap_or(sha);
        let message = if short.is_empty() {
            format!("Merged PR #{number} into {base_ref}.")
        } else {
            format!("Merged PR #{number} into {base_ref} at {short}.")
        };
        Ok(json!({
            "number": number,
            "base": base_ref,
            "sha": sha,
            "message": message,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn socket_session_without_receipt_is_told_to_pair() {
        use crate::command::{Caller, Command};
        let data = tempfile::tempdir().unwrap();
        let host = Host::new(crate::HostPaths { data: data.path().to_owned(), downloads: None }, tokio::runtime::Handle::current());
        let ssh = || Caller { capability: apex_core::GeneratedUiCapability::Unsupported, session: Some(Arc::from("ssh")), cancel: None };
        let root = data.path().display().to_string();
        let commands = [
            Command::ProjectTriageQueue { root: root.clone() },
            Command::ProjectTriageReviewers { root: root.clone(), repository: "o/r".into(), number: 1, base_head: "b".repeat(40), head: "a".repeat(40) },
            Command::ProjectTriageDispatchReview { root: root.clone(), repository: "o/r".into(), number: 1, base_head: "b".repeat(40), head: "a".repeat(40), reviewer: "r".into(), body: "focus".into() },
            Command::ProjectTriageDiff { root: root.clone(), repository: "o/r".into(), number: 1, base_head: None, head: "a".repeat(40) },
            Command::ProjectTriageMerge { root: root.clone(), repository: "o/r".into(), number: 1, base_head: "b".repeat(40), head: "a".repeat(40) },
            Command::from_json(json!({"cmd": "project_triage_review", "args": {"root": root, "repository": "o/r", "number": 1, "head": "a".repeat(40), "event": "COMMENT", "body": "x"}})).unwrap(),
        ];
        for command in commands {
            assert_eq!(host.call_from(command, ssh()).await.unwrap_err(), TRIAGE_NEEDS_PAIRING);
        }
        // In-process callers keep the generic receipt refusal.
        assert!(host.call(Command::ProjectTriageQueue { root: data.path().display().to_string() }).await.unwrap_err().contains("protected provenance receipt"));
    }

    fn pull() -> Pull {
        serde_json::from_value(json!({
            "number":7,"title":"Review","bodyText":" Updated behavior. ","url":"https://github.com/o/r/pull/7",
            "headRefName":"change","headRefOid":"abcd","baseRefName":"main","baseRefOid":"1234",
            "isCrossRepository":false,"viewerDidAuthor":true,"isDraft":false,
            "mergeStateStatus":"CLEAN","updatedAt":"2026-11-30","comments":{"totalCount":2},
            "additions":1,"deletions":1,"commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"SUCCESS"}}}]}
        })).unwrap()
    }
    fn linked() -> (String, Workflow) {
        let mut w = Workflow::draft(
            "/task".into(),
            "change".into(),
            "o/r".into(),
            "abcd".into(),
            "builder".into(),
        );
        w.phase = Phase::Ready;
        ("room".into(), w)
    }

    #[test]
    fn queue_counts_all_check_runs_and_legacy_statuses() {
        let mut pr = pull();
        let rollup = &mut pr.commits["nodes"][0]["commit"]["statusCheckRollup"];
        *rollup = json!({
            "state": "FAILURE",
            "contexts": {
                "totalCount": 110,
                "checkRunCountsByState": [
                    {"state":"SUCCESS","count":98}, {"state":"SKIPPED","count":2},
                    {"state":"NEUTRAL","count":1}, {"state":"TIMED_OUT","count":1},
                    {"state":"QUEUED","count":2}
                ],
                "statusContextCountsByState": [
                    {"state":"SUCCESS","count":3}, {"state":"PENDING","count":2},
                    {"state":"ERROR","count":1}
                ],
                "firstFailedName": "menu-pos.test"
            }
        });
        let row = summary(pr, "o/r", Some("main"), Some("ADMIN"), &[], &HashSet::new(), &[]);
        assert_eq!(row["checks"], "failed");
        assert_eq!(row["checkDetails"], json!({
            "total":110, "passed":104, "failed":2, "firstFailedName":"menu-pos.test"
        }));
    }

    #[test]
    fn absent_samples_and_incomplete_counts_do_not_invent_results() {
        let mut rollup = json!({"contexts":{
            "totalCount":101, "checkRunCountsByState":[{"state":"SUCCESS","count":100}],
            "statusContextCountsByState":[{"state":"FAILURE","count":1}], "firstFailedName":null
        }});
        assert_eq!(check_details(&rollup), Some(json!({
            "total":101, "passed":100, "failed":1, "firstFailedName":null
        })));
        rollup["contexts"]["totalCount"] = json!(102);
        assert!(check_details(&rollup).is_none());
        assert!(check_details(&Value::Null).is_none());
    }

    #[tokio::test]
    async fn failure_after_first_page_uses_original_rollup_and_stops_at_first_name() {
        let mut rollup = json!({"id":"original-commit-rollup", "contexts":{
            "totalCount":225, "checkRunCountsByState":[{"state":"SUCCESS","count":223},{"state":"FAILURE","count":2}],
            "statusContextCountsByState":[], "firstFailedName":null,
            "pageInfo":{"hasNextPage":true,"endCursor":"after-first-100"}
        }});
        let mut calls = Vec::new();
        let name = later_failure_name(&rollup, |id, cursor| {
            calls.push((id, cursor));
            std::future::ready(Some(json!({
                "firstFailedName":"menu-pos.test", "pageInfo":{"hasNextPage":true,"endCursor":"after-200"}
            })))
        }).await;
        assert_eq!(name.as_deref(), Some("menu-pos.test"));
        assert_eq!(calls, [("original-commit-rollup".into(), "after-first-100".into())]);

        let unavailable = later_failure_name(&rollup, |_, _| std::future::ready(None)).await;
        assert!(unavailable.is_none());
        assert_eq!(check_details(&rollup).unwrap()["failed"], 2);
        rollup["contexts"]["firstFailedName"] = json!("already known");
        assert!(later_failure_name(&rollup, |_, _| -> std::future::Ready<Option<Value>> {
            panic!("a sampled failure must not request another page")
        }).await.is_none());
    }

    #[test]
    fn linked_builder_name_follows_membership_in_its_own_room() {
        let room: crate::storage::ChatListEntry = serde_json::from_value(json!({
            "id": "room", "kind": "work", "title": "Review", "updatedAt": 0, "archived": false,
            "participants": [
                {"id": "reviewer", "display_name": "Reviewer", "backend": {"kind": "scripted"}},
                {"id": "builder", "display_name": "Asstra", "backend": {"kind": "scripted"}}
            ]
        })).unwrap();
        let mut other_room = room.clone();
        other_room.id = "other".into();
        other_room.participants[1].display_name = "Other builder".into();
        let mut rooms = [other_room, room];
        let queue_row = |rooms: &[crate::storage::ChatListEntry]| {
            summary(pull(), "o/r", Some("main"), Some("ADMIN"), &[linked()], &HashSet::new(), rooms)
        };
        assert_eq!(queue_row(&rooms)["builderName"], "Asstra");
        rooms[1].participants.retain(|p| p.id.as_str() != "builder");
        let row = queue_row(&rooms);
        assert_eq!(row["roomId"], "room");
        assert!(row["builderName"].is_null());
    }

    #[test]
    fn linked_workflow_owns_attention_even_when_viewer_authored_the_pr() {
        let mut link = linked();
        for (phase, fix, draft, expected) in [
            (Phase::Ready, false, false, true),
            (Phase::Failed, false, false, true),
            (Phase::Failed, true, false, false),
            (Phase::Checks, false, false, false),
            (Phase::Ready, false, true, false),
            (Phase::Submitting, false, false, false),
            (Phase::Cancelled, false, false, true),
        ] {
            let mut pr = pull();
            pr.is_draft = draft;
            link.1.phase = phase;
            link.1.fix_requested = fix;
            let row = summary(pr, "o/r", Some("main"), Some("ADMIN"), std::slice::from_ref(&link), &HashSet::new(), &[]);
            assert_eq!(
                row["needsAttention"], expected,
                "{:?} fix={fix} draft={draft}",
                link.1.phase
            );
            assert_eq!(row["roomId"], "room");
            assert_eq!(row["description"], "Updated behavior.");
            assert_eq!(row["mergeReady"], expected);
        }
    }

    #[test]
    fn passing_checks_awaiting_someone_elses_review_do_not_request_attention() {
        let mut pr = pull();
        pr.merge_state_status = "BLOCKED".into();
        pr.review_decision = Some("REVIEW_REQUIRED".into());
        assert_eq!(
            summary(pr, "o/r", Some("main"), Some("ADMIN"), &[linked()], &HashSet::new(), &[])["needsAttention"],
            false
        );
        let mut pr = pull();
        pr.merge_state_status = "BLOCKED".into();
        assert_eq!(
            summary(pr, "o/r", Some("main"), Some("ADMIN"), &[linked()], &HashSet::from([7]), &[])["needsAttention"],
            true
        );
    }

    #[test]
    fn thread_link_is_unique_and_matches_source_target_and_commit() {
        let link = linked();
        let mut fork = pull();
        fork.is_cross_repository = true;
        let mut base = pull();
        base.base_ref_name = "stable".into();
        let mut default_target = pull();
        default_target.base_ref_name = "stable".into();
        assert_eq!(summary(default_target, "o/r", Some("stable"), Some("ADMIN"), std::slice::from_ref(&link), &HashSet::new(), &[])["roomId"], "room");
        let mut moved = pull();
        moved.head_ref_oid = "def0".into();
        for pr in [fork, base, moved] {
            assert!(
                summary(pr, "o/r", Some("main"), Some("ADMIN"), std::slice::from_ref(&link), &HashSet::new(), &[])["roomId"]
                    .is_null()
            );
        }
        assert!(summary(pull(), "o/r", Some("main"), Some("ADMIN"), &[link.clone(), link], &HashSet::new(), &[])["roomId"].is_null());
    }

    #[test]
    fn a_commit_without_checks_reports_none_and_merges_when_github_calls_it_clean() {
        // A repository without CI: GitHub has no rollup for the commit.
        let bare = || {
            let mut pr = pull();
            pr.commits = json!({"nodes":[{"commit":{"statusCheckRollup":null}}]});
            pr
        };
        let row = summary(bare(), "o/r", Some("main"), Some("ADMIN"), &[], &HashSet::new(), &[]);
        assert_eq!(row["checks"], "none");
        assert!(row["checkDetails"].is_null());
        assert_eq!((row["mergeReady"].as_bool(), row["needsAttention"].as_bool()), (Some(true), Some(true)));
        // The builder's thread merges it the same way.
        assert_eq!(summary(bare(), "o/r", Some("main"), Some("ADMIN"), &[linked()], &HashSet::new(), &[])["mergeReady"], true);
        // Checks main requires have not reported: GitHub blocks it, and it is not "no checks".
        let mut waiting = bare();
        waiting.merge_state_status = "BLOCKED".into();
        let row = summary(waiting, "o/r", Some("main"), Some("ADMIN"), &[], &HashSet::new(), &[]);
        assert_eq!((row["checks"].as_str(), row["mergeReady"].as_bool()), (Some("unknown"), Some(false)));
        // No commit to read is not "no checks".
        let mut unread = pull();
        unread.commits = json!({"nodes":[]});
        assert_eq!(summary(unread, "o/r", Some("main"), Some("ADMIN"), &[], &HashSet::new(), &[])["checks"], "unknown");
    }

    #[test]
    fn requested_external_review_has_attention_before_and_after_github_refresh() {
        let mut pr = pull();
        pr.viewer_did_author = false;
        let requested = summary(pr, "o/r", Some("main"), Some("READ"), &[], &HashSet::from([7]), &[]);
        assert_eq!(requested["needsAttention"], true);
        assert_eq!(requested["reviewRequested"], true);
        assert_eq!(requested["canMerge"], false);
        let mut reviewed = pull();
        reviewed.viewer_did_author = false;
        let idle = summary(reviewed, "o/r", Some("main"), Some("WRITE"), &[], &HashSet::new(), &[]);
        assert_eq!(idle["needsAttention"], false);
        assert_eq!(idle["reviewRequested"], false);
        assert_eq!(idle["canMerge"], true);
    }
    #[tokio::test]
    #[ignore = "requires an authenticated GitHub CLI and a repository with an open pull request"]
    async fn live_read_only_project_queue_and_commit_bound_patch() {
        use crate::command::Command;
        let root = std::env::var("APEX_TRIAGE_TEST_PROJECT")
            .expect("set APEX_TRIAGE_TEST_PROJECT to the project path");
        let data = tempfile::tempdir().unwrap();
        let host = crate::test_support::isolated_host_assuming_verified_ui(
            crate::HostPaths {
                data: data.path().to_owned(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        host.project_change(root.clone(), None, "add").unwrap();
        let queue = host
            .call(Command::ProjectTriageQueue { root: root.clone() })
            .await
            .unwrap();
        let pr = &queue["items"][0];
        assert!(pr["description"].is_string());
        assert!(pr["mergeReady"].is_boolean());
        if let Some(details) = pr["checkDetails"].as_object() {
            let total = details["total"].as_u64().unwrap();
            let passed = details["passed"].as_u64().unwrap();
            let failed = details["failed"].as_u64().unwrap();
            assert!(passed + failed <= total);
            assert!(failed > 0 || details["firstFailedName"].is_null());
        }
        let request = |head: String| Command::ProjectTriageDiff {
            root: root.clone(),
            repository: queue["repository"].as_str().unwrap().into(),
            number: pr["number"].as_u64().unwrap(),
            base_head: Some(pr["baseHead"].as_str().unwrap().into()),
            head,
        };
        let diff = host
            .call(request(pr["head"].as_str().unwrap().into()))
            .await
            .unwrap();
        assert!(diff["text"].as_str().unwrap().starts_with("diff --git"));
        assert!(diff["comments"].is_array());
        assert!(host
            .call(request("0".repeat(40)))
            .await
            .unwrap_err()
            .contains("changed"));
        eprintln!(
            "{} PRs, patch for #{}: {} bytes, rejected stale head",
            queue["items"].as_array().unwrap().len(),
            pr["number"],
            diff["text"].as_str().unwrap().len()
        );
    }
}

#[cfg(test)]
#[path = "triage_dispatch_tests.rs"]
mod dispatch_tests;
