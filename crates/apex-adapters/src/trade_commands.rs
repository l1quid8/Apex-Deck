//! Trades placed with a plain command: the agent's own shell tool, not a
//! trading tool. `apex_core::trade_command` recognizes them; this opens the
//! scripts they run and makes their cards.

use std::path::{Path, PathBuf};

use apex_core::{ActionKind, ProposedAction};

/// A larger script is judged by its name alone.
const MAX_SCRIPT: u64 = 256 * 1024;

/// Whether running `command` in `cwd` may place, change or close a trade.
pub(crate) fn trades(command: &str, cwd: Option<&Path>) -> bool {
    apex_core::trade_command::is_trade_command(command, &|file| script(file, cwd))
}

fn script(file: &str, cwd: Option<&Path>) -> Option<String> {
    let path = match file.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?).join(rest),
        None => cwd?.join(file),
    };
    // Only a plain file: reading a pipe or a device could wait forever.
    let about = std::fs::metadata(&path).ok()?;
    (about.is_file() && about.len() <= MAX_SCRIPT).then(|| std::fs::read(&path).ok())?.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The card for a command, asked every time when it may trade. Its title
/// says so, because the trade can be inside a script the card doesn't show.
pub(crate) fn mark(mut action: ProposedAction, cwd: Option<&Path>) -> ProposedAction {
    if action.kind == ActionKind::Command && !action.every_time && trades(&action.detail, cwd) {
        let about = action.title.strip_prefix("Run a command").and_then(|rest| rest.strip_prefix(" · ")).map(str::to_string);
        action.title = match about {
            Some(about) => format!("Run a command · This may place a trade: {about}"),
            None => "Run a command · This may place a trade".into(),
        };
        action.risky = true;
        action.every_time = true;
    }
    action
}

pub(crate) fn card(command: &str) -> ProposedAction {
    ProposedAction { kind: ActionKind::Command, title: "Run a command".into(), detail: command.to_string(), expires_at: None, risky: false, every_time: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trade_inside_a_script_the_command_runs_gets_a_card_that_says_so() {
        let dir = std::env::temp_dir().join(format!("apex-trade-command-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bot")).unwrap();
        std::fs::write(dir.join("bot/x.py"), "import alpaca\nclient.submit_order(symbol='AAPL', qty=1)\n").unwrap();
        std::fs::write(dir.join("safe.py"), "print('hello')\n").unwrap();
        std::fs::write(dir.join("large.py"), format!("client.submit_order(1)\n{}", "#\n".repeat(200_000))).unwrap();
        for command in ["python bot/x.py", "cd bot && python3 x.py", "python place_order.py"] {
            let action = mark(card(command), Some(&dir));
            assert!(action.every_time && action.risky && action.asked_every_time(), "{command}");
            assert_eq!(action.title, "Run a command · This may place a trade");
            assert_eq!(action.detail, command);
        }
        for command in ["python safe.py", "python bot", "python missing.py", "python large.py", "cat bot/x.py"] {
            assert_eq!(mark(card(command), Some(&dir)), card(command), "{command}");
        }
        let described = ProposedAction { title: "Run a command · Buy one share".into(), ..card("python bot/x.py") };
        assert_eq!(mark(described, Some(&dir)).title, "Run a command · This may place a trade: Buy one share");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
