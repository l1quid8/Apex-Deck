//! Refuses unsafe folders rather than protecting files inside them, because a
//! list of files to protect can never be complete. Everything is
//! compared by resolved path, by device and inode, and through the mount table,
//! so a symlink, `..`, a change of case or any bind mount gets the same answer.
use std::collections::HashSet;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const REFUSED_MESSAGE: &str =
    "This folder holds your login files. Pick a folder inside it, or use Full.";

#[derive(Debug, PartialEq, Eq)]
pub struct Refused(pub PathBuf);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(REFUSED_MESSAGE) }
}

/// What a writable folder must stay clear of.
#[derive(Debug, Default, Clone)]
pub struct Guard {
    pub home: PathBuf,
    /// Refused if the folder is inside one of these or contains one.
    pub protected: Vec<PathBuf>,
    /// Refused if the folder contains one of these.
    pub path_dirs: Vec<PathBuf>,
    pub executables: Vec<PathBuf>,
    /// The one folder inside a protected one this launch may write: a bot copy's
    /// work tree, a task's worktree, or — for Deck's own Git — the empty folder
    /// it is about to create. Copies and task checkouts are made in the data
    /// folder, and a jailed process may write to nothing else in there.
    pub own_folder: Option<PathBuf>,
}

/// The longest existing part resolved, with the missing rest put back, so a
/// protected path that doesn't exist yet is still compared correctly.
pub fn resolved(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return missing.iter().rev().fold(real, |p: PathBuf, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => { missing.push(name.to_owned()); at = parent; }
            _ => return path.to_path_buf(),
        }
    }
}

fn file_id(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// Device and inode of `path` and each folder above it.
fn chain(path: &Path) -> HashSet<(u64, u64)> {
    path.ancestors().filter_map(file_id).collect()
}

/// True when `outer` is `inner` or a folder above it, by path or by identity.
fn contains(outer: &Path, inner: &Path) -> bool {
    inner.starts_with(outer) || file_id(outer).is_some_and(|id| chain(inner).contains(&id))
}

/// One mounted subtree: which filesystem, which folder of it, and where it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mount { dev: String, root: PathBuf, at: PathBuf }

/// The mount table. A bind mount makes the same content appear under an unrelated
/// path, and no walk up from a path can see that, so content is compared as
/// (device, path inside that filesystem). Read fresh for every launch.
#[derive(Debug, Default, Clone)]
pub struct Mounts(Vec<Mount>);

/// `/proc/self/mountinfo` writes space, tab, newline and backslash as `\ooo`.
fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let code = (bytes[at] == b'\\').then(|| bytes.get(at + 1..at + 4)).flatten()
            .and_then(|o| std::str::from_utf8(o).ok())
            .and_then(|o| u8::from_str_radix(o, 8).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 4 } else { 1 };
    }
    std::ffi::OsString::from_vec(out).into()
}

impl Mounts {
    pub fn parse(text: &str) -> Option<Self> {
        let mut out = Vec::new();
        for line in text.lines() {
            let mut fields = line.split(' ').skip(2);
            let (dev, root, at) = (fields.next()?, fields.next()?, fields.next()?);
            out.push(Mount { dev: dev.to_owned(), root: unescape(root), at: unescape(at) });
        }
        Some(Self(out))
    }

    /// An error here must stop the launch: without the table nothing is proven.
    #[cfg(target_os = "linux")]
    pub fn current() -> std::io::Result<Self> {
        let text = std::fs::read_to_string("/proc/self/mountinfo")?;
        Self::parse(&text).filter(|table| !table.0.is_empty())
            .ok_or_else(|| std::io::Error::other("unreadable mount table"))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn current() -> std::io::Result<Self> {
        Ok(Self::default())
    }

    /// True when anything is mounted at or below `folder`, other than what it's on.
    pub fn nested_in(&self, folder: &Path) -> bool {
        self.0.iter().any(|m| m.at.starts_with(folder))
    }

    /// Where a path's content really lives. The last of equal mount points wins.
    fn place(&self, path: &Path) -> (String, PathBuf) {
        let top = self.0.iter().filter(|m| path.starts_with(&m.at))
            .max_by_key(|m| m.at.components().count());
        match top.and_then(|m| Some((m, path.strip_prefix(&m.at).ok()?))) {
            Some((m, rest)) => (m.dev.clone(), m.root.join(rest)),
            None => (String::new(), path.to_path_buf()),
        }
    }

    /// The folder and every mount below it: all a recursive bind brings along.
    fn views(&self, folder: &Path) -> Vec<(PathBuf, (String, PathBuf))> {
        let nested = self.0.iter().filter(|m| m.at != folder && m.at.starts_with(folder))
            .map(|m| (m.at.clone(), (m.dev.clone(), m.root.clone())));
        std::iter::once((folder.to_path_buf(), self.place(folder))).chain(nested).collect()
    }

    /// All the content inside a protected item: it and every filesystem mounted
    /// below it. A view of one of those is the item's content under another name.
    fn contents(&self, item: &Path) -> Vec<(String, PathBuf)> {
        self.views(item).into_iter().map(|(_, place)| place).collect()
    }

    /// Where the content at `place` shows inside `folder`, under any name.
    fn shows(&self, folder: &Path, place: &(String, PathBuf)) -> Vec<PathBuf> {
        self.views(folder).into_iter().filter(|(_, view)| view.0 == place.0)
            .filter_map(|(at, view)| Some(at.join(place.1.strip_prefix(&view.1).ok()?)))
            .collect()
    }

    /// The parts of `folder` that are really content from inside `place`.
    fn pieces_of(&self, folder: &Path, place: &(String, PathBuf)) -> Vec<PathBuf> {
        self.views(folder).into_iter()
            .filter(|(_, view)| view.0 == place.0 && view.1.starts_with(&place.1))
            .map(|(at, _)| at).collect()
    }
}

/// True when the resolved folder `real` is inside `item`, holds it, or shows any
/// of its content under another name. Works for a path that doesn't exist yet.
fn touches(real: &Path, item: &Path, mounts: &Mounts) -> bool {
    contains(real, item) || contains(item, real) || mounts.contents(item).iter().any(|place| {
        !mounts.shows(real, place).is_empty() || !mounts.pieces_of(real, place).is_empty()
    })
}

/// This bot copy's own work tree: `<data>/bot-copies/<thread>/<bot>/work`.
///
/// `None` unless both names are a single plain component, so no thread or bot id
/// can point the exception at another folder — or the guard would allow exactly
/// the folder it names.
pub fn copy_work(data_dir: &Path, thread: &str, bot: &str) -> Option<PathBuf> {
    let plain = |name: &str| !name.is_empty() && name != "." && name != ".."
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (plain(thread) && plain(bot)).then(|| data_dir.join("bot-copies").join(thread).join(bot).join("work"))
}

/// The folder Deck itself makes inside the data folder for a checkout: a bot
/// copy's `<thread>/<bot>/work`, or a task's `worktree`, `integration` or
/// `recovery` checkout.
///
/// `None` for everything else in there — keys, sessions, jail homes and the
/// `copy.json` or task records beside a checkout — so a launch can only be
/// handed a folder of this shape, whatever a caller passes.
pub fn deck_checkout(data_dir: &Path, path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(data_dir).ok()?;
    let parts: Vec<&std::ffi::OsStr> = rest.iter().collect();
    let plain = |part: &std::ffi::OsStr| part.to_str().is_some_and(|name| !name.is_empty()
        && name != "." && name != ".."
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')));
    let named = |part: &std::ffi::OsStr, name: &str| part == std::ffi::OsStr::new(name);
    let copy = parts.len() == 4 && named(parts[0], "bot-copies") && plain(parts[1]) && plain(parts[2]) && named(parts[3], "work");
    let task = parts.len() == 4 && named(parts[0], "apex-agent") && named(parts[1], "tasks") && plain(parts[2])
        && ["worktree", "integration", "recovery"].iter().any(|name| named(parts[3], name));
    (copy || task).then(|| path.to_path_buf())
}

/// The one folder inside a protected folder this launch may write, when `real`
/// is that folder or inside it. `None` for the `copy.json` beside a copy, the
/// folder above it, another bot's copy and for a folder with a mount inside it:
/// a bind brings whatever it shows along, and the path's shape can't tell.
fn own_folder_allowed(real: &Path, guard: &Guard, mounts: &Mounts) -> Option<PathBuf> {
    let allowed = guard.own_folder.as_deref().map(resolved)?;
    (contains(&allowed, real) && !mounts.nested_in(&allowed)).then_some(allowed)
}

/// True when a jailed bot must not write to the resolved folder `real`.
fn unsafe_to_write(real: &Path, guard: &Guard, mounts: &Mounts) -> bool {
    // Home and PATH folders count only their own content: a project that is
    // its own mount under home isn't home.
    let holds = |item: &Path| contains(real, item) || !mounts.shows(real, &mounts.place(item)).is_empty();
    if real == Path::new("/") || holds(&resolved(&guard.home)) { return true; }
    // This launch's own folder is excepted only from the protection it lives in:
    // its data folder and the folders above that. The data folder's other
    // folders — keys, sessions, other bots' copies — stay refused.
    let own = own_folder_allowed(real, guard, mounts);
    guard.protected.iter().any(|item| {
        let item = resolved(item);
        touches(real, &item, mounts) && !own.as_deref().is_some_and(|allowed| contains(&item, &allowed))
    })
        || guard.path_dirs.iter().chain(&guard.executables).any(|item| holds(&resolved(item)))
}

/// The resolved folder if a jailed bot may write to it, rechecked at each launch.
pub fn check_writable(path: &Path, guard: &Guard, mounts: &Mounts) -> Result<PathBuf, Refused> {
    let real = path.canonicalize().map_err(|_| Refused(path.to_path_buf()))?;
    if unsafe_to_write(&real, guard, mounts) { Err(Refused(real)) } else { Ok(real) }
}

/// The resolved folder if a jailed bot may read it. Nothing is hidden inside a
/// live bind, because a hide can't hold: a path that's missing has nothing to
/// cover, and the kernel drops a mount whose path is replaced outside the jail,
/// which an atomic save or a fresh login does.
pub fn check_read(path: &Path, protected: &[PathBuf], mounts: &Mounts) -> Result<PathBuf, Refused> {
    let real = resolved(path);
    if protected.iter().any(|item| touches(&real, &resolved(item), mounts)) { Err(Refused(real)) } else { Ok(real) }
}

/// Checks whether a canonicalized file path is safe to bind read-only into
/// `/.apex/bin/` for a jailed launch. Files outside all protected folders pass
/// immediately. Files inside a protected folder are refused unless they pass
/// every strictly protected root (including `data_dir`, `.config`, `.ssh`,
/// `.gnupg`, `.aws`, `.claude`, `.codex`, `.gemini`, `.muse`, and `jail_bwrap`)
/// AND live strictly within the real mount subtree of one of the known
/// user-installed CLI locations (`~/.local/bin`, `~/.local/share/claude/versions`,
/// `~/.grok/downloads`).
pub fn check_bindable_file(
    canonical: &Path,
    home: &Path,
    data_dir: &Path,
    protected: &[PathBuf],
    mounts: &Mounts,
) -> Result<(), Refused> {
    if crate::gateway_sandbox::jail_bwrap().as_deref() == Some(canonical) {
        return Err(Refused(canonical.to_path_buf()));
    }
    if check_read(canonical, protected, mounts).is_ok() {
        return Ok(());
    }
    let local_root = resolved(&home.join(".local"));
    let grok_root = resolved(&home.join(".grok"));
    let mut strict_protected: Vec<PathBuf> = protected
        .iter()
        .filter(|item| {
            let r = resolved(item);
            r != local_root && r != grok_root
        })
        .cloned()
        .collect();
    let data_real = resolved(data_dir);
    if !strict_protected.iter().any(|item| resolved(item) == data_real) {
        strict_protected.push(data_dir.to_path_buf());
    }
    check_read(canonical, &strict_protected, mounts)?;

    let file_place = mounts.place(canonical);
    let allowed_subtrees: [(&Path, &str); 3] = [
        (&local_root, "bin"),
        (&local_root, "share/claude/versions"),
        (&grok_root, "downloads"),
    ];
    let in_allowed_cli_subtree = allowed_subtrees.iter().any(|(parent_real, rel)| {
        let expected = parent_real.join(rel);
        // Refuse symlink or bind-mount redirection of the allowed directory itself.
        if resolved(&expected) != expected {
            return false;
        }
        if canonical == expected || !canonical.starts_with(&expected) {
            return false;
        }
        let parent_place = mounts.place(parent_real);
        let expected_root = parent_place.1.join(rel);
        file_place.0 == parent_place.0 && file_place.1.starts_with(&expected_root)
    });
    if in_allowed_cli_subtree {
        Ok(())
    } else {
        Err(Refused(canonical.to_path_buf()))
    }
}

/// The protected paths every Linux jail starts from, under the real home.
pub fn standard_protected(home: &Path, data_dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![data_dir.to_path_buf()];
    for name in [".local", ".config", ".ssh", ".gnupg", ".aws", ".claude", ".claude.json",
                 ".codex", ".gemini", ".grok", ".muse"] {
        out.push(home.join(name));
    }
    // Deck's AppArmor-exempt bubblewrap: no folder holding it may be mounted,
    // or a jailed agent could run it to make user namespaces of its own.
    if let Some(folder) = crate::gateway_sandbox::jail_bwrap().as_deref().and_then(Path::parent) {
        out.push(folder.to_path_buf());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fixture { root: PathBuf, guard: Guard }

    impl Drop for Fixture {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); }
    }

    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn fixture() -> Fixture {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("apex-jail-paths-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let home = root.join("home/me");
        for folder in ["work/app/src", ".local/bin", ".ssh", "tools/bin", "data"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        std::fs::create_dir_all(root.join("srv/app/node")).unwrap();
        std::fs::write(root.join("srv/app/node/node"), "").unwrap();
        let guard = Guard {
            home: home.clone(),
            protected: standard_protected(&home, &home.join("data")),
            path_dirs: vec![home.join("tools/bin")],
            executables: vec![root.join("srv/app/node/node")],
            own_folder: None,
        };
        Fixture { root, guard }
    }

    fn none() -> Mounts { Mounts::default() }

    /// `/` on one disk, `/fake` on another, plus the mounts a test adds.
    fn table(extra: &[&str]) -> Mounts {
        let mut text = "21 1 8:1 / / rw - ext4 /dev/sda1 rw\n22 21 8:2 / /fake rw - ext4 /dev/sda2 rw\n".to_owned();
        for line in extra { text.push_str(line); text.push('\n'); }
        Mounts::parse(&text).unwrap()
    }

    fn guard() -> Guard {
        let home = PathBuf::from("/fake/me");
        Guard { protected: standard_protected(&home, &home.join(".local/share/apex")), home, ..Default::default() }
    }

    fn protected() -> Vec<PathBuf> { guard().protected }

    #[test]
    fn the_table_reads_real_lines_and_escapes() {
        let table = Mounts::parse("36 35 98:0 /a\\040b /mnt/x\\134y rw,noatime master:1 - ext3 /dev/r rw\n").unwrap();
        assert_eq!(table.0, [Mount { dev: "98:0".into(), root: "/a b".into(), at: "/mnt/x\\y".into() }]);
        assert!(Mounts::parse("36 35\n").is_none());
    }

    #[test]
    fn a_later_mount_on_the_same_point_wins() {
        let table = table(&["30 22 0:40 / /fake rw - tmpfs t rw"]);
        assert_eq!(table.place(Path::new("/fake/me")), ("0:40".to_owned(), "/me".into()));
    }

    fn refused(folder: &str, table: &Mounts) -> bool {
        check_read(Path::new(folder), &protected(), table).is_err() && unsafe_to_write(Path::new(folder), &guard(), table)
    }

    #[test]
    fn a_second_mount_of_home_is_refused() {
        assert!(refused("/alt", &table(&["30 21 8:2 /me /alt rw - ext4 /dev/sda2 rw"])));
    }

    #[test]
    fn a_folder_around_the_source_of_home_is_refused() {
        // /fake/me is a bind of /srv/homes/me, so /srv is no ancestor of it by name.
        assert!(refused("/srv", &table(&["30 22 8:1 /srv/homes/me /fake/me rw - ext4 /dev/sda1 rw"])));
    }

    #[test]
    fn a_protected_folder_mounted_inside_a_project_is_refused() {
        let table = table(&["30 22 8:2 /me/.local/share/apex /fake/me/work/app/nested rw - ext4 /dev/sda2 rw"]);
        assert!(refused("/fake/me/work/app", &table));
    }

    #[test]
    fn a_piece_of_a_protected_folder_mounted_inside_is_refused() {
        let table = table(&["30 22 8:2 /me/.ssh/keys /fake/me/work/app/keys rw - ext4 /dev/sda2 rw"]);
        assert!(refused("/fake/me/work/app", &table));
    }

    /// `~/.ssh/keys` is its own filesystem, so the home's disk says nothing about it.
    const INNER: &str = "30 22 0:60 / /fake/me/.ssh/keys rw - tmpfs t rw";

    #[test]
    fn a_second_view_of_a_mount_inside_a_protected_folder_is_refused() {
        assert!(refused("/fake/me/work/app", &table(&[INNER, "31 22 0:60 / /fake/me/work/app/alias rw - tmpfs t rw"])));
    }

    #[test]
    fn a_folder_of_such_a_mount_shown_inside_is_refused() {
        assert!(refused("/fake/me/work/app", &table(&[INNER, "31 22 0:60 /sub /fake/me/work/app/alias rw - tmpfs t rw"])));
    }

    #[test]
    fn a_folder_around_a_view_of_such_a_mount_is_refused() {
        // The keys are only a part of /mnt/disk, which is on no protected path.
        let table = table(&["30 22 0:60 /sub /fake/me/.ssh/keys rw - tmpfs t rw", "31 21 0:60 / /mnt/disk rw - tmpfs t rw"]);
        assert!(refused("/mnt/disk", &table));
    }

    #[test]
    fn a_view_of_such_a_mount_is_refused() {
        assert!(refused("/alt", &table(&[INNER, "31 21 0:60 / /alt rw - tmpfs t rw"])));
    }

    #[test]
    fn a_project_that_is_its_own_mount_under_home_is_fine() {
        // Only protected folders count their inner mounts: home's would refuse this.
        let table = table(&["30 22 8:3 / /fake/me/code rw - ext4 /dev/sda3 rw"]);
        assert!(!unsafe_to_write(Path::new("/fake/me/code"), &guard(), &table));
    }

    #[test]
    fn a_read_folder_that_is_protected_content_is_refused() {
        assert!(check_read(Path::new("/fake/me/.ssh"), &protected(), &table(&[])).is_err());
        let table = table(&["30 21 8:2 /me/.ssh /alt rw - ext4 /dev/sda2 rw"]);
        assert!(check_read(Path::new("/alt"), &protected(), &table).is_err());
    }

    #[test]
    fn a_read_folder_around_a_path_that_does_not_exist_yet_is_refused() {
        // Nothing under /fake exists, so ~/.aws is as missing as a new login's would be.
        let only_aws = [PathBuf::from("/fake/me/.aws")];
        let alias = table(&["30 21 8:2 /me /alt rw - ext4 /dev/sda2 rw"]);
        assert!(check_read(Path::new("/fake/me"), &only_aws, &alias).is_err());
        assert!(check_read(Path::new("/alt"), &only_aws, &alias).is_err());
        assert!(check_read(Path::new("/fake/me/work"), &only_aws, &alias).is_ok());
    }

    #[test]
    fn an_unrelated_mount_changes_nothing() {
        let table = table(&["30 22 0:50 / /fake/me/work/app/cache rw - tmpfs t rw"]);
        assert!(check_read(Path::new("/fake/me/work/app"), &protected(), &table).is_ok());
        assert!(!unsafe_to_write(Path::new("/fake/me/work/app"), &guard(), &table));
    }

    #[test]
    fn a_project_inside_home_is_fine() {
        let f = fixture();
        let project = f.guard.home.join("work/app");
        assert_eq!(check_writable(&project, &f.guard, &none()).unwrap(), project);
    }

    #[test]
    fn root_home_and_above_home_are_refused() {
        let f = fixture();
        for path in [Path::new("/").to_path_buf(), f.guard.home.clone(), f.root.join("home"), f.root.clone()] {
            assert!(check_writable(&path, &f.guard, &none()).is_err(), "{path:?}");
        }
    }

    #[test]
    fn inside_or_around_protected_is_refused() {
        let f = fixture();
        for name in [".ssh", ".local", ".local/bin", "data"] {
            assert!(check_writable(&f.guard.home.join(name), &f.guard, &none()).is_err(), "{name}");
        }
    }

    #[test]
    fn a_folder_holding_path_or_a_program_is_refused() {
        let f = fixture();
        for path in [f.guard.home.join("tools"), f.guard.home.join("tools/bin"), f.root.join("srv/app"), f.root.join("srv")] {
            assert!(check_writable(&path, &f.guard, &none()).is_err(), "{path:?}");
        }
    }

    #[test]
    fn symlinks_and_dots_resolve_first() {
        let f = fixture();
        let link = f.root.join("sneaky");
        symlink(&f.guard.home, &link).unwrap();
        assert!(check_writable(&link, &f.guard, &none()).is_err());
        let dots = f.guard.home.join("work/app/../../.ssh");
        assert!(check_writable(&dots, &f.guard, &none()).is_err());
    }

    #[test]
    fn a_missing_folder_is_refused() {
        let f = fixture();
        assert!(check_writable(&f.root.join("gone"), &f.guard, &none()).is_err());
    }

    #[test]
    fn a_protected_path_that_does_not_exist_yet_still_counts() {
        let f = fixture();
        let mut guard = f.guard.clone();
        guard.protected.push(f.root.join("srv/later/secrets"));
        std::fs::create_dir_all(f.root.join("srv/later")).unwrap();
        assert!(check_writable(&f.root.join("srv/later"), &guard, &none()).is_err());
    }

    /// A copy of thread `thread` for bot `bot`, at the path the host makes.
    fn copy(f: &Fixture, thread: &str, bot: &str) -> PathBuf {
        let dir = f.guard.home.join("data/bot-copies").join(thread).join(bot);
        std::fs::create_dir_all(dir.join("work")).unwrap();
        std::fs::write(dir.join("copy.json"), "{}").unwrap();
        dir
    }

    fn copy_guard(f: &Fixture, thread: &str, bot: &str) -> Guard {
        Guard { own_folder: copy_work(&f.guard.home.join("data"), thread, bot), ..f.guard.clone() }
    }

    /// A task checkout Deck creates for itself: `<data>/apex-agent/tasks/<id>/worktree`.
    fn worktree_guard(f: &Fixture, task: &str) -> (Guard, PathBuf) {
        let base = f.guard.home.join("data/apex-agent/tasks").join(task);
        std::fs::create_dir_all(base.join("worktree")).unwrap();
        std::fs::write(base.join("task.json"), "{}").unwrap();
        (Guard { own_folder: Some(base.join("worktree")), ..f.guard.clone() }, base)
    }

    #[test]
    fn deck_may_create_its_own_task_checkout_but_not_write_beside_it() {
        let f = fixture();
        let (guard, base) = worktree_guard(&f, "task1");
        assert!(check_writable(&base.join("worktree"), &guard, &none()).is_ok());
        std::fs::create_dir_all(base.join("worktree/src")).unwrap();
        assert!(check_writable(&base.join("worktree/src"), &guard, &none()).is_ok());
        // The task's own state file and the folder above its checkout stay shut.
        for path in [base.clone(), base.join("task.json"), f.guard.home.join("data/apex-agent/tasks")] {
            assert!(check_writable(&path, &guard, &none()).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_bot_copys_own_work_tree_is_writable() {
        let f = fixture();
        let dir = copy(&f, "t1", "bot1");
        let guard = copy_guard(&f, "t1", "bot1");
        // The copies live in the data folder, so a turn in one has to be let in.
        assert_eq!(check_writable(&dir.join("work"), &guard, &none()).unwrap(), dir.join("work"));
        std::fs::create_dir_all(dir.join("work/src")).unwrap();
        assert!(check_writable(&dir.join("work/src"), &guard, &none()).is_ok());
    }

    #[test]
    fn the_copy_file_the_folder_above_it_and_other_copies_are_refused() {
        let f = fixture();
        let mine = copy(&f, "t1", "bot1");
        let other_bot = copy(&f, "t1", "bot2");
        let other_thread = copy(&f, "t2", "bot1");
        let guard = copy_guard(&f, "t1", "bot1");
        for path in [mine.clone(), mine.join("copy.json"), mine.join("work/.."),
                     other_bot.join("work"), other_thread.join("work"),
                     f.guard.home.join("data/bot-copies"), f.guard.home.join("data/bot-copies/t1"),
                     f.guard.home.join("data")] {
            assert!(check_writable(&path, &guard, &none()).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_copy_work_tree_only_opens_its_own_copy() {
        // The data folder and the folders above it are the only protections the
        // work tree is excepted from: keys, login files and other folders in the
        // data folder are refused as before.
        let f = fixture();
        let dir = copy(&f, "t1", "bot1");
        std::fs::create_dir_all(f.guard.home.join("data/keys")).unwrap();
        std::fs::create_dir_all(f.guard.home.join("data/jail-homes")).unwrap();
        let guard = copy_guard(&f, "t1", "bot1");
        assert!(check_writable(&dir.join("work"), &guard, &none()).is_ok());
        for path in [f.guard.home.join("data/keys"), f.guard.home.join(".ssh"),
                     f.guard.home.join(".local/bin"), f.guard.home.join("data/jail-homes")] {
            assert!(check_writable(&path, &guard, &none()).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_mount_inside_the_work_tree_is_refused() {
        // A bind inside the work folder brings whatever it shows along with it,
        // and the shape of the path can't tell.
        let f = fixture();
        let work = copy(&f, "t1", "bot1").join("work");
        let line = format!("30 22 0:60 / {}/keys rw - tmpfs t rw", work.display());
        assert!(unsafe_to_write(&work, &copy_guard(&f, "t1", "bot1"), &table(&[&line])));
    }

    #[test]
    fn a_name_that_is_not_one_folder_names_no_copy() {
        let data = PathBuf::from("/fake/me/data");
        assert_eq!(copy_work(&data, "t1", "bot1"), Some(data.join("bot-copies/t1/bot1/work")));
        for (thread, bot) in [("", "bot1"), ("t1", ""), ("..", "bot1"), ("t1", "../keys"), ("t1/x", "bot1"), ("t1", "/abs")] {
            assert_eq!(copy_work(&data, thread, bot), None, "{thread:?} {bot:?}");
        }
    }

    #[test]
    fn check_bindable_file_allows_only_known_cli_subtrees_and_blocks_bind_mounts() {
        let home = PathBuf::from("/fake/me");
        let data = home.join(".local/share/apex");
        let protected = standard_protected(&home, &data);
        let mounts = table(&[
            // Bind-mount of Deck data dir under an unrelated PATH folder
            "30 22 8:2 /me/.local/share/apex /fake/tools/bin/from-data rw - ext4 /dev/sda2 rw",
            // Bind-mount of ~/.ssh under an unrelated PATH folder
            "31 22 8:2 /me/.ssh /fake/tools/bin/from-ssh rw - ext4 /dev/sda2 rw",
            // Bind-mount of ~/.local/share/secrets into ~/.local/bin
            "32 22 8:2 /me/.local/share/secrets /fake/me/.local/bin/secret-mnt rw - ext4 /dev/sda2 rw",
            // Bind-mount of ~/.grok/auth.json into ~/.grok/downloads
            "33 22 8:2 /me/.grok/auth.json /fake/me/.grok/downloads/auth-mnt rw - ext4 /dev/sda2 rw",
        ]);
        // Bind-mount redirecting the allowed directory itself (~/.local/bin -> ~/.local/share/secrets)
        let redirected_dir_mounts = table(&[
            "34 22 8:2 /me/.local/share/secrets /fake/me/.local/bin rw - ext4 /dev/sda2 rw",
            "35 22 8:2 /me/.grok/private /fake/me/.grok/downloads rw - ext4 /dev/sda2 rw",
        ]);
        assert!(
            check_bindable_file(&home.join(".local/bin/secret-tool"), &home, &data, &protected, &redirected_dir_mounts).is_err(),
            "bind-mounting another subtree directly onto ~/.local/bin must be refused"
        );
        assert!(
            check_bindable_file(&home.join(".grok/downloads/secret-tool"), &home, &data, &protected, &redirected_dir_mounts).is_err(),
            "bind-mounting another subtree directly onto ~/.grok/downloads must be refused"
        );

        // Clean PATH binaries and known CLI install locations pass
        for allowed in [
            PathBuf::from("/fake/tools/bin/mycli"),
            home.join(".local/bin/agy"),
            home.join(".local/share/claude/versions/2.1.331"),
            home.join(".grok/downloads/grok-1.0"),
        ] {
            assert!(
                check_bindable_file(&allowed, &home, &data, &protected, &mounts).is_ok(),
                "expected allowed: {allowed:?}"
            );
        }

        // Bind mounts of protected paths or non-CLI subtrees are refused
        for refused in [
            PathBuf::from("/fake/tools/bin/from-data/keys"),
            PathBuf::from("/fake/tools/bin/from-ssh/id_rsa"),
            home.join(".local/bin/secret-mnt/tool"),
            home.join(".grok/downloads/auth-mnt"),
            // Protected dirs outside the three allowed subtrees are refused
            data.join("keys"),
            home.join(".local/share/other/tool"),
            home.join(".grok/auth.json"),
            home.join(".config/muse/auth.json"),
            home.join(".claude/credentials"),
            home.join(".codex/auth.json"),
            home.join(".gemini/oauth_creds.json"),
            home.join(".muse/token"),
            home.join(".ssh/key"),
            home.join(".gnupg/secring"),
            home.join(".aws/credentials"),
        ] {
            assert!(
                check_bindable_file(&refused, &home, &data, &protected, &mounts).is_err(),
                "expected refused: {refused:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_change_of_case_is_the_same_folder() {
        let f = fixture();
        let upper = PathBuf::from(f.guard.home.to_string_lossy().to_uppercase().replace("/PRIVATE", "/private"));
        if upper.exists() {
            assert!(check_writable(&upper, &f.guard, &none()).is_err());
        }
    }
}
