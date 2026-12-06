//! What changed in a chat's folder since the chat began, read with git.
//! The starting point is a snapshot of the working tree written as a git
//! tree through a private copy of the index, so the person's staging area,
//! branches and stash never change.

use std::path::{Path, PathBuf};

use apex_core::{ChangeRecord, FileChange, ParticipantId};
use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct ThreadDiff { pub files: Vec<DiffFile>, pub note: Option<String> }
#[derive(Debug, Serialize, PartialEq)]
pub struct DiffFile {
    pub path: String, pub added: usize, pub removed: usize, pub patch: String, pub by: Vec<ParticipantId>,
    /// The diff was too large to send, so `patch` holds only its header.
    #[serde(rename = "patchOmitted", skip_serializing_if = "std::ops::Not::not")]
    pub patch_omitted: bool,
}

/// One entry per file in `patch`, without the diffs that would make the
/// reply too large to send. A paired device reads replies of 8 MiB at most.
/// The line counts stay, and so does each diff's header, which says whether
/// the file was added or deleted.
fn diff_files(cwd: &Path, patch: &str, records: &[ChangeRecord]) -> Vec<DiffFile> {
    let mut left = crate::git_changes::PATCHES_MAX;
    split_patch(patch).into_iter().map(|(path, mut patch)| {
        let counted = FileChange::new(path.clone(), patch.clone());
        let patch_omitted = patch.len() > crate::git_changes::PATCH_MAX.min(left);
        if patch_omitted { patch.truncate(patch.find("\n@@").map_or(0, |at| at + 1)); }
        left = left.saturating_sub(patch.len());
        DiffFile { by: who_changed(cwd, &path, records), added: counted.added, removed: counted.removed, path, patch, patch_omitted }
    }).collect()
}


fn git(project_data: &Path, cwd: &Path, index: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut command = crate::project_process::git_command(project_data, cwd)?;
    command.arg("-C").arg(cwd).args(["-c", "core.quotePath=false"]).args(args);
    if let Some(path) = crate::agents::login_path() { command.env("PATH", path); }
    if let Some(index) = index { command.env("GIT_INDEX_FILE", index); }
    let out = command.output().map_err(|e| format!("could not run git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(any(windows, test))]
pub(crate) fn retry_snapshot_write<T>(mut write: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    // Concurrent writers of the same Git object can briefly fail on Windows.
    // Retry only that diagnostic: six attempts with 775 ms of total delay.
    for delay_ms in [25, 50, 100, 200, 400] {
        match write() {
            Err(error) if error.lines().any(|line| {
                line.starts_with("error: unable to write file ") && line.ends_with(": Permission denied")
            }) => std::thread::sleep(std::time::Duration::from_millis(delay_ms)),
            result => return result,
        }
    }
    write()
}

/// Write the whole working tree (tracked and untracked, minus ignored files)
/// as a git tree and return its id.
pub fn snapshot(project_data: &Path, cwd: &Path) -> Result<String, String> {
    let real = PathBuf::from(git(project_data, cwd, None, &["rev-parse", "--path-format=absolute", "--git-path", "index"])?.trim());
    static NEXT_INDEX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT_INDEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp: PathBuf = real.parent().ok_or("Git index has no parent")?.join(format!("apex-deck-index-{}-{}-{}", std::process::id(), serial,
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    struct TemporaryIndex(PathBuf);
    impl Drop for TemporaryIndex {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_file(self.0.with_extension("lock"));
        }
    }
    // Cover setup errors as well as Git failures after creating the copy.
    let _cleanup = TemporaryIndex(temp.clone());
    // Starting from the real index means only changed files are re-read.
    if real.exists() {
        // Git compares cached file stats with the index timestamp to detect
        // racy-clean same-size edits. A newer copy timestamp hides those edits.
        let modified = std::fs::metadata(&real).and_then(|m| m.modified())
            .map_err(|e| format!("could not read the git index timestamp: {e}"))?;
        std::fs::copy(&real, &temp).map_err(|e| format!("could not copy the git index: {e}"))?;
        std::fs::OpenOptions::new().write(true).open(&temp)
            .and_then(|file| file.set_times(std::fs::FileTimes::new().set_modified(modified)))
            .map_err(|e| format!("could not preserve the temporary index timestamp: {e}"))?;
    }
    // Both commands write only the private index and content-addressed objects,
    // so a failed object write can safely repeat without changing staging.
    let write = || git(project_data, cwd, Some(&temp), &["add", "-A", "--", ":/"])
        .and_then(|_| git(project_data, cwd, Some(&temp), &["write-tree"]));
    #[cfg(windows)]
    let result = retry_snapshot_write(write);
    #[cfg(not(windows))]
    let result = write();
    result.map(|tree| tree.trim().to_string())
}

/// Split `git diff` output into one patch per file, named by its new path,
/// or by its old path when the file was deleted.
pub fn split_patch(patch: &str) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = Vec::new();
    for line in patch.lines() {
        if let Some(header) = line.strip_prefix("diff --git ") {
            let path = header.split_once(" b/").map_or(header, |(_, b)| b);
            files.push((path.to_string(), String::new()));
        }
        if let Some((path, body)) = files.last_mut() {
            if let Some(new_path) = line.strip_prefix("+++ b/") { *path = new_path.strip_suffix('\t').unwrap_or(new_path).to_string(); }
            body.push_str(line);
            body.push('\n');
        }
    }
    files
}

// Adapter reports may use absolute paths or a leading ./.
fn normalized_path(cwd: &Path, path: &str) -> PathBuf {
    let raw = Path::new(path);
    let joined = if raw.is_absolute() { raw.to_path_buf() } else { cwd.join(raw) };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::CurDir => {},
            std::path::Component::ParentDir => { normalized.pop(); },
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Everyone who reported changing `path`, in the order they first did.
fn who_changed(cwd: &Path, path: &str, records: &[ChangeRecord]) -> Vec<ParticipantId> {
    let mut by: Vec<ParticipantId> = Vec::new();
    for r in records.iter().filter(|r| normalized_path(cwd, &r.path) == normalized_path(cwd, path)) {
        if !by.contains(&r.by) { by.push(r.by.clone()); }
    }
    by
}

/// The models' own reports, one entry per file, when git can't help.
fn reported(records: &[ChangeRecord], note: &str) -> ThreadDiff {
    let mut files: Vec<DiffFile> = Vec::new();
    for r in records {
        match files.iter_mut().find(|f| f.path == r.path) {
            Some(f) => { f.added += r.added; f.removed += r.removed; if !f.by.contains(&r.by) { f.by.push(r.by.clone()); } }
            None => files.push(DiffFile { path: r.path.clone(), added: r.added, removed: r.removed, patch: String::new(), by: vec![r.by.clone()], patch_omitted: false }),
        }
    }
    ThreadDiff { files, note: Some(note.to_string()) }
}

pub fn thread_diff_note(records: &[ChangeRecord], note: &str) -> ThreadDiff { reported(records, note) }

/// The diff panel from a patch made in Deck's own snapshot store.
pub fn from_patch(cwd: &Path, patch: &str, records: &[ChangeRecord]) -> ThreadDiff {
    ThreadDiff { files: diff_files(cwd, patch, records), note: None }
}

pub fn thread_diff(project_data: &Path, cwd: &Path, baseline: Option<&str>, records: &[ChangeRecord]) -> ThreadDiff {
    if git(project_data, cwd, None, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        return reported(records, "This folder isn't a git repository, so this lists only the edits the models reported. Files changed by commands aren't included.");
    }
    let Some(start) = baseline else {
        return reported(records, "This thread starts tracking the folder with your next message. Until then, this lists only the edits the models reported.");
    };
    if git(project_data, cwd, None, &["cat-file", "-e", &format!("{start}^{{tree}}")]).is_err() {
        return reported(records, "The starting snapshot is gone (git cleaned it up), so this lists only the edits the models reported.");
    }
    let patch = match snapshot(project_data, cwd).and_then(|now| git(project_data, cwd, None, &["diff", "--no-color", "--no-ext-diff", "--no-renames", "--relative", start, &now])) {
        Ok(patch) => patch,
        Err(error) => return reported(records, &format!("git could not compare the folder ({error}), so this lists only the edits the models reported.")),
    };
    ThreadDiff { files: diff_files(cwd, &patch, records), note: None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{ChangeRecord, ParticipantId};

    const OBJECT_WRITE_DENIED: &str = "error: unable to write file .git/objects/74/1d1c7ce89612c6706f3753acf829468af40adf: Permission denied\nfatal: git-write-tree: error building trees";

    #[test]
    fn snapshot_write_recovers_from_transient_object_contention() {
        let mut attempts = 0;
        let result = retry_snapshot_write(|| {
            attempts += 1;
            if attempts <= 2 { Err(OBJECT_WRITE_DENIED.to_string()) } else { Ok("tree-id") }
        });
        assert_eq!(result, Ok("tree-id"));
        assert_eq!(attempts, 3);
    }

    #[test]
    fn snapshot_write_limits_retries_and_keeps_the_last_error() {
        let mut attempts = 0;
        let result = retry_snapshot_write::<()>(|| {
            attempts += 1;
            Err(format!("{OBJECT_WRITE_DENIED}\nattempt {attempts}"))
        });
        assert_eq!(attempts, 6);
        assert_eq!(result, Err(format!("{OBJECT_WRITE_DENIED}\nattempt 6")));
    }

    #[test]
    fn snapshot_write_does_not_retry_other_git_errors() {
        for error in [
            "fatal: detected dubious ownership in repository",
            "error: unable to write file .git/objects/74/object: No space left on device",
            "error: open('private.txt'): Permission denied",
            "fatal: Unable to create 'index.lock': Permission denied",
        ] {
            let mut attempts = 0;
            let result = retry_snapshot_write::<()>(|| {
                attempts += 1;
                Err(error.to_string())
            });
            assert_eq!(result, Err(error.to_string()));
            assert_eq!(attempts, 1, "retried a permanent or unrelated error: {error}");
        }
    }

    fn repo() -> PathBuf {
        static NEXT_REPO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let serial = NEXT_REPO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("apex-diff-{}-{}-{}", std::process::id(), serial,
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        for args in [&["init", "-q"][..], &["config", "user.email", "t@t"], &["config", "user.name", "t"]] {
            assert!(crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(args).status().unwrap().success());
        }
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(["add", "-A"]).status().unwrap();
        crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(["commit", "-qm", "init"]).status().unwrap();
        dir
    }

    #[test]
    fn concurrent_snapshots_use_independent_indexes() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = repo();
        std::fs::write(dir.join("parallel.txt"), "unchanged\n").unwrap();
        let ready = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..8).map(|_| scope.spawn(|| {
                ready.wait();
                snapshot(project_data.path(), &dir).unwrap()
            })).collect();
            let trees: Vec<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
            assert!(trees.iter().all(|tree| tree == &trees[0]));
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_rehashes_same_size_edits_without_changing_real_index() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = repo();
        git(project_data.path(), &dir, None, &["config", "core.trustctime", "false"]).unwrap();
        git(project_data.path(), &dir, None, &["config", "core.checkstat", "minimal"]).unwrap();
        let cached_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let set_modified = |path: &Path| {
            std::fs::OpenOptions::new().write(true).open(path).unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(cached_time)).unwrap();
        };
        let file = dir.join("a.txt");
        std::fs::write(&file, "old\n").unwrap();
        set_modified(&file);
        git(project_data.path(), &dir, None, &["add", "a.txt"]).unwrap();
        git(project_data.path(), &dir, None, &["commit", "-qm", "cache old contents"]).unwrap();

        // The cached stat still matches, but the original index timestamp
        // requires Git to rehash this potentially racy-clean file.
        std::fs::write(&file, "new\n").unwrap();
        set_modified(&file);
        let index = dir.join(".git/index");
        set_modified(&index);
        let original_index = std::fs::read(&index).unwrap();
        let original_mtime = std::fs::metadata(&index).unwrap().modified().unwrap();

        let tree = snapshot(project_data.path(), &dir).unwrap();
        assert_eq!(git(project_data.path(), &dir, None, &["show", &format!("{tree}:a.txt")]).unwrap(), "new\n");
        assert_eq!(std::fs::read(&index).unwrap(), original_index, "the real index bytes changed");
        assert_eq!(std::fs::metadata(&index).unwrap().modified().unwrap(), original_mtime, "the real index timestamp changed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn record(by: &str, path: &str) -> ChangeRecord {
        ChangeRecord { by: ParticipantId::new(by), path: path.into(), added: 1, removed: 0, seq: 1 }
    }

    #[test]
    fn diff_since_start_includes_new_files_attributes_them_and_leaves_git_alone() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = repo();
        std::fs::write(dir.join("staged.txt"), "s\n").unwrap();
        crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(["add", "staged.txt"]).status().unwrap();
        let status_before = crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(["status", "--porcelain"]).output().unwrap().stdout;

        let start = snapshot(project_data.path(), &dir).unwrap();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.join("new file.txt"), "hi\n").unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/out"), "ignored\n").unwrap();

        let diff = thread_diff(project_data.path(), &dir, Some(&start), &[record("jigga", "a.txt")]);
        assert_eq!(diff.note, None);
        let paths: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "new file.txt"]);
        assert_eq!(diff.files[0].by, vec![ParticipantId::new("jigga")]);
        assert_eq!((diff.files[0].added, diff.files[0].removed), (1, 1));
        assert!(diff.files[1].by.is_empty());

        // The person's staging area and status are untouched (apart from the files we wrote).
        std::fs::remove_file(dir.join("new file.txt")).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        let status_after = crate::project_process::fixture_git_command().arg("-C").arg(&dir).args(["status", "--porcelain"]).output().unwrap().stdout;
        assert_eq!(String::from_utf8_lossy(&status_before), String::from_utf8_lossy(&status_after).replace("?? target/\n", ""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nested_folder_captures_untracked_baseline_and_normalizes_report_paths() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = repo();
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("initial.txt"), "before\n").unwrap();
        let index = std::fs::read(dir.join(".git/index")).unwrap();
        let start = snapshot(project_data.path(), &nested).unwrap();
        std::fs::write(nested.join("initial.txt"), "after\n").unwrap();
        std::fs::write(dir.join("outside.txt"), "outside\n").unwrap();
        let absolute = nested.join("initial.txt").to_string_lossy().into_owned();
        let diff = thread_diff(project_data.path(), &nested, Some(&start), &[record("a", &absolute), record("b", "./initial.txt")]);
        assert_eq!(diff.note, None);
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].path, "initial.txt");
        assert_eq!((diff.files[0].added, diff.files[0].removed), (1, 1));
        assert_eq!(diff.files[0].by, [ParticipantId::new("a"), ParticipantId::new("b")]);
        assert_eq!(std::fs::read(dir.join(".git/index")).unwrap(), index);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_repository_lists_reported_edits_with_a_note() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = std::env::temp_dir().join(format!("apex-nogit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(snapshot(project_data.path(), &dir).is_err());
        let diff = thread_diff(project_data.path(), &dir, None, &[record("null", "x.rs"), record("jigga", "x.rs")]);
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].by, vec![ParticipantId::new("null"), ParticipantId::new("jigga")]);
        assert_eq!(diff.files[0].patch, "");
        assert!(diff.note.unwrap().contains("isn't a git repository"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_baseline_object_falls_back_with_a_note() {
        let project_data = crate::project_process::TestDataDir::new();
        let dir = repo();
        let diff = thread_diff(project_data.path(), &dir, Some("0123456789012345678901234567890123456789"), &[record("a", "a.txt")]);
        assert_eq!(diff.files.len(), 1);
        assert!(diff.note.unwrap().contains("starting snapshot is gone"));
        let diff = thread_diff(project_data.path(), &dir, None, &[]);
        assert!(diff.note.unwrap().contains("next message"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_diff_too_large_to_send_keeps_its_header_and_line_counts() {
        let patch = |path: &str, lines: usize| format!("diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n{}", "+0123456789abcdef\n".repeat(lines));
        // One file over the per-file limit, then enough smaller ones to pass the total.
        let huge = crate::git_changes::PATCH_MAX / 18 + 1;
        let many = crate::git_changes::PATCHES_MAX / (200 * 1024) + 1;
        let all: String = std::iter::once(patch("a-small.txt", 1)).chain([patch("b-huge.txt", huge)]).chain((0..many).map(|n| patch(&format!("c-{n:02}.txt"), 200 * 1024 / 18))).collect();
        let diff = from_patch(Path::new("/work"), &all, &[]);
        let file = |path: &str| diff.files.iter().find(|f| f.path == path).unwrap();
        assert!(file("a-small.txt").patch.ends_with("+0123456789abcdef\n") && !file("a-small.txt").patch_omitted);
        assert!(file("b-huge.txt").patch_omitted);
        assert_eq!(file("b-huge.txt").patch, "diff --git a/b-huge.txt b/b-huge.txt\nnew file mode 100644\n--- /dev/null\n+++ b/b-huge.txt\n");
        assert_eq!((file("b-huge.txt").added, file("b-huge.txt").removed), (huge, 0));
        assert!(!file("c-00.txt").patch_omitted && file(&format!("c-{:02}.txt", many - 1)).patch_omitted);
        let sent = serde_json::to_string(&diff).unwrap();
        assert!(sent.len() < 3 * 1024 * 1024, "the reply is {} bytes", sent.len());
        // Only an omitted diff carries the mark.
        assert_eq!(sent.matches("\"patchOmitted\":true").count(), diff.files.iter().filter(|f| f.patch_omitted).count());
        assert!(!serde_json::to_string(file("a-small.txt")).unwrap().contains("patchOmitted"));
    }

    #[test]
    fn split_patch_names_files_by_their_new_path_and_old_path_when_deleted() {
        let patch = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b\n\
diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let files = split_patch(patch);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].0, "x.rs");
        assert!(files[0].1.ends_with("+b\n"));
        assert_eq!(files[1].0, "gone.rs");
        assert_eq!(split_patch(""), vec![]);
    }
}
