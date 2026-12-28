//! The local-only pairing and remote-access commands (`pair_*`,
//! `remote_*`), run for `Trust::Local` sessions only. Each runs on a task
//! of its own, since `pair_wait` waits up to the invitation's lifetime and
//! `pair_approve` and `remote_advertise` write to disk.
//!
//! An `err` answer also carries a `reason` word, so the desktop and the CLI
//! can tell an expiry from a cancel or a phone that left without reading
//! the text.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::protocol::Daemon;
use crate::remote_config;

#[derive(schemars::JsonSchema, Debug, serde::Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum PairRequest {
    PairStart {},
    PairWait { invitation: String },
    PairApprove { invitation: String, claim_id: String },
    PairCancel { invitation: String },
    RemoteInfo {},
    RemoteAdvertise { addrs: Vec<String> },
    RemoteRelay {
        #[serde(default)]
        relay: Option<String>,
    },
    RemoteSet {
        enabled: bool,
        #[serde(default)]
        import: bool,
    },
}

/// An `err` answer: the text, and a word naming why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub err: String,
    pub reason: &'static str,
}

impl Refusal {
    pub fn new(err: impl Into<String>, reason: &'static str) -> Refusal {
        Refusal { err: err.into(), reason }
    }

    /// The reply frame for request `id`.
    pub fn frame(&self, id: u64) -> Value {
        json!({ "id": id, "err": self.err, "reason": self.reason })
    }
}

/// Run `request` for a local session.
pub async fn run(daemon: Arc<Daemon>, request: PairRequest) -> Result<Value, Refusal> {
    match request {
        PairRequest::RemoteInfo {} => Ok(info(&daemon).await),
        PairRequest::RemoteSet { enabled, import } => set_remote(&daemon, enabled, import).await,
        PairRequest::RemoteAdvertise { addrs } => {
            let data = daemon.data.clone();
            remote_config::check_all(&addrs).map_err(|why| Refusal::new(why, "bad_address"))?;
            let saved = tokio::task::spawn_blocking(move || remote_config::set_advertised(&data, &addrs)).await.map_err(|_| Refusal::new("saving the addresses failed unexpectedly", "io"))?;
            saved.map(|list| json!({ "advertise": list })).map_err(|why| Refusal::new(why, "io"))
        }
        PairRequest::RemoteRelay { relay } => {
            let normalized = match relay.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                None => None,
                Some(raw) => Some(apex_pairing::normalize_relay_url(raw).map_err(|why| Refusal::new(why, "bad_relay"))?),
            };
            set_relay(&daemon, normalized).await
        }
        #[cfg(feature = "remote")]
        other => pairing::run(daemon, other).await,
        #[cfg(not(feature = "remote"))]
        _ => Err(Refusal::new("this apex-daemon was built without remote access (cargo feature `remote`)", "not_remote")),
    }
}

/// `remote_info`: `{enabled, endpoint_id, port, advertise}`. It reads the
/// controller's current state. Off, `port` is the one saved for the next
/// start (or null).
async fn info(daemon: &Daemon) -> Value {
    #[cfg(feature = "remote")]
    {
        return daemon.remote.snapshot(&daemon.data).await;
    }
    #[cfg(not(feature = "remote"))]
    {
        let mut value = json!({ "enabled": false, "endpoint_id": null, "port": remote_config::port(&daemon.data), "advertise": remote_config::advertised(&daemon.data) });
        if let Some(custom) = remote_config::relay(&daemon.data) {
            value["custom_relay"] = json!(custom);
        }
        value
    }
}

/// `remote_relay`. Saves or clears the custom self-hosted relay URL and
/// applies it live when remote access is running.
#[cfg(feature = "remote")]
async fn set_relay(daemon: &Arc<Daemon>, relay: Option<String>) -> Result<Value, Refusal> {
    daemon.remote.set_relay(daemon, relay).await.map_err(|why| Refusal::new(why, "io"))
}

#[cfg(not(feature = "remote"))]
async fn set_relay(daemon: &Arc<Daemon>, relay: Option<String>) -> Result<Value, Refusal> {
    let data = daemon.data.clone();
    let saved = tokio::task::spawn_blocking(move || remote_config::set_relay(&data, relay.as_deref()))
        .await
        .map_err(|_| Refusal::new("saving the relay failed unexpectedly", "io"))?
        .map_err(|why| Refusal::new(why, "io"))?;
    let mut value = json!({ "enabled": false, "endpoint_id": null, "port": remote_config::port(&daemon.data), "advertise": remote_config::advertised(&daemon.data) });
    if let Some(custom) = saved {
        value["custom_relay"] = json!(custom);
    }
    Ok(value)
}

/// `remote_set`. An import is applied only when the daemon has no saved setting.
#[cfg(feature = "remote")]
async fn set_remote(daemon: &Arc<Daemon>, enabled: bool, import: bool) -> Result<Value, Refusal> {
    daemon.remote.set(daemon, enabled, import).await.map_err(|why| Refusal::new(why, "io"))
}

#[cfg(not(feature = "remote"))]
async fn set_remote(_daemon: &Arc<Daemon>, _enabled: bool, _import: bool) -> Result<Value, Refusal> {
    Err(Refusal::new("this apex-daemon was built without remote access (cargo feature `remote`)", "not_remote"))
}

#[cfg(feature = "remote")]
mod pairing {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};

    use crate::devices::now_ms;
    use crate::pairing::invites::{HostInfo, PairError, LIFETIME_MS};

    /// Why it was refused, as a word for the reply.
    pub fn reason(e: &PairError) -> &'static str {
        match e {
            PairError::Unknown => "unknown",
            PairError::Expired => "expired",
            PairError::Used => "used",
            PairError::BadProof => "bad_proof",
            PairError::Cancelled => "cancelled",
            PairError::StaleClaim => "stale_claim",
            PairError::PhoneLeft => "phone_left",
            PairError::Changed => "changed",
            PairError::Registry(_) => "registry",
        }
    }

    fn refused(e: PairError) -> Refusal {
        Refusal { reason: reason(&e), err: e.to_string() }
    }

    fn id16(field: &str, text: &str) -> Result<[u8; 16], Refusal> {
        B64.decode(text).ok().and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| Refusal::new(format!("{field} is not a pairing id"), "bad_request"))
    }

    pub async fn run(daemon: Arc<Daemon>, request: PairRequest) -> Result<Value, Refusal> {
        match request {
            PairRequest::PairStart {} => start(daemon).await,
            PairRequest::PairWait { invitation } => {
                let inv = id16("invitation", &invitation)?;
                let claim = daemon.invites.wait(&inv).await.map_err(refused)?;
                Ok(json!({
                    "claim_id": B64.encode(claim.claim_id), "phone_id": claim.phone_id, "label": claim.label,
                    "code": claim.code, "previously_revoked_at": claim.previously_revoked_at,
                }))
            }
            PairRequest::PairApprove { invitation, claim_id } => {
                let (inv, claim) = (id16("invitation", &invitation)?, id16("claim_id", &claim_id)?);
                // It fsyncs devices.json under machine_lock -> pairing lock so a pairing approval
                // can never race with adding a machine carrier key using the same endpoint ID.
                let approved = tokio::task::spawn_blocking(move || {
                    daemon.host.with_machine_lock(|| {
                        daemon.invites.approve(&inv, &claim, &daemon.devices, now_ms())
                    })
                }).await;
                let device = approved.map_err(|_| Refusal::new("the approval failed unexpectedly", "registry"))?.map_err(refused)?;
                Ok(json!({ "device": device }))
            }
            PairRequest::PairCancel { invitation } => {
                let inv = id16("invitation", &invitation)?;
                daemon.invites.cancel(&inv).map(|()| Value::Null).map_err(refused)
            }
            PairRequest::RemoteInfo {} | PairRequest::RemoteAdvertise { .. } | PairRequest::RemoteRelay { .. } | PairRequest::RemoteSet { .. } => unreachable!("answered by super::run"),
        }
    }

    /// The most of this machine's own addresses that go into the QR, so it
    /// stays small enough to scan from a terminal.
    pub const MAX_LAN_ADDRS: usize = 4;

    /// Worth putting in the QR: not loopback, unspecified or link-local (a
    /// link-local address needs an interface the phone can't name).
    pub fn dialable(ip: std::net::IpAddr) -> bool {
        match ip {
            std::net::IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local(),
            std::net::IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unspecified() && !v6.is_unicast_link_local(),
        }
    }

    /// The message when this daemon isn't serving remote access.
    pub const NOT_REMOTE: &str = "Phone connections are off, so no phone could reach this machine. Turn them on in Deck's Settings → Machines → Phones, or start the daemon with `apex-daemon serve --remote`, then try again.";

    async fn start(daemon: Arc<Daemon>) -> Result<Value, Refusal> {
        // The name lookup can run a process. Do it before taking the
        // controller lock, which also covers turning connections off.
        let name = tokio::task::spawn_blocking(machine_name).await.unwrap_or_else(|_| "This computer".into());
        let extra = remote_config::advertised(&daemon.data);
        let now = now_ms();
        // Held across `invites.start`, so an off cannot cancel this one out
        // from under the start, and the endpoint clone does not outlive the lock.
        let made = daemon.remote.with_running_relay(|endpoint, relay| {
            let mut addrs: Vec<String> = endpoint.addr().ip_addrs().filter(|a| dialable(a.ip())).take(MAX_LAN_ADDRS).map(|a| a.to_string()).collect();
            for addr in &extra {
                if !addrs.contains(addr) {
                    addrs.push(addr.clone());
                }
            }
            let host = HostInfo { host: *endpoint.id().as_bytes(), name: name.clone(), relay: relay.to_string(), addrs };
            let invite = daemon.invites.start(host, now);
            let link = invite.to_link_with_scheme(apex_provenance::channel::URL_SCHEME);
            json!({ "invitation": B64.encode(invite.inv), "link": link, "expires_at": now.saturating_add(LIFETIME_MS) })
        }).await;
        made.ok_or_else(|| Refusal::new(NOT_REMOTE, "not_remote"))
    }

    /// The name the phone shows for this machine: the Mac's Computer Name,
    /// else the host name.
    pub fn machine_name() -> String {
        #[cfg(target_os = "macos")]
        if let Ok(out) = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output() {
            let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !name.is_empty() {
                return name.chars().take(64).collect();
            }
        }
        #[cfg(unix)]
        let name = {
            let mut buffer = [0u8; 256];
            // SAFETY: gethostname writes at most `len` bytes into the buffer.
            let ok = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0;
            if ok { String::from_utf8_lossy(buffer.split(|b| *b == 0).next().unwrap_or_default()).into_owned() } else { String::new() }
        };
        #[cfg(windows)]
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        let name = name.strip_suffix(".local").unwrap_or(&name).trim();
        if name.is_empty() {
            "This computer".into()
        } else {
            name.chars().take(64).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_start_ignores_old_tier_and_threads_args() {
        let request: PairRequest = serde_json::from_value(json!({ "cmd": "pair_start", "args": { "tier": "read_only", "threads": ["r1"] } })).unwrap();
        assert!(matches!(request, PairRequest::PairStart {}));
    }

    #[test]
    fn channel_pairing_link_uses_active_url_scheme_and_round_trips() {
        for relay in [apex_pairing::RELAY, apex_pairing::LEGACY_RELAY] {
            let invite = apex_pairing::Invite {
                v: 1,
                host: [7; 32],
                name: "Mac".into(),
                relay: relay.into(),
                addrs: vec!["127.0.0.1:41641".into()],
                inv: [1; 16],
                secret: [2; 32],
                exp: 1_900_000_000,
                os: "macos".into(),
            };
            let link = invite.to_link_with_scheme(apex_provenance::channel::URL_SCHEME);
            let expected_prefix = format!("{}://pair?p=", apex_provenance::channel::URL_SCHEME);
            assert!(link.starts_with(&expected_prefix), "{link}");
            assert_eq!(apex_pairing::Invite::parse_link(&link, 1_800_000_000).unwrap(), invite);
        }
    }
}
