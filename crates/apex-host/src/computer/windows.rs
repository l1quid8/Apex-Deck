//! Windows uses a dedicated helper per turn. Only relay traffic runs on a
//! named pipe. The host owns the child and its private stdio until revocation.
use super::*;
use std::{os::windows::fs::MetadataExt, process::Stdio};
use tokio::{
    io::{AsyncWriteExt, BufReader, Join},
    process::{Child, ChildStdin, ChildStdout, Command},
};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT, System::Threading::CREATE_NO_WINDOW,
};

const HELPER: &str = "apex-computer-helper-windows.exe";
type Control = BufReader<Join<ChildStdout, ChildStdin>>;

fn channel() -> &'static str {
    if cfg!(all(debug_assertions, feature = "dev-hmr")) {
        "dev"
    } else if apex_provenance::channel::NIGHTLY {
        "nightly"
    } else {
        "stable"
    }
}

fn sibling(daemon: &Path) -> Option<PathBuf> {
    let path = daemon.parent()?.join(HELPER);
    let meta = path.symlink_metadata().ok()?;
    (meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0).then_some(path)
}

async fn launch(token: &str) -> Result<(Child, Control, PathBuf), TurnStartFailure> {
    use TurnStartFailure::{Connection, Verification};
    let daemon = std::env::current_exe().map_err(|_| Verification)?;
    let path = sibling(&daemon).ok_or(Verification)?;
    let mut child = Command::new(&path)
        .arg("--helper")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Connection)?;
    let mut input = child.stdin.take().ok_or(Connection)?;
    let output = child.stdout.take().ok_or(Connection)?;
    let bootstrap = json!({
        "channel":channel(), "daemonImage":daemon, "daemonPid":std::process::id(), "turnToken":token
    });
    tokio::time::timeout(
        POLICY_DEADLINE,
        input.write_all(format!("{bootstrap}\n").as_bytes()),
    )
    .await
    .map_err(|_| Connection)?
    .map_err(|_| Connection)?;
    Ok((child, BufReader::new(tokio::io::join(output, input)), path))
}

async fn probe() -> Result<Value, TurnStartFailure> {
    let (_child, mut stream, _) = launch(&turn_token()?).await?;
    let result = rpc(&mut stream, "unified/status", json!({}))
        .await
        .map_err(|_| TurnStartFailure::Connection)?;
    if result["platform"] != "windows" {
        return Err(TurnStartFailure::Verification);
    }
    Ok(result)
}

impl Host {
    pub async fn computer_status(&self) -> Value {
        let mut status = json!({
            "platform":"windows", "enabled":self.computer.enabled(), "available":false,
            "inputAvailable":false, "screenCaptureAccess":false, "skipAppPrompts":false,
            "cursorOverlayLabelsEnabled":false, "cursorOverlay":{"enabled":false},
            "awayMode":{"enabled":false}
        });
        match probe().await {
            Ok(helper) => {
                for key in ["available", "inputAvailable", "screenCaptureAccess"] {
                    status[key] = json!(helper[key] == true);
                }
                if status["available"] != true {
                    status["reason"] =
                        json!("Unified Computer Use needs an interactive Windows desktop.");
                }
            }
            Err(error) => status["reason"] = json!(error.notice()),
        }
        status
    }

    pub async fn computer_setup(&self) -> Result<Value, String> {
        Ok(self.computer_status().await)
    }
}

impl TurnHook {
    pub(super) async fn start_windows(
        &self,
        id: &ParticipantId,
        request: &mut TurnRequest,
        access: Access,
    ) -> Result<Option<Box<dyn Send>>, TurnStartFailure> {
        let host = self
            .host
            .upgrade()
            .ok_or(TurnStartFailure::AuthorityChanged)?;
        let maintenance = host
            .maintenance
            .enter()
            .map_err(|_| TurnStartFailure::AuthorityChanged)?;
        let mut admission = self.computer.admission(&self.thread, id.as_str());
        // Windows always prompts, even for a saved Full assistant or a
        // setting imported from a Mac.
        admission.skip_prompts = false;
        let token = turn_token()?;
        let (mut child, mut stream, relay) = launch(&token).await?;
        if !self.computer.ready(&admission) {
            return Err(TurnStartFailure::AuthorityChanged);
        }
        let names = (
            host.computer_participant_label(&self.thread, id),
            host.computer_thread_label(&self.thread),
        );
        let params = registration(
            &admission,
            id,
            names,
            &token,
            access,
            self.ended.is_some(),
            false,
            &self.computer.grant_scope(&admission),
        );
        register_turn(&mut stream, params).await?;
        // EOF on this private handle revokes the turn synchronously. The
        // child monitor allows tray cleanup, then kills a stuck helper.
        let (_, input) = stream.into_inner().into_inner();
        let (revoked, end) = tokio::sync::oneshot::channel();
        self.computer.commit(
            &admission,
            Active {
                thread: self.thread.clone(),
                participant: id.as_str().into(),
                token: token.clone(),
                _control: input,
                _revoked: revoked,
                ended: self.ended.clone(),
            },
        )?;
        request.computer = Some(ComputerTurn {
            relay,
            thread_id: self.thread.clone(),
            participant_id: id.as_str().into(),
            token: token.clone(),
        });
        let computer = Arc::downgrade(&self.computer);
        let lease = Lease {
            computer: computer.clone(),
            token: token.clone(),
        };
        tokio::spawn(async move {
            let _maintenance = maintenance;
            tokio::select! {
                _ = child.wait() => {
                    // Tray Stop and unexpected exit both revoke this turn only.
                    if let Some(computer) = computer.upgrade() {
                        computer.active.lock().unwrap().remove(&token);
                    }
                }
                _ = end => {
                    // kill_on_drop also covers runtime shutdown.
                    let _ = tokio::time::timeout(Duration::from_millis(250), child.wait()).await;
                }
            }
        });
        Ok(Some(Box::new(lease)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    #[test]
    fn helper_must_be_a_sibling_file() {
        let tmp = tempfile::tempdir().unwrap();
        let daemon = tmp.path().join("apex-daemon.exe");
        assert_eq!(sibling(&daemon), None);
        let helper = tmp.path().join(HELPER);
        std::fs::write(&helper, []).unwrap();
        assert_eq!(sibling(&daemon), Some(helper));
    }

    #[tokio::test]
    async fn registration_requires_a_positive_reply() {
        let (client, peer) = tokio::io::duplex(4096);
        let mut stream = BufReader::new(client);
        tokio::spawn(async move {
            let mut peer = BufReader::new(peer);
            let mut line = String::new();
            peer.read_line(&mut line).await.unwrap();
            let reply = json!({"jsonrpc":"2.0","id":1,"result":{"registered":false}});
            peer.get_mut()
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        });
        assert_eq!(
            register_turn(&mut stream, json!({})).await,
            Err(TurnStartFailure::Registration)
        );
    }

    #[tokio::test]
    async fn disable_revokes_active_helpers_and_rejects_stale_admission() {
        let tmp = tempfile::tempdir().unwrap();
        let computer = Computer::new(tmp.path());
        computer.set_enabled(true).unwrap();
        let admission = computer.admission("thread", "bot");
        let ended = Arc::new(tokio::sync::Notify::new());
        let active = || Active {
            thread: "thread".into(),
            participant: "bot".into(),
            token: turn_token().unwrap(),
            _control: Command::new(std::env::current_exe().unwrap())
                .arg("--list")
                .stdout(Stdio::null())
                .stdin(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap()
                .stdin
                .take()
                .unwrap(),
            _revoked: tokio::sync::oneshot::channel().0,
            ended: Some(ended.clone()),
        };
        computer.commit(&admission, active()).unwrap();
        computer.set_enabled(false).unwrap();
        tokio::time::timeout(POLICY_DEADLINE, ended.notified())
            .await
            .unwrap();
        assert!(computer.active.lock().unwrap().is_empty());
        computer.set_enabled(true).unwrap();
        assert_eq!(
            computer.commit(&admission, active()),
            Err(TurnStartFailure::AuthorityChanged)
        );
    }

    #[tokio::test]
    async fn participant_revoke_leaves_other_windows_agent_alive() {
        let tmp = tempfile::tempdir().unwrap();
        let computer = Computer::new(tmp.path());
        computer.set_enabled(true).unwrap();
        let null_admission = computer.admission("thread", "null");
        let flash_admission = computer.admission("thread", "flash");
        let null_scope = computer.grant_scope(&null_admission);
        let flash_scope = computer.grant_scope(&flash_admission);
        let null_ended = Arc::new(tokio::sync::Notify::new());
        let flash_ended = Arc::new(tokio::sync::Notify::new());
        let active = |participant: &str, ended: Arc<tokio::sync::Notify>| Active {
            thread: "thread".into(),
            participant: participant.into(),
            token: turn_token().unwrap(),
            _control: Command::new(std::env::current_exe().unwrap())
                .arg("--list")
                .stdout(Stdio::null())
                .stdin(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap()
                .stdin
                .take()
                .unwrap(),
            _revoked: tokio::sync::oneshot::channel().0,
            ended: Some(ended),
        };
        computer
            .commit(&null_admission, active("null", null_ended.clone()))
            .unwrap();
        computer
            .commit(&flash_admission, active("flash", flash_ended.clone()))
            .unwrap();
        computer.revoke(Some("thread"), Some("flash"));
        tokio::time::timeout(POLICY_DEADLINE, flash_ended.notified())
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(20), null_ended.notified())
                .await
                .is_err(),
            "revoking flash leaves null's active Windows helper alive"
        );
        assert!(computer.ready(&null_admission));
        assert!(!computer.ready(&flash_admission));
        assert_eq!(computer.grant_scope(&computer.admission("thread", "null")), null_scope);
        assert_ne!(computer.grant_scope(&computer.admission("thread", "flash")), flash_scope);
        assert_eq!(
            computer.commit(&flash_admission, active("flash", flash_ended.clone())),
            Err(TurnStartFailure::AuthorityChanged)
        );
    }
}
