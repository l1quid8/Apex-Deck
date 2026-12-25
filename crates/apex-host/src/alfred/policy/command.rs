//! What a command line can do, judged from its words alone. Anything whose
//! effect can't be read off the words (shells, wrappers, inline code, aliases)
//! counts as everything, so the list can't be talked around.

use super::{Ask, EVERY};
use crate::personal::{OperationSpec, ToolClass};

/// Folders whose programs are what their names say.
const SYSTEM_DIRS: &[&str] = &["/bin", "/sbin", "/usr/bin", "/usr/sbin", "/usr/local/bin", "/opt/homebrew/bin"];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "csh", "tcsh", "fish", "ash", "nu", "elvish", "pwsh", "powershell", "cmd", "busybox", "toybox"];
/// Programs that run other programs, plus ones that can drive Deck or the whole Mac.
const WRAPPERS: &[&str] = &[
    "env", "xargs", "sudo", "doas", "su", "nohup", "time", "timeout", "gtimeout", "nice", "ionice", "stdbuf", "setsid",
    "command", "exec", "eval", "arch", "caffeinate", "chroot", "script", "watch", "parallel", "flock", "launchctl",
    "crontab", "at", "batch", "systemd-run", "unbuffer", "strace", "ltrace", "xcrun", "nsenter", "sandbox-exec", "direnv",
    "mise", "asdf", "nix", "nix-shell", "bundle", "pipenv", "conda", "chronic", "wsl",
    "npx", "bunx", "uvx", "pipx", "ssh", "scp", "sftp", "ftp", "telnet",
    "osascript", "automator", "shortcuts", "open", "xdg-open", "start",
    "claude", "codex", "agy", "gemini", "aider", "cursor-agent",
];
/// Languages and consoles: safe only when asked for their version.
const INTERPRETERS: &[&str] = &[
    "python", "pypy", "node", "nodejs", "ruby", "perl", "php", "deno", "lua", "luajit", "tclsh", "wish", "rscript", "julia",
    "swift", "groovy", "scala", "kotlin", "irb", "ghci", "runhaskell", "jshell", "java", "awk", "gawk", "mawk", "nawk",
    "sqlite", "psql", "mysql", "mongosh", "redis-cli", "gdb", "lldb", "vim", "vi", "nvim", "ex", "emacs", "ed",
];
const NETWORK: &[&str] = &[
    "curl", "wget", "nc", "ncat", "netcat", "socat", "sendmail", "mail", "mailx", "mutt", "msmtp", "swaks", "http", "https",
    "httpie", "xh", "aria2c", "lynx", "w3m", "links", "ping", "dig", "nslookup", "host", "whois", "traceroute", "mtr",
    "ngrok", "tailscale", "glab",
];
/// Service tools that both send and remove things.
const CLOUD: &[&str] = &[
    "aws", "gcloud", "gsutil", "az", "kubectl", "helm", "terraform", "pulumi", "rclone", "doctl", "vercel", "netlify",
    "wrangler", "fly", "flyctl", "heroku", "firebase", "supabase",
];
const DELETERS: &[&str] = &["rm", "rmdir", "unlink", "shred", "srm", "truncate", "dd", "wipefs", "trash-empty", "del", "erase", "rd"];
const BROWSERS: &[&str] = &["chrome", "google-chrome", "google chrome", "chromium", "firefox", "safari", "brave", "msedge"];
/// Programs that never show a file's contents.
const NO_FILES: &[&str] = &[
    "df", "free", "uptime", "uname", "whoami", "id", "date", "hostname", "ps", "pgrep", "w", "who", "last", "lsblk",
    "nproc", "vmstat", "iostat", "ss", "netstat", "echo", "which", "true",
];

/// Programs known not to run others, send, or delete (beyond what's checked below).
const PLAIN: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "stat", "file", "du", "df", "free", "uptime", "uname", "whoami", "id", "date",
    "hostname", "ps", "pgrep", "w", "who", "last", "lsblk", "nproc", "vmstat", "iostat", "ss", "netstat", "echo",
    "printf", "which", "true", "false", "test", "[", "pwd", "sleep", "basename", "dirname", "realpath", "readlink",
    "grep", "egrep", "fgrep", "rg", "sort", "uniq", "cut", "tr", "diff", "cmp", "jq", "tree", "md5", "md5sum",
    "sha1sum", "sha256sum", "shasum", "cp", "mv", "mkdir", "touch", "ln", "chmod", "man", "sensors", "journalctl",
];

fn name(program: &str) -> String {
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    let base = [".exe", ".cmd", ".bat", ".com", ".ps1"].iter().find_map(|end| base.strip_suffix(end)).unwrap_or(&base);
    // python3.12 is python.
    let short = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    // Only for known families: an unlisted "ls-2" must not pass as "ls".
    let versioned = short == "pip" || INTERPRETERS.contains(&short) || SHELLS.contains(&short) || WRAPPERS.contains(&short);
    if versioned { short.to_owned() } else { base.to_owned() }
}

/// Every exception a command run as Alfred's own operation can match.
pub(super) fn operation(op: &OperationSpec) -> Vec<Ask> {
    let mut out = special(&op.argv);
    if out == EVERY { return out; }
    out.push(Ask::Commands);
    if crate::personal_worker::gateway::classify(op, &[]).0 != ToolClass::Read {
        out.push(Ask::Files);
        if !NO_FILES.contains(&name(op.argv.first().map_or("", String::as_str)).as_str()) { out.push(Ask::Reading); }
    } else if !NO_FILES.contains(&name(op.argv.first().map_or("", String::as_str)).as_str()) {
        out.push(Ask::Reading);
    }
    out
}

/// The same for a command another agent asks to run, which arrives as one line.
pub(super) fn line(text: &str) -> Vec<Ask> {
    if text.contains([';', '|', '&', '<', '>', '`', '$', '(', ')', '{', '}', '\\', '\n', '\r']) { return EVERY.to_vec(); }
    let argv = text.split_whitespace().map(|word| word.replace(['"', '\''], "")).collect();
    operation(&OperationSpec { tool: crate::personal_worker::COMMAND_TOOL.into(), host: String::new(), cwd: String::new(), argv, plan: None })
}

/// Whether a long option is there, also shortened (`--exec` as `--ex`) or with its value.
fn long(args: &[&str], option: &str) -> bool {
    args.iter().any(|arg| {
        let arg = arg.split('=').next().unwrap_or(arg);
        arg.len() > 2 && option.starts_with(arg)
    })
}

/// What the words say beyond "a command runs".
fn special(argv: &[String]) -> Vec<Ask> {
    let every = || EVERY.to_vec();
    let Some(program) = argv.first().filter(|p| !p.trim().is_empty()) else { return every() };
    if program.contains('=') { return every(); }
    if program.contains(['/', '\\']) && !program.rsplit_once('/').is_some_and(|(dir, _)| SYSTEM_DIRS.contains(&dir)) { return every(); }
    let name = name(program);
    let name = name.as_str();
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    let has = |word: &str| args.contains(&word);
    let starts = |prefix: &str| args.iter().any(|a| a.starts_with(prefix));
    let words = || args.iter().copied().filter(|a| !a.starts_with('-'));
    let only_version = !args.is_empty() && args.iter().all(|a| matches!(*a, "--version" | "--help"));
    let mut out = Vec::new();
    if name.starts_with("apex") || WRAPPERS.contains(&name) { return every(); }
    if SHELLS.contains(&name) { return if only_version { out } else { every() }; }
    if INTERPRETERS.contains(&name) {
        let safe = match (name, args.as_slice()) {
            ("python" | "pypy", ["-m", module, ..]) => matches!(*module, "pytest" | "unittest" | "mypy" | "ruff" | "black" | "flake8" | "pyflakes"),
            // `--test` runs any file it is given, so only ones named as tests.
            ("node" | "nodejs", [first, rest @ ..]) if matches!(*first, "--test" | "--check") => !["-e", "-p", "-r", "--eval", "--print", "--require", "--import"].iter().any(|flag| starts(flag))
                && (*first == "--check" || rest.iter().all(|a| a.starts_with('-') || a.contains("test") || a.contains("spec"))),
            ("deno", [first, ..]) => matches!(*first, "test" | "fmt" | "lint" | "check"),
            ("swift", [first, ..]) => matches!(*first, "build" | "test"),
            _ => false,
        };
        return if safe || only_version { out } else { every() };
    }
    if DELETERS.contains(&name) || name.starts_with("mkfs") || name.starts_with("newfs") { out.push(Ask::Delete); }
    if NETWORK.contains(&name) {
        out.push(Ask::Send);
        if args.iter().any(|a| a.to_ascii_uppercase().ends_with("DELETE")) { out.push(Ask::Delete); }
    }
    if CLOUD.contains(&name) {
        if name == "kubectl" && has("exec") { return every(); }
        out.push(Ask::Send);
        if args.iter().any(|a| matches!(*a, "rm" | "rb" | "remove" | "delete" | "destroy" | "purge" | "uninstall" | "prune") || a.starts_with("delete-") || a.starts_with("remove-")) { out.push(Ask::Delete); }
    }
    if BROWSERS.contains(&name) { out.extend([Ask::Send, Ask::Browser]); }
    match name {
        "git" => return git(&args),
        "gh" => return gh(&args),
        "find" | "fd" => {
            if starts("-exec") || starts("-ok") || has("-x") || has("-X") || starts("--exec") { return every(); }
            if has("-delete") || starts("-fprint") || starts("-fls") { out.push(Ask::Delete); }
        }
        // These can replace what a file held. Whether a plain copy or move would, the words don't say.
        "cp" | "mv" | "ln" => if long(&args, "--force") || args.iter().any(|a| (a.starts_with('-') && !a.starts_with("--") && a.contains('f')) || a.starts_with("/dev/")) { out.push(Ask::Delete); },
        "uniq" => if words().count() > 1 { out.push(Ask::Delete); },
        "tree" => if starts("-o") { out.push(Ask::Delete); },
        "rg" if starts("--pre") || starts("--hostname-bin") => return every(),
        // GNU accepts shortened long options.
        "sort" if starts("--co") => return every(),
        "sort" => if long(&args, "--output") || args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('o')) { out.push(Ask::Delete); },
        "man" if starts("-P") || starts("--pager") => return every(),
        "tar" => {
            if ["--to-command", "--checkpoint-action", "--use-compress-program", "--rsh-command", "--info-script", "--new-volume-script"].iter().any(|option| long(&args, option)) || starts("-I") || starts("-F") { return every(); }
            if long(&args, "--remove-files") { out.push(Ask::Delete); }
        }
        "zip" => {
            if starts("-TT") || starts("--unzip-command") { return every(); }
            if has("-m") || has("--move") { out.push(Ask::Delete); }
        }
        "sed" | "gsed" => if !plain_sed(&args) { return every(); },
        "rsync" => {
            if starts("-e") || starts("--rsh") || starts("--rsync-path") { return every(); }
            if words().any(|a| a.contains(':')) { out.push(Ask::Send); }
            if starts("--del") || has("--remove-source-files") { out.push(Ask::Delete); }
        }
        "openssl" if has("s_client") || has("s_server") => out.push(Ask::Send),
        "diskutil" if args.iter().any(|a| { let a = a.to_lowercase(); a.starts_with("erase") || a.starts_with("zero") || a.starts_with("delete") || a == "secureerase" || a == "partitiondisk" }) => out.push(Ask::Delete),
        "defaults" | "security" | "tmutil" if args.iter().any(|a| a.starts_with("delete")) => out.push(Ask::Delete),
        "npm" | "pnpm" | "yarn" | "bun" => {
            if words().any(|a| matches!(a, "exec" | "x" | "dlx" | "create" | "init" | "explore")) { return every(); }
            if words().any(|a| matches!(a, "publish" | "unpublish" | "deprecate" | "owner" | "access" | "token" | "dist-tag" | "login" | "adduser")) { out.push(Ask::Send); }
            if has("unpublish") { out.push(Ask::Delete); }
            words().for_each(|a| risky_name(a, &mut out));
        }
        "make" | "gmake" | "just" | "task" | "rake" | "gradle" | "gradlew" | "mvn" | "ninja" | "cmake" | "tox" | "nox" | "invoke" => {
            if starts("--eval") || words().any(|a| a.contains('=')) || (name == "cmake" && (has("-P") || has("-E"))) { return every(); }
            words().for_each(|a| risky_name(a, &mut out));
        }
        "cargo" => {
            if starts("--config") || starts("-Z") { return every(); }
            match words().find(|a| !a.starts_with('+')) {
                Some("publish" | "yank" | "owner" | "login") => out.push(Ask::Send),
                Some("build" | "check" | "test" | "clippy" | "fmt" | "doc" | "bench" | "metadata" | "tree" | "update" | "add" | "remove" | "fetch" | "version" | "search" | "clean" | "nextest") | None => {}
                Some(_) => return every(),
            }
        }
        "go" => if !matches!(words().next(), Some("build" | "test" | "vet" | "fmt" | "mod" | "version" | "env" | "list" | "doc") | None) || starts("-exec") || starts("-toolexec") { return every(); },
        "gem" | "twine" | "poetry" | "uv" | "hatch" | "flit" | "pip" | "vsce" | "pod" | "dotnet" => {
            if has("run") || has("exec") || has("shell") { return every(); }
            if name == "twine" || words().any(|a| matches!(a, "publish" | "push" | "yank" | "owner" | "upload")) { out.push(Ask::Send); }
        }
        "docker" | "podman" | "nerdctl" => {
            if starts("-H") || starts("--host") || starts("--context") { return every(); }
            let mut words = words();
            let (first, second) = (words.next(), words.next());
            match (first, second) {
                (Some("push" | "login"), _) => out.push(Ask::Send),
                (Some("rm" | "rmi" | "prune"), _) | (Some("volume" | "system" | "image" | "container" | "network" | "builder"), Some("rm" | "prune")) => out.push(Ask::Delete),
                (Some("compose"), Some("down")) => if has("-v") || has("--volumes") { out.push(Ask::Delete); },
                (Some("ps" | "images" | "logs" | "inspect" | "version" | "info" | "stats" | "top" | "port" | "build" | "pull"), _)
                | (Some("volume" | "system" | "image" | "container" | "network"), Some("ls" | "inspect" | "df"))
                | (Some("compose"), Some("ps" | "logs" | "config")) => {}
                _ => return every(),
            }
        }
        // A program nobody listed could do anything.
        _ => if !(PLAIN.contains(&name) || DELETERS.contains(&name) || NETWORK.contains(&name) || CLOUD.contains(&name)
            || BROWSERS.contains(&name) || name.starts_with("mkfs") || name.starts_with("newfs") || !out.is_empty()) { return every(); },
    }
    out
}

/// A script or target name that says what it does.
fn risky_name(word: &str, out: &mut Vec<Ask>) {
    for part in word.to_lowercase().split([':', '-', '_', '.', '/']) {
        if matches!(part, "publish" | "deploy" | "release" | "push" | "upload" | "send" | "ship") { out.push(Ask::Send); }
        if matches!(part, "purge" | "destroy" | "prune" | "wipe") { out.push(Ask::Delete); }
    }
}

/// Only line printing and plain substitution; sed can also write files and run programs.
fn plain_sed(args: &[&str]) -> bool {
    // Together these leave a file with only the lines printed.
    if args.contains(&"-n") && args.contains(&"-i") { return false; }
    let mut script_seen = false;
    for arg in args {
        if arg.starts_with('-') {
            if !matches!(*arg, "-n" | "-E" | "-r" | "-i" | "-e") { return false; }
            continue;
        }
        if script_seen { continue; }
        script_seen = true;
        let print = arg.strip_suffix('p').is_some_and(|range| range.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '$'));
        let substitute = arg.strip_prefix('s').and_then(|rest| {
            let delimiter = rest.chars().next().filter(|c| matches!(c, '/' | '|' | '#' | ','))?;
            let parts: Vec<&str> = rest[1..].split(delimiter).collect();
            (parts.len() == 3 && !arg.contains(['\\', ';', '\n'])).then(|| parts[2].chars().all(|c| matches!(c, 'g' | 'i' | 'I' | 'p') || c.is_ascii_digit()))
        }).unwrap_or(false);
        if !print && !substitute { return false; }
    }
    // A script given after -e more than once would slip past the first check.
    script_seen && args.iter().filter(|a| **a == "-e").count() < 2
}

fn git(args: &[&str]) -> Vec<Ask> {
    let every = || EVERY.to_vec();
    let mut rest = args;
    // Global options come first; settings given here can name programs to run.
    while let Some(flag) = rest.first().filter(|a| a.starts_with('-')) {
        match *flag {
            "-C" | "--git-dir" | "--work-tree" | "--namespace" => rest = rest.get(2..).unwrap_or_default(),
            "--no-pager" | "-P" | "-p" | "--paginate" | "--bare" | "--literal-pathspecs" | "--no-optional-locks" => rest = &rest[1..],
            "--version" | "--help" => return vec![],
            flag if flag.starts_with("--git-dir=") || flag.starts_with("--work-tree=") => rest = &rest[1..],
            _ => return every(),
        }
    }
    let Some((sub, rest)) = rest.split_first() else { return every() };
    let has = |word: &str| rest.contains(&word);
    // Git accepts shortened long options.
    let long = |option: &str| long(rest, option);
    // Short flags can be bundled: -fd, -Df.
    let short = |letter: char| rest.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(letter));
    let mut out = Vec::new();
    match *sub {
        "push" | "send-pack" | "http-push" => {
            out.push(Ask::Send);
            if long("--delete") || long("--mirror") || long("--prune") || long("--force") || rest.iter().any(|a| a.starts_with("--force")) || short('d') || short('f') || rest.iter().any(|a| a.starts_with(':') || a.starts_with('+')) { out.push(Ask::Delete); }
            if long("--receive-pack") || long("--exec") || rest.iter().any(|a| a.contains("::")) { return every(); }
        }
        "send-email" | "svn" => out.push(Ask::Send),
        "clean" => if !(has("-n") || has("--dry-run")) { out.push(Ask::Delete); },
        "rm" | "prune" | "gc" => if *sub != "gc" || long("--prune") { out.push(Ask::Delete); },
        "branch" => if short('d') || short('D') || short('M') || short('C') || short('f') || long("--delete") || long("--force") { out.push(Ask::Delete); },
        "tag" => if short('d') || short('f') || long("--delete") || long("--force") { out.push(Ask::Delete); },
        "stash" => if has("drop") || has("clear") { out.push(Ask::Delete); },
        "reflog" => if has("expire") || has("delete") { out.push(Ask::Delete); },
        "reset" => if long("--hard") || long("--merge") || long("--keep") { out.push(Ask::Delete); },
        // `git checkout notes` changes branch or throws away edits to a file of that
        // name, and the words don't say which. Only a new branch is plain; to change
        // to one that exists there is `git switch`.
        "checkout" => if !(has("-b") || long("--orphan")) || short('f') || long("--force") || has("--") || short('B') { out.push(Ask::Delete); },
        "switch" => if short('f') || short('C') || long("--force") || long("--force-create") || long("--discard-changes") { out.push(Ask::Delete); },
        "restore" => if !has("--staged") || long("--worktree") || short('W') { out.push(Ask::Delete); },
        "worktree" => if has("remove") || has("prune") { out.push(Ask::Delete); },
        "update-ref" => if short('d') { out.push(Ask::Delete); },
        "rebase" => if short('x') || long("--exec") { return every(); },
        "fetch" | "pull" | "clone" | "ls-remote" => {
            if rest.iter().any(|a| a.contains("::") || *a == "-u" || *a == "-c") || long("--upload-pack") || long("--config") { return every(); }
            // An address spelled out here can carry data to whoever owns it.
            if rest.iter().any(|a| a.contains("://") || a.contains('@')) { out.push(Ask::Send); }
        }
        "grep" => if rest.iter().any(|a| a.starts_with("-O")) || long("--open-files-in-pager") { return every(); },
        "config" => {
            let names = |words: &[&str]| rest.iter().any(|a| { let a = a.to_lowercase(); words.iter().any(|word| a.contains(word)) });
            if names(&["alias", "hook", "pager", "command", "program", "editor", "external", "textconv", "fsmonitor", "helper", "driver", "include"]) { return every(); }
            let reads = rest.first().is_some_and(|a| matches!(*a, "get" | "list" | "-l" | "--list") || a.starts_with("--get"));
            if !reads && names(&["remote", "url", "proxy"]) { out.push(Ask::Send); }
        }
        "diff" | "show" | "log" => {
            if long("--ext-diff") { return every(); }
            if long("--output") { out.push(Ask::Delete); }
        }
        // Where later pushes go.
        "remote" => if ["add", "set-url", "rename", "remove", "rm"].iter().any(|word| has(word)) { out.push(Ask::Send); },
        "mv" => if short('f') || long("--force") { out.push(Ask::Delete); },
        "status" | "add" | "commit" | "merge" | "rev-parse" | "ls-files" | "describe" | "blame" | "init" | "apply" | "am"
        | "cherry-pick" | "revert" | "shortlog" | "cat-file" | "ls-tree" | "merge-base" | "rev-list" | "for-each-ref" | "symbolic-ref" | "version" => {}
        // Anything else may be a saved shortcut that runs a shell.
        _ => return every(),
    }
    out
}

fn gh(args: &[&str]) -> Vec<Ask> {
    let mut words = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip { skip = false; continue; }
        if matches!(*arg, "-R" | "--repo") { skip = true; continue; }
        if !arg.starts_with('-') { words.push(*arg); }
    }
    let has = |word: &str| args.contains(&word);
    let mut out = Vec::new();
    if has("--web") || has("-w") { out.extend([Ask::Browser, Ask::Send]); }
    let group = words.first().copied().unwrap_or("");
    let action = words.get(1).copied().unwrap_or("");
    let reads = match group {
        "" => has("--version") || has("--help"),
        "pr" => matches!(action, "view" | "list" | "status" | "diff" | "checks"),
        "issue" => matches!(action, "view" | "list" | "status"),
        "repo" | "release" | "workflow" | "gist" => matches!(action, "view" | "list"),
        "run" => matches!(action, "view" | "list" | "watch"),
        "label" => action == "list",
        "search" | "status" => true,
        "auth" => action == "status" && !has("--show-token") && !has("-t"),
        "api" => !args.iter().enumerate().any(|(i, a)| {
            let method = a.strip_prefix("--method=").or_else(|| a.strip_prefix("-X").filter(|m| !m.is_empty()))
                .or_else(|| matches!(*a, "-X" | "--method").then(|| args.get(i + 1).copied().unwrap_or("")));
            method.is_some_and(|m| !m.eq_ignore_ascii_case("GET"))
                || ["-f", "-F", "--field", "--raw-field", "--input", "--hostname"].iter().any(|flag| a.starts_with(flag))
                // A whole address can be any site's.
                || a.contains("://")
        }),
        // An unknown word may be a saved shortcut or an add-on.
        "alias" | "extension" | "config" | "secret" | "variable" | "ssh-key" | "gpg-key" | "codespace" | "cache" | "project" | "ruleset" | "org" | "browse" => false,
        _ => return EVERY.to_vec(),
    };
    if matches!(group, "alias" | "extension" | "codespace") && action != "list" { return EVERY.to_vec(); }
    if !reads {
        out.push(Ask::Send);
        if action == "delete" || group == "delete" || args.iter().any(|a| a.eq_ignore_ascii_case("DELETE") || a.eq_ignore_ascii_case("-XDELETE") || *a == "--delete-branch" || (group == "pr" && action == "merge" && *a == "-d")) { out.push(Ask::Delete); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_shells_and_unknown_programs_count_as_everything() {
        for text in ["sudo ls", "env rm x", "/usr/bin/xargs rm", "bash run", "python3 x.py", "./ls", "mytool --help",
            "taskset 1 rm x", "systemctl stop x", "defaults write a b c", "git myalias", "echo a; rm b",
            "ls-2", "git-9 status", "rg --hostname-bin x y", "sort --compress-prog x", ""] {
            assert_eq!(line(text), EVERY.to_vec(), "{text}");
        }
    }

    #[test]
    fn shortened_options_are_read_as_the_whole_ones() {
        for text in ["git rebase --ex make main", "git rebase --exe=make main", "git push --rec=x origin", "git clone --upl=x u", "tar xf a --to-comm=x", "git grep --open-f=x y", "git log --ext"] {
            assert_eq!(line(text), EVERY.to_vec(), "{text}");
        }
        for text in ["git reset --har", "git branch --del old", "git tag --del v1", "git switch --disc main", "git checkout --forc -b x", "git push --del origin x", "git push --mir origin", "git gc --pru=now"] {
            assert!(line(text).contains(&Ask::Delete), "{text}");
        }
    }

    #[test]
    fn a_checkout_that_could_throw_away_edits_is_held() {
        for text in ["git checkout src/a.rs", "git checkout notes", "git checkout main src/a.rs", "git checkout HEAD~1 -- a", "git checkout ."] {
            assert!(line(text).contains(&Ask::Delete), "{text}");
        }
        for text in ["git checkout -b feature", "git checkout -b feature main", "git switch main", "git switch -c feature", "git rebase main", "git log --stat", "git status", "git reset --soft main", "git fetch origin main"] {
            assert!(!line(text).contains(&Ask::Delete), "{text}");
        }
    }

    #[test]
    fn commands_that_run_replace_or_send_through_a_side_door_are_held() {
        for text in ["cargo run", "node --test x.js", "node x.test.js", "sed -i -n 999999p notes.md", "sed -n -i 1p notes.md", "git config include.path x"] {
            assert_eq!(line(text), EVERY.to_vec(), "{text}");
        }
        for text in ["cp /dev/null notes.md", "cp -rf a b", "mv notes.md /dev/null", "mv --force a b", "ln -sf a b", "git mv -f a b", "sort -o notes.md x", "uniq a b", "git diff --output=notes.md", "find . -fprint notes.md"] {
            assert!(line(text).contains(&Ask::Delete), "{text}");
        }
        for text in ["git remote set-url origin x", "git remote add other x", "git config remote.origin.url x", "gh api https://example.com/x"] {
            assert!(line(text).contains(&Ask::Send), "{text}");
        }
        for text in ["cargo test", "node --test", "node --test tests/a.test.mjs", "node --check x.js", "cp a b", "mv a b", "git mv a b", "sed -n 1,5p a", "sed -i s/a/b/ x", "sort a", "uniq a",
            "git remote -v", "git remote show", "git config --get remote.origin.url", "git config user.name x", "git diff --stat", "gh api repos/a/b", "npm run build", "make all"] {
            let asks = line(text);
            assert!(!asks.contains(&Ask::Delete) && !asks.contains(&Ask::Send), "{text}: {asks:?}");
        }
    }

    #[test]
    fn listed_programs_keep_narrow_exceptions() {
        assert_eq!(special(&["ls".into()]), vec![]);
        assert_eq!(special(&["md5".into(), "x".into()]), vec![]);
        assert_eq!(special(&["rm".into(), "x".into()]), vec![Ask::Delete]);
        assert_eq!(special(&["curl".into(), "a.test".into()]), vec![Ask::Send]);
    }
}
