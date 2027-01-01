//! Signing a machine in to a coding tool's own subscription from anywhere that
//! can reach Deck, a phone included. The tool's official command does it: Deck
//! starts it with no screen, picks the sign-in page and code out of what it
//! prints, and hands back the code a person was given when the tool asks for one.
//!
//! Deck never reads the login that results. It isn't told either: what the tool
//! printed is only searched for a page on the tool's own list, and is never
//! logged, saved or put in an error.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apex_core::AgentTool;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

use crate::owned_process::Registry;

/// How long the tool may take to say where to sign in.
const PAGE_WAIT: Duration = Duration::from_secs(40);
/// How long after the page its code may follow.
const CODE_WAIT: Duration = Duration::from_secs(5);
/// How long the person has. The tools' own codes last about this long.
const PERSON_WAIT: Duration = Duration::from_secs(15 * 60);
const STATUS_WAIT: Duration = Duration::from_secs(15);
/// How long a tool may take over a code. One that asks for another instead of ending is never given it.
const CODE_ANSWER_WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 90 });
/// A sign-in prints a few lines. More than this is something else.
const MAX_OUTPUT: usize = 64 * 1024;
const MAX_CODE: usize = 2048;

/// What billing by API key, or another account, would be picked up from.
const OVERRIDES: &[&str] = &[
    "OPENAI_API_KEY", "CODEX_API_KEY", "OPENAI_BASE_URL",
    "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY",
    "GEMINI_API_KEY", "GOOGLE_API_KEY", "XAI_API_KEY", "META_API_KEY",
];

pub const TOOLS: [AgentTool; 5] = [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Gemini, AgentTool::Grok, AgentTool::Muse];

/// Whose sign-in it is.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStore {
    /// The tool's own on this machine, shared with the person's terminal.
    Person,
    /// Deck's own on Linux, which agents below Full access use.
    Deck,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginKind {
    /// Open the page and enter the code Deck shows.
    DeviceCode,
    /// Open the page, then bring back the code it shows.
    PasteCode,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginState {
    SignedIn,
    SignedOut,
    /// The tool has no way to ask without starting a chat.
    Unknown,
}

/// Where a sign-in under way has got to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginStep {
    Starting,
    Waiting { url: String, code: Option<String> },
    /// The person's part is done, and the tool is finishing.
    Checking { url: String, code: Option<String> },
    Done,
    Failed(String),
}

impl LoginStep {
    pub fn over(&self) -> bool {
        matches!(self, Self::Done | Self::Failed(_))
    }
}

struct Recipe {
    name: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    kind: LoginKind,
    /// Sign-in pages. `.x.ai` also takes hosts under it.
    pages: &'static [&'static str],
}

fn recipe(tool: AgentTool) -> Recipe {
    use LoginKind::*;
    match tool {
        AgentTool::ClaudeCode => Recipe { name: "Claude Code", program: "claude", args: &["auth", "login", "--claudeai"], kind: PasteCode, pages: &["claude.ai", "claude.com", "platform.claude.com", "console.anthropic.com"] },
        AgentTool::Codex => Recipe { name: "Codex", program: "codex", args: &["login", "--device-auth"], kind: DeviceCode, pages: &["auth.openai.com"] },
        AgentTool::Gemini => Recipe { name: "Antigravity", program: "agy", args: &["login", "--no-browser"], kind: PasteCode, pages: &["accounts.google.com"] },
        AgentTool::Grok => Recipe { name: "Grok", program: "grok", args: &["login", "--device-auth"], kind: DeviceCode, pages: &["x.ai", ".x.ai", "grok.com", ".grok.com"] },
        AgentTool::Muse => Recipe { name: "Muse Code", program: "muse", args: &["login"], kind: DeviceCode, pages: &["meta.ai", ".meta.ai", "meta.com", ".meta.com"] },
    }
}

pub fn kind(tool: AgentTool) -> LoginKind {
    recipe(tool).kind
}

/// Whether the command that signs `tool` in is on this machine.
pub fn installed(tool: AgentTool, path: Option<&str>) -> bool {
    crate::has_executable_on_path(recipe(tool).program, path)
}

/// What the person would run themselves, for when it can't be done from here.
fn by_hand(recipe: &Recipe) -> String {
    format!("Run `{} {}` in a terminal on that machine.", recipe.program, recipe.args.iter().copied().filter(|arg| !arg.starts_with("--")).collect::<Vec<_>>().join(" "))
}

/// Deck's own login folder, or None for the person's.
fn home_of(tool: AgentTool, store: LoginStore, data: &Path) -> Result<Option<PathBuf>, String> {
    match store {
        LoginStore::Person => Ok(None),
        #[cfg(target_os = "linux")]
        LoginStore::Deck => Ok(Some(crate::linux_jail::home::login_home(data, tool.prefix()))),
        #[cfg(not(target_os = "linux"))]
        LoginStore::Deck => {
            let _ = (tool, data);
            Err("Deck keeps its own sign-in only on Linux.".into())
        }
    }
}

fn command(recipe: &Recipe, args: &[&str], home: Option<&Path>, path: Option<&str>) -> Result<Command, String> {
    let mut command = Command::new(crate::executable::program(recipe.program, path));
    command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    for key in OVERRIDES {
        command.env_remove(key);
    }
    match home {
        #[cfg(target_os = "linux")]
        Some(home) => {
            use crate::linux_jail::refresh;
            refresh::write_settings(home).map_err(|e| format!("Could not prepare Deck's sign-in folder: {e}"))?;
            // Nothing of the person's may stand in for Deck's own folder.
            for key in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "GROK_HOME", "MUSE_AUTH_PATH", "DBUS_SESSION_BUS_ADDRESS"] {
                command.env_remove(key);
            }
            command.current_dir(home.join("work")).envs(refresh::login_vars(home));
        }
        #[cfg(not(target_os = "linux"))]
        Some(_) => return Err("Deck keeps its own sign-in only on Linux.".into()),
        None => {
            command.current_dir(std::env::temp_dir());
        }
    }
    command.env("NO_COLOR", "1").env("TERM", "dumb");
    if let Some(path) = path {
        command.env("PATH", path);
    }
    Ok(command)
}

/// What a tool's own status command prints, output and errors together.
async fn asked(recipe: &Recipe, args: &[&str], path: Option<&str>) -> Option<String> {
    let mut command = command(recipe, args, None, path).ok()?;
    command.stdin(Stdio::null());
    let child = Registry::default().spawn(&mut command).ok()?;
    let mut child = child;
    let (out, err) = (child.stdout.take()?, child.stderr.take()?);
    let read = async {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let (mut out, mut err) = (out.take(MAX_OUTPUT as u64), err.take(MAX_OUTPUT as u64));
        let _ = tokio::join!(out.read_to_end(&mut a), err.read_to_end(&mut b));
        a.extend(b);
        String::from_utf8_lossy(&a).into_owned()
    };
    let text = tokio::time::timeout(STATUS_WAIT, read).await.ok();
    let _ = child.terminate_tree().await;
    text
}

fn claude_state(text: &str) -> LoginState {
    let start = text.find('{').unwrap_or(text.len());
    let answer = serde_json::Deserializer::from_str(&text[start..]).into_iter::<serde_json::Value>().next().and_then(Result::ok);
    match answer {
        Some(v) if v["loggedIn"] == true && v["authMethod"] == "claude.ai" => LoginState::SignedIn,
        Some(v) if v["loggedIn"].is_boolean() => LoginState::SignedOut,
        _ => LoginState::Unknown,
    }
}

fn codex_state(text: &str) -> LoginState {
    if text.contains("Logged in using ChatGPT") {
        LoginState::SignedIn
    } else if text.contains("Not logged in") || text.contains("Logged in using an API key") {
        LoginState::SignedOut
    } else {
        LoginState::Unknown
    }
}

/// Whether `tool` is signed in to a subscription.
pub async fn state(tool: AgentTool, store: LoginStore, data: &Path, path: Option<&str>) -> LoginState {
    if store == LoginStore::Deck {
        #[cfg(target_os = "linux")]
        return if crate::linux_jail::home::has_deck_login(data, tool) { LoginState::SignedIn } else { LoginState::SignedOut };
        #[cfg(not(target_os = "linux"))]
        {
            let _ = data;
            return LoginState::Unknown;
        }
    }
    let recipe = recipe(tool);
    match tool {
        AgentTool::ClaudeCode => asked(&recipe, &["auth", "status"], path).await.map_or(LoginState::Unknown, |text| claude_state(&text)),
        AgentTool::Codex => asked(&recipe, &["login", "status"], path).await.map_or(LoginState::Unknown, |text| codex_state(&text)),
        // These keep a file. Antigravity can use the system's keychain instead, so none there says nothing.
        AgentTool::Gemini | AgentTool::Grok | AgentTool::Muse => match (saved_file(tool), tool) {
            (true, _) => LoginState::SignedIn,
            (false, AgentTool::Gemini) => LoginState::Unknown,
            (false, _) => LoginState::SignedOut,
        },
    }
}

fn saved_file(tool: AgentTool) -> bool {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let Some(home) = crate::catalog::home_dir() else { return false };
    match tool {
        AgentTool::Grok => var("GROK_HOME").unwrap_or_else(|| home.join(".grok")).join("auth.json").is_file(),
        AgentTool::Muse => var("MUSE_AUTH_PATH").unwrap_or_else(|| var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("muse/auth.json")).is_file(),
        AgentTool::Gemini => [".gemini/oauth_creds.json", ".gemini/antigravity-cli/antigravity-oauth-token"].iter().any(|file| home.join(file).is_file()),
        AgentTool::ClaudeCode | AgentTool::Codex => false,
    }
}

/// The first sign-in page of the tool's own in `text`. Only a whole address
/// counts: one that ends the text may still be coming in.
fn page(text: &str, pages: &[&str]) -> Option<String> {
    text.match_indices("https://").find_map(|(at, _)| {
        let rest = &text[at..];
        let end = rest.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '`'))?;
        let address = rest[..end].trim_end_matches(['.', ',', ')', ';', ':']);
        let url = reqwest::Url::parse(address).ok()?;
        let host = url.host_str()?.to_ascii_lowercase();
        let own = pages.iter().any(|page| if page.starts_with('.') { host.ends_with(page) } else { host == *page });
        (own && url.scheme() == "https" && url.port().is_none() && url.username().is_empty() && url.password().is_none()).then(|| url.to_string())
    })
}

/// The code to enter on the page: two or more short groups of capitals and digits.
fn device_code(text: &str) -> Option<String> {
    let whole = &text[..=text.rfind(|c: char| c.is_whitespace())?];
    whole
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '"' | '(' | ')' | ',' | '`' | '*'))
        .map(|word| word.trim_end_matches('.'))
        .find(|word| {
            let groups: Vec<&str> = word.split('-').collect();
            groups.len() >= 2 && word.len() <= 24 && groups.iter().all(|g| (3..=8).contains(&g.len()) && g.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
        })
        .map(str::to_string)
}

/// A code as the person brought it back, or why it can't be one.
pub fn checked_code(code: &str) -> Result<String, String> {
    let code = code.trim();
    if code.is_empty() || code.len() > MAX_CODE || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That doesn't look like the code from the page. Copy it again.".into());
    }
    Ok(code.to_string())
}

/// A sign-in under way. Dropping it stops the tool.
pub struct Login {
    kind: LoginKind,
    step: watch::Receiver<LoginStep>,
    codes: mpsc::Sender<String>,
    stop: watch::Sender<bool>,
}

impl Login {
    pub fn step(&self) -> LoginStep {
        self.step.borrow().clone()
    }

    /// Waits until there is a page to open, or the sign-in is over.
    pub async fn ready(&self) -> LoginStep {
        let mut step = self.step.clone();
        let found = step.wait_for(|step| *step != LoginStep::Starting).await.map(|step| step.clone());
        found.unwrap_or_else(|_| LoginStep::Failed("The sign-in stopped.".into()))
    }

    pub async fn finished(&self) -> LoginStep {
        let mut step = self.step.clone();
        let found = step.wait_for(LoginStep::over).await.map(|step| step.clone());
        found.unwrap_or_else(|_| LoginStep::Failed("The sign-in stopped.".into()))
    }

    /// Hand the tool the code from the page. Once: a second one needs a new sign-in.
    pub fn submit(&self, code: String) -> Result<(), String> {
        match self.step() {
            LoginStep::Waiting { .. } if self.kind == LoginKind::DeviceCode => Err("Enter the code on the page itself.".into()),
            LoginStep::Waiting { .. } => self.codes.try_send(code).map_err(|_| "The code was already sent.".into()),
            LoginStep::Failed(why) => Err(why),
            _ => Err("This sign-in isn't waiting for a code.".into()),
        }
    }

    pub fn cancel(&self) {
        let _ = self.stop.send(true);
    }
}

/// Start signing `tool` in.
pub fn begin(tool: AgentTool, store: LoginStore, data: &Path, path: Option<&str>) -> Result<Login, String> {
    let recipe = recipe(tool);
    let home = home_of(tool, store, data)?;
    let mut command = command(&recipe, recipe.args, home.as_deref(), path)?;
    // Claude Code opens a browser on its own machine, which may be another room's, and
    // that browser would close with the tool. The person's app opens the page instead.
    command.env("BROWSER", if cfg!(windows) { "where.exe" } else { "true" });
    run(recipe, command, after(tool, store, data.to_path_buf(), path.map(str::to_string)))
}

/// Asks the tool whether it really is signed in, once it says it has finished.
fn after(tool: AgentTool, store: LoginStore, data: PathBuf, path: Option<String>) -> impl std::future::Future<Output = LoginState> + Send + 'static {
    async move { state(tool, store, &data, path.as_deref()).await }
}

fn run(recipe: Recipe, mut command: Command, check: impl std::future::Future<Output = LoginState> + Send + 'static) -> Result<Login, String> {
    let mut child = Registry::default().spawn(&mut command).map_err(|_| format!("{} could not start on that machine.", recipe.name))?;
    let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        return Err(format!("{} could not start on that machine.", recipe.name));
    };
    let kind = recipe.kind;
    let (step_tx, step) = watch::channel(LoginStep::Starting);
    let (codes, mut code_rx) = mpsc::channel::<String>(1);
    let (stop, mut stop_rx) = watch::channel(false);
    tokio::spawn(async move {
        let said = Arc::new(Mutex::new(String::new()));
        let (heard_tx, mut heard) = mpsc::channel::<()>(1);
        let readers = [tokio::spawn(read(stdout, said.clone(), heard_tx.clone())), tokio::spawn(read(stderr, said.clone(), heard_tx))];
        let text = || said.lock().unwrap().clone();
        let mut stdin = Some(stdin);
        let flow = async {
            // First the page, and the code to enter there.
            let found = tokio::time::timeout(PAGE_WAIT, async {
                loop {
                    let now = text();
                    if let Some(url) = page(&now, recipe.pages) {
                        return Some(url);
                    }
                    if heard.recv().await.is_none() {
                        return page(&format!("{}\n", text()), recipe.pages);
                    }
                }
            });
            let Some(url) = found.await.ok().flatten() else {
                return Err(why(&recipe, &text(), None));
            };
            let mut code = None;
            if recipe.kind == LoginKind::DeviceCode {
                let _ = tokio::time::timeout(CODE_WAIT, async {
                    loop {
                        code = device_code(&text());
                        if code.is_some() || heard.recv().await.is_none() {
                            break;
                        }
                    }
                })
                .await;
                code = code.or_else(|| device_code(&format!("{}\n", text())));
            }
            let _ = step_tx.send(LoginStep::Waiting { url: url.clone(), code: code.clone() });
            // Then the person, and the tool's own answer.
            let mut sent = false;
            let answer_by = tokio::time::sleep(PERSON_WAIT);
            tokio::pin!(answer_by);
            let status = loop {
                tokio::select! {
                    () = &mut answer_by, if sent => return Err(why(&recipe, &text(), Some(true))),
                    status = child.wait() => break status.map_err(|_| why(&recipe, &text(), Some(sent)))?,
                    Some(answer) = code_rx.recv(), if !sent => {
                        sent = true;
                        answer_by.as_mut().reset(tokio::time::Instant::now() + CODE_ANSWER_WAIT);
                        let _ = step_tx.send(LoginStep::Checking { url: url.clone(), code: None });
                        if let Some(mut input) = stdin.take() {
                            let line = format!("{answer}\n");
                            if input.write_all(line.as_bytes()).await.is_err() || input.flush().await.is_err() {
                                return Err(why(&recipe, &text(), Some(true)));
                            }
                            // Kept open: a closed input reads as giving up to some tools.
                            stdin = Some(input);
                        }
                    }
                }
            };
            if !status.success() {
                return Err(why(&recipe, &text(), Some(sent)));
            }
            let _ = step_tx.send(LoginStep::Checking { url, code });
            match check.await {
                LoginState::SignedOut => Err(format!("{} finished, but isn't signed in to a subscription. {}", recipe.name, by_hand(&recipe))),
                _ => Ok(()),
            }
        };
        let end = tokio::select! {
            result = flow => match result { Ok(()) => LoginStep::Done, Err(why) => LoginStep::Failed(why) },
            // Also when the sign-in was dropped.
            _ = stop_rx.wait_for(|stop| *stop) => LoginStep::Failed("Sign-in canceled.".into()),
            _ = tokio::time::sleep(PERSON_WAIT) => LoginStep::Failed("The sign-in took too long. Start it again.".into()),
        };
        let _ = child.terminate_tree().await;
        for reader in readers {
            reader.abort();
        }
        let _ = step_tx.send(end);
    });
    Ok(Login { kind, step, codes, stop })
}

/// Why it stopped, in Deck's words. The tool's own are never passed on.
fn why(recipe: &Recipe, said: &str, sent: Option<bool>) -> String {
    let lower = said.to_ascii_lowercase();
    if recipe.program == "codex" && lower.contains("device code") && (lower.contains("not enabled") || lower.contains("enable device code")) {
        return "Turn on device code sign-in under Security in ChatGPT's settings, then try again.".into();
    }
    match sent {
        Some(true) => format!("{} didn't take that code. Start again to get a new one.", recipe.name),
        Some(false) => "The sign-in was turned down or ran out. Start it again.".into(),
        None => format!("{} didn't offer a sign-in page. {}", recipe.name, by_hand(recipe)),
    }
}

async fn read(mut from: impl AsyncRead + Unpin, into: Arc<Mutex<String>>, heard: mpsc::Sender<()>) {
    let mut plain = crate::ansi::AnsiStripper::default();
    let mut bytes = [0u8; 4096];
    let mut held: Vec<u8> = Vec::new();
    while let Ok(count) = from.read(&mut bytes).await {
        if count == 0 {
            break;
        }
        held.extend_from_slice(&bytes[..count]);
        // A character can be split across two reads.
        let whole = match std::str::from_utf8(&held) {
            Ok(_) => held.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(_) => held.len(),
        };
        let text = plain.push(&String::from_utf8_lossy(&held[..whole]));
        held.drain(..whole);
        let mut said = into.lock().unwrap();
        // Keep reading past the limit, so the tool never waits on a full pipe.
        if said.len() < MAX_OUTPUT {
            said.push_str(&text);
        }
        drop(said);
        let _ = heard.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = "Opening browser to sign in…\nIf the browser didn't open, visit:\nhttps://claude.ai/oauth/authorize?code=true&client_id=x&state=abc\nPaste code here if prompted > ";
    const CODEX: &str = "Follow these steps to sign in with ChatGPT using device code authorization:\n\n1. Open this link in your browser and sign in to your account\n   https://auth.openai.com/codex/device\n\n2. Enter this one-time code (expires in 15 minutes)\n   TEST-1ONLY\n\n";

    #[test]
    fn the_page_and_code_come_out_of_what_each_tool_prints() {
        assert_eq!(page(CLAUDE, recipe(AgentTool::ClaudeCode).pages).as_deref(), Some("https://claude.ai/oauth/authorize?code=true&client_id=x&state=abc"));
        assert_eq!(page(CODEX, recipe(AgentTool::Codex).pages).as_deref(), Some("https://auth.openai.com/codex/device"));
        assert_eq!(device_code(CODEX).as_deref(), Some("TEST-1ONLY"));
        assert_eq!(device_code("Your code: ABCD-EFGH\n").as_deref(), Some("ABCD-EFGH"));
        for not_yet in ["", "ABCD-EF", "Use UTF-8 here\n", "a one-time code\n", "gpt-5 is on\n"] {
            assert_eq!(device_code(not_yet), None, "{not_yet}");
        }
    }

    #[test]
    fn only_the_tools_own_pages_are_shown() {
        let pages = recipe(AgentTool::Grok).pages;
        assert!(page("go to https://accounts.x.ai/device\n", pages).is_some());
        for bad in [
            "https://accounts.x.ai.evil.example/device\n", "https://evilx.ai/device\n", "https://accounts.x.ai@evil.example/\n", "http://accounts.x.ai/device\n",
            "https://accounts.x.ai:8443/device\n", "https://me:pw@accounts.x.ai/\n", "https://evil.example/?next=https://accounts.x.ai\n",
        ] {
            let found = page(bad, pages);
            assert!(found.is_none() || found.as_deref() == Some("https://accounts.x.ai/"), "{bad} gave {found:?}");
        }
        assert_eq!(page("https://claude.ai/oauth/auth", recipe(AgentTool::ClaudeCode).pages), None, "more of it may be coming");
        assert!(page("See https://example.com/help\nthen https://auth.openai.com/codex/device\n", recipe(AgentTool::Codex).pages).unwrap().ends_with("/codex/device"));
    }

    #[test]
    fn a_subscription_counts_and_an_api_key_does_not() {
        assert_eq!(claude_state(r#"{"loggedIn": true, "authMethod": "claude.ai", "email": "a@example.org"}"#), LoginState::SignedIn);
        assert_eq!(claude_state(r#"{"loggedIn": true, "authMethod": "api_key"}"#), LoginState::SignedOut);
        assert_eq!(claude_state(r#"{"loggedIn": false, "authMethod": "none"}"#), LoginState::SignedOut);
        assert_eq!(claude_state("error: unknown command"), LoginState::Unknown);
        assert_eq!(codex_state("Logged in using ChatGPT\n"), LoginState::SignedIn);
        assert_eq!(codex_state("Not logged in\n"), LoginState::SignedOut);
        assert_eq!(codex_state("Logged in using an API key - sk-…\n"), LoginState::SignedOut);
    }

    #[test]
    fn only_one_whole_code_is_taken() {
        assert_eq!(checked_code("  abc#def \n").unwrap(), "abc#def");
        for bad in ["", " ", "two words", "a\nb", "a\u{1b}[A", &"x".repeat(MAX_CODE + 1)] {
            assert!(checked_code(bad).is_err());
        }
    }

    #[cfg(unix)]
    fn script(kind: LoginKind, text: &str, state: LoginState) -> Login {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", text]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let recipe = Recipe { name: "Test tool", program: "tool", args: &["login", "--quiet"], kind, pages: &["sign.example"] };
        run(recipe, command, async move { state }).unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_code_from_the_page_goes_to_the_tool() {
        let login = script(LoginKind::PasteCode, r#"printf 'Open https://sign.example/a\nPaste > '; read code; [ "$code" = "good#one" ]"#, LoginState::SignedIn);
        assert_eq!(login.ready().await, LoginStep::Waiting { url: "https://sign.example/a".into(), code: None });
        login.submit("good#one".into()).unwrap();
        assert_eq!(login.finished().await, LoginStep::Done);
        assert!(login.submit("good#one".into()).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_refused_code_says_so_without_the_tools_words() {
        let login = script(LoginKind::PasteCode, r#"printf 'Open https://sign.example/a\nPaste > '; read code; echo "bad: $code TOKEN" >&2; exit 1"#, LoginState::SignedIn);
        login.ready().await;
        login.submit("wrong".into()).unwrap();
        let LoginStep::Failed(why) = login.finished().await else { panic!("it failed") };
        assert!(why.contains("didn't take that code") && !why.contains("TOKEN") && !why.contains("wrong"), "{why}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_that_asks_for_another_code_is_not_waited_for() {
        // Signed in from before, which must not read as this code having worked.
        let login = script(LoginKind::PasteCode, r#"while printf 'Open https://sign.example/a\nPaste > '; read code; do :; done"#, LoginState::SignedIn);
        login.ready().await;
        login.submit("wrong".into()).unwrap();
        let end = tokio::time::timeout(Duration::from_secs(20), login.finished()).await.expect("it gave up");
        assert!(matches!(end, LoginStep::Failed(why) if why.contains("didn't take that code")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_device_code_waits_for_the_person_and_is_checked() {
        let login = script(LoginKind::DeviceCode, "echo 'Go to https://sign.example/device'; sleep 0.1; echo 'Code: ABCD-1234' >&2; sleep 0.2", LoginState::SignedIn);
        assert_eq!(login.ready().await, LoginStep::Waiting { url: "https://sign.example/device".into(), code: Some("ABCD-1234".into()) });
        assert!(login.submit("x".into()).unwrap_err().contains("on the page"));
        assert_eq!(login.finished().await, LoginStep::Done);

        let login = script(LoginKind::DeviceCode, "echo 'Go to https://sign.example/device'; echo 'ABCD-1234'", LoginState::SignedOut);
        assert!(matches!(login.finished().await, LoginStep::Failed(why) if why.contains("isn't signed in")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_with_no_page_or_a_strange_one_fails_with_what_to_run() {
        for text in ["echo nothing", "echo https://elsewhere.example/login; exit 0"] {
            let LoginStep::Failed(why) = script(LoginKind::DeviceCode, text, LoginState::SignedIn).finished().await else { panic!("it failed") };
            assert!(why.contains("`tool login`") && !why.contains("elsewhere"), "{why}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn canceling_or_dropping_stops_the_tool() {
        let mark = std::env::temp_dir().join(format!("apex-login-{}", std::process::id()));
        let text = format!("echo 'https://sign.example/a'; sleep 1; touch {}", mark.display());
        let login = script(LoginKind::PasteCode, &text, LoginState::SignedIn);
        login.ready().await;
        login.cancel();
        assert_eq!(login.finished().await, LoginStep::Failed("Sign-in canceled.".into()));
        let login = script(LoginKind::PasteCode, &text, LoginState::SignedIn);
        login.ready().await;
        drop(login);
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert!(!mark.exists(), "the tool was still running");
    }

    /// Starts a real sign-in in a throwaway folder and hands it a made-up code.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "needs Claude Code on this machine and its sign-in service"]
    async fn the_real_claude_offers_its_page_and_refuses_a_made_up_code() {
        let data = std::env::temp_dir().join(format!("apex-login-real-{}", std::process::id()));
        let login = begin(AgentTool::ClaudeCode, LoginStore::Deck, &data, None).unwrap();
        let LoginStep::Waiting { url, .. } = login.ready().await else { panic!("{:?}", login.step()) };
        assert!(url.starts_with("https://claude.ai/") || url.starts_with("https://claude.com/"), "{url}");
        login.submit("made-up#code".into()).unwrap();
        assert!(matches!(login.finished().await, LoginStep::Failed(why) if why.contains("didn't take that code")));
        assert_eq!(state(AgentTool::ClaudeCode, LoginStore::Deck, &data, None).await, LoginState::SignedOut);
        std::fs::remove_dir_all(data).unwrap();
    }
}
