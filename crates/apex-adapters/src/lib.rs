//! Backends that connect a room participant to a real model.
//!
//! - [`OpenAiCompatParticipant`] talks to any HTTP API that speaks the
//!   OpenAI-style chat completions format with streaming.
//! - [`CliParticipant`] runs a command-line tool once per turn.
//!
//! [`build`] picks the right one from a [`ParticipantConfig`].
//! [`installed_models`] reads the model list a tool keeps for its account.

mod ansi;
mod assistant;
pub use assistant::{assistant_profile_ok, build_assistant, build_computer_assistant, computer_backend_supported};
pub mod api_tools;
mod attachments;
mod api_info;
mod catalog;
mod claude_session;
mod live_session;
pub mod live_decision;
pub mod live_qualify;
mod claude_usage;
mod cli;
mod gemini_usage;
mod gateway_sandbox;
#[cfg(unix)]
pub mod linux_jail;
mod codex_server;
pub mod codex_images;
mod codex_hook;
mod trade_commands;
mod events;
mod executable;
mod grok_images;
mod grok_progress;
mod grok_usage;
pub mod keys;
pub mod known_apis;
mod mcp;
mod code_mode_mcp;
mod code_mode_policy;
pub use code_mode_policy::set_code_mode_enabled;
pub use code_mode_mcp::{relay_main as code_mode_mcp_main, RELAY_ARG as CODE_MODE_MCP_ARG};
mod computer;
pub mod media;
pub mod model_metrics;
mod muse_server;
mod openai;
/// Shared stateless OpenAI Responses wire translation for direct and gateway clients.
pub mod responses;
mod owned_process;
mod phone_env;
mod plan_cache;
mod presets;
pub mod provider_login;
mod step_labels;
mod work_feed;
#[cfg(windows)]
mod windows_job;

use std::path::PathBuf;
use std::sync::Arc;

use apex_core::testing::ScriptedParticipant;
use apex_core::{Access, AgentTool, Backend, Participant, ParticipantConfig, PlanUsage, RoomKind};

pub use catalog::{codex_models_from_cache, installed_models, reported_models};
pub use gateway_sandbox::{isolation_available, Isolation as GatewayIsolation};
pub use codex_hook::{codex_hook_main, hook_command as codex_hook_command, HOOK_ARG as CODEX_HOOK_ARG};

pub use api_info::{balance as api_balance, models_now, cached_kind as cached_model_kind, check_review_model, model as api_model, ApiModel, MediaSpec, ModelKind};
pub use cli::CliParticipant;
pub use openai::{cost_micros as api_cost_micros, list_models, OpenAiCompatParticipant};
pub use openai::shared as shared_response;
pub use phone_env::{DeckEnv, DAEMON_SOCKET, PHONE_HINT};
pub use presets::{agent_command, allow_reading, resolve_gemini_program};
pub use owned_process::{OwnedChild as OwnedProcessChild, Registry as OwnedProcessRegistry};
#[cfg(target_os = "macos")]
pub use owned_process::ready_to_fork;
pub use executable::program as executable_program;
#[cfg(windows)]
pub use executable::on_path as executable_on_path;
#[cfg(windows)]
pub use executable::not_started_by_name as program_not_started_by_name;

/// Pass on what a tool's output amounted to: text, activity, changes,
/// work steps and the to-do list.
pub(crate) fn report(steps: Vec<events::Step>, on_progress: apex_core::ProgressSink<'_>) {
    use apex_core::Progress;
    for step in steps {
        match step {
            events::Step::Text(text) => on_progress(Progress::Text(&text)),
            events::Step::Activity(text) => on_progress(Progress::Activity(&text)),
            events::Step::Change(change) => on_progress(Progress::Change(&change)),
            events::Step::Context(context) => on_progress(Progress::Context(context)),
            events::Step::Plan(plan) => {
                plan_cache::remember(&plan);
                on_progress(Progress::Plan(&plan))
            }
            events::Step::Work(step) => on_progress(Progress::Work(&step)),
            events::Step::Todo(items) => on_progress(Progress::Todo(&items)),
        }
    }
}

pub use api_tools::{web::fetch_public_page, LinkedThreadReader};

/// Where and how command-line participants run.
#[derive(Debug, Clone, Default)]
pub struct BuildContext {
    /// Retain eligible room workers across clean turns.
    pub live_sessions: bool,
    /// Host watchdog owns silence recovery for this delegated execution room.
    pub watchdog_managed: bool,
    /// Deck's own executable, which Codex runs as an approval hook before
    /// each MCP call (`--codex-hook`). `None` leaves Codex on the slower
    /// MCP inventory policy.
    pub codex_hook: Option<PathBuf>,

    /// The folder tools are started in, normally the workspace folder.
    pub cwd: Option<PathBuf>,
    /// The PATH used to find and run tools. `None` keeps the app's own.
    /// Desktop apps often start with a shorter PATH than the user's
    /// terminal, so the shell passes in the terminal's.
    pub path: Option<String>,
    /// Asks for `path` again when it's `None`. A thread can be opened while
    /// the machine is too busy to read the terminal's PATH, and stays open.
    pub find_path: Option<fn() -> Option<String>>,
    /// The thread's own temp folder, given to tools as `TMPDIR` so their
    /// scratch files go away when the thread is deleted. `None` keeps the
    /// system's.
    pub temp: Option<PathBuf>,
    /// Persistent per-thread storage for worker process ownership records.
    /// Host data, not scratch space; used to recover live process groups
    /// after a daemon restart.
    pub process_registry: Option<PathBuf>,
    /// Isolated Rust build output for task workspaces.
    pub cargo_target_dir: Option<PathBuf>,
    /// The thread's attachments folder, where bots whose model makes
    /// pictures or videos save them. `None` turns those bots off.
    pub media_dir: Option<PathBuf>,
    /// Canonical host-authorized folders for image input. Empty denies all local images.
    /// These must come from host storage configuration, never transcript text.
    pub attachment_roots: Vec<PathBuf>,
    /// Deck's command line (and shared phone on a Mac) for every agent and text API bot. None turns it off.
    pub deck: Option<DeckEnv>,
    /// Where the daemon's data lives, for bot jail storage and protected paths.
    pub data_dir: Option<PathBuf>,
    /// Observed public IP addresses of this host (e.g. from iroh).
    pub observed_addrs: Vec<std::net::IpAddr>,
    /// Optional host-supplied read-only linked sub-thread query hook.
    pub linked_threads: Option<Arc<dyn LinkedThreadReader>>,
    /// Skills this room's agents may look up themselves. `None` offers no skill tools.
    pub skills: Option<apex_core::deck_skills::AgentSkills>,
}

impl BuildContext {
    /// `path`, or what `find_path` answers now while it isn't known.
    pub fn current_path(&self) -> Option<String> {
        self.path.clone().or_else(|| self.find_path.and_then(|find| find()))
    }

    /// Discard idle workers for this room, and prevent an in-flight turn
    /// from putting a discarded worker back into the cache.
    pub fn retire_sessions(&self, bot: Option<&apex_core::ParticipantId>) {
        if let Some(room) = &self.process_registry { live_session::clear_room(room, bot); }
    }
}

/// Create the participant described by `config`. A bot reached through an
/// API is given tools to work in `context`'s folder; see `api_tools`.
pub fn build(config: ParticipantConfig, context: &BuildContext) -> Arc<dyn Participant> {
    match &config.backend {
        Backend::OpenAiCompatible { .. } => Arc::new(
            OpenAiCompatParticipant::new(config)
                .with_media_dir(context.media_dir.clone())
                .with_attachment_roots(context.attachment_roots.clone())
                .with_tools(context),
        ),
        _ => build_without_tools(config, context),
    }
}

/// `build`, except that a bot reached through an API gets no tools. For
/// turns that only write, such as summarizing the chat.
pub fn build_without_tools(config: ParticipantConfig, context: &BuildContext) -> Arc<dyn Participant> {
    match &config.backend {
        Backend::OpenAiCompatible { .. } => Arc::new(OpenAiCompatParticipant::new(config).with_media_dir(context.media_dir.clone()).with_attachment_roots(context.attachment_roots.clone())),
        Backend::Cli { .. } | Backend::Agent { .. } => {
            Arc::new(CliParticipant::new(config).with_context(context))
        }
        Backend::Scripted { .. } => Arc::new(ScriptedParticipant::from_config(config)),
    }
}

/// Whether `tool` can run in a talk-only chat room on this host.
pub fn chat_tool_ok(tool: AgentTool, path: Option<&str>) -> Result<(), String> {
    match tool {
        AgentTool::ClaudeCode => Ok(()),
        AgentTool::Codex | AgentTool::Gemini | AgentTool::Grok | AgentTool::Muse => {
            gateway_sandbox::isolation_available(path)
        }
    }
}

/// Whether `config` is allowed in a talk-only `RoomKind::Chat` room on this host.
pub fn chat_profile_ok(config: &ParticipantConfig, path: Option<&str>) -> Result<(), String> {
    if config.media.is_some() {
        return Err("Talk-only chat rooms do not support media-generating profiles.".into());
    }
    match &config.backend {
        Backend::OpenAiCompatible { .. } | Backend::Scripted { .. } => Ok(()),
        Backend::Agent { tool, .. } => chat_tool_ok(*tool, path),
        Backend::Cli { .. } => Err("Custom CLI commands cannot run in talk-only chat rooms because they have no verified tool-free mode.".into()),
    }
}

/// Whether an executable named `name` is present in `path` (or `PATH` when `None`).
pub(crate) fn has_executable_on_path(name: &str, path: Option<&str>) -> bool {
    let search = path
        .map(str::to_owned)
        .unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
    #[cfg(windows)]
    {
        executable::on_path(name, &search)
    }
    #[cfg(not(windows))]
    {
        std::env::split_paths(&search).any(|dir| {
            let Ok(metadata) = std::fs::metadata(dir.join(name)) else { return false; };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                metadata.is_file()
            }
        })
    }
}

/// Preflight the verified tool-free curator path, including its actual executable.
/// Gemini's normal `agy` route cannot provide this isolation.
pub fn curator_profile_ok(config: &ParticipantConfig, path: Option<&str>) -> Result<(), String> {
    if matches!(config.backend, Backend::Agent { tool: AgentTool::Gemini, .. }) {
        if !has_executable_on_path("gemini", path) {
            return Err("The tool-free Gemini CLI (`gemini`) is unavailable; `agy` cannot be used for this turn.".into());
        }
    }
    chat_profile_ok(config, path)
}

/// Single room-participant builder: `Work` rooms get full tools and workspace context;
/// `Chat` rooms are built with tools disabled, no `cwd`, no `media_dir`, no attachment roots, and `Access::Read`.
pub fn participant_for_room(
    kind: RoomKind,
    config: ParticipantConfig,
    context: &BuildContext,
) -> Arc<dyn Participant> {
    match kind {
        RoomKind::Work => build(config, context),
        RoomKind::Chat => tool_free(config, context, context.live_sessions, false),
    }
}

/// Whether `config` is a preferred primary `/compact` summarizer on this host.
/// Non-media text API and verified tool-free agent profiles are preferred ahead
/// of media profiles, custom CLIs, and `agy`-only Gemini on jailed Linux, while
/// all room participants remain available as fallbacks.
pub fn summarizer_preferred(config: &ParticipantConfig, path: Option<&str>, chat_room: bool) -> bool {
    if config.media.is_some() {
        return false;
    }
    if chat_room {
        return chat_profile_ok(config, path).is_ok();
    }
    #[cfg(unix)]
    if linux_jail::should_jail(Access::Read) {
        return curator_profile_ok(config, path).is_ok();
    }
    let _ = path;
    true
}

/// Ordered `/compact` execution routes for one participant. On a jailed Linux
/// host, subscription agents try the person's own login first (including strict
/// tool-free `agy` when standalone `gemini` isn't installed or fails), then fall
/// back to Deck's jailed login if one is saved for that provider. API profiles
/// always run tool-free without media generation.
pub fn summarizer_attempts(
    mut config: ParticipantConfig,
    context: &BuildContext,
    chat_room: bool,
) -> Vec<Arc<dyn Participant>> {
    config.access = Access::Read;
    match &config.backend {
        Backend::OpenAiCompatible { .. } => {
            config.media = None;
            vec![Arc::new(OpenAiCompatParticipant::new(config))]
        }
        Backend::Scripted { .. } => vec![Arc::new(ScriptedParticipant::from_config(config))],
        Backend::Agent { tool, .. } => {
            let tool = *tool;
            #[cfg(unix)]
            if linux_jail::should_jail(Access::Read) {
                let path = context.current_path();
                let path = path.as_deref();
                if chat_room {
                    return if curator_profile_ok(&config, path).is_ok() {
                        vec![tool_free(config, context, false, true)]
                    } else {
                        vec![participant_for_room(RoomKind::Chat, config, context)]
                    };
                }
                let mut attempts: Vec<Arc<dyn Participant>> = Vec::new();
                let mut text_config = config.clone();
                text_config.media = None;
                let has_agy = tool == AgentTool::Gemini && has_executable_on_path("agy", path);
                if curator_profile_ok(&text_config, path).is_ok() {
                    attempts.push(tool_free(text_config.clone(), context, false, true));
                    if has_agy {
                        attempts.push(tool_free_agy(text_config.clone(), context));
                    }
                } else if has_agy {
                    attempts.push(tool_free_agy(text_config.clone(), context));
                }
                let deck_login = context
                    .data_dir
                    .as_deref()
                    .is_some_and(|dir| linux_jail::home::has_deck_login(dir, tool));
                if attempts.is_empty() || deck_login {
                    attempts.push(build_without_tools(text_config, context));
                }
                return attempts;
            }
            let _ = tool;
            if chat_room {
                vec![participant_for_room(RoomKind::Chat, config, context)]
            } else {
                config.media = None;
                vec![build_without_tools(config, context)]
            }
        }
        Backend::Cli { .. } => {
            if chat_room {
                vec![participant_for_room(RoomKind::Chat, config, context)]
            } else {
                vec![build_without_tools(config, context)]
            }
        }
    }
}

/// The participant that writes a `/compact` summary. Where a read-only turn
/// would run in the Linux jail, which signs in only with Deck's own logins,
/// the summary instead runs tool-free with the person's own provider login,
/// as on a Mac. Everywhere else, and for profiles without a verified
/// tool-free mode (a custom command, Gemini without `gemini` or `agy`), it
/// keeps the previous build: talk-only for a chat room, the read-only build
/// without tools for a work room.
pub fn summarizer(config: ParticipantConfig, context: &BuildContext, chat_room: bool) -> Arc<dyn Participant> {
    summarizer_attempts(config, context, chat_room)
        .into_iter()
        .next()
        .expect("summarizer_attempts always yields at least one route")
}

/// Whether `summarizer` takes the own-login route on this host.
#[cfg(test)]
fn summarizer_uses_own_login(config: &ParticipantConfig, path: Option<&str>) -> bool {
    #[cfg(unix)]
    {
        if !linux_jail::should_jail(Access::Read) {
            return false;
        }
        if curator_profile_ok(config, path).is_ok() {
            return true;
        }
        config.media.is_none()
            && matches!(config.backend, Backend::Agent { tool: AgentTool::Gemini, .. })
            && has_executable_on_path("agy", path)
    }
    #[cfg(not(unix))]
    {
        let _ = (config, path);
        false
    }
}

fn tool_free_agy(mut config: ParticipantConfig, context: &BuildContext) -> Arc<dyn Participant> {
    config.access = Access::Read;
    config.media = None;
    let chat_context = BuildContext {
        live_sessions: false,
        watchdog_managed: false,
        codex_hook: None,
        cwd: None,
        path: context.path.clone(),
        find_path: context.find_path,
        temp: context.temp.clone(),
        process_registry: context.process_registry.clone(),
        cargo_target_dir: None,
        media_dir: None,
        attachment_roots: Vec::new(),
        deck: None,
        data_dir: context.data_dir.clone(),
        observed_addrs: context.observed_addrs.clone(),
        linked_threads: None,
        skills: None,
    };
    Arc::new(CliParticipant::new(config).with_context(&chat_context).with_own_login_agy())
}

fn tool_free(mut config: ParticipantConfig, context: &BuildContext, live_sessions: bool, own_login: bool) -> Arc<dyn Participant> {
    config.access = Access::Read;
    config.media = None;
    let chat_context = BuildContext {
        live_sessions,
        watchdog_managed: false,
        codex_hook: None,
        cwd: None,
        path: context.path.clone(),
        find_path: context.find_path,
        temp: context.temp.clone(),
        process_registry: context.process_registry.clone(),
        cargo_target_dir: None,
        media_dir: None,
        attachment_roots: Vec::new(),
        deck: None,
        data_dir: context.data_dir.clone(),
        observed_addrs: context.observed_addrs.clone(),
        linked_threads: if !own_login { context.linked_threads.clone() } else { None },
        skills: None,
    };
    match &config.backend {
        Backend::OpenAiCompatible { .. } => {
            let mut p = OpenAiCompatParticipant::new(config);
            if chat_context.linked_threads.is_some() {
                p = p.with_linked_threads_only(&chat_context);
            }
            Arc::new(p)
        }
        Backend::Cli { .. } | Backend::Agent { .. } => Arc::new(
            if own_login {
                CliParticipant::new(config).with_context(&chat_context).with_own_login()
            } else {
                CliParticipant::new(config).with_context(&chat_context).with_tools_disabled()
            },
        ),
        Backend::Scripted { .. } => Arc::new(ScriptedParticipant::from_config(config)),
    }
}

fn gateway_codex_home(context: &BuildContext) -> Option<std::path::PathBuf> {
    context.data_dir.as_ref().map(|d|d.join("codex")).filter(|p|p.join("auth.json").is_file())
}

fn gateway_plan_slot(context: &BuildContext, model: Option<&str>) -> String {
    format!("gateway:{}", serde_json::json!([context.data_dir, model]))
}

pub fn remember_gateway_plan_usage(plan: &PlanUsage, model: Option<&str>, context: &BuildContext) {
    plan_cache::remember_for(plan, &gateway_plan_slot(context, model));
}

/// Read the same account used by gateway completions, in a separate cache.
pub async fn gateway_plan_usage(tool: AgentTool, model: Option<&str>, context: &BuildContext) -> Option<PlanUsage> {
    let slot = gateway_plan_slot(context, model);
    if tool == AgentTool::Muse { return plan_cache::last_for(tool, &slot); }
    let read = || async {
        match tool {
            AgentTool::ClaudeCode => claude_usage::read_plan().await,
            AgentTool::Codex => {
                let home = gateway_codex_home(context);
                let result = match start_codex_server_with_home(context, home.as_deref()) {
                    Ok(child) => codex_server::read_plan(child).await,
                    Err(why) => Err(why),
                };
                result.map_err(|why|plan_cache::Failure::new(why, plan_cache::Failure::SHORT))
            },
            AgentTool::Grok => grok_usage::read_plan().await,
            AgentTool::Gemini => gemini_usage::read_plan(context.current_path().as_deref(), model).await,
            AgentTool::Muse => unreachable!(),
        }
    };
    plan_cache::get_within(tool, Some(&slot), plan_cache::AFTER_TURN, read).await.ok().flatten()
}

/// Whether `tool` tracks separate plan quotas per model rather than one
/// account-wide plan. Today only Gemini (Antigravity quota groups) varies by
/// model; account-wide providers share one read and one cache slot.
pub fn plan_usage_is_per_model(tool: AgentTool) -> bool {
    matches!(tool, AgentTool::Gemini)
}

pub(crate) fn plan_cache_model(tool: AgentTool, model: Option<&str>) -> Option<&str> {
    plan_usage_is_per_model(tool).then_some(model).flatten()
}

/// Read how much of a provider account's plan is used, without asking a
/// model anything. Codex is asked through its app server. Claude, Grok and
/// Gemini are read from the endpoints behind each CLI's usage screen, with
/// the login that CLI saved. Every chat shares one answer per provider, so
/// opening several at once reads only once, and a failed read is logged
/// once and not retried until its wait is over.
///
/// `model` is the model the bot is set to. For providers with per-model quota
/// groups (`plan_usage_is_per_model`, currently Gemini / Antigravity's Argon),
/// each model keeps its own cached answer; account-wide providers share the
/// unnamed provider slot with turn reports and `use_plan_reset`.
pub async fn plan_usage(tool: AgentTool, model: Option<&str>, context: &BuildContext) -> Option<PlanUsage> {
    plan_usage_within(tool, model, context, None).await
}

/// `plan_usage` right after a turn, when an older answer no longer holds.
pub async fn plan_usage_after_turn(tool: AgentTool, model: Option<&str>, context: &BuildContext) -> Option<PlanUsage> {
    plan_usage_within(tool, model, context, Some(plan_cache::AFTER_TURN)).await
}

/// How long until a plan read that failed may be tried again. `None` when the
/// last read worked. Nothing retries by itself: a caller that wants the real
/// figure has to ask again after this.
pub fn plan_usage_retry_in(tool: AgentTool, model: Option<&str>) -> Option<std::time::Duration> {
    plan_cache::retry_in(tool, plan_cache_model(tool, model))
}

async fn plan_usage_within(tool: AgentTool, model: Option<&str>, context: &BuildContext, fresh: Option<std::time::Duration>) -> Option<PlanUsage> {
    let name = match tool {
        AgentTool::ClaudeCode => "Claude",
        AgentTool::Codex => "Codex",
        AgentTool::Grok => "Grok",
        AgentTool::Gemini => "Gemini",
        // Muse reports its plan only during a turn (`usage/changed`), and
        // `muse_server` keeps the latest. Until the first turn there is none.
        AgentTool::Muse => return plan_cache::last(tool),
    };
    let read = || noting_credits(tool, async {
        match tool {
            AgentTool::ClaudeCode => claude_usage::read_plan().await,
            AgentTool::Codex => read_codex_plan(context).await.map_err(|why| plan_cache::Failure::new(why, plan_cache::Failure::SHORT)),
            AgentTool::Grok => grok_usage::read_plan().await,
            AgentTool::Gemini => gemini_usage::read_plan(context.current_path().as_deref(), model).await,
            AgentTool::Muse => unreachable!("answered from the last turn above"),
        }
    });
    let cache_model = plan_cache_model(tool, model);
    let account = match tool {
        AgentTool::ClaudeCode | AgentTool::Codex => reset_account(tool).await,
        _ => None,
    };
    // The last answer is another account's after a change of login.
    let changed = account.as_deref().is_some_and(|account| plan_cache::login_changed(tool, account));
    let answer = match fresh.or(changed.then_some(std::time::Duration::ZERO)) {
        Some(fresh) => plan_cache::get_within(tool, cache_model, fresh, read).await,
        None => plan_cache::get(tool, cache_model, read).await,
    };
    answer
        .map_err(|failure| {
            let wait = failure.wait.as_secs();
            eprintln!("[apex-deck] could not read {name} plan limits: {}; trying again in {wait}s", failure.why)
        })
        .ok()
        .flatten()
        .map(|plan| match &account {
            Some(account) => plan_cache::only_own_credits(tool, account, plan),
            None => plan,
        })
}

pub use codex_server::ResetOutcome;

/// Why a usage reset could not be asked for or answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetFailure {
    pub why: String,
    /// The provider turned the request away for coming too soon, so the next
    /// try should wait.
    pub limited: bool,
    /// Nothing can have been spent: the request was turned away or never sent.
    pub unspent: bool,
}

impl ResetFailure {
    pub(crate) fn limited(why: impl Into<String>) -> Self {
        Self { limited: true, ..Self::unspent(why) }
    }

    pub(crate) fn unspent(why: impl Into<String>) -> Self {
        Self { why: why.into(), limited: false, unspent: true }
    }

    pub(crate) fn other_account() -> Self {
        Self::unspent("another account is signed in now.")
    }

    pub(crate) fn unknown_account() -> Self {
        Self::unspent("Deck can't tell which account it belongs to. Nothing was used. Try again in a minute.")
    }
}

impl From<String> for ResetFailure {
    fn from(why: String) -> Self {
        Self { why, limited: false, unspent: false }
    }
}

impl From<&str> for ResetFailure {
    fn from(why: &str) -> Self {
        why.to_string().into()
    }
}

impl From<ResetFailure> for String {
    fn from(failure: ResetFailure) -> Self {
        failure.why
    }
}

/// What `read` gives, and who it was for: `None` when the login changed
/// meanwhile, since the answer could then be either account's.
async fn attributed<T, E, A: std::future::Future<Output = Option<String>>>(account: impl Fn() -> A, read: impl std::future::Future<Output = Result<T, E>>) -> Result<(T, Option<String>), E> {
    let before = account().await;
    let answer = read.await?;
    let after = account().await;
    Ok((answer, before.filter(|before| after.as_ref() == Some(before))))
}

/// Read `tool`'s plan, keeping its reset credits with the account they are for.
async fn noting_credits<E>(tool: AgentTool, read: impl std::future::Future<Output = Result<PlanUsage, E>>) -> Result<PlanUsage, E> {
    let (mut plan, account) = attributed(|| reset_account(tool), read).await?;
    if let Some(credits) = &mut plan.reset_credits {
        // Codex's own server already said whose these are.
        credits.account.get_or_insert_with(|| account_mark(tool, account.as_deref()));
        if let Some(account) = account {
            plan_cache::note_credits(tool, &account, credits.clone());
        }
    }
    Ok(plan)
}

/// Stands in for `account` outside this machine, so its real id never leaves.
/// An account that couldn't be told has a mark of its own, which no signed-in
/// account shares.
fn account_mark(tool: AgentTool, account: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let named = match account {
        Some(account) => format!("{tool:?} is {account}"),
        None => format!("{tool:?} unknown"),
    };
    Sha256::digest(named).iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

/// Refuse a reset shown with the mark `shown` unless that is who is signed in
/// (`signed_in`), or when either can't be told. An app sends an empty mark for
/// a reset that came without one. An older app sends none, and is taken at its word.
fn shown_for(tool: AgentTool, shown: Option<&str>, signed_in: Option<&str>) -> Result<(), ResetFailure> {
    let Some(shown) = shown else { return Ok(()) };
    if signed_in.is_none() || shown.is_empty() || shown == account_mark(tool, None) {
        return Err(ResetFailure::unknown_account());
    }
    if shown != account_mark(tool, signed_in) {
        return Err(ResetFailure::other_account());
    }
    Ok(())
}

/// `plan` without the resets of any account but the one signed in to `tool` now.
async fn for_signed_in(tool: AgentTool, plan: PlanUsage) -> PlanUsage {
    if plan.reset_credits.is_none() {
        return plan;
    }
    match reset_account(tool).await {
        Some(account) => plan_cache::only_own_credits(tool, &account, plan),
        None => plan,
    }
}

/// `account`'s reset credits from the last plan read for it, without reading,
/// and how long ago that was.
pub fn known_reset_credits(tool: AgentTool, account: &str) -> Option<(std::time::Duration, apex_core::ResetCredits)> {
    plan_cache::credits_of(tool, account).map(|(at, credits)| (at.elapsed(), credits))
}

/// `account`'s reset credits read now, past the shared cache. `None` when they
/// could not be read, or another account is signed in, which says nothing
/// about whether a credit is still there.
pub async fn fresh_reset_credits(tool: AgentTool, account: &str, context: &BuildContext) -> Option<apex_core::ResetCredits> {
    let started = std::time::Instant::now();
    plan_usage_within(tool, None, context, Some(std::time::Duration::ZERO)).await?;
    // An answer from before is only the last one known.
    plan_cache::credits_of(tool, account).filter(|(at, _)| *at >= started).map(|(_, credits)| credits)
}

/// What tells one signed-in account from another, so one's credits are never
/// taken for the other's. Claude's credit ids can even be the same for both.
/// `None` when the login can't be read, so nothing can be said about whose credits these are.
pub async fn reset_account(tool: AgentTool) -> Option<String> {
    match tool {
        AgentTool::ClaudeCode => claude_usage::organization().await,
        AgentTool::Codex => catalog::codex_account().await,
        _ => Some(String::new()),
    }
}

/// Use one of a provider's usage resets: `credit`, or the next one when
/// `None`. Codex and Claude offer them. `key` names the person's attempt; asking
/// again with the same key after a failure can't spend a second credit, and
/// a fresh one is made when it is `None`. Gives what happened and, when the
/// plan could be read after, where it stands now, which is also what the
/// next `plan_usage` gives, and last whose reset it was, unless the login
/// changed so that it can't be said. With `account`, nothing is sent unless
/// that is who is signed in. `shown` is the mark the credit was shown with
/// (`ResetCredits::account`), and nothing is sent for another account's.
pub async fn use_plan_reset(tool: AgentTool, credit: Option<&str>, key: Option<&str>, account: Option<&str>, shown: Option<&str>, context: &BuildContext) -> Result<(ResetOutcome, Option<PlanUsage>, Option<String>), ResetFailure> {
    let key = key.map_or_else(attempt_key, str::to_string);
    let signed_in = reset_account(tool).await;
    if account.is_some() && signed_in.as_deref() != account {
        return Err(ResetFailure::other_account());
    }
    if tool != AgentTool::Codex {
        // Codex's server checks this itself, for the login it really uses.
        shown_for(tool, shown, signed_in.as_deref())?;
    }
    let (outcome, mut plan) = match tool {
        AgentTool::Codex => {
            let server = start_codex_server(context).map_err(ResetFailure::unspent)?;
            codex_server::consume_reset(server, credit, &key, account, shown).await.map_err(|failure| {
                let limited = failure.why.contains("429") || failure.why.to_lowercase().contains("too many requests");
                if limited { ResetFailure::limited(failure.why) } else { failure }
            })?
        }
        AgentTool::ClaudeCode => {
            // Claude needs a grant named; without one, use the one it lists first.
            let listed = match plan_cache::last(tool) {
                Some(last) => for_signed_in(tool, last).await.reset_credits,
                None => None,
            };
            let grant = credit
                .map(str::to_string)
                .or_else(|| listed?.credits.first().map(|c| c.id.clone()))
                .ok_or_else(|| ResetFailure::unspent("Claude has no usage reset to use"))?;
            let outcome = claude_usage::consume_reset(&grant, &key, signed_in.as_deref()).await?;
            let plan = if outcome == ResetOutcome::NothingToReset { None } else { claude_usage::read_plan().await.ok() };
            (outcome, plan)
        }
        _ => return Err(ResetFailure::unspent("only Codex and Claude offer usage resets")),
    };
    if outcome == ResetOutcome::Reset {
        // The windows started over even if reading them after failed: try
        // once more, then fall back to the last plan with its windows emptied.
        if plan.is_none() {
            plan = match tool {
                AgentTool::Codex => read_codex_plan(context).await.ok(),
                _ => claude_usage::read_plan().await.ok(),
            };
        }
    }
    let same_login = reset_account(tool).await == signed_in;
    if let Some(credits) = plan.as_mut().and_then(|plan| plan.reset_credits.as_mut()) {
        credits.account.get_or_insert_with(|| account_mark(tool, signed_in.as_deref().filter(|_| same_login)));
    }
    // Claude's request names its account. Codex's goes to whoever is signed in.
    let whose = signed_in.filter(|_| same_login || tool == AgentTool::ClaudeCode);
    if let Some(account) = &whose {
        match plan.as_ref().and_then(|plan| plan.reset_credits.clone()) {
            Some(credits) if same_login => plan_cache::note_credits(tool, account, credits),
            _ if outcome == ResetOutcome::Reset => plan_cache::credit_spent(tool, account, credit),
            _ => {}
        }
    }
    if outcome == ResetOutcome::Reset {
        if plan.is_none() {
            plan = plan_cache::last(tool).map(|mut last| {
                last.windows.iter_mut().for_each(|w| w.used_percent = 0);
                last.reset_credits = None;
                last
            });
        }
        if let Some(plan) = plan.as_mut().filter(|plan| plan.reset_credits.is_none()) {
            // The credit just used is gone. When the provider picked it,
            // which one is unknown, so only the count stays.
            plan.reset_credits = plan_cache::last(tool).and_then(|last| last.reset_credits).map(|mut known| {
                known.available = known.available.saturating_sub(1);
                match credit {
                    Some(used) => known.credits.retain(|c| c.id != used),
                    None => known.credits.clear(),
                }
                known
            });
        }
    }
    if let Some(shown) = plan.take() {
        let shown = for_signed_in(tool, shown).await;
        plan_cache::remember(&shown);
        plan = Some(shown);
    }
    Ok((outcome, plan, whose))
}

/// A fresh UUID-shaped key for one reset attempt.
fn attempt_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = [0u8; 16];
    for half in bytes.chunks_mut(8) {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        half.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

async fn read_codex_plan(context: &BuildContext) -> Result<PlanUsage, String> {
    codex_server::read_plan(start_codex_server(context)?).await
}

/// `codex app-server` with all three standard streams piped.
fn start_codex_server(context: &BuildContext) -> Result<owned_process::OwnedChild, String> {
    start_codex_server_with_home(context, None)
}

fn start_codex_server_with_home(context: &BuildContext, home: Option<&std::path::Path>) -> Result<owned_process::OwnedChild, String> {
    let path = context.current_path();
    let mut command = tokio::process::Command::new(executable::program("codex", path.as_deref()));
    command.args(codex_server::ARGS).env("NO_COLOR", "1").env("TERM", "dumb");
    if let Some(home) = home { command.env("CODEX_HOME", home); }
    if let Some(path) = path {
        command.env("PATH", path);
    }
    if let Some(cwd) = context.cwd.as_ref().filter(|dir| dir.is_dir()) {
        command.current_dir(cwd);
    }
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    owned_process::Registry::new(context.process_registry.clone()).spawn(&mut command)
        .map_err(|e| format!("could not start codex: {e}"))
}

/// Verify and stop worker groups persisted by an earlier host process.
/// Ambiguous or reused PIDs are left untouched and reported for manual
/// cleanup; callers should keep the room's editor/write lease held on error.
pub fn recover_owned_processes(directory: &std::path::Path) -> Result<(), String> {
    owned_process::recover(directory)
}

/// Splits a byte stream into text without cutting a multi-byte character in
/// half when it straddles two chunks.
#[derive(Default)]
pub(crate) struct Utf8Chunks {
    pending: Vec<u8>,
}

impl Utf8Chunks {
    /// Add bytes and return the text that is now complete.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let valid = match std::str::from_utf8(&self.pending) {
            Ok(_) => self.pending.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            // Invalid bytes that more input cannot fix: decode lossily.
            Err(_) => {
                let text = String::from_utf8_lossy(&self.pending).into_owned();
                self.pending.clear();
                return text;
            }
        };
        let rest = self.pending.split_off(valid);
        String::from_utf8(std::mem::replace(&mut self.pending, rest))
            .expect("prefix was checked to be valid UTF-8")
    }

    /// Whatever is left when the stream ends.
    pub(crate) fn finish(&mut self) -> String {
        let text = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        text
    }
}

pub use codex_server::list_servers as codex_tool_servers;
pub use codex_server::list_servers_passive as codex_passive_tool_servers;
pub use claude_session::list_servers as claude_tool_servers;
pub use claude_session::list_servers_passive as claude_passive_tool_servers;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_shown_for_one_account_is_refused_on_another() {
        let tool = AgentTool::ClaudeCode;
        let shown = account_mark(tool, Some("first"));
        assert_eq!(shown_for(tool, Some(&shown), Some("first")), Ok(()));
        assert_eq!(shown_for(tool, Some(&shown), Some("second")), Err(ResetFailure::other_account()));
        assert_eq!(shown_for(tool, Some(&shown), None), Err(ResetFailure::unknown_account()), "a login that can't be read is no proof");
        // Credits read while the login changed fit nobody, even when it can't be told again.
        for signed_in in [Some("second"), None] {
            assert_eq!(shown_for(tool, Some(&account_mark(tool, None)), signed_in), Err(ResetFailure::unknown_account()));
            assert_eq!(shown_for(tool, Some(""), signed_in), Err(ResetFailure::unknown_account()), "a list that came without a mark");
        }
        assert_eq!(shown_for(tool, None, Some("second")), Ok(()), "an older app sends no mark");
        assert_eq!(shown, "05b6dd53df7c343a", "a mark means the same after an update");
        assert!(!shown.contains("first"), "the account's own id is never shown");
        assert_ne!(shown, account_mark(AgentTool::Codex, Some("first")));
    }

    #[tokio::test]
    async fn another_accounts_reset_stops_before_the_provider_is_asked() {
        // Grok offers no resets, so nothing here could spend one.
        let context = BuildContext::default();
        let refused = use_plan_reset(AgentTool::Grok, Some("c1"), None, None, Some("another"), &context).await.unwrap_err();
        assert_eq!(refused, ResetFailure::other_account());
        let mine = account_mark(AgentTool::Grok, reset_account(AgentTool::Grok).await.as_deref());
        let asked = use_plan_reset(AgentTool::Grok, Some("c1"), None, None, Some(&mine), &context).await.unwrap_err();
        assert!(asked.why.contains("only Codex and Claude"), "{}", asked.why);
    }

    #[tokio::test]
    async fn an_answer_read_while_the_login_changed_belongs_to_nobody() {
        for (after, whose) in [("first", Some("first")), ("second", None)] {
            let signed_in = std::cell::RefCell::new("first");
            let read = async {
                *signed_in.borrow_mut() = after;
                Ok::<_, ()>(7)
            };
            let got = super::attributed(|| std::future::ready(Some(signed_in.borrow().to_string())), read).await;
            assert_eq!(got, Ok((7, whose.map(str::to_string))));
        }
    }

    #[test]
    fn a_character_split_across_chunks_is_held_until_complete() {
        let bytes = "né".as_bytes(); // 'é' is two bytes
        let mut chunks = Utf8Chunks::default();
        assert_eq!(chunks.push(&bytes[..2]), "n");
        assert_eq!(chunks.push(&bytes[2..]), "é");
        assert_eq!(chunks.finish(), "");
    }

    #[test]
    fn invalid_bytes_are_replaced_instead_of_stalling_the_stream() {
        let mut chunks = Utf8Chunks::default();
        assert_eq!(chunks.push(&[b'a', 0xff, b'b']), "a\u{fffd}b");
    }
}

#[cfg(all(test, unix))]
mod curator_preflight_tests {
    use super::*;
    #[test]
    fn gemini_curator_requires_the_isolated_cli_not_agy() {
        let root = std::env::temp_dir().join(format!("curate-cli-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("agy"), "").unwrap();
        let mut config = ScriptedParticipant::new("forge", &["ok"]).config().clone();
        config.backend = Backend::Agent { tool: AgentTool::Gemini, model: None };
        let path = root.to_str().unwrap();
        let error = curator_profile_ok(&config, Some(path)).unwrap_err();
        assert!(error.contains("gemini"));
        std::fs::write(root.join("gemini"), "").unwrap();
        assert!(curator_profile_ok(&config, Some(path)).is_err(), "a non-executable file is not a CLI");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.join("gemini"), std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(curator_profile_ok(&config, Some(path)), chat_profile_ok(&config, Some(path)));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(all(test, unix))]
mod summarizer_route_tests {
    use super::*;
    #[test]
    fn only_a_jailed_host_moves_compact_to_the_own_login() {
        use std::os::unix::fs::PermissionsExt;
        if linux_jail::reran_alone() { return; }
        let root = std::env::temp_dir().join(format!("summarizer-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let empty = root.join("empty");
        let agy_dir = root.join("agy-only");
        let both_dir = root.join("both");
        let data = root.join("data");
        for d in [&empty, &agy_dir, &both_dir, &data] { std::fs::create_dir_all(d).unwrap(); }
        let make_exec = |p: std::path::PathBuf| {
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        make_exec(agy_dir.join("agy"));
        make_exec(both_dir.join("agy"));
        make_exec(both_dir.join("gemini"));

        let empty_path = empty.to_str().unwrap();
        let agy_path = agy_dir.to_str().unwrap();
        let profile = |backend: serde_json::Value| -> ParticipantConfig {
            serde_json::from_value(serde_json::json!({"id":"s","display_name":"S","backend":backend,"access":"read"})).unwrap()
        };
        let claude = profile(serde_json::json!({"kind":"agent","tool":"claude_code"}));
        let codex = profile(serde_json::json!({"kind":"agent","tool":"codex"}));
        let gemini = profile(serde_json::json!({"kind":"agent","tool":"gemini"}));
        let api = profile(serde_json::json!({"kind":"open_ai_compatible","base_url":"https://api.example/v1","model":"gpt-5"}));
        let mut media = api.clone();
        media.media = Some(apex_core::MediaSettings::default());
        let custom_cli = profile(serde_json::json!({"kind":"cli","program":"my-cli","args":[]}));

        // A Mac, Windows or unjailed Linux host keeps the previous build,
        // whose own CLI login renews itself.
        linux_jail::set_forced_for_test(false);
        if !linux_jail::should_jail(Access::Read) {
            assert!(!summarizer_uses_own_login(&claude, Some(empty_path)));
            assert!(!summarizer_uses_own_login(&codex, None));
            assert!(summarizer_preferred(&api, Some(empty_path), false));
            assert!(summarizer_preferred(&gemini, Some(agy_path), false));
            assert!(!summarizer_preferred(&media, Some(empty_path), false));
        }

        // Where the jail applies, the summary uses the person's own login.
        linux_jail::set_forced_for_test(true);
        assert!(summarizer_uses_own_login(&claude, Some(empty_path)));
        assert!(summarizer_uses_own_login(&api, Some(empty_path)));
        assert!(summarizer_preferred(&claude, Some(empty_path), false));
        assert!(summarizer_preferred(&api, Some(empty_path), false));
        assert!(!summarizer_preferred(&media, Some(empty_path), false));
        assert!(!summarizer_preferred(&custom_cli, Some(empty_path), false));
        if gateway_sandbox::isolation_available(None).is_ok() {
            assert!(summarizer_uses_own_login(&codex, None));
        }
        // Gemini with neither `gemini` nor `agy` stays on the jailed build.
        assert!(!summarizer_uses_own_login(&gemini, Some(empty_path)), "no gemini or agy");
        // Gemini with `agy` only takes the strict tool-free own-login route,
        // while staying behind verified curator profiles in multi-agent rooms.
        assert!(summarizer_uses_own_login(&gemini, Some(agy_path)), "agy-only Gemini");
        assert!(!summarizer_preferred(&gemini, Some(agy_path), false));
        assert!(!summarizer_uses_own_login(&media, Some(empty_path)), "media profile");

        // `summarizer_attempts` adds Deck's jailed login as a fallback only
        // when Deck has a saved login for that provider.
        let ctx_no_deck = BuildContext { path: Some(agy_path.into()), data_dir: Some(data.clone()), ..Default::default() };
        assert_eq!(summarizer_attempts(claude.clone(), &ctx_no_deck, false).len(), 1);
        assert_eq!(summarizer_attempts(gemini.clone(), &ctx_no_deck, false).len(), 1);
        assert_eq!(summarizer_attempts(api.clone(), &ctx_no_deck, false).len(), 1);
        // With both `gemini` and `agy` (and `bwrap` on PATH), `gemini` tries first and `agy` is the fallback.
        if let Some(bwrap) = gateway_sandbox::find_bwrap(None) {
            let with_bwrap = std::env::join_paths([both_dir.as_path(), bwrap.parent().unwrap()])
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let ctx_both = BuildContext { path: Some(with_bwrap), data_dir: Some(data.clone()), ..Default::default() };
            assert_eq!(summarizer_attempts(gemini.clone(), &ctx_both, false).len(), 2);
        }
        // Saving Deck's Claude login enables the jailed fallback attempt.
        let deck_claude = linux_jail::home::login_home(&data, "claude").join(".claude/.credentials.json");
        std::fs::create_dir_all(deck_claude.parent().unwrap()).unwrap();
        std::fs::write(&deck_claude, "{}").unwrap();
        assert_eq!(summarizer_attempts(claude.clone(), &ctx_no_deck, false).len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod gateway_telemetry_tests {
    use super::*;
    #[test]
    fn codex_usage_selects_the_dedicated_gateway_login() {
        let data = std::env::temp_dir().join(format!("gateway-usage-home-{}", std::process::id()));
        std::fs::create_dir_all(data.join("codex")).unwrap();
        let context = BuildContext {data_dir:Some(data.clone()), ..Default::default()};
        assert_eq!(gateway_codex_home(&context), None);
        std::fs::write(data.join("codex/auth.json"), "{}").unwrap();
        assert_eq!(gateway_codex_home(&context), Some(data.join("codex")));
        std::fs::remove_dir_all(data).unwrap();
    }
}
