//! Deck task commands for Claude Code and Codex. Read the room and agent
//! identity from the environment and print the local daemon's answer.

use serde_json::{json, Value};

const USAGE: &str = "Use \"$APEX_DECK_BIN\" task start <type>/<name> [--repo <name>], task status, task delegate --turn <turn-id> @handle 'complete assignment', or task run --turn <turn-id> -- <command>.";
const MISSING_NAME: &str = "Name the branch: \"$APEX_DECK_BIN\" task start <type>/<name>, for example fix/paste-images.";
const REPO_USAGE: &str = "Name the repository after --repo, for example: task start fix/paste-images --repo web.";
const REPO_ONCE: &str = "Name the repository with --repo once.";
const RUN_USAGE: &str = "Use the current turn's command: task run --turn <turn-id> -- <command and its arguments>. For pipes or &&, wrap it: -- sh -c 'npm run build && npm test'.";
const DELEGATE_USAGE: &str = "Use the current turn's delegation command with one teammate and a quoted assignment: task delegate --turn <turn-id> @handle 'complete assignment'.";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
    Start { branch: String, repo: Option<String> },
    Status,
    Delegate { turn: String, target: String, assignment: String },
    Run { turn: String, argv: Vec<String> },
}

const NOT_IN_A_TURN: &str = "This command only works inside an Apex Deck agent turn, at Full access.";
const NOT_REACHABLE: &str = "Deck isn't reachable. Is the Apex Deck app running?";

/// Reads `args` (everything after `task`).
pub(crate) fn parse(args: &[String]) -> Result<Parsed, String> {
    match args {
        [verb, ..] if verb == "start" => parse_start(&args[1..]),
        [verb] if verb == "status" => Ok(Parsed::Status),
        [verb, flag, turn, target, assignment]
            if verb == "delegate" && flag == "--turn" && !turn.trim().is_empty()
                && target.starts_with('@') && target.len() > 1 && !assignment.trim().is_empty() =>
            Ok(Parsed::Delegate { turn: turn.clone(), target: target.clone(), assignment: assignment.clone() }),
        [verb, ..] if verb == "delegate" => Err(DELEGATE_USAGE.into()),
        [verb, flag, turn, dashes, argv @ ..]
            if verb == "run" && flag == "--turn" && !turn.trim().is_empty() && dashes == "--"
                && argv.first().is_some_and(|program| !program.trim().is_empty()) =>
            Ok(Parsed::Run { turn: turn.clone(), argv: argv.to_vec() }),
        [verb, ..] if verb == "run" => Err(RUN_USAGE.into()),
        _ => Err(USAGE.into()),
    }
}

/// `task start <branch>`, with `--repo <name>` (or `--repo=<name>`) before or
/// after the branch, for a thread whose folder holds several checkouts.
fn parse_start(args: &[String]) -> Result<Parsed, String> {
    let (mut branch, mut repo) = (None, None);
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        let named = match arg.as_str() {
            "--repo" => Some(words.next().ok_or(REPO_USAGE)?.as_str()),
            _ => arg.strip_prefix("--repo="),
        };
        if let Some(named) = named {
            let named = named.trim();
            if named.is_empty() || named.starts_with('-') {
                return Err(REPO_USAGE.into());
            }
            if repo.replace(named.to_owned()).is_some() {
                return Err(REPO_ONCE.into());
            }
        } else if arg.starts_with('-') || branch.replace(arg.clone()).is_some() {
            return Err(USAGE.into());
        }
    }
    branch.map(|branch| Parsed::Start { branch, repo }).ok_or(MISSING_NAME.into())
}

/// The daemon command for `parsed`, run as `bot` in `room`. `task run` also
/// sends the folder and environment the command should run with.
pub(crate) fn call(parsed: &Parsed, room: &str, bot: &str, cwd: &str, env: &[(String, String)]) -> Value {
    match parsed {
        Parsed::Start { branch, repo } => match repo {
            Some(repo) => json!({ "cmd": "task_start", "args": { "room": room, "bot": bot, "branch": branch, "repo": repo } }),
            None => json!({ "cmd": "task_start", "args": { "room": room, "bot": bot, "branch": branch } }),
        },
        Parsed::Status => json!({ "cmd": "task_status", "args": { "room": room, "bot": bot } }),
        Parsed::Delegate { turn, target, assignment } => json!({
            "cmd": "task_delegate", "args": { "room": room, "bot": bot, "turn": turn, "target": target, "assignment": assignment }
        }),
        Parsed::Run { turn, argv } => json!({
            "cmd": "task_run", "args": { "room": room, "bot": bot, "turn": turn, "cwd": cwd, "argv": argv, "env": env }
        }),
    }
}

/// The daemon's endpoint from the path an agent was given: `<data>/daemon.sock`
/// on Unix, and on Windows the named pipe that data folder's daemon listens on.
fn endpoint(socket: &std::path::Path) -> std::path::PathBuf {
    #[cfg(windows)]
    if socket.file_name() == Some(std::ffi::OsStr::new(apex_adapters::DAEMON_SOCKET)) {
        if let Some(pipe) = socket.parent().and_then(|data| crate::ipc::endpoint(data).ok()) {
            return pipe;
        }
    }
    socket.to_path_buf()
}

/// The daemon's socket with this agent's room and id, from the environment.
/// The socket is given only at Full access; without it there is nothing to ask.
pub(crate) fn connect() -> Result<(crate::ipc::BlockingStream, String, String), String> {
    let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(socket), Some(room), Some(bot)) = (env("APEX_DECK_PHONE_SOCKET"), env("APEX_DECK_ROOM"), env("APEX_DECK_BOT")) else {
        return Err(NOT_IN_A_TURN.into());
    };
    let stream = crate::ipc::connect_blocking(&endpoint(std::path::Path::new(&socket))).map_err(|_| NOT_REACHABLE)?;
    Ok((stream, room, bot))
}

/// Runs `task <args>` and returns the exit code.
pub fn main(args: &[String]) -> i32 {
    let parsed = match parse(args) {
        Ok(parsed) => parsed,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    let (stream, room, bot) = match connect() {
        Ok(connected) => connected,
        Err(why) => {
            eprintln!("{why}");
            return 1;
        }
    };
    let cwd = std::env::current_dir().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
    // The command runs with this agent's environment, minus Deck's socket.
    let vars: Vec<(String, String)> = if matches!(parsed, Parsed::Run { .. }) {
        std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            // Windows variable names ignore case.
            .filter(|(name, _)| !name.eq_ignore_ascii_case("APEX_DECK_PHONE_SOCKET"))
            .collect()
    } else {
        Vec::new()
    };
    match crate::local_call::through_daemon(stream, call(&parsed, &room, &bot, &cwd, &vars)) {
        Ok(Value::String(text)) => {
            println!("{text}");
            0
        }
        Ok(other) => {
            println!("{other}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn start_and_status_are_read_and_a_missing_name_is_explained() {
        assert_eq!(parse(&args(&["start", "fix/paste-images"])), Ok(Parsed::Start { branch: "fix/paste-images".into(), repo: None }));
        assert_eq!(parse(&args(&["status"])), Ok(Parsed::Status));
        assert_eq!(parse(&args(&["start"])), Err(MISSING_NAME.into()));
        for wrong in [&[][..], &["begin", "fix/x"], &["start", "fix/a", "fix/b"], &["status", "now"]] {
            assert_eq!(parse(&args(wrong)), Err(USAGE.into()), "{wrong:?}");
        }
    }

    #[test]
    fn a_repository_may_be_named_before_or_after_the_branch() {
        let named = |repo: &str| Ok(Parsed::Start { branch: "fix/paste-images".into(), repo: Some(repo.into()) });
        for (words, expected) in [
            (&["start", "fix/paste-images", "--repo", "web"][..], named("web")),
            (&["start", "--repo", "web", "fix/paste-images"], named("web")),
            (&["start", "fix/paste-images", "--repo=web"], named("web")),
            (&["start", "--repo=web", "fix/paste-images"], named("web")),
            (&["start", "fix/paste-images"], Ok(Parsed::Start { branch: "fix/paste-images".into(), repo: None })),
        ] {
            assert_eq!(parse(&args(words)), expected, "{words:?}");
        }
        for wrong in [
            &["start", "fix/x", "--repo"][..],
            &["start", "fix/x", "--repo", ""],
            &["start", "fix/x", "--repo", "  "],
            &["start", "fix/x", "--repo", "--plan"],
            &["start", "fix/x", "--repo=web", "--repo=api"],
            &["start", "fix/x", "--repo", "web", "--repo", "web"],
            &["start", "--repo", "web"],
        ] {
            let why = parse(&args(wrong));
            assert!(why.is_err(), "{wrong:?} was accepted");
            assert_ne!(why, Err(USAGE.into()), "{wrong:?} must not read as the plain usage");
        }
        assert_eq!(parse(&args(&["start", "fix/x", "--unknown"])), Err(USAGE.into()));
        // Two branches read as the plain usage, as they do without --repo.
        assert_eq!(parse(&args(&["start", "--repo=web", "fix/x", "fix/y"])), Err(USAGE.into()));
        // The repository never becomes the branch, and a bare flag keeps its own explanation.
        assert_eq!(parse(&args(&["start", "--repo", "web"])), Err(MISSING_NAME.into()));
        assert_eq!(parse(&args(&["start", "fix/x", "--repo"])), Err(REPO_USAGE.into()));
        assert_eq!(parse(&args(&["start", "fix/x", "--repo", "web", "--repo", "api"])), Err(REPO_ONCE.into()));
    }

    #[test]
    fn each_verb_asks_the_daemon_as_this_agent_in_this_thread() {
        assert_eq!(
            call(&Parsed::Start { branch: "fix/paste-images".into(), repo: None }, "pane-1", "jigga", "/w", &[]),
            json!({ "cmd": "task_start", "args": { "room": "pane-1", "bot": "jigga", "branch": "fix/paste-images" } })
        );
        assert_eq!(
            call(&Parsed::Start { branch: "fix/paste-images".into(), repo: Some("web".into()) }, "pane-1", "jigga", "/w", &[]),
            json!({ "cmd": "task_start", "args": { "room": "pane-1", "bot": "jigga", "branch": "fix/paste-images", "repo": "web" } })
        );
        assert_eq!(call(&Parsed::Status, "pane-1", "jigga", "/w", &[]), json!({ "cmd": "task_status", "args": { "room": "pane-1", "bot": "jigga" } }));
    }

    #[test]
    fn delegate_preserves_the_assignment_and_current_turn_in_the_daemon_request() {
        let assignment = "Check the staged changes in `src/main.rs`.\nReport the exact command and output.";
        let parsed = parse(&args(&["delegate", "--turn", "turn-7", "@null", assignment])).unwrap();
        assert_eq!(call(&parsed, "pane-1", "jigga", "/w", &[]), json!({
            "cmd": "task_delegate",
            "args": {"room":"pane-1", "bot":"jigga", "turn":"turn-7", "target":"@null", "assignment":assignment}
        }));
        for invalid in [
            &["delegate", "@null", "check"][..],
            &["delegate", "--turn", "", "@null", "check"],
            &["delegate", "--turn", "turn-7", "@", "check"],
            &["delegate", "--turn", "turn-7", "null", "check"],
            &["delegate", "--turn", "turn-7", "@null", "  "],
            &["delegate", "--turn", "turn-7", "@null", "two", "arguments"],
        ] {
            assert_eq!(parse(&args(invalid)), Err(DELEGATE_USAGE.into()));
        }
    }

    #[test]
    fn run_sends_the_command_folder_and_environment_after_the_turn() {
        let parsed = parse(&args(&["run", "--turn", "turn-7", "--", "sh", "-c", "npm run build && npm test"])).unwrap();
        assert_eq!(parsed, Parsed::Run { turn: "turn-7".into(), argv: vec!["sh".into(), "-c".into(), "npm run build && npm test".into()] });
        let env = vec![("PATH".to_string(), "/usr/bin".to_string())];
        assert_eq!(call(&parsed, "pane-1", "jigga", "/repo", &env), json!({
            "cmd": "task_run",
            "args": {"room":"pane-1", "bot":"jigga", "turn":"turn-7", "cwd":"/repo", "argv":["sh", "-c", "npm run build && npm test"], "env":[["PATH", "/usr/bin"]]}
        }));
        for invalid in [
            &["run"][..],
            &["run", "npm", "test"],
            &["run", "--turn", "turn-7", "npm", "test"],
            &["run", "--turn", "turn-7", "--"],
            &["run", "--turn", "", "--", "npm"],
            &["run", "--turn", "turn-7", "--", " "],
        ] {
            assert_eq!(parse(&args(invalid)), Err(RUN_USAGE.into()), "{invalid:?}");
        }
    }
}
