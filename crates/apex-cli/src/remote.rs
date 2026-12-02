use crate::{
    client::Client,
    controller::{Outcome, choice, menu},
    state::Action,
};
use serde_json::json;
use std::{path::Path, process::Stdio};

pub(crate) const SSH_SETUP: &str =
    "On the phone, open Machines → Add a machine → Remote SSH and enter this host’s SSH details.";
pub(crate) const DESKTOP_SETUP: &str = "In Apex Deck for this host, open Settings → Phones → Pair phone. Scan the QR code and approve the matching code in Deck.";

pub(crate) async fn menu_for_host(client: &Client) -> Result<Outcome, String> {
    let mut choices = Vec::new();
    if cfg!(target_os = "linux") {
        let info = client.request("remote_info", json!({})).await?;
        choices.push(match info["enabled"].as_bool() {
            Some(true) => choice(
                "Show pairing QR code",
                "Scan with the phone and compare the code",
                Action::Setup("remote-pair".into()),
            ),
            Some(false) => choice(
                "Turn on phone connections and show QR",
                "Enable remote access on this host and save that setting",
                Action::Setup("remote-enable-pair".into()),
            ),
            None => return Err("The host did not report its remote access status.".into()),
        });
        choices.push(choice(
            "Set up over SSH",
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

pub(crate) async fn pair(data: &Path) -> Result<String, String> {
    let daemon = crate::backend::sibling_daemon()?;
    let result = tokio::process::Command::new(daemon)
        .arg("pair")
        .arg("--data-dir")
        .arg(data)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Could not start phone pairing: {e}"))?
        .wait_with_output()
        .await
        .map_err(|e| format!("Could not wait for phone pairing: {e}"))?;
    if result.status.success() {
        Ok("Phone paired with this host.".into())
    } else {
        let reason = String::from_utf8_lossy(&result.stderr);
        Err(format!(
            "Pairing ended. {}",
            crate::input::clean(reason.trim())
        ))
    }
}
