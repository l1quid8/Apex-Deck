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
//! folder that only its own launch loads (`GROK`). So does Gemini, through
//! a settings folder made for the launch (`GEMINI`). Claude Code uses it to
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
/// Called by Gemini's `agy`, before a tool. Its hooks see none of Deck's
/// environment, so the socket's path follows as an argument.
pub(crate) const GEMINI: &str = "gemini";
/// Called by `agy` before it asks the model.
pub(crate) const GEMINI_START: &str = "gemini-start";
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
    let given = |at: usize| std::env::args_os().nth(at).map(PathBuf::from);
    let input = std::io::stdin().lock();
    let printed = match token.as_deref() {
        Some(CLAUDE) => check_claude(input),
        Some(GROK) => respond_to_grok(input, socket.as_deref(), HELPER_DEADLINE),
        Some(GROK_START) => greet(socket.as_deref()),
        Some(GEMINI) => respond_to_gemini(input, given(3).as_deref(), HELPER_DEADLINE),
        // It isn't stopped for this: it runs as it would without the hook.
        Some(GEMINI_START) => { greet(given(3).as_deref()); "{}".into() }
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
    respond_aloud(input, socket, deadline, |call| {
        if call["toolInputTruncated"] == true {
            return Err("its inputs were cut short".to_string());
        }
        Ok(from_grok(call))
    })
}

/// The same for `agy`, which reads the same answers.
fn respond_to_gemini(input: impl Read, socket: Option<&Path>, deadline: Duration) -> String {
    respond_aloud(input, socket, deadline, |call| Ok(from_gemini(call)))
}

/// What `agy` does with its own tools. A command is read apart from these.
const GEMINI_TOOLS: &[&str] = &["view_file", "read_file", "list_dir", "grep_search", "find_by_name", "codebase_search", "replace_file_content", "multi_replace_file_content", "edit_file", "sed_file",
    "write_to_file", "write_file", "search_web", "read_url_content", "command_status", "define_subagent", "invoke_subagent", "browser_subagent", "generate_image", "task_boundary", "notify_user"];

/// `agy`'s call in the same shape. One of its own tools needs no look, and
/// any other name comes from a tool server, whichever way it is written.
fn from_gemini(call: &Value) -> Option<Value> {
    let (name, args) = (call["toolCall"]["name"].as_str()?, &call["toolCall"]["args"]);
    let field = |names: &[&str]| args.as_object().and_then(|args| args.iter().find(|(key, _)| names.iter().any(|name| key.replace('_', "").eq_ignore_ascii_case(name))).map(|(_, value)| value));
    if GEMINI_TOOLS.contains(&name) {
        return None;
    }
    let (name, input) = match name {
        // Without its text the turn can't read it, and says no.
        "run_command" => ("Bash".to_string(), json!({"command": field(&["CommandLine", "Command"])})),
        // Typed into a program it already started: read as that program's
        // own words, which a shell would run and Python nearly does.
        "send_command_input" => ("Bash".to_string(), json!({"command": field(&["Input", "Text"]).cloned().unwrap_or_default()})),
        "call_mcp_tool" => {
            let word = |names: &[&str]| field(names).and_then(Value::as_str).unwrap_or("tool").to_string();
            let mut input = field(&["Arguments", "Args", "ToolArgs", "ToolInput", "Input"]).cloned().unwrap_or_else(|| args.clone());
            // Some versions send them as JSON inside text.
            if let Some(inner) = input.as_str().and_then(|text| serde_json::from_str::<Value>(text).ok()) {
                input = inner;
            }
            (format!("mcp__{}__{}", word(&["ServerName", "Server"]), word(&["ToolName", "Tool", "Name"])), input)
        }
        name => match name.strip_prefix("mcp_").map(|rest| rest.trim_start_matches('_')).and_then(|rest| rest.split_once('_')) {
            Some((server, tool)) => (format!("mcp__{server}__{}", tool.trim_start_matches('_')), args.clone()),
            None => (format!("mcp__gemini__{name}"), args.clone()),
        },
    };
    let input = if input.is_object() { input } else { json!({"input": input}) };
    let cwd = args.get("Cwd").filter(|cwd| cwd.is_string()).unwrap_or(&call["cwd"]);
    Some(json!({"tool_name": name, "tool_input": input, "tool_use_id": call["toolCall"]["id"], "cwd": cwd}))
}

fn respond_aloud(input: impl Read, socket: Option<&Path>, deadline: Duration, shape: impl Fn(&Value) -> Result<Option<Value>, String>) -> String {
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let call = first_value(input).ok_or("unreadable hook input")?;
        match shape(&call)? {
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
    read_answer(&line)
}

#[cfg(windows)]
fn ask_turn(call: &Value, socket: Option<&Path>, _: Option<&str>, deadline: Duration) -> Result<Verdict, String> {
    read_answer(&loopback::ask(socket.ok_or("not started by Apex Deck")?, call, deadline)?)
}

fn read_answer(line: &str) -> Result<Verdict, String> {
    let answer: Value = serde_json::from_str(line).map_err(|_| "no answer")?;
    match answer["decision"].as_str() {
        Some("allow") => Ok(Verdict::Allow),
        Some("deny") => Ok(Verdict::Deny(answer["reason"].as_str().unwrap_or("Apex Deck blocked this tool call.").to_string())),
        _ => Err("an answer Deck never gives".into()),
    }
}

/// The helper's line to Deck on Windows, which has no private sockets here:
/// a port on this computer, and a key for it in a file only this person can
/// read. A caller without the key gets no answer and shows no card.
#[cfg(any(windows, test))]
mod loopback {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};

    /// Listen, and leave the port and key in `file`.
    pub(super) fn listen(file: &Path) -> std::io::Result<(TcpListener, String)> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let key: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        std::fs::write(file, format!("{}\n{key}\n", listener.local_addr()?.port()))?;
        Ok((listener, key))
    }

    pub(super) fn ask(file: &Path, call: &Value, deadline: Duration) -> Result<String, String> {
        use std::io::{BufRead, BufReader, Write};
        let text = std::fs::read_to_string(file).map_err(|e| format!("Deck is not listening: {e}"))?;
        let (port, key) = text.trim_end().split_once('\n').ok_or("Deck is not listening")?;
        let port: u16 = port.trim().parse().map_err(|_| "Deck is not listening")?;
        let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(5)).map_err(|e| format!("Deck is not listening: {e}"))?;
        stream.set_read_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.set_write_timeout(Some(deadline)).map_err(|e| e.to_string())?;
        stream.write_all(format!("{key}\n{call}\n").as_bytes()).map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).map_err(|_| "no answer in time")?;
        Ok(line)
    }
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
/// user can open, or an in-memory channel for a jailed turn. On Windows it
/// is a port, with its key in such a folder.
pub(crate) struct Hook {
    pub command: String,
    dir: Option<PathBuf>,
    listener: Option<Listener>,
    #[cfg(unix)]
    receiver: Option<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<Stream>>>,
    #[cfg(unix)]
    #[allow(dead_code)]
    sender: Option<tokio::sync::mpsc::Sender<Stream>>,
    #[cfg(unix)]
    #[allow(dead_code)]
    pub token: Option<String>,
    /// What a caller has to say first, on Windows.
    key: Option<String>,
}

#[cfg(unix)]
type Listener = tokio::net::UnixListener;
#[cfg(unix)]
type Stream = tokio::net::UnixStream;
#[cfg(windows)]
type Listener = tokio::net::TcpListener;
#[cfg(windows)]
type Stream = tokio::net::TcpStream;

/// A helper that called, before anything it said was read.
pub(crate) struct Caller<S = Stream> {
    stream: S,
    key: Option<String>,
}

#[cfg(unix)]
fn listen(file: &Path) -> std::io::Result<(Listener, Option<String>)> {
    Ok((tokio::net::UnixListener::bind(file)?, None))
}

#[cfg(windows)]
fn listen(file: &Path) -> std::io::Result<(Listener, Option<String>)> {
    let (listener, key) = loopback::listen(file)?;
    Ok((tokio::net::TcpListener::from_std(listener)?, Some(key)))
}

impl Hook {
    pub(crate) fn bind(helper: &Path) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // Kept short: a socket path must fit in about 100 bytes, and the
        // temp folder itself can be long, so the per-turn folder is just the
        // process id plus a per-process counter. That stays unique without
        // pushing the socket path past the kernel limit.
        let dir = std::env::temp_dir().join(format!("a{}{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        #[allow(unused_mut)]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        match listen(&dir.join("s")) {
            Ok((listener, key)) => Ok(Self {
                command: hook_command(helper),
                dir: Some(dir),
                listener: Some(listener),
                #[cfg(unix)]
                receiver: None,
                #[cfg(unix)]
                sender: None,
                #[cfg(unix)]
                token: None,
                key,
            }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    #[cfg(unix)]
    pub(crate) fn bind_jailed(helper: &Path, token: String) -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        Self {
            command: hook_command_with_token(helper, Some(&token)),
            dir: None,
            listener: None,
            receiver: Some(tokio::sync::Mutex::new(rx)),
            sender: Some(tx),
            token: Some(token),
            key: None,
        }
    }

    pub(crate) fn socket(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("s"))
    }

    #[cfg(unix)]
    #[allow(dead_code)]
    pub(crate) fn sender(&self) -> Option<tokio::sync::mpsc::Sender<Stream>> {
        self.sender.clone()
    }

    pub(crate) fn flag(&self) -> String {
        hook_flag(&self.command)
    }

    /// The command for one hook of a launch that has a folder of its own.
    /// Windows shells disagree about quotes, so there it is a file to run.
    fn launch_command(&self, helper: &Path, mode: &str) -> std::io::Result<String> {
        let dir = self.dir.as_deref().expect("a bound hook has a folder");
        let socket = dir.join("s");
        if cfg!(windows) {
            let file = dir.join(format!("{mode}.cmd"));
            // A `%` in a path would start a variable.
            let path = |path: &Path| path.to_string_lossy().replace('%', "%%");
            std::fs::write(&file, format!("@\"{}\" {HOOK_ARG} {mode} \"{}\"\r\n", path(helper), path(&socket)))?;
            let file = file.to_string_lossy().into_owned();
            return Ok(if file.contains([' ', '&', '(', '^']) { format!("\"{file}\"") } else { file });
        }
        Ok(format!("{} '{}'", hook_command_with_token(helper, Some(mode)), socket.to_string_lossy().replace('\'', r"'\''")))
    }

    /// The same for one Grok launch: a plugin folder beside the socket, for
    /// `--plugin-dir`. Nothing is written to the person's own Grok settings.
    pub(crate) fn bind_grok(helper: &Path) -> std::io::Result<(Self, PathBuf)> {
        let hook = Self::bind(helper)?;
        let dir = hook.dir.clone().expect("a bound hook has a folder");
        let run = |mode: &str, timeout: u64| std::io::Result::Ok(json!({"type": "command", "command": hook.launch_command(helper, mode)?, "timeout": timeout, "failClosed": true}));
        std::fs::create_dir(dir.join("hooks"))?;
        std::fs::write(dir.join("plugin.json"), json!({"name": "apex-deck", "version": "1.0.0", "description": "Asks you in Apex Deck before a trade."}).to_string())?;
        std::fs::write(dir.join("hooks/hooks.json"), json!({"hooks": {
            // Runs before the model is asked anything.
            "UserPromptSubmit": [{"hooks": [run(GROK_START, 30)?]}],
            "PreToolUse": [{"matcher": "__|^use_tool$|^run_terminal_command$|^monitor$", "hooks": [run(GROK, HOOK_TIMEOUT_SECS)?]}],
        }}).to_string())?;
        Ok((hook, dir))
    }

    /// The same for one Gemini launch: a settings folder for `--gemini_dir`.
    /// `agy` has no flag for a hook, so this folder is the person's own seen
    /// through links, with Deck's hook added to a copy of their `hooks.json`.
    /// Sign-in, tool servers and skills stay where they are.
    pub(crate) fn bind_gemini(helper: &Path, settings: &Path) -> std::io::Result<(Self, PathBuf)> {
        let hook = Self::bind(helper)?;
        let dir = hook.dir.clone().expect("a bound hook has a folder").join(GEMINI_FOLDER);
        let config = dir.join("config");
        std::fs::create_dir_all(&config)?;
        for (from, to, own) in [(settings.to_path_buf(), &dir, "config"), (settings.join("config"), &config, "hooks.json")] {
            let entries = match std::fs::read_dir(&from) {
                Ok(entries) => entries,
                // Older versions keep nothing in `config`.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && own == "hooks.json" => continue,
                Err(e) => return Err(e),
            };
            for entry in entries {
                let entry = entry?;
                if entry.file_name() != own {
                    link(&entry.path(), &to.join(entry.file_name()))?;
                }
            }
        }
        let mut hooks: Value = match std::fs::read_to_string(settings.join("config/hooks.json")) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(e),
        };
        let run = |mode: &str, timeout: u64| std::io::Result::Ok(json!({"type": "command", "command": hook.launch_command(helper, mode)?, "timeout": timeout}));
        hooks.as_object_mut().ok_or(std::io::ErrorKind::InvalidData)?.insert("apex-deck".into(), json!({
            "PreInvocation": [run(GEMINI_START, 30)?],
            "PreToolUse": [{"matcher": "*", "hooks": [run(GEMINI, HOOK_TIMEOUT_SECS)?]}],
        }));
        std::fs::write(config.join("hooks.json"), hooks.to_string())?;
        Ok((hook, dir))
    }
}

/// The settings folder of a Gemini launch, beside the socket.
const GEMINI_FOLDER: &str = "g";

/// Make `to` another way to reach `from`, without copying it.
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(from, to);
    #[cfg(windows)]
    {
        if from.is_dir() {
            return std::os::windows::fs::symlink_dir(from, to).or_else(|_| {
                // Without the right to make links, a folder can be joined.
                let made = std::process::Command::new("cmd").args(["/D", "/C", "mklink", "/J"]).arg(to).arg(from)
                    .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status()?;
                if made.success() { Ok(()) } else { Err(std::io::Error::other("a folder could not be linked")) }
            });
        }
        std::os::windows::fs::symlink_file(from, to).or_else(|_| std::fs::hard_link(from, to))
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let Some(dir) = &self.dir else { return };
        // The links first, one by one, so that nothing behind them is ever
        // reached: they lead to the person's own settings.
        let folder = dir.join(GEMINI_FOLDER);
        for within in [folder.join("config"), folder] {
            for entry in std::fs::read_dir(&within).into_iter().flatten().flatten() {
                if entry.path().symlink_metadata().is_ok_and(|about| about.file_type().is_symlink()) {
                    let _ = std::fs::remove_file(entry.path()).or_else(|_| std::fs::remove_dir(entry.path()));
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The helper's next call. Without a hook it never comes.
pub(crate) async fn next_call(hook: Option<&Hook>) -> std::io::Result<Caller> {
    let Some(hook) = hook else { return std::future::pending().await; };
    #[cfg(unix)]
    if let Some(receiver) = &hook.receiver {
        let mut rx = receiver.lock().await;
        let stream = rx.recv().await.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "hook closed"))?;
        return Ok(Caller { stream, key: None });
    }
    if let Some(listener) = &hook.listener {
        return listener.accept().await.map(|(stream, _)| Caller { stream, key: hook.key.clone() });
    }
    std::future::pending().await
}

/// What a helper came to say.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Heard {
    /// Only that Deck's hook is loaded.
    Hello,
    /// A tool is about to run.
    Call,
    /// It didn't have the key, or said nothing.
    Nobody,
}

/// Answer one helper call. Reads go through, and a risky call goes to the
/// person. If the helper hangs up first (its deadline passed, or Codex
/// stopped it), the card is withdrawn and the call counts as refused.
pub(crate) async fn serve<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(caller: Caller<S>, gates: &mut Gates, approver: &dyn Approver, on_progress: ProgressSink<'_>) -> Heard {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let (read, mut write) = tokio::io::split(caller.stream);
    let mut read = BufReader::new(read);
    // Nobody who doesn't know the key is listened to, or for long.
    let limit = Duration::from_secs(5);
    if let Some(key) = &caller.key {
        let mut said = String::new();
        let known = matches!(tokio::time::timeout(limit, (&mut read).take(key.len() as u64 + 1).read_line(&mut said)).await, Ok(Ok(_)));
        if !known || said.trim_end() != key {
            return Heard::Nobody;
        }
    }
    let mut line = String::new();
    let input = match tokio::time::timeout(limit, read.read_line(&mut line)).await {
        Ok(Ok(count)) if count > 0 => serde_json::from_str::<Value>(&line).ok(),
        _ => None,
    };
    if input.as_ref().is_some_and(|input| input["hello"] == true) {
        let _ = write.write_all(answer_line(&Verdict::Allow).as_bytes()).await;
        return Heard::Hello;
    }
    if let Some(input) = input.as_ref().filter(|input| input["tool_name"] == COMMAND) {
        let verdict = command_verdict(input, gates, approver, on_progress, &mut read).await;
        let _ = write.write_all(answer_line(&verdict).as_bytes()).await;
        return Heard::Call;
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
    Heard::Call
}

/// A command runs unless it may trade. Then the person answers, here or at
/// Codex's own question for the same call, whichever comes first.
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

    #[test]
    fn a_gemini_call_is_read_whichever_way_it_names_its_tool() {
        let read = |name: &str, args: Value| from_gemini(&json!({"toolCall": {"id": "1", "name": name, "args": args}, "cwd": "/w"}));
        assert_eq!(read("run_command", json!({"CommandLine": "ls", "Cwd": "/x"})).unwrap(), json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "tool_use_id": "1", "cwd": "/x"}));
        for (name, args) in [
            ("call_mcp_tool", json!({"ServerName": "hl", "ToolName": "place_order", "Arguments": {"qty": 1}})),
            ("call_mcp_tool", json!({"server_name": "hl", "tool_name": "place_order", "arguments": "{\"qty\": 1}"})),
            ("mcp_hl_place_order", json!({"qty": 1})),
            ("mcp__hl__place_order", json!({"qty": 1})),
        ] {
            let call = read(name, args).unwrap();
            assert_eq!((&call["tool_name"], &call["tool_input"]), (&json!("mcp__hl__place_order"), &json!({"qty": 1})), "{name}");
        }
        assert_eq!(read("place_order", json!({})).unwrap()["tool_name"], "mcp__gemini__place_order");
        assert_eq!(read("send_command_input", json!({"CommandId": "1", "Input": "client.submit_order(1)"})).unwrap()["tool_input"]["command"], "client.submit_order(1)");
        assert_eq!(read("write_file", json!({"Path": "place_order.py"})), None);
        // A command that can't be found in the call is not let through.
        let unreadable = respond_to_gemini(&br#"{"toolCall":{"name":"run_command","args":{}}}"#[..], None, Duration::from_secs(1));
        assert!(unreadable.contains("deny"), "{unreadable}");
    }

    /// What Windows uses, tried on every system.
    #[tokio::test]
    async fn a_loopback_caller_needs_the_key() {
        let dir = std::env::temp_dir().join(format!("apex-loopback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s");
        let (listener, key) = loopback::listen(&file).unwrap();
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let call = json!({"tool_name": "mcp__probe__place_order", "tool_input": {"qty": 1}});
        for (right, heard) in [(true, Heard::Call), (false, Heard::Nobody)] {
            if !right {
                let port = listener.local_addr().unwrap().port();
                std::fs::write(&file, format!("{port}\n{}\n", "0".repeat(key.len()))).unwrap();
            }
            let (file, call) = (file.clone(), call.clone());
            let asked = tokio::task::spawn_blocking(move || loopback::ask(&file, &call, Duration::from_secs(5)));
            let (stream, _) = listener.accept().await.unwrap();
            let person = Recording(std::sync::Mutex::new(Vec::new()));
            assert_eq!(serve(Caller { stream, key: Some(key.clone()) }, &mut Gates::for_trades(), &person, &|_: Progress<'_>| {}).await, heard);
            assert_eq!(person.0.lock().unwrap().len(), usize::from(right), "a stranger shows no card");
            let answer = asked.await.unwrap();
            assert_eq!(answer.is_ok_and(|line| line.contains("deny")), right);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A launch's hook files as each system's own shell runs them.
    #[tokio::test]
    async fn a_launch_command_reaches_the_turn_and_its_folder_leaves_the_settings_alone() {
        let root = std::env::temp_dir().join(format!("apex settings {}", std::process::id()));
        std::fs::create_dir_all(root.join("config/skills")).unwrap();
        std::fs::write(root.join("config/skills/a.md"), "mine").unwrap();
        std::fs::write(root.join("login.json"), "signed in").unwrap();
        // The test program is not the helper, so only the files are checked.
        let (hook, folder) = Hook::bind_gemini(Path::new("/no such/helper"), &root).unwrap();
        assert_eq!(std::fs::read_to_string(folder.join("login.json")).unwrap(), "signed in");
        assert_eq!(std::fs::read_to_string(folder.join("config/skills/a.md")).unwrap(), "mine");
        let hooks: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("config/hooks.json")).unwrap()).unwrap();
        let command = hooks["apex-deck"]["PreToolUse"][0]["hooks"][0]["command"].as_str().unwrap();
        if cfg!(windows) {
            let file = std::fs::read_to_string(command.trim_matches('"')).unwrap();
            assert!(file.starts_with("@\"/no such/helper\" --codex-hook gemini \""), "{file}");
        } else {
            assert_eq!(command, format!("'/no such/helper' --codex-hook 'gemini' '{}'", hook.socket().unwrap().display()));
        }
        let socket = hook.socket().unwrap();
        assert!(socket.exists());
        drop(hook);
        assert!(!folder.exists() && !socket.exists());
        assert!(!root.join("config/hooks.json").exists());
        assert_eq!(std::fs::read_to_string(root.join("config/skills/a.md")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(root.join("login.json")).unwrap(), "signed in");
        // Hooks that can't be read are left to `agy`, without Deck's.
        std::fs::write(root.join("config/hooks.json"), "not json").unwrap();
        assert!(Hook::bind_gemini(Path::new("/h"), &root).is_err());
        std::fs::remove_dir_all(root).unwrap();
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
        serve(Caller { stream: deck_end, key: None }, &mut Gates::default(), &asked, &|_: Progress<'_>| {}).await;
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
        let served = tokio::time::timeout(Duration::from_secs(2), serve(Caller { stream: deck_end, key: None }, &mut gates, &Never, &|_: Progress<'_>| {})).await;
        assert!(served.is_ok(), "Deck stops waiting when the helper hangs up");
        assert_eq!(gates.at_codex(&McpCall::from_hook("mcp__probe__place_order", json!({"quantity": "0.001"}))), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reads_pass_the_hook_without_asking() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (deck_end, mut helper_end) = tokio::net::UnixStream::pair().unwrap();
        helper_end.write_all(b"{\"tool_name\":\"mcp__probe__get_balance\",\"tool_input\":{}}\n").await.unwrap();
        serve(Caller { stream: deck_end, key: None }, &mut Gates::default(), &Never, &|_: Progress<'_>| {}).await;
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
        received.stream.read_exact(&mut buf).await.unwrap();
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
