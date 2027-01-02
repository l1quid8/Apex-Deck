//! One chat turn through Codex's app server.
//!
//! `codex exec` can print events, but it only hands over each message once
//! it is complete. The app server (`codex app-server`) is what Codex's own
//! interfaces use: a program that takes requests on standard input and
//! reports on standard output, one JSON message per line, including the
//! reply piece by piece as it is written.
//!
//! A turn is a short conversation with it:
//!
//! 1. `initialize`, answered with details of the server.
//! 2. `thread/start` with the model, folder and access level, answered with
//!    a thread id.
//! 3. `turn/start` with the prompt. From here the server sends
//!    notifications until `turn/completed`.
//!
//! Room participants can keep their app server and ephemeral thread for
//! compatible turns. Other callers close both after a single reply.
//!
//! MCP approvals require this two-way path. If it cannot be started, the
//! turn is refused rather than falling back to an unprotected exec turn.

//!
//! Deck's hook (`codex_hook.rs`) asks about every MCP call. Without it the
//! turn first lists every MCP tool to set "prompt" on each (`mcp.rs`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use apex_core::{
    Access, ActionKind, Answer, Approver, Decision, PlanUsage, Progress, ProgressSink,
    ProposedAction, Question, QuestionOption, Reply,
};
use futures::FutureExt;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};
use crate::owned_process::{OwnedChild, Registry};

use crate::claude_session::{helpers_line, HELPER_HEARTBEAT, HELPER_LIMIT};
use crate::codex_hook::{
    hook_state, hooks_list, next_call, serve, trust_edit, Gates, Hook, HookState, McpCall,
};
use crate::events::{codex_plan, codex_reset_credits, EventReader, OutputFormat};
use crate::report;

/// How long the server may take to answer a setup request.
const SETUP_TIMEOUT: Duration = Duration::from_secs(20);

/// How long to wait for the plan's limits after a turn. They are a nicety,
/// so the turn does not wait on them for long.
const LIMITS_TIMEOUT: Duration = Duration::from_secs(5);

/// How Deck starts the server. The plan tool is off unless asked for, and
/// without it Codex sends no `turn/plan/updated`, so no to-do list.
pub(crate) const ARGS: &[&str] = &["app-server", "-c", "tools.update_plan.enabled=true"];

/// Codex 0.166 accepts MCP configuration at launch or thread start. Its
/// turn/start protocol cannot replace a relay environment or hook socket.
pub(crate) fn can_retain(has_hook: bool, has_code_mode: bool) -> bool {
    !has_hook && !has_code_mode
}

/// What a turn needs besides the prompt.
pub(crate) struct Turn<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// Codex's service tier, from `presets::codex_service_tier`. `None`
    /// keeps the person's config.toml choice.
    pub service_tier: Option<&'static str>,
    pub access: Access,
    /// True only for a child launched inside Deck's Linux jail.
    pub external_sandbox: bool,
    pub cwd: Option<String>,
    /// Start Codex in its planning mode, where it asks the person questions
    /// and changes nothing.
    pub plan: bool,
    pub mcp_disabled: bool,
    pub tools_disabled: bool,
    pub trusted_computer: bool,
}

/// Why a turn through the app server did not produce a reply.
pub(crate) enum TurnError {
    /// The server could not be used at all. Nothing was asked of the model,
    /// so it is safe to try another way.
    Unavailable(String),
    /// The turn started and failed.
    Failed(String),
    CleanupIncomplete(String),
}

fn sandbox(access: Access) -> &'static str {
    match access {
        Access::Read => "read-only",
        Access::Ask | Access::Edits => "workspace-write",
        Access::Full => "danger-full-access",
    }
}

/// When Codex stops to ask. "untrusted" asks before every edit and every
/// command it does not know to be harmless. Other access levels keep MCP
/// elicitation enabled without asking for local sandbox escalations.
fn approval_policy(access: Access) -> Value {
    match access {
        Access::Ask => json!("untrusted"),
        Access::Read | Access::Edits | Access::Full => json!({"granular": {
            "mcp_elicitations": true, "rules": false, "sandbox_approval": false
        }}),
    }
}

/// What the server is asking permission for, if it is something a person
/// can be asked. `reader` has the edits announced so far, which is where
/// the content of a proposed edit comes from.
pub(crate) fn proposal(
    method: &str,
    params: &Value,
    reader: &EventReader,
) -> Option<ProposedAction> {
    let reason = params["reason"]
        .as_str()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    match method {
        "item/commandExecution/requestApproval" => {
            let command = params["command"].as_str().unwrap_or("(command not given)");
            // The reason goes in the title. An Always allow rule matches a
            // command's detail, so it then covers this command whatever
            // Codex says about it, and never a different command.
            let title = match reason {
                Some(reason) => format!(
                    "Run a command · {}",
                    reason.split_whitespace().collect::<Vec<_>>().join(" ")
                ),
                None => "Run a command".to_string(),
            };
            Some(ProposedAction {
                kind: ActionKind::Command,
                title,
                detail: command.to_string(),
                expires_at: None,
                risky: false,
                every_time: false,
            })
        }
        "item/fileChange/requestApproval" => {
            let (title, detail) = params["itemId"]
                .as_str()
                .and_then(|item| reader.pending_edit(item))
                .unwrap_or_else(|| {
                    (
                        "Edit files".to_string(),
                        reason.unwrap_or("The edit was not described.").to_string(),
                    )
                });
            Some(ProposedAction {
                kind: ActionKind::Edit,
                title,
                detail,
                expires_at: None,
                risky: false,
                every_time: false,
            })
        }
        _ => None,
    }
}

pub(crate) fn approval_response(id: &Value, decision: Decision) -> Value {
    let decision = match decision {
        Decision::Approve | Decision::ApproveAlways => "accept",
        // The edit or command is skipped and the turn carries on.
        Decision::Reject => "decline",
    };
    json!({ "id": id, "result": { "decision": decision } })
}

/// MCP approval is an elicitation, not a command approval. "Always allow"
/// for a question of its own, such as control of an app, tells Codex to
/// remember the choice for its session only. A live session retires after
/// this turn, leaving Deck in charge of future approvals. A tool call is
/// never remembered there: see `call_decision`.
fn mcp_response(id: &Value, decision: Decision) -> Value {
    let mut result = json!({"action": if decision.approved() {"accept"} else {"decline"},
        "content": if decision.approved() {json!({})} else {Value::Null}});
    if decision == Decision::ApproveAlways {
        result["_meta"] = json!({"persist": "session"});
    }
    json!({"id":id,"result":result})
}

/// What Codex is told about one tool call. It would remember "Always allow"
/// for the tool, whatever its next inputs, and let a trade through unasked.
/// So it only ever hears "this once", and Deck's own saved rule answers the
/// next call that isn't a trade.
fn call_decision(decision: Decision) -> Decision {
    match decision {
        Decision::ApproveAlways => Decision::Approve,
        other => other,
    }
}

/// Bind the CLI's approval to the exact in-flight call, never its prose
/// description or a display-name summary. Ambiguous or missing calls reject.
fn mcp_call(params: &Value, pending: &HashMap<String, Value>) -> Option<McpCall> {
    if params["_meta"]["codex_approval_kind"] != "mcp_tool_call" {
        return None;
    }
    let server = params["serverName"].as_str()?;
    let arguments = params["_meta"].get("tool_params")?;
    let mut matches = pending
        .values()
        .filter(|item| item["server"] == server && &item["arguments"] == arguments);
    let item = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(McpCall {
        server: server.to_string(),
        tool: item["tool"].as_str()?.to_string(),
        arguments: arguments.clone(),
        expires_at: None,
    })
}

/// A server's own question that is not a tool call, such as Computer Use
/// asking to control an app. It is shown only when it can be answered with
/// a bare accept: a form that asks for nothing required. Computer Use tags
/// its nested app permission as a tool call, but its app arguments differ
/// from the enclosing JavaScript call. It must get a separate human decision,
/// never reuse the hook's decision. Browser uploads likewise need their own
/// origin-scoped human decision. Other unmatched tool approvals reject.
fn mcp_question(params: &Value) -> Option<ProposedAction> {
    let meta = &params["_meta"];
    let mut upload = false;
    let target = if meta["codex_approval_kind"] == "mcp_tool_call" {
        match meta["connector_id"].as_str()? {
            "computer-use" => Some(format!("App: {}", meta["tool_params"]["app"]
                .as_str().filter(|app| !app.trim().is_empty())?)),
            "browser-use" if meta["tool_name"] == "upload_browser_files"
                && meta["file_transfer"] == "upload" => {
                let origin = meta["tool_params"]["origin"].as_str()?;
                let url = reqwest::Url::parse(origin).ok()?;
                // Accept only a canonical web origin, bound to both metadata fields.
                if !matches!(url.scheme(), "https" | "http")
                    || url.origin().ascii_serialization() != origin
                    || meta["origin"] != origin {
                    return None;
                }
                upload = true;
                Some(format!("Upload destination: {origin}"))
            }
            _ => return None,
        }
    } else {
        None
    };
    if !matches!(params["mode"].as_str(), None | Some("form")) || params.get("url").is_some() {
        return None;
    }
    let schema = &params["requestedSchema"];
    if schema["required"]
        .as_array()
        .is_some_and(|required| !required.is_empty())
    {
        return None;
    }
    let server = params["serverName"]
        .as_str()
        .filter(|name| !name.is_empty())?;
    let message = params["message"]
        .as_str()
        .filter(|text| !text.trim().is_empty())?;
    if !upload && crate::mcp::is_computer_server(server) {
        return Some(ProposedAction {kind:ActionKind::Other,title:"Unified Computer Use asks permission".into(),detail:String::new(),expires_at:None,risky:high_risk(params), every_time: false});
    }
    let detail = match target {
        Some(target) => format!("{message}\n\n{target}\nRequested by: {server}"),
        None => message.to_string(),
    };
    Some(ProposedAction {
        kind: ActionKind::Other,
        title: format!("{server} asks permission"),
        detail,
        expires_at: None,
        risky: upload || high_risk(params),
        every_time: false,
    })
}

/// Codex marks some approval requests `riskLevel: "high"` in their `_meta`.
fn high_risk(params: &Value) -> bool {
    params["_meta"]["riskLevel"] == "high"
}

/// The card for an in-flight MCP call Codex asked about: risky when the
/// tool's name says so or Codex marks the request high risk.
fn call_action(call: &McpCall, params: &Value) -> ProposedAction {
    let mut action = call.action();
    action.risky |= high_risk(params);
    action
}

/// Request ids for the hook check, clear of the others.
const HOOKS_LIST: u64 = 120;
const TRUST_WRITE: u64 = 121;
const HOOKS_RELIST: u64 = 122;

/// Send one setup request and wait for its answer.
async fn request(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
    message: &Value,
) -> Result<Value, String> {
    send(stdin, message)
        .await
        .map_err(|e| format!("the app server went away: {e}"))?;
    answer(lines, message["id"].as_u64().unwrap_or_default()).await
}

/// Make sure Codex will run Deck's hook this turn, trusting it when it is
/// new or the app has moved. False means the turn uses the inventory
/// policy instead: a Codex without hooks, hooks switched off, or trust
/// that did not take.
async fn hook_ready(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
    cwd: Option<&str>,
    command: &str,
    on_progress: ProgressSink<'_>,
) -> bool {
    let hash = match request(stdin, lines, &hooks_list(HOOKS_LIST, cwd))
        .await
        .map(|listed| hook_state(&listed, command))
    {
        Ok(HookState::Trusted) => return true,
        Ok(HookState::Untrusted { hash }) => hash,
        Ok(HookState::Missing) => {
            eprintln!(
                "[apex-deck] Codex did not list Deck's approval hook; using the MCP inventory"
            );
            return false;
        }
        Err(why) => {
            eprintln!("[apex-deck] Codex hooks unavailable ({why}); using the MCP inventory");
            return false;
        }
    };
    on_progress(Progress::Activity(
        "Turning on Apex Deck's approval hook in Codex",
    ));
    if let Err(why) = request(stdin, lines, &trust_edit(TRUST_WRITE, &hash)).await {
        eprintln!(
            "[apex-deck] couldn't trust Deck's approval hook ({why}); using the MCP inventory"
        );
        return false;
    }
    let listed = request(stdin, lines, &hooks_list(HOOKS_RELIST, cwd)).await;
    let trusted = matches!(
        listed.map(|listed| hook_state(&listed, command)),
        Ok(HookState::Trusted)
    );
    if !trusted {
        eprintln!("[apex-deck] Deck's approval hook is still not trusted; using the MCP inventory");
    }
    trusted
}

/// The approval policy for every MCP tool, and the names for the `!` menu.
/// Plugins only feed the menu, so they are asked for alongside the first
/// inventory page and a failure there does not stop the turn.
async fn mcp_inventory(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
    full_inventory: bool,
    refresh: Option<(&str, u64)>,
) -> Result<
    (
        Value,
        Result<Vec<apex_core::server_request::ToolServer>, String>,
        Vec<Value>,
    ),
    String,
> {
    let first = refresh.map_or(10, |(_, first)| first);
    let plugins_id = first + 100;
    send(
        stdin,
        &json!({"id":plugins_id,"method":"plugin/list","params":{}}),
    )
    .await
    .map_err(|_| "Couldn't list Codex MCP servers".to_string())?;
    let mut plugins = Err("no answer".to_string());
    let mut servers = Vec::new();
    let mut cursor = Value::Null;
    let mut cursors = std::collections::HashSet::new();
    for page in 0..100u64 {
        let id = first + page;
        let mut params = json!({"limit":100, "cursor":cursor});
        if !full_inventory { params["detail"] = json!("toolsAndAuthOnly"); }
        send(
            stdin,
            &json!({"id":id,"method":"mcpServerStatus/list", "params":params}),
        )
        .await
        .map_err(|_| "Couldn't list Codex MCP servers".to_string())?;
        let with_plugins = [id, plugins_id];
        let mut replies = answers(
            lines,
            if page == 0 {
                &with_plugins
            } else {
                &with_plugins[..1]
            },
            SETUP_TIMEOUT,
            refresh.map(|(thread, _)| thread),
        )
        .await;
        if page == 0 {
            plugins = replies.pop().expect("one answer per request");
        }
        let result = replies
            .pop()
            .expect("one answer per request")
            .map_err(|_| "Couldn't list Codex MCP servers; this turn did not run.".to_string())?;
        let data = result["data"]
            .as_array()
            .ok_or("Codex MCP inventory had no server list")?;
        servers.extend(data.iter().cloned());
        cursor = result["nextCursor"].clone();
        if cursor.is_null() {
            let policy = crate::mcp::codex_policy(&servers)?;
            let menu = plugins
                .map(|plugins| crate::mcp::menu_names(&servers, &plugins))
                .map_err(|e| format!("Couldn't list Codex plugins: {e}"));
            return Ok((policy, menu, servers));
        }
        if !cursor.is_string() || !cursors.insert(cursor.to_string()) {
            return Err("Invalid Codex MCP inventory cursor".into());
        }
    }
    Err("Codex MCP inventory exceeded its page limit".into())
}

/// Disabled servers can remain in the status response, but none may expose
/// tools or resources. Missing or unknown inventory shapes fail closed.
fn isolated_mcp_inventory(servers: &[Value], computer: bool) -> bool {
    servers.iter().all(|server| {
        (computer && server["name"].as_str() == Some(crate::computer::SERVER)) || server["tools"].as_object().is_some_and(|tools| tools.is_empty())
            && ["resources", "resourceTemplates"].iter().all(|field| {
                server.get(*field).is_some_and(|value| value.as_array().is_some_and(|values| values.is_empty()))
            })
    })
}

pub(crate) fn thread_start(turn: &Turn<'_>) -> Value {
    let mut params = json!({
        "approvalPolicy": approval_policy(turn.access),
        "sandbox": sandbox(turn.access),
        // Deck owns the transcript, including when this thread spans turns.
        "ephemeral": true,
    });
    if turn.tools_disabled {
        params["developerInstructions"] = json!(if turn.trusted_computer {
            "Answer as the assistant defined in the supplied conversation. The only tools here are the apex-computer MCP tools; no shell, file, web or subagent tools are available. Other task execution belongs to the host approval workflow."
        } else {
            "Answer as the assistant defined in the supplied conversation. This is a text-only conversation: no tools or subagents are available. Task execution belongs to the host approval workflow."
        });
    }
    if let Some(tier) = turn.service_tier {
        params["serviceTier"] = json!(tier);
    }
    if let Some(model) = turn.model {
        params["model"] = json!(model);
    }
    if let Some(cwd) = &turn.cwd {
        params["cwd"] = json!(cwd);
    }
    json!({ "method": "thread/start", "id": 1, "params": params })
}

#[cfg(test)]
pub(crate) fn turn_start(thread: &str, prompt: &str, effort: Option<&str>) -> Value {
    turn_start_with(thread, prompt, effort, None)
}

/// `turn/start`, in Codex's planning mode when `plan_model` names the model
/// to plan with. Planning mode is the only mode in which Codex asks the
/// person questions, and in it Codex changes nothing (probe notes,
/// 2026-10-06). The field is experimental and absent from Codex's schema.
pub(crate) fn turn_start_with(
    thread: &str,
    prompt: &str,
    effort: Option<&str>,
    plan_model: Option<&str>,
) -> Value {
    let mut params = json!({ "threadId": thread, "input": [{ "type": "text", "text": prompt }] });
    if let Some(effort) = effort {
        params["effort"] = json!(effort);
    }
    if let Some(model) = plan_model {
        params["collaborationMode"] = json!({ "mode": "plan", "settings": { "model": model } });
    }
    json!({ "method": "turn/start", "id": 2, "params": params })
}

fn execution_start(turn: &Turn<'_>, thread: &str, prompt: &str, plan_model: Option<&str>, stop_on_approval: bool) -> Value {
    let mut message = turn_start_with(thread, prompt, turn.effort, plan_model);
    if stop_on_approval && turn.access == Access::Read {
        // Surface restricted operations to the rejecting print approver.
        message["params"]["approvalPolicy"] = json!("untrusted");
    }
    if turn.external_sandbox && matches!(turn.access, Access::Ask | Access::Edits) {
        // Deck already confines this child with namespaces, mounts, seccomp
        // and its network proxy. Codex's nested bwrap cannot create another
        // namespace there; it fails and asks to retry the same command.
        // ExternalSandbox skips only that nested sandbox, not Ask approvals.
        message["params"]["sandboxPolicy"] = json!({
            "type": "externalSandbox", "networkAccess": "enabled"
        });
    }
    message
}

/// The message for the follow-up turn once the helpers are done. Codex
/// tells the thread when a helper finishes but does not start a turn by
/// itself (probed 2026-10-08), so without this their findings are lost.
fn follow_up_prompt(gave_up: bool) -> &'static str {
    if gave_up {
        "Some of your helper agents are still working after 30 minutes. Report what the finished ones found, and say which ones did not finish."
    } else {
        "Your helper agents have finished. Report what they found."
    }
}

/// Codex's ask-the-user request (`item/tool/requestUserInput`), as
/// questions for the person.
pub(crate) fn codex_questions(params: &Value) -> Vec<Question> {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    params["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| Question {
            header: text(&q["header"]),
            question: text(&q["question"]),
            options: q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| QuestionOption {
                    label: text(&o["label"]),
                    description: text(&o["description"]),
                })
                .collect(),
            multi_select: false,
        })
        .collect()
}

/// The reply: each question's answers under its id. A skip answers nothing.
pub(crate) fn codex_answer(id: &Value, params: &Value, answer: Answer) -> Value {
    let mut answers = serde_json::Map::new();
    if let Answer::Answered(chosen) = answer {
        for (question, picked) in params["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(chosen)
        {
            if let Some(key) = question["id"].as_str() {
                answers.insert(key.to_string(), json!({ "answers": picked }));
            }
        }
    }
    json!({ "id": id, "result": { "answers": answers } })
}

/// Ask for the account's plan limits. It costs no quota.
pub(crate) fn rate_limits_read(id: u64) -> Value {
    json!({ "method": "account/rateLimits/read", "id": id })
}

async fn send(stdin: &mut ChildStdin, message: &Value) -> std::io::Result<()> {
    let mut line = message.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await
}

/// Read until the answer to request `id` arrives. Notifications that come
/// first are passed over; none of them matter before the turn starts.
async fn answer(lines: &mut Lines<BufReader<ChildStdout>>, id: u64) -> Result<Value, String> {
    answer_within(lines, id, SETUP_TIMEOUT).await
}

async fn answer_within(
    lines: &mut Lines<BufReader<ChildStdout>>,
    id: u64,
    limit: Duration,
) -> Result<Value, String> {
    answers(lines, &[id], limit, None)
        .await
        .pop()
        .expect("one answer per request")
}

/// Read until every request in `ids` is answered, giving one result per id
/// in the same order. The server works on requests side by side, so ones
/// sent together can be answered in any order.
async fn answers(
    lines: &mut Lines<BufReader<ChildStdout>>,
    ids: &[u64],
    limit: Duration,
    idle_thread: Option<&str>,
) -> Vec<Result<Value, String>> {
    let mut got: Vec<Option<Result<Value, String>>> = vec![None; ids.len()];
    let wait = async {
        while got.iter().any(Option::is_none) {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if idle_thread.is_some_and(|thread| idle_invalidates(&line, thread)) {
                        // Invalidate even slots filled before this notification.
                        got.fill(None);
                        return Err("Codex changed while idle".to_string());
                    }
                    let Ok(message) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if message.get("method").is_some() {
                        continue;
                    }
                    let Some(slot) = message["id"]
                        .as_u64()
                        .and_then(|id| ids.iter().position(|&want| want == id))
                    else {
                        continue;
                    };
                    got[slot] = Some(match message.get("error") {
                        Some(error) => Err(error["message"]
                            .as_str()
                            .unwrap_or("request refused")
                            .to_string()),
                        None => Ok(message["result"].clone()),
                    });
                }
                Ok(None) => return Err("it stopped before answering".to_string()),
                Err(e) => return Err(format!("its output could not be read: {e}")),
            }
        }
        Ok(())
    };
    let why = match tokio::time::timeout(limit, wait).await {
        Ok(ended) => ended.err(),
        Err(_) => Some(format!("no answer within {} seconds", limit.as_secs())),
    };
    got.into_iter()
        .map(|slot| slot.unwrap_or_else(|| Err(why.clone().unwrap_or_default())))
        .collect()
}

/// Run one turn. `child` must have been started with `ARGS` and all three
/// standard streams piped.
#[cfg(test)]
pub(crate) async fn run(
    child: OwnedChild,
    turn: Turn<'_>,
    prompt: &str,
    on_progress: ProgressSink<'_>,
    approver: &dyn Approver,
    hook: Option<&Hook>,
) -> Result<Reply, TurnError> {
    run_with_images(child, turn, prompt, on_progress, approver, hook, &[]).await
}

pub(crate) async fn run_with_images(
    child: OwnedChild,
    turn: Turn<'_>,
    prompt: &str,
    on_progress: ProgressSink<'_>,
    approver: &dyn Approver,
    hook: Option<&Hook>,
    images: &[crate::attachments::Image],
) -> Result<Reply, TurnError> {
    let mut session = CodexLive::start(child, &turn, hook, on_progress).await?;
    let result = session
        .turn(&turn, prompt, on_progress, approver, hook, images)
        .await;
    session.close().await?;
    result
}

struct TurnApprover<'a> {
    inner: &'a dyn Approver,
    always: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl Approver for TurnApprover<'_> {
    fn read_only_review(&self) -> bool { self.inner.read_only_review() }
    fn stop_on_approval(&self) -> bool { self.inner.stop_on_approval() }
    fn print_scope(&self) -> Option<&apex_core::PrintScope> { self.inner.print_scope() }
    fn stopped(&self) -> bool { self.inner.stopped() }

    fn access_denied(&self, action: ProposedAction) {
        self.inner.access_denied(action);
    }

    async fn decide(&self, action: ProposedAction) -> Decision {
        let decision = self.inner.decide(action).await;
        if decision == Decision::ApproveAlways {
            self.always
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        decision
    }

    async fn ask(&self, questions: Vec<Question>) -> Answer {
        self.inner.ask(questions).await
    }
}

/// Thread totals are cumulative across turns; a missing observation makes
/// just that counter's next delta unknown.
struct UsageBaseline {
    input: Option<u64>,
    output: Option<u64>,
    cached: Option<u64>,
}

impl UsageBaseline {
    fn delta(previous: &mut Option<u64>, current: Option<u64>) -> Option<u64> {
        let old = std::mem::replace(previous, current)?;
        current?.checked_sub(old)
    }
}

pub(crate) struct CodexLive {
    io: AppServer,
    thread: String,
    default_model: Option<String>,
    menu: Option<Vec<apex_core::server_request::ToolServer>>,
    tool_catalog: Vec<Value>,
    next_id: u64,
    baseline: UsageBaseline,
    reusable: bool,
}

impl CodexLive {
    pub(crate) async fn start(
        child: OwnedChild,
        turn: &Turn<'_>,
        hook: Option<&Hook>,
        on_progress: ProgressSink<'_>,
    ) -> Result<Self, TurnError> {
        let mut io = AppServer::start(child)
            .await
            .map_err(TurnError::Unavailable)?;
        let stdin = &mut io.stdin;
        let lines = &mut io.lines;
        let unavailable =
            |what: &str, why: String| TurnError::Unavailable(format!("{what}: {why}"));
        let mut cached_menu = None;
        let hooked = match hook.filter(|_| !turn.mcp_disabled) {
            Some(hook) => {
                hook_ready(
                    stdin,
                    lines,
                    turn.cwd.as_deref(),
                    &hook.command,
                    on_progress,
                )
                .await
            }
            None => false,
        };
        let mut tool_catalog = Vec::new();
        let policy = if hooked {
            // The hook asks about every MCP call, so no tool list is needed.
            crate::mcp::base_policy()
        } else {
            on_progress(Progress::Activity("Checking MCP tool approval policies"));
            let (policy, menu, catalog) = mcp_inventory(stdin, lines, turn.mcp_disabled, None)
                .await
                .map_err(TurnError::Failed)?;
            if turn.mcp_disabled && !isolated_mcp_inventory(&catalog, turn.trusted_computer) {
                return Err(TurnError::Failed(
                    "Codex still exposes MCP servers after isolation; gateway turn refused.".into(),
                ));
            }
            tool_catalog = catalog;
            // Without the plugins the list would be short, so keep the last one.
            cached_menu = menu.ok();
            policy
        };
        // Thread start is bookkeeping on every turn. The chat already says
        // Thinking until Codex reports a real step, so this is not announced.
        let mut start = thread_start(turn);
        if !hooked && turn.access == Access::Full && !turn.tools_disabled {
            // Deck still has to see a command that may trade.
            start["params"]["approvalPolicy"] = json!("untrusted");
        }
        let mut policy = policy;
        if turn.tools_disabled {
            for key in [
                "features.shell_tool",
                "features.unified_exec",
                "features.multi_agent",
                "features.plugins",
                "features.remote_plugin",
                "features.apps",
                "features.image_generation",
                "features.view_image",
                "tools.update_plan.enabled",
            ] {
                policy[key] = json!(false);
            }
            policy["web_search"] = json!("disabled");
        }
        start["params"]["config"] = policy;
        send(stdin, &start)
            .await
            .map_err(|e| unavailable("the app server went away", e.to_string()))?;
        let started = answer(lines, 1)
            .await
            .map_err(|e| unavailable("could not start a thread", e))?;
        let Some(thread) = started["thread"]["id"].as_str() else {
            return Err(unavailable(
                "could not start a thread",
                "no thread id in the answer".to_string(),
            ));
        };

        Ok(Self {
            io,
            thread: thread.to_owned(),
            default_model: started["model"].as_str().map(str::to_owned),
            menu: cached_menu,
            tool_catalog,
            next_id: 2,
            reusable: true,
            baseline: UsageBaseline {
                input: Some(0),
                output: Some(0),
                cached: Some(0),
            },
        })
    }

    pub(crate) fn is_alive(&mut self) -> bool {
        if !self.reusable || !matches!(self.io.child.try_wait(), Ok(None)) {
            return false;
        }
        // next_line is cancellation-safe, including when only part of a
        // notification is available. Leave that part in the same buffer.
        for _ in 0..256 {
            match self.io.lines.next_line().now_or_never() {
                None => return true,
                Some(Ok(Some(line))) if !idle_invalidates(&line, &self.thread) => {}
                _ => break,
            }
        }
        self.reusable = false;
        false
    }

    pub(crate) fn terminate_now(&mut self) {
        self.reusable = false;
        self.io.child.signal_tree_kill();
    }

    pub(crate) async fn close(self) -> Result<(), TurnError> {
        self.io
            .finish()
            .await
            .map_err(|e| TurnError::CleanupIncomplete(format!("worker cleanup failed: {e}")))
    }

    pub(crate) async fn turn(
        &mut self,
        turn: &Turn<'_>,
        prompt: &str,
        on_progress: ProgressSink<'_>,
        approver: &dyn Approver,
        hook: Option<&Hook>,
        images: &[crate::attachments::Image],
    ) -> Result<Reply, TurnError> {
        let continued = self.next_id != 2;
        if !self.reusable
            || (continued && (!self.is_alive() || next_call(hook).now_or_never().is_some()))
        {
            self.reusable = false;
            return Err(TurnError::Unavailable(
                "Codex thread is no longer reusable".into(),
            ));
        }
        // Cancellation, an early return, or a partial write poisons this thread.
        self.reusable = false;
        let approvals = TurnApprover {
            inner: approver,
            always: false.into(),
        };
        let approver: &dyn Approver = &approvals;
        let stdin = &mut self.io.stdin;
        let lines = &mut self.io.lines;
        let thread = self.thread.as_str();
        if continued {
            // The thread's approval policy was compiled from its startup
            // inventory. Recheck the provider's actual catalog before sending
            // the tail, including when a formerly empty server gained tools.
            let first = self.next_id.max(123);
            self.next_id = first + 101;
            let (_, menu, catalog) =
                mcp_inventory(stdin, lines, turn.mcp_disabled, Some((thread, first)))
                    .await
                    .map_err(TurnError::Unavailable)?;
            if catalog != self.tool_catalog {
                return Err(TurnError::Unavailable(
                    "Codex MCP catalog changed since the previous turn".into(),
                ));
            }
            if let Ok(menu) = menu {
                self.menu = Some(menu);
            }
        }
        let tool_catalog = &self.tool_catalog;
        if let Some(menu) = &self.menu {
            on_progress(Progress::ToolServers(menu));
        }
        // From here the model is being asked, so failures are final.
        // Planning mode needs a model name; Codex's own default is in the
        // answer. Without one the turn still runs read-only with the planning
        // instruction, just without Codex's own planning mode.
        let plan_model = if turn.plan {
            turn.model.or(self.default_model.as_deref())
        } else {
            None
        };
        let start = |prompt: &str| execution_start(turn, thread, prompt, plan_model, approver.stop_on_approval());
        let mut message = start(prompt);
        let mut active_turn_id: Option<String> = None;
        let mut completed_cleanly = false;
        let mut request_id = take_turn_id(&mut self.next_id);
        message["id"] = json!(request_id);
        message["params"]["input"] = crate::attachments::codex_input(prompt, images);
        send(stdin, &message)
            .await
            .map_err(|e| TurnError::Failed(format!("could not send the message: {e}")))?;

        let mut reader = EventReader::new(OutputFormat::CodexServer, turn.cwd.clone());
        reader.own_thread(thread);
        let mut pending_mcp = HashMap::new();
        let mut gates = Gates::default().with_computer(turn.trusted_computer);
        let mut listening = hook;
        // Set once the reply is written but helper agents it started are still
        // working. The server must stay open for them to finish, and then a
        // follow-up turn passes on what they found.
        let mut waiting_since: Option<Instant> = None;
        let mut first_wait: Option<Instant> = None;
        let mut gave_up = false;
        let mut follow_ups = 0;
        loop {
            if reader.turn_over() {
                let working = reader.helpers();
                match waiting_since {
                    None if working == 0 || reader.failed() || gave_up => break,
                    None => {
                        let since = Instant::now();
                        waiting_since = Some(since);
                        on_progress(Progress::Activity(&helpers_line(
                            working,
                            first_wait.get_or_insert(since).elapsed(),
                        )));
                    }
                    Some(_)
                        if working == 0
                            || first_wait.is_some_and(|first| first.elapsed() >= HELPER_LIMIT) =>
                    {
                        gave_up = working > 0;
                        waiting_since = None;
                        follow_ups += 1;
                        let mut nudge =
                            start(follow_up_prompt(gave_up));
                        completed_cleanly = false;
                        active_turn_id = None;
                        request_id = take_turn_id(&mut self.next_id);
                        nudge["id"] = json!(request_id);
                        if send(stdin, &nudge).await.is_err() {
                            break;
                        }
                        reader.await_follow_up();
                        on_progress(Progress::Activity(&helpers_line(0, Duration::ZERO)));
                        continue;
                    }
                    Some(_) => {}
                }
            }
            // While helpers work, wake now and then to refresh the work line,
            // which also keeps the turn's silence limit from stopping it.
            let heartbeat = first_wait
                .filter(|_| waiting_since.is_some())
                .map(|first| HELPER_HEARTBEAT.min(HELPER_LIMIT.saturating_sub(first.elapsed())));
            let next = tokio::select! {
                next = lines.next_line() => next,
                _ = tokio::time::sleep(heartbeat.unwrap_or_default()), if heartbeat.is_some() => {
                    let waited = first_wait.map_or(Duration::ZERO, |first| first.elapsed());
                    on_progress(Progress::Activity(&helpers_line(reader.helpers(), waited)));
                    continue;
                }
                call = next_call(listening) => {
                    match call {
                        Ok(caller) => { serve(caller, &mut gates, approver, on_progress).await; }
                        Err(e) => {
                            eprintln!("[apex-deck] Codex approval hook stopped listening: {e}");
                            listening = None;
                        }
                    }
                    continue;
                }
            };
            let line = match next {
                Ok(Some(line)) => line,
                // A reply already written stands even if the server goes away
                // while its helpers work.
                Ok(None) if follow_ups > 0 || waiting_since.is_some() => break,
                Ok(None) => return Err(TurnError::Failed(ended_early(reader))),
                Err(_) if follow_ups > 0 || waiting_since.is_some() => break,
                Err(e) => return Err(TurnError::Failed(format!("reading output failed: {e}"))),
            };
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                let params = &message["params"];
                let own_thread = params["threadId"].as_str().is_none_or(|id| id == thread);
                if continued
                    && message.get("id").is_some()
                    && message.get("method").is_some()
                    && !request_for_turn(params, thread, active_turn_id.as_deref())
                {
                    return Err(TurnError::Failed(
                        "Codex requested approval outside the active turn".into(),
                    ));
                }
                if continued
                    && message.get("id").is_none()
                    && message["method"].as_str().is_some_and(inventory_changed)
                {
                    return Err(TurnError::Failed(
                        "Codex MCP configuration changed during the active turn".into(),
                    ));
                }
                if own_thread {
                    let event_turn = params["turnId"]
                        .as_str()
                        .or_else(|| params["turn"]["id"].as_str());
                    if continued && active_turn_id.is_none() && idle_invalidates(&line, thread) {
                        return Err(TurnError::Failed(
                            "Codex emitted activity before acknowledging this turn".into(),
                        ));
                    }
                    if let Some(id) = event_turn {
                        if active_turn_id.as_deref().is_some_and(|active| active != id) {
                            return Err(TurnError::Failed(
                                "Codex emitted activity outside the requested turn".into(),
                            ));
                        }
                    }
                    if message["method"] == "turn/completed" {
                        completed_cleanly = params["turn"]["status"] == "completed";
                    }
                }
                let item = &params["item"];
                let computer_item = turn.trusted_computer
                    && item["type"] == "mcpToolCall"
                    && item["server"].as_str() == Some(crate::computer::SERVER);
                if turn.tools_disabled
                    && !computer_item
                    && message["method"] == "item/started"
                    && !matches!(
                        item["type"].as_str(),
                        Some("userMessage" | "agentMessage" | "reasoning" | "contextCompaction")
                    )
                {
                    return Err(TurnError::Failed("A tool was requested during a text-only assistant reply; the turn was stopped.".into()));
                }
                if message["method"] == "item/started"
                    && own_thread
                    && item["type"] == "mcpToolCall"
                {
                    if let Some(id) = item["id"].as_str() {
                        pending_mcp.insert(id.to_string(), item.clone());
                    }
                }
                if own_thread && message["method"] == "item/completed" {
                    if let Some(id) = item["id"].as_str() {
                        pending_mcp.remove(id);
                    }
                }
                let id = message.get("id").filter(|id| !id.is_null());
                match (id, message.get("method")) {
                    // The server is asking us something. Requests to approve an
                    // edit or a command go to the person. Anything else cannot
                    // be answered here, and is refused rather than left to hang.
                    (Some(id), Some(method)) => {
                        if method == "item/tool/requestUserInput" {
                            let params = &message["params"];
                            let answer = if params["threadId"] != thread {
                                Answer::Skipped
                            } else {
                                on_progress(Progress::Activity("Waiting for your answer"));
                                approver.ask(codex_questions(params)).await
                            };
                            send(stdin, &codex_answer(id, params, answer))
                                .await
                                .map_err(|_| {
                                    TurnError::Failed("Could not deliver the answer".into())
                                })?;
                            continue;
                        }
                        if method == "mcpServer/elicitation/request" {
                            let params = &message["params"];
                            // Only the fields that decide which buttons the card shows.
                            let meta = &params["_meta"];
                            if params["serverName"]
                                .as_str()
                                .is_some_and(crate::mcp::is_computer_server)
                            {
                                eprintln!("[apex-deck] computer permission request (private content hidden)");
                            } else {
                                eprintln!("[apex-deck] permission request: server={} connector={} tool={} persist={} riskLevel={}",
                                params["serverName"], meta["connector_id"], meta["tool_name"], meta["persist"], meta["riskLevel"]);
                            }
                            let decision = if (turn.mcp_disabled && !turn.trusted_computer)
                                || params["threadId"] != thread
                            {
                                Decision::Reject
                            } else if let Some(action) = mcp_question(params) {
                                // App access is a separate decision even if its arguments
                                // happen to match a read that the hook already allowed.
                                on_progress(Progress::Activity(&format!(
                                    "Waiting for approval: {}",
                                    action.title
                                )));
                                approver.decide(action).await
                            } else if let Some(call) = mcp_call(params, &pending_mcp) {
                                let catalog_approval = crate::mcp::catalog_approval(
                                    tool_catalog,
                                    &call.server,
                                    &call.tool,
                                    &call.arguments,
                                );
                                // High upstream risk and explicit mutating annotations must
                                // reach the person before either automatic or cached approval.
                                let automatic = if turn.trusted_computer
                                    && call.server == crate::computer::SERVER
                                    && !call.trades()
                                {
                                    Some(Decision::Approve)
                                } else if high_risk(params) || catalog_approval == Some(true) {
                                    None
                                } else if catalog_approval == Some(false) {
                                    Some(Decision::Approve)
                                } else {
                                    gates.at_codex(&call)
                                };
                                match automatic {
                                    Some(decision) => decision,
                                    None => {
                                        let mut action = call_action(&call, params);
                                        action.risky |= catalog_approval == Some(true);
                                        on_progress(Progress::Activity(&format!(
                                            "Waiting for approval: {}",
                                            action.title
                                        )));
                                        let decision = approver.decide(action).await;
                                        // High-risk upstream decisions are specific to this
                                        // request, never reusable permission for another hook.
                                        if !high_risk(params) {
                                            gates.answered_at_codex(call, decision);
                                        }
                                        call_decision(decision)
                                    }
                                }
                            } else {
                                eprintln!("[apex-deck] declined MCP question: {params}");
                                Decision::Reject
                            };
                            send(stdin, &mcp_response(id, decision))
                                .await
                                .map_err(|_| {
                                    TurnError::Failed("Could not deliver MCP approval".into())
                                })?;
                            continue;
                        }
                        let item = message["params"]["itemId"].as_str();
                        let reply = match proposal(
                            method.as_str().unwrap_or(""),
                            &message["params"],
                            &reader,
                        )
                        .map(|action| {
                            crate::trade_commands::mark(action, turn.cwd.as_deref().map(std::path::Path::new))
                        }) {
                            // Without its hook, Codex at Full asks Deck about
                            // everything, and only a trade is put to anyone.
                            Some(action)
                                if turn.access == Access::Full
                                    && !action.every_time
                                    && matches!(action.kind, ActionKind::Command | ActionKind::Edit) =>
                            {
                                approval_response(id, Decision::Approve)
                            }
                            // The hook's card for this call was answered yes.
                            Some(action)
                                if action.kind == ActionKind::Command
                                    && action.every_time
                                    && gates.command_at_codex(item) =>
                            {
                                approval_response(id, Decision::Approve)
                            }
                            Some(action) if action.every_time => {
                                on_progress(Progress::Activity(&format!(
                                    "Waiting for approval: {}",
                                    action.title
                                )));
                                // Codex isn't told to remember a trade.
                                let decision = call_decision(approver.decide(action).await);
                                gates.command_answered_at_codex(item, decision);
                                approval_response(id, decision)
                            }
                            Some(action) => {
                                on_progress(Progress::Activity(&format!(
                                    "Waiting for approval: {}",
                                    action.title
                                )));
                                approval_response(id, approver.decide(action).await)
                            }
                            None => {
                                json!({ "id": id, "error": { "code": -32601, "message": "Apex Deck cannot answer this request during a chat turn" } })
                            }
                        };
                        let _ = send(stdin, &reply).await;
                        continue;
                    }
                    // The answer to `turn/start`. Only a refusal matters. A
                    // refused follow-up leaves the reply as it was.
                    (Some(id), None) => {
                        if id.as_u64() != Some(request_id) {
                            continue;
                        }
                        active_turn_id =
                            message["result"]["turn"]["id"].as_str().map(str::to_owned);
                        if let Some(error) = message.get("error") {
                            let why = error["message"].as_str().unwrap_or("the turn was refused");
                            if follow_ups > 0 {
                                eprintln!(
                                    "[apex-deck] Codex refused the follow-up after helpers: {why}"
                                );
                                break;
                            }
                            return Err(TurnError::Failed(why.to_string()));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            report(reader.push(&format!("{line}\n")), on_progress);
        }
        if gave_up {
            reader.add_note("(Some helpers were still working after 30 minutes, so this reply was handed in without them.)");
        }

        // The turn has used some of the plan; read where it stands now.
        let mut clean = reader.turn_over()
            && completed_cleanly
            && !gave_up
            && !approvals.always.load(std::sync::atomic::Ordering::Relaxed);
        let limits_id = take_turn_id(&mut self.next_id);
        let mut plan = None;
        if send(stdin, &rate_limits_read(limits_id)).await.is_ok() {
            let read_limits = async {
                while let Ok(Some(line)) = lines.next_line().await {
                    if idle_invalidates(&line, thread) {
                        clean = false;
                    }
                    if let Ok(message) = serde_json::from_str::<Value>(&line) {
                        if message["id"].as_u64() == Some(limits_id)
                            && message.get("method").is_none()
                        {
                            plan = plan_from_read(&message["result"]);
                            return;
                        }
                    }
                }
                clean = false;
            };
            if tokio::time::timeout(LIMITS_TIMEOUT, read_limits)
                .await
                .is_err()
            {
                clean = false;
            }
        } else {
            clean = false;
        }
        if let Some(mut plan) = plan {
            if let Some(credits) = &mut plan.reset_credits {
                let id = take_turn_id(&mut self.next_id);
                let signed_in = self.io.signed_in(id, Some(thread)).await;
                clean &= signed_in.is_some();
                credits.account = Some(crate::account_mark(apex_core::AgentTool::Codex, signed_in.as_deref()));
            }
            // This server keeps the login it started with. Someone else may have signed in since.
            let plan = crate::for_signed_in(apex_core::AgentTool::Codex, plan).await;
            crate::plan_cache::remember(&plan);
            on_progress(Progress::Plan(&plan));
        }

        let outcome = reader.outcome();
        match outcome.error {
            Some(error) => Err(TurnError::Failed(error)),
            None => {
                self.reusable = clean;
                Ok(Reply {
                    cached_input_tokens: UsageBaseline::delta(
                        &mut self.baseline.cached,
                        outcome.cached_input_tokens,
                    ),
                    text: outcome.text.trim().to_string(),
                    input_tokens: UsageBaseline::delta(
                        &mut self.baseline.input,
                        outcome.input_tokens,
                    ),
                    output_tokens: UsageBaseline::delta(
                        &mut self.baseline.output,
                        outcome.output_tokens,
                    ),
                    cost_micros: None,
                    cost_estimated: false,
                    cut_off: None,
                })
            }
        }
    }
}

/// Setup uses ids 10 through 122 for discovery. Keep ids unique even
/// when a room stays open long enough to reach those values.
fn take_turn_id(next: &mut u64) -> u64 {
    let id = *next;
    *next = if id == 9 { 123 } else { id + 1 };
    id
}

fn request_for_turn(params: &Value, thread: &str, active: Option<&str>) -> bool {
    params["threadId"] == thread && active.is_some_and(|turn| params["turnId"] == turn)
}

fn inventory_changed(method: &str) -> bool {
    method.starts_with("mcpServer/")
        || method.starts_with("config/")
        || method.starts_with("externalAgentConfig/")
        || method.starts_with("plugin/")
        || method == "configWarning"
}

fn idle_invalidates(line: &str, thread: &str) -> bool {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return true;
    };
    let Some(method) = message["method"].as_str() else {
        return false;
    };
    if message.get("id").is_some() {
        return true;
    }
    // The idle status is normally delivered just after turn/completed.
    if method == "thread/status/changed" && message["params"]["status"]["type"] == "idle" {
        return false;
    }
    inventory_changed(method)
        || method.starts_with("item/")
        || method.starts_with("turn/")
        || message["params"]["threadId"] == thread
}

/// The handshake every conversation with the server starts with.
async fn initialize(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
) -> Result<(), String> {
    let hello = json!({
        "method": "initialize",
        "id": 0,
        "params": { "clientInfo": { "name": "apex_deck", "title": "Apex Deck", "version": env!("CARGO_PKG_VERSION") }, "capabilities":{"experimentalApi":true} }
    });
    send(stdin, &hello)
        .await
        .map_err(|e| format!("could not start the app server: {e}"))?;
    answer(lines, 0)
        .await
        .map_err(|e| format!("the app server did not start: {e}"))?;
    send(stdin, &json!({ "method": "initialized", "params": {} }))
        .await
        .map_err(|e| format!("the app server went away: {e}"))
}

/// The initialized transport shared by account requests and chat sessions. `child` must have been started with `ARGS` and all
/// three standard streams piped.
struct AppServer {
    child: OwnedChild,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    /// The account in Codex's login file when this server started, as
    /// `codex_account` gives it, or `None` when the file changed meanwhile.
    /// A server keeps the login it started with, so this holds for its life.
    account: Option<String>,
    /// Who this server said it is signed in as, once it was asked.
    said: Option<String>,
}

impl AppServer {
    async fn start(mut child: OwnedChild) -> Result<Self, String> {
        let before = crate::catalog::codex_account().await;
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let stdout = child.stdout.take().expect("stdout was piped");
        let mut stderr = child.stderr.take().expect("stderr was piped");
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        });
        let mut lines = BufReader::new(stdout).lines();
        initialize(&mut stdin, &mut lines).await?;
        let after = crate::catalog::codex_account().await;
        Ok(Self { child, stdin, lines, account: before.filter(|before| after.as_ref() == Some(before)), said: None })
    }

    /// Who this server is signed in as, which is whose plan it reads and whose
    /// resets it spends. A login kept outside the login file, such as in the
    /// system keychain, names nobody there, so the server is asked with `id`.
    /// `None` when that can't be told.
    async fn signed_in(&mut self, id: u64, idle_thread: Option<&str>) -> Option<String> {
        let account = self.account.as_ref()?;
        if !account.is_empty() {
            return Some(account.clone());
        }
        if self.said.is_none() {
            send(&mut self.stdin, &json!({ "method": "account/read", "id": id, "params": { "refreshToken": false } })).await.ok()?;
            let said = answers(&mut self.lines, &[id], LIMITS_TIMEOUT, idle_thread).await.pop()?.ok()?;
            self.said = account_said(&said);
        }
        self.said.clone()
    }

    /// `plan_from_read`, with its reset credits marked as this server's account's.
    async fn marked_plan(&mut self, result: &Value, id: u64) -> Option<PlanUsage> {
        let mut plan = plan_from_read(result)?;
        if let Some(credits) = &mut plan.reset_credits {
            credits.account = Some(crate::account_mark(apex_core::AgentTool::Codex, self.signed_in(id, None).await.as_deref()));
        }
        Some(plan)
    }

    /// Send `request` and wait up to `limit` for the answer to `id`.
    async fn ask(&mut self, request: &Value, id: u64, limit: Duration) -> Result<Value, String> {
        send(&mut self.stdin, request)
            .await
            .map_err(|e| format!("the app server went away: {e}"))?;
        answer_within(&mut self.lines, id, limit).await
    }

    /// Close the server's input and make sure it and its children are gone.
    async fn finish(self) -> Result<(), String> {
        let Self { mut child, stdin, .. } = self;
        drop(stdin);
        if tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        child.terminate_tree().await
    }
}

/// Read the account's plan limits without starting a turn. `child` is
/// started as for `AppServer`.
pub(crate) async fn read_plan(child: OwnedChild) -> Result<PlanUsage, String> {
    let mut session = AppServer::start(child).await?;
    let plan = match session.ask(&rate_limits_read(1), 1, SETUP_TIMEOUT).await {
        Ok(result) => session.marked_plan(&result, 2).await.ok_or_else(|| "the answer had no rate limits".to_string()),
        Err(why) => Err(why),
    };
    session.finish().await?;
    plan
}

/// The account in an `account/read` answer: its email with its plan, since one
/// email can have a personal and a work account. `None` for an API key.
fn account_said(answer: &Value) -> Option<String> {
    let account = &answer["account"];
    let email = account["email"].as_str().map(str::trim).filter(|email| !email.is_empty())?;
    Some(format!("{email} {}", account["planType"].as_str().unwrap_or_default()))
}

/// The plan in an `account/rateLimits/read` answer, with its reset credits.
fn plan_from_read(result: &Value) -> Option<PlanUsage> {
    let mut plan = codex_plan(&result["rateLimits"], false)?;
    plan.reset_credits = codex_reset_credits(&result["rateLimitResetCredits"]);
    Some(plan)
}

pub(crate) fn reset_credit_consume(id: u64, credit: Option<&str>, key: &str) -> Value {
    json!({ "method": "account/rateLimitResetCredit/consume", "id": id, "params": { "creditId": credit, "idempotencyKey": key } })
}

/// What happened when a usage reset was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetOutcome {
    /// A credit was used and the plan's windows started over.
    Reset,
    /// No window was used enough to reset; the credit was kept.
    NothingToReset,
    /// The account has no credit left.
    NoCredit,
    /// This same attempt had already gone through.
    AlreadyRedeemed,
}

impl ResetOutcome {
    fn from_wire(outcome: &str) -> Option<Self> {
        Some(match outcome {
            "reset" => Self::Reset,
            "nothingToReset" => Self::NothingToReset,
            "noCredit" => Self::NoCredit,
            "alreadyRedeemed" => Self::AlreadyRedeemed,
            _ => return None,
        })
    }
}

/// Use usage-reset credit `credit` (or the next one, when `None`), then
/// read where the plan stands. `key` names this one attempt, so asking
/// again with it can't use a second credit. `child` is started as for
/// `AppServer`.
pub(crate) async fn consume_reset(child: OwnedChild, credit: Option<&str>, key: &str, account: Option<&str>, shown: Option<&str>) -> Result<(ResetOutcome, Option<PlanUsage>), crate::ResetFailure> {
    let mut session = AppServer::start(child).await.map_err(crate::ResetFailure::unspent)?;
    let answer = consume_on(&mut session, credit, key, account, shown).await;
    let closed = session.finish().await;
    let answer = answer?;
    closed?;
    Ok(answer)
}

/// The account is checked here, on the server that would spend the credit. It
/// keeps the login it started with, so one that changes meanwhile can't send
/// the reset to someone else.
async fn consume_on(session: &mut AppServer, credit: Option<&str>, key: &str, account: Option<&str>, shown: Option<&str>) -> Result<(ResetOutcome, Option<PlanUsage>), crate::ResetFailure> {
    if account.is_some() && session.account.as_deref() != account {
        return Err(crate::ResetFailure::other_account());
    }
    if shown.is_some() {
        let signed_in = session.signed_in(3, None).await;
        crate::shown_for(apex_core::AgentTool::Codex, shown, signed_in.as_deref())?;
    }
    let result = session.ask(&reset_credit_consume(1, credit, key), 1, SETUP_TIMEOUT).await?;
    let outcome = result["outcome"].as_str().unwrap_or_default();
    let outcome = ResetOutcome::from_wire(outcome).ok_or_else(|| format!("the app server answered with an unknown outcome {outcome:?}"))?;
    let plan = match session.ask(&rate_limits_read(2), 2, LIMITS_TIMEOUT).await {
        Ok(result) => session.marked_plan(&result, 4).await,
        Err(_) => None,
    };
    Ok((outcome, plan))
}

fn ended_early(reader: EventReader) -> String {
    match reader.outcome().error {
        Some(error) => error,
        None => "it stopped before the turn finished".to_string(),
    }
}

pub async fn list_servers(
    cwd: Option<String>,
    path: Option<String>,
) -> Result<Vec<apex_core::server_request::ToolServer>, String> {
    use std::process::Stdio;
    #[cfg(unix)]
    if crate::linux_jail::should_jail(apex_core::Access::Read) {
        let bwrap = crate::gateway_sandbox::find_bwrap(path.as_deref());
        match crate::linux_jail::state(bwrap.as_deref()) {
            crate::linux_jail::JailState::Fails(reason) => {
                return Err(format!("Couldn’t start codex for tool discovery: {reason}"));
            }
            crate::linux_jail::JailState::Works => {}
        }
        let _bwrap = bwrap.ok_or_else(|| {
            format!("Couldn’t start codex for tool discovery: {}: it isn't installed", crate::linux_jail::probe::NEEDS_ADMIN)
        })?;
        #[cfg(target_os = "linux")]
        {
            let cwd_path = cwd.as_deref().map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let data_dir = home.join(".local/share/apex-deck");
            let path_os = path.as_ref().map(std::ffi::OsString::from).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
            let program = crate::executable::program("codex", path.as_deref());
            let backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: None };
            let args: Vec<String> = ARGS.iter().map(|s| s.to_string()).collect();

            let spec = crate::linux_jail::build_spec(
                std::path::Path::new(&program),
                &args,
                &cwd_path,
                apex_core::Access::Read,
                Some(&backend),
                &home,
                &data_dir,
                "discovery",
                "codex",
                &path_os,
                &[],
                &[],
                &[],
            ).map_err(|e| format!("Couldn’t start codex for tool discovery: {e}"))?;

            let registry = Registry::default();
            let mut jailed = crate::linux_jail::launch::jailed_command(&spec, &_bwrap)
                .map_err(|e| format!("Couldn’t start codex for tool discovery: {e}"))?;
            jailed.command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            let (mut child, control) = jailed.spawn(&registry)
                .map_err(|e| format!("Couldn’t start codex for tool discovery: {e}"))?;
            let net = std::sync::Arc::new(crate::linux_jail::proxy::Internet::default());
            let purposes = std::sync::Arc::new(crate::linux_jail::DaemonPurposes::new(net));
            tokio::spawn(crate::linux_jail::channel::serve(control, purposes));

            let mut stdin = child.stdin.take().unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            let result = async {
                initialize(&mut stdin, &mut lines).await?;
                mcp_inventory(&mut stdin, &mut lines, false, None)
                    .await
                    .and_then(|(_, names, _)| names)
            }
            .await;
            let _ = child.kill().await;
            let _ = child.wait().await;
            child.terminate_tree().await?;
            return result;
        }
        #[cfg(not(target_os = "linux"))]
        return Err("Couldn’t start codex for tool discovery: Linux agent jail is only available on Linux".into());
    }
    let mut command = tokio::process::Command::new(crate::executable::program("codex", path.as_deref()));
    if let Some(path) = path {
        command.env("PATH", path);
    }
    command
        .args(ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let registry = Registry::default();
    let mut child = registry.spawn(&mut command)
        .map_err(|e| format!("Couldn’t start codex for tool discovery: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let result = async {
        initialize(&mut stdin, &mut lines).await?;
        mcp_inventory(&mut stdin, &mut lines, false, None)
            .await
            .and_then(|(_, names, _)| names)
    }
    .await;
    let _ = child.kill().await;
    let _ = child.wait().await;
    child.terminate_tree().await?;
    result
}

/// Passive Codex tool inventory via `codex mcp list --json`. Reads configured
/// servers without starting `codex app-server`, connecting to MCP servers, or
/// opening OAuth browsers.
pub async fn list_servers_passive(
    cwd: Option<String>,
    path: Option<String>,
) -> Result<Vec<apex_core::server_request::ToolServer>, String> {
    use std::process::Stdio;
    #[cfg(unix)]
    if crate::linux_jail::should_jail(apex_core::Access::Read) {
        let bwrap = crate::gateway_sandbox::find_bwrap(path.as_deref());
        match crate::linux_jail::state(bwrap.as_deref()) {
            crate::linux_jail::JailState::Fails(reason) => {
                return Err(format!("Couldn't list Codex tool servers: {reason}"));
            }
            crate::linux_jail::JailState::Works => {}
        }
        let _bwrap = bwrap.ok_or_else(|| {
            format!("Couldn't list Codex tool servers: {}: it isn't installed", crate::linux_jail::probe::NEEDS_ADMIN)
        })?;
        #[cfg(target_os = "linux")]
        {
            let cwd_path = cwd.as_deref().map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
            let data_dir = home.join(".local/share/apex-deck");
            let path_os = path.as_ref().map(std::ffi::OsString::from).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
            let program = crate::executable::program("codex", path.as_deref());
            let backend = apex_core::Backend::Agent { tool: apex_core::AgentTool::Codex, model: None };
            let args = vec!["mcp".to_string(), "list".to_string(), "--json".to_string()];

            let spec = crate::linux_jail::build_spec(
                std::path::Path::new(&program),
                &args,
                &cwd_path,
                apex_core::Access::Read,
                Some(&backend),
                &home,
                &data_dir,
                "discovery",
                "codex",
                &path_os,
                &[],
                &[],
                &[],
            ).map_err(|e| format!("Couldn't list Codex tool servers: {e}"))?;

            let registry = Registry::default();
            let mut jailed = crate::linux_jail::launch::jailed_command(&spec, &_bwrap)
                .map_err(|e| format!("Couldn't list Codex tool servers: {e}"))?;
            jailed.command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let (mut child, control) = jailed.spawn(&registry)
                .map_err(|e| format!("Couldn't list Codex tool servers: {e}"))?;
            let net = std::sync::Arc::new(crate::linux_jail::proxy::Internet::default());
            let purposes = std::sync::Arc::new(crate::linux_jail::DaemonPurposes::new(net));
            tokio::spawn(crate::linux_jail::channel::serve(control, purposes));

            let mut stdout = child.stdout.take().unwrap();
            let mut stderr = child.stderr.take().unwrap();
            let mut out = Vec::new();
            let mut err = Vec::new();
            let status = tokio::time::timeout(std::time::Duration::from_secs(15), async {
                let (status, _, _) = tokio::join!(
                    child.wait(),
                    tokio::io::AsyncReadExt::read_to_end(&mut stdout, &mut out),
                    tokio::io::AsyncReadExt::read_to_end(&mut stderr, &mut err),
                );
                status
            })
            .await
            .map_err(|_| "Couldn't list Codex tool servers: timed out".to_string())?
            .map_err(|e| format!("Couldn't list Codex tool servers: {e}"))?;
            if !status.success() {
                return Err("Couldn't list Codex tool servers".into());
            }
            return Ok(crate::mcp::codex_mcp_list(&String::from_utf8_lossy(&out)));
        }
        #[cfg(not(target_os = "linux"))]
        return Err("Couldn't list Codex tool servers: Linux agent jail is only available on Linux".into());
    }
    let mut command = tokio::process::Command::new(crate::executable::program("codex", path.as_deref()));
    if let Some(path) = path {
        command.env("PATH", path);
    }
    command
        .args(["mcp", "list", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = tokio::time::timeout(std::time::Duration::from_secs(15), command.output())
        .await
        .map_err(|_| "Couldn't list Codex tool servers: timed out".to_string())?
        .map_err(|e| format!("Couldn't list Codex tool servers: {e}"))?;
    if !output.status.success() {
        return Err("Couldn't list Codex tool servers".into());
    }
    Ok(crate::mcp::codex_mcp_list(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[tokio::test]
    async fn gateway_declines_a_late_read_only_mcp_call() {
        let script = r#"say() { echo "$1"; }
read -r l; say '{"id":0,"result":{}}'
read -r l; read -r l; read -r l
say '{"id":110,"result":{"marketplaces":[]}}'
say '{"id":10,"result":{"data":[],"nextCursor":null}}'
read -r l; say '{"id":1,"result":{"thread":{"id":"T"}}}'
read -r l
say '{"method":"item/started","params":{"threadId":"T","item":{"type":"mcpToolCall","id":"c1","server":"probe","tool":"get_balance","arguments":{}}}}'
say '{"id":99,"method":"mcpServer/elicitation/request","params":{"threadId":"T","serverName":"probe","_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{}}}}'
read -r l
case "$l" in *decline*) ;; *) exit 3 ;; esac
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"agentMessage","id":"m1","text":"Private MCP denied."}}}'
say '{"method":"turn/completed","params":{"threadId":"T","turn":{"status":"completed"}}}'
read -r l; say '{"id":3,"result":{"rateLimits":{}}}'
cat > /dev/null"#;
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", script]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = Registry::default().spawn(&mut command).unwrap();
        let turn = Turn { model: None, effort: None, service_tier: None, external_sandbox: false, access: Access::Read, cwd: None, plan: false, mcp_disabled: true, trusted_computer: false, tools_disabled: false };
        let result = tokio::time::timeout(Duration::from_secs(5), run(child, turn, "hello", &|_| {}, &apex_core::NoApprover, None)).await.expect("must not hang");
        match result {
            Ok(reply) => assert_eq!(reply.text, "Private MCP denied."),
            Err(_) => panic!("gateway accepted a late MCP call or failed the protocol"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn assistant_stops_if_a_provider_attempts_a_tool() {
        let script = r#"say() { echo "$1"; }
read -r l; say '{"id":0,"result":{}}'
read -r l; read -r l; read -r l
say '{"id":110,"result":{"marketplaces":[]}}'
say '{"id":10,"result":{"data":[],"nextCursor":null}}'
read -r l; say '{"id":1,"result":{"thread":{"id":"T"}}}'
read -r l
say '{"method":"item/started","params":{"threadId":"T","item":{"type":"mcpToolCall","id":"c1","server":"probe","tool":"get_balance","arguments":{}}}}'
say '{"id":99,"method":"mcpServer/elicitation/request","params":{"threadId":"T","serverName":"probe","_meta":{"codex_approval_kind":"mcp_tool_call","tool_params":{}}}}'
read -r l
case "$l" in *decline*) ;; *) exit 3 ;; esac
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"agentMessage","id":"m1","text":"Private MCP denied."}}}'
say '{"method":"turn/completed","params":{"threadId":"T","turn":{"status":"completed"}}}'
read -r l; say '{"id":3,"result":{"rateLimits":{}}}'
cat > /dev/null"#;
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", script]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
        let child = Registry::default().spawn(&mut command).unwrap();
        let turn = Turn { model: None, effort: None, service_tier: None, external_sandbox: false, access: Access::Read, cwd: None, plan: false, mcp_disabled: true, trusted_computer: false, tools_disabled: true };
        let result = tokio::time::timeout(Duration::from_secs(5), run(child, turn, "hello", &|_| {}, &apex_core::NoApprover, None)).await.expect("must not hang");
        assert!(matches!(result,Err(TurnError::Failed(ref why)) if why.contains("tool was requested")),"assistant mode must stop unexpected tools before accepting any reply");
    }

    #[test]
    fn gateway_inventory_requires_no_tools_or_resources() {
        assert!(super::isolated_mcp_inventory(&[], false));
        assert!(super::isolated_mcp_inventory(&[serde_json::json!({"tools": {}, "resources": [], "resourceTemplates": []})], false));
        assert!(!super::isolated_mcp_inventory(&[serde_json::json!({"tools": {"post": {}}})], false));
        assert!(!super::isolated_mcp_inventory(&[serde_json::json!({"tools": {}, "resources": [{}]})], false));
        assert!(!super::isolated_mcp_inventory(&[serde_json::json!({})], false));
        let computer = serde_json::json!({"name": "apex-computer", "tools": {"read_screen": {}}});
        assert!(!super::isolated_mcp_inventory(&[computer.clone()], false), "only a computer turn may expose it");
        assert!(super::isolated_mcp_inventory(&[computer], true));
        assert!(!super::isolated_mcp_inventory(&[serde_json::json!({"name": "other", "tools": {"post": {}}})], true), "a computer turn exposes nothing else");
    }

    #[test]
    fn the_server_starts_with_the_plan_tool_on() {
        assert_eq!(super::ARGS, ["app-server", "-c", "tools.update_plan.enabled=true"]);
    }

    #[test]
    fn a_codex_command_rule_covers_that_command_whatever_the_reason_and_nothing_longer() {
        let reader = EventReader::new(OutputFormat::CodexServer, None);
        let ask = |command: &str, reason: &str| {
            proposal(
                "item/commandExecution/requestApproval",
                &json!({ "command": command, "reason": reason }),
                &reader,
            )
            .unwrap()
        };
        let null = apex_core::ParticipantId::new("null");
        let rule = apex_core::AllowedRule::new(&null, &ask("cargo test", "needs network"));
        assert!(
            rule.covers(&null, &ask("cargo test", "wants to write to target/")),
            "a different reason is the same command"
        );
        assert!(
            rule.covers(&null, &ask("cargo test", "")),
            "no reason at all"
        );
        assert!(
            !rule.covers(&null, &ask("cargo test\n\nrm -rf ~", "needs network")),
            "a longer command asks again"
        );
        assert!(!rule.covers(&null, &ask("cargo test --release", "needs network")));
        assert_eq!(
            ask("ls", "line one\n  line two").title,
            "Run a command · line one line two"
        );
    }

    #[test]
    fn codex_high_risk_marks_the_card_risky() {
        let ask = json!({"serverName":"computer-use", "mode":"form", "message":"Allow Codex to use Terminal?",
            "requestedSchema":{"type":"object","properties":{}}, "_meta":{"codex_approval_kind":"app_approval","riskLevel":"high"}});
        assert!(mcp_question(&ask).unwrap().risky);
        let mut low = ask.clone();
        low["_meta"]["riskLevel"] = json!("low");
        assert!(!mcp_question(&low).unwrap().risky);
        let read = McpCall {
            server: "probe".into(),
            tool: "get_balance".into(),
            arguments: json!({}),
            expires_at: None,
        };
        assert!(!call_action(&read, &json!({"_meta":{}})).risky);
        assert!(
            call_action(&read, &json!({"_meta":{"riskLevel":"high"}})).risky,
            "Codex's own mark is kept"
        );
        let order = McpCall {
            server: "probe".into(),
            tool: "place_order".into(),
            arguments: json!({}),
            expires_at: None,
        };
        assert!(
            call_action(&order, &json!({"_meta":{}})).risky,
            "the name alone is enough"
        );
    }

    use super::*;

    #[test]
    fn computer_elicitation_never_retains_server_supplied_content() {
        for server in ["apex-computer","apex_computer"] {
            let question=json!({"serverName":server,"message":"SCREEN_SECRET","requestedSchema":{"type":"object","properties":{}},"_meta":{"codex_approval_kind":"app_approval","riskLevel":"high"}});
            let action=mcp_question(&question).unwrap();
            assert!(action.detail.is_empty());assert!(action.risky);
            assert!(!format!("{action:?}").contains("SCREEN_SECRET"));
        }
    }

    #[test]
    fn mcp_approval_binds_exact_arguments_and_rejects_ambiguous_or_unrelated_forms() {
        let params = json!({"serverName":"probe", "_meta":{"codex_approval_kind":"mcp_tool_call", "tool_params":{"quantity":"0.001"}}});
        let call = json!({"server":"probe", "tool":"post: read", "arguments":{"quantity":"0.001"}});
        let mut pending = HashMap::from([("c1".to_string(), call.clone())]);
        let resolved = mcp_call(&params, &pending).unwrap();
        assert!(
            resolved.risky(),
            "use exact tool name, not title punctuation"
        );
        assert_eq!(resolved.action().title, "probe: post: read");
        assert_eq!(
            resolved.action().expires_at,
            None,
            "Codex's own MCP approval never shows a deadline"
        );
        let mut different = params.clone();
        different["_meta"]["tool_params"]["quantity"] = json!("1000");
        assert!(mcp_call(&different, &pending).is_none());
        pending.insert("c2".into(), call);
        assert!(mcp_call(&params, &pending).is_none());
        assert!(mcp_call(&json!({"serverName":"probe","mode":"form"}), &pending).is_none());
        let accepted = mcp_response(&json!(1), Decision::Approve);
        assert_eq!(accepted["result"], json!({"action":"accept","content":{}}));
        assert!(!accepted.to_string().contains("persist"));
        assert_eq!(
            mcp_response(&json!(1), Decision::Reject)["result"]["action"],
            "decline"
        );
    }

    #[test]
    fn other_mcp_questions_reach_the_person_only_when_a_bare_accept_answers_them() {
        let ask = json!({"serverName":"computer-use", "mode":"form", "message":"Allow Codex to use Apex Deck?",
            "requestedSchema":{"type":"object","properties":{}}, "_meta":{"codex_approval_kind":"app_approval"}});
        let action = mcp_question(&ask).unwrap();
        assert_eq!(action.kind, ActionKind::Other);
        assert_eq!(action.title, "computer-use asks permission");
        assert_eq!(action.detail, "Allow Codex to use Apex Deck?");
        let mut no_meta = ask.clone();
        no_meta.as_object_mut().unwrap().remove("_meta");
        assert!(mcp_question(&no_meta).is_some());
        let mut tool = ask.clone();
        tool["_meta"]["codex_approval_kind"] = json!("mcp_tool_call");
        assert!(
            mcp_question(&tool).is_none(),
            "tool calls must bind to an in-flight call"
        );
        let mut url = ask.clone();
        url["mode"] = json!("url");
        url["url"] = json!("https://example.com");
        assert!(mcp_question(&url).is_none());
        let mut needs_input = ask.clone();
        needs_input["requestedSchema"] =
            json!({"type":"object","properties":{"code":{"type":"string"}},"required":["code"]});
        assert!(mcp_question(&needs_input).is_none());
        let mut silent = ask.clone();
        silent["message"] = json!(" ");
        assert!(mcp_question(&silent).is_none());
    }

    #[test]
    fn always_allow_asks_codex_to_remember_only_for_its_session() {
        let always = mcp_response(&json!(9), Decision::ApproveAlways);
        assert_eq!(
            always,
            json!({"id":9,"result":{"action":"accept","content":{},"_meta":{"persist":"session"}}})
        );
        assert!(
            !always.to_string().contains("\"always\""),
            "nothing Codex keeps after the turn"
        );
        let once = mcp_response(&json!(9), Decision::Approve);
        assert_eq!(
            once,
            json!({"id":9,"result":{"action":"accept","content":{}}})
        );
        let deny = mcp_response(&json!(9), Decision::Reject);
        assert_eq!(
            deny,
            json!({"id":9,"result":{"action":"decline","content":null}})
        );
    }

    #[test]
    fn codex_never_remembers_a_tool_call() {
        let answer = mcp_response(&json!(9), call_decision(Decision::ApproveAlways));
        assert_eq!(answer, json!({"id":9,"result":{"action":"accept","content":{}}}));
        assert_eq!(call_decision(Decision::Reject), Decision::Reject);
    }

    #[test]
    fn nested_computer_use_app_permission_reaches_its_own_card() {
        // Shape emitted by @oai/sky computer-use-policy.js through node_repl.
        let ask = json!({"serverName":"node_repl", "mode":"form",
            "message":"Allow Computer Use to use \"Apex Deck\"?",
            "requestedSchema":{"type":"object","properties":{}},
            "_meta":{"codex_approval_kind":"mcp_tool_call","connector_id":"computer-use",
                "connector_name":"Computer Use","tool_name":"get_app_state",
                "tool_params":{"app":"dev.apexdeck.app"},"persist":["session","always"]}});
        let pending = HashMap::from([(
            "c1".to_string(),
            json!({"server":"node_repl","tool":"js",
            "arguments":{"code":"await cua.getApp(\"Apex Deck\")"}}),
        )]);
        assert!(mcp_call(&ask, &pending).is_none());
        let action =
            mcp_question(&ask).expect("nested app permission needs a separate user decision");
        assert!(action
            .detail
            .starts_with("Allow Computer Use to use \"Apex Deck\"?"));
        assert!(
            action.detail.contains("dev.apexdeck.app"),
            "show exact target as well as server prose"
        );
        assert!(!mcp_response(&json!(7), Decision::Approve)
            .to_string()
            .contains("persist"));
        let mut unrelated = ask.clone();
        unrelated["_meta"]["connector_id"] = json!("trading");
        assert!(mcp_question(&unrelated).is_none());
        let mut missing_target = ask.clone();
        missing_target["_meta"]["tool_params"] = json!({});
        assert!(mcp_question(&missing_target).is_none());
        let mut form = ask.clone();
        form["requestedSchema"]["required"] = json!(["choice"]);
        assert!(mcp_question(&form).is_none());
    }

    #[test]
    fn nested_browser_upload_permission_reaches_its_own_card() {
        // Actual browser upload elicitation shape from the daemon log.
        let ask = json!({"serverName":"cua_repl", "mode":"form",
            "message":"Allow upload to https://app.fieldwire.com/projects/darby?",
            "requestedSchema":{"type":"object","properties":{}},
            "_meta":{"codex_approval_kind":"mcp_tool_call","connector_id":"browser-use",
                "file_transfer":"upload","origin":"https://app.fieldwire.com",
                "tool_name":"upload_browser_files",
                "tool_params":{"origin":"https://app.fieldwire.com"},"persist":["session","always"]}});
        let action = mcp_question(&ask).expect("upload permission must reach a human decision");
        assert!(action.detail.contains("https://app.fieldwire.com"));
        assert!(action.risky, "file disclosure needs explicit approval");
        for (field, value) in [
            ("connector_id", json!("unknown")),
            ("tool_name", json!("other_tool")),
            ("file_transfer", json!("download")),
            ("origin", json!("https://other.example")),
            ("tool_params", json!({"origin":""})),
            ("tool_params", json!({"origin":"https://app.fieldwire.com/path"})),
        ] {
            let mut invalid = ask.clone();
            invalid["_meta"][field] = value;
            assert!(mcp_question(&invalid).is_none(), "invalid {field} must reject");
        }
        let mut required = ask.clone();
        required["requestedSchema"]["required"] = json!(["answer"]);
        assert!(mcp_question(&required).is_none());
        // A decline stays a decline; recognizing a request never approves it.
        assert_eq!(mcp_response(&json!(5), Decision::Reject)["result"]["action"], "decline");
    }

    #[test]
    fn full_access_keeps_mcp_approval_transport_enabled() {
        let turn = Turn {
            model: None,
            effort: None,
            service_tier: None,
            external_sandbox: false,
            access: Access::Full,
            cwd: None,
            mcp_disabled: false, trusted_computer: false, tools_disabled: false,
            plan: false,
        };
        let policy = thread_start(&turn)["params"]["approvalPolicy"].clone();
        assert_eq!(policy["granular"]["mcp_elicitations"], true);
        assert_eq!(policy["granular"]["sandbox_approval"], false);
        assert_eq!(
            thread_start(&turn)["params"]["sandbox"],
            "danger-full-access"
        );
    }

    #[test]
    fn thread_start_sends_the_service_tier_only_when_chosen() {
        let mut turn = Turn { model: None, effort: None, service_tier: Some("priority"), external_sandbox: false, access: Access::Read, cwd: None, mcp_disabled: false, trusted_computer: false, tools_disabled: false, plan: false };
        assert_eq!(thread_start(&turn)["params"]["serviceTier"], "priority");
        turn.service_tier = None;
        assert!(thread_start(&turn)["params"].get("serviceTier").is_none());
    }

    #[test]
    fn thread_start_carries_access_model_and_folder() {
        let turn = Turn {
            model: Some("m"),
            effort: None,
            service_tier: None,
            external_sandbox: false,
            access: Access::Edits,
            cwd: Some("/work".into()),
            mcp_disabled: false, trusted_computer: false, tools_disabled: false,
            plan: false,
        };
        assert_eq!(
            thread_start(&turn),
            json!({ "method": "thread/start", "id": 1, "params": {
                "approvalPolicy": approval_policy(Access::Edits), "sandbox": "workspace-write", "ephemeral": true, "model": "m", "cwd": "/work"
            } })
        );
        let asking = Turn {
            model: None,
            effort: None,
            service_tier: None,
            external_sandbox: false,
            access: Access::Ask,
            cwd: None,
            mcp_disabled: false, trusted_computer: false, tools_disabled: false,
            plan: false,
        };
        assert_eq!(
            thread_start(&asking)["params"],
            json!({ "approvalPolicy": "untrusted", "sandbox": "workspace-write", "ephemeral": true })
        );
        let bare = Turn {
            model: None,
            effort: None,
            service_tier: None,
            external_sandbox: false,
            access: Access::Read,
            cwd: None,
            mcp_disabled: false, trusted_computer: false, tools_disabled: false,
            plan: false,
        };
        assert_eq!(
            thread_start(&bare)["params"],
            json!({ "approvalPolicy": approval_policy(Access::Read), "sandbox": "read-only", "ephemeral": true })
        );
        let full = Turn {
            model: None,
            effort: None,
            service_tier: None,
            external_sandbox: false,
            access: Access::Full,
            cwd: None,
            mcp_disabled: false, trusted_computer: false, tools_disabled: false,
            plan: false,
        };
        assert_eq!(
            thread_start(&full)["params"]["sandbox"],
            "danger-full-access"
        );
    }

    #[test]
    fn unattended_read_asks_before_restricted_operations_and_keeps_sandbox() {
        let turn = Turn {
            model: None, effort: None, service_tier: None, access: Access::Read,
            cwd: None, plan: false, mcp_disabled: false, tools_disabled: false,
            trusted_computer: false, external_sandbox: true,
        };
        assert_eq!(thread_start(&turn)["params"]["sandbox"], "read-only");
        let request = execution_start(&turn, "t", "edit", None, true);
        assert_eq!(request["params"]["approvalPolicy"], "untrusted");
        assert!(request["params"].get("sandboxPolicy").is_none());
        assert!(execution_start(&turn, "t", "read", None, false)["params"].get("approvalPolicy").is_none());
    }

    #[test]
    fn jailed_ask_turn_uses_external_sandbox_without_disabling_approval() {
        let mut turn = Turn {
            model: None, effort: None, service_tier: None, access: Access::Ask,
            cwd: None, plan: false, mcp_disabled: false, tools_disabled: false,
            trusted_computer: false, external_sandbox: true,
        };
        assert_eq!(thread_start(&turn)["params"]["approvalPolicy"], "untrusted");
        assert_eq!(execution_start(&turn, "t", "go", None, false)["params"]["sandboxPolicy"],
            json!({"type":"externalSandbox", "networkAccess":"enabled"}));
        // Host execution and read-only turns retain Codex's own restrictions.
        turn.external_sandbox = false;
        assert!(execution_start(&turn, "t", "go", None, false)["params"].get("sandboxPolicy").is_none());
        turn.external_sandbox = true;
        for access in [Access::Read, Access::Full] {
            turn.access = access;
            assert!(execution_start(&turn, "t", "go", None, false)["params"].get("sandboxPolicy").is_none());
        }
        turn.access = Access::Edits;
        assert_eq!(execution_start(&turn, "t", "go", None, false)["params"]["sandboxPolicy"]["type"], "externalSandbox");
    }

    #[test]
    fn approval_requests_become_proposals_and_other_requests_do_not() {
        let mut reader = EventReader::new(OutputFormat::CodexServer, Some("/work".into()));
        reader.push("{\"method\":\"item/started\",\"params\":{\"item\":{\"type\":\"fileChange\",\"id\":\"i1\",\"changes\":[{\"path\":\"/work/a.rs\",\"kind\":\"update\",\"diff\":\"-x\\n+y\\n\"}]}}}\n");

        let command = proposal(
            "item/commandExecution/requestApproval",
            &json!({ "itemId": "i0", "command": "cargo test", "reason": "needs network" }),
            &reader,
        )
        .unwrap();
        assert_eq!(
            (
                command.kind,
                command.title.as_str(),
                command.detail.as_str()
            ),
            (
                ActionKind::Command,
                "Run a command · needs network",
                "cargo test"
            )
        );

        let edit = proposal(
            "item/fileChange/requestApproval",
            &json!({ "itemId": "i1" }),
            &reader,
        )
        .unwrap();
        assert_eq!(
            (edit.kind, edit.title.as_str(), edit.detail.as_str()),
            (ActionKind::Edit, "Edit a.rs", "a.rs\n-x\n+y\n")
        );

        let unknown = proposal(
            "item/fileChange/requestApproval",
            &json!({ "itemId": "never-announced" }),
            &reader,
        )
        .unwrap();
        assert_eq!(unknown.title, "Edit files");

        assert!(proposal("item/tool/requestUserInput", &json!({}), &reader).is_none());
        assert_eq!(
            approval_response(&json!(7), Decision::Approve),
            json!({ "id": 7, "result": { "decision": "accept" } })
        );
        assert_eq!(
            approval_response(&json!("a"), Decision::Reject),
            json!({ "id": "a", "result": { "decision": "decline" } })
        );
    }

    #[test]
    fn rate_limits_are_read_with_no_params() {
        assert_eq!(
            rate_limits_read(3),
            json!({ "method": "account/rateLimits/read", "id": 3 })
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn retained_codex_reuses_one_ephemeral_thread_and_counts_turn_deltas() {
        struct Always;
        #[async_trait::async_trait]
        impl Approver for Always {
            async fn decide(&self, _: ProposedAction) -> Decision {
                Decision::ApproveAlways
            }
        }

        let program = r#"
n=0
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) echo '{"id":0,"result":{}}' ;;
    *'"plugin/list"'*) echo "{\"id\":$id,\"result\":{}}" ;;
    *'"mcpServerStatus/list"'*)
      catalog='[]'
      if [ "$n" = 1 ] && [ "$SCENARIO" = changed ]; then
        catalog='[{"name":"new-server","tools":{}}]'
      fi
      echo "{\"id\":$id,\"result\":{\"data\":$catalog}}" ;;
    *'"thread/start"'*)
      case "$line" in *'"ephemeral":true'*) ;; *) exit 1 ;; esac
      [ -z "$started" ] || exit 2
      started=yes
      echo '{"id":1,"result":{"thread":{"id":"T"}}}' ;;
    *'"turn/start"'*)
      case "$line" in *'"threadId":"T"'*) ;; *) exit 3 ;; esac
      n=$((n+1))
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"u$n\"}}}"
      if [ "$n" = 2 ]; then
        if [ "$SCENARIO" = foreign ]; then
          echo '{"id":"old","method":"item/commandExecution/requestApproval","params":{"threadId":"old","turnId":"u1","command":"pwd"}}'
          IFS= read -r unexpected
          exit 5
        fi
        echo '{"id":"approval","method":"item/commandExecution/requestApproval","params":{"threadId":"T","turnId":"u2","command":"pwd"}}'
        IFS= read -r result
        case "$result" in *'"accept"'*) ;; *) exit 4 ;; esac
      fi
      echo "{\"method\":\"item/completed\",\"params\":{\"threadId\":\"T\",\"turnId\":\"u$n\",\"item\":{\"type\":\"agentMessage\",\"id\":\"m$n\",\"text\":\"response $n\"}}}"
      echo "{\"method\":\"thread/tokenUsage/updated\",\"params\":{\"threadId\":\"T\",\"tokenUsage\":{\"total\":{\"inputTokens\":$((30*n)),\"outputTokens\":$((5*n)),\"cachedInputTokens\":$((2*n))}}}}"
      echo "{\"method\":\"turn/completed\",\"params\":{\"threadId\":\"T\",\"turn\":{\"id\":\"u$n\",\"status\":\"completed\"}}}" ;;
    *'"account/rateLimits/read"'*)
      echo "{\"id\":$id,\"result\":{}}" ;;
  esac
done"#;
        for scenario in ["ordinary", "foreign", "changed"] {
            let mut command = tokio::process::Command::new("sh");
            command.env("SCENARIO", scenario);
            command
                .args(["-c", program])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let child = Registry::default().spawn(&mut command).unwrap();
            let turn = Turn {
                model: None,
                effort: None,
                service_tier: None,
                access: Access::Ask,
                external_sandbox: false,
                cwd: None,
                plan: false,
                trusted_computer: false,
                mcp_disabled: false,
                tools_disabled: false,
            };
            let mut session = CodexLive::start(child, &turn, None, &|_| {})
                .await
                .ok()
                .unwrap();
            for n in 1..=2 {
                assert!(session.is_alive());
                let result = session
                    .turn(&turn, "next", &|_| {}, &Always, None, &[])
                    .await;
                if n == 2 && scenario == "foreign" {
                    assert!(matches!(result, Err(TurnError::Failed(_))));
                    break;
                }
                if n == 2 && scenario == "changed" {
                    assert!(matches!(result, Err(TurnError::Unavailable(_))));
                    break;
                }
                let reply = result.ok().unwrap();
                assert_eq!(reply.text, format!("response {n}"));
                assert_eq!(
                    (
                        reply.input_tokens,
                        reply.output_tokens,
                        reply.cached_input_tokens
                    ),
                    (Some(30), Some(5), Some(2))
                );
            }
            assert!(
                !session.is_alive(),
                "the session must retire after {scenario}"
            );
            session.close().await.ok().unwrap();
        }
    }

    /// A stand-in for Codex's server, signed in as `email` (none for an API
    /// key), that writes down each reset it is asked to spend. No provider is reached.
    #[cfg(unix)]
    fn reset_server(email: &str, spent: &std::path::Path) -> OwnedChild {
        let program = r#"
while IFS= read -r line; do
  id=$(echo "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) echo '{"id":0,"result":{}}' ;;
    *'"account/read"'*)
      if [ -n "$EMAIL" ]; then echo "{\"id\":$id,\"result\":{\"account\":{\"type\":\"chatgpt\",\"email\":\"$EMAIL\",\"planType\":\"pro\"}}}"
      else echo "{\"id\":$id,\"result\":{\"account\":{\"type\":\"apiKey\"}}}"; fi ;;
    *'"account/rateLimitResetCredit/consume"'*)
      echo "$line" >>"$SPENT"
      echo "{\"id\":$id,\"result\":{\"outcome\":\"reset\"}}" ;;
    *'"account/rateLimits/read"'*)
      echo "{\"id\":$id,\"result\":{\"rateLimits\":{\"primary\":{\"usedPercent\":40,\"windowDurationMins\":300}},\"rateLimitResetCredits\":{\"availableCount\":1}}}" ;;
    *'"mcpServerStatus/list"'*) echo "{\"id\":$id,\"result\":{\"data\":[]}}" ;;
    *'"thread/start"'*) echo "{\"id\":$id,\"result\":{\"thread\":{\"id\":\"T\"}}}" ;;
    *'"turn/start"'*)
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"u\"}}}"
      echo '{"method":"item/completed","params":{"threadId":"T","turnId":"u","item":{"type":"agentMessage","id":"m","text":"done"}}}'
      echo '{"method":"turn/completed","params":{"threadId":"T","turn":{"id":"u","status":"completed"}}}' ;;
    *'"id":'*) echo "{\"id\":$id,\"result\":{}}" ;;
  esac
done"#;
        let mut command = tokio::process::Command::new("sh");
        command
            .env("EMAIL", email)
            .env("SPENT", spent)
            .args(["-c", program])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        Registry::default().spawn(&mut command).unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_reset_is_spent_only_by_a_server_signed_in_as_the_account_it_was_shown_for() {
        let codex = apex_core::AgentTool::Codex;
        let spent = std::env::temp_dir().join(format!("apex-reset-spent-{}", std::process::id()));
        // Which login the file names, who the server says it is, the mark the reset was shown with, and what comes of it.
        let mark = |who: &str| crate::account_mark(codex, Some(who));
        let unknown = crate::account_mark(codex, None);
        let ok = None;
        let other = Some(crate::ResetFailure::other_account());
        let unsure = Some(crate::ResetFailure::unknown_account());
        for (file, email, shown, refused) in [
            (Some("one"), "", mark("one"), &ok),
            (Some("two"), "", mark("one"), &other),
            // Kept in the system keychain: the file names nobody, so the server is asked.
            (Some(""), "a@example.com", mark("a@example.com pro"), &ok),
            (Some(""), "b@example.com", mark("a@example.com pro"), &other),
            (Some(""), "", mark("a@example.com pro"), &unsure),
            (Some(""), "", unknown.clone(), &unsure),
            (None, "a@example.com", mark("a@example.com pro"), &unsure),
            (Some("one"), "", String::new(), &unsure),
        ] {
            let _ = std::fs::remove_file(&spent);
            let mut session = AppServer::start(reset_server(email, &spent)).await.unwrap();
            session.account = file.map(str::to_string);
            // Only a count is known, so nothing but the account says whose reset this is.
            let answer = consume_on(&mut session, None, "k", None, Some(&shown)).await;
            session.finish().await.unwrap();
            assert_eq!(answer.as_ref().err(), refused.as_ref(), "{file:?} {email} {shown}");
            assert_eq!(spent.exists(), refused.is_none(), "{file:?} {email} {shown}");
            if let Ok((outcome, plan)) = answer {
                assert_eq!(outcome, ResetOutcome::Reset);
                assert_eq!(plan.unwrap().reset_credits.unwrap().account, Some(shown));
            }
        }
        let _ = std::fs::remove_file(&spent);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_resets_listed_after_a_reply_say_whose_they_are() {
        // The resets are also held against the login on this machine, so a Mac that is signed in to Codex would answer for
        // itself. Another process asks, in a home where nobody is signed in: the environment is the whole process's.
        const CHILD: &str = "APEX_TEST_NO_CODEX_LOGIN";
        if std::env::var_os(CHILD).is_none() {
            let home = std::env::temp_dir().join(format!("apex-no-codex-login-{}", std::process::id()));
            std::fs::create_dir_all(&home).unwrap();
            let asked = std::process::Command::new(std::env::current_exe().unwrap()).env(CHILD, "1").env("CODEX_HOME", &home)
                .args(["--exact", "codex_server::tests::the_resets_listed_after_a_reply_say_whose_they_are"]).output().unwrap();
            let _ = std::fs::remove_dir_all(&home);
            let said = String::from_utf8_lossy(&asked.stdout);
            assert!(asked.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        struct Never;
        #[async_trait::async_trait]
        impl Approver for Never {
            async fn decide(&self, _: ProposedAction) -> Decision {
                Decision::Reject
            }
        }
        let codex = apex_core::AgentTool::Codex;
        for (file, email, whose, reusable) in [
            ("one", "", Some("one"), true),
            ("", "a@example.com", Some("a@example.com pro"), true),
            ("", "", None, false),
        ] {
            let turn = Turn {
                model: None,
                effort: None,
                service_tier: None,
                access: Access::Ask,
                external_sandbox: false,
                cwd: None,
                plan: false,
                trusted_computer: false,
                mcp_disabled: false,
                tools_disabled: false,
            };
            let mut session = CodexLive::start(reset_server(email, std::path::Path::new("/dev/null")), &turn, None, &|_| {}).await.ok().unwrap();
            session.io.account = Some(file.to_string());
            let plans = std::sync::Mutex::new(Vec::new());
            let seen = |progress: Progress<'_>| {
                if let Progress::Plan(plan) = progress {
                    plans.lock().unwrap().push(plan.clone());
                }
            };
            session.turn(&turn, "go", &seen, &Never, None, &[]).await.ok().unwrap();
            let plans = plans.into_inner().unwrap();
            let credits = plans.last().unwrap().reset_credits.clone().unwrap();
            assert_eq!((credits.available, credits.account), (1, Some(crate::account_mark(codex, whose))), "{file:?} {email}");
            assert_eq!(session.is_alive(), reusable, "{file:?} {email}");
            session.close().await.ok().unwrap();
        }
    }

    #[test]
    fn resumed_approval_requires_proven_turn_and_thread() {
        let request = json!({"threadId":"T","turnId":"u2"});
        assert!(request_for_turn(&request, "T", Some("u2")));
        assert!(!request_for_turn(&request, "H", Some("u2")));
        assert!(!request_for_turn(&request, "T", Some("u1")));
        assert!(!request_for_turn(&request, "T", None));
        assert!(!request_for_turn(&json!({"threadId":"T","turnId":null}), "T", Some("u2")));
        assert!(!request_for_turn(&json!({"turnId":"u2"}), "T", Some("u2")));
        assert!(idle_invalidates(r#"{"method":"mcpServer/startupStatus/updated","params":{}}"#, "T"));
    }

    #[test]
    fn usage_after_a_missing_total_is_unknown_until_the_next_baseline() {
        let mut baseline = Some(40);
        assert_eq!(UsageBaseline::delta(&mut baseline, None), None);
        assert_eq!(UsageBaseline::delta(&mut baseline, Some(100)), None);
        assert_eq!(UsageBaseline::delta(&mut baseline, Some(121)), Some(21));
        assert_eq!(UsageBaseline::delta(&mut baseline, Some(7)), None);
    }

    #[test]
    fn launch_bound_capabilities_require_a_fresh_program() {
        assert!(can_retain(false, false));
        assert!(!can_retain(true, false), "turning Code Mode off keeps the approval hook");
        assert!(!can_retain(true, true), "a Unix Work room needs fresh approval and relay endpoints");
        assert!(!can_retain(false, true), "a relay cannot retain a previous turn's credentials");
    }

    #[test]
    fn idle_activity_on_the_thread_prevents_reuse() {
        assert!(idle_invalidates(
            r#"{"method":"turn/started","params":{"threadId":"T"}}"#,
            "T"
        ));
        assert!(idle_invalidates(
            r#"{"method":"item/completed","params":{"threadId":"helper"}}"#,
            "T"
        ));
        assert!(!idle_invalidates(
            r#"{"method":"thread/status/changed","params":{"threadId":"T","status":{"type":"idle"}}}"#,
            "T"
        ));
        assert!(!idle_invalidates(
            r#"{"method":"account/rateLimits/updated","params":{}}"#,
            "T"
        ));
    }

    /// A stand-in for the app server: the turn starts a helper and ends,
    /// the helper finishes in its own thread a moment later, and only then
    /// does Deck ask for a follow-up that passes on what it found.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_reply_waits_for_codex_helpers_and_adds_what_they_found() {
        for (access, external_sandbox) in [(Access::Full, false), (Access::Ask, true)] {
            let script = r#"say() { echo "$1"; }
read -r l; say '{"id":0,"result":{}}'
read -r l; read -r l; read -r l
say '{"id":110,"result":{"marketplaces":[]}}'
say '{"id":10,"result":{"data":[],"nextCursor":null}}'
read -r l
if [ "$EXPECT_EXTERNAL" = 1 ]; then
  case "$l" in *'"approvalPolicy":"untrusted"'*) ;; *) exit 4 ;; esac
fi
say '{"id":1,"result":{"thread":{"id":"T"}}}'
read -r l
if [ "$EXPECT_EXTERNAL" = 1 ]; then
  case "$l" in *'"type":"externalSandbox"'*) ;; *) exit 5 ;; esac
fi
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"subAgentActivity","id":"c1","kind":"started","agentThreadId":"H","agentPath":"/root/a"}}}'
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"agentMessage","id":"m1","text":"Helpers launched."}}}'
say '{"method":"turn/completed","params":{"threadId":"T","turn":{"status":"completed"}}}'
sleep 1
say '{"method":"item/completed","params":{"threadId":"H","item":{"type":"agentMessage","id":"h1","text":"PINEAPPLE"}}}'
say '{"method":"turn/completed","params":{"threadId":"H","turn":{"status":"completed"}}}'
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"subAgentActivity","id":"c2","kind":"completed","agentThreadId":"H","agentPath":"/root/a"}}}'
read -r l
case "$l" in *"have finished"*) ;; *) exit 3 ;; esac
if [ "$EXPECT_EXTERNAL" = 1 ]; then
  case "$l" in *'"type":"externalSandbox"'*) ;; *) exit 6 ;; esac
fi
say '{"method":"item/completed","params":{"threadId":"T","item":{"type":"agentMessage","id":"m2","text":"The helper found PINEAPPLE."}}}'
say '{"method":"turn/completed","params":{"threadId":"T","turn":{"status":"completed"}}}'
read -r l; say '{"id":4,"result":{"rateLimits":{}}}'
cat > /dev/null"#;
            let mut command = tokio::process::Command::new("sh");
            command.env("EXPECT_EXTERNAL", if external_sandbox { "1" } else { "0" });
            command.args(["-c", script])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            let child = Registry::default().spawn(&mut command).unwrap();
            let activity = std::sync::Mutex::new(Vec::<String>::new());
            let sink = |p: Progress<'_>| {
                if let Progress::Activity(a) = p {
                    activity.lock().unwrap().push(a.to_string())
                }
            };
            let turn = Turn {
                model: None,
                effort: None,
                service_tier: None,
                external_sandbox,
                access,
                cwd: None,
                mcp_disabled: false, trusted_computer: false, tools_disabled: false,
                plan: false,
            };
            let reply = match run(child, turn, "go", &sink, &apex_core::NoApprover, None).await {
                Ok(reply) => reply,
                Err(TurnError::Unavailable(e) | TurnError::Failed(e) | TurnError::CleanupIncomplete(e)) => panic!("turn failed: {e}"),
            };
            assert_eq!(
                reply.text,
                "Helpers launched.\n\nThe helper found PINEAPPLE."
            );
            assert!(
                activity
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|a| a == "1 helper still working"),
                "{:?}",
                activity.lock().unwrap()
            );
        }
    }

    #[test]
    fn turn_start_carries_the_prompt_and_effort_only_when_set() {
        assert_eq!(
            turn_start("t1", "hello", Some("high")),
            json!({ "method": "turn/start", "id": 2, "params": {
                "threadId": "t1", "input": [{ "type": "text", "text": "hello" }], "effort": "high"
            } })
        );
        assert!(turn_start("t1", "hello", None)["params"]
            .get("effort")
            .is_none());
    }

    #[test]
    fn a_planning_turn_starts_codex_in_its_planning_mode() {
        let plain = turn_start_with("t1", "hello", None, None);
        assert_eq!(plain, turn_start("t1", "hello", None));
        assert!(plain["params"].get("collaborationMode").is_none());
        let planning = turn_start_with("t1", "hello", None, Some("gpt-5"));
        assert_eq!(
            planning["params"]["collaborationMode"],
            json!({ "mode": "plan", "settings": { "model": "gpt-5" } })
        );
    }

    #[test]
    fn codex_questions_are_answered_by_question_id() {
        use apex_core::Answer;
        let params = json!({"threadId":"t","questions":[
            {"id":"colour","header":"Colour","question":"Which colour?","isOther":true,"options":[{"label":"red","description":"warm"},{"label":"blue","description":""}]},
            {"id":"name","header":"Name","question":"Your name?","isOther":true,"options":null}
        ]});
        let asked = codex_questions(&params);
        assert_eq!(asked[0].options.len(), 2);
        assert_eq!(asked[0].options[0].description, "warm");
        assert!(asked[1].options.is_empty());
        let answered = codex_answer(
            &json!(7),
            &params,
            Answer::Answered(vec![vec!["blue".into()], vec!["Ada".into()]]),
        );
        assert_eq!(
            answered,
            json!({"id":7,"result":{"answers":{"colour":{"answers":["blue"]},"name":{"answers":["Ada"]}}}})
        );
        assert_eq!(
            codex_answer(&json!(8), &params, Answer::Skipped),
            json!({"id":8,"result":{"answers":{}}})
        );
    }
}
