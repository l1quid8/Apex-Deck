//! File tools: read, write, edit, list, find and search.
//!
//! Paths are taken relative to the project folder. Each one is resolved,
//! symbolic links included, before the access check, so a link inside the
//! project that points outside it counts as outside.

use std::borrow::Cow;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Longest line shown by `read`, in characters.
const LINE_MAX: usize = 2_000;
/// Lines `read` shows when no limit is given.
const READ_LINES: usize = 2_000;
/// Files larger than this are not searched or edited.
const FILE_MAX: u64 = 10 * 1024 * 1024;
/// Most entries `list` shows.
const LIST_MAX: usize = 1_000;
/// Most paths `glob` returns.
const GLOB_MAX: usize = 500;
/// Longest matching line `grep` shows, in characters.
const MATCH_LINE_MAX: usize = 300;
/// Largest diff kept for an approval card or the list of changes.
const DIFF_MAX: usize = 64 * 1024;

/// Which bytes a batch may treat as data. Ordinary tools show the entire
/// display text, including empty-result notices and pagination instructions.
#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Extent {
    #[default]
    Complete,
    DataTo(usize),
    Shortened,
}

pub(super) struct Output {
    pub text: String,
    pub extent: Extent,
}

/// The folders a bot works in: the project, and others it may read freely
/// (the thread's attachments and temp folders).
#[derive(Debug, Clone, Default)]
pub(crate) struct Roots {
    pub workspace: Option<PathBuf>,
    pub readable: Vec<PathBuf>,
}

/// A path, resolved for the access check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    /// Absolute, with `.`, `..` and symbolic links resolved where it exists.
    pub path: PathBuf,
    /// Relative to the project when inside it, else absolute. For labels.
    pub shown: String,
    /// Inside the project folder.
    pub inside: bool,
    /// Inside the project or another folder it may read freely.
    pub readable: bool,
}

impl Roots {
    pub fn new(workspace: Option<&Path>, readable: &[PathBuf]) -> Self {
        Self {
            workspace: workspace.and_then(|w| w.canonicalize().ok()),
            readable: readable.iter().filter_map(|r| r.canonicalize().ok()).collect(),
        }
    }

    /// Resolve `raw` as the bot gave it. A leading `~/` is the home folder;
    /// a relative path is taken from the project folder.
    pub fn resolve(&self, raw: &str) -> Result<Resolved, String> {
        let raw = raw.trim();
        let given = if raw.is_empty() || raw == "." {
            self.workspace.clone().ok_or("This chat has no project folder. Give an absolute path.")?
        } else if let Some(rest) = raw.strip_prefix("~/").or(if raw == "~" { Some("") } else { None }) {
            home().ok_or("The home folder is unknown. Give an absolute path.")?.join(rest)
        } else {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                self.workspace.as_ref().ok_or("This chat has no project folder. Give an absolute path.")?.join(path)
            }
        };
        let mut path = real(&normal(&given));
        // A link to something that doesn't exist yet would otherwise count
        // as the link's own place, and writing through it lands elsewhere.
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                if let Ok(target) = std::fs::read_link(&path) {
                    let target = if target.is_absolute() { target } else { path.parent().map(|p| p.join(&target)).unwrap_or(target) };
                    path = real(&normal(&target));
                }
            }
        }
        let inside = self.workspace.as_ref().is_some_and(|w| path.starts_with(w));
        let readable = inside || self.readable.iter().any(|r| path.starts_with(r));
        let shown = match self.workspace.as_ref().and_then(|w| path.strip_prefix(w).ok()) {
            Some(rel) if rel.as_os_str().is_empty() => ".".to_string(),
            Some(rel) => rel.to_string_lossy().replace('\\', "/"),
            None => path.to_string_lossy().into_owned(),
        };
        Ok(Resolved { path, shown, inside, readable })
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// `.` and `..` taken out without touching the disk.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Symbolic links resolved for the part of `path` that exists; the rest,
/// a file still to be written, is added back unchanged.
fn real(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    loop {
        if let Ok(found) = existing.canonicalize() {
            let mut out = found;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.file_name().map(|n| n.to_os_string()), existing.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether the start of `path` holds a NUL byte, as binary files do.
fn looks_binary(path: &Path) -> bool {
    let mut head = [0u8; 8192];
    std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map(|n| head[..n].contains(&0))
        .unwrap_or(false)
}

/// Lines `offset` (from 1) onward, at most `limit`, numbered.
pub(super) fn read(path: &Path, offset: Option<u64>, limit: Option<u64>) -> Result<Output, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    if meta.is_dir() {
        return Err(format!("{} is a folder. Use list_dir to see what's in it.", path.display()));
    }
    if looks_binary(path) {
        return Ok(Output { text: format!("{} is a binary file ({} bytes) and can't be shown as text.", path.display(), meta.len()), extent: Extent::Shortened });
    }
    let start = offset.unwrap_or(1).max(1) as usize;
    let requested_limit = limit;
    let limit = limit.map(|l| l.clamp(1, 20_000) as usize).unwrap_or(READ_LINES);
    let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    let mut out = String::new();
    let mut total = 0usize;
    let mut shown = 0usize;
    let mut incomplete = false;
    for line in BufReader::new(file).split(b'\n') {
        let line = line.map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        total += 1;
        if total >= start && shown < limit {
            let text = String::from_utf8_lossy(&line);
            incomplete |= matches!(text, Cow::Owned(_));
            let text = text.strip_suffix('\r').unwrap_or(&text);
            if let Some((end, _)) = text.char_indices().nth(LINE_MAX) {
                out.push_str(&format!("{total:>6}\t{}… [line cut]\n", &text[..end]));
                incomplete = true;
            } else {
                out.push_str(&format!("{total:>6}\t{text}\n"));
            }
            shown += 1;
        }
    }
    if total == 0 {
        return Ok(Output { text: "(empty file)".into(), extent: Extent::DataTo(0) });
    }
    if start > total {
        return Ok(Output { text: format!("The file has {total} lines; line {start} is past the end."), extent: Extent::DataTo(0) });
    }
    let last = start + shown - 1;
    let data_end = out.len();
    if last < total {
        out.push_str(&format!("(lines {start} to {last} of {total}; read again with offset {} for more)\n", last + 1));
    }
    let extent = if incomplete || (last < total && requested_limit.is_none_or(|n| n > 20_000)) {
        Extent::Shortened
    } else if last < total {
        Extent::DataTo(data_end)
    } else {
        Extent::Complete
    };
    Ok(Output { text: out, extent })
}

/// The file's current text, or None when it doesn't exist yet.
pub(crate) fn current(path: &Path) -> Result<Option<String>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Couldn't open {}: {e}", path.display())),
        Ok(meta) if meta.is_dir() => Err(format!("{} is a folder.", path.display())),
        Ok(meta) if meta.len() > FILE_MAX => Err(format!("{} is larger than 10 MB; change it with a command instead.", path.display())),
        Ok(_) => std::fs::read_to_string(path)
            .map(Some)
            .map_err(|_| format!("{} isn't UTF-8 text, so it can't be edited this way.", path.display())),
    }
}

/// Write `content` to `path`, making any missing folders.
pub(crate) fn write(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Couldn't make {}: {e}", parent.display()))?;
    }
    std::fs::write(path, content).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

/// The text after replacing `old` with `new` in `text`: once, where it
/// appears exactly once, or everywhere with `all`.
pub(crate) fn replace(text: &str, old: &str, new: &str, all: bool) -> Result<(String, usize), String> {
    if old.is_empty() {
        return Err("old_string is empty. To create a file or replace all of it, use write_file.".into());
    }
    if old == new {
        return Err("old_string and new_string are the same, so there is nothing to change.".into());
    }
    if text.contains("\r\n") {
        return replace_crlf(text, old, new, all);
    }
    let count = matched(text.matches(old).count(), all)?;
    Ok((if all { text.replace(old, new) } else { text.replacen(old, new, 1) }, count))
}

/// `count` matches, if that many can be replaced.
fn matched(count: usize, all: bool) -> Result<usize, String> {
    match count {
        0 => Err("old_string wasn't found. Read the file again and copy the exact text, including spaces and line breaks.".into()),
        n if n > 1 && !all => Err(format!(
            "old_string appears {n} times. Add more of the surrounding lines so it matches once, or set replace_all to change every one."
        )),
        n => Ok(n),
    }
}

/// `replace` for a file with at least one CRLF, where LF and CRLF match each
/// other and new lines follow the file. Matching is done on a copy with every
/// ending as LF; the result is cut from the original, so bytes outside a match
/// stay as they were. The endings are walked once, however many matches.
fn replace_crlf(text: &str, old: &str, new: &str, all: bool) -> Result<(String, usize), String> {
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    if old == new {
        return Err("old_string and new_string differ only in line endings, which edit_file takes from the file, so there is nothing to change.".into());
    }
    let plain = text.replace("\r\n", "\n");
    let count = matched(plain.matches(&old).count(), all)?;
    // Where in `plain` each LF that was a CRLF sits, in order.
    let windows: Vec<usize> = text.match_indices("\r\n").enumerate().map(|(removed, (at, _))| at - removed).collect();
    // A position in `plain` as one in `text`. At a CRLF's LF this is its CR,
    // so a match never splits the pair.
    let original = |at: usize| at + windows.partition_point(|&lf| lf < at);
    let with_crlf = new.replace('\n', "\r\n");
    let adds_lines = new.contains('\n');
    let mut endings = plain.match_indices('\n').map(|(at, _)| at).peekable();
    let mut previous = None;
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (start, found) in plain.match_indices(&old) {
        out.push_str(&text[copied..original(start)]);
        copied = original(start + found.len());
        let mut replacement = &new;
        if adds_lines {
            while let Some(at) = endings.next_if(|&at| at < start) {
                previous = Some(at);
            }
            // The first ending inside the match, or else the one closing its
            // line; on an unterminated last line, the one before.
            let ending = endings.peek().copied().or(previous);
            if ending.is_some_and(|at| windows.binary_search(&at).is_ok()) {
                replacement = &with_crlf;
            }
        }
        out.push_str(replacement);
    }
    out.push_str(&text[copied..]);
    Ok((out, count))
}

/// A short diff: the lines between the unchanged start and end, as `-` and
/// `+` lines under a hunk header.
pub(crate) fn diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let mut end = 0;
    while end < a.len() - start && end < b.len() - start && a[a.len() - 1 - end] == b[b.len() - 1 - end] {
        end += 1;
    }
    let removed = &a[start..a.len() - end];
    let added = &b[start..b.len() - end];
    let mut out = format!("@@ -{},{} +{},{} @@\n", start + 1, removed.len(), start + 1, added.len());
    for line in removed {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in added {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    if out.len() > DIFF_MAX {
        let mut end = DIFF_MAX;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        let lines = out[end..].matches('\n').count();
        out.truncate(end);
        out.push_str(&format!("\n… {lines} more lines\n"));
    }
    out
}

// The display is line-oriented and may normalize path separators. A later
// batch stage must never treat a changed name as a different input file.
fn ambiguous_path(original: &Path, shown: &str) -> bool {
    original.to_str().is_none_or(|s| cfg!(unix) && s.contains('\\'))
        || shown.contains(['\r', '\n'])
        || shown.trim() != shown
        || shown == "~"
        || shown.starts_with("~/")
}

/// What is in a folder: folders first, then files with their sizes.
pub(super) fn list(path: &Path) -> Result<Output, String> {
    let entries = std::fs::read_dir(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    let mut folders = Vec::new();
    let mut files = Vec::new();
    let mut incomplete = false;
    for entry in entries {
        let Ok(entry) = entry else { incomplete = true; continue };
        let filename = entry.file_name();
        let name = filename.to_string_lossy();
        incomplete |= ambiguous_path(Path::new(&filename), &name);
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => folders.push(format!("{name}/")),
            Ok(kind) if kind.is_symlink() => files.push(format!("{name} (link)")),
            kind => {
                incomplete |= kind.is_err();
                let size = entry.metadata().map(|m| m.len()).unwrap_or_else(|_| { incomplete = true; 0 });
                files.push(format!("{name} ({})", size_text(size)));
            }
        }
    }
    folders.sort();
    files.sort();
    let total = folders.len() + files.len();
    if total == 0 {
        return Ok(Output { text: "(empty folder)".into(), extent: if incomplete { Extent::Shortened } else { Extent::DataTo(0) } });
    }
    let mut out: Vec<String> = folders.into_iter().chain(files).take(LIST_MAX).collect();
    if total > LIST_MAX {
        out.push(format!("… and {} more", total - LIST_MAX));
    }
    Ok(Output { text: out.join("\n"), extent: if incomplete || total > LIST_MAX { Extent::Shortened } else { Extent::Complete } })
}

fn size_text(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

/// Walk `root` the way ripgrep does: hidden files included, `.git` and
/// whatever `.gitignore` lists left out.
fn walker(root: &Path) -> ignore::Walk {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
}

/// Omitted entries invalidate an aggregate even when the walker can keep
/// producing ordinary search results from accessible sibling directories.
fn walked_files<'a>(root: &Path, incomplete: &'a mut bool) -> impl Iterator<Item = ignore::DirEntry> + 'a {
    walker(root).filter_map(move |entry| {
        let Ok(entry) = entry else { *incomplete = true; return None };
        *incomplete |= entry.error().is_some() || entry.file_type().is_none();
        entry.file_type().is_some_and(|kind| kind.is_file()).then_some(entry)
    })
}

/// A pattern for paths. One with no `/` matches a file's name at any depth.
fn matcher(pattern: &str) -> Result<(globset::GlobMatcher, bool), String> {
    let pattern = pattern.trim().trim_start_matches("./");
    let glob = globset::GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map_err(|e| format!("That pattern isn't valid: {e}"))?;
    Ok((glob.compile_matcher(), !pattern.contains('/')))
}

fn matches(matcher: &(globset::GlobMatcher, bool), rel: &Path) -> bool {
    if matcher.1 {
        rel.file_name().is_some_and(|name| matcher.0.is_match(name))
    } else {
        matcher.0.is_match(rel)
    }
}

/// Files under `root` whose paths match `pattern`, newest first.
pub(super) fn glob(root: &Path, pattern: &str) -> Result<Output, String> {
    let matcher = matcher(pattern)?;
    let mut found: Vec<(SystemTime, String)> = Vec::new();
    let mut lossy = false;
    let mut incomplete = false;
    for entry in walked_files(root, &mut incomplete) {
        let Ok(rel) = entry.path().strip_prefix(root) else { continue };
        if matches(&matcher, rel) {
            let name = rel.to_string_lossy().replace('\\', "/");
            lossy |= ambiguous_path(rel, &name);
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH);
            found.push((modified, name));
        }
    }
    incomplete |= lossy;
    if found.is_empty() {
        return Ok(Output { text: "No files match.".into(), extent: if incomplete { Extent::Shortened } else { Extent::DataTo(0) } });
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total = found.len();
    let mut out: Vec<String> = found.into_iter().take(GLOB_MAX).map(|(_, path)| path).collect();
    if total > GLOB_MAX {
        out.push(format!("… and {} more; narrow the pattern", total - GLOB_MAX));
    }
    Ok(Output { text: out.join("\n"), extent: if incomplete || total > GLOB_MAX { Extent::Shortened } else { Extent::Complete } })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GrepMode {
    /// The files that match.
    Files,
    /// Each matching line, with its file and number.
    Content,
    /// How many lines match in each file.
    Count,
}

#[derive(Debug, Clone)]
pub(crate) struct Grep<'a> {
    pub pattern: &'a str,
    pub glob: Option<&'a str>,
    pub ignore_case: bool,
    pub mode: GrepMode,
    /// Lines shown before and after each match, in content mode.
    pub context: usize,
    pub max: usize,
}

/// Search the files under `root` (or `root` itself, a file) for lines
/// matching a regular expression.
pub(super) fn grep(root: &Path, shown_root: &str, args: &Grep<'_>) -> Result<Output, String> {
    let regex = regex::RegexBuilder::new(args.pattern)
        .case_insensitive(args.ignore_case)
        .size_limit(10 * 1024 * 1024)
        .build()
        .map_err(|e| format!("That regular expression isn't valid: {e}"))?;
    let filter = args.glob.map(matcher).transpose()?;
    let mut skipped = false;
    let files: Vec<PathBuf> = if root.is_file() {
        vec![root.to_path_buf()]
    } else {
        walked_files(root, &mut skipped)
            .map(|e| e.into_path())
            .filter(|p| match (&filter, p.strip_prefix(root)) {
                (Some(filter), Ok(rel)) => matches(filter, rel),
                _ => true,
            })
            .collect()
    };
    let label = |path: &Path| -> String {
        if root.is_file() {
            shown_root.to_string()
        } else {
            match path.strip_prefix(root) {
                Ok(rel) if shown_root == "." => rel.to_string_lossy().replace('\\', "/"),
                Ok(rel) => format!("{}/{}", shown_root.trim_end_matches('/'), rel.to_string_lossy().replace('\\', "/")),
                Err(_) => path.to_string_lossy().into_owned(),
            }
        }
    };
    let mut out: Vec<String> = Vec::new();
    let mut line_cut = false;
    'files: for path in files {
        if looks_binary(&path) {
            continue;
        }
        if std::fs::metadata(&path).map(|m| m.len() > FILE_MAX).unwrap_or(true) {
            skipped = true;
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { skipped = true; continue };
        let text = String::from_utf8_lossy(&bytes);
        // Replacement characters can both create and hide a match.
        skipped |= matches!(text, Cow::Owned(_));
        let lines: Vec<&str> = text.lines().collect();
        let hits: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| regex.is_match(l)).map(|(i, _)| i).collect();
        if hits.is_empty() {
            continue;
        }
        let name = label(&path);
        skipped |= ambiguous_path(&path, &name);
        match args.mode {
            GrepMode::Files => out.push(name),
            GrepMode::Count => out.push(format!("{name}: {}", hits.len())),
            GrepMode::Content => {
                let mut last_shown: Option<usize> = None;
                for &hit in &hits {
                    let from = hit.saturating_sub(args.context);
                    let to = (hit + args.context).min(lines.len() - 1);
                    if let Some(last) = last_shown {
                        if from > last + 1 && args.context > 0 {
                            out.push("--".into());
                        }
                    }
                    let start = from.max(last_shown.map_or(0, |l| l + 1));
                    for (i, line) in lines.iter().copied().enumerate().take(to + 1).skip(start) {
                        let mark = if i == hit || hits.binary_search(&i).is_ok() { ':' } else { '-' };
                        let line = if line.chars().count() > MATCH_LINE_MAX {
                            line_cut = true;
                            format!("{}…", line.chars().take(MATCH_LINE_MAX).collect::<String>())
                        } else {
                            line.to_string()
                        };
                        out.push(format!("{name}{mark}{}{mark}{line}", i + 1));
                        last_shown = Some(i);
                    }
                    if out.len() > args.max {
                        break 'files;
                    }
                }
            }
        }
        if out.len() > args.max {
            break;
        }
    }
    if out.is_empty() {
        return Ok(Output { text: "No matches.".into(), extent: if skipped { Extent::Shortened } else { Extent::DataTo(0) } });
    }
    let at_limit = out.len() >= args.max;
    let omitted = out.len() > args.max || line_cut || skipped;
    out.truncate(args.max);
    let mut text = out.join("\n");
    let data_end = text.len();
    if at_limit {
        text.push_str(&format!("\n(stopped at {} results; narrow the search or raise max_results)", args.max));
    }
    let extent = if omitted { Extent::Shortened } else if at_limit { Extent::DataTo(data_end) } else { Extent::Complete };
    Ok(Output { text, extent })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn journal_reads_and_searches_reach_a_long_single_line_message() {
        let dir = scratch("journal");
        let message: apex_core::Message = serde_json::from_value(serde_json::json!({"seq":0,"speaker":{"kind":"human"},"text":format!("{}BLUEHERON{}", "x".repeat(3995), "z".repeat(1000))})).unwrap();
        let path = dir.join("chat.md");
        std::fs::write(&path, apex_core::journal_text(&[message], &[])).unwrap();
        let text = read(&path, None, None).unwrap().text;
        assert!(text.contains("BLUEHERON"));
        assert!(!text.contains("line cut"));
        let args = Grep { pattern: "BLUEHERON", glob: None, ignore_case: false, mode: GrepMode::Content, context: 0, max: 50 };
        assert!(grep(&path, "chat.md", &args).unwrap().text.contains("BLUEHERON"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paths_are_resolved_inside_or_outside_the_project() {
        let dir = scratch("resolve");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let roots = Roots::new(Some(&dir), &[]);
        let inside = roots.resolve("src/../src/main.rs").unwrap();
        assert!(inside.inside && inside.readable);
        assert_eq!(inside.shown, "src/main.rs");
        assert_eq!(inside.path, dir.join("src/main.rs"));
        let outside = roots.resolve("../elsewhere.txt").unwrap();
        assert!(!outside.inside && !outside.readable);
        assert_eq!(roots.resolve("").unwrap().shown, ".");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_counts_as_outside() {
        let dir = scratch("link");
        let other = scratch("link-target");
        std::fs::write(other.join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&other, dir.join("door")).unwrap();
        let roots = Roots::new(Some(&dir), &[]);
        let through = roots.resolve("door/secret.txt").unwrap();
        assert!(!through.inside, "{through:?}");
        assert_eq!(through.path, other.join("secret.txt"));
        let readable = Roots::new(Some(&dir), std::slice::from_ref(&other)).resolve("door/secret.txt").unwrap();
        assert!(readable.readable && !readable.inside);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_resolves_to_where_it_points() {
        let dir = scratch("dangling");
        let other = scratch("dangling-target");
        std::os::unix::fs::symlink(other.join("not-yet.txt"), dir.join("notes.md")).unwrap();
        let resolved = Roots::new(Some(&dir), &[]).resolve("notes.md").unwrap();
        assert!(!resolved.inside, "{resolved:?}");
        assert_eq!(resolved.path, other.join("not-yet.txt"));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other);
    }

    #[test]
    fn read_numbers_lines_and_says_where_it_stopped() {
        let dir = scratch("read");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(read(&file, None, None).unwrap().text, "     1\tone\n     2\ttwo\n     3\tthree\n     4\tfour\n");
        let part = read(&file, Some(2), Some(2)).unwrap().text;
        assert!(part.starts_with("     2\ttwo\n     3\tthree\n"), "{part}");
        assert!(part.contains("offset 4"), "{part}");
        std::fs::write(&file, b"\x00\x01").unwrap();
        assert!(read(&file, None, None).unwrap().text.contains("binary"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn replace_needs_one_exact_match_unless_told_all() {
        assert_eq!(replace("a b a", "b", "c", false).unwrap(), ("a c a".into(), 1));
        assert!(replace("a b a", "a", "c", false).unwrap_err().contains("2 times"));
        assert_eq!(replace("a b a", "a", "c", true).unwrap(), ("c b c".into(), 2));
        assert!(replace("abc", "x", "y", false).unwrap_err().contains("wasn't found"));
        assert!(replace("abc", "", "y", false).is_err());
    }

    fn edited(text: &str, old: &str, new: &str, all: bool) -> String {
        replace(text, old, new, all).unwrap().0
    }

    #[test]
    fn replace_edits_several_lines_in_a_windows_file() {
        let text = "one\r\ntwo\r\nthree\r\n";
        assert_eq!(edited(text, "one\ntwo", "1\n2", false), "1\r\n2\r\nthree\r\n");
        assert_eq!(edited(text, "one\r\ntwo", "1\r\n2", false), "1\r\n2\r\nthree\r\n");
        assert_eq!(edited(text, "two", "2\nmore", false), "one\r\n2\r\nmore\r\nthree\r\n");
        assert_eq!(edited(text, "\nthree", "", false), "one\r\ntwo\r\n");
        assert_eq!(edited(text, "two\n", "", false), "one\r\nthree\r\n");
        assert!(replace(text, "four\nfive", "x", false).unwrap_err().contains("wasn't found"));
    }

    #[test]
    fn replace_counts_matches_whatever_their_endings() {
        let text = "a\r\nb\r\n-\na\nb\n";
        assert!(replace(text, "a\nb", "c\nd", false).unwrap_err().contains("2 times"));
        assert!(replace(text, "a\r\nb", "c", false).unwrap_err().contains("2 times"));
        assert_eq!(replace(text, "a\nb", "c\nd", true).unwrap(), ("c\r\nd\r\n-\nc\nd\n".into(), 2));
    }

    #[test]
    fn replace_keeps_the_rest_of_a_mixed_file() {
        let text = "a\nb\r\nc\nd\r\n";
        // A match across both styles takes its first ending.
        assert_eq!(edited(text, "a\nb\nc", "x\ny\nz", false), "x\ny\nz\nd\r\n");
        assert_eq!(edited(text, "b\nc", "x\ny", false), "a\nx\r\ny\nd\r\n");
        // With none inside, the line's own ending.
        assert_eq!(edited(text, "a", "x\ny", false), "x\ny\nb\r\nc\nd\r\n");
        assert_eq!(edited(text, "d", "x\ny", false), "a\nb\r\nc\nx\r\ny\r\n");
    }

    #[test]
    fn replace_handles_the_last_line_stray_returns_and_accents() {
        assert_eq!(edited("a\r\nb", "b", "c\nd", false), "a\r\nc\r\nd");
        assert_eq!(edited("a\r\nb\nc", "c", "d\ne", false), "a\r\nb\nd\ne");
        assert_eq!(edited("a\rb\r\r\nc\r", "a\rb\r\r\nc", "d\ne", false), "d\r\ne\r");
        assert_eq!(edited("é\r\nnaïve 🦀\r\nfin\r\n", "é\nnaïve 🦀", "à\nœuf", false), "à\r\nœuf\r\nfin\r\n");
        // Half of a Windows ending is never matched.
        assert!(replace("a\r\nb", "a\r", "x", false).unwrap_err().contains("wasn't found"));
    }

    #[test]
    fn replace_refuses_a_change_of_line_endings_alone() {
        for (old, new) in [("a\nb", "a\r\nb"), ("a\r\nb", "a\nb")] {
            assert!(replace("a\r\nb\r\n", old, new, false).unwrap_err().contains("only in line endings"));
        }
        // A file without Windows endings is edited byte for byte, as before.
        assert_eq!(edited("a\nb\n", "a\nb", "a\r\nb", false), "a\r\nb\n");
    }

    /// Looking for each match's ending from scratch would take minutes here.
    #[test]
    fn replace_all_stays_quick_on_a_very_long_line() {
        let matches = 500_000;
        let text = format!("x\r\n{}", "a,".repeat(matches));
        let (after, count) = replace(&text, ",", ",\n", true).unwrap();
        assert_eq!(count, matches);
        assert_eq!(after, format!("x\r\n{}", "a,\r\n".repeat(matches)));
    }

    #[test]
    fn diff_shows_only_the_changed_lines() {
        assert_eq!(diff("a\nb\nc\n", "a\nB\nc\n"), "@@ -2,1 +2,1 @@\n-b\n+B\n");
        assert_eq!(diff("", "new\n"), "@@ -1,0 +1,1 @@\n+new\n");
        assert_eq!(diff("a\nb\n", "a\nb\nc\n"), "@@ -3,0 +3,1 @@\n+c\n");
    }

    #[test]
    fn glob_and_grep_skip_ignored_files() {
        let dir = scratch("search");
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {\n    hello();\n}\n").unwrap();
        std::fs::write(dir.join("src/deep/lib.rs"), "pub fn hello() {}\n").unwrap();
        std::fs::write(dir.join("target/out.rs"), "fn hello() {}\n").unwrap();
        // The walker honours .gitignore only inside a git repository.
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let mut found: Vec<String> = glob(&dir, "*.rs").unwrap().text.lines().map(str::to_string).collect();
        found.sort();
        assert_eq!(found, ["src/deep/lib.rs", "src/main.rs"]);
        assert_eq!(glob(&dir, "src/*.rs").unwrap().text, "src/main.rs");
        let args = Grep { pattern: "hello", glob: None, ignore_case: false, mode: GrepMode::Content, context: 0, max: 50 };
        let mut lines: Vec<String> = grep(&dir, ".", &args).unwrap().text.lines().map(str::to_string).collect();
        lines.sort();
        assert_eq!(lines, ["src/deep/lib.rs:1:pub fn hello() {}", "src/main.rs:2:    hello();"]);
        let files = Grep { mode: GrepMode::Files, glob: Some("main.rs"), ..args.clone() };
        assert_eq!(grep(&dir, ".", &files).unwrap().text, "src/main.rs");
        assert_eq!(grep(&dir, ".", &Grep { pattern: "nothing", ..args }).unwrap().text, "No matches.");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn traversal_errors_never_establish_an_empty_search() {
        let dir = scratch("walk-error");
        let missing = dir.join("vanished");
        let args = Grep { pattern: "hit", glob: None, ignore_case: false, mode: GrepMode::Files, context: 0, max: 10 };
        assert!(matches!(glob(&missing, "*").unwrap().extent, Extent::Shortened));
        assert!(matches!(grep(&missing, ".", &args).unwrap().extent, Extent::Shortened));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lossy_display_text_is_not_batch_input_even_for_an_empty_search() {
        let dir = scratch("lossy-text");
        let path = dir.join("data");
        let args = Grep { pattern: "absent", glob: None, ignore_case: false, mode: GrepMode::Files, context: 0, max: 10 };
        std::fs::write(&path, b"{\"k\":\"\xff\"}\n").unwrap();
        let shown = read(&path, None, None).unwrap();
        assert!(shown.text.contains('\u{fffd}'));
        assert!(matches!(shown.extent, Extent::Shortened));
        assert!(matches!(grep(&dir, ".", &args).unwrap().extent, Extent::Shortened));
        std::fs::write(&path, "{\"k\":\"\u{fffd}\"}\n").unwrap();
        assert!(matches!(read(&path, None, None).unwrap().extent, Extent::Complete));
        assert!(matches!(grep(&dir, ".", &args).unwrap().extent, Extent::DataTo(0)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grep_distinguishes_an_exact_page_from_omitted_rows_or_files() {
        let dir = scratch("grep-completeness");
        let path = dir.join("log");
        std::fs::write(&path, "hit\nhit\n").unwrap();
        let args = Grep { pattern: "hit", glob: None, ignore_case: false, mode: GrepMode::Content, context: 0, max: 2 };
        let page = grep(&path, "log", &args).unwrap();
        let Extent::DataTo(end) = page.extent else { panic!("both matches should be usable") };
        assert_eq!(&page.text[..end], "log:1:hit\nlog:2:hit");
        assert!(page.text[end..].contains("stopped at 2"));
        let large = dir.join("oversize");
        std::fs::File::create(&large).unwrap().set_len(FILE_MAX + 1).unwrap();
        // A large binary file is outside a text search. An omitted text file is not.
        assert!(matches!(grep(&dir, ".", &args).unwrap().extent, Extent::DataTo(_)));
        std::fs::write(&large, [b'x'; 8192]).unwrap();
        std::fs::OpenOptions::new().write(true).open(&large).unwrap().set_len(FILE_MAX + 1).unwrap();
        assert!(matches!(grep(&dir, ".", &args).unwrap().extent, Extent::Shortened));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_and_glob_mark_only_their_capped_results_incomplete() {
        let dir = scratch("directory-caps");
        for i in 0..LIST_MAX {
            std::fs::File::create(dir.join(format!("f-{i:04}"))).unwrap();
        }
        assert!(matches!(list(&dir).unwrap().extent, Extent::Complete));
        assert!(matches!(glob(&dir, "f-*").unwrap().extent, Extent::Shortened));
        assert!(matches!(glob(&dir, "f-00*").unwrap().extent, Extent::Complete));
        std::fs::File::create(dir.join("extra")).unwrap();
        assert!(matches!(list(&dir).unwrap().extent, Extent::Shortened));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn list_shows_folders_then_files() {
        let dir = scratch("list");
        std::fs::create_dir_all(dir.join("b")).unwrap();
        std::fs::write(dir.join("a.txt"), "12345").unwrap();
        assert_eq!(list(&dir).unwrap().text, "b/\na.txt (5 B)");
        let _ = std::fs::remove_dir_all(dir);
    }
}
