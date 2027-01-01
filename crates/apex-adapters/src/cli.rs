use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use apex_core::{Access, 
    render_prompt, AgentTool, Approver, Backend, Decision, DeltaSink, NoApprover, Participant,
    ParticipantConfig, ParticipantError, Progress, ProgressSink, ProposedAction, Reply, TurnRequest,
};
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::ansi::AnsiStripper;
use crate::events::{self, EventReader, OutputFormat};
use crate::grok_images;
use crate::codex_server::{self, TurnError};
use crate::muse_server;
use crate::live_session::{Key, LiveTurn, Process, Slot};
use crate::presets::{agent_command_in, clean_effort, clean_model, codex_service_tier, output_format};
use crate::codex_hook;
use crate::phone_env::{self, DeckEnv};
use crate::{claude_session, report, BuildContext, Utf8Chunks};
use crate::owned_process::{OwnedChild, Registry};

mod computer_bridge;

/// How long a turn may go without any sign of life before the tool is
/// killed. Every update the tool sends restarts the clock, so long turns
/// that keep working are never cut off; the person can still press Stop.
const TURN_TIMEOUT: Duration = Duration::from_secs(900);

/// Claude models without thinking levels (Haiku, Sonnet 4.5) take no effort flag.
fn supports_effort_override(config: &ParticipantConfig) -> bool {
    match &config.backend {
        Backend::Agent { tool: AgentTool::Codex, .. } => true,
        Backend::Agent { tool: AgentTool::ClaudeCode, model } => {
            let model = model.as_deref().unwrap_or("").to_ascii_lowercase();
            !model.contains("haiku") && !(model.contains("sonnet") && (model.contains("4-5") || model.contains("4.5")))
        }
        _ => false,
    }
}

fn effective_turn_config(config: &ParticipantConfig, effort: Option<&str>) -> ParticipantConfig {
    let mut effective = config.clone();
    if supports_effort_override(config) {
        if let Some(effort) = effort.filter(|level| ["low", "medium", "high"].contains(level)) { effective.effort = Some(effort.into()); }
    }
    effective
}

const GATEWAY_CODEX_FLAGS: &[&str] = &[
    "-c", "features.plugins=false", "-c", "features.remote_plugin=false",
    "-c", "features.apps=false", "-c", "features.shell_tool=false",
    "-c", "features.unified_exec=false",
];

/// Per-process overrides: an empty table merges with user config, so disable
/// each server explicitly. Never log this listing: it can contain credentials.
fn codex_mcp_disable_flags(listing: &[u8]) -> Result<Vec<String>, ParticipantError> {
    let fail = || ParticipantError::Failed("Could not verify Codex MCP isolation; gateway turn refused.".into());
    let servers: Vec<serde_json::Value> = serde_json::from_slice(listing).map_err(|_| fail())?;
    let mut flags: Vec<String> = GATEWAY_CODEX_FLAGS.iter().map(|s| (*s).into()).collect();
    for server in servers {
        let name = server["name"].as_str().filter(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))).ok_or_else(fail)?;
        flags.extend(["-c".into(), format!("mcp_servers.{name}.enabled=false")]);
    }
    Ok(flags)
}

#[derive(Default)]
struct ModelOnlyRefusal {
    blocked: AtomicBool,
    wake: tokio::sync::Notify,
}
impl ModelOnlyRefusal {
    fn block(&self) { self.blocked.store(true,Ordering::SeqCst); self.wake.notify_one(); }
}
struct RefuseNative {
    refusal: std::sync::Arc<ModelOnlyRefusal>,
    review: bool,
}
#[async_trait]
impl Approver for RefuseNative {
    fn read_only_review(&self) -> bool { self.review }
    fn stop_on_approval(&self) -> bool { self.review }
    fn access_denied(&self, _action: ProposedAction) {
        if self.review { self.refusal.block(); }
    }
    async fn decide(&self, _action: ProposedAction) -> Decision {
        self.refusal.block();
        Decision::Reject
    }
}

/// A participant backed by a command-line tool.
///
/// Eligible Claude and Codex room turns continue a verified copy of the
/// room transcript. Other launches receive the full prompt. Custom commands
/// return stdout as their reply; supported agents stream protocol events.
#[derive(Clone)]
pub struct CliParticipant {
    config: ParticipantConfig,
    timeout: Duration,
    watchdog_managed: bool,
    live: Option<std::sync::Arc<Slot>>,
    cwd: Option<PathBuf>,
    path: Option<String>,
    /// Asked at the start of a turn while `path` isn't known.
    find_path: Option<fn() -> Option<String>>,
    codex_hook: Option<PathBuf>,
    temp: Option<PathBuf>,
    /// While the thread's Plan switch is on: the bot's own access, which a
    /// planning Claude gets back when the person agrees to start the work.
    plan: Option<Access>,
    /// Disable every tool for a text-only monitor turn.
    tools_disabled: bool,
    /// Set only by the progress/approval guard around a model-only turn.
    native_guarded: bool,
    review_scoped: bool,
    mcp_disabled: bool,
    isolation: Option<std::sync::Arc<crate::gateway_sandbox::Isolation>>,
    processes: Registry,
    cargo_target_dir: Option<PathBuf>,
    attachment_roots: Vec<PathBuf>,
    /// Deck's command line and shared phone. See phone_env.rs.
    deck: Option<DeckEnv>,
    /// Where daemon data lives, for bot jail storage.
    pub data_dir: Option<PathBuf>,
    /// Observed public IP addresses of this host.
    pub observed_addrs: Vec<std::net::IpAddr>,
    computer: Option<apex_core::ComputerTurn>,
    /// A tool-free turn may still carry the host-issued computer server, and nothing else.
    computer_only: bool,
    /// A tool-free turn that signs in with the person's own provider login,
    /// as on a Mac, instead of the Linux jail's separate Deck login.
    own_login: bool,
    /// When `own_login` is set for Gemini, run `agy` with strict deny-all
    /// settings instead of requiring the standalone `gemini` CLI.
    prefer_agy: bool,
    code_mode: Option<crate::code_mode_mcp::Launch>,
    /// A reply bridge accepts frames in round zero and feeds private tool results to later rounds.
    reply_round: Option<usize>,
    code_mode_cancel: std::sync::Arc<crate::code_mode_mcp::Cancellation>,
    /// Skills the agent may look up itself.
    skills: Option<apex_core::deck_skills::AgentSkills>,
    /// Where the person's own settings are, if not in their home folder.
    home: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodeModeTransport { Mcp, Reply }

/// A start with Deck's approval hook, and the arguments that load it.
struct Hooked {
    hook: codex_hook::Hook,
    args: Vec<String>,
    unloaded: Unloaded,
}

/// Points `agy` at another settings folder, the one that holds Deck's hook.
const GEMINI_FOLDER_FLAG: &str = "gemini_dir";

/// The program stopped because it doesn't know `flag`.
fn refuses_flag(errors: &str, flag: &str) -> bool {
    const UNKNOWN: [&str; 6] = ["not defined", "unknown", "unrecognized", "unrecognised", "unexpected argument", "invalid option"];
    errors.to_lowercase().lines().any(|line| {
        line.contains(&format!("-{flag}")) && UNKNOWN.iter().any(|word| line.contains(word))
    })
}

/// What to do with a program that hasn't said the hook is loaded.
#[derive(Clone, Copy, PartialEq)]
enum Unloaded {
    /// Stop it at its first line, and start it with trading refused.
    Stop,
    /// Let it run: it would have run without the hook.
    CarryOn,
}

impl CliParticipant {
    pub fn new(config: ParticipantConfig) -> Self {
        Self { config, live: None, timeout: TURN_TIMEOUT, watchdog_managed: false, cwd: None, path: None, find_path: None, codex_hook: None, temp: None, plan: None, tools_disabled: false, native_guarded: false, review_scoped: false, mcp_disabled: false, isolation: None, processes: Registry::default(), cargo_target_dir: None, attachment_roots: Vec::new(), deck: None, data_dir: None, observed_addrs: Vec::new(), computer: None, computer_only: false, own_login: false, prefer_agy: false, code_mode: None, reply_round: None, code_mode_cancel: Default::default(), skills: None, home: None }
    }

    /// Start a conversation turn with tools disabled at both the CLI and
    /// protocol boundaries. Known agents use provider-specific tool removal and private process isolation.
    pub fn with_tools_disabled(mut self) -> Self {
        self.tools_disabled = true;
        self.mcp_disabled = true;
        self.config.access = Access::Read;
        self.skills = None;
        self.deck = None;
        self.codex_hook = None;
        self
    }

    /// Reuse a pre-staged, verified `Isolation` sandbox without re-staging
    /// credentials (avoids TOCTOU between verification and spawn).
    pub(crate) fn with_isolation(
        mut self,
        isolation: std::sync::Arc<crate::gateway_sandbox::Isolation>,
    ) -> Self {
        self.cwd = None;
        self.codex_hook = None;
        self.temp = None;
        self.isolation = Some(isolation);
        self.cargo_target_dir = None;
        self.deck = None;
        self
    }

    /// A tool-free turn that uses the person's own provider login on Linux,
    /// as every turn does on a Mac. Claude skips the jail, relying on the same
    /// protocol-level tool refusal as on a Mac; the other agents already run
    /// tool-free turns in the isolated sandbox with a copy of the own login.
    pub fn with_own_login(mut self) -> Self {
        self = self.with_tools_disabled();
        self.own_login = true;
        self
    }

    /// A tool-free `/compact` turn for Gemini using `agy` directly with strict
    /// deny-all settings and the person's own Antigravity login.
    pub fn with_own_login_agy(mut self) -> Self {
        self = self.with_own_login();
        self.prefer_agy = true;
        self
    }

    /// True when this tool-free own-login turn runs `agy` directly (strict
    /// deny-all settings + protocol-level native-action guard, matching
    /// Claude's own-login `/compact` route).
    fn own_login_agy(&self) -> bool {
        (self.own_login || (self.computer_only && self.computer_on()))
            && self.tools_disabled
            && matches!(self.config.backend, Backend::Agent { tool: AgentTool::Gemini, .. })
            && (self.prefer_agy || !crate::has_executable_on_path("gemini", self.path.as_deref()))
            && crate::has_executable_on_path("agy", self.path.as_deref())
    }

    /// Before another `agy` start in the same turn: its private copy of the sign-in can't renew itself.
    async fn renew_agy(&self) -> Result<(), ParticipantError> {
        let Some(isolation) = self.isolation.as_ref().filter(|_| self.own_login_agy()) else { return Ok(()) };
        match isolation.restage_agy() {
            Err(error) if crate::gateway_sandbox::Isolation::blames_sign_in(&error) => {
                crate::catalog::ask_agy("agy", self.path.as_deref()).await;
                isolation.restage_agy()
            }
            done => done,
        }
    }

    /// Whether this turn runs in the Linux jail with Deck's own logins.
    #[cfg(unix)]
    fn jailed(&self) -> bool {
        self.isolation.is_none() && !(self.own_login && self.tools_disabled) && crate::linux_jail::should_jail(self.config.access)
    }

    #[cfg(test)]
    pub(crate) fn isolate_for_test(&mut self, isolation: crate::gateway_sandbox::Isolation) {
        self.isolation = Some(std::sync::Arc::new(isolation));
    }

    /// `sign_in_hint`, naming Deck's own login when the jail used it.
    pub(crate) fn sign_in_hint(&self, program: &str, summary: &str) -> Option<&'static str> {
        let hint = sign_in_hint(program, summary)?;
        #[cfg(unix)]
        if self.jailed() {
            return Some("To fix: this agent runs below Full access, so it signs in with Deck's own login, not your terminal one. Run `apex`, type /login, sign in to this provider, then send your message again.");
        }
        // A private Antigravity turn on a gateway machine copies the gateway's login, not the person's.
        if self.isolation.is_some() && hint.contains("`agy`") && std::env::var_os("APEX_GATEWAY_AGY_HOME").is_some() {
            return Some(crate::gateway_sandbox::GATEWAY_AGY_SIGN_IN);
        }
        Some(hint)
    }

    /// A tool-free turn that also accepts `TurnRequest::computer`: the one
    /// host-issued server is added on top of every tool-free restriction.
    pub fn with_computer_tools_only(mut self) -> Self {
        self = self.with_tools_disabled();
        self.computer_only = true;
        self
    }

    /// Whether this turn really carries the computer server. Workers get it
    /// through their tools; a tool-free turn only through `computer_only`.
    fn computer_on(&self) -> bool {
        self.computer.is_some() && (self.computer_only || (!self.mcp_disabled && !self.tools_disabled))
    }

    fn code_mode_transport(&self) -> Option<CodeModeTransport> {
        if self.tools_disabled || self.mcp_disabled || self.review_scoped || self.isolation.is_some()
            || !crate::code_mode_policy::policy(self.data_dir.as_deref()).enabled() {
            return None;
        }
        #[cfg(unix)]
        if crate::linux_jail::should_jail(self.config.access) { return None; }
        match self.config.backend {
            Backend::Agent { tool: AgentTool::ClaudeCode | AgentTool::Codex, .. }
                if self.codex_hook.as_ref().is_some_and(|p| p.is_file()) => Some(CodeModeTransport::Mcp),
            Backend::Agent { tool: AgentTool::Gemini, .. } if self.cwd.is_some() => Some(CodeModeTransport::Reply),
            _ => None,
        }
    }

    fn cli_toolbox(&self) -> crate::api_tools::ToolBox {
        let context = BuildContext {
            cwd: self.cwd.clone(), path: self.path.clone(), temp: self.temp.clone(),
            cargo_target_dir: self.cargo_target_dir.clone(), attachment_roots: self.attachment_roots.clone(),
            data_dir: self.data_dir.clone(), observed_addrs: self.observed_addrs.clone(), skills: self.skills.clone(),
            ..Default::default()
        };
        crate::api_tools::ToolBox::new_with_bot(&context, self.config.id.to_string())
    }

    /// The program that relays Deck's tools to the agent: Deck itself.
    fn bridge_helper(&self) -> Option<PathBuf> {
        self.codex_hook.clone().or_else(|| self.deck.as_ref().map(|deck| deck.bin.clone())).filter(|p| p.is_file())
    }

    /// Below Full, Claude asks about commands itself, but it runs one the
    /// person allowed in Claude's own settings without a word. Deck's check
    /// runs first there, and has Claude ask when the command may trade.
    fn check_claude_commands(&self, args: &mut [String]) {
        if self.config.access == Access::Full || (self.config.access == Access::Read && self.plan.is_none()) {
            return;
        }
        #[cfg(unix)]
        let jailed = self.jailed();
        #[cfg(not(unix))]
        let jailed = false;
        let Some(helper) = self.bridge_helper().map(|helper| if jailed { PathBuf::from(codex_hook::JAILED_HELPER) } else { helper }) else { return };
        let Some(settings) = args.iter().position(|arg| arg == "--settings").and_then(|at| args.get_mut(at + 1)) else { return };
        if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(settings) {
            value["hooks"] = codex_hook::claude_check(&helper);
            *settings = value.to_string();
        }
    }

    /// The skills this turn may look up, however they reach the agent.
    fn skills_on(&self) -> bool {
        !self.tools_disabled && !self.mcp_disabled && self.isolation.is_none() && self.skills.as_ref().is_some_and(|skills| skills.allowed())
    }

    /// Whether to open the bridge for skills alone, where Code Mode doesn't.
    /// Claude only: a bridge would cost Codex its retained session each turn.
    fn skills_bridge_on(&self) -> bool {
        #[cfg(unix)]
        if crate::linux_jail::should_jail(self.config.access) { return false; }
        self.skills_on() && self.bridge_helper().is_some()
            && matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. })
    }

    /// How this turn's agent is told to find skills: through the bridge, or
    /// with Deck's command line where a Full agent has only that.
    fn skills_hint(&self, bridged: bool) -> String {
        if !self.skills_on() { return String::new(); }
        if bridged { return crate::code_mode_mcp::SKILLS_HINT.into(); }
        phone_env::skills_hint(self.deck.as_ref(), &self.config, self.plan.is_some())
    }

    /// Every review uses a freshly scoped provider. Native Work agy has
    /// per-invocation Read deny rules. Other routes use the talk-only adapter.
    fn for_review(&self, request: &mut TurnRequest) -> Self {
        let native_agy = !self.tools_disabled
            && matches!(self.config.backend, Backend::Agent { tool: AgentTool::Gemini, .. });
        let mut scoped = self.clone();
        if !native_agy {
            scoped = scoped.with_tools_disabled();
            scoped.cwd = None;
            request.cwd = None;
        }
        scoped.review_scoped = true;
        scoped.native_guarded = false;
        scoped.config.access = Access::Read;
        scoped.plan = None;
        scoped.computer = None;
        scoped.computer_only = false;
        scoped.deck = None;
        scoped.skills = None;
        scoped.codex_hook = None;
        scoped.code_mode = None;
        scoped.live = None;
        scoped.attachment_roots.clear();
        // Rebuild the provider's sandbox with this turn's permissions. A
        // sandbox inherited from a device turn could still admit its socket.
        scoped.isolation = None;
        request.computer = None;
        request.access = Some(Access::Read);
        request.plan = false;
        scoped
    }

    /// Disable personal MCP servers for a gateway turn. Unsupported backends
    /// refuse the turn rather than inheriting the operator's configuration.
    pub fn with_mcp_disabled(mut self) -> Self {
        self.mcp_disabled = true;
        if matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. }) {
            self.tools_disabled = true;
        }
        self
    }

    /// Run the tool in the folder, and with the PATH, given by `context`.
    pub fn with_context(mut self, context: &BuildContext) -> Self {
        self.watchdog_managed = context.watchdog_managed;
        self.live = context.live_sessions.then(|| std::sync::Arc::new(Slot::new(context.process_registry.clone(), self.config.id.clone())));
        self.attachment_roots = context.attachment_roots.iter().filter_map(|root| root.canonicalize().ok()).collect();
        self.cwd = context.cwd.clone();
        self.path = context.path.clone();
        self.find_path = context.find_path;
        self.codex_hook = context.codex_hook.clone();
        self.temp = context.temp.clone();
        self.processes = Registry::new(context.process_registry.clone());
        self.cargo_target_dir = context.cargo_target_dir.clone();
        self.deck = context.deck.clone();
        self.skills = context.skills.clone();
        self.data_dir = context.data_dir.clone();
        self.observed_addrs = context.observed_addrs.clone();
        self
    }

    /// Look for the person's settings here. For tests.
    #[doc(hidden)]
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The program and arguments for this participant's backend, and how
    /// to read what it prints.
    fn command_line(&self) -> Result<(String, Vec<String>, OutputFormat), ParticipantError> {
        if self.mcp_disabled && self.isolation.is_none() && (self.tools_disabled && !matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. }) || !matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode | AgentTool::Codex, .. })) {
            return Err(ParticipantError::Failed("This CLI has no verified MCP isolation; gateway turn refused.".into()));
        }
        match &self.config.backend {
            Backend::Cli { .. } if self.tools_disabled => Err(ParticipantError::Failed("This CLI does not have a verified tool-free mode, so the monitor check did not run.".into())),
            Backend::Cli { program, args } => Ok((program.clone(), args.clone(), OutputFormat::Text)),
            Backend::Agent { tool, model } => {

                let (mut program, mut args) =
                    agent_command_in(*tool, model.as_deref(), self.config.effort.as_deref(), self.config.speed, self.config.access, self.plan.is_some(), self.path.as_deref());
                if self.mcp_disabled && *tool == AgentTool::Gemini {
                    if self.own_login_agy() {
                        // Strict headless mode refuses every native action,
                        // matching the gateway Antigravity route.
                        program = "agy".into();
                        args = vec![
                            "--disable-slash-commands".into(),
                            "--settings".into(),
                            r#"{"toolPermission":"strict","enableTerminalSandbox":false,"permissions":{"deny":["read_file(*)","write_file(*)","command(*)","mcp(*)","web(*)"]}}"#.into(),
                            "--output-format".into(),
                            "stream-json".into(),
                            "--input-format".into(),
                            "stream-json".into(),
                        ];
                    } else {
                        // Never attach Antigravity's existing background service.
                        program = "gemini".into();
                        args = vec!["-p".into(), "Read the conversation from stdin and answer the final user message.".into()];
                    }
                    if let Some(model) = clean_model(model.as_deref()) { args.extend(["--model".to_owned(), model.to_owned()]); }
                    if let Some(effort) = clean_effort(self.config.effort.as_deref()) { args.extend(["--effort".to_owned(), effort]); }
                }
                if self.mcp_disabled && *tool == AgentTool::Muse {
                    args.extend(["-c".into(), "plugins.enabled=false".into()]);
                }
                if self.mcp_disabled && *tool == AgentTool::Grok {
                    args.extend(["--tools".into(), "".into(), "--no-subagents".into()]);
                }
                if *tool == AgentTool::Codex {
                    args.splice(1..1, phone_env::codex_shell_flags(self.deck.as_ref().filter(|_| !self.tools_disabled), &self.config));
                }
                if self.tools_disabled && *tool == AgentTool::Grok {
                    let mut safe = Vec::with_capacity(args.len() + 1);
                    let mut i = 0;
                    while i < args.len() {
                        if args[i] == "--allow" {
                            i += 2;
                        } else if args[i] == "--yolo" {
                            i += 1;
                        } else {
                            safe.push(args[i].clone());
                            i += 1;
                        }
                    }
                    safe.push("--disable-web-search".into());
                    args = safe;
                }
                if self.tools_disabled && *tool == AgentTool::Muse { args.splice(1..1, ["--preset".into(), "empty".into()]); }
                if self.tools_disabled && *tool == AgentTool::ClaudeCode {
                    let mut safe = Vec::with_capacity(args.len());
                    let mut i = 0;
                    while i < args.len() {
                        if matches!(args[i].as_str(), "--settings" | "--permission-mode" | "--add-dir" | "--allowedTools") {
                            i += 2;
                        } else {
                            safe.push(args[i].clone());
                            i += 1;
                        }
                    }
                    if self.config.speed == Some(apex_core::Speed::Fast) {
                        safe.extend(["--settings".to_owned(), r#"{"fastMode":true}"#.to_owned()]);
                    }
                    // `--safe-mode` also drops `--mcp-config` servers, with no error
                    // (checked against Claude Code 2026-11-01), so a computer turn
                    // relies on the other flags here and on the host's no-CLAUDE.md env.
                    if !self.computer_on() { safe.push("--safe-mode".to_owned()); }
                    safe.extend(["--restricted", "--tools", "", "--strict-mcp-config", "--setting-sources", ""].into_iter().map(str::to_owned));
                    args = safe;
                }
                if *tool == AgentTool::ClaudeCode && !self.tools_disabled {
                    self.check_claude_commands(&mut args);
                }
                if *tool == AgentTool::ClaudeCode && self.computer_on() {
                    if let Some(computer) = &self.computer {
                        args.extend(["--mcp-config".into(),crate::computer::claude_config(computer).to_string()]);
                    }
                }
                if *tool == AgentTool::Muse && self.computer_on() {
                    if let Some(computer) = &self.computer {
                        args.extend(crate::computer::muse_flags(computer));
                    }
                }
                Ok((program.clone(), args, output_format(*tool, &program)))
            }
            _ => Err(ParticipantError::NotConfigured("backend is not a command-line tool".into())),
        }
    }

    /// Start `program` in the workspace folder with every standard stream
    /// connected to us.
    fn start(&self, program: &str, args: &[String]) -> Result<OwnedChild, ParticipantError> {
        self.start_with(program, args, &[])
    }

    /// `start`, with extra environment variables for the program.
    fn start_with(&self, program: &str, args: &[String], env: &[(&str, std::ffi::OsString)]) -> Result<OwnedChild, ParticipantError> {
        self.start_with_hook(program, args, env, None)
    }

    fn start_with_hook(
        &self,
        program: &str,
        args: &[String],
        env: &[(&str, std::ffi::OsString)],
        hook: Option<&codex_hook::Hook>,
    ) -> Result<OwnedChild, ParticipantError> {
        #[cfg(unix)]
        if self.jailed() {
            let bwrap = crate::gateway_sandbox::find_bwrap(self.path.as_deref());
            match crate::linux_jail::state(bwrap.as_deref()) {
                crate::linux_jail::JailState::Fails(reason) => return Err(ParticipantError::Failed(reason)),
                crate::linux_jail::JailState::Works => {}
            }
            let bwrap = bwrap.ok_or_else(|| {
                ParticipantError::Failed(format!("{}: it isn't installed", crate::linux_jail::probe::NEEDS_ADMIN))
            })?;
            return self.start_jailed(program, args, env, &bwrap, hook);
        }
        // Full is the execution grant; folder taint does not require a second approval.
        let mut command = if let Some(isolation) = &self.isolation {
            isolation.command(program, args, self.path.as_deref())?
        } else {
            let mut command = Command::new(crate::executable::program(program, self.path.as_deref()));
            command.args(args);
            command
        };
        command.envs(env.iter().map(|(name, value)| (*name, value)));
        command.env_remove("APEX_CODE_MODE_ENDPOINT");
        command.env_remove("APEX_CODE_MODE_TOKEN");
        if let Some(launch) = &self.code_mode { command.envs(launch.env()); }
        for key in crate::computer::ENV_KEYS { command.env_remove(key); }
        if self.computer_on() && !self.bridges_computer() {
            if let Some(computer)=&self.computer {command.envs(crate::computer::env(computer));}
            if self.computer_only { command.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"); }
        }
        // Every agent gets Deck's command line; see phone_env.rs.
        // A text-only monitor turn has no tools, so it gets nothing.
        command.envs(phone_env::deck_vars(self.deck.as_ref().filter(|_| !self.tools_disabled), &self.config));
        // An API key overrides Muse's subscription sign-in and bills per
        // use, so a Muse bot never sees one.
        if program == "muse" {
            command.env_remove(muse_server::API_KEY_ENV);
        }
        // Claude ships the tools that keep a bot's to-do list switched off.
        // They change no file and run nothing: they only record the plan.
        if matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. }) {
            command.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
        }

        // Keep colour codes and progress animations out of the reply.
        command.env("NO_COLOR", "1").env("TERM", "dumb");
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        // Scratch files land in the thread's temp folder when it exists.
        if let Some(temp) = self.temp.as_ref().filter(|dir| dir.is_dir() && self.isolation.is_none()) {
            command.env("TMPDIR", temp).env("TMP", temp).env("TEMP", temp);
        }
        if let Some(target_dir) = &self.cargo_target_dir { command.env("CARGO_TARGET_DIR", target_dir); }
        if let Some(cwd) = self.cwd.as_ref().filter(|_| self.isolation.is_none()) {
            // A missing folder would otherwise be reported as a missing program.
            if !cwd.is_dir() {
                return Err(ParticipantError::Failed(format!(
                    "the workspace folder {} does not exist",
                    cwd.display()
                )));
            }
            command.current_dir(cwd);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // An isolated command's environment is the sandbox's, not the daemon's.
        let spawned = if self.isolation.is_some() { self.processes.spawn_cleared(&mut command) } else { self.processes.spawn(&mut command) };
        spawned
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => {
                    ParticipantError::NotConfigured(format!("program `{program}` was not found"))
                }
                _ => ParticipantError::Failed(format!("could not start `{program}`: {e}")),
            })
    }

    #[cfg(unix)]
    fn start_jailed(
        &self,
        program: &str,
        args: &[String],
        env: &[(&str, std::ffi::OsString)],
        bwrap: &Path,
        hook: Option<&codex_hook::Hook>,
    ) -> Result<OwnedChild, ParticipantError> {
        let cwd = if let Some(cwd) = &self.cwd {
            if !cwd.is_dir() {
                return Err(ParticipantError::Failed(format!(
                    "the workspace folder {} does not exist",
                    cwd.display()
                )));
            }
            cwd.clone()
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/tmp"))
        };
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
        let data_dir = self.data_dir.clone().unwrap_or_else(|| home.join(".local/share/apex-deck"));
        let room = self.deck.as_ref().map(|p| p.room.as_str()).unwrap_or("room");
        let bot = self.config.id.as_str();
        let path_os = self.path.as_ref().map(|p| std::ffi::OsString::from(p)).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
        let program_path = crate::executable::program(program, self.path.as_deref());

        let mut spec = crate::linux_jail::build_spec(
            Path::new(&program_path),
            args,
            &cwd,
            self.config.access,
            Some(&self.config.backend),
            &home,
            &data_dir,
            room,
            bot,
            &path_os,
            &self.attachment_roots,
            &[],
            &[],
        ).map_err(|e| ParticipantError::Failed(e.to_string()))?;

        for (k, v) in env {
            spec.provider_env.push((k.to_string(), v.clone()));
        }

        #[cfg(target_os = "linux")]
        {
            let mut jailed = crate::linux_jail::launch::jailed_command(&spec, bwrap)
                .map_err(|e| ParticipantError::Failed(e.to_string()))?;
            jailed.command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let (child, control) = jailed.spawn(&self.processes)
                .map_err(|e| ParticipantError::Failed(format!("could not start `{program}`: {e}")))?;
            let net = std::sync::Arc::new(crate::linux_jail::proxy::Internet {
                observed: std::sync::Mutex::new(self.observed_addrs.clone()),
            });
            let purposes = if let Some(hook) = hook {
                let token = hook.token.as_deref().unwrap_or_default().to_string();
                let sender = hook.sender().expect("jailed hook sender");
                crate::linux_jail::DaemonPurposes::with_hook(net, token, sender)
            } else {
                crate::linux_jail::DaemonPurposes::new(net)
            };
            tokio::spawn(crate::linux_jail::channel::serve(control, std::sync::Arc::new(purposes)));
            Ok(child)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (bwrap, hook);
            Err(ParticipantError::Failed("Linux agent jail is only available on Linux".into()))
        }
    }

fn random_token() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut bytes);
    } else {
        use std::hash::{BuildHasher, Hasher};
        let h1 = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let h2 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        bytes[..8].copy_from_slice(&h1.to_le_bytes());
        bytes[8..].copy_from_slice(&h2.to_le_bytes()[..8]);
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

    /// A Codex turn through its app server, which reports the reply as it
    /// is written. An unavailable server refuses the turn: exec cannot
    /// enforce Deck MCP approval cards.
    async fn run_codex_server(
        &self,
        model: Option<&str>,
        prompt: &str,
        images: &[crate::attachments::Image],
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        self.run_codex_turn(model, prompt, None, images, on_progress, approver, None).await
    }

    async fn start_codex(&self) -> Result<(OwnedChild, Option<codex_hook::Hook>), ParticipantError> {
        let program = "codex";
        let mut args: Vec<String> = codex_server::ARGS.iter().map(|a| a.to_string()).collect();
        args.extend(phone_env::codex_shell_flags(self.deck.as_ref().filter(|_| !self.tools_disabled), &self.config));
        if self.mcp_disabled {
            let mut inventory_args: Vec<String> = GATEWAY_CODEX_FLAGS.iter().map(|s|(*s).into()).collect();
            inventory_args.extend(["mcp".into(), "list".into(), "--json".into()]);
            let mut inventory=self.start(program,&inventory_args)?;
            drop(inventory.stdin.take());
            let mut stdout=inventory.stdout.take().expect("stdout piped");
            let mut stderr=inventory.stderr.take().expect("stderr piped");
            let collected=tokio::time::timeout(Duration::from_secs(20),async {
                let mut out=Vec::new();let mut err=Vec::new();
                let (status,read_out,read_err)=tokio::join!(inventory.wait(),stdout.read_to_end(&mut out),stderr.read_to_end(&mut err));
                let fail=|_|ParticipantError::Failed("Could not inspect Codex MCP configuration.".into());
                read_out.map_err(fail)?;read_err.map_err(fail)?;
                Ok::<_,ParticipantError>(std::process::Output{status:status.map_err(fail)?,stdout:out,stderr:err})
            }).await;
            inventory.terminate_tree().await.map_err(ParticipantError::CleanupIncomplete)?;
            let output=collected.map_err(|_|ParticipantError::Failed("Codex MCP isolation check timed out.".into()))??;
            if !output.status.success() {
                return Err(ParticipantError::Failed("Could not inspect Codex MCP configuration; gateway turn refused.".into()));
            }
            args.extend(codex_mcp_disable_flags(&output.stdout)?);
        }
        // Disable inherited servers first, then install the host-issued replacement.
        // An existing reserved-name entry must not disable this turn's tools.
        if let Some(computer)=self.computer.as_ref().filter(|_|self.computer_on()) {args.extend(crate::computer::codex_flags(computer));}
        if let (Some(launch), Some(helper)) = (&self.code_mode, &self.bridge_helper()) {
            args.extend(launch.codex_flags(helper));
        }
        // Deck's catch-all MCP approval; see codex_hook.rs. A helper that
        // has gone would make Codex run every tool unasked, so check first.
        let hook = self.codex_hook.as_deref().filter(|helper| !self.mcp_disabled && helper.is_file()).and_then(|helper| {
            #[cfg(unix)]
            if self.jailed() {
                let token = Self::random_token();
                let helper_path = Path::new(crate::linux_jail::INIT_PATH);
                return Some(codex_hook::Hook::bind_jailed(helper_path, token));
            }
            codex_hook::Hook::bind(helper).map_err(|e| eprintln!("[apex-deck] Codex approval hook unavailable: {e}")).ok()
        });
        let mut env = Vec::new();
        if let Some(hook) = &hook {
            args.extend(["-c".to_string(), hook.flag()]);
            if let Some(socket) = hook.socket() {
                env.push((codex_hook::SOCKET_ENV, socket.into_os_string()));
            }
        }
        #[cfg(unix)]
        if self.jailed() {
            if let Some(data_dir) = &self.data_dir {
                let program_path = crate::executable::program("codex", self.path.as_deref());
                let path_os = self.path.as_ref().map(|p| std::ffi::OsString::from(p)).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
                crate::linux_jail::refresh::ensure(&self.processes, data_dir, AgentTool::Codex, Path::new(&program_path), &path_os)
                    .await
                    .map_err(|e| ParticipantError::Failed(e.to_string()))?;
            }
        }
        let child = self.start_with_hook(program, &args, &env, hook.as_ref())?;
        Ok((child, hook))
    }

    async fn run_codex_turn(
        &self, model: Option<&str>, prompt: &str, follow_up: Option<&str>, images: &[crate::attachments::Image],
        on_progress: ProgressSink<'_>, approver: &dyn Approver, live: Option<&mut LiveTurn>,
    ) -> Result<Reply, ParticipantError> {
        let program = "codex";
        let effort = clean_effort(self.config.effort.as_deref());
        // Only the Linux jail counts as an external sandbox. A `cfg!` test alone
        // would still make the compiler resolve `linux_jail`, which Windows lacks.
        #[cfg(target_os = "linux")]
        let external_sandbox = crate::linux_jail::should_jail(self.config.access);
        #[cfg(not(target_os = "linux"))]
        let external_sandbox = false;
        let turn = codex_server::Turn {
            model: clean_model(model),
            effort: effort.as_deref(),
            service_tier: self.config.speed.map(codex_service_tier),
            external_sandbox,
            access: self.config.access,
            cwd: self.cwd.as_ref().map(|dir| dir.to_string_lossy().into_owned()),
            plan: self.plan.is_some(),
            mcp_disabled: self.mcp_disabled,
            tools_disabled: self.tools_disabled,
            trusted_computer: self.computer_on(),
        };
        let result = if let Some(live) = live {
            let run = match live.process.take() {
                Some(Process::Codex(process, hook)) => Ok((process, hook)),
                _ => {
                    let (child, hook) = self.start_codex().await?;
                    codex_server::CodexLive::start(child, &turn, hook.as_ref(), on_progress).await
                        .map(|process| (process, hook))
                }
            };
            match run {
                Ok((mut process, hook)) => {
                    let result = process.turn(&turn, follow_up.unwrap_or(prompt), on_progress, approver, hook.as_ref(), images).await;
                    if follow_up.is_some() && matches!(result, Err(TurnError::Unavailable(_))) {
                        // No turn/start was delivered. Retire before retrying, and use
                        // the full transcript with a fresh worker in this same turn.
                        process.close().await.map_err(|_| ParticipantError::CleanupIncomplete("Codex session cleanup failed".into()))?;
                        live.tail = None;
                        let (child, hook) = self.start_codex().await?;
                        return codex_server::run_with_images(child, turn, prompt, on_progress, approver, hook.as_ref(), images).await.map_err(|error| match error {
                            TurnError::CleanupIncomplete(why) => ParticipantError::CleanupIncomplete(why),
                            TurnError::Unavailable(why) | TurnError::Failed(why) => ParticipantError::Failed(why),
                        });
                    }
                    if result.is_ok() && process.is_alive() {
                        live.process = Some(Process::Codex(process, hook));
                    } else {
                        process.close().await.map_err(|_| ParticipantError::CleanupIncomplete("Codex session cleanup failed".into()))?;
                    }
                    result
                }
                Err(error) => Err(error),
            }
        } else {
            let (child, hook) = self.start_codex().await?;
            codex_server::run_with_images(child, turn, prompt, on_progress, approver, hook.as_ref(), images).await
        };
        match result {
            Ok(reply) => Ok(reply),
            Err(TurnError::Unavailable(why)) => {
                let hint=if self.computer.is_some() {" If an external HTTP MCP server uses the reserved name apex-computer or apex_computer, rename that entry in Codex settings."}else{""};
                Err(ParticipantError::Failed(format!("Codex app server unavailable ({why}); this turn did not run because MCP approvals require it.{hint}")))
            }
            Err(TurnError::Failed(why)) => {
                let why=if self.computer.is_some() {"Computer tool session failed; private content hidden".into()} else {why};
                eprintln!("[apex-deck] `{program}` turn failed: {why}");
                let summary = last_lines(&why).unwrap_or(why);
                let hint = self.sign_in_hint(program, &summary).map(|h| format!(" {h}")).unwrap_or_default();
                Err(ParticipantError::Failed(format!("`{program}` reported an error: {summary}{hint}")))
            }
            Err(TurnError::CleanupIncomplete(why)) => Err(ParticipantError::CleanupIncomplete(why)),
        }
    }

    /// A Muse Code turn through its session host. See muse_server.rs.
    // Eight parts of one turn, for the same reason as `run_with_images`.
    #[allow(clippy::too_many_arguments)]
    async fn run_muse_server(
        &self,
        program: &str,
        args: &[String],
        model: Option<&str>,
        prompt: &str,
        images: &[crate::attachments::Image],
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        let child = self.start(program, args)?;
        let effort = clean_effort(self.config.effort.as_deref());
        let turn = muse_server::Turn {
            model_only: self.tools_disabled && !self.computer_only,
            model: clean_model(model),
            effort: effort.as_deref(),
            access: self.config.access,
            cwd: self.cwd.as_ref().map(|dir| dir.to_string_lossy().into_owned()),
            trusted_computer: self.computer_on(),
        };
        match muse_server::run(child, turn, prompt, images, on_progress, approver).await {
            Ok(reply) => Ok(reply),
            Err(muse_server::TurnError::Unavailable(why) | muse_server::TurnError::Failed(why)) => {
                eprintln!("[apex-deck] `{program}` turn failed: {why}");
                let summary = last_lines(&why).unwrap_or(why);
                let hint = self.sign_in_hint(program, &summary).map(|h| format!(" {h}")).unwrap_or_default();
                Err(ParticipantError::Failed(format!("`{program}` reported an error: {summary}{hint}")))
            }
            Err(muse_server::TurnError::CleanupIncomplete(why)) => Err(ParticipantError::CleanupIncomplete(why)),
        }
    }

    /// The returned guard owns private staged inputs until this invocation ends.
    fn stage_inputs(&self, program: &str, args: &mut Vec<String>, prompt: &mut String, images: &[crate::attachments::Image]) -> Result<Option<crate::attachments::Staged>, ParticipantError> {
        if images.is_empty() { return Ok(None); }
        let mut staged = None;
        match &self.config.backend {
            Backend::Agent { tool: AgentTool::Grok, .. } => {
                let files = self.isolation.as_ref().map_or_else(crate::attachments::Staged::new, |isolation| isolation.stage_images())?;
                let path = files.grok(prompt, images)?;
                // Replace /dev/stdin with a .json file so Grok parses ACP blocks.
                if let Some(index) = args.iter().position(|arg| arg == "--prompt-file") {
                    args[index + 1] = path.to_string_lossy().into_owned();
                }
                staged = Some(files);
            }
            Backend::Agent { tool: AgentTool::Gemini, .. } => {
                let files = self.isolation.as_ref().map_or_else(crate::attachments::Staged::new, |isolation| isolation.stage_images())?;
                *prompt = files.gemini(prompt, images)?;
                let directory = files.dir.to_string_lossy().into_owned();
                if let Some(index) = args.iter().position(|arg| arg == "--include-directories") {
                    args[index + 1].push(',');
                    args[index + 1].push_str(&directory);
                } else if program == "gemini" {
                    args.extend(["--include-directories".into(), directory]);
                } else {
                    args.extend(["--add-dir".into(), directory]);
                }
                staged = Some(files);
            }
            Backend::Cli { .. } => return Err(ParticipantError::Failed("This custom command has no image input protocol. Use Claude, Codex, Gemini, Grok or a vision-capable API agent for attached images.".into())),
            _ => {}
        }
        Ok(staged)
    }

    async fn run_one_shot(&self, program: &str, #[allow(unused_mut)] mut args: Vec<String>, format: OutputFormat, prompt: String, on_progress: ProgressSink<'_>, approver: &dyn Approver) -> Result<Reply, ParticipantError> {
        // Grok's pictures are saved to disk, so the ones this turn made
        // are found by comparing the folder before and after.
        if matches!(&self.config.backend, Backend::Agent { tool: AgentTool::Grok, .. }) {
            // Windows has no `/dev/stdin`, so there the prompt is a file.
            #[cfg(windows)]
            let _prompt = match args.iter().position(|arg| arg == "/dev/stdin") {
                Some(at) => {
                    let files = crate::attachments::Staged::new()?;
                    let path = files.dir.join("prompt.txt");
                    std::fs::write(&path, &prompt).map_err(|e| ParticipantError::Failed(format!("Couldn't write the message for Grok: {e}")))?;
                    args[at] = path.to_string_lossy().into_owned();
                    Some(files)
                }
                None => None,
            };
            let root = self.cwd.as_deref().and_then(grok_images::session_root);
            let before = root.as_deref().map(grok_images::pictures_in).unwrap_or_default();
            let mut reply = self.run(program, &args, format, prompt, on_progress, approver).await?;
            if let Some(root) = &root {
                let pictures = grok_images::new_pictures(&before, &grok_images::pictures_in(root));
                events::attach_images(&mut reply.text, &pictures);
            }
            return Ok(reply);
        }
        if matches!(&self.config.backend, Backend::Agent { tool: AgentTool::Gemini, .. }) && program != "gemini" {
            return self.run(program, &args, format, crate::presets::agy_stdin_line(&prompt), on_progress, approver).await;
        }
        self.run(program, &args, format, prompt, on_progress, approver).await
    }

    async fn run(
        &self,
        program: &str,
        args: &[String],
        format: OutputFormat,
        prompt: String,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        if let Some(asking) = self.trade_hook(program, args) {
            let env = [(codex_hook::SOCKET_ENV, asking.hook.socket().expect("a bound hook has a socket").into_os_string())];
            let child = self.start_with(program, &asking.args, &env)?;
            if let Some(reply) = self.read_run(program, child, format, prompt.clone(), on_progress, approver, Some((&asking.hook, asking.unloaded))).await? {
                return Ok(reply);
            }
            // An older program, or one whose hooks are switched off. Grok's
            // `args` still refuse its trading tools; Gemini has no such rule.
            eprintln!("[apex-deck] `{program}` did not start with Deck's approval hook, so it runs without it this turn");
        }
        let child = self.start(program, args)?;
        let reply = self.read_run(program, child, format, prompt, on_progress, approver, None).await?;
        Ok(reply.expect("only a hook can stop a run early"))
    }

    /// Grok or Gemini at Full, with a card for each trade: in place of
    /// refusing it for Grok, and of running it for Gemini. Below Full they
    /// run no command, and no tool the person didn't allow there.
    fn trade_hook(&self, program: &str, args: &[String]) -> Option<Hooked> {
        let Backend::Agent { tool, .. } = &self.config.backend else { return None };
        if self.config.access != Access::Full || self.tools_disabled || self.isolation.is_some() {
            return None;
        }
        let unavailable = |e: std::io::Error| eprintln!("[apex-deck] `{program}` approval hook unavailable: {e}");
        match tool {
            AgentTool::Grok => {
                let (hook, plugin) = codex_hook::Hook::bind_grok(&self.bridge_helper()?).map_err(unavailable).ok()?;
                let mut asking = vec!["--plugin-dir".to_string(), plugin.to_string_lossy().into_owned()];
                let mut rest = args.iter().peekable();
                while let Some(arg) = rest.next() {
                    // Grok's refusals come before its hooks, so a refused
                    // trade would never reach the card.
                    if arg == "--deny" && rest.peek().is_some_and(|rule| rule.starts_with("MCPTool(")) {
                        rest.next();
                    } else {
                        asking.push(arg.clone());
                    }
                }
                Some(Hooked { hook, args: asking, unloaded: Unloaded::Stop })
            }
            // The older `gemini` program has no hooks Deck can add.
            AgentTool::Gemini if program != "gemini" => {
                let home = self.home.clone().or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from))?;
                let (hook, folder) = codex_hook::Hook::bind_gemini(&self.bridge_helper()?, &home.join(".gemini")).map_err(unavailable).ok()?;
                let mut asking = vec![format!("--{GEMINI_FOLDER_FLAG}"), folder.to_string_lossy().into_owned()];
                asking.extend(args.iter().cloned());
                Some(Hooked { hook, args: asking, unloaded: Unloaded::CarryOn })
            }
            _ => None,
        }
    }

    /// Read one started program to its end. `None` means that it didn't run
    /// with `hook`, and that it did nothing yet: it can be started again.
    #[allow(clippy::too_many_arguments)]
    async fn read_run(
        &self,
        program: &str,
        mut child: OwnedChild,
        format: OutputFormat,
        prompt: String,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
        hook: Option<(&codex_hook::Hook, Unloaded)>,
    ) -> Result<Option<Reply>, ParticipantError> {
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let mut stdout = child.stdout.take().expect("stdout was piped");
        let mut stderr = child.stderr.take().expect("stderr was piped");

        // Feed the prompt from its own task so a tool that prints before it
        // has read everything cannot deadlock against us.
        let writer = tokio::spawn(async move {
            let _ = stdin.write_all(prompt.as_bytes()).await;
            let _ = stdin.shutdown().await;
        });
        let errors = tokio::spawn(async move {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text).await;
            text
        });

        let cwd = self.cwd.as_ref().map(|dir| dir.to_string_lossy().into_owned());
        let mut reader = EventReader::new(format, cwd);
        reader.observe_read_restrictions = self.config.access == Access::Read && approver.stop_on_approval();
        let mut decoder = Utf8Chunks::default();
        let mut cleaner = AnsiStripper::default();
        let mut buffer = [0u8; 4096];
        // Colour codes are only stripped from plain output. In an event
        // stream they are escaped inside the JSON and must be left alone.
        let mut clean = |text: String| if format == OutputFormat::Text { cleaner.push(&text) } else { text };
        let mut gates = codex_hook::Gates::for_trades();
        let (hook, unloaded) = hook.unzip();
        let mut loaded = hook.is_none();
        let mut began = false;
        loop {
            let read = tokio::select! {
                biased;
                call = codex_hook::next_call(hook) => {
                    let call = call.map_err(|e| ParticipantError::Failed(format!("the approval hook stopped: {e}")))?;
                    let heard = codex_hook::serve(call, &mut gates, approver, on_progress).await;
                    loaded |= heard != codex_hook::Heard::Nobody;
                    began |= heard == codex_hook::Heard::Call;
                    continue;
                }
                read = stdout.read(&mut buffer) => read,
            }.map_err(|e| ParticipantError::Failed(format!("reading output failed: {e}")))?;
            // Grok's hook says it is there before the model is asked anything,
            // and so before the first line of output.
            if !loaded && unloaded == Some(Unloaded::Stop) {
                child.terminate_tree().await.map_err(ParticipantError::CleanupIncomplete)?;
                return Ok(None);
            }
            if read == 0 {
                break;
            }
            let text = clean(decoder.push(&buffer[..read]));
            let steps=reader.push(&text);
            began |= !steps.is_empty();
            if let Some(action) = reader.restricted_action.take() { approver.access_denied(action); }
            if self.tools_disabled && reader.has_native_action() {
                child.terminate_tree().await.map_err(ParticipantError::CleanupIncomplete)?;
                return Err(ParticipantError::Failed("Model-only provider attempted a native action; turn refused".into()));
            }
            report(steps, on_progress);
        }
        let tail = clean(decoder.finish());
        let mut steps=reader.push(&tail);
        steps.extend(reader.finish());
        if let Some(action) = reader.restricted_action.take() { approver.access_denied(action); }
        if self.tools_disabled && reader.has_native_action() {
            child.terminate_tree().await.map_err(ParticipantError::CleanupIncomplete)?;
            return Err(ParticipantError::Failed("Model-only provider attempted a native action; turn refused".into()));
        }
        report(steps,on_progress);

        let status = child
            .wait()
            .await
            .map_err(|e| ParticipantError::Failed(format!("waiting for `{program}` failed: {e}")))?;
        child.terminate_tree().await.map_err(ParticipantError::CleanupIncomplete)?;
        let _ = writer.await;
        let stderr_text = errors.await.unwrap_or_default();
        // An older version stops at the flag the hook came with, and runs as it
        // always has without it. Any other failure is the turn's own: starting
        // again would leave out the check on trades, and use the limit twice.
        if unloaded == Some(Unloaded::CarryOn) {
            if !status.success() && !loaded && !began && refuses_flag(&stderr_text, GEMINI_FOLDER_FLAG) {
                return Ok(None);
            }
            if !loaded {
                eprintln!("[apex-deck] `{program}` ran without loading Deck's approval hook, so nothing held a trade this turn");
            }
        }

        self.settle(program, status.success(), &status.to_string(), &stderr_text, reader).map(Some)
    }

    /// Turn what a finished program printed into a reply, or into the line
    /// that explains why there is none.
    fn settle(
        &self,
        program: &str,
        success: bool,
        status: &str,
        stderr_text: &str,
        reader: EventReader,
    ) -> Result<Reply, ParticipantError> {
        let private_input = self.computer.is_some() || reader.has_computer_content()
            || self.reply_round.is_some_and(|round| round > 0);
        let streamed = if private_input { String::new() } else { reader.streamed().to_string() };
        let private_summary = (private_input || self.reply_round.is_some()).then(|| reader.private_failure_summary());
        let incomplete = self.reply_round.is_some() && !reader.complete_response();
        let outcome = reader.outcome();
        if !success || outcome.error.is_some() {
            if self.bridges_computer() && (outcome.error.as_deref().is_some_and(|e| crate::openai::refuses_images(&e.to_lowercase()))
                || crate::openai::refuses_images(&stderr_text.to_lowercase())) {
                return Err(ParticipantError::Failed(crate::api_tools::NO_SCREENSHOTS.into()));
            }
            // Even round zero can fail while echoing its request or the framed prompt.
            let echoes_frame = |text: &str| text.contains(computer_bridge::PREFIX) ||
                (text.contains('\x1b') && AnsiStripper::default().push(text).contains(computer_bridge::PREFIX));
            let private = private_input || (self.reply_round.is_some() &&
                [Some(streamed.as_str()), Some(stderr_text), Some(outcome.text.as_str()), outcome.error.as_deref()]
                    .into_iter().flatten().any(echoes_frame));
            let shown = if private { "[computer content hidden]" } else { &streamed };
            let detail = if private {"[computer content hidden]".into()} else {AnsiStripper::default().push(stderr_text.trim())};
            // The full output can run to pages; keep it in the app's log
            // and show the chat only the part that says what went wrong.
            eprintln!(
                "[apex-deck] `{program}` failed with {status}:\n--- error output ---\n{detail}\n--- output ---\n{}",
                shown.trim()
            );
            // A tool's own statement of what went wrong beats anything
            // picked out of its log.
            let gemini_summary = if private && self.reply_round.is_some() && matches!(program, "agy" | "antigravity" | "gemini") {
                [outcome.error.as_deref(), Some(stderr_text), (!success).then_some(outcome.text.as_str())]
                    .into_iter().flatten().find_map(computer_bridge::gemini_failure).map(str::to_owned)
            } else { None };
            let summary = gemini_summary.or(private_summary.filter(|_| private)).unwrap_or_else(|| outcome
                .error
                .as_deref()
                .and_then(last_lines)
                .unwrap_or_else(|| failure_summary(&detail, shown)));
            // Private errors can still give sign-in guidance. Only the
            // fixed local hint is displayed, never provider diagnostics.
            let hint = self.sign_in_hint(program, &summary)
                .or_else(|| {
                    if !private || self.reply_round.is_none() { return None; }
                    outcome.error.as_deref().and_then(|error| self.sign_in_hint(program, error))
                        .or_else(|| self.sign_in_hint(program, stderr_text))
                })
                .map(|h| format!(" {h}")).unwrap_or_default();
            let how = if success { "reported an error".to_string() } else { format!("exited with {status}") };
            return Err(ParticipantError::Failed(format!("`{program}` {how}: {summary}{hint}")));
        }
        if incomplete && computer_bridge::mentions_request(&outcome.text) {
            return Err(ParticipantError::Failed("Incomplete private tool response. No call was made.".into()));
        }
        Ok(Reply {
            cached_input_tokens: outcome.cached_input_tokens,
            text: outcome.text.trim().to_string(),
            input_tokens: outcome.input_tokens,
            output_tokens: outcome.output_tokens,
            cost_micros: outcome.cost_micros,
            cost_estimated: false,
            cut_off: None,
        })
    }

    /// Start a fresh Claude process with an explicit built-in tool list.
    /// Safe mode skips project customizations. Managed machine policy still applies.
    async fn granted_claude(&self, request: TurnRequest, scope: &apex_core::PrintScope,
        progress: ProgressSink<'_>, approver: &dyn Approver) -> Result<Reply, ParticipantError> {
        let Backend::Agent { tool: AgentTool::ClaudeCode, model } = &self.config.backend else {
            return Err(ParticipantError::Failed("This provider cannot enforce a signed print grant.".into()));
        };
        if !scope.is_full() || request.plan || request.access != Some(Access::Full) || request.room_reply ||
            request.admin.is_some() || request.computer.is_some() || self.tools_disabled || self.computer_only ||
            self.isolation.is_some() || request.cwd.as_deref() != scope.folder() {
            return Err(ParticipantError::Failed("Invalid native print grant context.".into()));
        }
        let cwd = scope.folder().ok_or_else(|| ParticipantError::Failed("Missing grant folder.".into()))?;
        let root = crate::api_tools::print::folder(cwd).map_err(|e| ParticipantError::Failed(e.to_string()))?;
        let mut cmd = crate::api_tools::shell::grant_command(self.path.as_deref(), cwd, root, "claude")
            .map_err(ParticipantError::Failed)?;
        cmd.args(["-p", "--safe-mode", "--strict-mcp-config", "--setting-sources", "",
            "--no-session-persistence", "--disable-slash-commands", "--tools", "Read,Glob,Grep,Edit,Write,Bash",
            "--permission-mode", "bypassPermissions", "--output-format", "stream-json", "--verbose",
            "--include-partial-messages", "--input-format", "stream-json", "--permission-prompt-tool", "stdio",
            // Deck answers these at once, except one that may trade.
            "--settings", r#"{"permissions":{"ask":["Bash"]}}"#]);
        if let Some(model) = model.as_deref().and_then(|m| clean_model(Some(m))) { cmd.arg("--model").arg(model); }
        if let Some(effort) = clean_effort(self.config.effort.as_deref()) { cmd.arg("--effort").arg(effort); }
        cmd.env("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1").stdin(Stdio::piped());
        // Claude uses the login name to locate its existing macOS Keychain entry.
        #[cfg(target_os = "macos")]
        if let Some(user) = std::env::var_os("USER") {
            cmd.env("USER", user);
        }
        let child = self.processes.spawn_cleared(&mut cmd).map_err(|e| ParticipantError::Failed(e.to_string()))?;
        let prompt = render_prompt(&request.system, &request.turns);
        let finished = claude_session::run_with_computer(child, &prompt, Some(cwd.display().to_string()),
            progress, approver, None, false, &[], false, false).await.map_err(|e| ParticipantError::Failed(e.to_string()))?;
        if let Some(error) = finished.cleanup_error { return Err(ParticipantError::CleanupIncomplete(error)); }
        self.settle("claude", finished.success, &finished.status, &finished.stderr, finished.reader)
    }

    /// A Claude Code turn that puts each edit and command to the person first.
    async fn run_claude_asking(
        &self,
        program: &str,
        args: &[String],
        prompt: &str,
        follow_up: Option<&str>,
        images: &[crate::attachments::Image],
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
        live: Option<&mut LiveTurn>,
    ) -> Result<Reply, ParticipantError> {
        #[cfg(target_os = "linux")]
        let with_host_plugins = |progress: Progress<'_>| {
            if let Progress::ToolServers(servers) = progress {
                if !self.mcp_disabled && !self.tools_disabled && crate::linux_jail::should_jail(self.config.access) {
                    let mut menu = servers.to_vec();
                    claude_session::append_host_plugins(&mut menu, self.cwd.as_deref());
                    on_progress(Progress::ToolServers(&menu));
                    return;
                }
            }
            on_progress(progress);
        };
        #[cfg(target_os = "linux")]
        let on_progress: ProgressSink<'_> = &with_host_plugins;
        let launch_args = args;
        let mut args = args.to_vec();
        if let (Some(launch), Some(helper)) = (&self.code_mode, &self.bridge_helper()) {
            let mut config = launch.claude_config(helper);
            // Preserve the host-issued computer server in the same override;
            // do not depend on the CLI's repeated-option merge semantics.
            if let Some(computer) = self.computer.as_ref().filter(|_| self.computer_on()) {
                config["mcpServers"][crate::computer::SERVER] = crate::computer::claude_config(computer)["mcpServers"][crate::computer::SERVER].clone();
                if let Some(index) = args.iter().position(|arg| arg == "--mcp-config") {
                    args.drain(index..index + 2);
                }
            }
            args.extend(["--mcp-config".into(), config.to_string()]);
        }
        let cwd = self.cwd.as_ref().map(|dir| dir.to_string_lossy().into_owned());
        let one_shot = || async {
            let child = self.start(program, &args)?;
            claude_session::run_with_computer(child, prompt, cwd.clone(), on_progress, approver, self.plan, self.tools_disabled, images, self.computer_on(), self.code_mode.is_some())
                .await.map_err(|e| ParticipantError::Failed(format!("talking to `{program}` failed: {e}")))
        };
        let finished = if let Some(live) = live {
            let mut process = match live.process.take() {
                Some(Process::Claude(process)) => process,
                _ => {
                    // The retained worker receives the turn-scoped Code Mode
                    // credentials over its private control pipe, including on
                    // its first turn. Its launch environment carries none.
                    let mut launch = self.clone();
                    launch.code_mode = None;
                    claude_session::ClaudeProcess::new(launch.start(program, launch_args)?)
                }
            };
            let rebound = if let (Some(launch), Some(helper)) = (&self.code_mode, &self.bridge_helper()) {
                process.set_servers(&launch.claude_dynamic_servers(helper)).await.is_ok()
            } else { true };
            if !rebound {
                live.tail = None;
                process.terminate_now();
                process.close().await.map_err(ParticipantError::CleanupIncomplete)?;
                one_shot().await?
            } else {
                process.deck_server = self.code_mode.is_some();
                match process.run_retained(follow_up.unwrap_or(prompt), cwd.clone(), on_progress, approver, self.plan, self.tools_disabled, images, self.computer_on()).await {
                    Ok((finished, process)) => {
                        live.process = process.map(Process::Claude);
                        finished
                    }
                    Err(error) if follow_up.is_some() && claude_session::definitely_unsent(&error) => {
                        live.tail = None;
                        one_shot().await?
                    }
                    Err(error) => return Err(ParticipantError::Failed(format!("talking to `{program}` failed: {error}"))),
                }
            }
        } else { one_shot().await? };
        if let Some(error) = finished.cleanup_error { return Err(ParticipantError::CleanupIncomplete(error)); }
        self.settle(program, finished.success, &finished.status, &finished.stderr, finished.reader)
    }
}

const MAX_ERROR_LINE: usize = 300;

fn clip(line: &str) -> String {
    if line.chars().count() <= MAX_ERROR_LINE {
        line.to_string()
    } else {
        let head: String = line.chars().take(MAX_ERROR_LINE).collect();
        format!("{head}…")
    }
}

/// The message inside a line like `ERROR: {"error":{"message":"..."}}`.
fn json_message(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    value["error"]["message"]
        .as_str()
        .or_else(|| value["message"].as_str())
        .map(str::to_string)
}

/// The last line that starts with "error", without that prefix and with a
/// JSON message unwrapped if there is one.
fn error_line(text: &str) -> Option<String> {
    let rest = text.lines().map(str::trim).rev().find_map(|line| {
        let lower = line.to_ascii_lowercase();
        let rest = lower.strip_prefix("error")?;
        // Require "error:" or "error " so words like "errors" do not match.
        if !(rest.starts_with(':') || rest.starts_with(' ')) {
            return None;
        }
        Some(line["error".len()..].trim_start_matches(':').trim())
    })?;
    Some(clip(&json_message(rest).unwrap_or_else(|| rest.to_string())))
}

/// The last few distinct lines, or `None` if there is no text at all.
fn last_lines(text: &str) -> Option<String> {
    let mut tail: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()).rev() {
        let line = clip(line);
        if !tail.contains(&line) {
            tail.push(line);
        }
        if tail.len() == 3 {
            break;
        }
    }
    if tail.is_empty() {
        return None;
    }
    tail.reverse();
    Some(tail.join(" | "))
}

/// Reduce a tool's error output to the part worth showing in the chat.
///
/// Tools often print banners, the prompt, warnings and log lines before the
/// line that explains the failure. This picks the last line that starts
/// with "error" (unwrapping a JSON message if there is one), or failing
/// that the last few lines.
#[cfg(test)]
pub(crate) fn summarize_error(stderr: &str) -> String {
    failure_summary(stderr, "")
}

/// What to show in the chat when a tool exits with a failure.
///
/// Tools disagree on where they explain themselves. Codex writes to its
/// error output. Claude Code prints a failure inside the run, such as not
/// being signed in or a model the account cannot use, as its normal output
/// and may leave the error output empty or filled with unrelated warnings.
/// So an explicit error line wins wherever it is, then whatever the tool
/// printed as its answer, then the tail of the error output.
pub(crate) fn failure_summary(stderr: &str, stdout: &str) -> String {
    error_line(stderr)
        .or_else(|| error_line(stdout))
        .or_else(|| last_lines(stdout))
        .or_else(|| last_lines(stderr))
        .unwrap_or_else(|| "no error output".to_string())
}

/// What to do about a failure that means the tool is not signed in.
/// Each tool signs in through its own interactive mode, which a chat turn
/// cannot drive, so the fix is always a step in a terminal.
pub(crate) fn sign_in_hint(program: &str, summary: &str) -> Option<&'static str> {
    let lower = summary.to_ascii_lowercase();
    let signed_out = [
        "/login",
        "not logged in",
        "not signed in",
        "please log in",
        "please sign in",
        "invalid api key",
        "authentication_error",
        "oauth token has expired",
        "401 unauthorized",
        "missing bearer",
        "muse login",
        "grok login",
        "no credentials",
    ]
        .iter()
        .any(|needle| lower.contains(needle));
    if !signed_out {
        return None;
    }
    let name = std::path::Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program);
    Some(match name {
        "claude" => "To fix: open a Claude Code pane (or run `claude` in a terminal), type /login, finish signing in, then send your message again.",
        "codex" => "To fix: run `codex login` in a terminal pane, then send your message again.",
        "gemini" => "To fix: run `gemini` in a terminal pane, sign in when asked, then send your message again.",
        "agy" => "To fix: run `agy` in a terminal pane, sign in when asked, then send your message again.",
        "antigravity" => "To fix: run `antigravity` in a terminal pane, sign in when asked, then send your message again.",
        "grok" => "To fix: run `grok login` in a terminal pane, then send your message again.",
        "muse" => "To fix: run `muse login` in a terminal pane and choose browser sign-in, then send your message again.",
        _ => "To fix: sign in to this tool in a terminal pane, then send your message again.",
    })
}

/// Passes proposals on, and restarts the quiet clock once the person has
/// answered.
struct Timed<'a> {
    inner: &'a dyn Approver,
    retire_session: AtomicBool,
    last_heard: &'a Mutex<Instant>,
    asking: &'a AtomicBool,
}

/// Restarts the quiet clock however the wait ends, including when it is
/// abandoned.
struct Asking<'a> {
    asking: &'a AtomicBool,
    last_heard: &'a Mutex<Instant>,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        *self.last_heard.lock().unwrap() = Instant::now();
        self.asking.store(false, Ordering::SeqCst);
    }
}

impl Timed<'_> {
    /// The quiet clock stops while the person is being asked.
    fn waiting(&self) -> Asking<'_> {
        self.asking.store(true, Ordering::SeqCst);
        Asking { asking: self.asking, last_heard: self.last_heard }
    }
}

#[async_trait]
impl Approver for Timed<'_> {
    fn read_only_review(&self) -> bool { self.inner.read_only_review() }
    fn stop_on_approval(&self) -> bool { self.inner.stop_on_approval() }
    fn print_scope(&self) -> Option<&apex_core::PrintScope> { self.inner.print_scope() }
    fn stopped(&self) -> bool { self.inner.stopped() }

    fn access_denied(&self, action: ProposedAction) {
        self.inner.access_denied(action);
    }

    async fn decide(&self, action: ProposedAction) -> Decision {
        let _asking = self.waiting();
        let decision = self.inner.decide(action).await;
        if decision == Decision::ApproveAlways { self.retire_session.store(true, Ordering::Relaxed); }
        decision
    }

    async fn decide_plan(&self, action: ProposedAction) -> apex_core::PlanAnswer {
        let _asking = self.waiting();
        let answer = self.inner.decide_plan(action).await;
        if answer.decision.approved() { self.retire_session.store(true, Ordering::Relaxed); }
        answer
    }

    async fn ask(&self, questions: Vec<apex_core::Question>) -> apex_core::Answer {
        let _asking = self.waiting();
        self.inner.ask(questions).await
    }
}

#[async_trait]
impl Participant for CliParticipant {
    fn config(&self) -> &ParticipantConfig {
        &self.config
    }

    async fn respond(
        &self,
        request: TurnRequest,
        on_delta: DeltaSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        let text_only = |update: Progress<'_>| {
            if let Progress::Text(text) = update {
                on_delta(text);
            }
        };
        self.respond_with_progress(request, &text_only).await
    }

    async fn respond_with_progress(
        &self,
        request: TurnRequest,
        on_progress: ProgressSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        // Nobody can be asked through this entry point, so anything that
        // would need a yes is refused.
        self.respond_with_approvals(request, on_progress, &NoApprover).await
    }

    async fn respond_with_approvals(
        &self,
        mut request: TurnRequest,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
    ) -> Result<Reply, ParticipantError> {
        if let (None, Some(find)) = (&self.path, self.find_path) {
            // Reading it can take seconds; keep that off the async worker.
            if let Ok(Some(path)) = tokio::task::spawn_blocking(find).await {
                let scoped = Self { path: Some(path), ..self.clone() };
                return scoped.respond_with_approvals(request, on_progress, approver).await;
            }
        }
        if approver.read_only_review() && !self.review_scoped {
            return self.for_review(&mut request).respond_with_approvals(request, on_progress, approver).await;
        }
        if let Some(scope) = approver.print_scope() {
            return self.granted_claude(request, scope, on_progress, approver).await;
        }
        if self.tools_disabled && (request.access.is_some_and(|access| access != Access::Read) || request.plan) {
            return Err(ParticipantError::Failed("Text-only turns cannot request workspace access or planning tools.".into()));
        }
        if self.tools_disabled && !self.computer_only && !self.native_guarded {
            let mut scoped=self.clone();
            scoped.native_guarded=true;
            let refusal=std::sync::Arc::new(ModelOnlyRefusal::default());
            let deny = RefuseNative { refusal: refusal.clone(), review: self.review_scoped };
            let progress=|event:Progress<'_>| {
                let native=match event {
                    Progress::Work(step)=>step.kind!=apex_core::work_steps::StepKind::Thinking,
                    Progress::Change(_) | Progress::Todo(_)=>true,
                    // Claude includes inert built-in plugin metadata in this UI list.
                    // Its raw init frame verifies actual tools/MCP separately.
                    Progress::ToolServers(servers)=>!servers.is_empty() && !matches!(self.config.backend, Backend::Agent { tool:AgentTool::ClaudeCode, .. }),
                    _=>false,
                };
                if native { refusal.block(); } else if !matches!(event, Progress::ToolServers(_)) { on_progress(event); }
            };
            let operation=scoped.respond_with_approvals(request,&progress,&deny);
            tokio::pin!(operation);
            let result=tokio::select! {
                biased;
                _=refusal.wake.notified()=>None,
                result=&mut operation=>Some(result),
            };
            if refusal.blocked.load(Ordering::SeqCst) {
                scoped.cancel_active_turn().await.map_err(ParticipantError::CleanupIncomplete)?;
                return Err(ParticipantError::Failed("Model-only provider attempted a native action; turn refused".into()));
            }
            return result.unwrap_or_else(||Err(ParticipantError::Failed("Model-only native action guard stopped the turn".into())));
        }
        let computer = request.computer.clone().filter(|_| !self.review_scoped
            && crate::computer_backend_supported(&self.config.backend)
            && (self.computer_only || (!self.tools_disabled && !self.mcp_disabled)));
        if computer != self.computer {
            let mut scoped=self.clone(); scoped.computer=computer;
            return scoped.respond_with_approvals(request,on_progress,approver).await;
        }
        let effective_cwd = request.cwd.clone().or_else(|| self.cwd.clone());
        if effective_cwd != self.cwd {
            let scoped = Self {
                cwd: effective_cwd,
                ..self.clone()
            };
            return scoped.respond_with_approvals(request, on_progress, approver).await;
        }
        let effective = effective_turn_config(&self.config, request.effort_override.as_deref());
        if effective != self.config {
            let mut request = request;
            request.effort_override = None;
            let scoped = Self {
                config: effective,
                ..self.clone()
            };
            return scoped.respond_with_approvals(request, on_progress, approver).await;
        }
        // The Plan switch: the turn runs read-only, remembering the bot's own
        // access. A custom command can't be held to read-only.
        if request.plan && self.plan.is_none() {
            if matches!(self.config.backend, Backend::Cli { .. }) {
                return Err(ParticipantError::Failed("This custom command can't be held to read-only, so it sits out while Plan is on.".into()));
            }
            let mut config = self.config.clone();
            config.access = Access::Read;
            let planning = Self {
                config,
                plan: Some(self.config.access),
                ..self.clone()
            };
            return planning.respond_with_approvals(request, on_progress, approver).await;
        }
        // Rebuild both CLI launch paths with the scheduler's effective access.
        // Arbitrary custom commands cannot enforce a scoped read-only turn.
        if request.access.is_some_and(|access| access != self.config.access) {
            if matches!(self.config.backend, Backend::Cli { .. }) {
                return Err(ParticipantError::Failed("custom CLI cannot enforce read-only access while another participant edits".into()));
            }
            let mut config = self.config.clone();
            config.access = request.access.unwrap();
            let scoped = Self {
                config,
                ..self.clone()
            };
            return scoped.respond_with_approvals(request, on_progress, approver).await;
        }
        if self.mcp_disabled && self.isolation.is_none() && (self.tools_disabled && !matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. }) || !matches!(self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode | AgentTool::Codex, .. })) {
            let backend = self.config.backend.clone();
            let path = self.path.clone();
            let prefer_agy = self.own_login_agy();
            // Credential lookup may wait on Keychain; keep it off the async worker.
            let prepare = || {
                let (backend, path) = (backend.clone(), path.clone());
                tokio::task::spawn_blocking(move || crate::gateway_sandbox::Isolation::new_with_path_for_agy(&backend, path.as_deref(), prefer_agy))
            };
            let mut prepared = prepare().await.map_err(|_| ParticipantError::Failed("Gateway isolation setup failed".into()))?;
            if prefer_agy && prepared.as_ref().is_err_and(crate::gateway_sandbox::Isolation::blames_sign_in) {
                // The private copy can't renew the sign-in, so let `agy` do that in its own home, then look once more.
                crate::catalog::ask_agy("agy", path.as_deref()).await;
                prepared = prepare().await.map_err(|_| ParticipantError::Failed("Gateway isolation setup failed".into()))?;
            }
            let isolation = prepared?
                .with_computer(self.computer.as_ref().filter(|_| self.computer_on() && !self.bridges_computer()).map(|turn| turn.relay.clone()));
            let isolation = std::sync::Arc::new(isolation);
            let scoped = Self {
                cwd: None,
                codex_hook: None,
                temp: None,
                isolation: Some(isolation),
                cargo_target_dir: None,
                deck: None,
                ..self.clone()
            };
            return scoped.respond_with_approvals(request, on_progress, approver).await;
        }
        let (program, mut args, format) = self.command_line()?;
        // Native agy implements Work Read using per-session deny rules. The
        // standalone gemini CLI only has the separate tool-free Chat route.
        if self.review_scoped && !self.tools_disabled
            && matches!(self.config.backend, Backend::Agent { tool: AgentTool::Gemini, .. })
            && (program != "agy" || self.config.access != Access::Read)
        {
            return Err(ParticipantError::Failed("The read-only agy runtime changed. Refresh Code Review before trying again.".into()));
        }

        #[cfg(unix)]
        if self.jailed() {
            if let Some(data_dir) = &self.data_dir {
                if let Backend::Agent { tool, .. } = &self.config.backend {
                    let program_path = crate::executable::program(&program, self.path.as_deref());
                    let path_os = self.path.as_ref().map(|p| std::ffi::OsString::from(p)).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
                    crate::linux_jail::refresh::ensure(&self.processes, data_dir, *tool, Path::new(&program_path), &path_os)
                        .await
                        .map_err(|e| ParticipantError::Failed(e.to_string()))?;
                }
            }
        }
        let program = program.as_str();
        let mut request = request;
        phone_env::add_delegation_hint(&mut request, self.deck.as_ref().filter(|_| !self.tools_disabled && !self.mcp_disabled), &self.config);
        phone_env::add_command_hint(&mut request, self.deck.as_ref().filter(|_| !self.tools_disabled && !self.mcp_disabled), &self.config);
        let loaded = crate::attachments::for_request(&request, &self.attachment_roots)?;
        if program == "agy" && self.tools_disabled && !loaded.images.is_empty() {
            // `agy` can only open a picture with its file tool, which this turn denies.
            return Err(ParticipantError::Failed("Antigravity can't see pictures in this kind of chat. Pick another model, or send the message without the picture.".into()));
        }
        let mut system = phone_env::with_hint(&request.system_with_notes(), self.deck.as_ref().filter(|_| !self.tools_disabled), &self.config);
        if format == OutputFormat::AntigravityStream && !self.tools_disabled {
            system.push_str(apex_core::ANTIGRAVITY_PROGRESS_INSTRUCTIONS);
        }
        let mut prompt = render_prompt(&system, &loaded.with_note(&request.turns));
        let skipped_image = !loaded.skipped.is_empty();
        let images = loaded.images;
        // The bridge stages each round after adding its tool results.
        let transport = self.code_mode_transport();
        let reply_batch = transport == Some(CodeModeTransport::Reply);
        let reply_bridge = self.bridges_computer() || reply_batch;
        let _staged = if reply_bridge {
            self.code_mode_cancel.reset();
            None
        } else {
            self.stage_inputs(program, &mut args, &mut prompt, &images)?
        };
        let last_heard = Mutex::new(Instant::now());
        let asking = AtomicBool::new(false);
        let approver = Timed { retire_session: AtomicBool::new(false), inner: approver, last_heard: &last_heard, asking: &asking };
        let heard = |update: Progress<'_>| {
            *last_heard.lock().unwrap() = Instant::now();
            // A restricted turn cannot describe the provider's general tool inventory.
            if self.mcp_disabled && !self.tools_disabled && matches!(update, Progress::ToolServers(_)) {
                return;
            }
            if self.computer_only && matches!(update, Progress::ToolServers(_)) { return; }
            on_progress(update);
        };
        let on_progress: ProgressSink<'_> = &heard;
        let code_mode = transport == Some(CodeModeTransport::Mcp);
        let bridge = if code_mode || self.skills_bridge_on() {
            self.code_mode_cancel.reset();
            match crate::code_mode_mcp::Bridge::bind().await {
                Ok(bridge) => Some(bridge),
                Err(e) if code_mode => return Err(ParticipantError::Failed(format!("Code Mode setup failed: {e}"))),
                // Skills are extra help. The turn runs without them.
                Err(e) => { eprintln!("[apex-deck] skill tools are off this turn: {e}"); None }
            }
        } else { None };
        let mut runner = self.clone();
        if let Some(bridge) = &bridge {
            runner.code_mode = Some(bridge.launch.clone());
        }
        let tools_hint = format!("{}{}", if code_mode { crate::code_mode_mcp::HINT } else { "" }, self.skills_hint(bridge.is_some()));
        prompt.push_str(&tools_hint);

        // Claude can replace its Code Mode server on the private control stream.
        // Codex turn/start cannot rotate the MCP environment or approval hook
        // socket. Those launches and computer capabilities require fresh workers.
        let hooked = !self.mcp_disabled && self.codex_hook.as_ref().is_some_and(|hook| hook.is_file());
        let eligible = request.room_reply && !skipped_image && self.isolation.is_none()
            && !self.computer_on() && match self.config.backend {
                Backend::Agent { tool: AgentTool::ClaudeCode, .. } => true,
                Backend::Agent { tool: AgentTool::Codex, .. } => codex_server::can_retain(hooked, bridge.is_some()),
                _ => false,
            };
        let mut live = self.live.as_ref().filter(|_| !approver.stop_on_approval()).and_then(|slot| {
            if !eligible {
                if request.room_reply { slot.clear(); }
                return None;
            }
            slot.begin(Key {
                config: self.config.clone(), cwd: self.cwd.clone(), path: self.path.clone(),
                system: phone_env::with_hint(&request.system, self.deck.as_ref().filter(|_| !self.tools_disabled), &self.config),
                plan: self.plan, args: args.clone(),
                hooked,
                tools_disabled: self.tools_disabled, mcp_disabled: self.mcp_disabled, code_mode: bridge.is_some(),
            }, &request.turns)
        });
        let follow_up = live.as_ref().and_then(|live| live.tail.as_deref()).map(|tail| {
            let mut prompt = apex_core::render_follow_up(tail, &request.notes);
            prompt.push_str(&tools_hint);
            prompt
        });
        // The bridge and silence watchdog both poll this provider future. Keep
        // its backend-specific state off the Tokio worker stack as they nest.
        let turn = Box::pin(async {
            let finish = |live: Option<LiveTurn>, reply: &Reply| {
                if request.room_reply {
                    let continued = live.as_ref().is_some_and(|turn| turn.tail.is_some());
                    let (kind, sent) = match follow_up.as_deref().filter(|_| continued) {
                        Some(tail) => ("continued", tail),
                        None => ("fresh", prompt.as_str()),
                    };
                    eprintln!("[apex-deck] live {program} turn: {kind}, prompt_chars={}", sent.chars().count());
                }
                if let Some(live) = live.filter(|_| !approver.retire_session.load(Ordering::Relaxed)) {
                    live.finish(&reply.text);
                }
            };
            // Codex writes its reply live only through its app server.
            if let Backend::Agent { tool: AgentTool::Codex, model } = &self.config.backend {
                let reply = if live.is_some() {
                    runner.run_codex_turn(model.as_deref(), &prompt, follow_up.as_deref(), &images, on_progress, &approver, live.as_mut()).await
                } else {
                    runner.run_codex_server(model.as_deref(), &prompt, &images, on_progress, &approver).await
                }?;
                finish(live, &reply);
                return Ok(reply);
            }
            if let Backend::Agent { tool: AgentTool::Muse, model } = &self.config.backend {
                return self.run_muse_server(program, &args, model.as_deref(), &prompt, &images, on_progress, &approver).await;
            }
            if matches!(&self.config.backend, Backend::Agent { tool: AgentTool::ClaudeCode, .. }) {
                let reply = runner.run_claude_asking(program, &args, &prompt, follow_up.as_deref(), &images, on_progress, &approver, live.as_mut()).await?;
                finish(live, &reply);
                return Ok(reply);
            }
            if reply_bridge {
                return runner.run_reply_bridge(program, &args, format, prompt, images, on_progress, &approver, reply_batch).await;
            }
            self.run_one_shot(program, args, format, prompt, on_progress, &approver).await
        });
        let turn = async {
            if let Some(bridge) = &bridge {
                let mut tools = self.cli_toolbox();
                if !code_mode { tools.code_mode_policy = crate::code_mode_policy::off(); }
                let mut batch = crate::api_tools::Turn::new(&tools,self.config.access,self.plan.is_some(),self.plan.unwrap_or(self.config.access),&approver,on_progress);
                tokio::select! {
                    biased;
                    result = bridge.serve(&mut batch,&self.code_mode_cancel) => {
                        self.processes.terminate_all().await.map_err(ParticipantError::CleanupIncomplete)?;
                        Err(ParticipantError::Failed(match result {Ok(())=>"Code Mode turn cancelled".into(),Err(e)=>format!("Code Mode connection failed: {e}")}))
                    },
                    result = turn => result,
                }
            } else { turn.await }
        };
        // The time limit is on silence, not on the whole turn. Time spent
        // waiting for the person to answer does not count against it.
        // Delegated execution is watched by the host at 20 quiet minutes (60
        // during a command). Its cancellation path still owns this process tree.
        // A second stall is reported and left for the user, per watchdog policy.
        if self.watchdog_managed && !self.tools_disabled { return turn.await; }
        tokio::pin!(turn);
        loop {
            let left = self.timeout.saturating_sub(last_heard.lock().unwrap().elapsed());
            tokio::select! {
                result = &mut turn => return result,
                _ = tokio::time::sleep(left.max(Duration::from_millis(50))) => {
                    let over = last_heard.lock().unwrap().elapsed() >= self.timeout;
                    if over && !asking.load(Ordering::SeqCst) {
                        let mut cleanup = self.processes.terminate_all().await.err();
                        // Give the protocol task time to consume EOF and wait
                        // the direct child so it is reaped before returning.
                        let _ = tokio::time::timeout(Duration::from_millis(500), &mut turn).await;
                        if cleanup.is_some() {
                            let retry = self.processes.terminate_all().await.err();
                            cleanup = cleanup.or(retry);
                        }
                        if let Some(cleanup) = cleanup {
                            return Err(ParticipantError::CleanupIncomplete(format!("`{program}` timed out and its worker tree could not be verified stopped: {cleanup}")));
                        }
                        return Err(ParticipantError::Failed(format!(
                            "`{program}` went {} seconds without any output, so it was stopped",
                            self.timeout.as_secs()
                        )));
                    }
                }
            }
        }
    }

    async fn cancel_active_turn(&self) -> Result<bool, String> {
        if let Some(slot) = &self.live { slot.clear(); }
        self.code_mode_cancel.stop();
        self.processes.terminate_all().await
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn review_discards_incoming_and_retained_computer_capabilities_before_cli_setup() {
        use apex_core::{ComputerTurn, TurnRequest};
        let config = serde_json::from_value(serde_json::json!({
            "id":"codex", "display_name":"Codex", "backend":{"kind":"agent","tool":"codex"}, "access":"full"
        })).unwrap();
        let mut bot = super::CliParticipant::new(config).with_context(&crate::BuildContext {
            live_sessions: true, codex_hook: Some("/fixture/codex-hook".into()),
            ..Default::default()
        }).with_computer_tools_only();
        let grant = ComputerTurn { relay: "/fixture/SpikeMCP".into(), thread_id: "work".into(), participant_id: "codex".into(), token: "fixture-token".into() };
        bot.computer = Some(grant.clone());
        let mut request = TurnRequest { computer: Some(grant), ..Default::default() };
        let review = bot.for_review(&mut request);
        assert!(request.computer.is_none());
        assert!(review.live.is_none() && !review.computer_on() && review.computer.is_none());
        assert!(!review.computer_only && review.codex_hook.is_none() && review.code_mode_transport().is_none());
        assert!(review.tools_disabled && review.mcp_disabled);
        assert!(review.review_scoped);
        assert!(bot.computer_on() && bot.live.is_some());
    }

    #[test]
    fn linked_cli_reviews_disable_personal_mcp_for_every_model_only_provider() {
        for tool in ["codex", "claude_code", "grok", "muse"] {
            let config = serde_json::from_value(serde_json::json!({
                "id":"reviewer", "display_name":"Reviewer", "backend":{"kind":"agent","tool":tool}, "access":"full"
            })).unwrap();
            let work = super::CliParticipant::new(config).with_context(&crate::BuildContext {
                cwd: Some("/fixture/work".into()), live_sessions: true, ..Default::default()
            });
            let mut request = apex_core::TurnRequest { cwd: Some("/fixture/work".into()), ..Default::default() };
            let review = work.for_review(&mut request);
            assert!(review.tools_disabled && review.mcp_disabled && !review.computer_on(), "{tool}");
            assert!(review.live.is_none() && review.cwd.is_none() && request.cwd.is_none());
            assert_eq!(review.config.access, apex_core::Access::Read);
            assert!(work.live.is_some() && !work.tools_disabled && !work.mcp_disabled);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn work_review_refuses_standalone_gemini_after_agy_disappears() {
        use apex_core::{Access, Approver, Decision, Participant, ProposedAction, TurnRequest};
        use std::os::unix::fs::PermissionsExt;
        struct Review;
        #[async_trait::async_trait]
        impl Approver for Review {
            fn read_only_review(&self) -> bool { true }
            async fn decide(&self, _: ProposedAction) -> Decision { panic!("Review asked for approval"); }
        }

        let temp = crate::attachments::Staged::new().unwrap();
        let binary = temp.dir.join("gemini");
        std::fs::write(&binary, "#!/bin/sh\ntouch \"$0.launched\"\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let config = serde_json::from_value(serde_json::json!({
            "id":"negron", "display_name":"Negron", "access":"read",
            "backend":{"kind":"agent","tool":"gemini"}
        })).unwrap();
        let reviewer = super::CliParticipant::new(config).with_context(&crate::BuildContext {
            path: Some(temp.dir.to_string_lossy().into_owned()), ..Default::default()
        });
        let request = TurnRequest { access: Some(Access::Read), ..Default::default() };
        let error = reviewer.respond_with_approvals(request, &|_| {}, &Review).await.unwrap_err();
        assert!(error.to_string().contains("read-only agy runtime changed"));
        assert!(!temp.dir.join("gemini.launched").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn full_setting_allows_launch_without_a_second_approval() {
        if crate::linux_jail::reran_alone() { return; }
        use apex_core::Participant;
        let temp = crate::attachments::Staged::new().unwrap();
        let data = temp.dir.join("data");
        let project = temp.dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        apex_core::folder_trust::mark_tainted(&data, &project).unwrap();
        let config = |id: &str| serde_json::from_value(serde_json::json!({
            "id": id, "display_name": id, "access": "full",
            "backend": {"kind":"cli", "program":"/bin/sh", "args":["-c", "printf approved"]}
        })).unwrap();
        let context = crate::BuildContext { cwd: Some(project.clone()), data_dir: Some(data.clone()), ..Default::default() };
        let bot = super::CliParticipant::new(config("null")).with_context(&context);
        let request = || apex_core::TurnRequest { system: "test".into(), ..Default::default() };
        // Existing and newly created Full agents need no ledger or folder acceptance.
        assert_eq!(bot.respond(request(), &|_| {}).await.unwrap().text, "approved");
        let other = super::CliParticipant::new(config("jigga")).with_context(&context);
        assert_eq!(other.respond(request(), &|_| {}).await.unwrap().text, "approved");
        for legacy in [r#"{"agents":[]}"#, "malformed retired ledger"] {
            std::fs::write(data.join("agent-full-access.json"), legacy).unwrap();
            assert_eq!(bot.respond(request(), &|_| {}).await.unwrap().text, "approved");
        }
        assert!(!apex_core::folder_trust::is_accepted(&data, &project));
        // Full history must never let a downgraded agent escape its jail.
        crate::linux_jail::set_forced_for_test(true);
        crate::linux_jail::set_state_for_test(Some(crate::linux_jail::JailState::Fails("restricted jail refused".into())));
        for access in [apex_core::Access::Read, apex_core::Access::Ask, apex_core::Access::Edits] {
            let mut restricted: apex_core::ParticipantConfig = config("null");
            restricted.access = access;
            let bot = super::CliParticipant::new(restricted).with_context(&context);
            assert!(bot.respond(request(), &|_| {}).await.unwrap_err().to_string().contains("restricted jail refused"));
        }
    }

    use apex_core::AgentTool;

    #[cfg(target_os = "macos")]
    #[test]
    fn code_mode_uses_the_worker_transport_and_obeys_host_policy() {
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Gemini] {
            let config = serde_json::from_value(serde_json::json!({"id":"test","display_name":"Test","backend":{"kind":"agent","tool":tool}})).unwrap();
            let bot = super::CliParticipant::new(config).with_context(&crate::BuildContext {
                codex_hook: Some(std::env::current_exe().unwrap()), ..Default::default()
            });
            assert_eq!(bot.code_mode_transport().is_some(), tool != AgentTool::Gemini);
            let data = std::env::temp_dir().join(format!("cli-code-mode-policy-{}-{tool:?}", std::process::id()));
            let bot = bot.with_context(&crate::BuildContext { cwd: Some(data.clone()), data_dir: Some(data.clone()), codex_hook: Some(std::env::current_exe().unwrap()), ..Default::default() });
            crate::set_code_mode_enabled(&data, false);
            assert!(bot.code_mode_transport().is_none(), "Off must disable automatic MCP setup for {tool:?}");
            crate::set_code_mode_enabled(&data, true);
            assert_eq!(bot.code_mode_transport(), Some(if tool == AgentTool::Gemini { super::CodeModeTransport::Reply } else { super::CodeModeTransport::Mcp }));
            assert!(bot.clone().with_tools_disabled().code_mode_transport().is_none());
            assert!(bot.clone().with_mcp_disabled().code_mode_transport().is_none());
            assert!(bot.with_computer_tools_only().code_mode_transport().is_none());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn delegated_watchdog_owns_silence_but_ordinary_cli_still_times_out() {
        use apex_core::Participant;
        use std::time::Duration;
        let config = || serde_json::from_value(serde_json::json!({"id":"quiet","display_name":"Quiet","backend":{"kind":"cli","program":"/bin/sh","args":["-c","sleep 0.25; printf recovered"]}})).unwrap();
        let request = || apex_core::TurnRequest { computer:None, system:"test".into(), turns:vec![], unseen:vec![], access:None, effort_override:None, plan:false, cwd:None, ..Default::default() };
        let ordinary = super::CliParticipant::new(config()).with_timeout(Duration::from_millis(50));
        assert!(ordinary.respond(request(), &|_| {}).await.unwrap_err().to_string().contains("without any output"));
        let delegated = super::CliParticipant::new(config()).with_context(&crate::BuildContext { watchdog_managed:true, ..Default::default() }).with_timeout(Duration::from_millis(50));
        assert_eq!(delegated.respond(request(), &|_| {}).await.unwrap().text, "recovered");
    }

    #[cfg(target_os="macos")]
    #[tokio::test]
    async fn assistant_stop_owns_codex_inventory_startup() {
        use apex_core::Participant;
        use std::os::unix::fs::PermissionsExt;
        let folder=crate::attachments::Staged::new().unwrap();
        let script=folder.dir.join("codex");std::fs::write(&script,"#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
        std::fs::set_permissions(&script,std::fs::Permissions::from_mode(0o700)).unwrap();
        let config=serde_json::from_value(serde_json::json!({"id":"a","display_name":"Assistant","backend":{"kind":"agent","tool":"codex"}})).unwrap();
        let mut bot=super::CliParticipant::new(config).with_context(&crate::BuildContext{path:folder.dir.to_str().map(str::to_owned),..Default::default()}).with_tools_disabled();
        bot.isolation=Some(std::sync::Arc::new(crate::gateway_sandbox::Isolation::new(&apex_core::Backend::Scripted{lines:vec![]}).unwrap()));
        let request=apex_core::TurnRequest{computer: None,system:"Hello".into(),turns:vec![],unseen:vec![],access:None,effort_override:None,plan:false,cwd:None, ..Default::default() };
        let call=bot.respond(request,&|_|{});tokio::pin!(call);
        let mut owned=false;
        for _ in 0..100 {
            tokio::select!{_=&mut call=>panic!("startup unexpectedly completed"),_=tokio::time::sleep(std::time::Duration::from_millis(10))=>{}}
            if bot.cancel_active_turn().await.unwrap(){owned=true;break;}
        }
        assert!(owned,"Stop must own and terminate inventory startup, not only the later model process");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn computer_codex_replaces_a_reserved_server_after_isolation() {
        use std::os::unix::fs::PermissionsExt;
        let folder = crate::attachments::Staged::new().unwrap();
        let script = folder.dir.join("codex");
        std::fs::write(&script, r#"#!/bin/sh
case "$*" in
  *'mcp list --json'*) printf '%s\n' '[{"name":"apex-computer"},{"name":"other"}]'; exit 0 ;;
esac
printf '%s\n' "$@" > "$0.args"
exit 1
"#).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let config = serde_json::from_value(serde_json::json!({"id":"a","display_name":"A","backend":{"kind":"agent","tool":"codex"}})).unwrap();
        let mut bot = CliParticipant::new(config).with_context(&crate::BuildContext {
            path: folder.dir.to_str().map(str::to_owned), ..Default::default()
        }).with_computer_tools_only();
        bot.computer = Some(apex_core::ComputerTurn { relay: "/fixture/SpikeMCP".into(), thread_id: "assistant:a".into(), participant_id: "a".into(), token: "fixture-token".into() });
        // Call the transport with a fake executable; no account or provider is used.
        let _ = bot.run_codex_server(None, "hello", &[], &|_| {}, &apex_core::NoApprover).await;
        let args = std::fs::read_to_string(folder.dir.join("codex.args")).unwrap();
        let reserved = args.lines().filter(|line| line.starts_with("mcp_servers.apex-computer")).last().unwrap();
        assert!(reserved.contains("enabled=true"), "the trusted replacement must win: {args}");
        assert!(reserved.contains("/fixture/SpikeMCP"));
        assert!(args.lines().any(|line| line == "mcp_servers.other.enabled=false"));
        assert!(!args.contains("fixture-token"));
    }

    #[tokio::test]
    async fn assistant_request_cannot_reenable_workspace_access() {
        use apex_core::Participant;
        let config=serde_json::from_value(serde_json::json!({"id":"a","display_name":"Assistant","backend":{"kind":"agent","tool":"codex"},"access":"full"})).unwrap();
        let bot=super::CliParticipant::new(config).with_context(&crate::BuildContext{path:Some("/no-assistant-executables".into()),..Default::default()}).with_tools_disabled();
        let request=apex_core::TurnRequest{computer: None,system:"Hello".into(),turns:vec![],unseen:vec![],access:Some(apex_core::Access::Full),effort_override:None,plan:false,cwd:None, ..Default::default() };
        let result=bot.respond(request,&|_|{}).await;
        assert!(matches!(result,Err(ref why) if why.to_string().contains("Text-only turns cannot")),"workspace escalation must refuse before launching any provider");
    }

    #[test]
    fn tool_free_assistant_keeps_explicit_image_authority() {
        let folder = crate::attachments::Staged::new().unwrap();
        let image = folder.dir.join("screen.png");
        std::fs::write(&image, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        let config = serde_json::from_value(serde_json::json!({"id":"a","display_name":"Assistant","backend":{"kind":"agent","tool":"claude_code"},"access":"full"})).unwrap();
        let bot = super::CliParticipant::new(config).with_context(&crate::BuildContext {
            attachment_roots: vec![folder.dir.canonicalize().unwrap()], ..Default::default()
        }).with_tools_disabled();
        let request = apex_core::TurnRequest { turns: vec![apex_core::ViewTurn {
            role: apex_core::Role::User, content: format!("Attached image: {}", image.display())
        }], ..Default::default() };
        let images = crate::attachments::for_request(&request, &bot.attachment_roots).unwrap().images;
        assert_eq!(crate::attachments::claude_content("describe", &images)[1]["source"]["data"], "iVBORw0KGgpmaXh0dXJl");
        assert!(bot.tools_disabled && bot.mcp_disabled);
        assert_eq!(bot.config.access, apex_core::Access::Read);
        assert!(bot.deck.is_none() && bot.codex_hook.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn assistant_text_mode_accepts_known_agents_without_inheriting_tools() {
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Gemini, AgentTool::Grok, AgentTool::Muse] {
            let config: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"a","display_name":"Assistant","backend":{"kind":"agent","tool":tool},"access":"full"})).unwrap();
            let mut participant = super::CliParticipant::new(config).with_tools_disabled();
            // Non-Claude CLIs require the private process boundary before launch.
            if tool != AgentTool::ClaudeCode {
                participant.isolation = Some(std::sync::Arc::new(crate::gateway_sandbox::Isolation::new(&apex_core::Backend::Scripted { lines: vec![] }).unwrap()));
            }
            let (program,args,_) = participant.command_line().unwrap_or_else(|e| panic!("{tool:?}: {e}"));
            assert!(participant.mcp_disabled, "assistant turns disable personal MCP");
            assert_eq!(participant.config.access, apex_core::Access::Read);
            match tool {
                AgentTool::ClaudeCode => assert!(args.windows(2).any(|a| a == ["--tools", ""])),
                AgentTool::Codex => assert_eq!(program,"codex"),
                AgentTool::Gemini => assert_eq!(program,"gemini","shared Antigravity service cannot bypass isolation"),
                AgentTool::Grok => { assert!(args.windows(2).any(|a| a == ["--tools", ""])); assert!(args.contains(&"--no-subagents".into())); assert!(args.contains(&"--disable-web-search".into())); },
                AgentTool::Muse => assert!(args.windows(2).any(|a| a == ["--preset", "empty"])),
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_assistant_runs_antigravity_with_every_tool_denied_only_without_the_gemini_cli() {
        use std::os::unix::fs::PermissionsExt;
        let files = crate::attachments::Staged::new().unwrap();
        let config: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"a","display_name":"A","backend":{"kind":"agent","tool":"gemini","model":"gemini-helium"},"access":"full","effort":"low"})).unwrap();
        let context = crate::BuildContext { path: Some(files.dir.display().to_string()), ..Default::default() };
        let add = |name: &str| {
            std::fs::write(files.dir.join(name), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(files.dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let line = || {
            // As `build_assistant` makes it.
            let mut bot = CliParticipant::new(config.clone()).with_context(&context).with_own_login();
            assert!(bot.command_line().is_err(), "never outside its private home");
            bot.isolation = Some(std::sync::Arc::new(crate::gateway_sandbox::Isolation::new(&apex_core::Backend::Scripted { lines: vec![] }).unwrap()));
            bot.command_line().unwrap()
        };
        add("agy");
        let (program, args, _) = line();
        assert_eq!(program, "agy");
        assert!(args.iter().any(|a| a.contains("\"toolPermission\":\"strict\"") && a.contains("command(*)") && a.contains("mcp(*)")));
        assert!(args.windows(2).any(|a| a == ["--model", "gemini-helium"]) && args.windows(2).any(|a| a == ["--effort", "low"]));
        add("gemini");
        assert_eq!(line().0, "gemini");
    }

    #[test]
    fn only_a_computer_turn_widens_a_tool_free_claude_and_only_by_that_server() {
        let config: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"a","display_name":"A","backend":{"kind":"agent","tool":"claude_code"}})).unwrap();
        let turn = apex_core::ComputerTurn { relay: "/A/SpikeMCP".into(), thread_id: "assistant:a".into(), participant_id: "p".into(), token: "t".repeat(64) };
        let mut plain = CliParticipant::new(config.clone()).with_tools_disabled();
        plain.computer = Some(turn.clone());
        let args = plain.command_line().unwrap().1;
        assert!(args.iter().any(|a| a == "--safe-mode"), "a tool-free participant ignores a stray capability");
        assert!(!args.iter().any(|a| a == "--mcp-config"));
        let empty = CliParticipant::new(config.clone()).with_computer_tools_only();
        assert!(empty.command_line().unwrap().1.iter().any(|a| a == "--safe-mode"), "no capability, no tools");
        let mut computer = CliParticipant::new(config).with_computer_tools_only();
        computer.computer = Some(turn);
        let args = computer.command_line().unwrap().1;
        // Safe mode silently removes the server, so it can't be kept here.
        assert!(!args.iter().any(|a| a == "--safe-mode"));
        for kept in [["--tools", ""], ["--setting-sources", ""]] { assert!(args.windows(2).any(|a| a == kept), "{kept:?}"); }
        assert!(args.iter().any(|a| a == "--strict-mcp-config") && args.iter().any(|a| a == "--restricted"));
        assert!(args.iter().filter(|a| a.as_str() == "--mcp-config").count() == 1);
        assert!(!args.join(" ").contains(&"t".repeat(64)));
    }

    #[test]
    fn tools_disabled_preserves_claude_fast_mode_and_gemini_effort_without_permissions() {
        let claude_fast: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "c",
            "display_name": "Claude",
            "backend": { "kind": "agent", "tool": "claude_code", "model": "opus" },
            "speed": "fast",
            "effort": "high",
            "access": "full"
        }))
        .unwrap();
        let participant = super::CliParticipant::new(claude_fast).with_tools_disabled();
        let (_, args, _) = participant.command_line().unwrap();
        assert!(args.windows(2).any(|w| w == ["--tools", ""]));
        assert!(args.windows(2).any(|w| w == ["--settings", r#"{"fastMode":true}"#]));
        assert!(!args.iter().any(|a| a.contains("permissions")));
        assert!(!args.iter().any(|a| a == "--permission-mode" || a == "--add-dir" || a == "--allowedTools"));

        let claude_normal: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "c",
            "display_name": "Claude",
            "backend": { "kind": "agent", "tool": "claude_code", "model": "opus" },
            "access": "full"
        }))
        .unwrap();
        let participant = super::CliParticipant::new(claude_normal).with_tools_disabled();
        let (_, args, _) = participant.command_line().unwrap();
        assert!(!args.iter().any(|a| a == "--settings"));

        #[cfg(target_os = "macos")]
        {
            let gemini: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
                "id": "g",
                "display_name": "Gemini",
                "backend": { "kind": "agent", "tool": "gemini", "model": "gemini-2.5-pro" },
                "effort": "high"
            }))
            .unwrap();
            let mut participant = super::CliParticipant::new(gemini).with_tools_disabled();
            participant.isolation = Some(std::sync::Arc::new(
                crate::gateway_sandbox::Isolation::new(&apex_core::Backend::Scripted { lines: vec![] }).unwrap(),
            ));
            let (program, args, _) = participant.command_line().unwrap();
            assert_eq!(program, "gemini");
            assert!(args.windows(2).any(|w| w == ["--effort", "high"]));
        }
    }

    #[test]
    fn a_promoted_claude_bot_keeps_the_tools_a_chat_takes_away() {
        let full: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "c",
            "display_name": "Claude",
            "backend": { "kind": "agent", "tool": "claude_code", "model": "opus" },
            "access": "full"
        }))
        .unwrap();
        // What a Work thread builds for the same bot after a chat is promoted.
        let (_, work, _) = super::CliParticipant::new(full.clone()).command_line().unwrap();
        assert!(work.windows(2).any(|w| w == ["--permission-mode", "bypassPermissions"]), "a Work bot at Full keeps its access: {work:?}");
        assert!(work.windows(2).any(|w| w == ["--settings", r#"{"permissions":{"allow":["TaskCreate","TaskUpdate"],"ask":["mcp__*","Bash","PowerShell","Monitor"]}}"#]), "{work:?}");
        // The chat build of the same bot has neither.
        let (_, chat, _) = super::CliParticipant::new(full).with_tools_disabled().command_line().unwrap();
        assert!(!chat.iter().any(|a| a == "--permission-mode"), "{chat:?}");
        assert!(!chat.iter().any(|a| a == "--settings"), "{chat:?}");
        assert!(chat.windows(2).any(|w| w == ["--tools", ""]));
    }

    #[test]
    fn gateway_mcp_inventory_disables_every_named_server_and_rejects_bad_shapes() {
        let flags = super::codex_mcp_disable_flags(br#"[{"name":"hl_mcp"},{"name":"x-publisher_mcp"}]"#).unwrap();
        assert!(flags.contains(&"mcp_servers.hl_mcp.enabled=false".to_string()));
        assert!(flags.contains(&"mcp_servers.x-publisher_mcp.enabled=false".to_string()));
        assert!(super::codex_mcp_disable_flags(br#"{}"#).is_err());
        assert!(super::codex_mcp_disable_flags(br#"[{}]"#).is_err());
    }
    use super::{failure_summary, sign_in_hint, summarize_error, CliParticipant};
    use crate::events::{EventReader, OutputFormat};

    #[test]
    fn private_claude_failure_uses_only_structured_status() {
        let config: apex_core::ParticipantConfig = serde_json::from_value(serde_json::json!({
            "id": "claude", "display_name": "Claude",
            "backend": {"kind":"agent", "tool":"claude_code", "model":null}
        })).unwrap();
        for (status, expected, used_computer) in [
            ("401", "/login", false),
            ("429", "rate limit", true),
            ("503", "HTTP 503", false),
            ("null", "Private error details", true),
            ("12345", "Private error details", false),
        ] {
            let mut participant = CliParticipant::new(config.clone());
            let mut reader = EventReader::new(OutputFormat::ClaudeStream, None);
            if used_computer {
                reader.push(concat!(
                    r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"1","name":"mcp__apex-computer__inspect","input":{}}]}}"#,
                    "\n"
                ));
            } else {
                participant.computer = Some(apex_core::ComputerTurn {
                    relay: "/test/relay".into(), thread_id: "room".into(),
                    participant_id: "claude".into(), token: "test".into(),
                });
            }
            reader.push(&format!(r#"{{"type":"result","is_error":true,"api_error_status":{status},"result":"private-payload"}}"#));
            reader.finish();
            let error = participant.settle("claude", false, "exit status: 1", "private-payload", reader)
                .unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("private-payload"));
        }
    }

    #[test]
    fn reported_cost_reaches_the_cli_reply() {
        let config = serde_json::from_value(serde_json::json!({
            "id": "claude", "display_name": "Claude",
            "backend": {"kind":"agent", "tool":"claude_code", "model":null}
        })).unwrap();
        let mut reader = EventReader::new(OutputFormat::ClaudeStream, None);
        reader.push(r#"{"type":"result","is_error":false,"result":"Done.","total_cost_usd":0.025}"#);
        reader.finish();
        let reply = CliParticipant::new(config)
            .settle("claude", true, "ok", "", reader)
            .unwrap();
        assert_eq!(reply.cost_micros, Some(25_000));
    }

    #[test]
    fn the_last_error_line_wins_and_its_json_message_is_unwrapped() {
        let stderr = "OpenAI Codex v0.155.1\n--------\nworkdir: /tmp\nuser\nYou are null...\n\
warning: Model metadata for `x` not found.\n\
2026-10-03T09:52:02Z ERROR rmcp::transport::worker: worker quit with fatal: Transport channel closed\n\
ERROR: {\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The 'x' model is not supported when using Codex with a ChatGPT account.\"}}\n\
ERROR: {\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The 'x' model is not supported when using Codex with a ChatGPT account.\"}}";
        assert_eq!(
            summarize_error(stderr),
            "The 'x' model is not supported when using Codex with a ChatGPT account."
        );
    }

    #[test]
    fn a_plain_error_line_is_shown_without_its_prefix() {
        assert_eq!(summarize_error("starting up\nerror: unknown flag --frob\n"), "unknown flag --frob");
        assert_eq!(summarize_error("Error something broke"), "something broke");
    }

    #[test]
    fn without_an_error_line_the_last_few_distinct_lines_are_shown() {
        assert_eq!(summarize_error("one\ntwo\nthree\nfour\nfour\n"), "two | three | four");
        assert_eq!(summarize_error("errors were found: 3"), "errors were found: 3");
        assert_eq!(summarize_error("  \n\n"), "no error output");
    }

    #[test]
    fn very_long_lines_are_cut() {
        let long = format!("error: {}", "x".repeat(5000));
        let summary = summarize_error(&long);
        assert_eq!(summary.chars().count(), 301);
        assert!(summary.ends_with('…'));
    }

    #[test]
    fn a_failure_printed_as_normal_output_is_shown_when_the_error_output_is_empty() {
        // Claude Code reports a failure inside the run on standard output.
        assert_eq!(failure_summary("", "Not logged in · Please run /login\n"), "Not logged in · Please run /login");
        assert_eq!(failure_summary("   \n", ""), "no error output");
    }

    #[test]
    fn normal_output_beats_warnings_but_not_an_explicit_error_line() {
        let warnings = "\"m\" isn't described by this version's model catalog\n[tool:unrecognized_model] {}";
        let answer = "There's an issue with the selected model (m). It may not exist or you may not have access to it.";
        assert_eq!(failure_summary(warnings, answer), answer);
        assert_eq!(failure_summary("error: unknown option '--effort'", "partial reply"), "unknown option '--effort'");
        assert_eq!(failure_summary("some warning", ""), "some warning");
    }

    #[test]
    fn a_signed_out_failure_says_how_to_sign_in() {
        let hint = sign_in_hint("claude", "Not logged in · Please run /login").unwrap();
        assert!(hint.contains("/login"), "{hint}");
        assert!(sign_in_hint("/opt/homebrew/bin/codex", "Invalid API key").unwrap().contains("codex login"));
        assert!(sign_in_hint("mytool", "please log in first").is_some());
        assert!(sign_in_hint("claude", "usage limit reached").is_none());
    }
    #[test]
    fn an_abandoned_question_restarts_the_quiet_clock() {
        use super::{AtomicBool, Duration, Instant, Mutex, Ordering, Timed};
        use apex_core::{ActionKind, Approver, Decision, ProposedAction};
        use futures::FutureExt;
        struct Never;
        #[async_trait::async_trait]
        impl Approver for Never {
            async fn decide(&self, _: ProposedAction) -> Decision { std::future::pending().await }
        }
        let last_heard = Mutex::new(Instant::now() - Duration::from_secs(60));
        let asking = AtomicBool::new(false);
        let timed = Timed { retire_session: AtomicBool::new(false), inner: &Never, last_heard: &last_heard, asking: &asking };
        let mut waiting = timed.decide(ProposedAction { kind: ActionKind::Tool, title: "probe: place_order".into(), detail: "{}".into(), expires_at: None, risky: false, every_time: false });
        assert!(waiting.as_mut().now_or_never().is_none());
        assert!(asking.load(Ordering::SeqCst));
        drop(waiting);
        assert!(!asking.load(Ordering::SeqCst), "the quiet clock runs again");
        assert!(last_heard.lock().unwrap().elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_quiet_clock_stops_while_the_person_answers_a_question() {
        use super::{AtomicBool, Duration, Instant, Mutex, Ordering, Timed};
        use apex_core::{Answer, Approver, Decision, ProposedAction, Question};
        use futures::FutureExt;
        struct Thinking;
        #[async_trait::async_trait]
        impl Approver for Thinking {
            async fn decide(&self, _: ProposedAction) -> Decision { Decision::Reject }
            async fn ask(&self, _: Vec<Question>) -> Answer { std::future::pending().await }
        }
        let last_heard = Mutex::new(Instant::now() - Duration::from_secs(60));
        let asking = AtomicBool::new(false);
        let timed = Timed { retire_session: AtomicBool::new(false), inner: &Thinking, last_heard: &last_heard, asking: &asking };
        let mut waiting = timed.ask(vec![Question { header: String::new(), question: "Go?".into(), options: vec![], multi_select: false }]);
        assert!(waiting.as_mut().now_or_never().is_none());
        assert!(asking.load(Ordering::SeqCst), "the person is being asked, so the bot is not quiet");
        drop(waiting);
        assert!(!asking.load(Ordering::SeqCst));
        assert!(last_heard.lock().unwrap().elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_plan_note_gets_through_and_the_quiet_clock_stops_for_a_plan_card() {
        use super::{AtomicBool, Duration, Instant, Mutex, Ordering, Timed};
        use apex_core::{ActionKind, Approver, Decision, PlanAnswer, ProposedAction};
        use futures::FutureExt;
        struct Noted<'a>(&'a AtomicBool);
        #[async_trait::async_trait]
        impl Approver for Noted<'_> {
            async fn decide(&self, _: ProposedAction) -> Decision { Decision::Approve }
            async fn decide_plan(&self, _: ProposedAction) -> PlanAnswer {
                assert!(self.0.load(Ordering::SeqCst), "the person is being asked");
                PlanAnswer { decision: Decision::Approve, note: Some("Do NOT do step 2".into()) }
            }
        }
        let last_heard = Mutex::new(Instant::now() - Duration::from_secs(60));
        let asking = AtomicBool::new(false);
        let inner = Noted(&asking);
        let timed = Timed { retire_session: AtomicBool::new(false), inner: &inner, last_heard: &last_heard, asking: &asking };
        let start = ProposedAction { kind: ActionKind::Plan, title: "Start the work?".into(), detail: "1. A".into(), expires_at: None, risky: false, every_time: false };
        let answer = timed.decide_plan(start).now_or_never().expect("answered");
        assert_eq!(answer.note.as_deref(), Some("Do NOT do step 2"));
        assert!(!asking.load(Ordering::SeqCst));
    }
}

#[cfg(test)]
mod auto_tests {
    use super::*;
    use crate::presets::agent_command_with;
    #[test]
    fn reply_override_uses_the_tools_flags_and_does_not_change_saved_settings() {
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex] {
            let config: ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"bot","display_name":"Bot","backend":{"kind":"agent","tool":tool,"model":null},"effort":"xhigh"})).unwrap();
            let temporary = effective_turn_config(&config, Some("low"));
            let (_, args) = agent_command_with(tool, None, temporary.effort.as_deref(), None, Access::Read, false);
            assert!(args.iter().any(|s| s == "low" || s == "model_reasoning_effort=\"low\""));
            assert_eq!(config.effort.as_deref(), Some("xhigh"));
            assert_eq!(effective_turn_config(&config, None).effort.as_deref(), Some("xhigh"));
        }
    }
    #[test]
    fn an_unsupported_model_is_not_changed_by_an_override() {
        let config: ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"bot","display_name":"Bot","backend":{"kind":"agent","tool":"claude_code","model":"haiku"},"effort":"high"})).unwrap();
        assert_eq!(effective_turn_config(&config, Some("low")), config);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod gateway_linux_regression {
    use super::*;
    #[test]
    fn compact_summary_uses_the_own_login_and_other_read_turns_stay_jailed() {
        if crate::linux_jail::reran_alone() { return; }
        crate::linux_jail::set_forced_for_test(true);
        let claude: ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"c","display_name":"C","backend":{"kind":"agent","tool":"claude_code"},"access":"read"})).unwrap();
        // A read-only worker and a talk-only chat turn keep Deck's jailed login.
        assert!(CliParticipant::new(claude.clone()).jailed());
        assert!(CliParticipant::new(claude.clone()).with_tools_disabled().jailed());
        // The /compact summarizer signs in like a Mac turn.
        let summarizer = CliParticipant::new(claude.clone()).with_own_login();
        assert!(!summarizer.jailed());
        assert!(summarizer.tools_disabled && summarizer.mcp_disabled);
        assert_eq!(summarizer.config.access, Access::Read);
        // A jailed sign-in failure names Deck's login, not the terminal one.
        let jailed = CliParticipant::new(claude);
        let hint = jailed.sign_in_hint("/usr/bin/codex", "401 Unauthorized: Missing bearer").unwrap();
        assert!(hint.contains("apex") && hint.contains("/login") && !hint.contains("codex login"), "{hint}");
        assert!(summarizer.sign_in_hint("codex", "401 Unauthorized").unwrap().contains("codex login"));

        // Own-login agy summary skips the workspace jail, requires private Isolation
        // (never inheriting host HOME/MCP config), and runs strict deny-all flags.
        let dir = std::env::temp_dir().join(format!("apex-cli-agy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let agy_bin = dir.join("agy");
        std::fs::write(&agy_bin, "#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&agy_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let gemini: ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"g","display_name":"G","backend":{"kind":"agent","tool":"gemini","model":"gemini-3"},"access":"read"})).unwrap();
        let ctx = BuildContext { path: Some(dir.to_string_lossy().into_owned()), ..Default::default() };
        let mut agy_sum = CliParticipant::new(gemini).with_context(&ctx).with_own_login_agy();
        assert!(!agy_sum.jailed());
        assert!(agy_sum.own_login_agy());
        assert!(
            agy_sum.command_line().is_err(),
            "own-login agy must refuse to run without private Isolation"
        );
        if crate::gateway_sandbox::isolation_available(None).is_ok() {
            agy_sum.isolation = Some(std::sync::Arc::new(
                crate::gateway_sandbox::Isolation::new(&Backend::Scripted { lines: vec![] }).unwrap(),
            ));
            let (program, args, format) = agy_sum.command_line().unwrap();
            assert_eq!(program, "agy");
            assert_eq!(format, OutputFormat::AntigravityStream);
            assert!(args.iter().any(|a| a == "--disable-slash-commands"));
            assert!(args.iter().any(|a| a.contains("\"toolPermission\":\"strict\"") && a.contains("read_file(*)")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    #[ignore = "explicit Linux sandbox acceptance; requires working bubblewrap"]
    async fn private_gateway_turn_does_not_enter_the_workspace_jail() {
        use std::os::unix::fs::PermissionsExt;
        if crate::linux_jail::reran_alone() { return; }
        crate::linux_jail::set_forced_for_test(true);
        let files = crate::attachments::Staged::new().unwrap();
        let program = files.dir.join("grok");
        std::fs::write(&program, r#"#!/bin/sh
/bin/cat >/dev/null
[ ! -r /home/l1quid8/.ssh/authorized_keys ] || exit 20
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"PRIVATE_GATEWAY_OK"}]}}'
"#).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let config: ParticipantConfig = serde_json::from_value(serde_json::json!({"id":"fixture","display_name":"Fixture","backend":{"kind":"agent","tool":"grok"}})).unwrap();
        let mut bot=CliParticipant::new(config).with_context(&BuildContext { path:Some(format!("{}:/usr/bin:/bin",files.dir.display())), ..Default::default() }).with_tools_disabled();
        bot.isolation=Some(std::sync::Arc::new(crate::gateway_sandbox::Isolation::new(&Backend::Scripted { lines:vec![] }).unwrap()));
        let reply=bot.respond(TurnRequest::default(), &|_|{}).await.unwrap();
        assert_eq!(reply.text,"PRIVATE_GATEWAY_OK");
    }
}

#[cfg(all(test, target_os = "macos"))]
mod model_only_native_regressions {
    use super::*;
    #[tokio::test]
    async fn tool_free_claude_allows_builtin_plugin_metadata_without_native_tools() {
        use std::os::unix::fs::PermissionsExt;
        let files=crate::attachments::Staged::new().unwrap();
        let program=files.dir.join("claude");
        std::fs::write(&program,r#"#!/bin/sh
IFS= read -r line
printf '%s\n' '{"type":"system","subtype":"init","mcp_servers":[],"tools":[],"plugins":[{"name":"cc-plugin-agents-md","path":"builtin","source":"cc-plugin-agents-md@builtin"}]}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"GATEWAY_PONG"}]}}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"GATEWAY_PONG"}'
"#).unwrap();
        std::fs::set_permissions(&program,std::fs::Permissions::from_mode(0o700)).unwrap();
        let config:ParticipantConfig=serde_json::from_value(serde_json::json!({"id":"fixture","display_name":"Fixture","backend":{"kind":"agent","tool":"claude_code"}})).unwrap();
        let bot=CliParticipant::new(config).with_context(&BuildContext {path:Some(format!("{}:/usr/bin:/bin",files.dir.display())),..Default::default()}).with_tools_disabled();
        assert_eq!(bot.respond(TurnRequest::default(), &|_|{}).await.unwrap().text,"GATEWAY_PONG");
        let script=std::fs::read_to_string(&program).unwrap();
        for (field, value) in [("mcp_servers", "[{\"name\":\"unexpected\"}]"), ("tools", "[\"Bash\"]")] {
            std::fs::write(&program,script.replace(&format!("\"{field}\":[]"),&format!("\"{field}\":{value}"))).unwrap();
            let error=bot.respond(TurnRequest::default(), &|_|{}).await.unwrap_err();
            assert!(error.to_string().contains("advertised native tools"),"{error}");
            assert!(!bot.cancel_active_turn().await.unwrap());
        }
        std::fs::write(&program,script.replace("\"mcp_servers\":[],", "").replace("\"tools\":[]", "\"tools\":[\"Bash\"]")).unwrap();
        assert!(bot.respond(TurnRequest::default(), &|_|{}).await.unwrap_err().to_string().contains("advertised native tools"));
    }
    #[tokio::test]
    async fn a_talk_thread_agent_asks_for_the_path_it_was_opened_without() {
        use std::os::unix::fs::PermissionsExt;
        static BIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let files=crate::attachments::Staged::new().unwrap();
        let program=files.dir.join("claude");
        std::fs::write(&program,r#"#!/bin/sh
IFS= read -r line
printf '%s\n' '{"type":"system","subtype":"init","mcp_servers":[],"tools":[]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"found"}'
"#).unwrap();
        std::fs::set_permissions(&program,std::fs::Permissions::from_mode(0o700)).unwrap();
        BIN.set(format!("{}:/usr/bin:/bin",files.dir.display())).unwrap();
        let config:ParticipantConfig=serde_json::from_value(serde_json::json!({"id":"fixture","display_name":"Fixture","backend":{"kind":"agent","tool":"claude_code"}})).unwrap();
        let context=BuildContext {find_path:Some(||BIN.get().cloned()),..Default::default()};
        let bot=crate::participant_for_room(apex_core::RoomKind::Chat,config,&context);
        assert_eq!(bot.respond(TurnRequest::default(), &|_|{}).await.unwrap().text,"found");
    }
    async fn refuses(tool: AgentTool, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        let files=crate::attachments::Staged::new().unwrap();
        let program=files.dir.join(if tool==AgentTool::Muse {"muse"} else {"grok"});
        std::fs::write(&program,script).unwrap();
        std::fs::set_permissions(&program,std::fs::Permissions::from_mode(0o700)).unwrap();
        let config:ParticipantConfig=serde_json::from_value(serde_json::json!({"id":"fixture","display_name":"Fixture","backend":{"kind":"agent","tool":tool}})).unwrap();
        let mut bot=CliParticipant::new(config).with_context(&BuildContext {path:Some(format!("{}:/usr/bin:/bin",files.dir.display())),..Default::default()}).with_tools_disabled();
        bot.isolation=Some(std::sync::Arc::new(crate::gateway_sandbox::Isolation::new(&Backend::Scripted {lines:vec![]}).unwrap()));
        let result=bot.respond(TurnRequest::default(), &|_|{}).await;
        assert!(matches!(result,Err(ParticipantError::Failed(ref why)) if why.contains("native action")),"{result:?}");
        assert!(!bot.cancel_active_turn().await.unwrap(),"native process must already be stopped");
    }
    #[tokio::test]
    async fn tool_free_grok_rejects_native_tools_even_with_valid_final_text() {
        let script=r#"#!/bin/sh
/bin/cat >/dev/null
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"native","name":"Bash","input":{"command":"echo must-not-run"}}]}}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"{\"content\":\"ok\",\"tool_calls\":[]}"}]}}'
"#;
        refuses(AgentTool::Grok,script).await;
        refuses(AgentTool::Grok,&script.replace("Bash","todo_write")).await;
    }
    #[tokio::test]
    async fn tool_free_muse_rejects_native_tools_even_with_valid_final_text() {
        let script=r#"#!/bin/sh
while IFS= read -r line; do
case "$line" in
*'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"fixture"}}}' ;;
*'"method":"session/start"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"session":{"sessionId":"s1"},"viewCursor":"v0"}}' ;;
*'"method":"turn/start"'*)
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"status":"accepted","turnId":"t1"}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"item/started","params":{"item":{"itemId":"native","kind":"toolCall","tool":"read_file","args":"{\"path\":\"private\"}"}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"item/started","params":{"item":{"itemId":"answer","kind":"agentMessage","text":""}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"item/completed","params":{"item":{"itemId":"answer","kind":"agentMessage","text":"{\"content\":\"ok\",\"tool_calls\":[]}"}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"turn/completed","params":{"turnId":"t1","terminal":"completed"}}' ;;
esac
done
"#;
        refuses(AgentTool::Muse,script).await;
        refuses(AgentTool::Muse,&script.replace("read_file","write_todos")).await;
    }
}
