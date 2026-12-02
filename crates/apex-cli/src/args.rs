use std::path::PathBuf;
use std::time::Duration;

#[cfg(target_os = "macos")]
macro_rules! help_platform { () => { "Protected configuration and Work actions require the signed CLI authority installer.\n" } }
#[cfg(target_os = "linux")]
macro_rules! help_platform { () => { "On Linux, protected actions work once Deck's agent jail check passes (bubblewrap must be installed).\n/login signs in Deck's own provider login, used by agents below Full access.\n" } }
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
macro_rules! help_platform { () => { "Protected configuration and Work actions are not available on this platform yet.\n" } }

pub const DEFAULT_PRINT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

pub const HELP: &str = concat!(
    "Apex standalone CLI\n\n\
Usage: apex [--data-dir <absolute-path>] [--thread <id>] [--connect-deck]\n\
       apex connect <ssh-alias> [--thread <id>]\n\
       apex -p [<prompt>] [--agent <name>] [--folder <path> | --thread <id>]\n\
               [--grant <id>] [--allow <grant>]... [--timeout <duration>]\n\
               [--output-format text|json|stream-json] [--data-dir <absolute-path>] [--connect-deck]\n\
       apex grants keygen --key <new-file> | grants list\n\
       apex grants create|revoke [id] --provisioner <name> --key <private-key> [--yes]\n\
       create flags: --folder <path> --agent <id> --allow <scope>... --expires <duration|never> --max-runs <count|unlimited>\n\
       apex backend status|stop [--data-dir <absolute-path>]\n\
       apex --help | --version\n\n\
Starts or reuses the shared local backend automatically. Agents and threads are shared with Apex Deck.\n\
--connect-deck attaches only; --data-dir selects an isolated store. APEX_DECK_DATA_DIR is honored.\n\
connect opens the remote Apex store through an OpenSSH alias and starts the backend if needed.\n\
-p / --print runs one turn without a terminal. Read is the default; --grant selects a signed grant.\n\
Piped stdin is prepended to the prompt.\n\
/login attaches Codex or Claude · /agents create saves an agent\n\
Enter sends · Shift/Alt+Enter or Ctrl-J adds a line · Ctrl-C exits\n\
/ commands · @ agent completion · Esc stops current-thread work\n\
F1 Welcome · F2 approvals/questions · F3 Threads · F4 Agents\n\
PageUp/PageDown scroll history · Home/End move within composer\n\n",
    help_platform!()
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
    StreamJson,
}

impl OutputFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            "stream-json" => Ok(Self::StreamJson),
            _ => Err(format!(
                "Invalid --output-format '{value}'. Expected text, json, or stream-json."
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub data: PathBuf,
    pub thread: Option<String>,
    pub connect_deck: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintArgs {
    pub data: PathBuf,
    pub connect_deck: bool,
    pub prompt: Option<String>,
    pub agent: Option<String>,
    pub folder: Option<PathBuf>,
    pub thread: Option<String>,
    pub grant: Option<String>,
    pub allow: Vec<String>,
    pub timeout: Duration,
    pub output_format: OutputFormat,
}

impl PrintArgs {
    pub fn backend_args(&self) -> Args {
        Args {
            data: self.data.clone(),
            thread: self.thread.clone(),
            connect_deck: self.connect_deck,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Help,
    Version,
    Interactive(Args),
    Connect { alias: String, thread: Option<String> },
    Print(PrintArgs),
    Backend { args: Args, stop: bool },
    Grants { args: Args, action: crate::grants::Action, options: crate::grants::Options },
}

/// `apex <version> (<commit>[-dirty])`. Printing the commit also puts it in the
/// binary, which is how the release packagers tell which commit built it.
pub fn version_line() -> String {
    let dirty = if apex_daemon::build_info::dirty() { "-dirty" } else { "" };
    format!(
        "apex {} ({}{dirty})",
        env!("CARGO_PKG_VERSION"),
        apex_daemon::build_info::commit()
    )
}

pub fn parse_duration(raw: &str) -> Result<Duration, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("--timeout requires a positive duration (e.g. 30s, 5m, 1h)".into());
    }
    let (digits, multiplier) = if let Some(v) = trimmed.strip_suffix("ms") {
        let ms: u64 = v
            .parse()
            .map_err(|_| format!("Invalid --timeout '{raw}'"))?;
        if ms == 0 {
            return Err("--timeout must be greater than zero".into());
        }
        return Ok(Duration::from_millis(ms));
    } else if let Some(v) = trimmed.strip_suffix('s') {
        (v, 1u64)
    } else if let Some(v) = trimmed.strip_suffix('m') {
        (v, 60u64)
    } else if let Some(v) = trimmed.strip_suffix('h') {
        (v, 3600u64)
    } else {
        (trimmed, 1u64)
    };
    let n: u64 = digits
        .parse()
        .map_err(|_| format!("Invalid --timeout '{raw}'. Use e.g. 30s, 5m, 1h, or seconds."))?;
    if n == 0 {
        return Err("--timeout must be greater than zero".into());
    }
    n.checked_mul(multiplier)
        .map(Duration::from_secs)
        .ok_or_else(|| format!("--timeout '{raw}' is too large"))
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Launch, String> {
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|s| s == "connect") {
        args.next();
        return parse_connect(args);
    }
    let mut data = None;
    let mut thread = None;
    let mut connect_deck = false;
    let mut backend = None;
    let mut grants = None;
    let mut options = crate::grants::Options::default();

    let mut print_mode = false;
    let mut prompt: Option<String> = None;
    let mut agent: Option<String> = None;
    let mut folder: Option<PathBuf> = None;
    let mut grant: Option<String> = None;
    let mut allow: Vec<String> = Vec::new();
    let mut timeout: Option<Duration> = None;
    let mut output_format: Option<OutputFormat> = None;
    let mut after_double_dash = false;

    while let Some(arg) = args.next() {
        if after_double_dash {
            if !print_mode {
                return Err(format!("Unexpected argument '{arg}'. Use -p to pass a prompt."));
            }
            if prompt.is_some() {
                return Err(format!("Unexpected extra prompt argument '{arg}'."));
            }
            prompt = Some(arg);
            continue;
        }
        match arg.as_str() {
            "--" => after_double_dash = true,
            "-p" | "--print" => {
                print_mode = true;
                if prompt.is_none() {
                    if let Some(next) = args.peek() {
                        if !next.starts_with('-') {
                            prompt = args.next();
                        }
                    }
                }
            }
            "--connect-deck" => connect_deck = true,
            "grants" if !print_mode && grants.is_none() => {
                use crate::grants::Action;
                grants = Some(match args.next().as_deref() {
                    Some("list") => Action::List,
                    Some("keygen") => Action::Keygen,
                    Some("create") => Action::Create,
                    Some("revoke") => Action::Revoke(args.next().filter(|s| !s.starts_with('-') && !s.is_empty()).ok_or("Specify the grant ID to revoke.")?),
                    _ => return Err("Usage: apex grants list|create|revoke <id>".into()),
                });
            }
            "backend" if !print_mode => {
                backend = Some(match args.next().as_deref() {
                    Some("status") => false,
                    Some("stop") => true,
                    _ => return Err("Usage: apex backend status|stop".into()),
                });
            }
            "--help" | "-h" => return Ok(Launch::Help),
            "--version" | "-V" => return Ok(Launch::Version),
            "--data-dir" => {
                let path =
                    PathBuf::from(args.next().ok_or("--data-dir requires an absolute path")?);
                if !path.is_absolute() {
                    return Err("--data-dir must be absolute".into());
                }
                data = Some(path);
            }
            "--thread" => {
                thread = Some(
                    args.next()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("--thread requires an ID")?,
                );
            }
            "--agent" => {
                agent = Some(
                    args.next()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("--agent requires a name")?,
                );
            }
            "--folder" => {
                let raw = args
                    .next()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("--folder requires a path")?;
                folder = Some(PathBuf::from(raw));
            }
            "--yes" if grants.is_some() => options.yes = true,
            "--provisioner" | "--key" | "--expires" | "--max-runs" if grants.is_some() => {
                let v = args.next().filter(|s| !s.is_empty() && !s.starts_with('-')).ok_or_else(|| format!("{arg} requires a value"))?;
                match arg.as_str() {
                    "--key" => options.key = Some(v.into()),
                    "--provisioner" => options.provisioner = Some(v),
                    "--expires" => options.expires = Some(v),
                    _ => options.max_runs = Some(v),
                }
            }
            "--grant" => {
                grant = Some(
                    args.next()
                        .filter(|s| !s.trim().is_empty())
                        .ok_or("--grant requires an ID")?,
                );
            }
            "--allow" => {
                let rule = args
                    .next()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("--allow requires a grant rule")?;
                allow.push(rule);
            }
            "--timeout" => {
                let raw = args
                    .next()
                    .ok_or("--timeout requires a duration")?;
                timeout = Some(parse_duration(&raw)?);
            }
            "--output-format" => {
                let raw = args
                    .next()
                    .ok_or("--output-format requires text, json, or stream-json")?;
                output_format = Some(OutputFormat::parse(&raw)?);
            }
            other if print_mode && !other.starts_with('-') && prompt.is_none() => {
                prompt = Some(other.to_string());
            }
            _ => return Err(format!("Unknown option {arg}. Use --help.")),
        }
    }

    if grants.is_some() && (backend.is_some() || print_mode || thread.is_some()) {
        return Err("Grant administration requires a separate interactive terminal command.".into());
    }
    if print_mode && backend.is_some() {
        return Err("Cannot combine -p with `backend`.".into());
    }
    if grants == Some(crate::grants::Action::Create) {
        options.agent = agent.take();
        options.folder = folder.take();
        options.allow = std::mem::take(&mut allow);
    }
    if !print_mode
        && (agent.is_some()
            || folder.is_some()
            || grant.is_some()
            || !allow.is_empty()
            || timeout.is_some()
            || output_format.is_some())
    {
        return Err(
            "--agent, --folder, --grant, --allow, --timeout, and --output-format require -p / --print."
                .into(),
        );
    }
    if print_mode && folder.is_some() && thread.is_some() {
        return Err("Cannot combine --folder and --thread.".into());
    }

    if data.is_none() {
        data = std::env::var("APEX_DECK_DATA_DIR")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
    }
    let data = apex_daemon::paths::host_paths(data)?.data;
    if !data.is_absolute() {
        return Err("Data directory must be absolute".into());
    }

    if print_mode {
        return Ok(Launch::Print(PrintArgs {
            data,
            connect_deck,
            prompt,
            agent,
            folder,
            thread,
            grant,
            allow,
            timeout: timeout.unwrap_or(DEFAULT_PRINT_TIMEOUT),
            output_format: output_format.unwrap_or(OutputFormat::Text),
        }));
    }

    let args = Args {
        data,
        thread,
        connect_deck,
    };
    if let Some(action) = grants { options.validate(&action)?; return Ok(Launch::Grants { args, action, options }); }
    Ok(match backend {
        Some(stop) => Launch::Backend { args, stop },
        None => Launch::Interactive(args),
    })
}

fn parse_connect(mut args: impl Iterator<Item = String>) -> Result<Launch, String> {
    let usage = "Usage: apex connect <ssh-alias> [--thread <id>]";
    let alias = args.next().ok_or(usage)?;
    if matches!(alias.as_str(), "-h" | "--help") {
        return Ok(Launch::Help);
    }
    if !crate::ssh::valid_alias(&alias) {
        return Err(format!("Invalid SSH alias. {usage}"));
    }
    let thread = match args.next().as_deref() {
        Some("--thread") => Some(args.next().filter(|s| !s.starts_with('-') && !s.trim().is_empty())
            .ok_or("--thread requires an ID")?),
        None => None,
        _ => return Err(usage.into()),
    };
    if args.next().is_some() {
        return Err(usage.into());
    }
    Ok(Launch::Connect { alias, thread })
}
