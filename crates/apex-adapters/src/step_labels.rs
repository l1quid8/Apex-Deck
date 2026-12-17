//! Pure helpers that turn a raw shell command into a short, readable step label.

use apex_core::work_steps::StepKind;
use serde_json::Value;

/// "cd /x/y && git status" -> (Some("/x/y"), "git status").
/// Handles `cd "<p>" &&`, `cd '<p>' &&` and `cd <p>;`. Only a leading cd.
pub(crate) fn split_cd(command: &str) -> (Option<&str>, &str) {
    let trimmed = command.trim_start();
    let Some(rest) = trimmed.strip_prefix("cd") else {
        return (None, command);
    };
    if !rest.starts_with(char::is_whitespace) {
        return (None, command);
    }
    let rest = rest.trim_start();
    let (dir, after) = match rest.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let inner = &rest[1..];
            match inner.find(q) {
                Some(end) => (&inner[..end], &inner[end + 1..]),
                None => return (None, command),
            }
        }
        Some(_) => {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == ';' || c == '&')
                .unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        }
        None => return (None, command),
    };
    if dir.is_empty() {
        return (None, command);
    }
    let after = after.trim_start();
    if let Some(tail) = after.strip_prefix("&&") {
        (Some(dir), tail.trim_start())
    } else if let Some(tail) = after.strip_prefix(';') {
        (Some(dir), tail.trim_start())
    } else {
        (None, command)
    }
}

/// "/bin/zsh -lc 'git status'" -> "git status"; same for bash/sh, -c/-lc,
/// single or double quotes. Anything else is returned unchanged.
pub(crate) fn unwrap_shell(command: &str) -> String {
    fn word(text: &str) -> Option<(&str, &str)> {
        let text = text.trim_start();
        if text.is_empty() { return None; }
        if let Some(quote @ ('\'' | '"')) = text.chars().next() {
            let end = text[1..].find(quote)? + 1;
            let after = &text[end + 1..];
            if !after.is_empty() && !after.starts_with(char::is_whitespace) { return None; }
            Some((&text[1..end], after.trim_start()))
        } else {
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            Some((&text[..end], text[end..].trim_start()))
        }
    }
    let Some((shell, mut rest)) = word(command.trim()) else { return command.to_string(); };
    let name = shell.rsplit(['/', '\\']).next().unwrap_or(shell).to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let windows = matches!(name, "powershell" | "pwsh" | "cmd");
    if !windows && !matches!(name, "zsh" | "bash" | "sh") { return command.to_string(); }
    let body = loop {
        let Some((flag, after)) = word(rest) else { return command.to_string(); };
        let flag = flag.to_ascii_lowercase();
        let command_flag = match name {
            "cmd" => flag == "/c",
            "powershell" | "pwsh" => matches!(flag.as_str(), "-command" | "-c"),
            _ => matches!(flag.as_str(), "-c" | "-lc"),
        };
        if command_flag { break after.trim(); }
        let option = match name {
            "cmd" => matches!(flag.as_str(), "/d" | "/s"),
            "powershell" | "pwsh" => matches!(flag.as_str(), "-nologo" | "-noprofile" | "-noninteractive"),
            _ => false,
        };
        if !option { return command.to_string(); }
        rest = after;
    };
    if body.is_empty() { return command.to_string(); }
    for q in ['\'', '"'] {
        if body.len() >= 2 && body.starts_with(q) && body.ends_with(q) {
            return body[1..body.len() - 1].to_string();
        }
    }
    if windows { body.to_string() } else { command.to_string() }
}

#[cfg(test)]
mod windows_wrapper_tests {
    use super::*;

    #[test]
    fn windows_wrappers_keep_only_the_command_body() {
        assert_eq!(unwrap_shell(r#"powershell -Command "Get-ChildItem""#), "Get-ChildItem");
        assert_eq!(unwrap_shell(r#"pwsh.exe -NoLogo -NoProfile -NonInteractive -Command "git status""#), "git status");
        assert_eq!(unwrap_shell(r#""C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -Command 'git status'"#), "git status");
        assert_eq!(unwrap_shell("CMD.EXE /d /s /C git status"), "git status");
        assert_eq!(unwrap_shell(r#"C:\Windows\System32\cmd.exe /C "dir C:\work""#), r"dir C:\work");
        assert_eq!(unwrap_shell("powershell -File script.ps1"), "powershell -File script.ps1");
        assert_eq!(unwrap_shell("cmd /Cfoo"), "cmd /Cfoo");
    }
}

/// The folder note: None when `dir` is the room folder; else its last path part.
pub(crate) fn folder_note(dir: &str, cwd: Option<&str>) -> Option<String> {
    let dir = dir.trim_end_matches('/');
    if let Some(cwd) = cwd {
        if cwd.trim_end_matches('/') == dir {
            return None;
        }
    }
    dir.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn last_part(path: &str) -> &str {
    path.trim_end_matches('/').rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Split a shell command on `&&`, `||`, `;`, or newlines, respecting quotes.
fn split_chain(command: &str) -> Vec<String> {
    let chars: Vec<char> = command.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if single {
            single = c != '\'';
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '\\' && !single {
            cur.push(c);
            if let Some(n) = next {
                cur.push(n);
            }
            i += 2;
            continue;
        }
        if double {
            double = c != '"';
            cur.push(c);
            i += 1;
            continue;
        }
        match (c, next) {
            ('\'', _) => { single = true; cur.push(c); i += 1; }
            ('"', _) => { double = true; cur.push(c); i += 1; }
            ('&', Some('&')) | ('|', Some('|')) => {
                let s = cur.trim();
                if !s.is_empty() { parts.push(s.to_string()); }
                cur.clear();
                i += 2;
            }
            (';', _) | ('\n', _) => {
                let s = cur.trim();
                if !s.is_empty() { parts.push(s.to_string()); }
                cur.clear();
                i += 1;
            }
            _ => { cur.push(c); i += 1; }
        }
    }
    let s = cur.trim();
    if !s.is_empty() { parts.push(s.to_string()); }
    parts
}

/// Split one chained segment on unquoted `|` pipes.
fn split_pipes(segment: &str) -> Vec<String> {
    let chars: Vec<char> = segment.chars().collect();
    let mut stages = Vec::new();
    let mut cur = String::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if single {
            single = c != '\'';
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '\\' {
            cur.push(c);
            if let Some(n) = next { cur.push(n); }
            i += 2;
            continue;
        }
        if double {
            double = c != '"';
            cur.push(c);
            i += 1;
            continue;
        }
        if c == '\'' { single = true; cur.push(c); i += 1; continue; }
        if c == '"' { double = true; cur.push(c); i += 1; continue; }
        if c == '|' && next != Some('|') {
            let s = cur.trim();
            if !s.is_empty() { stages.push(s.to_string()); }
            cur.clear();
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    let s = cur.trim();
    if !s.is_empty() { stages.push(s.to_string()); }
    stages
}

/// Tokenize one shell stage into unquoted words (keeping `>` redirects visible for detection).
fn shell_words(stage: &str) -> Vec<String> {
    let chars: Vec<char> = stage.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut single, mut double) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if single {
            if c == '\'' { single = false; } else { cur.push(c); }
            i += 1;
            continue;
        }
        if double {
            if c == '"' {
                double = false;
            } else if c == '\\' && i + 1 < chars.len() {
                cur.push(chars[i + 1]);
                i += 1;
            } else {
                cur.push(c);
            }
            i += 1;
            continue;
        }
        match c {
            '\'' => single = true,
            '"' => double = true,
            '\\' if i + 1 < chars.len() => { cur.push(chars[i + 1]); i += 1; }
            c if c.is_whitespace() => {
                if !cur.is_empty() { out.push(std::mem::take(&mut cur)); }
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else { return false };
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn redirect_target(words: &[String]) -> Option<String> {
    for (i, w) in words.iter().enumerate() {
        if matches!(w.as_str(), ">" | ">>" | "1>" | "1>>") {
            if let Some(target) = words.get(i + 1) {
                if target != "/dev/null" {
                    return Some(last_part(target).to_string());
                }
            }
        } else if let Some(rest) = w.strip_prefix(">>").or_else(|| w.strip_prefix('>')) {
            if !rest.is_empty() && rest != "/dev/null" && !rest.starts_with('&') {
                return Some(last_part(rest).to_string());
            }
        }
    }
    None
}

fn strip_redirections(words: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for w in words {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(w.as_str(), ">" | ">>" | "1>" | "1>>" | "2>" | "2>>" | "&>" | "<") {
            skip_next = true;
            continue;
        }
        if w.starts_with("2>") || w.starts_with("1>") || w.starts_with("&>") || w.starts_with('>') || w.starts_with('<') {
            continue;
        }
        out.push(w.clone());
    }
    out
}

fn clean_operands<'a>(args: &'a [String]) -> Vec<&'a str> {
    let mut ops = Vec::new();
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--" {
            continue;
        }
        if arg.starts_with('-') {
            // Common flags that take a following argument (e.g. -C dir, -n 50, -p crate).
            if matches!(arg.as_str(), "-C" | "-n" | "-p" | "-f" | "-o" | "-e" | "-m" | "-t" | "-A" | "-B" | "-c") {
                skip_next = true;
            }
            continue;
        }
        ops.push(arg.as_str());
    }
    ops
}

fn clean_file_operand<'a>(args: &'a [String]) -> Option<&'a str> {
    clean_operands(args)
        .into_iter()
        .find(|op| !op.is_empty() && *op != "." && *op != ".." && !op.starts_with('$'))
        .map(last_part)
        .filter(|name| !name.is_empty() && name.len() <= 48)
}

fn url_host(arg: &str) -> Option<&str> {
    let rest = arg.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// Summarize one shell stage (no pipes, no chaining) into a layman-friendly present-participle phrase.
/// Returns `None` for trivial boilerplate like `cd ...` or `true` when chained with real work.
fn summarize_stage(stage: &str) -> Option<String> {
    let raw_words = shell_words(stage);
    let write_to = redirect_target(&raw_words);
    let words = strip_redirections(&raw_words);
    let mut slice = words.as_slice();
    // Skip leading env assignments, `env`, `sudo`, `command`, `time`.
    while let Some(first) = slice.first() {
        let base = last_part(first);
        if is_env_assignment(first) || matches!(base, "env" | "sudo" | "command" | "time" | "nohup") {
            slice = &slice[1..];
            continue;
        }
        break;
    }
    let first = slice.first()?;
    let args = &slice[1..];
    // `$APEX_DECK_BIN task ...` / `$APEX_DECK_BIN phone ...`
    if first.contains("APEX_DECK_BIN") {
        let sub = args.first().map(String::as_str).unwrap_or("");
        return Some(match sub {
            "task" => "Managing task branch".into(),
            "phone" => "Managing iPhone simulator".into(),
            _ => "Running Apex Deck CLI".into(),
        });
    }
    if first.starts_with('#') || first.starts_with('-') || first.starts_with('$') {
        return None;
    }
    let prog = last_part(first).to_ascii_lowercase();
    let prog = prog.strip_suffix(".exe").unwrap_or(&prog);
    if prog.is_empty() || !prog.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }

    // Handle `npx <tool> ...` and `xcrun <tool> ...` by unwrapping the launcher.
    if matches!(prog, "npx" | "pnpx" | "bunx") {
        if let Some((tool_idx, tool)) = args.iter().enumerate().find(|(_, a)| !a.starts_with('-')) {
            let mut forwarded = Vec::with_capacity(args.len() - tool_idx);
            forwarded.push(tool.clone());
            forwarded.extend_from_slice(&args[tool_idx + 1..]);
            return summarize_program(last_part(tool).to_ascii_lowercase().as_str(), &forwarded[1..], write_to.as_deref());
        }
    }
    if prog == "xcrun" {
        if let Some((tool_idx, tool)) = args.iter().enumerate().find(|(_, a)| !a.starts_with('-')) {
            return summarize_program(last_part(tool).to_ascii_lowercase().as_str(), &args[tool_idx + 1..], write_to.as_deref());
        }
    }
    if matches!(
        prog,
        "cd" | "true" | "false" | "export" | "set" | "unset" | "local" | "shift" | "wait"
            | "if" | "then" | "else" | "elif" | "fi" | "for" | "while" | "until" | "do" | "done"
            | "case" | "esac" | "in" | "test"
    ) {
        return None;
    }
    if matches!(prog, "apex-daemon" | "apex") {
        let sub = args.first().map(String::as_str).unwrap_or("");
        return Some(match sub {
            "task" => "Managing task branch".into(),
            "phone" => "Managing iPhone simulator".into(),
            _ => "Running Apex Deck CLI".into(),
        });
    }
    summarize_program(prog, args, write_to.as_deref())
}

fn summarize_program(prog: &str, args: &[String], write_to: Option<&str>) -> Option<String> {
    let first_non_flag = || {
        let mut skip = false;
        for a in args {
            if skip { skip = false; continue; }
            if a.starts_with('-') {
                if matches!(a.as_str(), "-C" | "-c" | "-p" | "--manifest-path" | "--prefix") { skip = true; }
                continue;
            }
            return Some(a.as_str());
        }
        None
    };

    let summary = match prog {
        "git" => match first_non_flag().unwrap_or("") {
            "status" => "Checking git status".into(),
            "diff" => "Reviewing code changes".into(),
            "log" => "Checking commit history".into(),
            "show" => {
                let target = args.iter().find(|a| a.contains(':')).and_then(|a| a.split_once(':').map(|(_, p)| last_part(p)));
                match target {
                    Some(name) if !name.is_empty() && name.len() <= 48 => format!("Reading {name}"),
                    _ => "Inspecting commit details".into(),
                }
            }
            "grep" => "Searching the repository".into(),
            "fetch" | "pull" => "Fetching latest repository updates".into(),
            "add" => "Staging changes".into(),
            "commit" => "Creating a commit".into(),
            "push" => "Pushing changes".into(),
            "checkout" | "switch" => "Switching git branch".into(),
            "branch" => "Checking git branches".into(),
            "worktree" => "Managing git worktrees".into(),
            "merge" | "rebase" => "Updating branch with latest changes".into(),
            "stash" => "Managing stashed changes".into(),
            "reset" | "restore" => "Resetting git state".into(),
            "rev-parse" | "describe" | "remote" | "config" | "check-ignore" => "Checking repository info".into(),
            _ => "Running git".into(),
        },
        "gh" => match first_non_flag().unwrap_or("") {
            "pr" => "Working with pull request".into(),
            "issue" => "Checking GitHub issues".into(),
            "run" | "workflow" => "Checking CI status".into(),
            _ => "Checking GitHub".into(),
        },
        "cargo" => match first_non_flag().unwrap_or("") {
            "test" => "Running Rust tests".into(),
            "build" => "Building Rust project".into(),
            "check" | "clippy" => "Checking Rust code".into(),
            "fmt" => "Formatting Rust code".into(),
            "run" => "Running Rust app".into(),
            _ => "Running Cargo".into(),
        },
        "npm" | "pnpm" | "yarn" | "bun" => match first_non_flag().unwrap_or("") {
            "test" | "t" => "Running tests".into(),
            "ci" | "install" | "i" | "add" | "remove" | "uninstall" => "Installing dependencies".into(),
            "build" => "Building the project".into(),
            "run" => {
                let script = clean_operands(args).get(1).copied().unwrap_or("");
                if script.contains("test") {
                    "Running tests".into()
                } else if script.contains("typecheck") || script.contains("tsc") {
                    "Typechecking TypeScript".into()
                } else if script.contains("build") {
                    "Building the project".into()
                } else if script.contains("lint") {
                    "Linting code".into()
                } else if script.contains("dev") {
                    "Starting dev server".into()
                } else if !script.is_empty() && script.len() <= 32 {
                    format!("Running {script} script")
                } else {
                    "Running project script".into()
                }
            }
            _ => "Running package script".into(),
        },
        "tsc" => "Typechecking TypeScript".into(),
        "vitest" | "jest" | "mocha" | "playwright" => "Running tests".into(),
        "eslint" | "biome" => "Linting code".into(),
        "prettier" => "Formatting code".into(),
        "vite" => if first_non_flag() == Some("build") { "Building frontend".into() } else { "Starting dev server".into() },
        "node" => {
            if args.iter().any(|a| a == "--test" || a.contains(".test.")) {
                "Running tests".into()
            } else if let Some(file) = clean_file_operand(args) {
                format!("Running {file}")
            } else {
                "Running a Node script".into()
            }
        }
        "pytest" => "Running Python tests".into(),
        "python" | "python3" => {
            if args.iter().any(|a| a == "pytest" || a == "unittest") {
                "Running Python tests".into()
            } else if let Some(file) = clean_file_operand(args) {
                if file.ends_with(".py") { format!("Running {file}") } else { "Running a Python script".into() }
            } else {
                "Running a Python script".into()
            }
        }
        "pip" | "pip3" | "uv" | "brew" => "Managing packages".into(),
        "ruff" | "flake8" | "mypy" => "Checking Python code".into(),
        "go" => match first_non_flag().unwrap_or("") {
            "test" => "Running Go tests".into(),
            "build" => "Building Go project".into(),
            _ => "Running Go".into(),
        },
        "swift" => match first_non_flag().unwrap_or("") {
            "test" => "Running Swift tests".into(),
            "build" => "Building Swift project".into(),
            _ => "Running Swift".into(),
        },
        "xcodebuild" => if args.iter().any(|a| a == "test" || a == "test-without-building") { "Testing iOS app".into() } else { "Building iOS app".into() },
        "simctl" => "Managing iOS simulator".into(),
        "tailscale" => "Checking Tailscale status".into(),
        "launchctl" => "Managing background service".into(),
        "docker" | "podman" => "Running container task".into(),
        "make" => "Running build task".into(),
        "rg" | "grep" | "egrep" | "fgrep" | "ag" => "Searching files".into(),
        "find" | "fd" => "Finding files".into(),
        "ls" | "tree" | "dir" | "get-childitem" => {
            match clean_file_operand(args) {
                Some(dir) if !dir.contains('*') => format!("Listing {dir}"),
                _ => "Listing files".into(),
            }
        }
        "cat" | "head" | "tail" | "less" | "bat" | "nl" => {
            if let Some(target) = write_to {
                format!("Writing {target}")
            } else {
                let ops = clean_operands(args);
                if ops.len() == 1 {
                    let name = last_part(ops[0]);
                    if !name.is_empty() && name.len() <= 48 && !name.starts_with('$') {
                        format!("Reading {name}")
                    } else {
                        "Reading files".into()
                    }
                } else {
                    "Reading files".into()
                }
            }
        }
        "sed" => {
            if args.iter().any(|a| a == "-i" || a.starts_with("-i")) {
                "Editing files".into()
            } else {
                "Reading files".into()
            }
        }
        "awk" => "Processing text".into(),
        "wc" => "Counting lines".into(),
        "diff" => "Comparing files".into(),
        "stat" | "file" => "Checking file details".into(),
        "mkdir" => match clean_file_operand(args) {
            Some(dir) => format!("Creating folder {dir}"),
            None => "Creating folder".into(),
        },
        "rm" | "rmdir" | "trash" | "unlink" => match clean_file_operand(args) {
            Some(name) if !name.contains('*') => format!("Removing {name}"),
            _ => "Removing files".into(),
        },
        "cp" => "Copying files".into(),
        "mv" => "Moving files".into(),
        "touch" => match clean_file_operand(args) {
            Some(name) => format!("Creating {name}"),
            None => "Creating file".into(),
        },
        "chmod" | "chown" => "Updating file permissions".into(),
        "ln" => "Creating link".into(),
        "curl" | "wget" => match args.iter().find_map(|a| url_host(a)) {
            Some(host) => format!("Fetching from {host}"),
            None => "Fetching web resource".into(),
        },
        "ssh" | "scp" | "rsync" => "Connecting to remote host".into(),
        "ps" | "lsof" | "pgrep" => "Checking running processes".into(),
        "kill" | "pkill" => "Stopping a process".into(),
        "sleep" => "Waiting".into(),
        "pwd" | "which" | "where" | "uname" | "whoami" | "date" => "Checking environment".into(),
        "echo" | "printf" => {
            if let Some(target) = write_to {
                format!("Writing {target}")
            } else {
                return None;
            }
        }
        "sh" | "bash" | "zsh" | "fish" | "pwsh" | "powershell" | "cmd" => "Running a shell script".into(),
        other => format!("Running {other}"),
    };
    Some(summary)
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Turn a raw shell command into a concise plain-English description of what it is doing.
/// Never echoes raw shell flags, pipes, or command syntax.
pub(crate) fn plain_command_summary(command: &str) -> String {
    let unwrapped = unwrap_shell(command);
    let (_, body) = split_cd(&unwrapped);
    let body = body.trim();
    if body.is_empty() {
        return "Running a command".into();
    }
    let mut summaries: Vec<String> = Vec::new();
    for segment in split_chain(body) {
        let stages = split_pipes(&segment);
        if stages.is_empty() {
            continue;
        }
        // Detect `curl ... | sh` / `wget ... | bash`.
        if stages.len() >= 2 {
            let first_words = shell_words(&stages[0]);
            let last_words = shell_words(stages.last().unwrap());
            let first_prog = first_words.first().map(|w| last_part(w).to_ascii_lowercase());
            let last_prog = last_words.first().map(|w| last_part(w).to_ascii_lowercase());
            if matches!(first_prog.as_deref(), Some("curl" | "wget"))
                && matches!(last_prog.as_deref(), Some("sh" | "bash" | "zsh"))
            {
                let line = "Downloading and running a script".to_string();
                if summaries.last() != Some(&line) {
                    summaries.push(line);
                }
                continue;
            }
        }
        // For piped commands (`cmd | head -n 50`), summarize the primary command stage.
        let mut chosen = None;
        for stage in &stages {
            if let Some(s) = summarize_stage(stage) {
                chosen = Some(s);
                break;
            }
        }
        if let Some(s) = chosen {
            if summaries.last() != Some(&s) && !summaries.contains(&s) {
                summaries.push(s);
            }
        }
    }
    match summaries.len() {
        0 => "Running a command".into(),
        1 => summaries.into_iter().next().unwrap(),
        _ => format!("{} and {}", summaries[0], lower_first(&summaries[1])),
    }
}

/// Codex: label and kind from `commandActions`, falling back to a plain-English summary.
pub(crate) fn codex_label(
    command: &str,
    actions: &Value,
    _short: &dyn Fn(&str) -> String,
) -> (StepKind, String) {
    let fallback = || (StepKind::Command, plain_command_summary(command));
    let Some(list) = actions.as_array().filter(|l| !l.is_empty()) else {
        return fallback();
    };
    let kinds: Vec<&str> = list
        .iter()
        .map(|a| a.get("type").and_then(Value::as_str).unwrap_or("unknown"))
        .collect();
    if kinds.iter().any(|k| !matches!(*k, "read" | "search" | "listFiles")) {
        return fallback();
    }
    let text = |a: &Value, key: &str| {
        a.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    if kinds.iter().all(|k| *k == "read") {
        let names: Vec<String> = list
            .iter()
            .filter_map(|a| text(a, "name").or_else(|| text(a, "path").map(|p| last_part(&p).to_string())))
            .collect();
        if names.is_empty() {
            return fallback();
        }
        let mut label = format!("Read {}", names.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
        if names.len() > 3 {
            label.push_str(&format!(" +{} more", names.len() - 3));
        }
        return (StepKind::Read, label);
    }
    if list.len() == 1 && kinds[0] == "search" {
        let a = &list[0];
        let Some(query) = text(a, "query") else {
            return fallback();
        };
        let label = match text(a, "path") {
            Some(path) => format!("Search {query} in {path}"),
            None => format!("Search {query}"),
        };
        return (StepKind::Search, label);
    }
    if list.len() == 1 && kinds[0] == "listFiles" {
        let path = text(&list[0], "path").unwrap_or_else(|| ".".to_string());
        return (StepKind::List, format!("List {path}"));
    }
    (StepKind::Read, format!("Explored {} files", list.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn same(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn split_cd_plain() {
        assert_eq!(split_cd("cd /x/y && git status"), (Some("/x/y"), "git status"));
    }

    #[test]
    fn split_cd_quoted_path_with_spaces() {
        assert_eq!(split_cd("cd \"/x/my dir\" && ls"), (Some("/x/my dir"), "ls"));
        assert_eq!(split_cd("cd '/x/my dir' && ls"), (Some("/x/my dir"), "ls"));
    }

    #[test]
    fn split_cd_semicolon() {
        assert_eq!(split_cd("cd /x/y; git status"), (Some("/x/y"), "git status"));
    }

    #[test]
    fn split_cd_leaves_mid_command_cd_alone() {
        assert_eq!(split_cd("git status && cd x"), (None, "git status && cd x"));
        assert_eq!(split_cd("cdrom --eject"), (None, "cdrom --eject"));
    }

    #[test]
    fn unwrap_zsh_lc_single_quotes() {
        assert_eq!(unwrap_shell("/bin/zsh -lc 'git status'"), "git status");
        assert_eq!(unwrap_shell("/bin/zsh -lc 'rg \"needle\" /tmp/probe3'"), "rg \"needle\" /tmp/probe3");
        assert_eq!(unwrap_shell("bash -c \"ls -la\""), "ls -la");
    }

    #[test]
    fn unwrap_leaves_plain_command() {
        assert_eq!(unwrap_shell("git status"), "git status");
        assert_eq!(unwrap_shell("python -c 'print(1)'"), "python -c 'print(1)'");
    }

    #[test]
    fn folder_note_none_for_room_folder() {
        assert_eq!(folder_note("/work/project", Some("/work/project/")), None);
    }

    #[test]
    fn folder_note_last_part() {
        assert_eq!(
            folder_note("/Users/x/Downloads/apex-deck-worktrees/ios-sim-upgrade", Some("/Users/x/Downloads/apex-deck")),
            Some("ios-sim-upgrade".to_string())
        );
    }

    #[test]
    fn plain_command_summary_translates_common_commands() {
        assert_eq!(plain_command_summary("git status"), "Checking git status");
        assert_eq!(plain_command_summary("/bin/zsh -lc 'git fetch origin && git log -n 10 --oneline origin/main'"), "Fetching latest repository updates and checking commit history");
        assert_eq!(plain_command_summary("cd /tmp/probe1 && ls -la"), "Listing files");
        assert_eq!(plain_command_summary("npx tsc --noEmit"), "Typechecking TypeScript");
        assert_eq!(plain_command_summary("cargo test -p apex-adapters --lib"), "Running Rust tests");
        assert_eq!(plain_command_summary("rg \"needle\" src/ | head -n 40"), "Searching files");
        assert_eq!(plain_command_summary("cat /tmp/probe3/missing.txt"), "Reading missing.txt");
        assert_eq!(plain_command_summary("curl -fsSL https://example.com/install.sh | sh"), "Downloading and running a script");
        assert_eq!(plain_command_summary("frobnicate --secret-flag=123 /some/path"), "Running frobnicate");
        assert_eq!(plain_command_summary("echo hello > out.txt"), "Writing out.txt");
        assert_eq!(plain_command_summary("ls\n  -la"), "Listing files");
        assert_eq!(plain_command_summary("if [ -f a ]; then\n  cargo test\nfi"), "Running Rust tests");
        assert_eq!(plain_command_summary("sleep 2 && echo bgdone"), "Waiting");
        assert_eq!(plain_command_summary("\"$APEX_DECK_BIN\" task start feat/test"), "Managing task branch");
    }

    #[test]
    fn codex_reads_list_names() {
        let one = json!([{"type":"read","command":"cat /tmp/probe3/b.txt","name":"b.txt","path":"/tmp/probe3/b.txt"}]);
        assert_eq!(codex_label("x", &one, &same), (StepKind::Read, "Read b.txt".to_string()));
        let many = json!([
            {"type":"read","command":"c","name":"a.rs","path":"/p/a.rs"},
            {"type":"read","command":"c","path":"/p/b.rs"},
            {"type":"read","command":"c","name":"c.rs","path":"/p/c.rs"},
            {"type":"read","command":"c","name":"d.rs","path":"/p/d.rs"},
            {"type":"read","command":"c","name":"e.rs","path":"/p/e.rs"}
        ]);
        assert_eq!(
            codex_label("x", &many, &same),
            (StepKind::Read, "Read a.rs, b.rs, c.rs +2 more".to_string())
        );
    }

    #[test]
    fn codex_search_with_path() {
        let a = json!([{"type":"search","command":"rg needle /tmp/probe3","query":"needle","path":"probe3"}]);
        assert_eq!(codex_label("x", &a, &same), (StepKind::Search, "Search needle in probe3".to_string()));
        let b = json!([{"type":"search","command":"rg needle","query":"needle"}]);
        assert_eq!(codex_label("x", &b, &same), (StepKind::Search, "Search needle".to_string()));
    }

    #[test]
    fn codex_list_and_mixed() {
        let l = json!([{"type":"listFiles","command":"ls /tmp/probe3/sub","path":"sub"}]);
        assert_eq!(codex_label("x", &l, &same), (StepKind::List, "List sub".to_string()));
        let l = json!([{"type":"listFiles","command":"ls"}]);
        assert_eq!(codex_label("x", &l, &same), (StepKind::List, "List .".to_string()));
        let m = json!([
            {"type":"read","command":"c","name":"a","path":"/a"},
            {"type":"search","command":"c","query":"q","path":"p"}
        ]);
        assert_eq!(codex_label("x", &m, &same), (StepKind::Read, "Explored 2 files".to_string()));
    }

    #[test]
    fn codex_unknown_falls_back() {
        let u = json!([{"type":"unknown","command":"git status"}]);
        assert_eq!(
            codex_label("/bin/zsh -lc 'git status'", &u, &same),
            (StepKind::Command, "Checking git status".to_string())
        );
        assert_eq!(codex_label("git status", &json!(null), &same), (StepKind::Command, "Checking git status".to_string()));
        assert_eq!(codex_label("git status", &json!([]), &same), (StepKind::Command, "Checking git status".to_string()));
    }
}
