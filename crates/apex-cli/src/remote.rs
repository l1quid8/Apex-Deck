use crate::{
    client::Client,
    controller::{Outcome, choice, menu},
    state::Action,
};
use serde_json::json;
use std::{path::Path, process::Stdio};

pub(crate) const SSH_SETUP: &str = "On iPhone, open Machines → Add a machine → Remote SSH. SSH uses the account’s default Apex store. Use QR for this CLI’s selected store.";
pub(crate) const DESKTOP_SETUP: &str = "In Apex Deck for this host, open Settings → Machines → Phones → Pair phone. Scan the QR code and approve the matching code in Deck.";

pub(crate) fn menu_for_host() -> Result<Outcome, String> {
    let mut choices = Vec::new();
    if cfg!(target_os = "linux") {
        choices.push(choice(
            "Pair by QR · enable phone connections if off",
            "Scan with the phone and compare the code",
            Action::Setup("remote-pair".into()),
        ));
        choices.push(choice(
            "Set up over SSH · account’s default store",
            SSH_SETUP,
            Action::Setup("remote-ssh".into()),
        ));
    } else if cfg!(target_os = "macos") {
        choices.push(choice(
            "Pair by QR in Deck",
            DESKTOP_SETUP,
            Action::Setup("remote-desktop".into()),
        ));
    } else {
        return Err("Phone pairing is available on Linux and macOS hosts.".into());
    }
    choices.push(choice("Cancel", "Return to Apex", Action::Dismiss));
    Ok(menu(
        "Pair a phone · full access to all Apex threads on this host",
        choices,
    ))
}

pub(crate) async fn enable_if_needed(client: &Client) -> Result<(), String> {
    let info = client.request("remote_info", json!({})).await?;
    match info["enabled"].as_bool() {
        Some(true) => Ok(()),
        Some(false) => client
            .request("remote_set", json!({"enabled": true}))
            .await
            .map(|_| ()),
        None => Err("The host did not report its remote access status.".into()),
    }
}

/// None means the parent received a termination signal while the child owned the terminal.
pub(crate) async fn pair(
    data: &Path,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<Option<String>, String> {
    use tokio::io::AsyncReadExt;
    let daemon = crate::backend::sibling_daemon()?;
    let mut child = tokio::process::Command::new(daemon)
        .arg("pair")
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Could not start phone pairing: {e}"))?;
    let mut stderr = child.stderr.take().expect("stderr configured as a pipe");
    let mut error = Vec::new();
    let wait = async {
        let (status, _) = tokio::try_join!(child.wait(), stderr.read_to_end(&mut error))?;
        Ok::<_, std::io::Error>(status)
    };
    let status = tokio::select! {
        result = wait => result.map_err(|e| format!("Could not wait for phone pairing: {e}"))?,
        _ = shutdown => {
            // The helper handles SIGINT by cancelling its invitation with the daemon.
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGINT); }
            }
            if tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
            return Ok(None);
        }
    };
    if status.success() {
        Ok(Some("Phone paired with this host.".into()))
    } else {
        Err(format!(
            "Pairing ended. {}",
            crate::input::clean(String::from_utf8_lossy(&error).trim())
        ))
    }
}
