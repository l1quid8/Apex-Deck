use crate::ssh;
use apex_provenance::channel::{NIGHTLY, PRODUCT, WINDOWS_DAEMON, WINDOWS_TASK};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::time::Duration;

const RELEASES: &str = "https://github.com/l1quid8/Apex-Deck/releases";
const PROBE_SH: &str = include_str!("../../../shared/ssh-bootstrap/probe.sh");
const PROBE_PS: &str = include_str!("../../../shared/ssh-bootstrap/probe.ps1");
const INSTALL_SH: &str = include_str!("../../../shared/ssh-bootstrap/install.sh");
const INSTALL_PS: &str = include_str!("../../../shared/ssh-bootstrap/install.ps1");
const START_SH: &str = include_str!("../../../shared/ssh-bootstrap/start.sh");
const START_PS: &str = include_str!("../../../shared/ssh-bootstrap/start.ps1");
const POWERSHELL_STDIN: &str = "$ErrorActionPreference = 'Stop'; $source = [IO.StreamReader]::new([Console]::OpenStandardInput(), [Text.Encoding]::UTF8); & ([ScriptBlock]::Create($source.ReadToEnd()))";
const WINDOWS_COMMAND_LIMIT: usize = 8000;
const AUTH_DEADLINE: Duration = Duration::from_secs(180);

pub(crate) fn needs_start(error: &str) -> bool {
    error.lines().any(|line| {
        let line = line.trim_start();
        line.strip_prefix("apex-daemon: ")
            .unwrap_or(line)
            .starts_with("no apex-daemon is running for ")
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    Linux,
    Mac,
    Windows,
}

impl Platform {
    fn protocol_name(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Mac => "Darwin",
            Self::Windows => "Windows",
        }
    }

    fn release_name(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Mac => "darwin",
            Self::Windows => "windows",
        }
    }

    fn script(self, variables: &[(&str, &str)], body: &str) -> String {
        let mut script = String::new();
        for (name, value) in variables {
            match self {
                Self::Windows => script.push_str(&format!("${name}={}\n", ps_quote(value))),
                _ => script.push_str(&format!("{name}={}\n", sh_quote(value))),
            }
        }
        script.push_str(body);
        script
    }

    async fn run_script(
        self,
        alias: &str,
        variables: &[(&str, &str)],
        body: &str,
        timeout: Duration,
    ) -> Result<ssh::CommandOutput, String> {
        let script = self.script(variables, body);
        let (command, input) = self.setup_command(&script);
        ssh::run(alias, &command, timeout, false, input).await
    }

    fn setup_command(self, script: &str) -> (String, Option<&str>) {
        match self {
            Self::Windows => (powershell_encoded(POWERSHELL_STDIN), Some(script)),
            _ => (format!("sh -c {}", sh_quote(script)), None),
        }
    }

    fn absolute_path(self, path: &str) -> bool {
        let bytes = path.as_bytes();
        let absolute = match self {
            Self::Windows => {
                bytes.first().is_some_and(u8::is_ascii_alphabetic)
                    && bytes.get(1..3) == Some(b":\\")
            }
            _ => path.starts_with('/'),
        };
        absolute && path.len() <= 4096 && !path.chars().any(char::is_control)
    }
}

fn powershell_encoded(script: &str) -> String {
    let bytes = script
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    format!(
        "powershell.exe -NoLogo -NoProfile -NonInteractive -EncodedCommand {}",
        STANDARD.encode(bytes)
    )
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub(crate) struct Host {
    platform: Platform,
    arch: String,
    home: String,
    bin: String,
}

impl Host {
    fn parse(output: &str) -> Result<Self, String> {
        let mut fields = output.lines();
        let mut field = |key| {
            fields
                .next()
                .and_then(|row| row.strip_prefix(key))
                .filter(|value| !value.chars().any(char::is_control))
                .ok_or("Malformed remote Apex installation probe.")
        };
        let platform = match field("os=")? {
            "Linux" => Platform::Linux,
            "Darwin" => Platform::Mac,
            "Windows" => Platform::Windows,
            _ => return Err("This SSH host needs Linux, macOS, or Windows.".into()),
        };
        let arch = field("arch=")?.to_owned();
        let home = field("home=")?.to_owned();
        let bin = field("bin=")?.to_owned();
        if fields.next().is_some()
            || !platform.absolute_path(&home)
            || (!bin.is_empty() && !platform.absolute_path(&bin))
        {
            return Err(
                "The remote Apex installation probe did not return valid absolute paths.".into(),
            );
        }
        Ok(Self {
            platform,
            arch,
            home,
            bin,
        })
    }

    pub(crate) async fn probe(alias: &str, pinned: bool) -> Result<Self, String> {
        let daemon = if NIGHTLY {
            "apex-daemon-nightly"
        } else {
            "apex-daemon"
        };
        let result = ssh::run(alias, "uname -s", AUTH_DEADLINE, !pinned, None).await?;
        // 255 is the documented SSH transport/authentication error. Do not retry
        // it as a different shell or present another host-key prompt.
        if matches!(result.status.code(), None | Some(255)) {
            return Err(result.error);
        }
        if result.status.success() && matches!(result.stdout.trim(), "Linux" | "Darwin") {
            let probe = Platform::Linux
                .run_script(
                    alias,
                    &[
                        ("apex_command", daemon),
                        ("apex_default", daemon),
                        ("apex_authority", apex_provenance::channel::LINUX_ROOT),
                        ("apex_product", PRODUCT),
                    ],
                    PROBE_SH,
                    AUTH_DEADLINE,
                )
                .await?;
            if !probe.status.success() {
                return Err(probe.error);
            }
            return Self::parse(&probe.stdout);
        }
        let fallback = Platform::Windows
            .run_script(
                alias,
                &[
                    ("apex_command", daemon),
                    ("apex_default", daemon),
                    ("apex_product", PRODUCT),
                    ("apex_windows_name", WINDOWS_DAEMON),
                ],
                PROBE_PS,
                AUTH_DEADLINE,
            )
            .await?;
        if !fallback.status.success() {
            return Err(format!("{}\n{}", result.error, fallback.error));
        }
        Self::parse(&fallback.stdout)
    }

    pub(crate) fn installed(&self) -> bool {
        !self.bin.is_empty()
    }

    pub(crate) fn attach(&self) -> Result<String, String> {
        if self.platform == Platform::Windows {
            let script = self.platform.script(
                &[("apex_bin", &self.bin)],
                "& $apex_bin --stdio --attach; exit $LASTEXITCODE",
            );
            let command = powershell_encoded(&script);
            if command.len() > WINDOWS_COMMAND_LIMIT {
                return Err("The Windows daemon path is too long for OpenSSH. Move the installation to a shorter path and reconnect.".into());
            }
            Ok(command)
        } else {
            Ok(format!("{} --stdio --attach", sh_quote(&self.bin)))
        }
    }

    pub(crate) async fn install(&mut self, alias: &str) -> Result<(), String> {
        if NIGHTLY {
            return Err("Automatic SSH installation is available for Apex Deck Stable. Install and start Apex Deck Nightly on the SSH host, then reconnect.".into());
        }
        let arch = match self.arch.to_ascii_lowercase().as_str() {
            "x86_64" | "amd64" => "x86_64",
            "aarch64" | "arm64" => "arm64",
            _ => {
                return Err(
                    "No released Apex daemon is available for this host architecture.".into(),
                )
            }
        };
        let asset = ReleaseAsset::fetch(self.platform, arch).await?;
        let target = match self.platform {
            Platform::Windows => format!(
                "{}\\.local\\bin\\{WINDOWS_DAEMON}",
                self.home.trim_end_matches('\\')
            ),
            _ => format!("{}/.local/bin/apex-daemon", self.home.trim_end_matches('/')),
        };
        let mut variables = vec![
            ("apex_bin", target.as_str()),
            ("apex_url", asset.url.as_str()),
            ("apex_hash", asset.hash.as_str()),
            ("apex_size", asset.size.as_str()),
        ];
        let body = if self.platform == Platform::Windows {
            INSTALL_PS
        } else {
            variables.push(("apex_os", self.platform.protocol_name()));
            INSTALL_SH
        };
        eprintln!("Installing the released Apex Deck daemon for your SSH account on {alias}.");
        let result = self
            .platform
            .run_script(alias, &variables, body, Duration::from_secs(780))
            .await?;
        if !result.status.success() {
            return Err(result.error);
        }
        self.bin = target;
        Ok(())
    }

    pub(crate) async fn start(&self, alias: &str, expected: Option<&str>) -> Result<(), String> {
        let (body, mut variables) = if self.platform == Platform::Windows {
            (
                START_PS,
                vec![
                    ("apex_bin", self.bin.as_str()),
                    ("apex_task", WINDOWS_TASK),
                    ("apex_product", PRODUCT),
                ],
            )
        } else {
            (
                START_SH,
                vec![
                    ("apex_bin", self.bin.as_str()),
                    ("apex_os", self.platform.protocol_name()),
                    ("apex_authority", apex_provenance::channel::LINUX_ROOT),
                    ("apex_mac_agent", apex_provenance::channel::MAC_AGENT),
                    ("apex_product", PRODUCT),
                    (
                        "apex_service",
                        if NIGHTLY {
                            "apex-daemon-nightly.service"
                        } else {
                            "apex-daemon.service"
                        },
                    ),
                ],
            )
        };
        variables.push(("apex_expected_id", expected.unwrap_or_default()));
        eprintln!("Starting the Apex Deck backend for your SSH account on {alias}.");
        let result = self
            .platform
            .run_script(alias, &variables, body, AUTH_DEADLINE)
            .await?;
        if !result.status.success() {
            return Err(result.error);
        }
        Ok(())
    }
}

struct ReleaseAsset {
    url: String,
    hash: String,
    size: String,
}

impl ReleaseAsset {
    async fn fetch(platform: Platform, arch: &str) -> Result<Self, String> {
        const LIMIT: usize = 1024 * 1024;
        let file = if platform == Platform::Windows {
            "apex-deck-update-windows.json"
        } else {
            "apex-deck-update.json"
        };
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?;
        let mut response = client
            .get(format!("{RELEASES}/latest/download/{file}"))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("Could not retrieve the Apex Deck release list: {e}"))?;
        let mut content = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            if content.len() + chunk.len() > LIMIT {
                return Err("The Apex Deck release list is too large.".into());
            }
            content.extend_from_slice(&chunk);
        }
        let feed = serde_json::from_slice(&content)
            .map_err(|_| "Could not read the Apex Deck release list.")?;
        Self::from_feed(&feed, platform, arch)
    }

    fn from_feed(feed: &Value, platform: Platform, arch: &str) -> Result<Self, String> {
        let unavailable =
            "No verified Apex Deck Stable daemon is published for this platform and architecture.";
        if feed
            .get("channel")
            .is_some_and(|channel| channel != "stable")
        {
            return Err(unavailable.into());
        }
        let version = feed["version"]
            .as_str()
            .filter(|value| {
                value.split('.').count() == 3
                    && value
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            })
            .ok_or(unavailable)?;
        let key = if platform == Platform::Linux {
            "daemons"
        } else {
            "bootstrapDaemons"
        };
        let mut matching = feed[key].as_array().into_iter().flatten().filter(|entry| {
            entry["arch"] == arch
                && (entry["os"] == platform.release_name()
                    || (platform == Platform::Linux && entry.get("os").is_none()))
        });
        let asset = matching.next().ok_or(unavailable)?;
        if matching.next().is_some() {
            return Err(unavailable.into());
        }
        let name = asset["name"]
            .as_str()
            .filter(|name| {
                name.bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphanumeric())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
            .ok_or(unavailable)?;
        let hash = asset["sha256"]
            .as_str()
            .filter(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or(unavailable)?
            .to_owned();
        let size = match asset["size"].as_u64().filter(|size| *size > 0) {
            Some(size) => size.to_string(),
            None if platform == Platform::Linux => String::new(),
            None => return Err(unavailable.into()),
        };
        Ok(Self {
            url: format!("{RELEASES}/download/v{version}/{name}"),
            hash,
            size,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attach_quotes_paths_as_data_and_uses_the_default_store() {
        let host = Host::parse(
            "os=Darwin\narch=arm64\nhome=/Users/test\nbin=/Users/test/Apex's Deck/apex-daemon\n",
        )
        .unwrap();
        assert_eq!(
            host.attach().unwrap(),
            "'/Users/test/Apex'\"'\"'s Deck/apex-daemon' --stdio --attach"
        );
        let windows = Host::parse("os=Windows\r\narch=AMD64\r\nhome=C:\\Users\\Test\r\nbin=C:\\Users\\Test\\Apex's Deck\\apex-daemon.exe\r\n").unwrap();
        let command = windows.attach().unwrap();
        let data = STANDARD
            .decode(command.split_whitespace().last().unwrap())
            .unwrap();
        let utf16 = data
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        assert_eq!(String::from_utf16(&utf16).unwrap(), "$apex_bin='C:\\Users\\Test\\Apex''s Deck\\apex-daemon.exe'\n& $apex_bin --stdio --attach; exit $LASTEXITCODE");
        assert!(Host::parse("os=Linux\narch=x86_64\nhome=/home/test\nbin=relative\n").is_err());
    }

    #[test]
    fn windows_setup_keeps_real_commands_below_the_cmd_line_limit() {
        let host = Host::parse("os=Windows\r\narch=AMD64\r\nhome=C:\\Users\\Apex Operator\r\nbin=C:\\Program Files\\Apex Deck\\resources\\bin\\apex-daemon.exe\r\n").unwrap();
        let startup = host.platform.script(
            &[
                ("apex_bin", &host.bin),
                ("apex_task", WINDOWS_TASK),
                ("apex_expected_id", "0123456789abcdef0123456789abcdef"),
            ],
            START_PS,
        );
        assert!(powershell_encoded(&startup).len() > WINDOWS_COMMAND_LIMIT);
        let (command, input) = host.platform.setup_command(&startup);
        assert!(command.len() < 1024);
        assert_eq!(input, Some(startup.as_str()));
        assert!(host.attach().unwrap().len() < 1024);
        let mut long_path = host;
        long_path.bin = format!("C:\\{}\\apex-daemon.exe", "x".repeat(4090));
        assert!(long_path.attach().is_err());
    }

    #[test]
    fn bootstrap_assets_are_platform_and_channel_specific() {
        let hash = "a".repeat(64);
        let linux = json!({"arch":"x86_64","name":"linux-daemon","sha256":hash});
        let windows =
            json!({"os":"windows","arch":"x86_64","name":"win-daemon.exe","size":10,"sha256":hash});
        let mut feed = json!({"version":"0.9.20","daemons":[linux],"bootstrapDaemons":[windows]});
        assert!(ReleaseAsset::from_feed(&feed, Platform::Linux, "x86_64")
            .unwrap()
            .url
            .ends_with("/v0.9.20/linux-daemon"));
        assert!(ReleaseAsset::from_feed(&feed, Platform::Windows, "x86_64")
            .unwrap()
            .url
            .ends_with("/v0.9.20/win-daemon.exe"));
        assert!(ReleaseAsset::from_feed(&feed, Platform::Mac, "x86_64").is_err());
        feed["channel"] = json!("nightly");
        assert!(ReleaseAsset::from_feed(&feed, Platform::Linux, "x86_64").is_err());
    }

    #[test]
    fn only_a_stopped_daemon_triggers_start() {
        assert!(needs_start("Daemon closed before hello\napex-daemon: no apex-daemon is running for /tmp/store; start one with apex-daemon serve"));
        assert!(!needs_start(
            "Daemon closed before hello\nHost key verification failed."
        ));
        assert!(!needs_start(
            "Daemon refused protocol 1 or sent an invalid hello"
        ));
    }
}
