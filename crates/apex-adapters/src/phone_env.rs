//! Gives agents Deck's command line: environment
//! variables so `"$APEX_DECK_BIN" task <verb>` (every platform) and
//! `"$APEX_DECK_BIN" phone <verb>` (where Deck's simulator runs) can reach the
//! daemon, with prompt instructions for the commands available on this turn.

use std::ffi::OsString;
use std::path::PathBuf;

use apex_core::{Access, AgentTool, Backend, ParticipantConfig, TurnRequest};

/// Where an agent finds Deck: the daemon's own program, the socket the
/// daemon listens on, the thread the agent is in, and whether this machine
/// has the shared phone simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckEnv {
    pub bin: PathBuf,
    pub socket: PathBuf,
    pub room: String,
    pub simulator: bool,
}

/// The line added to a phone bot's prompt.
pub const PHONE_HINT: &str = "A shared iPhone simulator (Deck's Phone tab) is available for building and testing iPhone apps. Before using it, run: \"$APEX_DECK_BIN\" phone help\n";

/// The socket file name inside the daemon's data folder. The daemon
/// listens on it, and a test there checks the two names match.
pub const DAEMON_SOCKET: &str = "daemon.sock";

/// The variables to start this agent's process with. Empty when Deck's
/// command line is off or this agent does not use it. The socket reaches only
/// Full agents: any process holding it can call every open command.
pub fn deck_vars(deck: Option<&DeckEnv>, config: &ParticipantConfig) -> Vec<(&'static str, OsString)> {
    let Some(deck) = deck.filter(|_| config.has_deck_cli()) else { return Vec::new() };
    shell_vars(deck, config.id.as_str(), &config.display_name, matches!(config.access, Access::Full))
}

/// Every variable `deck_vars` may set, so a shell can drop inherited copies.
pub(crate) const VAR_NAMES: [&str; 5] = ["APEX_DECK_BIN", "APEX_DECK_PHONE_SOCKET", "APEX_DECK_ROOM", "APEX_DECK_BOT", "APEX_DECK_BOT_NAME"];

/// The variables for one bot. `full` is whether this turn, right now, is a
/// Full turn outside Plan: only then does it get the socket.
pub(crate) fn shell_vars(deck: &DeckEnv, bot: &str, name: &str, full: bool) -> Vec<(&'static str, OsString)> {
    let mut vars = vec![
        ("APEX_DECK_BIN", deck.bin.clone().into_os_string()),
        ("APEX_DECK_ROOM", OsString::from(&deck.room)),
        ("APEX_DECK_BOT", OsString::from(bot)),
        ("APEX_DECK_BOT_NAME", OsString::from(name)),
    ];
    if full {
        vars.insert(1, ("APEX_DECK_PHONE_SOCKET", deck.socket.clone().into_os_string()));
    }
    vars
}

/// What an API model is told about Deck's command line on a turn where its
/// shell is live at Full access: the delegate and run commands, and the
/// phone line. The caller decides that the turn qualifies.
pub(crate) fn api_hints(delegation_turn: Option<&str>, command_turn: Option<&str>, plan: bool, deck: &DeckEnv, config: &ParticipantConfig) -> String {
    let mut full = config.clone();
    full.access = Access::Full;
    let mut scratch = TurnRequest {
        delegation_turn: delegation_turn.map(str::to_owned),
        command_turn: command_turn.map(str::to_owned),
        plan,
        ..Default::default()
    };
    add_delegation_hint(&mut scratch, Some(deck), &full);
    add_command_hint(&mut scratch, Some(deck), &full);
    scratch.notes + &with_hint("", Some(deck), &full)
}

/// Codex filters inherited variables before running shell commands. Keep the
/// Deck values explicitly, without broadening the person's env policy.
pub(crate) fn codex_shell_flags(deck: Option<&DeckEnv>, config: &ParticipantConfig) -> Vec<String> {
    if !matches!(config.backend, Backend::Agent { tool: AgentTool::Codex, .. }) { return Vec::new(); }
    deck_vars(deck, config).into_iter().flat_map(|(name, value)| {
        let quoted = serde_json::to_string(&value.to_string_lossy()).expect("an environment string serializes");
        ["-c".into(), format!("shell_environment_policy.set.{name}={quoted}")]
    }).collect()
}

/// `system` with the phone line added, when this agent has the phone: the
/// Deck command line on a machine with the simulator.
pub fn with_hint(system: &str, deck: Option<&DeckEnv>, config: &ParticipantConfig) -> String {
    if deck.is_some_and(|deck| deck.simulator) && config.has_deck_cli() {
        format!("{system}\n{PHONE_HINT}")
    } else {
        system.to_string()
    }
}

/// The active turn ID belongs in the turn's notes so an already-running
/// Claude or Codex worker receives the current command on a follow-up.
pub(crate) fn add_delegation_hint(request: &mut TurnRequest, deck: Option<&DeckEnv>, config: &ParticipantConfig) {
    let Some(turn) = request.delegation_turn.as_deref() else { return };
    if deck.is_none() || !config.has_deck_cli() || config.access != Access::Full || request.plan {
        return;
    }
    request.notes.push_str(&format!(
        "\nFor independent tasks that should start while you keep working, run \"$APEX_DECK_BIN\" task delegate --turn {turn} '@handle' 'complete assignment' for each job. Use handles from this thread and give each worker the full instructions. When agent copies are enabled, assigning a different job to a busy or already assigned original starts a copy. Use the next available numbered handle (such as @handle-2 or @handle-3) to start a copy directly. For a review of unpublished edits, include a commit the teammate can access. Once Deck accepts the assignment, continue your own work. The ID expires when this turn ends. Keep it out of chat replies.\n"
    ));
    if cfg!(windows) {
        request.notes.push_str("In PowerShell, invoke the executable with & $env:APEX_DECK_BIN.\n");
    }
}

/// The live `task run` command for this turn, so an agent hands Deck a long
/// build instead of promising to carry on after its reply ends.
pub(crate) fn add_command_hint(request: &mut TurnRequest, deck: Option<&DeckEnv>, config: &ParticipantConfig) {
    let Some(turn) = request.command_turn.as_deref() else { return };
    if deck.is_none() || !config.has_deck_cli() || config.access != Access::Full || request.plan {
        return;
    }
    let wrap = if cfg!(windows) { "cmd /C \"...\"" } else { "sh -c '...'" };
    request.notes.push_str(&format!(
        "\nFor a command that takes more than about 2 minutes (a build, a full test run), run \"$APEX_DECK_BIN\" task run --turn {turn} -- <command> <args> from your task branch folder, then end your turn. Deck keeps it running after your reply ends and wakes you in this thread with the exit code and the last 40 lines. Wrap pipes or && in {wrap}. Never write that you will carry on when something finishes unless Deck is running it this way. The ID expires when this turn ends. Keep it out of chat replies.\n"
    ));
}

/// The `skill` command, for a Full agent that has no skill tools.
pub(crate) fn skills_hint(deck: Option<&DeckEnv>, config: &ParticipantConfig, plan: bool) -> String {
    if deck.is_none() || !config.has_deck_cli() || config.access != Access::Full || plan {
        return String::new();
    }
    let shell = if cfg!(windows) { " In PowerShell, invoke the executable with & $env:APEX_DECK_BIN." } else { "" };
    format!("\nDeck keeps skills: short guides for particular kinds of work, some written by the person. When a task clearly calls for one that isn't already attached, find it with \"$APEX_DECK_BIN\" skill search [words] and read it with \"$APEX_DECK_BIN\" skill load <id>. Load at most a few, say which one you used, and load none for simple questions.{shell}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::{AgentTool, Backend, ParticipantConfig, ParticipantId};

    fn bot(tool: AgentTool, access: Access) -> ParticipantConfig {
        let mut config: ParticipantConfig = serde_json::from_value(serde_json::json!({"id": "jig", "display_name": "Jigga", "backend": {"kind": "scripted", "lines": []}})).unwrap();
        config.backend = Backend::Agent { tool, model: None };
        config.id = ParticipantId::new("jig");
        config.access = access;
        config
    }
    fn env(simulator: bool) -> DeckEnv { DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room-1".into(), simulator } }
    fn names(vars: &[(&'static str, OsString)]) -> Vec<&'static str> { vars.iter().map(|(name, _)| *name).collect() }

    #[test]
    fn the_socket_reaches_only_full_agents() {
        let os = |text: &str| OsString::from(text);
        let vars = deck_vars(Some(&env(true)), &bot(AgentTool::ClaudeCode, Access::Full));
        assert_eq!(vars, vec![("APEX_DECK_BIN", os("/A/apex-daemon")), ("APEX_DECK_PHONE_SOCKET", os("/D/daemon.sock")),
            ("APEX_DECK_ROOM", os("room-1")), ("APEX_DECK_BOT", os("jig")), ("APEX_DECK_BOT_NAME", os("Jigga"))]);
        for access in [Access::Read, Access::Ask, Access::Edits] {
            let lower = deck_vars(Some(&env(true)), &bot(AgentTool::ClaudeCode, access));
            assert_eq!(names(&lower), vec!["APEX_DECK_BIN", "APEX_DECK_ROOM", "APEX_DECK_BOT", "APEX_DECK_BOT_NAME"], "{access:?}");
        }
    }

    #[test]
    fn deck_variables_are_set_without_the_simulator_and_the_phone_line_only_with_it() {
        let full = bot(AgentTool::Codex, Access::Full);
        assert_eq!(deck_vars(Some(&env(false)), &full), deck_vars(Some(&env(true)), &full), "the task command works where there is no simulator");
        assert!(deck_vars(None, &full).is_empty());
        assert_eq!(with_hint("You are Jigga.\n", Some(&env(true)), &full), format!("You are Jigga.\n\n{PHONE_HINT}"));
        assert_eq!(with_hint("You are Jigga.\n", Some(&env(false)), &full), "You are Jigga.\n");
        assert_eq!(with_hint("You are Jigga.\n", None, &full), "You are Jigga.\n");
    }

    #[test]
    fn every_agent_custom_command_and_text_api_model_gets_the_variables() {
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Gemini, AgentTool::Grok, AgentTool::Muse] {
            assert_eq!(deck_vars(Some(&env(false)), &bot(tool, Access::Full)).len(), 5, "{tool:?}");
            assert_eq!(with_hint("x\n", Some(&env(true)), &bot(tool, Access::Full)), format!("x\n\n{PHONE_HINT}"), "{tool:?}");
        }
        let mut custom = bot(AgentTool::ClaudeCode, Access::Full);
        custom.backend = Backend::Cli { program: "custom-agent".into(), args: vec![] };
        assert_eq!(deck_vars(Some(&env(true)), &custom).len(), 5);
        let mut api = bot(AgentTool::ClaudeCode, Access::Full);
        api.backend = Backend::OpenAiCompatible { base_url: "http://test.invalid".into(), model: "m".into(), api_key_env: None };
        assert_eq!(deck_vars(Some(&env(true)), &api).len(), 5);
        // Picture and video bots and scripted bots have no shell.
        api.media = Some(Default::default());
        assert!(deck_vars(Some(&env(true)), &api).is_empty());
        assert_eq!(with_hint("x\n", Some(&env(true)), &api), "x\n");
        let mut scripted = bot(AgentTool::ClaudeCode, Access::Full);
        scripted.backend = Backend::Scripted { lines: vec![] };
        assert!(deck_vars(Some(&env(true)), &scripted).is_empty());
    }

    #[test]
    fn api_hints_name_both_turn_ids_and_the_phone_and_skip_plan() {
        let mut api = bot(AgentTool::ClaudeCode, Access::Ask);
        api.backend = Backend::OpenAiCompatible { base_url: "http://test.invalid".into(), model: "m".into(), api_key_env: None };
        let hints = api_hints(Some("turn-1"), Some("cmd-1"), false, &env(true), &api);
        assert!(hints.contains("task delegate --turn turn-1") && hints.contains("task run --turn cmd-1") && hints.ends_with(PHONE_HINT), "{hints}");
        let plan = api_hints(Some("turn-1"), Some("cmd-1"), true, &env(false), &api);
        assert!(plan.is_empty(), "{plan}");
        assert_eq!(names(&shell_vars(&env(false), "jig", "Jigga", false)), vec!["APEX_DECK_BIN", "APEX_DECK_ROOM", "APEX_DECK_BOT", "APEX_DECK_BOT_NAME"]);
    }

    #[test]
    fn codex_shell_settings_keep_only_the_deck_variables() {
        let flags = codex_shell_flags(Some(&env(false)), &bot(AgentTool::Codex, Access::Full));
        assert_eq!(flags.len(), 10);
        assert_eq!(&flags[..2], &["-c", "shell_environment_policy.set.APEX_DECK_BIN=\"/A/apex-daemon\""]);
        assert!(flags.contains(&"shell_environment_policy.set.APEX_DECK_BOT_NAME=\"Jigga\"".to_string()));
        assert!(codex_shell_flags(None, &bot(AgentTool::Codex, Access::Full)).is_empty());
        assert!(codex_shell_flags(Some(&env(true)), &bot(AgentTool::ClaudeCode, Access::Full)).is_empty());
        let lower_flags = codex_shell_flags(Some(&env(true)), &bot(AgentTool::Codex, Access::Ask));
        assert_eq!(lower_flags.len(), 8);
        assert!(!lower_flags.iter().any(|f| f.contains("APEX_DECK_PHONE_SOCKET")));
    }

    #[test]
    fn command_hint_needs_a_full_turn_outside_plan() {
        let deck = env(false);
        let mut request = TurnRequest { command_turn: Some("cmd-1".into()), ..Default::default() };
        add_command_hint(&mut request, Some(&deck), &bot(AgentTool::ClaudeCode, Access::Full));
        assert!(request.notes.contains("task run --turn cmd-1 -- <command>"), "{}", request.notes);
        for (access, plan, grant) in [(Access::Edits, false, Some("cmd-1")), (Access::Full, true, Some("cmd-1")), (Access::Full, false, None)] {
            let mut request = TurnRequest { command_turn: grant.map(str::to_owned), plan, ..Default::default() };
            add_command_hint(&mut request, Some(&deck), &bot(AgentTool::Codex, access));
            assert!(request.notes.is_empty(), "{access:?} {plan}");
        }
    }

    #[test]
    fn delegation_hint_requires_a_granted_turn_with_full_deck_cli_access() {
        let deck = env(false);
        for (tool, access, deck, plan, grant) in [
            (AgentTool::Codex, Access::Read, Some(&deck), false, Some("turn-1")),
            (AgentTool::ClaudeCode, Access::Ask, Some(&deck), false, Some("turn-1")),
            (AgentTool::Codex, Access::Edits, Some(&deck), false, Some("turn-1")),
            (AgentTool::Codex, Access::Full, None, false, Some("turn-1")),
            (AgentTool::ClaudeCode, Access::Full, Some(&deck), true, Some("turn-1")),
            (AgentTool::ClaudeCode, Access::Full, Some(&deck), false, None),
        ] {
            let mut request = TurnRequest { notes: "existing".into(), delegation_turn: grant.map(str::to_owned), plan, ..Default::default() };
            add_delegation_hint(&mut request, deck, &bot(tool, access));
            assert_eq!(request.notes, "existing");
        }
    }
}
