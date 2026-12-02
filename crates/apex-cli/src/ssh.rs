use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
};

const STDERR_LIMIT: usize = 8192;

pub(crate) fn valid_alias(alias: &str) -> bool {
    let valid_part = |part: &str| {
        part.as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    alias.len() <= 255
        && match alias.split_once('@') {
            Some((user, host)) => valid_part(user) && valid_part(host),
            None => valid_part(alias),
        }
}

// OpenSSH uses exit 255 for both network outages and authentication failures.
// Retry only recognized transport failures. Prefer SSH's diagnostic over the
// generic EOF from the protocol reader.
pub(crate) fn retryable_disconnect(error: &str) -> bool {
    let diagnostics = error.to_ascii_lowercase();
    // ProxyJump may append its own connection-closed message after the real failure.
    if [
        "permission denied",
        "host key verification failed",
        "host identification has changed",
        "too many authentication failures",
        "different apex store",
        "saved deck host identity",
    ]
    .iter()
    .any(|reason| diagnostics.contains(reason))
    {
        return false;
    }
    let detail = diagnostics.lines().last().unwrap_or("").trim();
    [
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "connection reset by peer",
        "broken pipe",
        "temporary failure in name resolution",
        "daemon closed before hello",
        "daemon hello timed out",
    ]
    .iter()
    .any(|reason| detail.ends_with(reason))
        || detail.starts_with("connection closed by ")
        || detail.starts_with("ssh command timed out on ")
}

fn command(alias: &str, remote: &str, interactive: bool, first_contact: bool) -> Command {
    #[cfg(windows)]
    let executable = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\OpenSSH\ssh.exe");
    #[cfg(not(windows))]
    let executable = "/usr/bin/ssh";
    let mut ssh = Command::new(executable);
    ssh.env_remove("APEX_DECK_DATA_DIR");
    ssh.args([
        "-T",
        "-o",
        if interactive {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
        "-o",
        if first_contact {
            "StrictHostKeyChecking=ask"
        } else {
            "StrictHostKeyChecking=yes"
        },
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=10",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "RemoteCommand=none",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ForwardX11=no",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "EscapeChar=none",
        "--",
        alias,
        remote,
    ]);
    ssh
}

pub(crate) struct Process {
    child: Child,
    diagnostics: Arc<Mutex<Vec<u8>>>,
    drain: Option<tokio::task::JoinHandle<io::Result<()>>>,
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Some(drain) = self.drain.take() {
            drain.abort();
        }
    }
}

impl Process {
    pub(crate) fn open(
        alias: &str,
        remote: &str,
        interactive: bool,
        first_contact: bool,
    ) -> Result<(Self, ChildStdout, ChildStdin), String> {
        if !valid_alias(alias) {
            return Err("Invalid SSH alias.".into());
        }
        let mut child = command(alias, remote, interactive, first_contact)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Could not start OpenSSH: {e}"))?;
        let (input, output) = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
        let mut stderr = child.stderr.take().unwrap();
        let diagnostics = Arc::new(Mutex::new(Vec::new()));
        let copy = Arc::clone(&diagnostics);
        let drain = tokio::spawn(async move {
            let mut chunk = [0; 1024];
            loop {
                let count = stderr.read(&mut chunk).await?;
                if count == 0 {
                    return Ok(());
                }
                let mut bytes = copy.lock().unwrap();
                let discard = (bytes.len() + count).saturating_sub(STDERR_LIMIT);
                bytes.drain(..discard);
                bytes.extend_from_slice(&chunk[..count]);
            }
        });
        Ok((
            Self {
                child,
                diagnostics,
                drain: Some(drain),
            },
            input,
            output,
        ))
    }

    pub(crate) async fn explain(&mut self, error: String) -> String {
        let _ = tokio::time::timeout(Duration::from_millis(250), self.child.wait()).await;
        if let Some(drain) = self.drain.as_mut() {
            let _ = tokio::time::timeout(Duration::from_millis(100), drain).await;
        }
        let bytes = self.diagnostics.lock().unwrap();
        let detail = crate::input::clean(String::from_utf8_lossy(&bytes).trim());
        if detail.is_empty() {
            error
        } else {
            format!("{error}\n{detail}")
        }
    }
}

pub(crate) struct CommandOutput {
    pub(crate) status: std::process::ExitStatus,
    pub(crate) stdout: String,
    pub(crate) error: String,
}

pub(crate) async fn run(
    alias: &str,
    remote: &str,
    timeout: Duration,
    interactive: bool,
    first_contact: bool,
    script: Option<&str>,
) -> Result<CommandOutput, String> {
    const LIMIT: u64 = 64 * 1024;
    let (mut process, stdout, mut stdin) =
        Process::open(alias, remote, interactive, first_contact)?;
    let mut bytes = Vec::new();
    let mut stdout = stdout.take(LIMIT + 1);
    let wait = async {
        let send = async move {
            if let Some(script) = script {
                match stdin.write_all(script.as_bytes()).await {
                    // SSH may fail before it runs the command. Its exit status
                    // and stderr explain that failure more precisely.
                    Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {}
                    result => result?,
                }
            }
            Ok(())
        };
        tokio::try_join!(send, stdout.read_to_end(&mut bytes))?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::Error::other("SSH command exceeded its output limit"));
        }
        process.child.wait().await
    };
    let status = tokio::time::timeout(timeout, wait)
        .await
        .map_err(|_| format!("SSH command timed out on {alias}"))?
        .map_err(|e| format!("SSH command failed on {alias}: {e}"))?;
    let error = if status.success() {
        String::new()
    } else {
        process
            .explain(format!("SSH command on {alias} exited with {status}"))
            .await
    };
    let stdout = String::from_utf8(bytes)
        .map_err(|_| format!("SSH command on {alias} returned invalid text"))?;
    Ok(CommandOutput {
        status,
        stdout,
        error,
    })
}

pub(crate) struct IdentityPin {
    file: PathBuf,
}

impl IdentityPin {
    pub(crate) fn for_alias(alias: &str) -> Result<Self, String> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("Could not locate a home folder for SSH connection identities.")?;
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let dir = config
            .join(apex_daemon::paths::APP_ID)
            .join("cli-ssh-hosts");
        Ok(Self::at(&dir, alias))
    }

    fn at(dir: &Path, alias: &str) -> Self {
        let digest = ring::digest::digest(&ring::digest::SHA256, alias.as_bytes());
        let name: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        Self {
            file: dir.join(name),
        }
    }

    pub(crate) fn check(&self, alias: &str, identity: &str) -> Result<(), String> {
        let dir = self.file.parent().unwrap();
        let result = (|| {
            match fs::read_to_string(&self.file) {
                Ok(existing) => return Ok(existing == identity),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::create_dir_all(dir)?;
            let temp = dir.join(format!(".{}", uuid::Uuid::new_v4()));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp)?;
            let result = (|| {
                file.write_all(identity.as_bytes())?;
                file.sync_all()?;
                drop(file);
                match fs::hard_link(&temp, &self.file) {
                    Ok(()) => Ok(true),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        Ok(fs::read_to_string(&self.file)? == identity)
                    }
                    Err(error) => Err(error),
                }
            })();
            let _ = fs::remove_file(temp);
            result
        })()
        .map_err(|e| format!("Could not verify the Apex store recorded for {alias}: {e}"))?;
        if !result {
            return Err(format!("SSH alias {alias} reached a different Apex store. Restore the original store or use a new SSH alias."));
        }
        Ok(())
    }

    pub(crate) fn expected(&self) -> Result<Option<String>, String> {
        match fs::read_to_string(&self.file) {
            Ok(host_id)
                if !host_id.is_empty()
                    && host_id.len() <= 256
                    && !host_id.chars().any(char::is_control) =>
            {
                Ok(Some(host_id))
            }
            Ok(_) => Err("The recorded Apex store identity is invalid.".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Could not read the recorded Apex store: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_retries_transport_errors_and_stops_on_identity_or_auth_failures() {
        for error in [
            "Reached a different Apex store. Restore the original store to reconnect.",
            "The remote data folder does not match the saved Deck host identity.",
            "Daemon closed before hello\nHost key verification failed.",
            "Daemon closed before hello\nuser@host: Permission denied (publickey,password).",
            "Permission denied (publickey).\nConnection closed by UNKNOWN port 65535",
            "Daemon returned an invalid resume cursor.",
        ] {
            assert!(!retryable_disconnect(error), "{error}");
        }
        for error in [
            "Daemon closed before hello",
            "ssh: connect to host box port 22: Connection refused",
            "read: Connection reset by peer",
        ] {
            assert!(retryable_disconnect(error), "{error}");
        }
    }

    #[test]
    fn ssh_bootstrap_and_reconnect_use_distinct_prompt_policies() {
        let flags = |interactive, first_contact| {
            let ssh = command("deck-test", "remote-command", interactive, first_contact);
            ssh.as_std()
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let first = flags(true, true);
        assert!(first.contains(&"StrictHostKeyChecking=ask".into()));
        assert!(first.contains(&"BatchMode=no".into()));
        let reconnect = flags(false, false);
        assert!(reconnect.contains(&"StrictHostKeyChecking=yes".into()));
        assert!(reconnect.contains(&"BatchMode=yes".into()));
        assert!(reconnect.contains(&"ControlPath=none".into()));
        assert!(reconnect.ends_with(&["--".into(), "deck-test".into(), "remote-command".into()]));
    }

    #[test]
    fn recorded_store_cannot_be_replaced_and_is_scoped_to_alias() {
        let dir = std::env::temp_dir().join(format!("apex-ssh-pin-{}", uuid::Uuid::new_v4()));
        let first = IdentityPin::at(&dir, "deck");
        assert_eq!(first.expected().unwrap(), None);
        first.check("deck", "store-one").unwrap();
        let reopened = IdentityPin::at(&dir, "deck");
        assert_eq!(reopened.expected().unwrap().as_deref(), Some("store-one"));
        assert!(reopened
            .check("deck", "store-two")
            .unwrap_err()
            .contains("different Apex store"));
        reopened.check("deck", "store-one").unwrap();
        IdentityPin::at(&dir, "deck-test")
            .check("deck-test", "store-two")
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
