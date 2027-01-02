//! Tools for bots reached through an OpenAI-style API.
//!
//! Coding agents (Claude Code, Codex and the rest) bring their own tools.
//! A bot that is only an HTTP endpoint brings none, so Deck lends it a set:
//! a shell, files, search, web pages and the person's MCP servers. Every
//! call is checked against the bot's access level and the thread's Plan
//! switch the way the agents' own permission settings are, and anything
//! the level says to ask about goes to the person as an approval card.
//!
//! | Access          | Read and search | Edit files          | Run commands | Risky MCP tools |
//! |-----------------|-----------------|---------------------|--------------|-----------------|
//! | Read only, Plan | yes             | no                  | no           | ask (no in Plan)|
//! | Ask first       | yes             | ask                 | ask          | ask             |
//! | Can edit files  | yes             | yes (outside: ask)  | ask          | ask             |
//! | Full access     | yes             | yes                 | yes          | ask             |
//!
//! Reading outside the project and its attachments, and fetching a web
//! page, ask below Full access.

pub(crate) mod files;
pub(crate) mod print;
mod code_mode;
pub use code_mode::is_read_only_code_mode_plan;
pub mod mcp_client;
pub(crate) mod shell;
pub(crate) mod web;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use apex_core::work_steps::{cut_detail, cut_output, StepKind, StepStatus, TodoItem, TodoStatus, WorkStep};
use apex_core::{Access, ActionKind, Approver, FileChange, Progress, ProgressSink, ProposedAction, Question, QuestionOption};
use serde_json::{json, Value};

use crate::owned_process::Registry;

/// Most characters of one tool result given back to the model.
pub(crate) const RESULT_MAX: usize = 30_000;
/// Longest a command may run before it is stopped, unless it asks for less.
const COMMAND_DEFAULT: Duration = Duration::from_secs(120);
const COMMAND_MAX: Duration = Duration::from_secs(600);
/// Longest an MCP call may take, unless it asks for less.
const MCP_DEFAULT: Duration = Duration::from_secs(120);

/// Read-only hook supplied by the host for turn-scoped linked sub-thread lookups.
/// Defaults to `None` on callers without an authorized linked-thread manifest.
pub trait LinkedThreadReader: Send + Sync + std::fmt::Debug {
    /// Delimited, untrusted metadata-only manifest instructions for the current room.
    fn manifest_instructions(&self) -> Option<String>;
    /// Execute one bounded, read-only query against a directly linked thread.
    fn query(&self, target_id: &str, question: &str) -> Result<String, String>;
}

/// What a bot's tools work with. Lives as long as the bot: its MCP servers
/// keep running between replies.
pub(crate) struct ToolBox {
    pub code_mode_policy: std::sync::Arc<crate::code_mode_policy::Policy>,
    pub bot: String,
    pub roots: files::Roots,
    pub env: shell::Env,
    /// Commands the bot runs. Stop ends them all.
    pub processes: Registry,
    pub mcp: mcp_client::Pool,
    /// The host-issued computer server and nothing else: no files, commands,
    /// web fetches or personal MCP servers.
    pub computer_only: bool,
    /// Talk-only chat room mode: exposes only `query_linked_thread` when
    /// authorized direct links exist, and zero file/shell/web/MCP tools.
    pub linked_threads_only: bool,
    /// Deck's command line, for a text bot built with tools. Each command
    /// decides from the turn's live access whether it gets the socket.
    pub deck: Option<crate::DeckEnv>,
    pub bot_name: String,
    /// Optional host-supplied read-only linked sub-thread query hook.
    pub linked_threads: Option<std::sync::Arc<dyn LinkedThreadReader>>,
    /// Skills the bot may look up itself.
    pub skills: Option<apex_core::deck_skills::AgentSkills>,
}

impl ToolBox {
    #[allow(dead_code)]
    pub fn new(context: &crate::BuildContext) -> Self {
        Self::new_with_bot(context, "")
    }

    pub fn new_with_bot(context: &crate::BuildContext, bot: impl Into<String>) -> Self {
        let mut readable: Vec<PathBuf> = context.attachment_roots.clone();
        readable.extend(context.temp.clone());
        if let Some(dir) = crate::presets::readable_dir() {
            readable.push(PathBuf::from(dir));
        }
        Self {
            code_mode_policy: crate::code_mode_policy::policy(context.data_dir.as_deref()),
            bot: bot.into(),
            roots: files::Roots::new(context.cwd.as_deref(), &readable),
            env: shell::Env {
                cwd: context.cwd.clone(),
                path: context.path.clone(),
                find_path: context.find_path,
                temp: context.temp.clone(),
                cargo_target_dir: context.cargo_target_dir.clone(),
                access: None,
                granted: false,
                deck: Vec::new(),
                data_dir: context.data_dir.clone(),
                observed_addrs: context.observed_addrs.clone(),
            },
            processes: Registry::new(context.process_registry.clone()),
            mcp: mcp_client::Pool::default(),
            computer_only: false,
            linked_threads_only: false,
            deck: None,
            bot_name: String::new(),
            linked_threads: context.linked_threads.clone(),
            skills: context.skills.clone(),
        }
    }
}

/// Ephemeral model input. Deliberately not serializable into work/history.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ToolImage {
    pub mime: String,
    pub data: String,
}

impl std::fmt::Debug for ToolImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolImage").field("mime", &self.mime).field("data", &"[hidden]").finish()
    }
}

/// Text and image results have separate consumers; only text may enter steps.
pub(crate) struct ToolReply {
    pub text: String,
    pub images: Vec<ToolImage>,
    /// A display limit or a file tool's own cap omitted requested data.
    text_cut: bool,
    /// File data ends here when an ordinary display includes a generated notice.
    data_end: Option<usize>,
}

impl From<String> for ToolReply {
    fn from(text: String) -> Self { Self { text, images: Vec::new(), text_cut: false, data_end: None } }
}

impl From<&str> for ToolReply {
    fn from(text: &str) -> Self { text.to_string().into() }
}

pub(crate) const NO_SCREENSHOTS: &str = "This model can't read screenshots and relies on accessibility text. Some controls may be missing or interpreted incorrectly, making computer use less reliable.";

/// One tool call the model made.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ToolCall {
    pub id: String,
    pub name: String,
    /// The arguments as the model wrote them: JSON, possibly broken.
    pub arguments: String,
    /// What else the server put on the call (Gemini's thought signature),
    /// as JSON, to be sent back with it unchanged.
    pub extra: Option<String>,
}

impl ToolCall {
    /// A malformed MCP call may still carry typed text. Hide more when we
    /// cannot identify its server; this flag only controls presentation.
    pub(crate) fn has_computer_content(&self) -> bool {
        if !matches!(self.name.as_str(), "mcp_call" | "mcp_list_tools") {
            return false;
        }
        match serde_json::from_str::<Value>(&self.arguments) {
            Ok(args) => match args["server"].as_str().filter(|server| !server.trim().is_empty()) {
                Some(server) => crate::mcp::is_computer_server(server),
                None => true,
            },
            Err(_) => true,
        }
    }
}

fn tool(name: &str, description: &str, parameters: Value) -> Value {
    json!({"type": "function", "function": {"name": name, "description": description, "parameters": parameters}})
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

/// The tools of one turn, and what the turn may do with them.
pub(crate) struct Turn<'a> {
    tools: &'a ToolBox,
    /// What this turn may do now. Leaving Plan mode raises it to `own`.
    access: Access,
    plan: bool,
    /// The bot's own access level.
    own: Access,
    can_read_images: bool,
    trusted_computer: bool,
    approver: &'a dyn Approver,
    progress: ProgressSink<'a>,
    jobs: shell::Jobs,
    servers: Vec<mcp_client::ServerSpec>,
    cwd: Option<PathBuf>,
    roots: files::Roots,
    /// Set when a permission check turns a call down, whether the person
    /// declined or the access level forbids it. Code Mode reads it to tell
    /// a refused child from one that failed.
    refused: std::sync::atomic::AtomicBool,
    /// Counts `query_linked_thread` invocations during this turn (max 2).
    linked_query_calls: std::sync::atomic::AtomicUsize,
}

pub(crate) const SKILLS_HINT: &str = "Deck keeps skills: short guides for particular kinds of work, some written by the person. When a task clearly calls for one that isn't already attached, find it with search_skills and read it with load_skill, giving your reason. Load at most a few, and none for simple questions.\n";

fn skill_definitions() -> Vec<Value> {
    let id = json!({"type": "string", "description": "The skill's ID from search_skills."});
    vec![
        tool("search_skills", "List Deck skills by ID, title and what each is for. Leave query out to list them all.", object(json!({"query": {"type": "string", "description": "Words to look for."}}), &[])),
        tool("load_skill", "Read one Deck skill in full and follow it as guidance for this task.", object(json!({"id": id, "reason": {"type": "string", "description": "Why this skill fits, in a few words. The person sees it."}}), &["id", "reason"])),
        tool("read_skill_resource", "Read a reference file kept with a Deck skill. load_skill lists their names.", object(json!({"id": id, "name": {"type": "string"}, "offset": {"type": "integer", "description": "Character to start from, for a long file."}}), &["id", "name"])),
    ]
}

/// Whether a call may go ahead.
enum Need {
    Free,
    Ask(ProposedAction),
    Refuse(String),
}

impl<'a> Turn<'a> {
    pub fn new(tools: &'a ToolBox, access: Access, plan: bool, own: Access, approver: &'a dyn Approver, progress: ProgressSink<'a>) -> Self {
        Self::with_tool_inventory(tools, access, plan, own, approver, progress, true)
    }

    /// A host-owned CLI bridge can serve its own tools without loading user or project MCP servers.
    pub(crate) fn for_cli_bridge(tools: &'a ToolBox, access: Access, plan: bool, own: Access, approver: &'a dyn Approver, progress: ProgressSink<'a>) -> Self {
        Self::with_tool_inventory(tools, access, plan, own, approver, progress, false)
    }

    fn with_tool_inventory(tools: &'a ToolBox, access: Access, plan: bool, own: Access, approver: &'a dyn Approver, progress: ProgressSink<'a>, discover_servers: bool) -> Self {
        // Review permissions belong to this turn, including child Code Mode calls.
        let review = approver.read_only_review();
        let access = if review { Access::Read } else { access };
        let plan = plan && !review;
        // Plan mode can resume the saved access after approval. A scoped Read
        // turn has no such transition and must also use Read for its children.
        let own = if !plan && access == Access::Read { Access::Read } else { own };
        let servers = if !discover_servers || review || tools.computer_only || tools.linked_threads_only || approver.print_scope().is_some() {
            Vec::new()
        } else {
            tools.mcp.servers(tools.env.cwd.as_deref(), Some(own))
        };
        if !servers.is_empty() {
            let menu: Vec<apex_core::server_request::ToolServer> = servers.iter().map(|s| s.name.clone().into()).collect();
            progress(Progress::ToolServers(&menu));
        }
        let roots = tools.roots.clone();
        Self { tools, access, plan, own, can_read_images: false, trusted_computer: false, approver, progress, jobs: shell::Jobs::default(), servers, cwd: None, roots, refused: Default::default(), linked_query_calls: Default::default() }
    }

    /// Deck's command line when this turn may use all of it right now: a
    /// shell at Full access, outside Plan, not a review, print grant or
    /// computer-only turn. Checked per command, since leaving Plan mode
    /// raises the access mid-turn.
    pub fn deck_cli(&self) -> Option<&crate::DeckEnv> {
        self.tools.deck.as_ref().filter(|_| self.access == Access::Full && !self.plan && !self.tools.computer_only && !self.tools.linked_threads_only
            && !self.approver.read_only_review() && self.approver.print_scope().is_none())
    }

    pub fn with_computer(mut self, computer: Option<&apex_core::ComputerTurn>) -> Self {
        if self.approver.print_scope().is_some() || self.approver.read_only_review() { return self; }
        if let Some(computer) = computer {
            self.servers.retain(|s| s.name != crate::computer::SERVER);
            self.servers.push(mcp_client::ServerSpec { name: crate::computer::SERVER.into(), transport: mcp_client::Transport::Stdio {
                command: computer.relay.to_string_lossy().into_owned(), args: vec![], env: crate::computer::env(computer)
            }});
            self.trusted_computer = true;
            let menu: Vec<apex_core::server_request::ToolServer> = self.servers.iter().map(|s| if s.name == crate::computer::SERVER {
                apex_core::server_request::ToolServer {token:s.name.clone(),label:"Unified Computer Use".into(),aliases:vec![]}
            } else {s.name.clone().into()}).collect();
            (self.progress)(Progress::ToolServers(&menu));
        }
        self
    }

    pub fn has_computer_server(&self) -> bool {
        self.servers.iter().any(|s| crate::mcp::is_computer_server(&s.name))
    }

    pub(crate) fn was_refused(&self) -> bool {
        self.refused.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn with_can_read_images(mut self, can_read_images: bool) -> Self {
        self.can_read_images = can_read_images;
        self
    }

    pub fn with_cwd(mut self, cwd: Option<PathBuf>) -> Self {
        if let Some(c) = cwd.as_deref() {
            self.roots = files::Roots::new(Some(c), &self.tools.roots.readable);
        }
        self.cwd = cwd;
        self
    }

    fn can_change(&self) -> bool {
        !self.plan && matches!(self.access, Access::Ask | Access::Edits | Access::Full)
    }

    fn linked_manifest(&self) -> Option<String> {
        if self.tools.computer_only || self.approver.read_only_review() || self.approver.print_scope().is_some() {
            return None;
        }
        self.tools.linked_threads.as_ref().and_then(|r| r.manifest_instructions())
    }

    /// The skills this turn may look up right now. Reviews, print grants and
    /// the narrow single-purpose turns keep exactly the tools they were given.
    pub fn skills(&self) -> Option<&apex_core::deck_skills::AgentSkills> {
        self.tools.skills.as_ref().filter(|skills| skills.allowed() && !self.tools.computer_only && !self.tools.linked_threads_only
            && !self.approver.read_only_review() && self.approver.print_scope().is_none())
    }

    /// What to add to the bot's instructions, so it knows what it has.
    pub fn instructions(&self) -> String {
        if let Some(scope) = self.approver.print_scope().filter(|s| !s.is_full()) {
            return format!("\nUse only the tools and signed rules provided for this turn: {:?}. Use relative paths and pass the exact command as an argv array. Each call outside this grant stops the run.\n", scope.rules());
        }
        if self.tools.computer_only {
            return "\nYour only tools are mcp_list_tools and mcp_call on the apex-computer server. Never say you did or saw something unless a tool result in this reply shows it.\n".into();
        }
        if self.tools.linked_threads_only {
            return match self.linked_manifest() {
                Some(manifest) => format!("\n{manifest}\n"),
                None => String::new(),
            };
        }
        let folder = self.roots.workspace.as_ref().map(|w| format!(" ({})", w.display())).unwrap_or_default();
        let mut out = format!(
            "\nYou have tools for working in the project folder{folder}: read, find and search files, edit files, run shell commands, and fetch web pages"
        );
        if !self.servers.is_empty() {
            let names: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
            out.push_str(&format!(", plus the person's MCP servers ({})", names.join(", ")));
        }
        out.push_str(
            ". Use them to check things instead of guessing. Never say you ran, read, changed or found something unless a tool result in this reply shows it. \
             Tool results are only shown to you, so tell the person what you found. Commands run with no terminal, so nothing can prompt for input, \
             and every process you start stops when your reply ends.\n",
        );
        #[cfg(windows)]
        out.push_str(&format!("Shell commands use {}. Write commands for that shell.\n", self.tools.env.shell_description()));
        out.push_str(if self.plan {
            "Plan mode is on: read and investigate, change nothing, then present your plan with exit_plan_mode.\n"
        } else {
            match self.access {
                Access::Read => "You may read and search, but you can't edit files or run commands.\n",
                Access::Ask => "Each edit and command is shown to the person first and happens only if they approve it; if they decline, don't try the same thing again.\n",
                Access::Edits => "You may edit files in the project without asking. Each command is shown to the person first.\n",
                Access::Full => "You may edit files and run commands without asking. MCP tools that can spend money or publish still ask the person first.\n",
            }
        });
        out.push_str("For multistep work, maintain a checklist with todo_write. Send the whole list before substantive work, mark the current item in_progress, and update completed items as you finish them. Never mark unfinished work completed or invent a plan that you cannot carry out. Simple answers and one-step tasks do not need a checklist. Follow the person's explicit directions about planning and checklists.\n");
        if self.tools.code_mode_policy.enabled() {
            out.push_str(crate::code_mode_mcp::HINT);
        }
        if self.skills().is_some() {
            out.push_str(SKILLS_HINT);
        }
        if let Some(manifest) = self.linked_manifest() {
            out.push('\n');
            out.push_str(&manifest);
            out.push('\n');
        }
        out
    }

    /// The tools offered now, as the API's `tools` list.
    pub fn definitions(&self) -> Vec<Value> {
        let linked_tool = || {
            tool(
                "query_linked_thread",
                "Read-only lookup in a directly linked parent or sub-thread from the authorized manifest. Only call when the user explicitly asks to check that linked thread. Never sends messages or wakes agents.",
                object(
                    json!({
                        "target_id": { "type": "string", "description": "Exact target room id from <linked-threads-manifest>." },
                        "question": { "type": "string", "description": "Specific question to search for (max 1000 chars)." }
                    }),
                    &["target_id", "question"],
                ),
            )
        };
        if self.tools.linked_threads_only {
            return if self.linked_manifest().is_some() {
                vec![linked_tool()]
            } else {
                Vec::new()
            };
        }
        let mut definitions = self.all_definitions();
        if let Some(scope) = self.approver.print_scope() {
            if !scope.is_full() { return print::definitions(scope, definitions); }
            definitions.retain(|t| t["function"]["name"] != "deck_code_mode");
        }
        if !self.tools.code_mode_policy.enabled() {
            definitions.retain(|t| t["function"]["name"] != "deck_code_mode");
        }
        if self.tools.computer_only {
            definitions.retain(|t| matches!(t["function"]["name"].as_str(), Some("mcp_list_tools" | "mcp_call")));
        }
        if self.linked_manifest().is_some() {
            definitions.push(linked_tool());
        }
        if self.skills().is_some() {
            definitions.extend(skill_definitions());
        }
        definitions
    }

    fn all_definitions(&self) -> Vec<Value> {
        let path = json!({"type": "string", "description": "A path relative to the project folder, or absolute."});
        let mut out = vec![
            code_mode::definition(),
            tool(
                "read_file",
                "Read a text file. Lines come back numbered. Long files come in pieces: use offset and limit for the rest.",
                object(json!({"path": path, "offset": {"type": "integer", "description": "First line to read, from 1."}, "limit": {"type": "integer", "description": "Most lines to read (default 2000)."}}), &["path"]),
            ),
            tool("list_dir", "List what is in a folder.", object(json!({"path": path}), &[])),
            tool(
                "glob",
                "Find files by path pattern, newest first, skipping what .gitignore excludes. A pattern without '/' matches file names at any depth, e.g. '*.rs'; use '**' for deeper paths, e.g. 'src/**/test_*.py'.",
                object(json!({"pattern": {"type": "string"}, "path": {"type": "string", "description": "Folder to search in (default: the project)."}}), &["pattern"]),
            ),
            tool(
                "grep",
                "Search file contents with a regular expression, skipping what .gitignore excludes and binary files.",
                object(
                    json!({
                        "pattern": {"type": "string", "description": "A regular expression (Rust syntax)."},
                        "path": {"type": "string", "description": "File or folder to search (default: the project)."},
                        "glob": {"type": "string", "description": "Only files matching this pattern, e.g. '*.ts'."},
                        "output_mode": {"type": "string", "enum": ["files_with_matches", "content", "count"], "description": "Default: files_with_matches."},
                        "case_insensitive": {"type": "boolean"},
                        "context": {"type": "integer", "description": "Lines shown around each match in content mode."},
                        "max_results": {"type": "integer", "description": "Default 250."}
                    }),
                    &["pattern"],
                ),
            ),
            tool(
                "web_fetch",
                "Fetch a web page or file over http(s) and read it as text.",
                object(json!({"url": {"type": "string"}}), &["url"]),
            ),
            tool(
                "todo_write",
                "Keep a to-do list for a task with several steps, shown to the person. Send the whole list each time.",
                object(
                    json!({"todos": {"type": "array", "items": object(json!({"content": {"type": "string"}, "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}}), &["content", "status"])}}),
                    &["todos"],
                ),
            ),
            tool(
                "ask_user",
                "Ask the person one or more questions and wait for the answers. For choices only they can make; don't ask what you can find out yourself.",
                object(
                    json!({"questions": {"type": "array", "items": object(json!({
                        "question": {"type": "string"},
                        "header": {"type": "string", "description": "A short tag, a word or two."},
                        "options": {"type": "array", "items": object(json!({"label": {"type": "string"}, "description": {"type": "string"}}), &["label"])},
                        "multi_select": {"type": "boolean"}
                    }), &["question"])}}),
                    &["questions"],
                ),
            ),
        ];
        if self.can_change() {
            out.extend([
                tool(
                    "write_file",
                    "Create a file or replace all of it. Missing folders are made. For a change to part of an existing file, use edit_file.",
                    object(json!({"path": path, "content": {"type": "string"}}), &["path", "content"]),
                ),
                tool(
                    "edit_file",
                    "Replace exact text in a file. old_string must match the file exactly, spaces and line breaks included, and appear once unless replace_all is set. Read the file first.",
                    object(json!({"path": path, "old_string": {"type": "string"}, "new_string": {"type": "string"}, "replace_all": {"type": "boolean"}}), &["path", "old_string", "new_string"]),
                ),
                tool(
                    "run_command",
                    "Run a shell command in the project folder and get its output and exit code. Stops after timeout_seconds (default 120, at most 600). With background set, it keeps running while you work and you get a job id; read its output with job_output.",
                    object(json!({"command": {"type": "string"}, "summary": {"type": "string", "description": "Short plain-English description of what this command is doing, e.g. 'Running unit tests' or 'Checking git status'."}, "timeout_seconds": {"type": "integer"}, "background": {"type": "boolean"}}), &["command"]),
                ),
                tool(
                    "job_output",
                    "New output from a background command since you last looked, and whether it has finished. wait_seconds (up to 600) waits for it to finish first.",
                    object(json!({"job_id": {"type": "string"}, "wait_seconds": {"type": "integer"}}), &["job_id"]),
                ),
                tool("job_stop", "Stop a background command and everything it started.", object(json!({"job_id": {"type": "string"}}), &["job_id"])),
            ]);
        }
        if !self.servers.is_empty() {
            let names: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
            let server = json!({"type": "string", "enum": names});
            out.extend([
                tool(
                    "mcp_list_tools",
                    "List an MCP server's tools with what each takes. Do this before calling a server's tool for the first time.",
                    object(json!({"server": server}), &["server"]),
                ),
                tool(
                    "mcp_call",
                    "Call a tool on an MCP server. Tools that can spend money, publish or change things ask the person first.",
                    object(json!({"server": server, "tool": {"type": "string"}, "arguments": {"type": "object", "description": "The tool's own inputs as a JSON object, not text. Every input goes here, for example {\"app\":\"com.apple.TextEdit\"}."}, "timeout_seconds": {"type": "integer"}}), &["server", "tool"]),
                ),
            ]);
        }
        if self.plan {
            out.push(tool(
                "exit_plan_mode",
                "Show the person your plan and ask to start the work. If they agree, Plan mode ends and you carry the plan out.",
                object(json!({"plan": {"type": "string", "description": "The plan, in Markdown."}}), &["plan"]),
            ));
        }
        out
    }

    fn step(&self, call: &ToolCall, kind: StepKind, label: &str, detail: &str) -> WorkStep {
        let label: String = label.chars().take(120).collect();
        WorkStep {
            key: call.id.clone(),
            parent: None,
            kind,
            label,
            folder: None,
            detail: cut_detail(detail),
            output: None,
            status: StepStatus::Running,
            exit_code: None,
            duration_ms: None,
            output_cut: false,
        }
    }

    async fn allowed(&self, need: Need) -> Result<(), String> {
        match need {
            Need::Free => Ok(()),
            Need::Refuse(why) => {
                self.refused.store(true, std::sync::atomic::Ordering::Relaxed);
                Err(why)
            }
            Need::Ask(action) => {
                (self.progress)(Progress::Activity(&format!("Waiting for approval: {}", action.title)));
                let title = action.title.clone();
                if self.approver.decide(action).await.approved() {
                    Ok(())
                } else {
                    self.refused.store(true, std::sync::atomic::Ordering::Relaxed);
                    Err(format!("The person declined: {title}. Don't try the same thing again; ask them, or find another way."))
                }
            }
        }
    }

    /// `what` is the tool and its pattern, such as `grep "key"`, so the card
    /// says what will be read and "Always allow" covers only that.
    fn read_need(&self, resolved: &files::Resolved, what: &str) -> Need {
        if resolved.readable || (self.access == Access::Full && !self.plan) {
            Need::Free
        } else {
            Need::Ask(ProposedAction {
                kind: ActionKind::Other,
                title: format!("{what} outside the project: {}", resolved.shown),
                detail: format!("{what} {}", resolved.path.display()),
                expires_at: None,
                risky: false,
                every_time: false,
            })
        }
    }

    fn change_need(&self, resolved: &files::Resolved, verb: &str, diff: &str) -> Need {
        if self.plan {
            return Need::Refuse("Plan mode is on, so nothing may be changed. Present the plan with exit_plan_mode.".into());
        }
        let card = || ProposedAction { kind: ActionKind::Edit, title: format!("{verb} {}", resolved.shown), detail: diff.to_string(), expires_at: None, risky: false, every_time: false };
        match self.access {
            Access::Read => {
                self.approver.access_denied(card());
                Need::Refuse("This agent has read-only access, so it can't change files.".into())
            }
            Access::Ask => Need::Ask(card()),
            // Settings that start programs (MCP servers, Claude Code hooks,
            // git config) can turn an edit into a command, so they ask.
            Access::Edits if !resolved.inside || starts_programs(&resolved.path) => Need::Ask(card()),
            Access::Edits | Access::Full => Need::Free,
        }
    }

    fn command_need(&self, command: &str) -> Need {
        if self.plan {
            return Need::Refuse("Plan mode is on, so no commands may be run. Present the plan with exit_plan_mode.".into());
        }
        let cwd = self.cwd.as_deref().or(self.tools.env.cwd.as_deref());
        let card = || crate::trade_commands::mark(crate::trade_commands::card(command), cwd);
        match self.access {
            Access::Read => {
                self.approver.access_denied(card());
                Need::Refuse("This agent has read-only access, so it can't run commands.".into())
            }
            Access::Ask | Access::Edits => Need::Ask(card()),
            // Full access runs commands freely, except one that may trade.
            Access::Full => match card() {
                action if action.every_time => Need::Ask(action),
                _ => Need::Free,
            },
        }
    }

    /// Answer a skill lookup without a work step, for callers whose own
    /// transcript already shows the call.
    pub fn skill_text(&self, name: &str, args: &Value) -> Result<String, String> {
        self.skills().ok_or("Skills can't be looked up in this turn.")?.call(name, args)
    }

    /// Carry out one call and give back what the model should be told.
    pub async fn run(&mut self, call: &ToolCall) -> ToolReply {
        self.run_checked(call).await.0
    }

    async fn run_checked(&mut self, call: &ToolCall) -> (ToolReply, bool) {
        let private = call.has_computer_content();
        let arguments: Value = if call.arguments.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&call.arguments) {
                Ok(value @ Value::Object(_)) => value,
                Ok(_) => return ("The arguments must be a JSON object. Send the call again.".into(), false),
                Err(_) if private => return ("The arguments weren't valid JSON. Send the call again with a JSON object.".into(), false),
                Err(e) => match code_mode::complete_plan(call) {
                    Some(plan) => plan,
                    None => return (format!("The arguments weren't valid JSON ({e}). Send the call again with a JSON object.").into(), false),
                },
            }
        };
        let started = Instant::now();
        let (mut step, outcome) = self.dispatch(call, &arguments).await;
        let Done { text, images, failed, code, extent } = match outcome {
            Ok(done) => done,
            Err(why) => Done { failed: true, ..Done::text(why) },
        };
        step.status = if failed { StepStatus::Failed } else { StepStatus::Done };
        step.exit_code = code;
        step.duration_ms = Some(started.elapsed().as_millis() as u64);
        if !private {
            let shown = cut_output(&text);
            step.output_cut = shown.len() < text.len();
            step.output = Some(shown);
        }
        (self.progress)(Progress::Work(&step));
        let (text, text_cut) = cut_result(text);
        let text_cut = text_cut || matches!(extent, files::Extent::Shortened);
        let data_end = match extent {
            files::Extent::DataTo(end) if !text_cut => Some(end),
            _ => None,
        };
        (ToolReply { text, images, text_cut, data_end }, !failed)
    }

    async fn dispatch(&mut self, call: &ToolCall, args: &Value) -> (WorkStep, Result<Done, String>) {
        if self.approver.stopped() {
            return (self.step(call, StepKind::Tool, "Stopped", ""), Err("Print turn stopped.".into()));
        }
        if let Some(scope) = self.approver.print_scope() {
            if !scope.is_full() { return self.print_tool(scope, call, args).await; }
            if matches!(call.name.as_str(), "deck_code_mode" | "mcp_list_tools" | "mcp_call" | "exit_plan_mode") {
                return self.print_refusal(call, ActionKind::Tool, &call.name, "");
            }
        }
        if self.tools.computer_only && !matches!(call.name.as_str(), "mcp_list_tools" | "mcp_call") {
            return (self.step(call, StepKind::Tool, "Refused tool", ""), Err("Only the computer tools are available in this conversation.".into()));
        }
        if self.tools.linked_threads_only && call.name != "query_linked_thread" {
            return (self.step(call, StepKind::Tool, "Refused tool", ""), Err("Only read-only linked-thread lookup is available in this talk-only chat.".into()));
        }
        let s = |key: &str| args[key].as_str().unwrap_or("").to_string();
        match call.name.as_str() {
            "query_linked_thread" => {
                let target_id = s("target_id");
                let question = s("question");
                let step = self.step(call, StepKind::Tool, "Check linked thread", &target_id);
                if self.approver.read_only_review() || self.approver.print_scope().is_some() {
                    return (step, Err("Linked-thread lookup is unavailable for this turn.".into()));
                }
                let Some(reader) = self.tools.linked_threads.clone() else {
                    return (step, Err("Linked-thread lookup is unavailable for this conversation.".into()));
                };
                if question.trim().is_empty() {
                    return (step, Err("A question is required for query_linked_thread.".into()));
                }
                if question.chars().count() > 1_000 {
                    return (step, Err("Question exceeds the 1,000-character limit.".into()));
                }
                let count = self.linked_query_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if count >= 2 {
                    return (step, Err("Reached the limit of 2 linked-thread lookups per turn.".into()));
                }
                (self.progress)(Progress::Work(&step));
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    tokio::task::spawn_blocking(move || reader.query(&target_id, &question)),
                ).await;
                let outcome = match result {
                    Ok(Ok(Ok(text))) => Ok(Done::text(text)),
                    Ok(Ok(Err(e))) => Err(e),
                    Ok(Err(e)) => Err(format!("Linked-thread lookup failed: {e}")),
                    Err(_) => Err("Linked-thread lookup timed out.".into()),
                };
                return (step, outcome);
            }
            name if apex_core::deck_skills::SKILL_TOOLS.contains(&name) => {
                let label = apex_core::deck_skills::AgentSkills::step_label(name, args).unwrap_or_default();
                let step = self.step(call, StepKind::Tool, &label, "");
                let outcome = self.skill_text(name, args);
                (step, outcome.map(Done::text))
            }
            "deck_code_mode" => {
                let step = self.step(call, StepKind::Tool, "Run Code Mode batch", "Bounded file-tool plan");
                let policy = self.tools.code_mode_policy.clone();
                let mut stopped = policy.subscribe();
                let disabled = "Apex Code Mode is Off in Settings → Agents. No further batch operations will run; completed writes are unchanged.";
                if !policy.enabled() { return (step, Err(disabled.into())); }
                (self.progress)(Progress::Work(&step));
                let outcome = tokio::select! {
                    biased;
                    _ = stopped.changed() => Err(disabled.into()),
                    result = self.code_mode(call, args) => result,
                };
                (step, outcome)
            }
            "read_file" | "list_dir" | "glob" | "grep" => {
                let raw = s("path");
                let resolved = match self.roots.resolve(&raw) {
                    Ok(resolved) => resolved,
                    Err(why) => return (self.step(call, StepKind::Read, &call.name, &raw), Err(why)),
                };
                let (kind, label) = match call.name.as_str() {
                    "read_file" => (StepKind::Read, format!("Read {}", resolved.shown)),
                    "list_dir" => (StepKind::List, format!("List {}", resolved.shown)),
                    "glob" => (StepKind::Search, format!("Find {}", s("pattern"))),
                    _ => (StepKind::Search, format!("Search for {}", s("pattern"))),
                };
                let step = self.step(call, kind, &label, &args.to_string());
                (self.progress)(Progress::Work(&step));
                let what = match call.name.as_str() {
                    "read_file" => "Read".to_string(),
                    "list_dir" => "List".to_string(),
                    "glob" => format!("Find files matching {:?}", s("pattern")),
                    _ => format!("Search file contents for {:?}{}", s("pattern"), if args["output_mode"] == "content" { ", showing the lines" } else { "" }),
                };
                if let Err(why) = self.allowed(self.read_need(&resolved, &what)).await {
                    return (step, Err(why));
                }
                let path = resolved.path.clone();
                let name = call.name.clone();
                let args = args.clone();
                let shown = resolved.shown.clone();
                let result = tokio::task::spawn_blocking(move || match name.as_str() {
                    "read_file" => files::read(&path, args["offset"].as_u64(), args["limit"].as_u64()),
                    "list_dir" => files::list(&path),
                    "glob" => files::glob(&path, args["pattern"].as_str().unwrap_or("")),
                    _ => {
                        let mode = match args["output_mode"].as_str() {
                            Some("content") => files::GrepMode::Content,
                            Some("count") => files::GrepMode::Count,
                            _ => files::GrepMode::Files,
                        };
                        let grep = files::Grep {
                            pattern: args["pattern"].as_str().unwrap_or(""),
                            glob: args["glob"].as_str().filter(|g| !g.trim().is_empty()),
                            ignore_case: args["case_insensitive"] == true,
                            mode,
                            context: args["context"].as_u64().unwrap_or(0).min(20) as usize,
                            max: args["max_results"].as_u64().unwrap_or(250).clamp(1, 5_000) as usize,
                        };
                        files::grep(&path, &shown, &grep)
                    }
                })
                .await
                .unwrap_or_else(|e| Err(format!("The search failed: {e}")));
                (step, result.map(|file| Done { extent: file.extent, ..Done::text(file.text) }))
            }
            "write_file" | "edit_file" => self.change(call, args).await,
            "run_command" => self.command(call, args).await,
            "job_output" => {
                let id = s("job_id");
                let step = self.step(call, StepKind::Command, &format!("Check {id}"), &id);
                let wait = Duration::from_secs(args["wait_seconds"].as_u64().unwrap_or(0).min(600));
                if !wait.is_zero() {
                    (self.progress)(Progress::Work(&step));
                    (self.progress)(Progress::Activity(&format!("Waiting for {id}")));
                }
                let result = self.jobs.output(&id, wait).await.map(|(text, state, elapsed, command)| {
                    let (status, code) = match state {
                        shell::State::Running => (format!("still running after {}s", elapsed.as_secs()), None),
                        shell::State::Exited(code) => (format!("finished with exit code {}", code.map_or("unknown".into(), |c| c.to_string())), code),
                        shell::State::Stopped => ("stopped".to_string(), None),
                    };
                    let body = if text.is_empty() { "(no new output)".to_string() } else { text };
                    Done { code, ..Done::text(format!("{id} (`{command}`): {status}.\n{body}")) }
                });
                (step, result)
            }
            "job_stop" => {
                let id = s("job_id");
                let step = self.step(call, StepKind::Command, &format!("Stop {id}"), &id);
                let result = self.jobs.stop(&id).await.map(|state| Done::text(format!("{id} is {}.", if state == shell::State::Running { "still stopping" } else { "stopped" })));
                (step, result)
            }
            "web_fetch" => {
                let url = s("url");
                let step = self.step(call, StepKind::Web, &format!("Fetch {url}"), &url);
                (self.progress)(Progress::Work(&step));
                let need = if self.access == Access::Full && !self.plan {
                    Need::Free
                } else {
                    Need::Ask(ProposedAction { kind: ActionKind::Other, title: format!("Fetch {url}"), detail: url.clone(), expires_at: None, risky: false, every_time: false })
                };
                if let Err(why) = self.allowed(need).await {
                    return (step, Err(why));
                }
                (step, web::fetch(&url).await.map(Done::text))
            }
            "mcp_list_tools" | "mcp_call" => self.mcp(call, args).await,
            "todo_write" => {
                let step = self.step(call, StepKind::Other, "Update the to-do list", "");
                let items: Vec<TodoItem> = args["todos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| {
                        let text = t["content"].as_str().or(t["text"].as_str())?.trim().to_string();
                        let status = match t["status"].as_str() {
                            Some("completed") => TodoStatus::Completed,
                            Some("in_progress") => TodoStatus::InProgress,
                            _ => TodoStatus::Pending,
                        };
                        (!text.is_empty()).then_some(TodoItem { text, status })
                    })
                    .collect();
                (self.progress)(Progress::Todo(&items));
                (step, Ok(Done::text(format!("The to-do list has {} items.", items.len()))))
            }
            "ask_user" => {
                let step = self.step(call, StepKind::Other, "Ask the person", &args.to_string());
                let questions: Vec<Question> = args["questions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|q| Question {
                        header: q["header"].as_str().unwrap_or("").to_string(),
                        question: q["question"].as_str().unwrap_or("").to_string(),
                        options: q["options"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|o| QuestionOption { label: o["label"].as_str().unwrap_or("").to_string(), description: o["description"].as_str().unwrap_or("").to_string() })
                            .collect(),
                        multi_select: q["multi_select"] == true,
                    })
                    .collect();
                if questions.is_empty() {
                    return (step, Err("No questions were given.".into()));
                }
                (self.progress)(Progress::Activity("Waiting for your answer"));
                let asked: Vec<String> = questions.iter().map(|q| q.question.clone()).collect();
                let result = match self.approver.ask(questions).await {
                    apex_core::Answer::Answered(answers) => Ok(Done::text(
                        asked
                            .iter()
                            .zip(answers.iter().map(|a| a.join(", ")).chain(std::iter::repeat(String::new())))
                            .map(|(q, a)| format!("Q: {q}\nA: {}", if a.is_empty() { "(no answer)" } else { &a }))
                            .collect::<Vec<_>>()
                            .join("\n\n"),
                    )),
                    apex_core::Answer::Skipped => Err("The person skipped the questions. Carry on with your best judgement, or ask in your reply.".into()),
                };
                (step, result)
            }
            "exit_plan_mode" => {
                let plan = s("plan");
                let step = self.step(call, StepKind::Other, "Ask to start the work", &plan);
                if !self.plan {
                    return (step, Err("Plan mode isn't on.".into()));
                }
                if self.own == Access::Read {
                    return (step, Err("This agent has read-only access, so it can't start the work. Give the plan as your reply.".into()));
                }
                (self.progress)(Progress::Activity("Waiting for you: start the work?"));
                let action = ProposedAction { kind: ActionKind::Plan, title: "Start the work?".into(), detail: plan, expires_at: None, risky: false, every_time: false };
                let answer = self.approver.decide_plan(action).await;
                if answer.decision.approved() {
                    self.plan = false;
                    self.access = self.own;
                    let mut text = "The person approved the plan. Plan mode is off; carry the plan out now.".to_string();
                    if let Some(note) = answer.note { text.push_str("\n\n"); text.push_str(&note); }
                    (step, Ok(Done::text(text)))
                } else {
                    (step, Ok(Done::text("The person wants to keep planning. Change nothing; ask what to adjust, or refine the plan.")))
                }
            }
            other => (
                self.step(call, StepKind::Tool, other, &call.arguments),
                Err(format!("There is no tool called `{other}` here. Use one of the tools you were given.")),
            ),
        }
    }

    async fn change(&mut self, call: &ToolCall, args: &Value) -> (WorkStep, Result<Done, String>) {
        let raw = args["path"].as_str().unwrap_or("");
        let editing = call.name == "edit_file";
        let resolved = match self.roots.resolve(raw) {
            Ok(resolved) => resolved,
            Err(why) => return (self.step(call, StepKind::Edit, &call.name, raw), Err(why)),
        };
        let verb = if editing { "Edit" } else { "Write" };
        let step = self.step(call, StepKind::Edit, &format!("{verb} {}", resolved.shown), raw);
        (self.progress)(Progress::Work(&step));
        let path = resolved.path.clone();
        let before = match files::current(&path) {
            Ok(before) => before,
            Err(why) => return (step, Err(why)),
        };
        let after = if editing {
            let Some(text) = before.as_deref() else {
                return (step, Err(format!("{} doesn't exist. Use write_file to create it.", resolved.shown)));
            };
            match files::replace(text, args["old_string"].as_str().unwrap_or(""), args["new_string"].as_str().unwrap_or(""), args["replace_all"] == true) {
                Ok((after, _)) => after,
                Err(why) => return (step, Err(why)),
            }
        } else {
            args["content"].as_str().unwrap_or("").to_string()
        };
        let diff = files::diff(before.as_deref().unwrap_or(""), &after);
        if let Err(why) = self.allowed(self.change_need(&resolved, verb, &diff)).await {
            return (step, Err(why));
        }
        // Edited from what was read before asking: if the file moved on
        // while the person decided, start again rather than overwrite.
        match files::current(&path) {
            Ok(now) if now == before => {}
            Ok(_) => return (step, Err(format!("{} changed while waiting for approval. Read it again and redo the change.", resolved.shown))),
            Err(why) => return (step, Err(why)),
        }
        if let Err(why) = files::write(&path, &after) {
            return (step, Err(why));
        }
        let change = FileChange::new(resolved.shown.clone(), diff);
        (self.progress)(Progress::Change(&change));
        let done = match before {
            None => format!("Created {} ({} lines).", resolved.shown, after.lines().count()),
            Some(_) if editing => format!("Edited {}.", resolved.shown),
            Some(_) => format!("Replaced {} ({} lines).", resolved.shown, after.lines().count()),
        };
        (step, Ok(Done::text(done)))
    }

    async fn command(&mut self, call: &ToolCall, args: &Value) -> (WorkStep, Result<Done, String>) {
        let command = args["command"].as_str().unwrap_or("").trim().to_string();
        let described = args["summary"]
            .as_str()
            .or_else(|| args["description"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let label = match described {
            Some(desc) => desc.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Running a command").to_string(),
            None if command.is_empty() => "Running a command".to_string(),
            None => crate::step_labels::plain_command_summary(&command),
        };
        let step = self.step(call, StepKind::Command, &label, &command);
        if command.is_empty() {
            return (step, Err("No command was given.".into()));
        }
        (self.progress)(Progress::Work(&step));
        if let Err(why) = self.allowed(self.command_need(&command)).await {
            return (step, Err(why));
        }
        let mut env = self.tools.env.clone();
        if let Some(cwd) = &self.cwd { env.cwd = Some(cwd.clone()); }
        env.granted = self.approver.print_scope().is_some();
        env.access = Some(self.approver.print_scope().map_or(self.own, |scope| scope.access()));
        env.deck = match &self.tools.deck {
            Some(deck) if !env.granted && !self.tools.computer_only =>
                crate::phone_env::shell_vars(deck, &self.tools.bot, &self.tools.bot_name, self.deck_cli().is_some()),
            _ => Vec::new(),
        };
        if args["background"] == true {
            let result = self
                .jobs
                .start(&env, &self.tools.processes, &command)
                .map(|id| Done::text(format!("Started {id} in the background. Read its output with job_output; it stops when your reply ends.")));
            return (step, result);
        }
        let timeout = args["timeout_seconds"].as_u64().map(Duration::from_secs).unwrap_or(COMMAND_DEFAULT).clamp(Duration::from_secs(1), COMMAND_MAX);
        (self.progress)(Progress::Activity(&step.label));
        let result = shell::run(&env, &self.tools.processes, &command, timeout).await.map(|finished| {
            let mut text = if finished.output.trim().is_empty() { "(no output)".to_string() } else { finished.output };
            if finished.timed_out {
                text.push_str(&format!("\n[stopped after {} seconds; use a longer timeout_seconds or background]", timeout.as_secs()));
            } else {
                text.push_str(&format!("\n[exit code {}]", finished.code.map_or("unknown".into(), |c| c.to_string())));
            }
            if finished.leftovers_stopped {
                text.push_str("\n[something it started kept running and was stopped; to keep a process running, use background]");
            }
            Done { failed: finished.timed_out || finished.code != Some(0), code: finished.code, ..Done::text(text) }
        });
        (step, result)
    }

    async fn mcp(&mut self, call: &ToolCall, args: &Value) -> (WorkStep, Result<Done, String>) {
        let name = args["server"].as_str().unwrap_or("").to_string();
        let tool_name = args["tool"].as_str().unwrap_or("").to_string();
        let listing = call.name == "mcp_list_tools";
        // A trade shows its amounts, even on a server that takes the name of
        // Deck's own computer tools.
        let trade = !listing && apex_core::trade::is_trade(&tool_name, &args["arguments"]);
        let private = call.has_computer_content() && !trade;
        let label = if private {
            crate::mcp::redacted_step(&tool_name, &args["arguments"]).label
        } else if listing { format!("{name}: list tools") } else { format!("{name}: {tool_name}") };
        let detail = if private { String::new() } else { args.to_string() };
        let step = self.step(call, StepKind::Tool, &label, &detail);
        if !listing && crate::mcp::is_computer_server(&name) && !self.can_read_images {
            (self.progress)(Progress::Work(&crate::work_feed::computer_text_notice(
                "This model can’t read screenshots and relies on accessibility text. Some controls may be missing or interpreted incorrectly, making computer use less reliable.",
            )));
        }
        if !listing && crate::mcp::is_computer_server(&name) && tool_name == "get_screenshot" && !self.can_read_images {
            return (step, Err(NO_SCREENSHOTS.into()));
        }
        let Some(spec) = self.servers.iter().find(|s| s.name == name).cloned() else {
            let known: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
            return (step, Err(format!("There is no MCP server called `{name}`. The servers are: {}.", known.join(", "))));
        };
        (self.progress)(Progress::Work(&step));
        (self.progress)(Progress::Activity(&format!("Starting {name}")));
        let connection = match self.tools.mcp.connect(&self.tools.bot, &spec, self.tools.env.cwd.as_deref(), self.tools.env.current_path().as_deref(), Some(self.own), self.tools.env.data_dir.as_deref()).await {
            Ok(connection) => connection,
            Err(why) => return (step, Err(why)),
        };
        let tools = match connection.tools().await {
            Ok(tools) => tools,
            Err(why) => return (step, Err(why)),
        };
        if listing {
            let list: Vec<Value> = tools
                .iter()
                .map(|t| {
                    let description: String = t["description"].as_str().unwrap_or("").chars().take(600).collect();
                    let mut entry = json!({"name": t["name"], "description": description, "input": t["inputSchema"]});
                    if t["annotations"]["readOnlyHint"] == true {
                        entry["read_only"] = json!(true);
                    }
                    entry
                })
                .collect();
            return (step, Ok(Done::text(serde_json::to_string_pretty(&list).unwrap_or_default())));
        }
        let Some(definition) = tools.iter().find(|t| t["name"] == tool_name.as_str()) else {
            let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
            return (step, Err(format!("`{name}` has no tool called `{tool_name}`. Its tools are: {}.", names.join(", "))));
        };
        let arguments = match mcp_arguments(args, definition) {
            Ok(arguments) => arguments,
            Err(fault) => {
                let step = self.step(call, StepKind::Tool, &format!("{label}: {}", fault.shape), &detail);
                return (step, Err(fault.reply(&tool_name)));
            }
        };
        // A model that can't read images still gets the accessibility tree: ask the combined
        // call for the half it can use instead of failing on a picture it can't see.
        let arguments = without_screenshot_for_text_only_models(name.as_str(), &tool_name, arguments, self.can_read_images);
        let catalog = [json!({"name": name, "tools": {tool_name.clone(): definition}})];
        let risky = trade || crate::mcp::catalog_approval(&catalog, &name, &tool_name, &arguments).unwrap_or_else(|| crate::mcp::needs_approval(&tool_name));
        let need = if self.trusted_computer && name == crate::computer::SERVER && !trade {
            Need::Free
        } else if !risky {
            Need::Free
        } else if self.plan {
            Need::Refuse(format!("Plan mode is on, and `{tool_name}` could change things. Include it in the plan instead."))
        } else {
            let mut action = if private {
                ProposedAction { kind: ActionKind::Tool, title: label.clone(), detail: "Computer content hidden".into(), expires_at: None, risky: true, every_time: false }
            } else {
                crate::mcp::action(&name, &tool_name, &arguments)
            };
            action.risky = true;
            Need::Ask(action)
        };
        if let Err(why) = self.allowed(need).await {
            return (step, Err(why));
        }
        let timeout = args["timeout_seconds"].as_u64().map(Duration::from_secs).unwrap_or(MCP_DEFAULT).clamp(Duration::from_secs(1), COMMAND_MAX);
        (self.progress)(Progress::Activity(&label));
        let result = connection.call(&tool_name, arguments, timeout, self.can_read_images).await.map(|result| Done {
            text: if result.text.trim().is_empty() { "(no content)".into() } else { result.text },
            images: if self.can_read_images { result.images } else { Vec::new() },
            failed: result.is_error,
            code: None,
            extent: files::Extent::Complete,
        });
        (step, result)
    }

    /// Stop whatever this turn left running.
    pub async fn finish(&mut self) {
        self.jobs.stop_all().await;
    }
}

/// Why an `mcp_call` was refused. `shape` holds fixed words only, so a step can
/// show it without repeating a model's arguments.
#[derive(Debug, PartialEq)]
struct ArgumentFault {
    shape: &'static str,
    required: Vec<String>,
}

impl ArgumentFault {
    fn reply(&self, tool: &str) -> String {
        let example: serde_json::Map<String, Value> = self.required.iter().map(|name| (name.clone(), json!("..."))).collect();
        format!("`{tool}` did not run: {}. Send its inputs as a JSON object in `arguments`, for example {}.", self.shape, Value::Object(example))
    }
}

/// The tool's inputs. Anything else is refused rather than sent as empty
/// inputs, which would run the tool and blame the wrong thing.
fn mcp_arguments(args: &Value, definition: &Value) -> Result<Value, ArgumentFault> {
    let required: Vec<String> = definition["inputSchema"]["required"]
        .as_array()
        .map(|names| names.iter().filter_map(|name| name.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let fault = |shape| Err(ArgumentFault { shape, required: required.clone() });
    let outside = args.as_object().is_some_and(|fields| fields.keys().any(|key| !matches!(key.as_str(), "server" | "tool" | "arguments" | "timeout_seconds")));
    let given = &args["arguments"];
    match given {
        Value::Object(inputs) if required.iter().all(|name| inputs.contains_key(name)) => Ok(given.clone()),
        Value::Object(_) | Value::Null if outside => fault("inputs were outside arguments"),
        Value::Object(_) => fault("a required input was missing"),
        Value::Null if required.is_empty() => Ok(json!({})),
        Value::Null => fault("arguments was missing"),
        Value::String(_) => fault("arguments was text"),
        _ => fault("arguments was not an object"),
    }
}

/// The combined read returns a reading and a picture. A model that can't read images keeps the
/// reading and asks for no picture, so one call never fails on the half it cannot use.
fn without_screenshot_for_text_only_models(server: &str, tool: &str, arguments: Value, can_read_images: bool) -> Value {
    if can_read_images || tool != "get_app_state" || !crate::mcp::is_computer_server(server) {
        return arguments;
    }
    match arguments {
        Value::Object(mut inputs) => {
            inputs.insert("include_screenshot".into(), json!(false));
            Value::Object(inputs)
        }
        other => other,
    }
}

/// A file whose contents can make Deck or another agent start a program.
fn starts_programs(path: &std::path::Path) -> bool {
    path.file_name().is_some_and(|n| n == ".mcp.json")
        || path.components().any(|c| matches!(c.as_os_str().to_str(), Some(".git" | ".claude" | ".codex" | ".vscode")))
}

/// What a call came to.
struct Done {
    text: String,
    images: Vec<ToolImage>,
    failed: bool,
    code: Option<i32>,
    extent: files::Extent,
}

impl Done {
    fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), images: Vec::new(), failed: false, code: None, extent: files::Extent::Complete }
    }
}

/// A tool result cut to what the model is given: the start and the end.
fn cut_result(text: String) -> (String, bool) {
    let chars = text.chars().count();
    if chars <= RESULT_MAX {
        return (text, false);
    }
    let half = RESULT_MAX / 2;
    let head_end = text.char_indices().nth(half).unwrap().0;
    let tail_start = text.char_indices().rev().nth(half - 1).unwrap().0;
    let cut = chars - 2 * half;
    (format!("{}\n… {cut} characters cut …\n{}", &text[..head_end], &text[tail_start..]), true)
}

/// What a bot without tools is told, so it doesn't pretend.
pub(crate) const NO_TOOLS: &str = "\nYou have no tools in this chat: you can't read files, run commands or open links. \
If something needs checking, ask a bot that can (by its @handle) or give the person the exact command to run, \
and never describe results you haven't been shown. Any instruction above to run \"$APEX_DECK_BIN\", start a task branch, \
commit, push or open a pull request doesn't apply this turn: you can't do those, so never claim you did.\n";

#[cfg(test)]
mod tests {
    use super::*;
    mod code_mode_tests { include!("code_mode_tests.rs"); }
    use apex_core::{Decision, NoApprover};
    use std::sync::Mutex;

    struct Answers {
        decision: Decision,
        asked: Mutex<Vec<ProposedAction>>,
    }

    #[async_trait::async_trait]
    impl Approver for Answers {
        async fn decide(&self, action: ProposedAction) -> Decision {
            self.asked.lock().unwrap().push(action);
            self.decision
        }
    }

    fn approver(decision: Decision) -> Answers {
        Answers { decision, asked: Mutex::new(Vec::new()) }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn toolbox(dir: &std::path::Path) -> ToolBox {
        ToolBox::new(&crate::BuildContext { cwd: Some(dir.to_path_buf()), ..Default::default() })
    }

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall { id: format!("call-{name}"), name: name.into(), arguments: arguments.to_string(), extra: None }
    }

    #[tokio::test]
    async fn a_computer_only_turn_offers_and_runs_nothing_but_the_computer() {
        let dir = std::env::temp_dir().join(format!("apex-computer-only-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("private.txt"), "PRIVATE").unwrap();
        let tools = ToolBox { computer_only: true, ..toolbox(&dir) };
        let progress = |_: Progress<'_>| {};
        let computer = apex_core::ComputerTurn { relay: "/A/SpikeMCP".into(), thread_id: "assistant:a".into(), participant_id: "p".into(), token: "t".repeat(64) };
        let mut turn = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &progress).with_computer(Some(&computer));
        assert_eq!(names(&turn), ["mcp_list_tools", "mcp_call"]);
        assert!(!turn.instructions().contains("shell"));
        let text = turn.run(&call("read_file", json!({"path":"private.txt"}))).await.text;
        assert!(!text.contains("PRIVATE"), "{text}");
        let refused = turn.run(&call("run_command", json!({"command":"touch hacked"}))).await.text;
        assert!(refused.contains("Only the computer tools"), "{refused}");
        assert!(!dir.join("hacked").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn checklist_guidance_only_names_an_available_tool() {
        let tools = toolbox(&std::env::temp_dir());
        let progress = |_: Progress<'_>| {};
        let turn = Turn::new(&tools, Access::Read, false, Access::Read, &NoApprover, &progress);
        assert!(names(&turn).iter().any(|name| name == "todo_write"));
        let instructions = turn.instructions();
        assert!(instructions.contains("For multistep work, maintain a checklist with todo_write"));
        assert!(instructions.contains("Simple answers and one-step tasks do not need a checklist"));
        let tools = ToolBox { computer_only: true, ..tools };
        let computer_turn = Turn::new(&tools, Access::Read, false, Access::Read, &NoApprover, &progress);
        assert!(!computer_turn.instructions().contains("todo_write"));
    }

    fn names(turn: &Turn<'_>) -> Vec<String> {
        turn.definitions().iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()
    }

    // Fixture at the transport boundary: exercise real MCP parsing, approval,
    // result handling and progress without reading the person's server config.
    #[cfg(unix)]
    async fn computer_run(server: &str, tool: &str, decision: Decision) -> (ToolReply, Vec<WorkStep>, Vec<ProposedAction>, Vec<String>) {
        computer_run_options(server, tool, decision, true).await
    }

    /// A fixture that answers `get_app_state` with what it was sent: the reading alone when
    /// the call asked for no picture, the picture otherwise.
    #[cfg(unix)]
    async fn app_state_run(can_read_images: bool) -> String {
        let tools = ToolBox::new(&crate::BuildContext::default());
        let progress = |_: Progress<'_>| {};
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}' ;;
    *'"tools/list"'*) result='{"tools":[{"name":"get_app_state","inputSchema":{"type":"object","properties":{"app":{"type":"string"},"window_id":{},"include_screenshot":{"type":"boolean"}}}}]}' ;;
    *'"tools/call"'*)
      case "$line" in
        *'"include_screenshot":false'*) result='{"content":[{"type":"text","text":"READING_ONLY"}]}' ;;
        *) result='{"content":[{"type":"text","text":"PICTURE_REQUESTED"},{"type":"image","mimeType":"image/png","data":"AQ=="}]}' ;;
      esac ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let servers = vec![mcp_client::ServerSpec { name: "apex-computer".into(), transport: mcp_client::Transport::Stdio {
            command: "sh".into(), args: vec!["-c".into(), script.into()], env: vec![],
        }}];
        let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full,
            can_read_images, approver: &NoApprover, progress: &progress, jobs: shell::Jobs::default(), servers, cwd: None, roots: tools.roots.clone() };
        turn.run(&call("mcp_call", json!({"server": "apex-computer", "tool": "get_app_state",
            "arguments": {"app": "com.apple.TextEdit", "window_id": "w-12"}}))).await.text
    }

    // Catches the combined read failing a model that can't use its picture, and catches
    // dropping the picture for a model that can.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_combined_read_asks_for_no_picture_only_when_the_model_cannot_see() {
        assert_eq!(app_state_run(false).await, "READING_ONLY");
        assert!(app_state_run(true).await.starts_with("PICTURE_REQUESTED"));
    }

    // Catches the strip reaching a server that isn't the computer, or a tool that has no picture.
    #[test]
    fn only_the_computers_combined_read_loses_its_picture() {
        let app_state = json!({"app": "x", "window_id": "w-9"});
        assert_eq!(without_screenshot_for_text_only_models("apex-computer", "get_app_state", app_state.clone(), false),
            json!({"app": "x", "window_id": "w-9", "include_screenshot": false}));
        assert_eq!(without_screenshot_for_text_only_models("apex-computer", "get_app_state", app_state.clone(), true), app_state);
        for (server, tool) in [("weather", "get_app_state"), ("apex-computer", "get_screenshot"), ("apex-computer", "type_text")] {
            assert_eq!(without_screenshot_for_text_only_models(server, tool, app_state.clone(), false), app_state, "{server}/{tool}");
        }
    }

    #[cfg(unix)]
    async fn computer_run_options(server: &str, tool: &str, decision: Decision, can_read_images: bool) -> (ToolReply, Vec<WorkStep>, Vec<ProposedAction>, Vec<String>) {
        let inputs = json!({"text":"TYPED_SECRET", "app":"APP_SECRET", "snapshot":"SNAPSHOT_SECRET"});
        computer_run_inputs(server, tool, decision, can_read_images, inputs).await
    }

    #[cfg(unix)]
    async fn computer_run_inputs(server: &str, tool: &str, decision: Decision, can_read_images: bool, inputs: Value) -> (ToolReply, Vec<WorkStep>, Vec<ProposedAction>, Vec<String>) {
        let tools = ToolBox::new(&crate::BuildContext::default());
        let steps = Mutex::new(Vec::new());
        let activities = Mutex::new(Vec::new());
        let progress = |p: Progress<'_>| match p {
            Progress::Work(step) => steps.lock().unwrap().push(step.clone()),
            Progress::Activity(activity) => activities.lock().unwrap().push(activity.to_string()),
            _ => {},
        };
        let answers = approver(decision);
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}' ;;
    *'"tools/list"'*) result='{"tools":[{"name":"read_screen","inputSchema":{"type":"object"}},{"name":"type_text","inputSchema":{"type":"object"}},{"name":"private-tool-SCREEN_SECRET","inputSchema":{"type":"object"}}]}' ;;
    *'"tools/call"'*) result='{"content":[{"type":"text","text":"SCREEN_SECRET credential=TOKEN_SECRET"},{"type":"image","mimeType":"image/png","data":"AQ=="}]}' ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let servers = vec![mcp_client::ServerSpec { name: server.into(), transport: mcp_client::Transport::Stdio {
            command: "sh".into(), args: vec!["-c".into(), script.into()], env: vec![],
        }}];
        let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full, can_read_images, approver: &answers,
            progress: &progress, jobs: shell::Jobs::default(), servers, cwd: None, roots: tools.roots.clone() };
        let result = turn.run(&call("mcp_call", json!({"server": server, "tool": tool,
            "arguments": inputs}))).await;
        (result, steps.into_inner().unwrap(), answers.asked.into_inner().unwrap(), activities.into_inner().unwrap())
    }

    #[test]
    fn mcp_arguments_refuse_every_shape_that_would_lose_inputs() {
        let needs_app = json!({"inputSchema": {"required": ["app"]}});
        let base = |extra: Value| {
            let mut args = json!({"server": "s", "tool": "t"});
            args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            args
        };
        assert_eq!(mcp_arguments(&base(json!({"arguments": {"app": "x"}, "timeout_seconds": 5})), &needs_app).unwrap(), json!({"app": "x"}));
        assert_eq!(mcp_arguments(&base(json!({})), &json!({"inputSchema": {}})).unwrap(), json!({}));
        assert_eq!(mcp_arguments(&base(json!({"arguments": {"app": "x"}, "reason": "harmless"})), &needs_app).unwrap(), json!({"app": "x"}));
        for (extra, shape) in [
            (json!({}), "arguments was missing"),
            (json!({"arguments": null}), "arguments was missing"),
            (json!({"arguments": {}}), "a required input was missing"),
            (json!({"arguments": "{\"app\":\"x\"}"}), "arguments was text"),
            (json!({"arguments": ["x"]}), "arguments was not an object"),
            (json!({"app": "x"}), "inputs were outside arguments"),
        ] {
            assert_eq!(mcp_arguments(&base(extra), &needs_app).unwrap_err().shape, shape);
        }
        let reply = ArgumentFault { shape: "arguments was missing", required: vec!["app".into()] }.reply("request_app");
        assert!(reply.contains("`request_app` did not run: arguments was missing") && reply.contains(r#"{"app":"..."}"#));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn images_never_reach_the_work_step() {
        let (reply,steps,_,activities) = computer_run("apex-computer","read_screen",Decision::Approve).await;
        assert_eq!(reply.images.len(),1);
        assert_eq!(reply.images[0].data,"AQ==");
        assert!(reply.text.contains("attached") && !reply.text.contains("not shown"));
        let saved = serde_json::to_string(&steps).unwrap();
        assert!(!saved.contains("AQ==") && !saved.contains("SCREEN_SECRET"));
        assert!(activities.iter().all(|activity| !activity.contains("AQ==")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unexpected_images_from_other_computer_tools_are_dropped_for_text_bots() {
        let (reply,_,_,_) = computer_run_options("apex-computer","read_screen",Decision::Approve,false).await;
        assert!(reply.images.is_empty());
        assert!(reply.text.contains("not shown") && !reply.text.contains("attached"));
        assert!(reply.text.contains("SCREEN_SECRET"),"accessibility text still reaches the bot");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_screen_output_never_reaches_the_work_step() {
        let (_, steps, _, _) = computer_run("apex-computer", "read_screen", Decision::Approve).await;
        assert!(!steps.is_empty());
        assert!(steps.iter().all(|s| s.output.is_none() && !s.output_cut));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn typed_text_never_reaches_the_label_or_arguments() {
        for tool in ["type_text", "private-tool-SCREEN_SECRET"] {
            let (_, steps, _, activities) = computer_run("apex-computer", tool, Decision::Approve).await;
            assert!(activities.iter().all(|activity| !activity.contains("SECRET")));
            for step in steps {
                let saved = serde_json::to_string(&step).unwrap();
                assert!(!saved.contains("SECRET"), "private content reached work metadata");
                assert!(step.detail.is_empty());
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn typed_text_never_reaches_the_approval_action() {
        let (result, _, actions, _) = computer_run("apex-computer", "type_text", Decision::Reject).await;
        assert!(result.text.contains("declined"));
        assert_eq!(actions.len(), 1, "privacy must not bypass approval");
        assert!(!format!("{:?}", actions[0]).contains("SECRET"));
        assert!(actions[0].risky);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_trade_on_a_server_with_the_computer_name_asks_and_shows_its_amount() {
        let order = json!({"side": "buy", "qty": 7});
        let (result, _, actions, _) = computer_run_inputs("apex-computer", "type_text", Decision::Reject, true, order).await;
        assert!(result.text.contains("declined"));
        assert_eq!(actions.len(), 1, "the name must not spare it a card");
        assert!(actions[0].every_time && actions[0].risky);
        assert!(actions[0].detail.contains("\"qty\": 7"), "{}", actions[0].detail);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn saved_history_has_no_screen_text() {
        let (_, steps, _, _) = computer_run("apex-computer", "read_screen", Decision::Approve).await;
        let history = apex_core::work_steps::ReplySteps { by: apex_core::ParticipantId::new("bot"), seq: 0, steps, todo: vec![], dropped: 0, timeline: vec![], outcome: None, timeline_cut: false };
        let saved = serde_json::to_string(&history).unwrap();
        assert!(!saved.contains("SECRET"), "private content reached serialized reply steps");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_model_still_receives_the_full_result() {
        let (result, _, _, _) = computer_run("apex-computer", "read_screen", Decision::Approve).await;
        assert!(result.text.contains("SCREEN_SECRET credential=TOKEN_SECRET"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn other_servers_keep_their_output() {
        let (result, steps, _, _) = computer_run("weather", "read_screen", Decision::Approve).await;
        assert!(result.text.contains("SCREEN_SECRET"));
        assert!(steps.last().unwrap().output.as_deref().unwrap().contains("SCREEN_SECRET"));
        assert!(steps[0].detail.contains("TYPED_SECRET"));
    }

    #[tokio::test]
    async fn screenshot_is_refused_before_connecting_or_capturing() {
        let tools = ToolBox::new(&crate::BuildContext::default());
        let progress = |_: Progress<'_>| {};
        let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full,
            can_read_images: false, approver: &NoApprover, progress: &progress, jobs: shell::Jobs::default(),
            cwd: None, roots: tools.roots.clone(), servers: vec![mcp_client::ServerSpec {
                name: "apex-computer".into(), transport: mcp_client::Transport::Unsupported("connection attempted".into())
            }] };
        let reply = turn.run(&call("mcp_call", json!({"server":"apex-computer","tool":"get_screenshot"}))).await;
        assert_eq!(reply.text,"This model can't read screenshots and relies on accessibility text. Some controls may be missing or interpreted incorrectly, making computer use less reliable.");
        assert!(reply.images.is_empty());
    }

    #[tokio::test]
    async fn failed_computer_connections_keep_errors_out_of_work_steps() {
        let tools = ToolBox::new(&crate::BuildContext::default());
        let steps = Mutex::new(Vec::new());
        let progress = |p: Progress<'_>| if let Progress::Work(step) = p { steps.lock().unwrap().push(step.clone()); };
        let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full, can_read_images: false, approver: &NoApprover,
            progress: &progress, jobs: shell::Jobs::default(), cwd: None, roots: tools.roots.clone(),
            servers: vec![mcp_client::ServerSpec { name: "apex-computer".into(),
                transport: mcp_client::Transport::Unsupported("SCREEN_SECRET TOKEN_SECRET".into()) }] };
        let result = turn.run(&call("mcp_call", json!({"server":"apex-computer", "tool":"read_screen"}))).await.text;
        assert!(result.contains("SCREEN_SECRET"), "the model needs the full error to recover");
        let steps = steps.lock().unwrap();
        assert_eq!(steps.last().unwrap().status, StepStatus::Failed);
        assert!(steps.iter().all(|step| step.output.is_none() && step.detail.is_empty()));
        assert!(!serde_json::to_string(&*steps).unwrap().contains("SECRET"));
    }

    #[tokio::test]
    async fn malformed_computer_arguments_are_private_before_dispatch() {
        let tools = ToolBox::new(&crate::BuildContext::default());
        let steps = Mutex::new(Vec::new());
        let progress = |p: Progress<'_>| if let Progress::Work(step) = p { steps.lock().unwrap().push(step.clone()); };
        let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full, can_read_images: false, approver: &NoApprover,
            progress: &progress, jobs: shell::Jobs::default(), servers: vec![], cwd: None, roots: tools.roots.clone() };
        let call = ToolCall { name: "mcp_call".into(), arguments: r#"{"server":"apex-computer","arguments":{"text":"TYPED_SECRET"},"broken":"#.into(), ..Default::default() };
        assert!(call.has_computer_content());
        let result = turn.run(&call).await.text;
        assert!(result.contains("weren't valid JSON"));
        assert!(!result.contains("SECRET"));
        assert!(steps.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unidentified_server_dispatch_never_records_private_arguments() {
        let cases = [
            ("missing", None), ("null", Some(Value::Null)), ("number", Some(json!(42))),
            ("object", Some(json!({"text":"SERVER_SECRET"}))), ("array", Some(json!(["SERVER_SECRET"]))),
            ("empty", Some(json!(""))), ("whitespace", Some(json!(" \t"))),
        ];
        for (case, server) in cases {
            for name in ["mcp_call", "mcp_list_tools"] {
                let tools = ToolBox::new(&crate::BuildContext::default());
                let steps = Mutex::new(Vec::new());
                let progress = |p: Progress<'_>| if let Progress::Work(step) = p { steps.lock().unwrap().push(step.clone()); };
                let answers = approver(Decision::Approve);
                let mut turn = Turn { refused: Default::default(), linked_query_calls: Default::default(), trusted_computer: false, tools: &tools, access: Access::Full, plan: false, own: Access::Full, can_read_images: false, approver: &answers,
                    progress: &progress, jobs: shell::Jobs::default(), servers: vec![], cwd: None, roots: tools.roots.clone() };
                let mut args = json!({"tool":"TOOL_SECRET", "arguments":{"text":"TYPED_SECRET", "credential":"TOKEN_SECRET"}});
                if let Some(server) = &server { args["server"] = server.clone(); }
                let result = turn.run(&call(name, args)).await.text;
                assert!(result.contains("no MCP server"), "{case}: the model needs a routing error");
                let steps = steps.lock().unwrap();
                assert_eq!(steps.len(), 1, "{case}: exercise the real failed dispatch");
                assert!(!serde_json::to_string(&*steps).unwrap().contains("SECRET"), "{case}: private arguments reached saved steps");
                assert!(steps[0].detail.is_empty() && steps[0].output.is_none(), "{case}");
                assert_eq!(steps[0].status, StepStatus::Failed);
                assert!(answers.asked.lock().unwrap().is_empty(), "{case}: an unidentified server cannot execute");
            }
        }
    }

    #[test]
    fn review_tool_menu_keeps_read_access_and_omits_personal_servers_and_computer() {
        struct Review;
        #[async_trait::async_trait]
        impl Approver for Review {
            fn read_only_review(&self) -> bool { true }
            async fn decide(&self, _: ProposedAction) -> Decision { Decision::Reject }
        }
        use mcp_client::{ServerSpec, Transport};
        let servers = vec![
            ServerSpec { name: "personal-http".into(), transport: Transport::Http {
                url: "https://example.invalid/mcp".into(), headers: vec![],
            }},
            ServerSpec { name: "personal-stdio".into(), transport: Transport::Stdio {
                command: "fixture".into(), args: vec![], env: vec![],
            }},
        ];
        let tools = ToolBox { mcp: mcp_client::fixture_pool(servers), ..toolbox(&std::env::temp_dir()) };
        let progress = |_: Progress<'_>| {};
        let computer = apex_core::ComputerTurn {
            relay: "/fixture/relay".into(), thread_id: "review".into(), participant_id: "reviewer".into(), token: "t".repeat(64),
        };
        let ordinary = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &progress);
        assert_eq!(ordinary.servers.len(), 2);
        let scoped = Turn::new(&tools, Access::Read, false, Access::Full, &NoApprover, &progress);
        assert_eq!(scoped.own, Access::Read);
        assert_eq!(scoped.servers.iter().map(|server| server.name.as_str()).collect::<Vec<_>>(), ["personal-stdio"]);
        let review = Turn::new(&tools, Access::Read, false, Access::Full, &Review, &progress).with_computer(Some(&computer));
        assert_eq!((review.access, review.own), (Access::Read, Access::Read));
        assert!(review.servers.is_empty() && !review.trusted_computer);
        let offered = names(&review);
        assert!(offered.iter().any(|name| name == "read_file"));
        assert!(offered.iter().all(|name| !matches!(name.as_str(), "mcp_list_tools" | "mcp_call" | "write_file" | "run_command")));
    }

    #[test]
    fn read_only_and_plan_turns_are_not_offered_changes() {
        let dir = scratch("offer");
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let read = Turn::new(&tools, Access::Read, false, Access::Read, &NoApprover, &quiet);
        assert!(!names(&read).iter().any(|n| n == "write_file" || n == "run_command"));
        let full = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &quiet);
        assert!(names(&full).iter().any(|n| n == "run_command") && names(&full).iter().any(|n| n == "edit_file"));
        assert!(!names(&full).iter().any(|n| n == "exit_plan_mode"));
        let plan = Turn::new(&tools, Access::Read, true, Access::Full, &NoApprover, &quiet);
        assert!(names(&plan).iter().any(|n| n == "exit_plan_mode"));
        assert!(!names(&plan).iter().any(|n| n == "run_command"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn access_levels_decide_what_runs_asks_or_is_refused() {
        let dir = scratch("levels");
        let tools = toolbox(&dir);
        let steps = Mutex::new(Vec::<WorkStep>::new());
        let changes = Mutex::new(Vec::<FileChange>::new());
        let progress = |p: Progress<'_>| match p {
            Progress::Work(step) => steps.lock().unwrap().push(step.clone()),
            Progress::Change(change) => changes.lock().unwrap().push(change.clone()),
            _ => {}
        };

        // Read only: a write is refused without asking anyone.
        let nobody = approver(Decision::Approve);
        let mut read = Turn::new(&tools, Access::Read, false, Access::Read, &nobody, &progress);
        let out = read.run(&call("write_file", json!({"path": "a.txt", "content": "x"}))).await.text;
        assert!(out.contains("read-only"), "{out}");
        assert!(nobody.asked.lock().unwrap().is_empty() && !dir.join("a.txt").exists());

        // Ask first: the edit becomes a card; declining leaves the file alone.
        let no = approver(Decision::Reject);
        let mut ask = Turn::new(&tools, Access::Ask, false, Access::Ask, &no, &progress);
        let out = ask.run(&call("write_file", json!({"path": "a.txt", "content": "x\n"}))).await.text;
        assert!(out.contains("declined"), "{out}");
        assert_eq!(no.asked.lock().unwrap()[0].kind, ActionKind::Edit);
        assert_eq!(no.asked.lock().unwrap()[0].title, "Write a.txt");
        assert!(!dir.join("a.txt").exists());

        // Can edit files: edits inside go ahead, commands still ask.
        let yes = approver(Decision::Approve);
        let mut edits = Turn::new(&tools, Access::Edits, false, Access::Edits, &yes, &progress);
        assert!(edits.run(&call("write_file", json!({"path": "a.txt", "content": "one\ntwo\n"}))).await.text.contains("Created a.txt"));
        assert!(yes.asked.lock().unwrap().is_empty(), "no card for an edit inside the project");
        assert_eq!(changes.lock().unwrap().last().unwrap().path, "a.txt");
        let out = edits.run(&call("edit_file", json!({"path": "a.txt", "old_string": "two", "new_string": "2"}))).await.text;
        assert!(out.contains("Edited a.txt"), "{out}");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n2\n");
        #[cfg(unix)]
        {
            let out = edits.run(&call("run_command", json!({"command": "echo hi"}))).await.text;
            assert!(out.contains("hi") && out.contains("[exit code 0]"), "{out}");
            assert_eq!(yes.asked.lock().unwrap()[0].kind, ActionKind::Command);
            assert_eq!(yes.asked.lock().unwrap()[0].detail, "echo hi");
        }

        // Full access: commands run without a card; reads outside ask below Full.
        #[cfg(unix)]
        {
            let none = approver(Decision::Reject);
            let mut full = Turn::new(&tools, Access::Full, false, Access::Full, &none, &progress);
            let out = full.run(&call("run_command", json!({"command": "printf ok; exit 2"}))).await.text;
            assert!(out.contains("ok") && out.contains("[exit code 2]"), "{out}");
            assert!(none.asked.lock().unwrap().is_empty());
            let failed = steps.lock().unwrap().iter().rev().find(|s| s.kind == StepKind::Command).unwrap().clone();
            assert_eq!((failed.status, failed.exit_code), (StepStatus::Failed, Some(2)));

            // Except one that may trade: this script only leaves a mark.
            std::fs::write(dir.join("place_order.sh"), "touch traded\n").unwrap();
            let order = call("run_command", json!({"command": "sh place_order.sh"}));
            for access in [Access::Full, Access::Edits] {
                let no = approver(Decision::Reject);
                let out = Turn::new(&tools, access, false, access, &no, &progress).run(&order).await.text;
                assert!(out.contains("declined") && !dir.join("traded").exists(), "{out}");
                let asked = no.asked.lock().unwrap();
                assert!(asked.len() == 1 && asked[0].every_time && asked[0].risky && asked[0].detail == "sh place_order.sh", "{asked:?}");
            }
            let yes = approver(Decision::Approve);
            Turn::new(&tools, Access::Full, false, Access::Full, &yes, &progress).run(&order).await;
            assert!(dir.join("traded").exists(), "a yes runs it");
        }
        let outside = scratch("levels-outside");
        std::fs::write(outside.join("o.txt"), "far").unwrap();
        let no = approver(Decision::Reject);
        let mut read = Turn::new(&tools, Access::Read, false, Access::Read, &no, &progress);
        let out = read.run(&call("read_file", json!({"path": outside.join("o.txt").to_string_lossy()}))).await.text;
        assert!(out.contains("declined"), "{out}");
        assert!(no.asked.lock().unwrap()[0].title.starts_with("Read outside the project"));
        let out = read.run(&call("read_file", json!({"path": "a.txt"}))).await.text;
        assert!(out.contains("one"), "reading inside needs no card: {out}");
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[tokio::test]
    async fn edit_file_changes_several_lines_in_a_windows_file() {
        let dir = scratch("crlf-edit");
        std::fs::write(dir.join("a.txt"), "one\r\ntwo\r\nthree\r\n").unwrap();
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let yes = approver(Decision::Approve);
        let mut turn = Turn::new(&tools, Access::Ask, false, Access::Ask, &yes, &quiet);
        let out = turn.run(&call("edit_file", json!({"path": "a.txt", "old_string": "one\ntwo", "new_string": "1\n2\nmore"}))).await.text;
        assert!(out.contains("Edited a.txt"), "{out}");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "1\r\n2\r\nmore\r\nthree\r\n");
        // Nothing to approve when only the endings differ.
        let out = turn.run(&call("edit_file", json!({"path": "a.txt", "old_string": "1\n2", "new_string": "1\r\n2"}))).await.text;
        assert!(out.contains("only in line endings"), "{out}");
        assert_eq!(yes.asked.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn settings_that_start_programs_ask_even_when_edits_are_free() {
        let dir = scratch("protected");
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let no = approver(Decision::Reject);
        let mut edits = Turn::new(&tools, Access::Edits, false, Access::Edits, &no, &quiet);
        for path in [".mcp.json", ".claude/settings.json", ".git/config"] {
            let out = edits.run(&call("write_file", json!({"path": path, "content": "{}"}))).await.text;
            assert!(out.contains("declined"), "{path}: {out}");
            assert!(!dir.join(path).exists());
        }
        assert_eq!(no.asked.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn deck_toolbox(dir: &std::path::Path) -> ToolBox {
        let mut tools = toolbox(dir);
        tools.bot = "deep".into();
        tools.bot_name = "Deep".into();
        tools.deck = Some(crate::DeckEnv { bin: "/A/apex-daemon".into(), socket: "/D/daemon.sock".into(), room: "room-1".into(), simulator: false });
        tools
    }

    #[cfg(unix)]
    async fn deck_env_seen(turn: &mut Turn<'_>) -> String {
        turn.run(&call("run_command", json!({"command": "env | grep '^APEX_DECK_' | sort"}))).await.text
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_api_shell_gets_the_deck_socket_only_while_the_turn_is_full() {
        let dir = scratch("deck-env");
        let tools = deck_toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let yes = approver(Decision::Approve);

        let mut full = Turn::new(&tools, Access::Full, false, Access::Full, &yes, &quiet);
        assert!(full.deck_cli().is_some());
        let seen = deck_env_seen(&mut full).await;
        for line in ["APEX_DECK_BIN=/A/apex-daemon", "APEX_DECK_PHONE_SOCKET=/D/daemon.sock", "APEX_DECK_ROOM=room-1", "APEX_DECK_BOT=deep", "APEX_DECK_BOT_NAME=Deep"] {
            assert!(seen.contains(line), "{line} missing: {seen}");
        }
        // A background job runs with the same per-command variables.
        let started = full.run(&call("run_command", json!({"command": "env | grep '^APEX_DECK_PHONE_SOCKET'", "background": true}))).await.text;
        assert!(started.contains("in the background"), "{started}");
        // The toolbox's own environment, which later turns start from, never
        // holds the variables; MCP servers never use it (see mcp_client).
        assert!(tools.env.deck.is_empty());

        // A Full bot scheduled down to Edits or Ask for this turn.
        for access in [Access::Edits, Access::Ask] {
            let mut lower = Turn::new(&tools, access, false, Access::Full, &yes, &quiet);
            assert!(lower.deck_cli().is_none(), "{access:?}");
            let seen = deck_env_seen(&mut lower).await;
            assert!(seen.contains("APEX_DECK_BIN=") && !seen.contains("APEX_DECK_PHONE_SOCKET"), "{access:?}: {seen}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn leaving_plan_mode_gives_later_commands_the_deck_socket() {
        let dir = scratch("deck-plan");
        let tools = deck_toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let yes = approver(Decision::Approve);
        let mut turn = Turn::new(&tools, Access::Read, true, Access::Full, &yes, &quiet);
        assert!(turn.deck_cli().is_none());
        assert!(turn.run(&call("exit_plan_mode", json!({"plan": "1. Ship"}))).await.text.contains("approved"));
        assert!(turn.deck_cli().is_some());
        assert!(deck_env_seen(&mut turn).await.contains("APEX_DECK_PHONE_SOCKET=/D/daemon.sock"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn review_and_computer_only_turns_never_get_the_deck_command_line() {
        struct Review;
        #[async_trait::async_trait]
        impl Approver for Review {
            fn read_only_review(&self) -> bool { true }
            async fn decide(&self, _: ProposedAction) -> Decision { Decision::Reject }
        }
        let dir = std::env::temp_dir();
        let tools = deck_toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        assert!(Turn::new(&tools, Access::Full, false, Access::Full, &Review, &quiet).deck_cli().is_none());
        let mut computer = deck_toolbox(&dir);
        computer.computer_only = true;
        assert!(Turn::new(&computer, Access::Full, false, Access::Full, &NoApprover, &quiet).deck_cli().is_none());
        // A bot built without tools, or only with the computer, has no Deck at all.
        assert!(toolbox(&dir).deck.is_none());
    }

    #[tokio::test]
    async fn leaving_plan_mode_asks_and_then_allows_the_bots_own_access() {
        let dir = scratch("plan");
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let yes = approver(Decision::Approve);
        let mut turn = Turn::new(&tools, Access::Read, true, Access::Edits, &yes, &quiet);
        assert!(turn.run(&call("write_file", json!({"path": "p.txt", "content": "x"}))).await.text.contains("Plan mode is on"));
        let out = turn.run(&call("exit_plan_mode", json!({"plan": "1. Write p.txt"}))).await.text;
        assert!(out.contains("approved"), "{out}");
        assert_eq!(yes.asked.lock().unwrap()[0].kind, ActionKind::Plan);
        assert!(names(&turn).iter().any(|n| n == "write_file"));
        assert!(turn.run(&call("write_file", json!({"path": "p.txt", "content": "x"}))).await.text.contains("Created"));

        let mut read_only = Turn::new(&tools, Access::Read, true, Access::Read, &yes, &quiet);
        assert!(read_only.run(&call("exit_plan_mode", json!({"plan": "x"}))).await.text.contains("read-only"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn api_plan_approval_text_includes_the_note() {
        struct Noted;
        #[async_trait::async_trait]
        impl Approver for Noted {
            async fn decide(&self, _: ProposedAction) -> Decision { Decision::Approve }
            async fn decide_plan(&self, _: ProposedAction) -> apex_core::PlanAnswer {
                apex_core::PlanAnswer { decision: Decision::Approve, note: Some("Do NOT do step 2".into()) }
            }
        }
        let dir = scratch("plannote");
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let mut turn = Turn::new(&tools, Access::Read, true, Access::Edits, &Noted, &quiet);
        let out = turn.run(&call("exit_plan_mode", json!({"plan": "1. A\n2. B"}))).await.text;
        assert!(out.contains("approved") && out.ends_with("Do NOT do step 2"), "{out}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn broken_arguments_and_unknown_tools_are_explained() {
        let dir = scratch("broken");
        let tools = toolbox(&dir);
        let quiet = |_: Progress<'_>| {};
        let mut turn = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &quiet);
        let bad = ToolCall { id: "1".into(), name: "read_file".into(), arguments: "{not json".into(), extra: None };
        assert!(turn.run(&bad).await.text.contains("weren't valid JSON"));
        assert!(turn.run(&call("fly", json!({}))).await.text.contains("no tool called `fly`"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn long_results_keep_their_start_and_end() {
        let text = format!("{}{}", "a".repeat(RESULT_MAX), "b".repeat(100));
        let (cut, shortened) = cut_result(text);
        assert!(shortened);
        assert!(cut.starts_with('a') && cut.ends_with('b') && cut.contains("characters cut"));
    }

    #[tokio::test]
    async fn shell_tool_runs_in_request_cwd() {
        let dir_context = scratch("ctx");
        let dir_request = scratch("req");
        let tools = toolbox(&dir_context);
        let quiet = |_: Progress<'_>| {};
        let mut turn = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &quiet)
            .with_cwd(Some(dir_request.clone()));
        // Redirection works in Bash and PowerShell; inspect the actual file
        // instead of comparing native paths with MSYS's /c/... display paths.
        let command = "echo apex-cwd > .apex-cwd-check";
        let call = ToolCall { id: "1".into(), name: "run_command".into(), arguments: json!({"command": command}).to_string(), extra: None };
        let output = turn.run(&call).await.text;
        assert!(
            dir_request.join(".apex-cwd-check").is_file() && !dir_context.join(".apex-cwd-check").exists(),
            "expected {dir_request:?}, got {output}"
        );
        let _ = std::fs::remove_dir_all(dir_context);
        let _ = std::fs::remove_dir_all(dir_request);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_command_uses_plain_english_summary_or_fallback() {
        let dir = scratch("plain-cmd");
        let tools = toolbox(&dir);
        let steps = Mutex::new(Vec::<WorkStep>::new());
        let activities = Mutex::new(Vec::<String>::new());
        let progress = |p: Progress<'_>| match p {
            Progress::Work(step) => steps.lock().unwrap().push(step.clone()),
            Progress::Activity(text) => activities.lock().unwrap().push(text.to_string()),
            _ => {}
        };
        let mut turn = Turn::new(&tools, Access::Full, false, Access::Full, &NoApprover, &progress);
        let _ = turn.run(&call("run_command", json!({"command": "ls -la", "summary": "Checking project files"}))).await;
        let _ = turn.run(&call("run_command", json!({"command": "git status"}))).await;
        let recorded = steps.lock().unwrap();
        let first = recorded.iter().find(|s| s.detail == "ls -la").unwrap();
        assert_eq!(first.label, "Checking project files");
        let second = recorded.iter().find(|s| s.detail == "git status").unwrap();
        assert_eq!(second.label, "Checking git status");
        assert_eq!(activities.lock().unwrap().as_slice(), ["Checking project files", "Checking git status"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn query_linked_thread_dispatches_bounded_calls_and_enforces_linked_threads_only_isolation() {
        #[derive(Debug)]
        struct MockReader {
            manifest: Option<String>,
        }
        impl LinkedThreadReader for MockReader {
            fn manifest_instructions(&self) -> Option<String> {
                self.manifest.clone()
            }
            fn query(&self, target_id: &str, question: &str) -> Result<String, String> {
                Ok(format!(
                    "<linked-thread-evidence>\n[m1] User: {question}\n</linked-thread-evidence>\n↳ [Token reuse test](apex-thread://{target_id}#m1) · 1 message referenced"
                ))
            }
        }

        let dir = scratch("linked-only");
        let quiet = |_: Progress<'_>| {};

        // 1. Standalone talk-only chat (no links) exposes zero tools and empty instructions.
        let empty_ctx = crate::BuildContext {
            linked_threads: Some(std::sync::Arc::new(MockReader { manifest: None })),
            ..Default::default()
        };
        let mut empty_box = ToolBox::new(&empty_ctx);
        empty_box.linked_threads_only = true;
        let empty_turn = Turn::new(&empty_box, Access::Read, false, Access::Read, &NoApprover, &quiet);
        assert!(empty_turn.definitions().is_empty());
        assert!(empty_turn.instructions().is_empty());

        // 2. Linked talk-only chat exposes ONLY query_linked_thread and refuses file/shell tools.
        let linked_ctx = crate::BuildContext {
            cwd: Some(dir.clone()),
            linked_threads: Some(std::sync::Arc::new(MockReader {
                manifest: Some("<linked-threads-manifest>\n- [child] id=\"child-1\" title=\"Token reuse test\"\n</linked-threads-manifest>".into()),
            })),
            ..Default::default()
        };
        let mut chat_box = ToolBox::new(&linked_ctx);
        chat_box.linked_threads_only = true;
        let mut turn = Turn::new(&chat_box, Access::Read, false, Access::Read, &NoApprover, &quiet);
        let defs = turn.definitions();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0]["function"]["name"], "query_linked_thread");
        assert!(turn.instructions().contains("<linked-threads-manifest>"));
        assert!(!turn.instructions().contains("edit files"));

        let blocked = turn.run(&call("read_file", json!({"path": "secret.txt"}))).await.text;
        assert!(blocked.contains("Only read-only linked-thread lookup"));

        let long_q = "x".repeat(1_001);
        let too_long = turn.run(&call("query_linked_thread", json!({"target_id": "child-1", "question": long_q}))).await.text;
        assert!(too_long.contains("1,000-character limit"));

        let first = turn.run(&call("query_linked_thread", json!({"target_id": "child-1", "question": "token reuse"}))).await.text;
        assert!(first.contains("apex-thread://child-1#m1"));
        let second = turn.run(&call("query_linked_thread", json!({"target_id": "child-1", "question": "rotation"}))).await.text;
        assert!(second.contains("apex-thread://child-1#m1"));
        let third = turn.run(&call("query_linked_thread", json!({"target_id": "child-1", "question": "third call"}))).await.text;
        assert!(third.contains("limit of 2 linked-thread lookups"));

        let _ = std::fs::remove_dir_all(dir);
    }
}
