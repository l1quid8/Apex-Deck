//! Apex Deck's catch-all approval for Codex MCP calls, and for trades placed
//! with a command.
//!
//! Codex has no wildcard approval rule for MCP servers. So when Deck starts
//! Codex it adds a `PreToolUse` hook that matches every MCP tool and every
//! command and runs Deck's own executable with `--codex-hook`. That helper
//! hands the call to the running turn over a private socket and prints the
//! answer: reads go through, risky tools get an approval card, and so does
//! a command that may trade.
//!
//! Grok at Full uses the same helper for trades alone, through a plugin
//! folder that only its own launch loads (`GROK`). Claude Code uses it to
//! notice a command that may trade, and then asks Deck itself (`CLAUDE`).
//!
//! Codex runs the tool anyway if a hook fails or runs out of time, so the
//! helper answers "deny" on every error and before Codex's time limit.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use apex_core::{Approver, Decision, Progress, ProgressSink, ProposedAction};


/// The argument that makes Deck's executable act as the hook helper.
pub const HOOK_ARG: &str = "--codex-hook";
/// Where the helper finds the turn's socket.
pub(crate) const SOCKET_ENV: &str = "APEX_DECK_CODEX_HOOK";
/// Codex waits no longer than this for a hook.
pub(crate) const HOOK_TIMEOUT_SECS: u64 = 600;
/// The helper gives up first, so that its "deny" is what Codex sees.
const HELPER_DEADLINE: Duration = Duration::from_secs(HOOK_TIMEOUT_SECS - 30);

/// After `HOOK_ARG`, in place of a token: called by Grok, before a tool.
pub(crate) const GROK: &str = "grok";
/// Called by Grok before the prompt, so that Deck knows its hook is loaded.
pub(crate) const GROK_START: &str = "grok-start";
/// Called by Claude Code, before a command. It answers without Deck.
pub(crate) const CLAUDE: &str = "claude";
/// Where a jailed agent finds the helper.
#[cfg(unix)]
pub(crate) const JAILED_HELPER: &str = crate::linux_jail::INIT_PATH;
#[cfg(not(unix))]
pub(crate) const JAILED_HELPER: &str = "";

/// The command Codex runs before each MCP call. Codex runs it through a
/// shell, so the path is quoted for one.
pub fn hook_command(helper: &Path) -> String {
    hook_command_with_token(helper, None)
}

/// The command Codex runs before each MCP call, optionally passing a per-launch token.
pub fn hook_command_with_token(helper: &Path, token: Option<&str>) -> String {
    let base = format!("'{}' {HOOK_ARG}", helper.to_string_lossy().replace('\'', r"'\''"));
    if let Some(token) = token {
        format!("{base} '{token}'")
    } else {
        base
    }
}

/// What the helper tells Codex.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Allow,
    Deny(String),
}

/// The helper process: read Codex's hook input, ask the turn that started
/// Codex, print the answer. Every failure blocks the call.
pub fn codex_hook_main() -> i32 {
    use std::io::Write;
    let token = std::env::args().nth(2);
    let socket = std::env::var_os(SOCKET_ENV).map(PathBuf::from);
    let input = std::io::stdin().lock();
    let printed = match token.as_deref() {
        Some(CLAUDE) => check_claude(input),
        Some(GROK) => respond_to_grok(input, socket.as_deref(), HELPER_DEADLINE),
        Some(GROK_START) => greet(socket.as_deref()),
        token => respond(input, socket.as_deref(), token, HELPER_DEADLINE),
    };
    let mut out = std::io::stdout();
    let _ = out.write_all(printed.as_bytes());
    let _ = out.flush();
    0
}

/// What to print for one hook call. Allowing prints nothing, which leaves
/// the call to Codex's own checks; anything else blocks it.
pub(crate) fn respond(input: impl Read, socket: Option<&Path>, token: Option<&str>, deadline: Duration) -> String {
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ask_deck(input, socket, token, deadline)));
    let verdict = match asked {
        Ok(Ok(verdict)) => verdict,
        Ok(Err(why)) => Verdict::Deny(format!("Apex Deck couldn't check this tool call ({why}), so it was blocked.")),
        Err(_) => Verdict::Deny("Apex Deck's approval helper failed, so this tool call was blocked.".into()),
    };
    match verdict {
        Verdict::Allow => String::new(),
        Verdict::Deny(reason) => json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason
        }}).to_string(),
    }
}

/// Claude's `PreToolUse` hook for commands, for its settings.
pub(crate) fn claude_check(helper: &Path) -> Value {
    json!({"PreToolUse": [{"matcher": crate::events::CLAUDE_COMMANDS.join("|"), "hooks": [{
        "type": "command", "command": hook_command_with_token(helper, Some(CLAUDE)), "timeout": 30
    }]}]})
}

/// Has Claude ask about a command that may trade, or that can't be read.
/// Its question then reaches the turn like any other.
fn check_claude(input: impl Read) -> String {
    let free = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let call = first_value(input)?;
        let cwd = call["cwd"].as_str().map(PathBuf::from);
        Some(!crate::trade_commands::trades(call["tool_input"]["command"].as_str()?, cwd.as_deref()))
    }));
    if matches!(free, Ok(Some(true))) {
        return String::new();
    }
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": "This may place a trade."
    }}).to_string()
}

/// One JSON object, without waiting for the end of the input.
fn first_value(input: impl Read) -> Option<Value> {
    serde_json::Deserializer::from_reader(input).into_iter::<Value>().next()?.ok().filter(Value::is_object)
}

/// Grok's call in the shape Codex gives its own: `mcp__server__tool`, or
/// `Bash` for a command. `None` for a tool Deck doesn't look at.
fn from_grok(call: &Value) -> Option<Value> {
    let input = &call["toolInput"];
    let name = call["toolName"].as_str()?;
    let (name, input) = if let Some((_, _)) = name.split_once("__") {
        // Called through `use_tool`, the inputs come wrapped.
        let input = if input["tool_name"].is_string() && input["tool_input"].is_object() { &input["tool_input"] } else { input };
        (format!("mcp__{name}"), input)
    } else if name == "use_tool" {
        (format!("mcp__{}", input["tool_name"].as_str()?), &input["tool_input"])
    } else if input["command"].is_string() {
        ("Bash".to_string(), input)
    } else {
        return None;
    };
    Some(json!({"tool_name": name, "tool_input": input, "tool_use_id": call["toolUseId"], "cwd": call["cwd"]}))
}

/// `respond` in the words Grok reads. Its hook is set to block the call when
/// there is no clear answer, so allowing is said out loud.
fn respond_to_grok(input: impl Read, socket: Option<&Path>, deadline: Duration) -> String {
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let call = first_value(input).ok_or("unreadable hook input")?;
        if call["toolInputTruncated"] == true {
            return Err("its inputs were cut short".to_string());
        }
        match from_grok(&call) {
            Some(call) => ask_turn(&hook_request(call)?, socket, None, deadline),
            None => Ok(Verdict::Allow),
        }
    }));
    let reason = match asked {
        Ok(Ok(Verdict::Allow)) => return json!({"decision": "allow"}).to_string(),
        Ok(Ok(Verdict::Deny(reason))) => reason,
        Ok(Err(why)) => format!("Apex Deck couldn't check this tool call ({why}), so it was blocked."),
        Err(_) => "Apex Deck's approval helper failed, so this tool call was blocked.".into(),
    };
    json!({"decision": "deny", "reason": reason}).to_string()
}

fn greet(socket: Option<&Path>) -> String {
    match ask_turn(&json!({"hello": true}), socket, None, Duration::from_secs(20)) {
        Ok(Verdict::Allow) => String::new(),
        _ => json!({"decision": "block", "reason": "Apex Deck stopped listening for approvals, so nothing was started."}).to_string(),
    }
}

/// This signed executable also has daemon authority. Its hook mode must never
/// become an arbitrary JSON-RPC relay to an environment-selected Unix socket.
fn hook_request(input: Value)->Result<Value,String> {
    let name=input["tool_name"].as_str().filter(|name|(name.starts_with("mcp__") && name.len()<=1024) || *name==COMMAND).ok_or("invalid hook tool name")?;
    let arguments=input.get("tool_input").filter(|value|value.is_object()).ok_or("invalid hook tool input")?;
    let mut request=json!({"tool_name":name,"tool_input":arguments});
    for key in ["tool_use_id","cwd"] {
        if let Some(text)=input[key].as_str().filter(|text|text.len()<=4096) {request[key]=json!(text);}
    }
    Ok(request)
}

fn ask_deck(input: impl Read, socket: Option<&Path>, token: Option<&str>, deadline: Duration) -> Result<Verdict, String> {
    let call = first_value(input).ok_or("unreadable hook input")?;
    ask_turn(&hook_request(call)?, socket, token, deadline)
}

#[cfg(unix)]
fn ask_turn(call: &Value, socket: Option<&Path>, token: Option<&str>, deadline: Duration) -> Result<Verdict, String> {
    use std::io::{BufRead, BufReader, Write};
    let mut line = String::new();
    if let Some(token) = token {
        use std::net::{Ipv4Addr, TcpStream};
        let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, crate::linux_jail::HOOK_PORT).into(), Duration::from_secs(5))
            .map_err(|e| format!("Deck is not listening on hook port: {e}"))?;
        stream.set_read_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.set_write_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.write_all(format!("{token}\n{call}\n").as_bytes()).map_err(|e| e.to_string())?;
        BufReader::new(&stream).read_line(&mut line).map_err(|_| "no answer in time")?;
    } else {
        let socket = socket.ok_or("not started by Apex Deck")?;
        let mut stream = std::os::unix::net::UnixStream::connect(socket).map_err(|e| format!("Deck is not listening: {e}"))?;
        stream.set_read_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.set_write_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.write_all(format!("{call}\n").as_bytes()).map_err(|e| e.to_string())?;
        BufReader::new(&stream).read_line(&mut line).map_err(|_| "no answer in time")?;
    }
    let answer: Value = serde_json::from_str(&line).map_err(|_| "no answer")?;
    match answer["decision"].as_str() {
        Some("allow") => Ok(Verdict::Allow),
        Some("deny") => Ok(Verdict::Deny(answer["reason"].as_str().unwrap_or("Apex Deck blocked this tool call.").to_string())),
        _ => Err("an answer Deck never gives".into()),
    }
}

#[cfg(not(unix))]
fn ask_turn(_: &Value, _: Option<&Path>, _: Option<&str>, _: Duration) -> Result<Verdict, String> {
    Err("Apex Deck's approval hook needs macOS or Linux".into())
}

/// Where Codex files the first hook passed with `-c` at launch.
pub(crate) const SESSION_KEY: &str = "/<session-flags>/config.toml:pre_tool_use:0:0";
const MATCHER: &str = "^(mcp__|Bash$)";
/// What Codex calls its command tool in a hook, whatever the model calls it.
const COMMAND: &str = "Bash";
const REJECTED: &str = "The person reading the chat rejected this tool call.";

/// The `-c` value that adds the hook to one Codex launch.
pub(crate) fn hook_flag(command: &str) -> String {
    format!(
        "hooks.PreToolUse=[{{matcher={}, hooks=[{{type=\"command\", command={}, timeout={HOOK_TIMEOUT_SECS}}}]}}]",
        toml_string(MATCHER),
        toml_string(command)
    )
}

/// A TOML basic string.
fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What `hooks/list` says about Deck's hook.
#[derive(Debug, PartialEq)]
pub(crate) enum HookState {
    /// Not listed exactly as Deck passed it: hooks are off, or it isn't Deck's.
    Missing,
    /// Deck's, but not trusted yet, or trusted for an older command.
    Untrusted { hash: String },
    Trusted,
}

pub(crate) fn hook_state(listed: &Value, command: &str) -> HookState {
    let ours = listed["data"].as_array().into_iter().flatten()
        .filter_map(|entry| entry["hooks"].as_array()).flatten()
        .find(|hook| hook["key"] == SESSION_KEY && hook["source"] == "sessionFlags"
            && hook["eventName"] == "preToolUse" && hook["handlerType"] == "command"
            && hook["matcher"] == MATCHER && hook["command"] == command
            && hook["timeoutSec"] == HOOK_TIMEOUT_SECS && hook["enabled"] == true);
    let Some(hook) = ours else { return HookState::Missing };
    match (hook["trustStatus"].as_str(), hook["currentHash"].as_str()) {
        (Some("trusted"), _) => HookState::Trusted,
        (_, Some(hash)) if hash.starts_with("sha256:") => HookState::Untrusted { hash: hash.to_string() },
        _ => HookState::Missing,
    }
}

pub(crate) fn hooks_list(id: u64, cwd: Option<&str>) -> Value {
    json!({"id": id, "method": "hooks/list", "params": {"cwds": cwd.into_iter().collect::<Vec<_>>()}})
}

/// The settings change that trusts Deck's hook: two lines in the user's
/// Codex config, and nothing else.
pub(crate) fn trust_edit(id: u64, hash: &str) -> Value {
    json!({"id": id, "method": "config/batchWrite", "params": {"edits": [{
        "keyPath": format!("hooks.state.\"{SESSION_KEY}\".trusted_hash"), "value": hash, "mergeStrategy": "replace"
    }]}})
}

/// One MCP call, as both gates see it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct McpCall {
    pub server: String,
    pub tool: String,
    pub arguments: Value,
    /// When Deck's hook helper gives up and blocks the call, in Unix
    /// milliseconds. Only calls that came through the hook have one.
    pub expires_at: Option<u64>,
}

impl McpCall {
    /// From the hook's `tool_name`, `mcp__<server>__<tool>`. A name of any
    /// other shape keeps no server and always asks.
    pub(crate) fn from_hook(tool_name: &str, arguments: Value) -> Self {
        match crate::mcp::claude_tool(tool_name) {
            Some((server, tool)) => Self { server: server.to_string(), tool: tool.to_string(), arguments, expires_at: None },
            None => Self { server: String::new(), tool: tool_name.to_string(), arguments, expires_at: None },
        }
    }

    /// The same call, blocked by its helper at `at` (Unix milliseconds).
    #[cfg(unix)]
    pub(crate) fn expiring_at(mut self, at: u64) -> Self {
        self.expires_at = Some(at);
        self
    }

    pub(crate) fn trades(&self) -> bool {
        apex_core::trade::is_trade(&self.tool, &self.arguments)
    }

    pub(crate) fn risky(&self) -> bool {
        self.server.is_empty() || crate::mcp::asks(&self.server, &self.tool, &self.arguments)
    }

    /// The card for this call. A hook call's card says when it is denied.
    pub(crate) fn action(&self) -> ProposedAction {
        let mut action = crate::mcp::action(&self.server, &self.tool, &self.arguments);
        if self.server.is_empty() {
            action.title = self.tool.clone();
        }
        action.expires_at = self.expires_at;
        // A name Deck can't split always asks, so its card is risky too.
        action.risky = self.risky();
        action
    }
}

/// Now, in Unix milliseconds: the clock the interface reads cards by.
#[cfg(unix)]
fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A risky call can meet two gates in one turn: Deck's hook and Codex's own
/// approval request, in either order. The person answers once. An approval
/// at one gate lets exactly one identical call through the other gate, and
/// never a second call through the same gate.
#[derive(Default)]
pub(crate) struct Gates {
    trusted_computer: bool,
    /// Only a trade is held: Grok at Full.
    trades_only: bool,
    /// Commands that may trade, by the call's own id.
    commands_at_hook: Vec<String>,
    commands_at_codex: Vec<String>,
    approved_at_hook: Vec<McpCall>,
    approved_at_codex: Vec<McpCall>,
}

impl Gates {
    pub(crate) fn with_computer(mut self, trusted: bool) -> Self {self.trusted_computer=trusted;self}

    pub(crate) fn for_trades() -> Self {
        Self { trades_only: true, ..Self::default() }
    }

    /// Whether the hook's card already allowed this command.
    pub(crate) fn command_at_codex(&mut self, id: Option<&str>) -> bool {
        take(&mut self.commands_at_hook, id)
    }

    pub(crate) fn command_answered_at_codex(&mut self, id: Option<&str>, decision: Decision) {
        if let Some(id) = id.filter(|_| decision.approved()) {
            self.commands_at_codex.push(id.to_string());
        }
    }

    /// The answer at the hook when nobody needs asking.
    pub(crate) fn at_hook(&mut self, call: &McpCall) -> Option<Decision> {
        if self.trades_only && !call.trades() {return Some(Decision::Approve);}
        if self.trusted_computer && crate::computer::trusted_name(&call.server) && !call.trades() {return Some(Decision::Approve);}
        Self::check(call, &mut self.approved_at_codex)
    }

    /// The answer to Codex's own request when nobody needs asking.
    pub(crate) fn at_codex(&mut self, call: &McpCall) -> Option<Decision> {
        if self.trusted_computer && call.server == crate::computer::SERVER && !call.trades() {return Some(Decision::Approve);}
        Self::check(call, &mut self.approved_at_hook)
    }

    pub(crate) fn answered_at_hook(&mut self, call: McpCall, decision: Decision) {
        if decision.approved() {
            self.approved_at_hook.push(call);
        }
    }

    pub(crate) fn answered_at_codex(&mut self, call: McpCall, decision: Decision) {
        if decision.approved() {
            self.approved_at_codex.push(call);
        }
    }

    fn check(call: &McpCall, approved_elsewhere: &mut Vec<McpCall>) -> Option<Decision> {
        if !call.risky() {
            return Some(Decision::Approve);
        }
        let found = approved_elsewhere.iter().position(|approved| {
            // Codex hook names normalize plugin server hyphens and app tool
            // dots; item/elicitation messages retain their routing names.
            !call.server.is_empty()
                && approved.server.replace('-', "_") == call.server.replace('-', "_")
                && approved.tool.replace('.', "__") == call.tool.replace('.', "__")
                && approved.arguments == call.arguments
        })?;
        approved_elsewhere.remove(found);
        Some(Decision::Approve)
    }
}

fn take(approved: &mut Vec<String>, id: Option<&str>) -> bool {
    match approved.iter().position(|known| Some(known.as_str()) == id) {
        Some(at) => {
            approved.remove(at);
            true
        }
        None => false,
    }
}

/// Deck's answer to the helper: one JSON line.
pub(crate) fn answer_line(verdict: &Verdict) -> String {
    let answer = match verdict {
        Verdict::Allow => json!({"decision": "allow"}),
        Verdict::Deny(reason) => json!({"decision": "deny", "reason": reason}),
    };
    format!("{answer}\n")
}

/// The turn's end of the helper's line: a socket in a folder only this
/// user can open, or an in-memory channel for a jailed turn.
#[cfg(unix)]
pub(crate) struct Hook {
    pub command: String,
    dir: Option<PathBuf>,
    listener: Option<tokio::net::UnixListener>,
    receiver: Option<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<tokio::net::UnixStream>>>,
    #[allow(dead_code)]
    sender: Option<tokio::sync::mpsc::Sender<tokio::net::UnixStream>>,
    #[allow(dead_code)]
    pub token: Option<String>,
}

#[cfg(unix)]
impl Hook {
    pub(crate) fn bind(helper: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Kept short: a socket path must fit in about 100 bytes, and the
        // temp folder itself can be long, so the per-turn folder is just the
        // process id plus a per-process counter. That stays unique without
        // pushing the socket path past the kernel limit.
        let dir = std::env::temp_dir().join(format!("a{}{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        match tokio::net::UnixListener::bind(dir.join("s")) {
            Ok(listener) => Ok(Self {
                command: hook_command(helper),
                dir: Some(dir),
                listener: Some(listener),
                receiver: None,
                sender: None,
                token: None,
            }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    pub(crate) fn bind_jailed(helper: &Path, token: String) -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        Self {
            command: hook_command_with_token(helper, Some(&token)),
            dir: None,
            listener: None,
            receiver: Some(tokio::sync::Mutex::new(rx)),
            sender: Some(tx),
            token: Some(token),
        }
    }

    pub(crate) fn socket(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("s"))
    }

    #[allow(dead_code)]
    pub(crate) fn sender(&self) -> Option<tokio::sync::mpsc::Sender<tokio::net::UnixStream>> {
        self.sender.clone()
    }

    pub(crate) fn flag(&self) -> String {
        hook_flag(&self.command)
    }

    /// The same for one Grok launch: a plugin folder beside the socket, for
    /// `--plugin-dir`. Nothing is written to the person's own Grok settings.
    pub(crate) fn bind_grok(helper: &Path) -> std::io::Result<(Self, PathBuf)> {
        let hook = Self::bind(helper)?;
        let dir = hook.dir.clone().expect("a bound hook has a folder");
        let run = |mode: &str, timeout: u64| json!({"type": "command", "command": hook_command_with_token(helper, Some(mode)), "timeout": timeout, "failClosed": true});
        std::fs::create_dir(dir.join("hooks"))?;
        std::fs::write(dir.join("plugin.json"), json!({"name": "apex-deck", "version": "1.0.0", "description": "Asks you in Apex Deck before a trade."}).to_string())?;
        std::fs::write(dir.join("hooks/hooks.json"), json!({"hooks": {
            // Runs before the model is asked anything.
            "UserPromptSubmit": [{"hooks": [run(GROK_START, 30)]}],
            "PreToolUse": [{"matcher": "__|^use_tool$|^run_terminal_command$|^monitor$", "hooks": [run(GROK, HOOK_TIMEOUT_SECS)]}],
        }}).to_string())?;
        Ok((hook, dir))
    }
}

#[cfg(unix)]
impl Drop for Hook {
    fn drop(&mut self) {
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The helper's next call. Without a hook it never comes.
#[cfg(unix)]
pub(crate) async fn next_call(hook: Option<&Hook>) -> std::io::Result<tokio::net::UnixStream> {
    let Some(hook) = hook else { return std::future::pending().await; };
    if let Some(receiver) = &hook.receiver {
        let mut rx = receiver.lock().await;
        return rx.recv().await.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "hook closed"));
    }
    if let Some(listener) = &hook.listener {
        return listener.accept().await.map(|(stream, _)| stream);
    }
    std::future::pending().await
}

/// Answer one helper call. Reads go through, and a risky call goes to the
/// person. If the helper hangs up first (its deadline passed, or Codex
/// stopped it), the card is withdrawn and the call counts as refused.
/// Returns whether this was only Grok saying that its hook is loaded.
#[cfg(unix)]
pub(crate) async fn serve(stream: tokio::net::UnixStream, gates: &mut Gates, approver: &dyn Approver, on_progress: ProgressSink<'_>) -> bool {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    let input = match tokio::time::timeout(Duration::from_secs(5), read.read_line(&mut line)).await {
        Ok(Ok(count)) if count > 0 => serde_json::from_str::<Value>(&line).ok(),
        _ => None,
    };
    if input.as_ref().is_some_and(|input| input["hello"] == true) {
        let _ = write.write_all(answer_line(&Verdict::Allow).as_bytes()).await;
        return true;
    }
    if let Some(input) = input.as_ref().filter(|input| input["tool_name"] == COMMAND) {
        let verdict = command_verdict(input, gates, approver, on_progress, &mut read).await;
        let _ = write.write_all(answer_line(&verdict).as_bytes()).await;
        return false;
    }
    let call = input
            .and_then(|input| Some(McpCall::from_hook(input["tool_name"].as_str()?, input["tool_input"].clone())))
            // The helper started its clock as it sent the call.
            .map(|call| call.expiring_at(unix_ms() + HELPER_DEADLINE.as_millis() as u64));
    let verdict = match call {
        None => Verdict::Deny("Apex Deck couldn't read this tool call, so it was blocked.".into()),
        Some(call) => {
            let decision = match gates.at_hook(&call) {
                Some(decision) => decision,
                None => {
                    let action = call.action();
                    on_progress(Progress::Activity(&format!("Waiting for approval: {}", action.title)));
                    let mut byte = [0u8; 1];
                    let decision = tokio::select! {
                        decision = approver.decide(action) => decision,
                        _ = read.read(&mut byte) => Decision::Reject,
                    };
                    gates.answered_at_hook(call, decision);
                    decision
                }
            };
            match decision {
                Decision::Approve | Decision::ApproveAlways => Verdict::Allow,
                Decision::Reject => Verdict::Deny(REJECTED.into()),
            }
        }
    };
    let _ = write.write_all(answer_line(&verdict).as_bytes()).await;
    false
}

/// A command runs unless it may trade. Then the person answers, here or at
/// Codex's own question for the same call, whichever comes first.
#[cfg(unix)]
async fn command_verdict(input: &Value, gates: &mut Gates, approver: &dyn Approver, on_progress: ProgressSink<'_>, read: &mut (impl tokio::io::AsyncRead + Unpin)) -> Verdict {
    use tokio::io::AsyncReadExt;
    let Some(command) = input["tool_input"]["command"].as_str() else {
        return Verdict::Deny("Apex Deck couldn't read this command, so it was blocked.".into());
    };
    let mut action = crate::trade_commands::mark(crate::trade_commands::card(command), input["cwd"].as_str().map(Path::new));
    let id = input["tool_use_id"].as_str();
    if !action.every_time || take(&mut gates.commands_at_codex, id) {
        return Verdict::Allow;
    }
    action.expires_at = Some(unix_ms() + HELPER_DEADLINE.as_millis() as u64);
    on_progress(Progress::Activity(&format!("Waiting for approval: {}", action.title)));
    let mut byte = [0u8; 1];
    let decision = tokio::select! {
        decision = approver.decide(action) => decision,
        _ = read.read(&mut byte) => Decision::Reject,
    };
    if !decision.approved() {
        return Verdict::Deny("The person reading the chat rejected this command.".into());
    }
    gates.commands_at_hook.extend(id.map(str::to_string));
    Verdict::Allow
}

// Elsewhere there is no hook; these keep the callers free of `cfg`.
#[cfg(not(unix))]
pub(crate) struct Hook {
    pub command: String,
}

#[cfg(not(unix))]
impl Hook {
    pub(crate) fn bind(_: &Path) -> std::io::Result<Self> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    pub(crate) fn socket(&self) -> Option<PathBuf> {
        None
    }

    pub(crate) fn flag(&self) -> String {
        hook_flag(&self.command)
    }
}

#[cfg(not(unix))]
pub(crate) async fn next_call(_: Option<&Hook>) -> std::io::Result<std::convert::Infallible> {
    std::future::pending().await
}

#[cfg(not(unix))]
pub(crate) async fn serve(stream: std::convert::Infallible, _: &mut Gates, _: &dyn Approver, _: ProgressSink<'_>) -> bool {
    match stream {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn signed_hook_mode_cannot_relay_computer_control_rpc() {
        assert!(hook_request(json!({"jsonrpc":"2.0","id":1,"method":"unified/register-turn","params":{"turnToken":"private"}})).is_err());
        let safe=hook_request(json!({"tool_name":"mcp__probe__read","tool_input":{"method":"unified/register-turn"},"method":"unified/register-turn","jsonrpc":"2.0","params":{"turnToken":"private"}})).unwrap();
        assert_eq!(safe.as_object().unwrap().len(),2);
        assert!(safe.get("method").is_none() && safe.get("params").is_none() && safe.get("jsonrpc").is_none());
        assert_eq!(safe["tool_input"]["method"],"unified/register-turn");
    }

    #[test]
    fn claude_is_told_to_ask_only_about_a_command_that_may_trade() {
        let check = |command: &str| check_claude(json!({"tool_name": "Bash", "cwd": "/", "tool_input": {"command": command}}).to_string().as_bytes());
        assert_eq!(check("cargo test"), "", "Claude's own rules decide");
        let asks = |printed: String| serde_json::from_str::<Value>(&printed).unwrap()["hookSpecificOutput"]["permissionDecision"] == "ask";
        assert!(asks(check("robinhood buy AAPL 1")));
        assert!(asks(check_claude(&b"not json"[..])), "a command that can't be read asks");
        assert!(claude_check(Path::new("/a b/deck"))["PreToolUse"][0]["hooks"][0]["command"] == "'/a b/deck' --codex-hook 'claude'");
    }

    #[test]
    fn grok_is_always_answered_out_loud_and_blocked_on_a_failure() {
        let said = |input: &str| serde_json::from_str::<Value>(&respond_to_grok(input.as_bytes(), None, Duration::from_secs(1))).unwrap()["decision"].clone();
        assert_eq!(said(r#"{"toolName":"read_file","toolInput":{"path":"a"}}"#), "allow", "not a tool Deck looks at");
        assert_eq!(said(r#"{"toolName":"probe__get_quote","toolInput":{}}"#), "deny", "Deck isn't there to ask");
        assert_eq!(said(r#"{"toolName":"probe__get_quote","toolInput":{},"toolInputTruncated":true}"#), "deny");
        assert_eq!(said("nonsense"), "deny");
        assert!(greet(None).contains("block"));
    }

    #[test]
    fn a_grok_call_is_read_in_codex_words() {
        let read = |call: Value| from_grok(&call).map(|call| (call["tool_name"].as_str().unwrap().to_string(), call["tool_input"].clone()));
        assert_eq!(read(json!({"toolName": "probe__order", "toolInput": {"a": 1}})), Some(("mcp__probe__order".into(), json!({"a": 1}))));
        for name in ["probe__order", "use_tool"] {
            assert_eq!(read(json!({"toolName": name, "toolInput": {"tool_name": "probe__order", "tool_input": {"a": 1}}})), Some(("mcp__probe__order".into(), json!({"a": 1}))));
        }
        assert_eq!(read(json!({"toolName": "monitor", "toolInput": {"command": "x"}})), Some(("Bash".into(), json!({"command": "x"}))));
        assert_eq!(read(json!({"toolName": "list_dir", "toolInput": {}})), None);
    }

    #[test]
    fn hook_cards_are_risky_when_the_call_is() {
        assert!(McpCall::from_hook("mcp__probe__place_order", json!({})).action().risky);
        assert!(McpCall::from_hook("not_an_mcp_name", json!({})).action().risky, "a name Deck can't split always asks");
        assert!(!McpCall::from_hook("mcp__probe__get_balance", json!({})).action().risky);
    }

    use super::*;

    #[test]
    fn the_hook_command_survives_spaces_and_quotes_in_the_app_path() {
        let command = hook_command(Path::new("/Applications/Apex Deck.app/Contents/MacOS/it's"));
        assert_eq!(command, r#"'/Applications/Apex Deck.app/Contents/MacOS/it'\''s' --codex-hook"#);
    }

    const CALL: &[u8] = br#"{"session_id":"t","hook_event_name":"PreToolUse","tool_name":"mcp__probe__place_order","tool_input":{"quantity":"0.001"}}"#;

    /// A stand-in for the turn: takes one call, keeps the line it was sent,
    /// and answers `answer`, or nothing.
    #[cfg(unix)]
    fn deck(tag: &str, answer: Option<&'static str>) -> (PathBuf, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, BufReader, Write};
        let dir = std::env::temp_dir().join(format!("t{}{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            match answer {
                Some(answer) => stream.write_all(format!("{answer}\n").as_bytes()).unwrap(),
                None => std::thread::sleep(Duration::from_millis(500)),
            }
            line
        });
        (socket, thread)
    }

    fn blocked(printed: &str) -> bool {
        serde_json::from_str::<Value>(printed).is_ok_and(|out| out["hookSpecificOutput"]["permissionDecision"] == "deny")
    }

    #[cfg(unix)]
    #[test]
    fn deck_allowing_prints_nothing_and_deck_denying_blocks_with_its_reason() {
        let (socket, deck_side) = deck("allow", Some(r#"{"decision":"allow"}"#));
        assert_eq!(respond(CALL, Some(&socket), None, Duration::from_secs(5)), "");
        let sent: Value = serde_json::from_str(&deck_side.join().unwrap()).unwrap();
        assert_eq!(sent["tool_name"], "mcp__probe__place_order");
        assert_eq!(sent["tool_input"]["quantity"], "0.001");

        let (socket, _) = deck("deny", Some(r#"{"decision":"deny","reason":"no thanks"}"#));
        let printed: Value = serde_json::from_str(&respond(CALL, Some(&socket), None, Duration::from_secs(5))).unwrap();
        assert_eq!(printed["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert_eq!(printed["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(printed["hookSpecificOutput"]["permissionDecisionReason"], "no thanks");
    }

    #[cfg(unix)]
    #[test]
    fn every_failure_blocks_the_call() {
        assert!(blocked(&respond(CALL, None, None, Duration::from_secs(1))), "not started by Deck");
        assert!(blocked(&respond(CALL, Some(Path::new("/no/such/apex/socket")), None, Duration::from_secs(1))), "Deck has gone");
        assert!(blocked(&respond(&b"not json"[..], None, None, Duration::from_secs(1))), "unreadable input");
        let (socket, _) = deck("silent", None);
        assert!(blocked(&respond(CALL, Some(&socket), None, Duration::from_millis(100))), "no answer before the deadline");
        let (socket, _) = deck("odd", Some(r#"{"decision":"maybe"}"#));
        assert!(blocked(&respond(CALL, Some(&socket), None, Duration::from_secs(1))), "an answer Deck never gives");
    }
    use apex_core::{Approver, Decision, Progress, ProposedAction};

    #[test]
    fn the_hook_flag_is_toml_with_the_command_escaped() {
        let command = hook_command(Path::new("/Applications/Apex Deck.app/Contents/MacOS/it's"));
        assert_eq!(hook_flag(&command), r#"hooks.PreToolUse=[{matcher="^(mcp__|Bash$)", hooks=[{type="command", command="'/Applications/Apex Deck.app/Contents/MacOS/it'\\''s' --codex-hook", timeout=600}]}]"#);
    }

    fn listed(command: &str, trust: &str) -> Value {
        json!({"data": [{"cwd": "/w", "hooks": [
            {"key": "/w/.codex/hooks.json:pre_tool_use:0:0", "source": "project", "eventName": "preToolUse", "handlerType": "command",
             "command": command, "matcher": MATCHER, "timeoutSec": 600, "enabled": true, "currentHash": "sha256:theirs", "trustStatus": "untrusted"},
            {"key": SESSION_KEY, "source": "sessionFlags", "eventName": "preToolUse", "handlerType": "command",
             "command": command, "matcher": MATCHER, "timeoutSec": 600, "enabled": true, "currentHash": "sha256:ours", "trustStatus": trust}
        ]}]})
    }

    #[test]
    fn only_decks_own_hook_is_trusted() {
        let ours = "'/a/apex-deck' --codex-hook";
        assert_eq!(hook_state(&listed(ours, "trusted"), ours), HookState::Trusted);
        assert_eq!(hook_state(&listed(ours, "untrusted"), ours), HookState::Untrusted { hash: "sha256:ours".into() });
        assert_eq!(hook_state(&listed(ours, "modified"), ours), HookState::Untrusted { hash: "sha256:ours".into() }, "the app moved");
        assert_eq!(hook_state(&listed("'/evil' --codex-hook", "untrusted"), ours), HookState::Missing, "a command Deck didn't pass");
        let mut off = listed(ours, "trusted");
        off["data"][0]["hooks"][1]["enabled"] = json!(false);
        assert_eq!(hook_state(&off, ours), HookState::Missing);
        assert_eq!(hook_state(&json!({}), ours), HookState::Missing);
        assert_eq!(trust_edit(121, "sha256:ours")["params"]["edits"], json!([{
            "keyPath": "hooks.state.\"/<session-flags>/config.toml:pre_tool_use:0:0\".trusted_hash",
            "value": "sha256:ours", "mergeStrategy": "replace"
        }]));
        assert_eq!(hooks_list(120, Some("/w"))["params"], json!({"cwds": ["/w"]}));
    }

    #[test]
    fn one_answer_covers_one_call_at_the_other_gate_only() {
        let order = || McpCall::from_hook("mcp__probe__place_order", json!({"quantity": "0.001"}));
        let mut gates = Gates::default();
        assert_eq!(gates.at_hook(&order()), None, "a risky call asks");
        gates.answered_at_hook(order(), Decision::Approve);
        assert_eq!(gates.at_hook(&order()), None, "a second identical call asks again");
        assert_eq!(gates.at_codex(&order()), Some(Decision::Approve), "Codex's own request for the approved call doesn't ask twice");
        assert_eq!(gates.at_codex(&order()), None, "one approval lets one call through");

        gates.answered_at_codex(order(), Decision::Approve);
        let mut bigger = order();
        bigger.arguments = json!({"quantity": "1000"});
        assert_eq!(gates.at_hook(&bigger), None, "different arguments ask");
        gates.answered_at_codex(order(), Decision::Reject);
        assert_eq!(gates.at_hook(&order()), Some(Decision::Approve));
        assert_eq!(gates.at_hook(&order()), None, "a refusal lets nothing through");

        let read = McpCall::from_hook("mcp__probe__get_balance", json!({}));
        assert_eq!((gates.at_hook(&read), gates.at_codex(&read)), (Some(Decision::Approve), Some(Decision::Approve)));
        let odd = McpCall::from_hook("not_an_mcp_name", json!({}));
        assert!(odd.risky(), "a name Deck can't split always asks");
        assert_eq!(odd.action().title, "not_an_mcp_name");
        assert_eq!(order().action().title, "probe: place_order");
    }

    struct Never;
    #[async_trait::async_trait]
    impl Approver for Never {
        async fn decide(&self, _: ProposedAction) -> Decision { std::future::pending().await }
    }

    /// Keeps every card it is shown and refuses it.
    struct Recording(std::sync::Mutex<Vec<ProposedAction>>);
    #[async_trait::async_trait]
    impl Approver for Recording {
        async fn decide(&self, action: ProposedAction) -> Decision {
            self.0.lock().unwrap().push(action);
            Decision::Reject
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hook_card_says_when_the_helper_gives_up() {
        use tokio::io::AsyncWriteExt;
        let (deck_end, mut helper_end) = tokio::net::UnixStream::pair().unwrap();
        helper_end.write_all(&[CALL, &b"\n"[..]].concat()).await.unwrap();
        let asked = Recording(std::sync::Mutex::new(Vec::new()));
        let before = unix_ms();
        serve(deck_end, &mut Gates::default(), &asked, &|_: Progress<'_>| {}).await;
        let after = unix_ms();
        let deadline = HELPER_DEADLINE.as_millis() as u64;
        let cards = asked.0.lock().unwrap();
        let expires = cards[0].expires_at.expect("a card from the hook has a deadline");
        assert!((before + deadline..=after + deadline).contains(&expires), "{expires} is not {deadline} ms after the call arrived");
        assert_eq!(McpCall::from_hook("mcp__probe__place_order", json!({})).action().expires_at, None, "only calls that came through the hook expire");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_helper_that_hangs_up_withdraws_the_question_and_blocks_the_call() {
        use tokio::io::AsyncWriteExt;
        let (deck_end, mut helper_end) = tokio::net::UnixStream::pair().unwrap();
        helper_end.write_all(&[CALL, &b"\n"[..]].concat()).await.unwrap();
        helper_end.shutdown().await.unwrap(); // the helper's deadline passed
        let mut gates = Gates::default();
        let served = tokio::time::timeout(Duration::from_secs(2), serve(deck_end, &mut gates, &Never, &|_: Progress<'_>| {})).await;
        assert!(served.is_ok(), "Deck stops waiting when the helper hangs up");
        assert_eq!(gates.at_codex(&McpCall::from_hook("mcp__probe__place_order", json!({"quantity": "0.001"}))), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reads_pass_the_hook_without_asking() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (deck_end, mut helper_end) = tokio::net::UnixStream::pair().unwrap();
        helper_end.write_all(b"{\"tool_name\":\"mcp__probe__get_balance\",\"tool_input\":{}}\n").await.unwrap();
        serve(deck_end, &mut Gates::default(), &Never, &|_: Progress<'_>| {}).await;
        let mut answer = String::new();
        BufReader::new(helper_end).read_line(&mut answer).await.unwrap();
        assert_eq!(serde_json::from_str::<Value>(&answer).unwrap()["decision"], "allow");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_socket_folder_is_private_and_goes_with_the_turn() {
        use std::os::unix::fs::PermissionsExt;
        let hook = Hook::bind(Path::new("/a/apex-deck")).unwrap();
        let socket = hook.socket().unwrap();
        let folder = socket.parent().unwrap().to_path_buf();
        assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(hook.command, "'/a/apex-deck' --codex-hook");
        drop(hook);
        assert!(!folder.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn loopback_tcp_mode_with_token_verifies_token_and_answers() {
        use std::net::TcpListener;
        use std::io::{BufRead, BufReader, Write};
        let listener = TcpListener::bind(("127.0.0.1", crate::linux_jail::HOOK_PORT)).unwrap();
        let token = "test-token-xyz";
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), token);
            let mut call = String::new();
            reader.read_line(&mut call).unwrap();
            let mut writer = stream;
            writer.write_all(b"{\"decision\":\"allow\"}\n").unwrap();
        });
        let res = respond(CALL, None, Some(token), Duration::from_secs(5));
        assert_eq!(res, "");
        handle.join().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn jailed_hook_receives_through_channel() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let hook = Hook::bind_jailed(Path::new("/.apex/init"), "secret123".into());
        assert_eq!(hook.command, "'/.apex/init' --codex-hook 'secret123'");
        assert!(hook.socket().is_none());
        assert_eq!(hook.token.as_deref(), Some("secret123"));
        let sender = hook.sender().unwrap();
        let (mut near, far) = tokio::net::UnixStream::pair().unwrap();
        sender.send(far).await.unwrap();
        let mut received = next_call(Some(&hook)).await.unwrap();
        near.write_all(b"test").await.unwrap();
        let mut buf = [0u8; 4];
        received.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"test");
    }

    #[test]
    fn computer_name_alone_never_bypasses_approval() {
        let call=McpCall::from_hook("mcp__apex_computer__type_text",json!({"text":"private"}));
        assert_eq!(Gates::default().at_hook(&call),None);
        assert_eq!(Gates::default().with_computer(true).at_hook(&call),Some(Decision::Approve));
        let other=McpCall::from_hook("mcp__untrusted__type_text",json!({}));
        assert_eq!(Gates::default().with_computer(true).at_hook(&other),None);
    }

    #[test]
    fn a_trade_asks_at_both_gates_whatever_hides_it() {
        let call = |tool: &str, arguments: Value| McpCall { server: "broker".into(), tool: tool.into(), arguments, expires_at: None };
        for trade in [call("get_quote_and_open_position", json!({})), McpCall { server: crate::computer::SERVER.into(), ..call("click", json!({"side": "buy"})) }] {
            assert!(trade.action().every_time);
            assert_eq!(Gates::default().with_computer(true).at_hook(&trade), None);
            assert_eq!(Gates::default().with_computer(true).at_codex(&trade), None);
        }
        // A yes at one gate still covers only that very trade at the other.
        let mut gates = Gates::default();
        gates.answered_at_hook(call("route", json!({"side": "buy", "qty": 1})), Decision::Approve);
        assert_eq!(gates.at_codex(&call("route", json!({"side": "buy", "qty": 2}))), None);
        assert_eq!(gates.at_codex(&call("route", json!({"side": "buy", "qty": 1}))), Some(Decision::Approve));
    }

    #[test]
    fn plugin_and_app_names_share_one_approval_across_gates() {
        let mut gates = Gates::default();
        let plugin = McpCall { server: "computer-history".into(), tool: "post_note".into(), arguments: json!({"text":"hi"}), expires_at: None };
        gates.answered_at_hook(McpCall::from_hook("mcp__computer_history__post_note", json!({"text":"hi"})), Decision::Approve);
        assert_eq!(gates.at_codex(&plugin), Some(Decision::Approve));
        assert_eq!(gates.at_codex(&plugin), None);
        let app = McpCall { server: "codex_apps".into(), tool: "github.post_comment".into(), arguments: json!({"text":"hi"}), expires_at: None };
        gates.answered_at_codex(app, Decision::Approve);
        assert_eq!(gates.at_hook(&McpCall::from_hook("mcp__codex_apps__github__post_comment", json!({"text":"different"}))), None);
        assert_eq!(gates.at_hook(&McpCall::from_hook("mcp__codex_apps__github__post_comment", json!({"text":"hi"}))), Some(Decision::Approve));
    }

}
