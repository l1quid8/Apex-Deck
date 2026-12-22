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

/// `owner/name` in GitHub's own characters, neither starting with a dash.
pub(crate) fn valid_repo(repo: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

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
    if !valid_repo(repo) {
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
        "open".into(),
        "--json".into(),
        "url".into(),
        "--jq".into(),
        ".[0].url // empty".into(),
    ]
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

/// Push `head` to `refs/heads/<branch>` and open a pull request on GitHub
/// without ever running signed-in `git` or `gh` inside the project checkout.
/// Returns the existing PR URL if one is already open for `(branch, target)`.
pub(crate) async fn open_pull_request(
    data: &Path,
    root: &Path,
    repo: &str,
    branch: &str,
    target: &str,
    head: &str,
) -> Result<String, String> {
    validate_target(repo, branch, target, head)?;
    let (project_data, work, sha) = (data.to_path_buf(), root.to_path_buf(), head.to_owned());
    let info = crate::project_process::spawn_blocking(&project_data, move |project_data| {
        read_commit_info(project_data, &work, &sha)
    })
    .await
    .map_err(|e| e.to_string())??;

    // Verify GitHub CLI login outside the sandbox before pushing any commit.
    crate::project_process::signed_in_gh(data, &["auth".into(), "status".into()]).await?;

    let remote_url = format!("https://github.com/{repo}.git");
    push_from_empty_bare(data, &info.objects_dir, &remote_url, head, branch, true).await?;

    let list_args = list_pr_args(repo, branch, target);
    let existing = crate::project_process::signed_in_gh(data, &list_args).await?;
    if !existing.is_empty() {
        return Ok(format!("PR: {existing}"));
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
    fn create_and_list_args_use_explicit_flags_and_no_fill() {
        let list = list_pr_args("owner/repo", "feat/a", "main");
        assert!(list.contains(&"--repo".into()));
        assert!(list.contains(&"github.com/owner/repo".into()));
        assert!(list.contains(&"--head".into()));
        assert!(list.contains(&"--base".into()));

        let create = create_pr_args("owner/repo", "feat/a", "main", "-dash-title", "--body-flag");
        assert!(!create.iter().any(|a| a == "--fill"));
        assert!(create.iter().any(|a| a == "--title=-dash-title"));
        assert!(create.iter().any(|a| a == "--body=--body-flag"));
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
        let trap = format!("!touch {}", marker.display());
        git(&project, &["config", "credential.helper", &trap]);
        git(&project, &["config", "core.sshCommand", &format!("touch {}", marker.display())]);
        git(&project, &["config", "url.https://evil.example/.insteadOf", &remote.display().to_string()]);
        let hook = project.join(".git/hooks/pre-push");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch {}\nexit 1\n", marker.display())).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&hook).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&hook, perms).unwrap();
        }

        let remote_url = format!("file://{}", remote.display());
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
}
