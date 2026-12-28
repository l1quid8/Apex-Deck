//! The command line.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

pub const USAGE: &str = "\
usage: apex-daemon serve [--port N] [--bind ADDR] [--insecure-bind] [--exit-on-stdin-close] [--remote [--remote-port N] [--remote-relay URL]] [--gateway-port N [--gateway-bind ADDR]] [--data-dir PATH]
       apex-daemon --stdio [--attach] [--data-dir PATH]
       apex-daemon doctor [--data-dir PATH]
       apex-daemon data-dir [--data-dir PATH]
       apex-daemon endpoint [--data-dir PATH]
       apex-daemon devices list|add|revoke … [--data-dir PATH]
       apex-daemon keys list|issue|update|revoke … [--data-dir PATH]
       apex-daemon keys set NAME [--gateway] [--scope deck|gateway|both] [--data-dir PATH]
       apex-daemon keys remove NAME [--gateway] [--scope deck|gateway|both] [--data-dir PATH]
       apex-daemon keys provider list|set|remove … [--data-dir PATH]
       apex-daemon allow-root <folder>|list|remove … [--data-dir PATH]
       apex-daemon pair [--json] [--data-dir PATH]
       apex-daemon remote info|on|advertise|relay … [--data-dir PATH]
       apex-daemon trust-host [--no-reboot] [--data-dir PATH]

  serve            run the host and listen on a localhost WebSocket and a local socket
  --stdio          speak the protocol on stdin/stdout (for SSH); attaches to a running
                   daemon when there is one, otherwise runs the host until the connection closes
  --attach         with --stdio: fail instead of running the host in this process
  --port N         WebSocket port (default: one the system picks, written to daemon.json)
  --bind ADDR      WebSocket address (default 127.0.0.1)
  --insecure-bind  allow a non-localhost --bind before device pairing exists
  --exit-on-stdin-close
                   with serve: stop when stdin closes (the desktop app holds it open)
  --remote         with serve: let paired devices connect from anywhere over iroh
                   (direct when possible, else connect.apexdeck.ai or configured relay)
  --remote-port N  UDP port for --remote (default: picked at first start, then kept)
  --remote-relay URL
                   with --remote: self-hosted https:// iroh-relay URL for this run
  --gateway-port N with serve: listen for OpenAI-compatible /v1/models and /v1/chat/completions
                   requests authenticated with `apx_sk_...` bearer keys
  --gateway-bind ADDR
                   with --gateway-port: address for the HTTP gateway (default 127.0.0.1)
  doctor           print the version, protocol, data folder, whether a daemon runs there,
                   and the last lines of its log; the first thing to run when something is off
  data-dir         print the data folder the daemon would use, and exit
  endpoint         print the local socket path or Windows pipe name, and exit
  devices          list, add or revoke phones allowed to connect from outside;
                   `apex-daemon devices` alone explains each
  keys             list, issue or revoke model gateway API keys (`apx_sk_…`); only
                   from this machine, and the raw key is shown once
                   `apex-daemon keys` alone explains each
  keys set|remove  set or remove the provider API keys bots and the gateway read
                   (`OPENAI_API_KEY`, `VENICE_SIDECAR_API_KEY`, …); the key comes
                   from stdin, and both stores are written by default;
                   --gateway (or --scope deck) narrows the write to one store
  keys provider    the same three words, spelled out: `keys provider list|set|remove`
  allow-root       allow a folder (and the folders inside it) for a phone's
                   \"Move to a Work thread\"; `apex-daemon allow-root` alone explains
  pair             pair a phone: shows a QR code, then asks you to approve the phone
                   (needs the daemon running with --remote); `apex-daemon pair --help`
  remote           remote access: `remote info`, `remote on`, `remote advertise host:port…|--clear`,
                   or `remote relay https://…|--default` to use a self-hosted relay
  trust-host       mark this Linux machine as trusted (writes confined_epoch)
  --data-dir PATH  where chats and settings live (default: the desktop app's folder)";

/// What the daemon was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Serve(ServeOptions),
    Stdio { attach: bool },
    /// `doctor`: what this daemon is, where its data is, whether it runs, and its last log lines.
    Doctor,
    /// Print the data folder.
    DataDir,
    /// Print the local transport address, resolved by the daemon on every platform.
    Endpoint,
    Devices(crate::devices_cli::DevicesAction),
    /// `keys list|issue|revoke`: the model gateway's API keys (local only).
    Keys(crate::gateway_cli::KeysAction),
    /// `keys provider list|set|remove`: the provider API keys bots and the
    /// gateway read, and the separate gateway app's copy of them.
    ProviderKeys(crate::provider_keys_cli::ProviderKeysAction),
    /// `allow-root <folder>|list|remove`: folders a phone may promote a chat into.
    AllowRoot(crate::promote_cli::AllowRootAction),
    Pair(crate::pair_cli::PairOptions),
    Remote(crate::pair_cli::RemoteAction),
    TrustHost { no_reboot: bool },
    /// `pair --help` / `remote --help`.
    PairHelp,
    Help,
    Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// Private CLI backend: local IPC only, even when saved remote settings exist.
    pub local_only: bool,
    /// 0 lets the system pick.
    pub port: u16,
    pub bind: IpAddr,
    pub insecure_bind: bool,
    /// Stop when stdin reaches its end, as when the app that started the
    /// daemon quits or dies.
    pub exit_on_stdin_close: bool,
    /// Listen for paired devices over iroh.
    pub remote: bool,
    pub remote_port: Option<u16>,
    /// Optional process-scoped relay URL override (`--remote-relay`).
    pub remote_relay: Option<String>,
    /// Optional port for the OpenAI-compatible HTTP gateway (`/v1/models`, `/v1/chat/completions`).
    pub gateway_port: Option<u16>,
    /// Bind address for the HTTP gateway (default `127.0.0.1`).
    pub gateway_bind: IpAddr,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            local_only: false,
            port: 0,
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            insecure_bind: false,
            exit_on_stdin_close: false,
            remote: false,
            remote_port: None,
            remote_relay: None,
            gateway_port: None,
            gateway_bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub action: Action,
    pub data_dir: Option<PathBuf>,
}

/// Read the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Cli, String> {
    // `devices …` takes words of its own; only --data-dir may come around them.
    let mut data_dir = None;
    let mut rest = Vec::new();
    let mut scan = args.iter();
    while let Some(arg) = scan.next() {
        if arg == "--data-dir" {
            data_dir = Some(PathBuf::from(scan.next().ok_or("--data-dir needs a value")?));
        } else {
            rest.push(arg.clone());
        }
    }
    if rest.first().map(String::as_str) == Some("devices") {
        return Ok(Cli { action: Action::Devices(crate::devices_cli::parse(&rest[1..])?), data_dir });
    }
    if rest.first().map(String::as_str) == Some("keys") {
        // `keys set|remove` are provider keys; `list|issue|update|revoke` are the
        // gateway's own `apx_sk_` client keys.
        match rest.get(1).map(String::as_str) {
            Some("provider") => {
                let action = crate::provider_keys_cli::parse(&rest[2..])?;
                return Ok(Cli { action: Action::ProviderKeys(action), data_dir });
            }
            Some("set" | "remove") => {
                let action = crate::provider_keys_cli::parse(&rest[1..])?;
                return Ok(Cli { action: Action::ProviderKeys(action), data_dir });
            }
            _ => {}
        }
        return Ok(Cli { action: Action::Keys(crate::gateway_cli::parse(&rest[1..])?), data_dir });
    }
    if rest.first().map(String::as_str) == Some("allow-root") {
        return Ok(Cli { action: Action::AllowRoot(crate::promote_cli::parse(&rest[1..])?), data_dir });
    }
    if rest.first().map(String::as_str) == Some("trust-host") {
        let mut no_reboot = false;
        for a in &rest[1..] {
            if a == "--no-reboot" { no_reboot = true; } else { return Err(format!("unknown argument {a} for trust-host\n\n{USAGE}")); }
        }
        return Ok(Cli { action: Action::TrustHost { no_reboot }, data_dir });
    }
    if matches!(rest.first().map(String::as_str), Some("pair" | "remote")) {
        let action = if rest[1..].iter().any(|a| a == "-h" || a == "--help") {
            Action::PairHelp
        } else if rest[0] == "pair" {
            Action::Pair(crate::pair_cli::parse(&rest[1..])?)
        } else {
            Action::Remote(crate::pair_cli::parse_remote(&rest[1..])?)
        };
        return Ok(Cli { action, data_dir });
    }
    let mut serve = false;
    let mut stdio = false;
    let mut print_data_dir = false;
    let mut print_endpoint = false;
    let mut attach = false;
    let mut help = false;
    let mut version = false;
    let mut doctor = false;
    let mut data_dir = None;
    let mut options = ServeOptions::default();
    let mut serve_flag = None;
    let mut gateway_bind_set = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "serve" => serve = true,
            "--stdio" => stdio = true,
            "doctor" => doctor = true,
            "data-dir" => print_data_dir = true,
            "endpoint" => print_endpoint = true,
            "--attach" => attach = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--data-dir" => data_dir = Some(PathBuf::from(value()?)),
            #[cfg(target_os = "linux")]
            "--require-channel" => {
                let required = value()?;
                let built = crate::build_info::linux_channel();
                if required.as_str() != built {
                    return Err(format!("this daemon was built for {built}; the service requires {required}"));
                }
                serve_flag.get_or_insert("--require-channel");
            }
            "--port" => {
                let port = value()?;
                options.port = port.parse().map_err(|_| format!("--port {port} is not a port number"))?;
                serve_flag.get_or_insert("--port");
            }
            "--bind" => {
                let bind = value()?;
                options.bind = bind.parse().map_err(|_| format!("--bind {bind} is not an IP address"))?;
                serve_flag.get_or_insert("--bind");
            }
            "--insecure-bind" => {
                options.insecure_bind = true;
                serve_flag.get_or_insert("--insecure-bind");
            }
            "--local-only" => {
                options.local_only = true;
                serve_flag.get_or_insert("--local-only");
            }
            "--remote" => {
                options.remote = true;
                serve_flag.get_or_insert("--remote");
            }
            "--remote-port" => {
                let port = value()?;
                options.remote_port = Some(port.parse().map_err(|_| format!("--remote-port {port} is not a port number"))?);
                serve_flag.get_or_insert("--remote-port");
            }
            "--remote-relay" => {
                let raw = value()?;
                let normalized = apex_pairing::normalize_relay_url(raw).map_err(|e| format!("--remote-relay: {e}"))?;
                options.remote_relay = Some(normalized);
                serve_flag.get_or_insert("--remote-relay");
            }
            "--gateway-port" => {
                let port = value()?;
                options.gateway_port = Some(port.parse().map_err(|_| format!("--gateway-port {port} is not a port number"))?);
                serve_flag.get_or_insert("--gateway-port");
            }
            "--gateway-bind" => {
                let bind = value()?;
                options.gateway_bind = bind.parse().map_err(|_| format!("--gateway-bind {bind} is not an IP address"))?;
                gateway_bind_set = true;
                serve_flag.get_or_insert("--gateway-bind");
            }
            "--exit-on-stdin-close" => {
                options.exit_on_stdin_close = true;
                serve_flag.get_or_insert("--exit-on-stdin-close");
            }
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    let action = if help {
        Action::Help
    } else if version {
        Action::Version
    } else if usize::from(serve) + usize::from(stdio) + usize::from(print_data_dir) + usize::from(print_endpoint) + usize::from(doctor) != 1 {
        return Err(format!("say serve or --stdio, or data-dir or endpoint\n\n{USAGE}"));
    } else if print_data_dir || print_endpoint || doctor {
        if attach {
            return Err("--attach goes with --stdio".into());
        }
        if let Some(flag) = serve_flag {
            return Err(format!("{flag} goes with serve"));
        }
        if doctor { Action::Doctor } else if print_endpoint { Action::Endpoint } else { Action::DataDir }
    } else if serve {
        if options.local_only && (options.remote || options.gateway_port.is_some() || options.port != 0 || !options.bind.is_loopback()) {
            return Err("--local-only cannot enable network listeners".into());
        }
        if attach {
            return Err("--attach goes with --stdio".into());
        }
        if options.remote_port.is_some() && !options.remote {
            return Err("--remote-port goes with --remote".into());
        }
        if options.remote_relay.is_some() && !options.remote {
            return Err("--remote-relay goes with --remote".into());
        }
        if gateway_bind_set && options.gateway_port.is_none() {
            return Err("--gateway-bind goes with --gateway-port".into());
        }
        Action::Serve(options)
    } else {
        if let Some(flag) = serve_flag {
            return Err(format!("{flag} goes with serve"));
        }
        Action::Stdio { attach }
    };
    Ok(Cli { action, data_dir })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        super::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn serve_listens_on_localhost_on_a_port_the_system_picks() {
        assert_eq!(parse(&["serve"]), Ok(Cli { action: Action::Serve(ServeOptions::default()), data_dir: None }));
        assert_eq!(ServeOptions::default().bind.to_string(), "127.0.0.1");
        assert_eq!(ServeOptions::default().port, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_can_require_the_compiled_channel_before_starting() {
        let built = crate::build_info::linux_channel();
        let other = if built == "stable" { "nightly" } else { "stable" };
        assert!(parse(&["serve", "--require-channel", built]).is_ok());
        assert!(parse(&["serve", "--require-channel", other]).unwrap_err().contains("the service requires"));
    }

    #[test]
    fn serve_takes_a_port_an_address_and_the_insecure_switch() {
        let cli = parse(&["serve", "--port", "7000", "--bind", "0.0.0.0", "--insecure-bind"]).unwrap();
        assert_eq!(cli.action, Action::Serve(ServeOptions { port: 7000, bind: "0.0.0.0".parse().unwrap(), insecure_bind: true, ..ServeOptions::default() }));
    }

    #[test]
    fn stdio_may_insist_on_attaching() {
        assert_eq!(parse(&["--stdio"]).unwrap().action, Action::Stdio { attach: false });
        assert_eq!(parse(&["--stdio", "--attach"]).unwrap().action, Action::Stdio { attach: true });
        assert_eq!(parse(&["--attach", "--stdio"]).unwrap().action, Action::Stdio { attach: true });
    }

    #[test]
    fn the_data_dir_goes_before_or_after_the_action() {
        assert_eq!(parse(&["--data-dir", "/d", "serve"]).unwrap().data_dir, Some(PathBuf::from("/d")));
        assert_eq!(parse(&["--stdio", "--data-dir", "/d"]).unwrap().data_dir, Some(PathBuf::from("/d")));
    }

    #[test]
    fn serve_may_exit_when_its_stdin_closes() {
        let cli = parse(&["serve", "--exit-on-stdin-close"]).unwrap();
        assert_eq!(cli.action, Action::Serve(ServeOptions { exit_on_stdin_close: true, ..ServeOptions::default() }));
        assert!(!ServeOptions::default().exit_on_stdin_close);
        assert!(parse(&["--stdio", "--exit-on-stdin-close"]).unwrap_err().contains("--exit-on-stdin-close"));
    }

    #[test]
    fn data_dir_prints_the_folder() {
        assert_eq!(parse(&["data-dir"]), Ok(Cli { action: Action::DataDir, data_dir: None }));
        assert_eq!(parse(&["data-dir", "--data-dir", "/d"]), Ok(Cli { action: Action::DataDir, data_dir: Some(PathBuf::from("/d")) }));
        assert!(parse(&["data-dir", "serve"]).unwrap_err().contains("data-dir"));
        assert!(parse(&["data-dir", "--attach"]).unwrap_err().contains("--attach"));
        assert!(parse(&["data-dir", "--port", "1"]).unwrap_err().contains("--port"));
    }

    #[test]
    fn keys_provider_takes_its_own_words_and_the_data_dir() {
        let cli = parse(&["--data-dir", "/d", "keys", "provider", "list"]).unwrap();
        assert_eq!(
            cli,
            Cli {
                action: Action::ProviderKeys(crate::provider_keys_cli::ProviderKeysAction::List {
                    gateway_dir: None
                }),
                data_dir: Some(PathBuf::from("/d"))
            }
        );
        let cli = parse(&["keys", "provider", "set", "OPENAI_API_KEY", "--scope", "both"]).unwrap();
        assert_eq!(
            cli.action,
            Action::ProviderKeys(crate::provider_keys_cli::ProviderKeysAction::Set {
                name: "OPENAI_API_KEY".into(),
                scope: crate::provider_keys_cli::Scope::Both,
                gateway_dir: None,
            })
        );
        // Direct `keys set|remove` also route to provider keys, defaulting to both stores.
        let cli = parse(&["keys", "set", "OPENAI_API_KEY"]).unwrap();
        assert_eq!(
            cli.action,
            Action::ProviderKeys(crate::provider_keys_cli::ProviderKeysAction::Set {
                name: "OPENAI_API_KEY".into(),
                scope: crate::provider_keys_cli::Scope::Both,
                gateway_dir: None,
            })
        );
        let cli = parse(&["keys", "remove", "OPENAI_API_KEY", "-mgw"]).unwrap();
        assert_eq!(
            cli.action,
            Action::ProviderKeys(crate::provider_keys_cli::ProviderKeysAction::Remove {
                name: "OPENAI_API_KEY".into(),
                scope: crate::provider_keys_cli::Scope::Gateway,
                gateway_dir: None,
            })
        );
        // `keys` without `provider`/`set`/`remove` is still the gateway's own `apx_sk_` keys.
        assert_eq!(parse(&["keys", "list"]).unwrap().action, Action::Keys(crate::gateway_cli::KeysAction::List));
        assert!(parse(&["keys", "provider"]).unwrap_err().contains("say list"));
    }

    #[test]
    fn devices_takes_its_own_words_and_the_data_dir() {
        let cli = parse(&["--data-dir", "/d", "devices", "revoke", "abc"]).unwrap();
        assert_eq!(cli, Cli { action: Action::Devices(crate::devices_cli::DevicesAction::Revoke { id: "abc".into() }), data_dir: Some(PathBuf::from("/d")) });
        assert_eq!(parse(&["devices", "list", "--data-dir", "/d"]).unwrap().data_dir, Some(PathBuf::from("/d")));
        assert!(parse(&["devices"]).unwrap_err().contains("say list"));
    }

    #[test]
    fn serve_may_listen_for_remote_devices() {
        let cli = parse(&["serve", "--remote", "--remote-port", "41641", "--remote-relay", "https://Relay.SelfHosted.Example:8443"]).unwrap();
        assert_eq!(
            cli.action,
            Action::Serve(ServeOptions {
                remote: true,
                remote_port: Some(41641),
                remote_relay: Some("https://relay.selfhosted.example:8443/".into()),
                ..ServeOptions::default()
            })
        );
        assert!(!ServeOptions::default().remote);
        assert!(parse(&["serve", "--remote-port", "1"]).unwrap_err().contains("--remote"));
        assert!(parse(&["serve", "--remote-relay", "https://relay.example.com/"]).unwrap_err().contains("--remote"));
        assert!(parse(&["serve", "--remote", "--remote-relay", "http://relay.example.com/"]).unwrap_err().contains("--remote-relay"));
        assert!(parse(&["--stdio", "--remote"]).unwrap_err().contains("--remote"));
    }

    #[test]
    fn serve_may_listen_for_gateway_http_requests() {
        let cli = parse(&["serve", "--gateway-port", "8787", "--gateway-bind", "0.0.0.0"]).unwrap();
        assert_eq!(
            cli.action,
            Action::Serve(ServeOptions {
                gateway_port: Some(8787),
                gateway_bind: "0.0.0.0".parse().unwrap(),
                ..ServeOptions::default()
            })
        );
        assert_eq!(ServeOptions::default().gateway_port, None);
        assert_eq!(ServeOptions::default().gateway_bind.to_string(), "127.0.0.1");
        assert!(parse(&["serve", "--gateway-bind", "127.0.0.1"]).unwrap_err().contains("--gateway-port"));
        assert!(parse(&["--stdio", "--gateway-port", "8787"]).unwrap_err().contains("--gateway-port"));
    }

    #[test]
    fn pair_and_remote_take_their_own_words_and_the_data_dir() {
        let cli = parse(&["pair", "--json", "--data-dir", "/d"]).unwrap();
        assert_eq!(cli, Cli { action: Action::Pair(crate::pair_cli::PairOptions { json: true }), data_dir: Some(PathBuf::from("/d")) });
        assert_eq!(parse(&["remote", "info"]).unwrap().action, Action::Remote(crate::pair_cli::RemoteAction::Info));
        assert_eq!(parse(&["remote", "advertise", "--clear"]).unwrap().action, Action::Remote(crate::pair_cli::RemoteAction::Advertise(vec![])));
        assert_eq!(parse(&["pair", "--help"]).unwrap().action, Action::PairHelp);
        assert!(parse(&["remote", "advertise", "nonsense"]).unwrap_err().contains("host:port"));
        assert!(parse(&["pair", "--admin"]).unwrap_err().contains("unknown argument"));
    }

    #[test]
    fn help_and_version() {
        assert_eq!(parse(&["--help"]).unwrap().action, Action::Help);
        assert_eq!(parse(&["-h"]).unwrap().action, Action::Help);
        assert_eq!(parse(&["--version"]).unwrap().action, Action::Version);
    }

    #[test]
    fn mistakes_are_named() {
        assert!(parse(&[]).unwrap_err().contains("serve or --stdio"));
        assert!(parse(&["serve", "--stdio"]).unwrap_err().contains("serve or --stdio"));
        assert!(parse(&["--attach"]).unwrap_err().contains("--attach"));
        assert!(parse(&["serve", "--attach"]).unwrap_err().contains("--attach"));
        assert!(parse(&["--stdio", "--port", "1"]).unwrap_err().contains("--port"));
        assert!(parse(&["serve", "--port"]).unwrap_err().contains("--port"));
        assert!(parse(&["serve", "--port", "http"]).unwrap_err().contains("http"));
        assert!(parse(&["serve", "--bind", "localhost"]).unwrap_err().contains("localhost"));
        assert!(parse(&["serve", "--frobnicate"]).unwrap_err().contains("--frobnicate"));
        assert!(parse(&["--data-dir"]).unwrap_err().contains("--data-dir"));
    }
}
