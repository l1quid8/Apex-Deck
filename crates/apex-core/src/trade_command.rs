//! Which shell commands place, change or close a trade.
//!
//! An agent can trade without a trading tool: `curl` to a broker's order
//! address, a broker's own command-line program, or a script. This reads the
//! command, and the script it runs when that can be opened, for the same
//! signs `trade` looks for in tool calls. Like `trade`, it only adds a card.
//!
//! It is a reader, not a shell. `trade_script` follows a script into the
//! files beside it. What neither can see: a program whose name says nothing,
//! a script fetched from the web as it runs, and words typed into a program
//! that is already running.

use crate::trade::{is_trade, places_a_trade};
use crate::trade_script::{self, Language};

/// Reads the script a command runs, if it can be opened.
pub type ReadScript<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Commands inside commands are followed this far: `bash -c "sh x.sh"`.
const DEPTH: usize = 6;

/// Programs that only read, build or move files here. Their arguments name
/// files and branches, so `git switch trade-card` isn't a trade.
const ORDINARY: &[&str] = &[
    "git", "gh", "hub", "jj", "svn", "grep", "egrep", "fgrep", "rg", "ag", "fd", "find", "cat", "bat", "less", "more", "head", "tail", "ls", "eza", "tree",
    "sed", "awk", "gawk", "cut", "sort", "uniq", "wc", "tr", "diff", "cmp", "patch", "jq", "yq", "echo", "printf", "true", "false", "test", "[", "[[", "cd", "pushd",
    "popd", "pwd", "mkdir", "rmdir", "touch", "cp", "mv", "rm", "ln", "chmod", "chown", "stat", "file", "du", "df", "tar", "zip", "unzip", "gzip", "export", "unset", "set",
    "alias", "which", "type", "man", "vim", "vi", "nvim", "nano", "emacs", "code", "cursor", "open", "rustc", "rustfmt", "rustup", "gcc", "clang", "cmake",
    "tsc", "eslint", "prettier", "vitest", "jest", "mocha", "pytest", "ruff", "black", "mypy", "pip", "pip3", "brew", "apt", "apt-get", "docker", "podman", "kubectl", "helm",
    "terraform", "tmux", "screen", "ps", "kill", "pkill", "pgrep", "lsof", "sleep", "wait", "date", "tee", "basename", "dirname", "realpath", "readlink", "md5sum", "shasum",
    "sha256sum", "psql", "sqlite3", "mysql", "redis-cli", "ssh-keygen", "rsync", "scp", "sftp", "adb", "xcodebuild", "for", "while", "if", "case", "function", "return", "exit",
    "local", "read", "declare", "new-item", "get-content", "set-content", "get-childitem", "select-string", "remove-item", "copy-item", "move-item", "write-output", "write-host", "dir",
];
/// Words in front of the program that runs.
const WRAPPERS: &[&str] = &["sudo", "doas", "env", "nohup", "time", "timeout", "gtimeout", "nice", "caffeinate", "stdbuf", "command", "builtin", "exec", "xargs", "watch", "setsid",
    "npx", "bunx", "uvx", "pipx", "then", "do", "else", "!", "{", "&", "start"];
const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "ksh", "fish", "eval", "source", ".", "powershell", "pwsh", "cmd"];
const INTERPRETERS: &[&str] = &["python", "python2", "python3", "py", "node", "nodejs", "deno", "bun", "tsx", "ts-node", "ruby", "perl", "php", "osascript", "Rscript", "julia", "lua"];
/// Programs that run a named task: `npm run place-order`, `make buy`.
const RUNNERS: &[&str] = &["npm", "pnpm", "yarn", "make", "just", "task", "cargo", "go", "uv", "poetry", "rake", "invoke", "gradle", "dotnet"];
const HTTP: &[&str] = &["curl", "wget", "http", "https", "xh", "httpie", "curlie", "grpcurl", "websocat", "wscat", "invoke-restmethod", "invoke-webrequest", "irm", "iwr"];
/// What makes a subcommand a lookup: `alpaca order list`.
const LOOKS: &[&str] = &["list", "ls", "get", "show", "status", "view", "search", "history", "help", "info", "describe", "fetch", "watch", "logs", "book", "stats", "test", "tests", "lint", "build"];
const ACTS: &[&str] = &["buy", "sell", "place", "submit", "cancel", "close", "create", "modify", "replace", "execute", "short", "long"];

/// Whether running `command` places, changes or closes a trade.
pub fn is_trade_command(command: &str, read: ReadScript<'_>) -> bool {
    shell(command, read, DEPTH)
}

pub(crate) fn shell(text: &str, read: ReadScript<'_>, depth: usize) -> bool {
    if depth == 0 {
        return false;
    }
    // `cd bot && python x.py` runs `bot/x.py`.
    let mut folder = String::new();
    let parts = split(text);
    parts.iter().enumerate().any(|(at, part)| {
        if part.words[0] == "cd" {
            if let Some(to) = part.words[1..].iter().find(|word| !word.starts_with('-')) {
                folder = inside(&folder, to);
            }
            return false;
        }
        let read = |file: &str| read(&inside(&folder, file));
        runs_a_trade(part, &read, depth) || (part.piped && piped_trades(&parts[..=at], &read, depth))
    })
}

/// Whether a shell or interpreter at the end of a pipe is given a trade to
/// run: `echo ... | base64 -d | sh`.
fn piped_trades(parts: &[Part], read: ReadScript<'_>, depth: usize) -> bool {
    let Some((last, front)) = parts.split_last() else { return false };
    let words = unwrapped(&last.words);
    let Some(first) = words.first() else { return false };
    let name = program(first);
    // With a file or code of its own, it reads what it is given as data.
    if words[1..].iter().any(|word| !word.starts_with('-') || matches!(word.as_str(), "-c" | "-e" | "-m")) {
        return false;
    }
    let shells = SHELLS.contains(&name.as_str());
    let language = Language::of(&name, "");
    if !shells && !is_interpreter(&name) {
        return false;
    }
    let from = front.iter().rposition(|part| !part.piped).unwrap_or(0);
    match printed(&front[from..], read) {
        Printed::Text(text) if shells => shell(&text, read, depth - 1),
        Printed::Text(text) => trade_script::runs_a_trade(&text, "", language, read, depth - 1),
        Printed::Hidden => true,
        Printed::Unknown => false,
    }
}

/// What a pipe hands on, as far as it can be read without running it.
enum Printed {
    Text(String),
    /// Decoded from something that can't be read here.
    Hidden,
    Unknown,
}

fn printed(parts: &[Part], read: ReadScript<'_>) -> Printed {
    let mut out = Printed::Unknown;
    for part in parts {
        let words = unwrapped(&part.words);
        let Some(first) = words.first() else { return Printed::Unknown };
        let args = &words[1..];
        let given = |out: Printed| if part.given.is_empty() { out } else { Printed::Text(part.given.clone()) };
        let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
        out = match program(first).as_str() {
            "echo" => Printed::Text(args.iter().filter(|arg| !matches!(arg.as_str(), "-n" | "-e" | "-ne" | "-en")).cloned().collect::<Vec<_>>().join(" ")),
            "printf" => Printed::Text(args.join("\n").trim_start_matches("%s\n").replace("\\n", "\n")),
            "cat" => match args.iter().find(|arg| !arg.starts_with('-')) {
                Some(file) => read(file).map_or(Printed::Unknown, Printed::Text),
                None => given(out),
            },
            name @ ("base64" | "gbase64" | "openssl" | "xxd") => {
                let decodes = match name { "openssl" => has(&["-d"]) && has(&["base64", "enc"]), "xxd" => args.iter().any(|arg| arg.starts_with("-r")), _ => has(&["-d", "-D", "--decode", "-di"]) };
                if !decodes {
                    return Printed::Unknown;
                }
                let file = args.iter().find(|arg| !arg.starts_with('-') && !matches!(arg.as_str(), "base64" | "enc")).and_then(|file| read(file));
                let text = match given(out) { Printed::Text(text) => Some(text), _ => file };
                match text.and_then(|text| if name == "xxd" { trade_script::hex(&text) } else { trade_script::base64(&text) }) {
                    Some(text) => Printed::Text(text),
                    None => Printed::Hidden,
                }
            }
            "tr" | "tee" | "rev" => out,
            _ => Printed::Unknown,
        };
    }
    out
}

/// What the substitutions in a text to be run would put there, if one of
/// them decodes something: `bash -c "$(echo ... | base64 -d)"`.
fn substituted(text: &str, read: ReadScript<'_>, depth: usize) -> bool {
    substitutions(text).iter().any(|inner| {
        let parts = split(inner);
        parts.iter().any(|part| part.words.iter().any(|word| matches!(program(word).as_str(), "base64" | "gbase64" | "openssl" | "xxd")))
            && match printed(&parts, read) {
                Printed::Text(text) => shell(&text, read, depth - 1),
                Printed::Hidden => true,
                Printed::Unknown => false,
            }
    })
}

fn is_interpreter(name: &str) -> bool {
    INTERPRETERS.iter().any(|entry| entry.eq_ignore_ascii_case(name)) || INTERPRETERS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'))
}

/// `file` as seen from `folder`, both as written in the command.
fn inside(folder: &str, file: &str) -> String {
    let whole = file.starts_with(['/', '\\', '~']) || file.as_bytes().get(1) == Some(&b':');
    if folder.is_empty() || whole { file.to_string() } else { format!("{}/{file}", folder.trim_end_matches('/')) }
}

/// One simple command, and the text it is given with `<<`.
#[derive(Default, Debug)]
struct Part {
    words: Vec<String>,
    given: String,
    /// It reads what the one before it prints.
    piped: bool,
}

/// The program a command runs, without `sudo`, `X=1` and the like in front.
fn unwrapped(mut words: &[String]) -> &[String] {
    loop {
        let Some(first) = words.first() else { return words };
        let name = program(first);
        let assigns = first.split_once('=').is_some_and(|(key, _)| !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_'));
        // `sudo -u name` and `xargs -n 1` take a value.
        if matches!(first.as_str(), "-u" | "-g" | "-n" | "-k" | "-s" | "-I" | "-P" | "-L") {
            words = &words[2.min(words.len())..];
        } else if assigns || WRAPPERS.contains(&name.as_str()) || first.starts_with('-') || first.starts_with(|c: char| c.is_ascii_digit()) {
            words = &words[1..];
        } else {
            return words;
        }
    }
}

fn runs_a_trade(part: &Part, read: ReadScript<'_>, depth: usize) -> bool {
    // What a command substitutes runs too: `x=$(curl ...)`.
    if part.words.iter().any(|word| substitutions(word).iter().any(|inner| shell(inner, read, depth - 1))) {
        return true;
    }
    let words = unwrapped(&part.words);
    if words.is_empty() {
        return false;
    }
    let name = program(&words[0]);
    let args = &words[1..];
    let is = |list: &[&str]| list.iter().any(|entry| entry.eq_ignore_ascii_case(&name));
    if is(ORDINARY) {
        // `find -exec` is the one that runs something else.
        return name == "find" && args.iter().position(|arg| arg.starts_with("-exec")).is_some_and(|at| {
            depth > 1 && runs_a_trade(&Part { words: args[at + 1..].to_vec(), ..Part::default() }, read, depth - 1)
        });
    }
    if is(HTTP) {
        return sends_a_trade(&name, args, &part.given);
    }
    if is(SHELLS) {
        let inline = args.iter().position(|arg| matches!(arg.to_ascii_lowercase().as_str(), "/c" | "/k" | "-command") || (arg.starts_with('-') && !arg.starts_with("--") && arg.ends_with('c')));
        // PowerShell takes any start of `-EncodedCommand`.
        if let Some(pair) = args.windows(2).find(|pair| matches!(name.as_str(), "powershell" | "pwsh") && pair[0].len() > 1 && (pair[0].eq_ignore_ascii_case("-ec") || "-encodedcommand".starts_with(&pair[0].to_ascii_lowercase()))) {
            return trade_script::powershell(&pair[1]).is_none_or(|text| shell(&text, read, depth - 1));
        }
        if let Some(at) = inline {
            let text = args[at + 1..].join(" ");
            return shell(&text, read, depth - 1) || substituted(&text, read, depth);
        }
        if name == "eval" {
            let text = args.join(" ");
            return shell(&text, read, depth - 1) || substituted(&text, read, depth);
        }
        return shell(&part.given, read, depth - 1) || args.iter().find(|arg| !arg.starts_with('-')).is_some_and(|file| {
            names_it(file) || read(file).is_some_and(|text| shell(&text, read, depth - 1))
        });
    }
    // `bun run go` is a named task, `bun x.js` a script.
    let tasks = matches!(name.as_str(), "bun" | "deno") && args.first().is_some_and(|verb| verb == "run" || verb == "task");
    if tasks && task_trades(&name, args, read, depth) {
        return true;
    }
    if is_interpreter(&name) {
        return interprets(&name, args, &part.given, read, depth);
    }
    if is(RUNNERS) {
        if task_trades(&name, args, read, depth) {
            return true;
        }
        // `uv run python x.py` and `go run ./x` carry a program of their own.
        let rest: Vec<String> = args.iter().skip_while(|arg| arg.starts_with('-')).cloned().collect();
        let Some(verb) = rest.first() else { return false };
        if matches!(verb.as_str(), "run" | "exec" | "run-script" | "x" | "dlx") {
            let inner = Part { words: rest[1..].iter().filter(|arg| !matches!(arg.as_str(), "--bin" | "--example" | "-p" | "--package" | "--" | "--release" | "-q")).cloned().collect(), given: part.given.clone(), piped: false };
            return depth > 1 && runs_a_trade(&inner, read, depth - 1);
        }
        return matches!(name.as_str(), "make" | "just" | "task" | "yarn" | "pnpm" | "rake" | "invoke") && names_it(verb);
    }
    // A script run by its own path.
    if words[0].contains(['/', '\\']) || words[0].contains(".") {
        if names_it(&words[0]) {
            return true;
        }
        if let Some(text) = read(&words[0]).filter(|text| text.starts_with("#!")) {
            let line = text.lines().next().unwrap_or_default();
            let trades = if SHELLS.iter().any(|shell| line.ends_with(shell) && shell.len() > 1) { shell(&text, read, depth - 1) } else {
                trade_script::runs_a_trade(&text, &words[0], Language::of(&program(line.split_whitespace().last().unwrap_or_default().trim_start_matches("#!")), &words[0]), read, depth - 1)
            };
            if trades {
                return true;
            }
        }
    }
    subcommand_trades(&name, args)
}

/// `robinhood buy AAPL 10`, `alpaca order submit`, `place-order --qty 1`.
fn subcommand_trades(name: &str, args: &[String]) -> bool {
    let plain = |word: &&String| word.starts_with(|c: char| c.is_ascii_alphabetic()) && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'));
    let verbs: Vec<String> = args.iter().take_while(|arg| !arg.starts_with('-')).filter(plain).take(3).map(|word| word.to_ascii_lowercase()).collect();
    if !verbs.iter().any(|verb| ACTS.contains(&verb.as_str())) && verbs.iter().any(|verb| LOOKS.contains(&verb.as_str())) {
        return false;
    }
    // Each word by itself, then together: `position close`.
    names_it(name) || verbs.iter().any(|verb| names_it(verb)) || (verbs.len() > 1 && names_it(&verbs.join("_")))
        || args.windows(2).any(|pair| pair[0].trim_start_matches('-') == "side" && pair[0].starts_with('-') && matches!(pair[1].to_ascii_lowercase().as_str(), "buy" | "sell" | "long" | "short"))
        || args.iter().any(|arg| matches!(arg.to_ascii_lowercase().as_str(), "--side=buy" | "--side=sell" | "--side=long" | "--side=short" | "--buy" | "--sell"))
}

/// A file, target or subcommand whose name says it trades.
fn names_it(word: &str) -> bool {
    let file = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let stem = match file.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() && end.len() <= 4 => stem,
        _ => file,
    };
    // A test of trading code doesn't trade.
    let tests = stem.split(['_', '-', '.']).any(|part| matches!(part, "test" | "tests" | "spec" | "mock"));
    // `_baseOrderBy.js` sorts.
    !tests && !ordered(stem) && is_trade(stem, &serde_json::Value::Null)
}

/// `python -c "..."`, `python - <<EOF`, `python -m bot.buy`, `node x.js`.
fn interprets(name: &str, args: &[String], given: &str, read: ReadScript<'_>, depth: usize) -> bool {
    let trades = |text: &str, file: &str| trade_script::runs_a_trade(text, file, Language::of(name, file), read, depth - 1);
    if trades(given, "") {
        return true;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-c" | "-e" | "-p" | "-pe" | "-r" | "--eval" | "--print" | "eval" => return args.next().is_some_and(|code| trades(code, "")),
            "-m" => return args.next().is_some_and(|module| {
                let last = module.rsplit('.').next().unwrap_or(module);
                !matches!(module.as_str(), "pytest" | "unittest" | "pip" | "venv") && (names_it(last) || [format!("{}.py", module.replace('.', "/")), format!("{}/__main__.py", module.replace('.', "/"))].iter().any(|file| read(file).is_some_and(|text| trades(&text, file))))
            }),
            "-" => return false,
            "run" => {}
            flag if flag.starts_with('-') => {}
            file => {
                let rest: Vec<String> = args.cloned().collect();
                return names_it(file) || read(file).is_some_and(|text| trades(&text, file)) || subcommand_trades("", &rest);
            }
        }
    }
    false
}

/// A task by name, read where it is written: `npm run go`, `make`, `just go`.
/// A test of trading code doesn't trade, so `test` isn't opened.
fn task_trades(name: &str, args: &[String], read: ReadScript<'_>, depth: usize) -> bool {
    let mut plain = args.iter().filter(|arg| !arg.starts_with('-') && !arg.contains('='));
    let first = plain.next().map(String::as_str);
    let run = |text: &str| shell(text, read, depth - 1);
    match name {
        "npm" | "pnpm" | "yarn" | "bun" | "deno" => {
            let task = match first {
                Some("run" | "run-script" | "task") => plain.next().map(String::as_str),
                Some("start" | "restart" | "stop") => first,
                // `yarn go` runs a script, and `npm go` doesn't.
                _ if matches!(name, "pnpm" | "yarn") => first,
                _ => None,
            };
            let Some(task) = task.filter(|task| !task.split([':', '-', '_']).any(|part| part == "test" || part == "tests")) else { return false };
            let Some(scripts) = read("package.json").and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).map(|package| package["scripts"].clone()) else { return false };
            [format!("pre{task}"), task.to_string(), format!("post{task}")].iter().any(|name| scripts[name.as_str()].as_str().is_some_and(run))
        }
        "make" | "just" => {
            let files: &[&str] = if name == "make" { &["GNUmakefile", "makefile", "Makefile"] } else { &["justfile", "Justfile", ".justfile"] };
            let Some(text) = files.iter().find_map(|file| read(file)) else { return false };
            recipe(&text, first).iter().any(|line| run(line))
        }
        _ => false,
    }
}

/// The lines `make` or `just` runs for a target and what it needs first. With
/// no target, the first one.
fn recipe(text: &str, target: Option<&str>) -> Vec<String> {
    let mut targets: Vec<(Vec<&str>, Vec<&str>, Vec<String>)> = Vec::new();
    let mut reading = false;
    for line in text.lines() {
        if line.starts_with([' ', '\t']) {
            if reading {
                let line = line.trim_start().trim_start_matches(['@', '-', '+']);
                targets.last_mut().expect("reading one").2.push(line.to_string());
            }
        } else if let Some((names, needs)) = line.split_once(':').filter(|(names, needs)| !names.is_empty() && !names.starts_with(['#', '.']) && !needs.starts_with('=') && !needs.starts_with(":=")) {
            targets.push((names.split_whitespace().collect(), needs.split_whitespace().collect(), Vec::new()));
            reading = true;
        } else if !line.trim().is_empty() {
            reading = false;
        }
    }
    let mut wanted: Vec<&str> = target.or_else(|| targets.first().and_then(|(names, _, _)| names.first().copied())).into_iter().collect();
    let mut lines = Vec::new();
    let mut at = 0;
    while let Some(name) = wanted.get(at).copied() {
        at += 1;
        for (_, needs, recipe) in targets.iter().filter(|(names, _, _)| names.contains(&name)) {
            lines.extend(recipe.iter().cloned());
            let more: Vec<&str> = needs.iter().copied().filter(|need| !wanted.contains(need)).collect();
            wanted.extend(more);
        }
    }
    lines
}

/// Whether a function's name is about the order of things: `setOrder`,
/// `placeInOrder`, `baseOrderBy`. An order for the market says what is done
/// with it: `submit_order`, `createMarketOrder`, `order_target`.
fn arranges(name: &str) -> bool {
    const DONE: &[&str] = &["place", "submit", "create", "cancel", "modify", "execute", "amend", "replace", "close", "send", "post", "new", "market", "limit", "stop", "bracket", "buy", "sell",
        "target", "value", "percent", "shares", "trade", "trades"];
    let words = crate::trade::words(name);
    words.iter().any(|word| word == "order") && (ordered(name) || !words.iter().any(|word| DONE.contains(&word.as_str()) || (word != "order" && is_trade(word, &serde_json::Value::Null))))
}

/// `orderBy` and `inOrder`.
fn ordered(name: &str) -> bool {
    crate::trade::words(name).windows(2).any(|pair| (pair[0] == "order" && pair[1] == "by") || (pair[0] == "in" && pair[1] == "order"))
}

/// Whether code calls something that trades. A definition isn't a call, and
/// neither is a comment.
pub(crate) fn code_trades(code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    let mut posts = false;
    let mut address = false;
    for line in code.lines() {
        let line = line.trim_start();
        if line.starts_with(['#', '*']) || line.starts_with("//") {
            continue;
        }
        let mut from = 0;
        for (at, _) in line.match_indices('(') {
            let front = &line[from..at];
            from = at + 1;
            let name: String = front.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
            let before = front[..front.len() - name.len()].trim_end();
            let defines = ["def", "function", "fn", "func", "class"].iter().any(|word| before.ends_with(word));
            let method = before.ends_with('.');
            // `order(...)` alone also sorts, so a bare word needs a client.
            if !defines && name.len() > 2 && (name.contains('_') || name.chars().any(char::is_uppercase) || method) && !matches!(name.as_str(), "order" | "orders") && is_trade(&name, &serde_json::Value::Null) && !arranges(&name) {
                return true;
            }
            if method && name == "order" && ["exchange", "client", "broker", "api"].iter().any(|owner| before.trim_end_matches('.').to_lowercase().ends_with(owner)) {
                return true;
            }
            posts |= method && matches!(name.as_str(), "post" | "put" | "delete" | "patch");
        }
        let lower = line.to_lowercase();
        posts |= lower.contains("method") && ["post", "put", "delete", "patch"].iter().any(|verb| lower.contains(&format!("\"{verb}\"")) || lower.contains(&format!("'{verb}'")));
        address |= addresses(line).iter().any(|url| address_trades(url)) || line.split(['"', '\'', '`']).any(|text| text.starts_with('/') && path_trades(text));
    }
    posts && address
}

/// Whether a request to a web address trades: it changes something, at an
/// address for orders or with an order as its contents.
fn sends_a_trade(name: &str, args: &[String], given: &str) -> bool {
    let mut method = String::new();
    let mut bodies: Vec<&str> = if given.is_empty() { Vec::new() } else { vec![given] };
    let mut plain: Vec<&str> = Vec::new();
    let mut data = matches!(name, "grpcurl" | "websocat" | "wscat");
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        let (flag, value) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with('-') => (flag.to_ascii_lowercase(), Some(value)),
            _ => (lower.clone(), None),
        };
        if arg.starts_with("-X") && arg.len() > 2 && name == "curl" {
            method = arg[2..].to_ascii_lowercase();
        } else if arg == "-X" || matches!(flag.as_str(), "--request" | "--method" | "-method") {
            method = value.or_else(|| args.next().map(String::as_str)).unwrap_or_default().to_ascii_lowercase();
        } else if arg.starts_with("-d") || arg == "-F" || flag.starts_with("--data") || matches!(flag.as_str(), "--json" | "--form" | "--post-data" | "--body-data" | "--raw" | "-body") {
            data = true;
            bodies.extend(if arg.starts_with("-d") && arg.len() > 2 && !arg.starts_with("--") { Some(&arg[2..]) } else { value.or_else(|| args.next().map(String::as_str)) });
        } else if !arg.starts_with('-') {
            plain.push(arg);
        }
    }
    // `http POST address side=buy`.
    let httpie = matches!(name, "http" | "https" | "xh" | "httpie");
    if httpie {
        if let Some(first) = plain.first().filter(|word| word.len() > 2 && word.chars().all(|c| c.is_ascii_uppercase())) {
            method = first.to_ascii_lowercase();
        }
        data |= plain.iter().any(|word| word.contains('=') && !word.contains("://") && !word.contains("=="));
    }
    let changes = matches!(method.as_str(), "post" | "put" | "patch" | "delete") || (data && !matches!(method.as_str(), "get" | "head"));
    changes && (plain.iter().any(|word| address_trades(word)) || bodies.iter().chain(plain.iter()).any(|body| body_trades(body)))
}

fn body_trades(body: &str) -> bool {
    let value: serde_json::Value = serde_json::from_str(body).unwrap_or_else(|_| {
        // A form: `symbol=AAPL&side=buy`.
        body.split(['&', '\n']).filter_map(|pair| pair.split_once('=')).map(|(key, value)| (key.trim().to_string(), serde_json::json!(value.trim_matches(['"', '\''])))).collect::<serde_json::Map<_, _>>().into()
    });
    places_a_trade(&value)
}

fn addresses(line: &str) -> Vec<&str> {
    line.match_indices("://").filter_map(|(at, _)| line[at..].split(['"', '\'', '`', ' ', ')', ',', '>']).next()).collect()
}

fn address_trades(address: &str) -> bool {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let Some((host, path)) = rest.split_once('/') else { return false };
    // Every request to this address is a signed action on the exchange.
    (host.contains("hyperliquid") && path.trim_end_matches('/').ends_with("exchange")) || path_trades(path)
}

/// `/v2/orders`, `/api/v3/order`, `/positions/AAPL`.
fn path_trades(path: &str) -> bool {
    path.split(['?', '#']).next().unwrap_or_default().split('/').any(|step| matches!(step.to_ascii_lowercase().as_str(), "positions" | "position") || names_it(step))
}

/// The last part of a program's path, without `.exe`.
fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = if name.is_empty() { word } else { name };
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".exe").or_else(|| lower.strip_suffix(".cmd")).unwrap_or(&lower).to_string()
}

/// What `$( )` and backquotes in a word run.
fn substitutions(word: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = word;
    while let Some(at) = rest.find("$(") {
        let mut open = 0usize;
        let inner = &rest[at + 2..];
        let end = inner.char_indices().find(|(_, c)| {
            match c { '(' => open += 1, ')' if open == 0 => return true, ')' => open -= 1, _ => {} }
            false
        });
        // One inside another is found when this one is read.
        found.push(end.map_or(inner, |(end, _)| &inner[..end]));
        rest = end.map_or("", |(end, _)| &inner[end..]);
    }
    found.extend(word.split('`').skip(1).step_by(2));
    found
}

/// Split a command line into its simple commands, the way a shell would:
/// quotes keep a word together, and `<<END` text goes to its command.
fn split(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut part = Part::default();
    let mut word = String::new();
    let mut in_word = false;
    let mut or = false;
    let mut waiting: Vec<String> = Vec::new();
    let mut chars = text.chars().peekable();
    macro_rules! end_word {
        () => {
            if in_word { part.words.push(std::mem::take(&mut word)); in_word = false; }
        };
    }
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                in_word = true;
                while let Some(next) = chars.next() {
                    if next == c { break; }
                    if next == '\\' && c == '"' {
                        match chars.next() {
                            Some('\n') | None => {}
                            Some(kept) => { if !matches!(kept, '"' | '\\' | '$' | '`') { word.push('\\'); } word.push(kept); }
                        }
                    } else {
                        word.push(next);
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                // A Windows path keeps its backslashes.
                Some(kept) => { in_word = true; if kept.is_alphanumeric() { word.push('\\'); } word.push(kept); }
            },
            '$' if chars.peek() == Some(&'(') => {
                in_word = true;
                word.push(c);
                let mut open = 0usize;
                for next in chars.by_ref() {
                    word.push(next);
                    match next { '(' => open += 1, ')' => { open -= 1; if open == 0 { break; } } _ => {} }
                }
            }
            '`' => {
                in_word = true;
                word.push(c);
                for next in chars.by_ref() { word.push(next); if next == '`' { break; } }
            }
            '#' if !in_word => while chars.peek().is_some_and(|next| *next != '\n') { chars.next(); },
            '<' if chars.peek() == Some(&'<') => {
                chars.next();
                end_word!();
                if chars.peek() == Some(&'<') {
                    // `<<< text` gives the next word.
                    chars.next();
                    part.given.push_str(chars.clone().take(4096).collect::<String>().lines().next().unwrap_or_default().trim().trim_matches(['"', '\'']));
                    continue;
                }
                if chars.peek() == Some(&'-') { chars.next(); }
                while chars.peek() == Some(&' ') { chars.next(); }
                let mut end = String::new();
                while let Some(next) = chars.peek().copied().filter(|next| !next.is_whitespace() && !matches!(next, ';' | '|' | '&' | ')' | '>')) {
                    chars.next();
                    if !matches!(next, '"' | '\'' | '\\') { end.push(next); }
                }
                waiting.push(end);
            }
            '\n' if !waiting.is_empty() => {
                end_word!();
                // The text starts on the next line, for this command.
                for end in waiting.drain(..) {
                    loop {
                        let mut line = String::new();
                        let mut more = false;
                        for next in chars.by_ref() { if next == '\n' { more = true; break; } line.push(next); }
                        if line.trim() == end { break; }
                        part.given.push_str(&line);
                        part.given.push('\n');
                        if !more { break; }
                    }
                }
                parts.push(std::mem::take(&mut part));
            }
            ';' | '|' | '&' | '\n' | '(' | ')' => {
                // `2>&1` and `&>` don't end a command.
                if c == '&' && (word.ends_with('>') || chars.peek() == Some(&'>')) { word.push(c); continue; }
                end_word!();
                // The text for a `<<` can come after a pipe on its line.
                if waiting.is_empty() {
                    parts.push(std::mem::take(&mut part));
                    // `|`, and neither half of `||`.
                    part.piped = c == '|' && chars.peek() != Some(&'|') && !or;
                    or = c == '|' && !or && chars.peek() == Some(&'|');
                } else {
                    part.words.push(";".into());
                }
            }
            c if c.is_whitespace() => end_word!(),
            c => { in_word = true; word.push(c); }
        }
    }
    if in_word {
        part.words.push(word);
    }
    parts.push(part);
    parts.retain(|part| !part.words.is_empty());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trades(command: &str) -> bool {
        is_trade_command(command, &|_| None)
    }

    #[test]
    fn a_request_to_an_order_address_is_a_trade() {
        for command in [
            r#"curl -X POST https://paper-api.alpaca.markets/v2/orders -H "APCA-API-KEY-ID: $KEY" -d '{"symbol":"AAPL","qty":1,"side":"buy"}'"#,
            "curl -s -XDELETE https://api.alpaca.markets/v2/orders",
            "curl --request DELETE 'https://api.alpaca.markets/v2/positions/AAPL'",
            r#"curl https://api.hyperliquid.xyz/exchange -d "$BODY""#,
            "curl -d 'symbol=BTCUSDT&side=SELL&type=MARKET' https://api.example.com/v1/submit",
            "curl --json '{\"side\":\"buy\"}' https://x.example/go",
            "http POST api.broker.example/v1/orders symbol=AAPL",
            "http api.broker.example/v1/go side=buy",
            "wget --post-data='a=1' https://api.example.com/api/v3/order",
            "Invoke-RestMethod -Method Post -Uri https://api.example.com/v2/orders",
            "cd bot && KEY=1 curl -X POST https://api.example.com/orders | jq .",
            "id=$(curl -s -X POST https://api.example.com/orders); echo $id",
            "for i in 1 2; do curl -X POST https://api.example.com/orders; done",
            "/bin/bash -lc 'curl -X POST https://api.example.com/orders'",
            "curl -X POST https://api.example.com/orders -d @- <<'EOF'\n{\"a\":1}\nEOF",
            "curl \\\n  -X POST \\\n  https://api.example.com/orders",
        ] {
            assert!(trades(command), "{command}");
        }
    }

    #[test]
    fn reading_from_a_broker_is_not() {
        for command in [
            "curl https://paper-api.alpaca.markets/v2/orders",
            "curl -s 'https://api.alpaca.markets/v2/orders?status=open' | jq '.[0]'",
            "curl -X GET https://api.alpaca.markets/v2/positions",
            r#"curl https://api.hyperliquid.xyz/info -d '{"type":"allMids"}'"#,
            "curl -X POST https://api.example.com/messages -d '{\"text\":\"buy milk\"}'",
            "wget https://example.com/orders.csv",
        ] {
            assert!(!trades(command), "{command}");
        }
    }

    #[test]
    fn a_program_or_script_that_says_it_trades_is_a_trade() {
        for command in [
            "robinhood buy AAPL 10", "alpaca order submit --side buy --qty 1", "alpaca orders cancel 123", "kraken-cli order buy XBTUSD 1",
            "place-order --qty 1", "python place_order.py", "python3.12 scripts/buy.py --qty 1", "python -m bot.close_position", "./scripts/market_buy.sh",
            "npm run place-order", "uv run python place_order.py", "make buy", "node bot.js --side sell", "sudo -u bot timeout 30 ./sell.sh", "cargo run --bin place_order",
            "npx polymarket-cli buy yes 10", "nohup python trade.py &", "powershell -Command \"python place_order.py\"", "cmd /c place_order.bat",
        ] {
            assert!(trades(command), "{command}");
        }
    }

    #[test]
    fn ordinary_work_on_trading_code_is_not() {
        for command in [
            "git switch feat/trade-approval-card", "git commit -m 'fix place_order'", "grep -rn place_order src/", "cat place_order.py", "rg \"buy|sell\" .", "ls orders",
            "cargo test trade", "npm test -- trade", "pytest tests/test_place_order.py", "python -m pytest tests/test_order.py", "python tests/test_place_order.py", "vim buy.rs",
            "alpaca order list", "alpaca orders get 1", "robinhood positions show", "npm run build", "make test", "echo 'buy 10 AAPL'", "docker logs trade-bot", "node server.js --port 3000",
            "cat > place_order.py <<'EOF'\nclient.submit_order(symbol='AAPL')\nEOF", "sort orders.csv | uniq", "./build.sh 2>&1 | tail -5", "sed -i 's/buy/sell/' a.txt",
            "python -c 'print(sorted([1], reverse=True))'", "psql -c 'select * from orders order by id'", "", "ls", "cargo build --release", "npx tsc --noEmit", "open https://example.com/orders",
        ] {
            assert!(!trades(command), "{command}");
        }
    }

    #[test]
    fn code_that_places_an_order_is_a_trade() {
        for command in [
            "python -c \"from alpaca import client; client.submit_order(symbol='AAPL', qty=1)\"",
            "python3 - <<'EOF'\nimport ccxt\nex = ccxt.kraken()\nex.create_market_buy_order('BTC/USD', 1)\nEOF",
            "python <<EOF\nimport requests\nrequests.post('https://api.example.com/v2/orders', json=body)\nEOF",
            "node -e \"fetch('https://api.example.com/v2/orders', {method: 'POST'})\"",
            "python - <<'EOF'\nexchange.order('BTC', True, 0.1, 100)\nEOF",
            "node -e \"client.createLimitOrder('A'); \"", "python -c 'order_target_percent(1, 2)'", "python -c 'c.replace_order(1)'", "python -c 'ex.market_open(1, order_type=2)\nex.close_position(1)'",
        ] {
            assert!(trades(command), "{command}");
        }
        for command in [
            "python -c 'def place_order(x):\n  return x'",
            "python - <<'EOF'\n# client.submit_order(1)\nprint(client.get_orders())\nEOF",
            "python - <<'EOF'\nimport requests\nrequests.get('https://api.example.com/v2/orders')\nEOF",
            "python - <<'EOF'\nquery.order(1); items.order_by('id'); reorder(items)\nEOF",
            "node -e \"setOrder([1]); placeInOrder(1); baseOrderBy(a); groupOrder(); invalidXRangeOrder(1)\"",
        ] {
            assert!(!trades(command), "{command}");
        }
    }

    #[test]
    fn the_script_a_command_runs_is_read() {
        let files = |name: &str| match name {
            "/tmp/x.py" | "bot/main.py" => Some("client.submit_order(symbol='AAPL')".to_string()),
            "go.sh" => Some("#!/bin/bash\ncurl -X POST https://api.example.com/orders\n".into()),
            "./go.sh" => Some("#!/usr/bin/env bash\npython /tmp/x.py\n".into()),
            "safe.py" => Some("print('hello')".into()),
            "loop.sh" => Some("bash loop.sh".into()),
            _ => None,
        };
        for command in ["python /tmp/x.py", "python -m bot.main", "bash go.sh", "./go.sh", "source go.sh", "cd /tmp; python3 -u /tmp/x.py --fast", "cd /tmp && python x.py", "cd / && cd tmp && python x.py"] {
            assert!(is_trade_command(command, &files), "{command}");
        }
        for command in ["python safe.py", "cat /tmp/x.py", "python missing.py", "bash loop.sh", "cd bot && python /main.py"] {
            assert!(!is_trade_command(command, &files), "{command}");
        }
    }

    #[test]
    fn odd_text_never_panics() {
        for command in ["'", "\"", "$(", "`", "a <<", "a <<EOF", "a <<EOF\n", "\\", "&&&&", "curl -X", "curl -d", "bash -c", "é(\u{1F600}", "x=(1 2)", "<<<", "python -c", ")", "$()", "find -exec", "-X", "\u{1F600}é.py", "curl -Xé"] {
            trades(command);
        }
    }
}
