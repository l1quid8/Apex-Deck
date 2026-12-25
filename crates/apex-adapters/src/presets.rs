//! Command lines for the coding agents Apex Deck knows how to run.
//!
//! Each agent is started once per turn in its non-interactive mode. The
//! conversation is written to its standard input and its output is the
//! reply. The flags below are the ones each tool documents for that mode;
//! if a tool changes its flags, this is the only place to update.

use apex_core::{Access, AgentTool, Speed};

use crate::events::OutputFormat;

/// The instruction given to tools that need a prompt argument in addition
/// to standard input.
const STDIN_INSTRUCTION: &str =
    "Reply to the group chat conversation given on standard input. Follow the instructions at the top of it.";

/// How to read what `tool` prints when run with the flags below. Claude
/// Code, Codex, Grok and Antigravity are run in their event modes, which report
/// the reply as it is written, each tool used, token counts and a proper error.
pub(crate) fn output_format(tool: AgentTool, program: &str) -> OutputFormat {
    match tool {
        AgentTool::ClaudeCode => OutputFormat::ClaudeStream,
        AgentTool::Codex => OutputFormat::CodexJson,
        AgentTool::Gemini => {
            if program == "gemini" {
                OutputFormat::Text
            } else {
                OutputFormat::AntigravityStream
            }
        }
        AgentTool::Grok => OutputFormat::GrokStream,
        // Muse runs only through its session host (`muse_server.rs`).
        AgentTool::Muse => OutputFormat::Text,
    }
}

/// A model name with surrounding space removed; blank means the default.
pub(crate) fn clean_model(model: Option<&str>) -> Option<&str> {
    model.map(str::trim).filter(|m| !m.is_empty())
}

/// Effort levels are short words such as "low" or "xhigh". Anything else is
/// dropped so it cannot break the quoting of a config value.
pub(crate) fn clean_effort(effort: Option<&str>) -> Option<String> {
    effort
        .map(|e| e.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect())
        .filter(|e: &String| !e.is_empty())
}

static READABLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// A folder every agent may read even though it is outside the workspace:
/// where the app keeps files attached in the chat. Set once at startup.
pub fn allow_reading(dir: &std::path::Path) {
    let _ = READABLE.set(dir.to_string_lossy().into_owned());
}

/// The folder set by `allow_reading`, if any.
pub(crate) fn readable_dir() -> Option<&'static str> {
    READABLE.get().map(String::as_str)
}

/// The program and arguments that run `tool` for one turn.
///
/// `access` is turned into the tool's own permission flags where the tool
/// has them, so "read only" is enforced by the tool and not just requested
/// in the prompt.
/// Codex's name for a speed: its "Fast" tier is `priority`, and `default`
/// is standard even when the person's config.toml picks priority.
pub(crate) fn codex_service_tier(speed: Speed) -> &'static str {
    match speed {
        Speed::Standard => "default",
        Speed::Fast => "priority",
    }
}

/// The chat as the one stream-json message agy reads on standard input
/// with `--input-format stream-json`.
pub(crate) fn agy_stdin_line(prompt: &str) -> String {
    let mut line = serde_json::json!({ "event": "user", "message": { "role": "user", "content": prompt } }).to_string();
    line.push('\n');
    line
}

/// MCP calls that place, change or close a trade, as Grok's deny rules. Deck
/// asks before every trade, but Grok's one-shot mode has nobody to ask, so
/// there a trade is refused instead of placed unseen. Deny rules hold under
/// `--always-approve` too.
///
/// The rules are case-sensitive globs (`*`, `?`, `[...]`) over
/// `server__tool`, and an allow rule can't make an exception to one. So they
/// spell out verb and noun: a bare `*order*` would also block looking orders
/// up. Names are all they see, unlike `trade::is_trade`, which reads the
/// inputs as well, and an unusual name can still get past them.
fn grok_trades() -> Vec<String> {
    let mut rules = Vec::new();
    let both = |word: &str| {
        let (first, rest) = word.split_at(1);
        format!("[{first}{}]{rest}", first.to_uppercase())
    };
    // `place_order`, `hlPlaceOrder` and `place_market_order`, then
    // `COINBASE_PLACE_ORDER`. The verb must end there, so
    // `get_replaced_orders` is left alone.
    let mut deny = |verbs: &[&str], noun: &str| {
        for verb in verbs {
            rules.push(format!("*__*{}[_A-Z]*{}*", both(verb), &noun[1..]));
            rules.push(format!("*__*{}_*{}*", verb.to_uppercase(), noun.to_uppercase()));
        }
    };
    deny(&["place", "submit", "cancel", "modify", "execute", "amend", "close"], "order");
    deny(&["place", "execute", "submit", "close"], "trade");
    deny(&["close", "reduce", "increase", "flip", "reverse", "exit"], "position");
    deny(&["set", "update", "change", "adjust"], "leverage");
    deny(&["add"], "margin");
    deny(&["execute"], "swap");
    deny(&["place"], "bet");
    // These verbs also make borders and reminders, so the noun is whole.
    for verb in ["create", "update", "edit", "replace", "new", "send"] {
        for noun in ["_order*", "_*_order*", "Order*", "[A-Z]*Order*"] {
            rules.push(format!("*__*{}{noun}", both(verb)));
        }
        rules.push(format!("*__*{}_ORDER*", verb.to_uppercase()));
    }
    rules.extend([
        "*__create_trade*", "*__createTrade*", "*__open_trade", "*__openTrade", "*__trade", "*__TRADE",
        "*__trade[_A-Z]*tock*", "*__trade[_A-Z]*oken*", "*__trade[_A-Z]*rypto*", "*__trade[_A-Z]*ption*", "*__trade[_A-Z]*erp*",
        "*__buy", "*__buy[_A-Z]*", "*__*_buy", "*__*[a-z]Buy", "*__*_buy_[stcml]*", "*__*BUY", "*__*BUY_[STCML]*",
        "*__sell", "*__sell[_A-Z]*", "*__*_sell", "*__*[a-z]Sell", "*__*_sell_[stcml]*", "*__*SELL", "*__*SELL_[STCML]*",
        "*__open[_A-Z]*osition*", "*__*_open_position", "*__*[a-z]OpenPosition", "*__*OPEN_POSITION",
        "*__*open_long", "*__*open_short", "*__*[oO]penLong", "*__*[oO]penShort", "*__go_long*", "*__go_short*", "*__short_s*",
        "*__swap", "*__swap[_A-Z]*oken*", "*__swap[_A-Z]*oin*", "*__swap[_A-Z]*rypto*",
        "*__*stop_loss*", "*__*[sS]topLoss*", "*__*STOP_LOSS*", "*__*take_profit*", "*__*[tT]akeProfit*", "*__*TAKE_PROFIT*",
        "*__*railing_stop*", "*__*railingStop*", "*__*[sS]et_tp", "*__*[sS]etT[pP]", "*__*[sS]et_sl", "*__*[sS]etS[lL]", "*__*[tT][pP][sS][lL]*",
        "*__*xercise[_O]*ption*", "*__*[lL]iquidate*", "*__*wager*",
        "*__*rders[._]place", "*__*rders[._]create", "*__*rders[._]submit", "*__*rders[._]cancel", "*__*rders[._]modify",
    ].map(String::from));
    rules
}

/// One session's permissions for agy, passed with `--settings`. The person's
/// saved `toolPermission` may be `always-proceed`, so it is always replaced,
/// and agy's `--sandbox` only limits commands, never its file tools. Deny
/// rules beat saved allow rules and reach subagents (checked against agy
/// 1.4.12). A refused tool fails its step and the turn carries on, and agy
/// older than `--settings` stops at the unknown flag instead of running free.
/// `None` at Full, which is `--dangerously-skip-permissions`.
fn agy_settings(access: Access) -> Option<String> {
    let settings = match access {
        // With nobody to ask, "ask first" means "do not", as for Grok.
        // Reads must proceed: under `strict` headless mode refuses them too.
        Access::Read | Access::Ask => serde_json::json!({
            "toolPermission": "always-proceed",
            "enableTerminalSandbox": false,
            "permissions": { "deny": ["write_file(*)", "command(*)", "mcp(*)"] },
        }),
        // `accept-edits` approves files in the workspace; `request-review`
        // then refuses the rest, which `always-proceed` would let through.
        // A folder given to `--add-dir` counts as workspace, so the
        // attachments folder is taken back out.
        Access::Edits => {
            let mut deny = vec!["command(*)".to_string(), "mcp(*)".to_string()];
            deny.extend(READABLE.get().map(|dir| format!("write_file({dir})")));
            serde_json::json!({
                "toolPermission": "request-review",
                "enableTerminalSandbox": false,
                "permissions": { "allow": ["read_file(*)"], "deny": deny },
            })
        }
        Access::Full => return None,
    };
    Some(settings.to_string())
}

pub fn resolve_gemini_program(path: Option<&str>) -> &'static str {
    let check_path = |p_str: &str| -> Option<&'static str> {
        for dir in std::env::split_paths(p_str) {
            for candidate in ["agy", "gemini", "antigravity"] {
                #[cfg(windows)]
                if crate::executable::on_path(candidate, &std::env::join_paths([&dir]).ok()?.to_string_lossy()) {
                    return Some(candidate);
                }
                #[cfg(not(windows))]
                let p = dir.join(candidate);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(m) = std::fs::metadata(&p) {
                        if m.is_file() && m.permissions().mode() & 0o111 != 0 {
                            return Some(candidate);
                        }
                    }
                }
                #[cfg(not(any(unix, windows)))]
                {
                    if p.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    };

    if let Some(p) = path {
        if let Some(cand) = check_path(p) {
            return cand;
        }
    }
    if let Ok(p) = std::env::var("PATH") {
        if let Some(cand) = check_path(&p) {
            return cand;
        }
    }
    "gemini"
}

#[cfg(all(test, windows))]
#[test]
fn windows_gemini_discovery_recognizes_npm_shims() {
    let root = std::env::temp_dir().join(format!("apx-gemini-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("agy.cmd"), "").unwrap();
    std::fs::write(root.join("gemini.cmd"), "").unwrap();
    let path = std::env::join_paths([&root]).unwrap().to_string_lossy().into_owned();
    assert_eq!(resolve_gemini_program(Some(&path)), "agy");
    std::fs::remove_file(root.join("agy.cmd")).unwrap();
    assert_eq!(resolve_gemini_program(Some(&path)), "gemini");
    std::fs::remove_dir_all(root).unwrap();
}

pub fn agent_command(
    tool: AgentTool,
    model: Option<&str>,
    effort: Option<&str>,
    access: Access,
) -> (String, Vec<String>) {
    agent_command_with(tool, model, effort, None, access, false)
}

/// `agent_command`, for a turn taken while the thread's Plan switch is on.
/// Claude Code then runs in its own planning mode; the other tools plan
/// under `access`, which the room has already made read-only.
pub fn agent_command_with(
    tool: AgentTool,
    model: Option<&str>,
    effort: Option<&str>,
    speed: Option<Speed>,
    access: Access,
    plan: bool,
) -> (String, Vec<String>) {
    agent_command_in(tool, model, effort, speed, access, plan, None)
}

pub fn agent_command_in(
    tool: AgentTool,
    model: Option<&str>,
    effort: Option<&str>,
    speed: Option<Speed>,
    access: Access,
    plan: bool,
    path: Option<&str>,
) -> (String, Vec<String>) {
    let model = clean_model(model);
    let effort = clean_effort(effort);
    let effort = effort.as_deref();
    let codex_effort = effort.map(|e| format!("model_reasoning_effort=\"{e}\""));
    let mut args: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| args.extend(items.iter().map(|s| s.to_string()));

    let program = match tool {
        AgentTool::ClaudeCode => {
            // Events as they happen. `--verbose` is required by the stream
            // format, and partial messages give the text piece by piece.
            push(&["-p"]);
            // `--add-dir` takes several folders, so it goes before an option
            // that ends the list.
            if let Some(dir) = READABLE.get() {
                push(&["--add-dir", dir]);
            }
            push(&["--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
            if let Some(model) = model {
                push(&["--model", model]);
            }
            if let Some(effort) = effort {
                push(&["--effort", effort]);
            }
            match access {
                // Claude's planning mode changes nothing until the person
                // agrees to start the work (claude_session.rs).
                _ if plan => push(&["--permission-mode", "plan"]),
                // Allow built-in reads outside the project without prompting,
                // retaining write/command denials and separate MCP approvals.
                Access::Read => push(&["--allowedTools", "Read,Glob,Grep", "--disallowedTools", "Edit,Write,NotebookEdit,Bash"]),
                // A two-way conversation in which each edit and command is
                // put to the person first; see claude_session.rs.
                Access::Ask => push(&["--permission-mode", "default"]),
                Access::Edits => push(&["--permission-mode", "acceptEdits"]),
                Access::Full => push(&["--permission-mode", "bypassPermissions"]),
            }
            // Fast mode must be asked for on the command line in print mode;
            // Claude's own saved fast setting does not apply there. The two
            // task tools are allowed outright in every access level: they
            // only keep the to-do list, and asking about each one would put a
            // question in front of the person for every step of the plan.
            let mut settings = serde_json::json!({"permissions": {"allow": ["TaskCreate", "TaskUpdate"], "ask": ["mcp__*"]}});
            if access == Access::Full && !plan {
                // Commands come to Deck at Full too. It lets them run at
                // once, except one that may trade (claude_session.rs).
                settings["permissions"]["ask"] = serde_json::json!(["mcp__*", "Bash", "PowerShell", "Monitor"]);
            }
            if speed == Some(Speed::Fast) {
                settings["fastMode"] = serde_json::json!(true);
            }
            push(&["--input-format", "stream-json", "--permission-prompt-tool", "stdio", "--settings", &settings.to_string()]);
            "claude"
        }
        AgentTool::Codex => {
            // Without this, Codex refuses to run in a folder that is not a
            // git repository it has been told to trust.
            // `--json` prints one event per line instead of only the answer.
            push(&["exec", "--skip-git-repo-check", "--json"]);
            if let Some(model) = model {
                push(&["--model", model]);
            }
            if let Some(setting) = codex_effort.as_deref() {
                // Config values are written as TOML, so the level is quoted.
                push(&["-c", setting]);
            }
            if let Some(tier) = speed.map(codex_service_tier) {
                push(&["-c", &format!("service_tier=\"{tier}\"")]);
            }
            push(&[
                "--sandbox",
                match access {
                    // `codex exec` has nobody to ask, so asking first is
                    // only possible through the app server. If that cannot
                    // be used, the safe reading of "ask first" is "do not".
                    Access::Read | Access::Ask => "read-only",
                    Access::Edits => "workspace-write",
                    Access::Full => "danger-full-access",
                },
            ]);
            // A lone dash tells Codex to read the prompt from standard input.
            push(&["-"]);
            "codex"
        }
        AgentTool::Gemini => {
            let program = resolve_gemini_program(path);
            if let Some(model) = model {
                push(&["--model", model]);
            }
            if let Some(effort) = effort {
                push(&["--effort", effort]);
            }
            if let Some(dir) = READABLE.get() {
                if program == "gemini" {
                    push(&["--include-directories", dir]);
                } else {
                    push(&["--add-dir", dir]);
                }
            }
            if program != "gemini" {
                match access {
                    Access::Read | Access::Ask => {}
                    Access::Edits => push(&["--mode", "accept-edits"]),
                    Access::Full => push(&["--dangerously-skip-permissions"]),
                }
                if let Some(settings) = agy_settings(access) {
                    push(&["--settings", &settings]);
                }
            }
            if program == "gemini" {
                push(&["-p", STDIN_INSTRUCTION]);
            } else {
                // agy 1.4 ignores plain standard input in `-p` mode, so the
                // chat goes in as one stream-json message (`agy_stdin_line`).
                push(&["--output-format", "stream-json", "--input-format", "stream-json"]);
            }
            program
        }
        AgentTool::Grok => {
            // Grok does not read piped input in its one-shot mode, but it
            // reads a prompt file, and standard input is one.
            push(&["--prompt-file", "/dev/stdin", "--output-format", "streaming-messages-json", "--include-partial-messages"]);
            if let Some(model) = model {
                push(&["--model", model]);
            }
            if let Some(effort) = effort {
                push(&["--effort", effort]);
            }
            if let Some(dir) = READABLE.get() {
                push(&["--allow", &format!("Read({dir}/**)")]);
            }
            // Deny rules win over any allow rule in the person's own Grok
            // settings. With nobody to ask, "ask first" means "do not".
            match access {
                Access::Read | Access::Ask => push(&["--deny", "Edit", "--deny", "Write", "--deny", "Bash"]),
                Access::Edits => push(&["--allow", "Edit", "--allow", "Write", "--deny", "Bash"]),
                Access::Full => push(&["--always-approve"]),
            }
            for trade in grok_trades() {
                push(&["--deny", &format!("MCPTool({trade})")]);
            }
            "grok"
        }
        AgentTool::Muse => {
            // A session host per turn; access is enforced by its flags and
            // the session's approval mode. See muse_server.rs.
            args = crate::muse_server::args(access, model);
            "muse"
        }
    };
    (program.to_string(), args)
}

#[cfg(test)]
mod tests {
    #[test]
    fn speed_reaches_claude_and_codex_only_when_chosen() {
        let settings = |args: &[String]| args[args.iter().position(|a| a == "--settings").unwrap() + 1].clone();
        let (_, fast) = agent_command_with(AgentTool::ClaudeCode, None, None, Some(Speed::Fast), Access::Read, false);
        assert!(settings(&fast).contains(r#""fastMode":true"#));
        for speed in [None, Some(Speed::Standard)] {
            let (_, args) = agent_command_with(AgentTool::ClaudeCode, None, None, speed, Access::Read, false);
            assert!(!settings(&args).contains("fastMode"));
        }
        let (_, codex) = agent_command_with(AgentTool::Codex, None, None, Some(Speed::Standard), Access::Read, false);
        assert!(codex.iter().any(|a| a == r#"service_tier="default""#));
        let (_, codex) = agent_command_with(AgentTool::Codex, None, None, None, Access::Read, false);
        assert!(!codex.iter().any(|a| a.starts_with("service_tier")));
        let (_, gemini) = agent_command_with(AgentTool::Gemini, None, None, Some(Speed::Fast), Access::Read, false);
        assert_eq!(gemini, agent_command(AgentTool::Gemini, None, None, Access::Read).1);
    }

    use super::*;

    #[test]
    fn a_planning_claude_starts_in_its_own_planning_mode() {
        let (_, plain) = agent_command_with(AgentTool::ClaudeCode, None, None, None, Access::Read, false);
        assert_eq!(plain, agent_command(AgentTool::ClaudeCode, None, None, Access::Read).1);
        let (program, planning) = agent_command_with(AgentTool::ClaudeCode, None, None, None, Access::Read, true);
        assert_eq!(program, "claude");
        let line = planning.join(" ");
        assert!(line.contains("--permission-mode plan"), "{line}");
        assert!(!line.contains("--disallowedTools"), "plan mode does the holding back: {line}");
        assert!(line.contains("--permission-prompt-tool stdio"), "it still asks Deck: {line}");
        let (_, gemini) = agent_command_with(AgentTool::Gemini, None, None, None, Access::Read, true);
        assert_eq!(gemini, agent_command(AgentTool::Gemini, None, None, Access::Read).1, "others plan read-only");
    }

    fn line(tool: AgentTool, model: Option<&str>, access: Access) -> String {
        let (program, mut args) = agent_command(tool, model, None, access);
        if tool == AgentTool::ClaudeCode { args.truncate(args.len() - 6); }
        format!("{program} {}", args.join(" "))
    }

    #[test]
    fn claude_mcp_approvals_have_a_two_way_channel_at_full_access() {
        let (_, args) = agent_command(AgentTool::ClaudeCode, None, None, Access::Full);
        assert!(args.windows(2).any(|a| a == ["--permission-prompt-tool", "stdio"]));
        assert!(args.windows(2).any(|a| a == ["--input-format", "stream-json"]));
        let settings = args.windows(2).find(|a| a[0] == "--settings").expect("MCP ask rule");
        let value: serde_json::Value = serde_json::from_str(&settings[1]).unwrap();
        assert_eq!(value["permissions"]["ask"], serde_json::json!(["mcp__*", "Bash", "PowerShell", "Monitor"]), "commands come to Deck, which holds a trade");
        assert_eq!(value["permissions"]["allow"], serde_json::json!(["TaskCreate", "TaskUpdate"]));
        assert!(args.contains(&"bypassPermissions".to_string()));
    }

    #[test]
    fn configured_mcp_servers_and_plugins_are_not_disabled() {
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Gemini, AgentTool::Grok, AgentTool::Muse] {
            for access in [Access::Read, Access::Ask, Access::Edits, Access::Full] {
                let (_, args) = agent_command(tool, None, None, access);
                for arg in args {
                    assert!(!arg.contains("strict-mcp-config"), "unexpected MCP disable: {arg}");
                    assert!(!arg.contains("mcp_servers.") || !arg.contains("enabled=false"));
                    assert!(!arg.contains("features.plugins=false"));
                    assert!(!arg.contains("features.apps=false"));
                }
            }
        }
    }

    #[test]
    fn claude_read_only_allows_reads_without_bypassing_write_permissions() {
        let (_, args) = agent_command(AgentTool::ClaudeCode, None, None, Access::Read);
        assert!(args.windows(2).any(|a| a == ["--allowedTools", "Read,Glob,Grep"]));
        assert!(args.windows(2).any(|a| a == ["--disallowedTools", "Edit,Write,NotebookEdit,Bash"]));
        assert!(!args.iter().any(|a| a == "bypassPermissions"));
    }

    #[test]
    fn claude_code_commands() {
        assert_eq!(
            line(AgentTool::ClaudeCode, None, Access::Read),
            "claude -p --output-format stream-json --verbose --include-partial-messages --allowedTools Read,Glob,Grep --disallowedTools Edit,Write,NotebookEdit,Bash"
        );
        assert_eq!(
            line(AgentTool::ClaudeCode, Some("opus"), Access::Edits),
            "claude -p --output-format stream-json --verbose --include-partial-messages --model opus --permission-mode acceptEdits"
        );
        assert_eq!(
            line(AgentTool::ClaudeCode, Some("sonnet"), Access::Full),
            "claude -p --output-format stream-json --verbose --include-partial-messages --model sonnet --permission-mode bypassPermissions"
        );
    }

    #[test]
    fn asking_first_makes_claude_code_a_two_way_conversation_and_keeps_codex_exec_read_only() {
        assert_eq!(
            line(AgentTool::ClaudeCode, Some("opus"), Access::Ask),
            "claude -p --output-format stream-json --verbose --include-partial-messages --model opus --permission-mode default"
        );
        assert_eq!(line(AgentTool::Codex, None, Access::Ask), "codex exec --skip-git-repo-check --json --sandbox read-only -");
    }

    #[test]
    fn codex_commands() {
        assert_eq!(
            line(AgentTool::Codex, None, Access::Read),
            "codex exec --skip-git-repo-check --json --sandbox read-only -"
        );
        assert_eq!(
            line(AgentTool::Codex, Some("some-model"), Access::Edits),
            "codex exec --skip-git-repo-check --json --model some-model --sandbox workspace-write -"
        );
        assert_eq!(
            line(AgentTool::Codex, None, Access::Full),
            "codex exec --skip-git-repo-check --json --sandbox danger-full-access -"
        );
    }

    #[test]
    fn gemini_commands() {
        let (program, args) = agent_command(AgentTool::Gemini, Some("some-model"), Some("high"), Access::Read);
        assert!(program == "gemini" || program == "agy" || program == "antigravity");
        if program == "agy" || program == "antigravity" {
            let settings = agy_settings(Access::Read).unwrap();
            assert_eq!(args, ["--model", "some-model", "--effort", "high", "--settings", settings.as_str(), "--output-format", "stream-json", "--input-format", "stream-json"]);
        } else {
            assert_eq!(args, ["--model", "some-model", "--effort", "high", "-p", STDIN_INSTRUCTION]);
        }
        let (_, args) = agent_command(AgentTool::Gemini, None, None, Access::Full);
        if program == "agy" || program == "antigravity" {
            assert_eq!(args, ["--dangerously-skip-permissions", "--output-format", "stream-json", "--input-format", "stream-json"]);
        } else {
            assert_eq!(args, ["-p", STDIN_INSTRUCTION]);
        }
    }

    fn agy_rules(access: Access) -> serde_json::Value {
        serde_json::from_str(&agy_settings(access).expect("rules below Full")).unwrap()
    }

    #[test]
    fn agy_read_and_ask_refuse_every_way_of_changing_things() {
        for access in [Access::Read, Access::Ask] {
            let rules = agy_rules(access);
            // Replaces a saved `always-proceed`; `strict` would refuse reads.
            assert_eq!(rules["toolPermission"], "always-proceed");
            assert_eq!(rules["enableTerminalSandbox"], false);
            assert_eq!(rules["permissions"]["deny"], serde_json::json!(["write_file(*)", "command(*)", "mcp(*)"]));
        }
    }

    #[test]
    fn agy_edits_stay_in_the_workspace_and_run_no_commands() {
        let rules = agy_rules(Access::Edits);
        assert_eq!(rules["toolPermission"], "request-review", "always-proceed writes outside the workspace");
        assert_eq!(rules["permissions"]["allow"], serde_json::json!(["read_file(*)"]));
        let deny = rules["permissions"]["deny"].as_array().unwrap();
        assert!(deny.contains(&"command(*)".into()) && deny.contains(&"mcp(*)".into()), "{deny:?}");
        assert!(!deny.contains(&"write_file(*)".into()), "{deny:?}");
    }

    #[test]
    fn only_full_access_skips_agys_permissions() {
        assert_eq!(agy_settings(Access::Full), None);
        let line = |access| agent_command_in(AgentTool::Gemini, None, None, None, access, false, Some(&agy_path())).1;
        for access in [Access::Read, Access::Ask, Access::Edits] {
            let args = line(access);
            assert!(args.iter().any(|a| a == "--settings"), "{args:?}");
            assert!(!args.iter().any(|a| a == "--dangerously-skip-permissions" || a == "--sandbox" || a == "auto"), "{args:?}");
        }
        assert!(line(Access::Edits).windows(2).any(|a| a == ["--mode", "accept-edits"]));
        let full = line(Access::Full);
        assert!(full.iter().any(|a| a == "--dangerously-skip-permissions") && !full.iter().any(|a| a == "--settings"), "{full:?}");
    }

    /// A folder holding an empty `agy`, so the test does not depend on what
    /// is installed. It stays for the test run: its name is per-process.
    fn agy_path() -> String {
        let dir = std::env::temp_dir().join(format!("apx-agy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(if cfg!(windows) { "agy.cmd" } else { "agy" });
        std::fs::write(&file, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir.to_string_lossy().into_owned()
    }

    #[test]
    fn agy_reads_the_chat_from_stdin_as_a_message() {
        let line = agy_stdin_line("[User]: hi \"there\"\nsecond line");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1, "one NDJSON line");
        let value: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
        assert_eq!(value["event"], "user");
        assert_eq!(value["message"]["role"], "user");
        assert_eq!(value["message"]["content"], "[User]: hi \"there\"\nsecond line");
    }

    #[test]
    fn grok_commands() {
        let stream = ["--prompt-file", "/dev/stdin", "--output-format", "streaming-messages-json", "--include-partial-messages"];
        let (program, args) = agent_command(AgentTool::Grok, Some("grok-4.7"), Some("high"), Access::Read);
        assert_eq!(program, "grok");
        assert_eq!(&args[..stream.len()], stream);
        // Every access level also refuses trades, Full included.
        let trades: Vec<String> = grok_trades().iter().flat_map(|trade| ["--deny".to_string(), format!("MCPTool({trade})")]).collect();
        let access = |args: &[String]| args[stream.len()..].strip_suffix(&trades[..]).expect("ends with the trade rules").to_vec();
        assert_eq!(access(&args), ["--model", "grok-4.7", "--effort", "high", "--deny", "Edit", "--deny", "Write", "--deny", "Bash"]);
        assert_eq!(line(AgentTool::Grok, None, Access::Ask), line(AgentTool::Grok, None, Access::Read));
        let (_, args) = agent_command(AgentTool::Grok, None, None, Access::Edits);
        assert_eq!(access(&args), ["--allow", "Edit", "--allow", "Write", "--deny", "Bash"]);
        let (_, args) = agent_command(AgentTool::Grok, None, None, Access::Full);
        assert_eq!(access(&args), ["--always-approve"]);
    }

    /// The names Grok is given, which it matches as `server__tool`.
    #[test]
    fn grok_refuses_trades_by_name_and_still_looks_orders_up() {
        let rules: Vec<_> = grok_trades().iter().map(|rule| globset::Glob::new(rule).unwrap().compile_matcher()).collect();
        let refused = |tool: &str| rules.iter().any(|rule| rule.is_match(format!("marketplace__{tool}")));
        for tool in ["place_order", "placeOrder", "hl_place_order", "hlPlaceOrder", "place_market_order", "COINBASE_PLACE_ORDER", "create_order", "createMarketOrder",
            "COINBASE_CREATE_ORDER", "update_order", "edit_order", "replace_order", "new_order", "send_order", "amend_order", "cancel_order", "cancel_all_orders", "cancelAllOrders", "modify_order",
            "submit_order", "execute_trade", "place_trade", "create_trade", "close_trade", "trade", "trade_stock", "buy", "buy_stock", "buyStock", "market_buy", "marketBuy", "hl_buy_token",
            "sell", "sell_token", "limit_sell", "MARKET_SELL", "open_position", "openPosition", "hl_open_position", "close_position", "close_all_positions", "closePosition",
            "reduce_position", "flip_position", "open_long", "open_short", "openShort", "short_stock", "set_leverage", "updateLeverage", "add_margin", "swap", "swap_tokens", "execute_swap",
            "place_bet", "set_stop_loss", "updateStopLoss", "modify_take_profit", "setTakeProfit", "set_trailing_stop", "set_tp", "setSL", "set_tpsl",
            "exercise_option", "liquidate", "orders.place", "orders.cancel"] {
            assert!(refused(tool), "{tool}");
            assert!(apex_core::trade::is_trade(tool, &serde_json::Value::Null), "{tool} is refused, so it is a trade");
        }
        for tool in ["get_orders", "get_open_orders", "getOpenOrders", "list_orders", "order_history", "order_status", "order_book", "open_orders", "get_order_status", "get_replaced_orders",
            "get_closed_orders", "get_updated_orders", "list_sell_orders", "get_buying_power", "buying_power", "seller_info", "get_positions", "get_open_positions", "getOpenPositions", "get_trades",
            "trade_history", "recent_trades", "get_leverage", "get_quote", "swap_nodes", "set_loss_function", "create_border", "updateBorder", "create_reminder", "send_message", "short_url", "set_title", "get_asset"] {
            assert!(!refused(tool), "{tool}");
        }
        // An npm-installed Grok starts through cmd.exe, which takes 8191
        // characters, folder and model included.
        let length: usize = agent_command(AgentTool::Grok, Some("grok-4.7"), Some("high"), Access::Full).1.iter().map(|arg| arg.len() + 3).sum();
        assert!(length < 7500, "{length}");
    }

    #[test]
    fn effort_is_passed_in_each_tools_own_way() {
        let (_, claude) = agent_command(AgentTool::ClaudeCode, Some("opus"), Some("xhigh"), Access::Read);
        assert_eq!(&claude[..claude.len() - 6], &["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--model", "opus", "--effort", "xhigh", "--allowedTools", "Read,Glob,Grep", "--disallowedTools", "Edit,Write,NotebookEdit,Bash"]);

        let (_, codex) = agent_command(AgentTool::Codex, None, Some(" high "), Access::Read);
        assert_eq!(
            codex,
            ["exec", "--skip-git-repo-check", "--json", "-c", "model_reasoning_effort=\"high\"", "--sandbox", "read-only", "-"]
        );
    }

    #[test]
    fn effort_that_is_blank_or_not_a_plain_word_is_cleaned_or_dropped() {
        let (_, blank) = agent_command(AgentTool::Codex, None, Some("  "), Access::Read);
        assert!(!blank.contains(&"-c".to_string()));
        let (_, odd) = agent_command(AgentTool::Codex, None, Some("hi\"gh; x"), Access::Read);
        assert!(odd.contains(&"model_reasoning_effort=\"highx\"".to_string()), "{odd:?}");
    }

    #[test]
    fn a_blank_model_means_the_tools_default() {
        assert_eq!(
            line(AgentTool::ClaudeCode, Some("   "), Access::Edits),
            "claude -p --output-format stream-json --verbose --include-partial-messages --permission-mode acceptEdits"
        );
    }
}
