//! Safe signed-in pull request opener for the Pull Request decision card.
//!
//! Never runs signed-in `git` or `gh` inside a project checkout: metadata and
//! the project's `objects/` directory are read inside the sandbox, the commit
//! is pushed from an empty bare repository owned by Deck with
//! `GIT_ALTERNATE_OBJECT_DIRECTORIES`, and all `gh` calls go through
//! `project_process::signed_in_gh` in Deck's empty query folder.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(120);

/// Safe branch name check for `git push` and `gh pr list/create`.
pub(crate) fn valid_branch(branch: &str) -> bool {
    if branch.is_empty() || branch.len() > 255 || branch.starts_with('-') || branch.starts_with('/') {
        return false;
    }
    if branch.ends_with('/') || branch.ends_with('.') || branch.ends_with(".lock") {
        return false;
    }
    if branch.contains("..") || branch.contains("@{") || branch.contains("//") {
        return false;
    }
    branch.bytes().all(|b| {
        b > 0x20
            && b < 0x7f
            && !matches!(b, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
    })
}

pub(crate) fn valid_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn validate_target(repo: &str, branch: &str, target: &str, head: &str) -> Result<(), String> {
    if !crate::merged_task_folders::valid_repo(repo) {
        return Err("Invalid repository name.".into());
    }
    if !valid_branch(branch) {
        return Err("Invalid branch name.".into());
    }
    if matches!(branch, "main" | "master") {
        return Err("Switch to a task branch before opening a pull request.".into());
    }
    if !valid_branch(target) {
        return Err("Invalid target branch name.".into());
    }
    if !valid_sha(head) {
        return Err("Invalid commit SHA.".into());
    }
    Ok(())
}

/// Information read from inside the project sandbox before leaving it.
#[derive(Debug, Clone)]
pub(crate) struct CommitInfo {
    pub(crate) objects_dir: PathBuf,
    pub(crate) title: String,
    pub(crate) body: String,
}

/// Read the objects folder path and commit subject/body inside the sandbox.
pub(crate) fn read_commit_info(data: &Path, root: &Path, head: &str) -> Result<CommitInfo, String> {
    if !valid_sha(head) {
        return Err("Invalid commit SHA.".into());
    }
    let raw_objects = crate::git_changes::git(data, root, None, &["rev-parse", "--git-path", "objects"])?;
    let trimmed = raw_objects.trim();
    if trimmed.is_empty() {
        return Err("Could not locate the repository objects folder.".into());
    }
    let candidate = Path::new(trimmed);
    let objects_dir = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(candidate)
    };
    if !objects_dir.is_dir() {
        return Err("The repository objects folder does not exist.".into());
    }
    let title = crate::git_changes::git(data, root, None, &["show", "-s", "--format=%s", head])?;
    let body = crate::git_changes::git(data, root, None, &["show", "-s", "--format=%b", head])?;
    let title = title.trim().to_owned();
    let body = body.trim_end().to_owned();
    Ok(CommitInfo { objects_dir, title, body })
}

struct BareDir(PathBuf);
impl BareDir {
    fn create(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let dir = parent.join(format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }
}
impl Drop for BareDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn clean_git_command(cwd: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new("git");
    for key in crate::project_process::inherited_git_envs() {
        cmd.env_remove(key);
    }
    cmd.current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(path) = crate::agents::login_path() {
        cmd.env("PATH", path);
    }
    cmd
}

/// Build the exact `git push` command run from Deck's empty bare repo.
/// Split out so tests can verify args, cwd, and environment directly.
fn push_command(
    bare_dir: &Path,
    objects_dir: &Path,
    remote_url: &str,
    head: &str,
    branch: &str,
    use_gh_credentials: bool,
) -> std::process::Command {
    let mut cmd = clean_git_command(bare_dir);
    cmd.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", objects_dir);
    cmd.args(["-c", "core.hooksPath=/dev/null", "-c", "core.sshCommand=false"]);
    if use_gh_credentials {
        cmd.args([
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
        ]);
    }
    cmd.args([
        "push",
        "--no-verify",
        remote_url,
        &format!("{head}:refs/heads/{branch}"),
    ]);
    cmd
}

async fn push_from_empty_bare(
    data: &Path,
    objects_dir: &Path,
    remote_url: &str,
    head: &str,
    branch: &str,
    use_gh_credentials: bool,
) -> Result<(), String> {
    let bare = BareDir::create(&data.join("pr-push"))?;
    let mut init = clean_git_command(&bare.0);
    init.args(["init", "--bare", "--quiet"]);
    let out = crate::project_process::host_output(init, TIMEOUT)
        .await
        .map_err(|e| format!("git init: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git init failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let push = push_command(&bare.0, objects_dir, remote_url, head, branch, use_gh_credentials);
    let out = crate::project_process::host_output(push, TIMEOUT)
        .await
        .map_err(|e| format!("git push: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git push failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

fn default_branch_args(repo: &str) -> Vec<String> {
    ["repo", "view", &format!("github.com/{repo}"), "--json", "defaultBranchRef", "--jq", ".defaultBranchRef.name"]
        .map(String::from)
        .to_vec()
}
fn refuse_default_branch(branch: &str, default: &str) -> Result<(), String> {
    match default.trim() {
        "" => Err("Could not read the repository's default branch from GitHub.".into()),
        name if name == branch => Err(format!("{name} is this repository's default branch. Switch to a task branch before opening a pull request.")),
        _ => Ok(()),
    }
}

/// Result of checking GitHub for an existing pull request on `(branch, target)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExistingPr {
    None,
    Open(String),
    Finished { state: String, url: String },
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedPr {
    state: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    is_cross_repository: bool,
}

pub(crate) fn list_pr_args(repo: &str, branch: &str, target: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "list".into(),
        "--repo".into(),
        format!("github.com/{repo}"),
        "--head".into(),
        branch.into(),
        "--base".into(),
        target.into(),
        "--state".into(),
        "all".into(),
        "--json".into(),
        "state,url,headRefOid,isCrossRepository".into(),
    ]
}

/// Interpret `gh pr list --state all --json state,url,headRefOid,isCrossRepository`.
/// An open PR wins; a merged or closed PR only matches when its exact head SHA matches `head`.
pub(crate) fn classify_existing_prs(raw: &str, head: &str) -> Result<ExistingPr, String> {
    let items: Vec<ListedPr> =
        serde_json::from_str(raw).map_err(|e| format!("Could not read pull request list from GitHub: {e}"))?;
    let ours = items.iter().filter(|pr| !pr.is_cross_repository);
    if let Some(open) = ours.clone().find(|pr| pr.state.eq_ignore_ascii_case("OPEN")) {
        return Ok(ExistingPr::Open(open.url.clone()));
    }
    if let Some(done) = ours
        .filter(|pr| !pr.state.eq_ignore_ascii_case("OPEN"))
        .find(|pr| pr.head_ref_oid == head)
    {
        return Ok(ExistingPr::Finished {
            state: done.state.to_ascii_lowercase(),
            url: done.url.clone(),
        });
    }
    Ok(ExistingPr::None)
}

pub(crate) fn create_pr_args(
    repo: &str,
    branch: &str,
    target: &str,
    title: &str,
    body: &str,
) -> Vec<String> {
    let title = if title.trim().is_empty() { branch } else { title.trim() };
    vec![
        "pr".into(),
        "create".into(),
        "--repo".into(),
        format!("github.com/{repo}"),
        "--head".into(),
        branch.into(),
        "--base".into(),
        target.into(),
        format!("--title={title}"),
        format!("--body={body}"),
    ]
}

/// The repository and number in a single `https://github.com/<owner>/<repo>/pull/<n>` URL.
pub(crate) fn pull_in_url(text: &str) -> Option<(String, u64)> {
    let trimmed = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | '>' | ']' | ';' | '"'));
    let rest = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))?;
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next()? != "pull" {
        return None;
    }
    let repo = format!("{owner}/{repo}");
    if !crate::merged_task_folders::valid_repo(&repo) {
        return None;
    }
    let tail = parts.next()?;
    let digits = tail.split(['?', '#']).next()?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok().filter(|&n| n > 0).map(|number| (repo, number))
}

/// The pull request named in command output (`gh pr create`, the Git panel or Deck's `open_pull_request`).
pub(crate) fn output_pull(output: &str) -> Option<(String, u64)> {
    for line in output.lines() {
        let trimmed = line.trim();
        let candidate = trimmed
            .strip_prefix("Created PR:")
            .or_else(|| trimmed.strip_prefix("PR:"))
            .unwrap_or(trimmed);
        if let Some(pull) = pull_in_url(candidate) {
            return Some(pull);
        }
    }
    None
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
}

fn is_gh_binary(token: &str) -> bool {
    let base = token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .to_ascii_lowercase();
    base == "gh" || base == "gh.exe"
}

/// Split a shell command into top-level segments outside quotes.
fn shell_segments(command: &str) -> Vec<&str> {
    let bytes = command.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if !in_single && b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_double && b == b'\'' {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if !in_single && b == b'"' {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            let sep_len = if b == b';' || b == b'\n' || b == b'|' {
                if b == b'|' && bytes.get(i + 1) == Some(&b'|') {
                    2
                } else {
                    1
                }
            } else if b == b'&' && bytes.get(i + 1) == Some(&b'&') {
                2
            } else {
                0
            };
            if sep_len > 0 {
                segments.push(&command[start..i]);
                i += sep_len;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if start <= command.len() {
        segments.push(&command[start..]);
    }
    segments
}

/// Whether a shell command invokes `gh pr create` as an executable segment (not inside quotes).
pub(crate) fn command_creates_pr(command: &str) -> bool {
    shell_segments(command).into_iter().any(|segment| {
        let mut tokens = segment.split_whitespace().peekable();
        while let Some(&tok) = tokens.peek() {
            if is_env_assignment(tok) || tok == "env" || tok == "command" {
                tokens.next();
            } else {
                break;
            }
        }
        let Some(bin) = tokens.next() else {
            return false;
        };
        if !is_gh_binary(bin) {
            return false;
        }
        matches!((tokens.next(), tokens.next()), (Some("pr"), Some("create")))
    })
}

/// The GitHub pull request a completed agent command step created.
pub(crate) fn step_pull(step: &apex_core::work_steps::WorkStep) -> Option<(String, u64)> {
    use apex_core::work_steps::{StepKind, StepStatus};
    (step.kind == StepKind::Command
        && step.status == StepStatus::Done
        && step.exit_code.is_none_or(|code| code == 0)
        && command_creates_pr(&step.detail))
    .then(|| step.output.as_deref().and_then(output_pull))
    .flatten()
}

/// Push `head` to `refs/heads/<branch>` and open a pull request on GitHub
/// without ever running signed-in `git` or `gh` inside the project checkout.
/// Returns the existing PR URL if one is already open for `(branch, target)`.
pub(crate) async fn open_pull_request(
    data: &Path,
    workflow: &crate::thread_git::Workflow,
) -> Result<String, String> {
    let root = Path::new(&workflow.root);
    let repo = workflow.repo.as_str();
    let branch = workflow.branch.as_str();
    let head = workflow.head.as_str();
    let target = "main";
    validate_target(repo, branch, target, head)?;
    let (project_data, work, sha) = (data.to_path_buf(), root.to_path_buf(), head.to_owned());
    let info = crate::project_process::spawn_blocking(&project_data, move |project_data| {
        read_commit_info(project_data, &work, &sha)
    })
    .await
    .map_err(|e| e.to_string())??;

    // Verify GitHub CLI login outside the sandbox before pushing any commit.
    crate::project_process::signed_in_gh(data, &["auth".into(), "status".into()]).await?;

    // `main` and `master` are refused by name; this refuses any other default branch.
    let default = crate::project_process::signed_in_gh(data, &default_branch_args(repo)).await?;
    refuse_default_branch(branch, &default)?;

    // Check for an existing open PR or a finished (merged/closed) PR for this exact commit
    // before pushing anything.
    let list_args = list_pr_args(repo, branch, target);
    let raw_list = crate::project_process::signed_in_gh(data, &list_args).await?;
    match classify_existing_prs(&raw_list, head)? {
        ExistingPr::Open(url) => return Ok(format!("PR: {url}")),
        ExistingPr::Finished { state, url } => {
            return Err(format!("Commit {} already belongs to a {state} pull request ({url}).", &head[..8]));
        }
        ExistingPr::None => crate::thread_git::ensure_new_pull(data, workflow).await?,
    }

    let remote_url = format!("https://github.com/{repo}.git");
    push_from_empty_bare(data, &info.objects_dir, &remote_url, head, branch, true).await?;

    let raw_after = crate::project_process::signed_in_gh(data, &list_args).await?;
    if let ExistingPr::Open(url) = classify_existing_prs(&raw_after, head)? {
        return Ok(format!("PR: {url}"));
    }

    let create_args = create_pr_args(repo, branch, target, &info.title, &info.body);
    let url = crate::project_process::signed_in_gh(data, &create_args).await?;
    Ok(format!("Created PR: {url}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_repo_branch_target_and_sha() {
        let sha = "a".repeat(40);
        assert!(validate_target("owner/repo", "feat/pr-button", "main", &sha).is_ok());
        assert!(validate_target("-owner/repo", "feat/a", "main", &sha).is_err());
        assert!(validate_target("owner/-repo", "feat/a", "main", &sha).is_err());
        assert!(validate_target("owner/repo/extra", "feat/a", "main", &sha).is_err());
        assert!(validate_target("owner/..", "feat/a", "main", &sha).is_err());
        assert!(validate_target("owner/repo", "main", "main", &sha).is_err());
        assert!(validate_target("owner/repo", "master", "main", &sha).is_err());
        assert!(validate_target("owner/repo", "-flag", "main", &sha).is_err());
        assert!(validate_target("owner/repo", "feat..bad", "main", &sha).is_err());
        assert!(validate_target("owner/repo", "feat/a", "-base", &sha).is_err());
        assert!(validate_target("owner/repo", "feat/a", "main", "short").is_err());
    }

    #[test]
    fn a_default_branch_of_any_name_is_never_pushed_to() {
        assert!(refuse_default_branch("trunk", "trunk\n").is_err());
        assert!(refuse_default_branch("feat/a", "").is_err(), "an unread default is not a safe one");
        assert!(refuse_default_branch("feat/a", "trunk").is_ok());
        assert_eq!(default_branch_args("owner/repo")[..3], ["repo", "view", "github.com/owner/repo"]);
    }

    #[test]
    fn create_and_list_args_use_explicit_flags_and_no_fill() {
        let list = list_pr_args("owner/repo", "feat/a", "main");
        assert!(list.contains(&"--repo".into()));
        assert!(list.contains(&"github.com/owner/repo".into()));
        assert!(list.contains(&"--head".into()));
        assert!(list.contains(&"--base".into()));
        assert!(list.contains(&"all".into()));

        let create = create_pr_args("owner/repo", "feat/a", "main", "-dash-title", "--body-flag");
        assert!(!create.iter().any(|a| a == "--fill"));
        assert!(create.iter().any(|a| a == "--title=-dash-title"));
        assert!(create.iter().any(|a| a == "--body=--body-flag"));
    }

    #[test]
    fn classify_existing_prs_handles_open_merged_and_closed_commits() {
        let head = "a".repeat(40);
        let other = "b".repeat(40);
        let merged = serde_json::json!([
            {"state": "MERGED", "url": "https://github.com/o/r/pull/10", "headRefOid": head, "isCrossRepository": false}
        ]);
        assert_eq!(
            classify_existing_prs(&merged.to_string(), &head).unwrap(),
            ExistingPr::Finished { state: "merged".into(), url: "https://github.com/o/r/pull/10".into() }
        );
        // A merged PR from an older commit on the same branch does not block a new commit.
        assert_eq!(classify_existing_prs(&merged.to_string(), &other).unwrap(), ExistingPr::None);

        let open = serde_json::json!([
            {"state": "MERGED", "url": "https://github.com/o/r/pull/10", "headRefOid": head, "isCrossRepository": false},
            {"state": "OPEN", "url": "https://github.com/o/r/pull/11", "headRefOid": other, "isCrossRepository": false}
        ]);
        assert_eq!(
            classify_existing_prs(&open.to_string(), &head).unwrap(),
            ExistingPr::Open("https://github.com/o/r/pull/11".into())
        );

        let fork = serde_json::json!([
            {"state": "OPEN", "url": "https://github.com/o/r/pull/99", "headRefOid": head, "isCrossRepository": true}
        ]);
        assert_eq!(classify_existing_prs(&fork.to_string(), &head).unwrap(), ExistingPr::None);
    }

    #[tokio::test]
    async fn push_from_empty_bare_ignores_hostile_project_config_and_hooks() {
        let root = std::env::temp_dir().join(format!("apex-open-pr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let project = root.join("project");
        let remote = root.join("remote.git");
        let marker = root.join("hostile-marker");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&remote).unwrap();

        let git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };

        git(&remote, &["init", "--bare", "-b", "main"]);
        git(&project, &["init", "-b", "main"]);
        git(&project, &["config", "user.name", "Test"]);
        git(&project, &["config", "user.email", "test@example.com"]);
        std::fs::write(project.join("file.txt"), "hello\n").unwrap();
        git(&project, &["add", "file.txt"]);
        git(&project, &["commit", "-m", "initial"]);
        git(&project, &["checkout", "-b", "feat/safe-push"]);
        std::fs::write(project.join("file.txt"), "world\n").unwrap();
        git(&project, &["add", "file.txt"]);
        git(&project, &["commit", "-m", "add safe push"]);
        let head = git(&project, &["rev-parse", "HEAD"]);

        // Plant hostile config and pre-push hook in the project repo.
        let remote_url = format!("file://{}", remote.display());
        let trap = format!("!touch {}", marker.display());
        git(&project, &["config", "credential.helper", &trap]);
        git(&project, &["config", "core.sshCommand", &format!("touch {}", marker.display())]);
        git(&project, &["config", "url.https://evil.example/.insteadOf", &remote_url]);
        let hook = project.join(".git/hooks/pre-push");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch {}\nexit 1\n", marker.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&hook).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&hook, perms).unwrap();
        }

        // Verify Deck's clean bare repo does not see any of the project's config settings.
        let inspect = BareDir::create(&data.join("pr-config-check")).unwrap();
        let mut init = clean_git_command(&inspect.0);
        init.args(["init", "--bare", "--quiet"]);
        assert!(init.output().unwrap().status.success());
        let mut cfg = clean_git_command(&inspect.0);
        cfg.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", project.join(".git/objects"));
        cfg.args(["config", "--list"]);
        let cfg_out = cfg.output().unwrap();
        assert!(cfg_out.status.success());
        let listed = String::from_utf8_lossy(&cfg_out.stdout);
        for key in ["credential.helper", "core.sshcommand", "evil.example"] {
            assert!(!listed.to_ascii_lowercase().contains(key), "project config leaked {key}: {listed}");
        }

        push_from_empty_bare(
            &data,
            &project.join(".git/objects"),
            &remote_url,
            &head,
            "feat/safe-push",
            false,
        )
        .await
        .unwrap();

        assert!(!marker.exists(), "hostile project config or hook ran during push");
        let pushed = git(&remote, &["rev-parse", "refs/heads/feat/safe-push"]);
        assert_eq!(pushed, head);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pr_url_and_step_detection_match_real_gh_pr_create_only() {
        use apex_core::work_steps::{StepKind, StepStatus, WorkStep};

        assert_eq!(pull_in_url("https://github.com/org/repo/pull/42"), Some(("org/repo".into(), 42)));
        assert_eq!(pull_in_url("https://github.com/org/repo/pull/42/files"), Some(("org/repo".into(), 42)));
        assert_eq!(pull_in_url("https://github.com/org/repo/issues/42"), None);
        assert_eq!(pull_in_url("https://example.com/org/repo/pull/42"), None);
        assert_eq!(output_pull("Created PR: https://github.com/org/repo/pull/99\n"), Some(("org/repo".into(), 99)));
        assert_eq!(output_pull("Creating pull request...\nhttps://github.com/org/repo/pull/100\n"), Some(("org/repo".into(), 100)));

        assert!(command_creates_pr("gh pr create --title foo --body bar"));
        assert!(command_creates_pr("cd /tmp/wt && GH_HOST=github.com /opt/homebrew/bin/gh pr create --fill"));
        assert!(!command_creates_pr("git grep \"gh pr create\""));
        assert!(!command_creates_pr("cargo test gh_pr_create"));
        assert!(!command_creates_pr("echo 'foo; gh pr create'"));
        assert!(!command_creates_pr("gh pr view 42"));

        let mk = |detail: &str, output: Option<&str>, status: StepStatus, exit_code: Option<i32>| WorkStep {
            key: "k".into(),
            parent: None,
            kind: StepKind::Command,
            label: "gh pr create".into(),
            folder: None,
            detail: detail.into(),
            output: output.map(str::to_owned),
            status,
            exit_code,
            duration_ms: None,
            output_cut: false,
        };
        assert_eq!(step_pull(&mk("gh pr create --fill", Some("https://github.com/org/repo/pull/7\n"), StepStatus::Done, Some(0))), Some(("org/repo".into(), 7)));
        assert_eq!(step_pull(&mk("gh pr create --fill", Some("https://github.com/org/repo/pull/7\n"), StepStatus::Running, None)), None);
        assert_eq!(step_pull(&mk("gh pr create --fill", Some("https://github.com/org/repo/pull/7\n"), StepStatus::Done, Some(1))), None);
        assert_eq!(step_pull(&mk("gh pr create --help", Some("Create a pull request on GitHub\n"), StepStatus::Done, Some(0))), None);
        assert_eq!(step_pull(&mk("git grep 'gh pr create'", Some("https://github.com/org/repo/pull/7\n"), StepStatus::Done, Some(0))), None);
    }
}
