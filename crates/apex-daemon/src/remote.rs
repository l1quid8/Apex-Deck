//! `serve --remote`: an iroh endpoint beside the local listeners, so paired
//! phones reach this machine from anywhere. iroh tries a direct path first
//! and falls back to our relay; it never asks the router to open a port.
//!
//! A connection is identified by the endpoint ID iroh authenticated. Unknown
//! or revoked IDs are closed with a reason code before any frame is read; a
//! paired device gets one stream that speaks the usual protocol as
//! `Trust::Device`.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use futures::{SinkExt, StreamExt};
use iroh::endpoint::{presets, Connection, PortmapperConfig, RecvStream, SendStream};
use iroh::{Endpoint, RelayMap, RelayMode, RelayUrl, SecretKey};
use serde_json::{json, Value};
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};

use crate::pairing::invites::{ClaimConn, InviteId, PairError};
use crate::pairing::{self, Transcript};
use crate::protocol::{self, Daemon, Ended, Trust, DEVICE_MAX_FRAME, HELLO_WAIT, MACHINE_MAX_FRAME};
use crate::devices::DeviceLookup;
use crate::{devices, files};

/// The ALPN a paired phone dials.
pub const ALPN: &[u8] = b"apex-deck/1";

/// The ALPN a phone dials to pair with a code from this machine.
pub const PAIR_ALPN: &[u8] = b"apex-deck/pair/1";

/// The TLS exporter label both sides bind a pairing proof to (empty
/// context, 32 bytes).
pub const PAIR_EKM_LABEL: &[u8] = b"EXPORTER-apex-deck-pair-v1";

/// The default relay remote access uses. iroh dials `<url>/relay` and probes
/// `<url>/ping`. Uses `connect.apexdeck.ai` (not a `relay.` subdomain, which
/// some ISPs block by name); users may configure a custom self-hosted relay in
/// `remote.json` or via `--remote-relay`.
pub const RELAY: &str = apex_pairing::RELAY;

/// The endpoint's secret key, owner-only. On a Mac this moves to the
/// Keychain before release.
pub const KEY_FILE: &str = "iroh-key";

/// The UDP port chosen at first start, kept so a forwarded port stays right,
/// and the advertised addresses (see `remote_config`).
pub const PORT_FILE: &str = crate::remote_config::FILE;

/// Why a connection was closed, as its QUIC close code.
pub mod close {
    pub const BYE: u32 = 0;
    pub const NOT_PAIRED: u32 = 1;
    pub const REVOKED: u32 = 2;
    pub const SUPERSEDED: u32 = 3;
    pub use crate::pairing::close::*;
}

/// Load the endpoint's key from `<data>/iroh-key`, making one the first time.
pub fn key(data: &Path) -> Result<SecretKey, String> {
    let path = data.join(KEY_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let text = text.trim();
            let mut bytes = [0u8; 32];
            if text.len() != 64 {
                return Err(format!("{} must hold 64 hex characters", path.display()));
            }
            for (i, byte) in bytes.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| format!("{} must hold 64 hex characters", path.display()))?;
            }
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            let hex: String = key.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
            files::write_private(&path, &format!("{hex}\n"))?;
            Ok(key)
        }
        Err(e) => Err(format!("could not read {}: {e}", path.display())),
    }
}

/// The port to bind: `--remote-port`, else the one saved at first start, else
/// 0 (the system picks; it's saved once bound).
pub fn port(data: &Path, flag: Option<u16>) -> u16 {
    flag.or_else(|| crate::remote_config::port(data)).unwrap_or(0)
}

/// Bind the endpoint. `relay: None` is for tests on one machine.
pub async fn bind(key: SecretKey, relay: Option<&str>, port: u16) -> Result<Endpoint, String> {
    let relay_mode = match relay {
        None => RelayMode::Disabled,
        Some(url) => RelayMode::Custom(RelayMap::from(url.parse::<RelayUrl>().map_err(|e| format!("relay {url}: {e}"))?)),
    };
    let builder = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(relay_mode)
        // No router changes the user didn't make.
        .portmapper_config(PortmapperConfig::Disabled)
        .alpns(vec![ALPN.to_vec(), PAIR_ALPN.to_vec()])
        .clear_ip_transports()
        .bind_addr(format!("0.0.0.0:{port}").as_str())
        .map_err(|e| e.to_string())?
        .bind_addr(format!("[::]:{port}").as_str())
        .map_err(|e| e.to_string())?;
    builder.bind().await.map_err(|e| format!("could not start remote access on UDP port {port}: {e}"))
}

/// Accept connections until the endpoint closes.
pub async fn accept(daemon: Arc<Daemon>, endpoint: Endpoint) {
    let host = endpoint.id();
    while let Some(incoming) = endpoint.accept().await {
        let daemon = Arc::clone(&daemon);
        tokio::spawn(async move {
            match tokio::time::timeout(HELLO_WAIT, incoming).await {
                Ok(Ok(connection)) if connection.alpn() == PAIR_ALPN => pair_serve(daemon, connection, host).await,
                Ok(Ok(connection)) => serve(daemon, connection).await,
                Ok(Err(e)) => tracing::warn!("a remote connection failed to set up: {e}"),
                Err(_) => tracing::warn!("a remote connection took too long to set up"),
            }
        });
    }
}

/// Serve one authenticated connection.
pub async fn serve(daemon: Arc<Daemon>, connection: Connection) {
    let id = connection.remote_id().to_string();
    // Hear of revokes and machine link changes BEFORE any lookup, so one in between isn't missed.
    let mut revokes = daemon.devices.subscribe();
    let machine_changes = daemon.host.subscribe_machine_changes();

    match daemon.devices.lookup_status(&id) {
        Err(_) => {
            // Unreadable device registry must fail closed and never fall through to machine lookup.
            connection.close(close::NOT_PAIRED.into(), b"paired device registry unavailable");
            return;
        }
        Ok(DeviceLookup::Revoked) => {
            // A revoked device must NEVER fall through to machine link lookup.
            connection.close(close::NOT_PAIRED.into(), b"this device isn't paired with this machine");
            return;
        }
        Ok(DeviceLookup::Live(device)) => {
            // Linux admission uses the same fail-closed policy as every protocol
            // command/frame; Mac and Windows do not need a Linux trust record.
            if daemon.uses_linux_device_policy() {
                if let Err(why) = crate::trust_host::check_device_epoch(&daemon.data, &device) {
                    connection.close(close::NOT_PAIRED.into(), why.as_bytes());
                    return;
                }
            }
            let stream = tokio::select! {
                stream = tokio::time::timeout(HELLO_WAIT, connection.accept_bi()) => stream,
                _ = async {
                    loop {
                        match revokes.recv().await {
                            Ok(revoked) if revoked == id => return,
                            Ok(_) => {}
                            Err(_) if daemon.devices.get(&id).is_none() => return,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => std::future::pending::<()>().await,
                            Err(_) => {}
                        }
                    }
                } => {
                    connection.close(close::REVOKED.into(), b"revoked");
                    return;
                }
            };
            let Ok(Ok((send, recv))) = stream else {
                connection.close(close::BYE.into(), b"no stream");
                return;
            };
            let (input, output) = protocol::lines_up_to(recv, send, DEVICE_MAX_FRAME);
            let ended = protocol::serve(daemon, Trust::Device(id), input, output).await;
            let (code, reason): (u32, &[u8]) = match ended {
                Ended::Closed => (close::BYE, b"bye"),
                Ended::Refused => (close::NOT_PAIRED, b"refused"),
                Ended::Revoked => (close::REVOKED, b"revoked"),
                Ended::Superseded => (close::SUPERSEDED, b"superseded"),
            };
            connection.close(code.into(), reason);
        }
        Ok(DeviceLookup::Unknown) => {
            let auth = match daemon.host.lookup_machine_link_by_carrier(&id) {
                Ok(Some(auth)) => auth,
                Ok(None) | Err(_) => {
                    connection.close(close::NOT_PAIRED.into(), b"this device isn't paired with this machine");
                    return;
                }
            };
            if daemon.uses_linux_device_policy() {
                if let Err(why) = crate::trust_host::check_machine_epoch(&daemon.data, auth.confined_epoch.as_deref()) {
                    connection.close(close::NOT_PAIRED.into(), why.as_bytes());
                    return;
                }
                if let Err(why) = daemon.require_confinement().await {
                    connection.close(close::NOT_PAIRED.into(), why.as_bytes());
                    return;
                }
            }
            let generation = match daemon.host.register_machine_connection(&auth.link_id, &id) {
                Ok(gen) => gen,
                Err(why) => {
                    connection.close(close::NOT_PAIRED.into(), why.as_bytes());
                    return;
                }
            };
            let mut guard = protocol::MachineGuard::new(
                Arc::clone(&daemon),
                auth.link_id.clone(),
                id.clone(),
                auth.confined_epoch.clone(),
                generation,
                machine_changes,
                revokes,
            );
            let stream = tokio::select! {
                stream = tokio::time::timeout(HELLO_WAIT, connection.accept_bi()) => Ok(stream),
                end = guard.cut_off() => Err(end),
            };
            let (machine_changes, revokes) = guard.into_receivers();
            let (send, recv) = match stream {
                Ok(Ok(Ok(streams))) => streams,
                Ok(_) => {
                    daemon.host.unregister_machine_connection(&auth.link_id, generation);
                    connection.close(close::BYE.into(), b"no stream");
                    return;
                }
                Err(end) => {
                    daemon.host.unregister_machine_connection(&auth.link_id, generation);
                    let (code, reason): (u32, &[u8]) = match end {
                        Ended::Superseded => (close::SUPERSEDED, b"superseded"),
                        _ => (close::REVOKED, b"revoked"),
                    };
                    connection.close(code.into(), reason);
                    return;
                }
            };
            let (input, output) = protocol::lines_up_to(recv, send, MACHINE_MAX_FRAME);
            let ended = protocol::serve_machine_with_generation(
                daemon,
                auth.link_id,
                id,
                Some((generation, machine_changes)),
                Some(revokes),
                input,
                output,
            )
            .await;
            let (code, reason): (u32, &[u8]) = match ended {
                Ended::Closed => (close::BYE, b"bye"),
                Ended::Refused => (close::NOT_PAIRED, b"refused"),
                Ended::Revoked => (close::REVOKED, b"revoked"),
                Ended::Superseded => (close::SUPERSEDED, b"superseded"),
            };
            connection.close(code.into(), reason);
        }
    }
}

/// A pairing line is at most this long.
pub const PAIR_MAX_LINE: usize = 4 * 1024;

/// From connect until the host replies `claimed`. After that the phone may
/// wait for the user's answer until the invitation expires.
pub const PAIR_EXCHANGE: Duration = Duration::from_secs(30);

/// How long a last line (`ok` or `err`) gets to arrive before the close.
pub const PAIR_LAST_LINE: Duration = Duration::from_secs(1);

/// The longest label a phone may give itself, in characters.
pub const PAIR_MAX_LABEL: usize = 64;

/// What the phone sends in step 2.
struct Ask {
    invitation: InviteId,
    label: String,
    proof: [u8; 32],
}

impl Ask {
    fn parse(line: &str) -> Option<Ask> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            invitation: String,
            label: String,
            proof: String,
        }
        let wire: Wire = serde_json::from_str(line).ok()?;
        let label: String = wire.label.chars().filter(|c| !c.is_control()).take(PAIR_MAX_LABEL).collect();
        let label = label.trim();
        Some(Ask {
            invitation: B64.decode(wire.invitation).ok()?.try_into().ok()?,
            label: if label.is_empty() { "Phone".to_string() } else { label.to_string() },
            proof: B64.decode(wire.proof).ok()?.try_into().ok()?,
        })
    }
}

/// The claimed connection, as invitations see it. A close from there
/// (expiry, cancel, a failed approval) marks it closed at once, so it is
/// never approved after; `pair_serve` hears the same outcome from
/// `settled` and sends its `err` line before closing with the code. If that
/// hasn't happened within twice `PAIR_LAST_LINE`, the connection is closed
/// here anyway.
struct PairConn {
    connection: Connection,
    closing: std::sync::atomic::AtomicBool,
    runtime: tokio::runtime::Handle,
}

impl ClaimConn for PairConn {
    fn is_open(&self) -> bool {
        !self.closing.load(std::sync::atomic::Ordering::SeqCst) && self.connection.close_reason().is_none()
    }

    fn close(&self, code: u32) {
        self.closing.store(true, std::sync::atomic::Ordering::SeqCst);
        let connection = self.connection.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(PAIR_LAST_LINE * 2).await;
            connection.close(code.into(), b"pairing over");
        });
    }
}

type Lines = (FramedRead<RecvStream, LinesCodec>, FramedWrite<SendStream, LinesCodec>);

/// Send a last line, give it `PAIR_LAST_LINE` to arrive, then close.
async fn pair_end(output: &mut FramedWrite<SendStream, LinesCodec>, connection: &Connection, line: Value, code: u32, reason: &[u8]) {
    let _ = tokio::time::timeout(PAIR_LAST_LINE, async {
        output.send(line.to_string()).await.ok()?;
        output.get_mut().finish().ok()?;
        output.get_ref().stopped().await.ok()
    })
    .await;
    connection.close(code.into(), reason);
}

/// Pair a phone (`apex-deck/pair/1`). `host` is this endpoint's own ID,
/// which goes into the transcript. Only the pairing exchange is spoken
/// here; no daemon command is ever run on this connection.
pub async fn pair_serve(daemon: Arc<Daemon>, connection: Connection, host: iroh::EndpointId) {
    let Some(host_name) = daemon.invites.live_name(devices::now_ms()) else {
        connection.close(close::PAIR_UNKNOWN.into(), b"no pairing code is open on this machine");
        return;
    };
    let Some(_slot) = daemon.invites.conn_slot() else {
        connection.close(close::BYE.into(), b"too many pairing connections");
        return;
    };
    let deadline = tokio::time::Instant::now() + PAIR_EXCHANGE;

    // Steps 1–2, within the deadline.
    let exchange = async {
        let (send, recv) = connection.open_bi().await.ok()?;
        let (mut input, mut output): Lines = protocol::lines_up_to(recv, send, PAIR_MAX_LINE);
        let mut challenge = [0u8; 32];
        getrandom::fill(&mut challenge).expect("the system's random source failed");
        output.send(json!({ "v": 1, "challenge": B64.encode(challenge), "host_name": host_name }).to_string()).await.ok()?;
        let line = input.next().await?.ok()?;
        Some((output, challenge, line))
    };
    let (mut output, challenge, line) = match tokio::time::timeout_at(deadline, exchange).await {
        Ok(Some(got)) => got,
        Ok(None) => return connection.close(close::BYE.into(), b"no pairing request"),
        Err(_) => return connection.close(close::BYE.into(), b"pairing took too long"),
    };
    #[cfg(test)]
    daemon.invites.frames_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let Some(ask) = Ask::parse(&line) else {
        return pair_end(&mut output, &connection, json!({ "err": "That's not a pairing request." }), close::BYE, b"not a pairing request").await;
    };

    // Step 3: the invitation, then the proof.
    let now = devices::now_ms();
    let refuse = |e: PairError| (json!({ "err": e.to_string() }), e.close_code());
    let secret = match daemon.invites.secret(&ask.invitation, now) {
        Ok(secret) => secret,
        Err(e) => {
            let (line, code) = refuse(e);
            return pair_end(&mut output, &connection, line, code, b"refused").await;
        }
    };
    let mut ekm = [0u8; 32];
    if connection.export_keying_material(&mut ekm, PAIR_EKM_LABEL, b"").is_err() {
        return connection.close(close::BYE.into(), b"no keying material");
    }
    let phone = connection.remote_id();
    let phone_id = phone.to_string();
    // Refuse pairing a device whose endpoint ID is already a live machine carrier key.
    if let Err(why) = daemon.host.with_machine_lock(|| daemon.host.check_not_live_carrier(&phone_id)) {
        return pair_end(&mut output, &connection, json!({ "err": why }), close::PAIR_DENIED, b"refused").await;
    }
    let transcript = Transcript { invitation: &ask.invitation, challenge: &challenge, host: host.as_bytes(), phone: phone.as_bytes(), ekm: &ekm };
    let proof_ok = pairing::verify(&secret, &transcript, &ask.proof);
    let code = pairing::code(&secret, &transcript);
    let conn = Arc::new(PairConn { connection: connection.clone(), closing: Default::default(), runtime: tokio::runtime::Handle::current() });
    let claim = match daemon.invites.claim(&daemon.devices, &ask.invitation, &phone_id, &ask.label, code, proof_ok, conn, now) {
        Ok(claim) => claim,
        Err(e) => {
            let (line, code) = refuse(e);
            return pair_end(&mut output, &connection, line, code, b"refused").await;
        }
    };

    // Step 4, still within the deadline; a phone gone by now burns it.
    let claimed = tokio::time::timeout_at(deadline, output.send(json!({ "claimed": true }).to_string())).await;
    if !matches!(claimed, Ok(Ok(()))) {
        daemon.invites.phone_left(&ask.invitation, &claim.claim_id);
        return connection.close(close::BYE.into(), b"pairing took too long");
    }

    // Steps 5–6: the user's answer, expiry, cancel or the phone leaving.
    // Waiting here is also what expires a claimed invitation on time.
    let outcome = tokio::select! {
        outcome = daemon.invites.settled(&ask.invitation, &claim.claim_id) => outcome,
        _ = connection.closed() => {
            daemon.invites.phone_left(&ask.invitation, &claim.claim_id);
            return;
        }
    };
    match outcome {
        Ok(_device) => {
            // Wire tolerance: installed iPhone builds label a missing tier "can only read".
            // Delete once every iPhone is on a TestFlight build containing Task 4.
            let ok = json!({ "ok": { "host_id": daemon.host_id, "host_name": host_name, "tier": "full", "threads": "all" } });
            pair_end(&mut output, &connection, ok, close::BYE, b"paired").await;
        }
        Err(e) => {
            let (line, code) = refuse(e);
            pair_end(&mut output, &connection, line, code, b"not paired").await;
        }
    }
}

/// The phone's side of pairing, for tests: what the iPhone bridge does,
/// using the same `apex_pairing` functions.
#[cfg(test)]
pub mod pair_phone {
    use super::*;
    use crate::pairing::Invite;
    use iroh::endpoint::ConnectionError;
    use iroh::{EndpointAddr, PublicKey};
    use std::net::SocketAddr;

    /// How the host closed the connection: its close code and reason (or
    /// the `{"err"}` text it sent first). `u32::MAX` when it wasn't an
    /// application close, e.g. the dial itself failed.
    pub type Refused = (u32, String);

    pub async fn closed_with(connection: &Connection) -> Refused {
        match tokio::time::timeout(Duration::from_secs(5), connection.closed()).await {
            Ok(ConnectionError::ApplicationClosed(c)) => (u32::try_from(c.error_code.into_inner()).unwrap_or(u32::MAX), String::from_utf8_lossy(&c.reason).into_owned()),
            Ok(other) => (u32::MAX, other.to_string()),
            Err(_) => (u32::MAX, "still open".into()),
        }
    }

    pub struct PairPhone {
        /// Kept: dropping it would stop the phone's side of the connection.
        pub endpoint: Endpoint,
        pub connection: Connection,
        input: FramedRead<RecvStream, LinesCodec>,
        output: FramedWrite<SendStream, LinesCodec>,
        pub challenge: [u8; 32],
        pub host_name: String,
        phone: [u8; 32],
        host: [u8; 32],
        ekm: [u8; 32],
    }

    impl PairPhone {
        /// Dial the invite's host at `at` and read the challenge. Checks the
        /// host iroh authenticated is the invite's before reading anything.
        pub async fn connect(key: SecretKey, at: SocketAddr, invite: &Invite) -> Result<PairPhone, Refused> {
            let phone = *key.public().as_bytes();
            let endpoint = bind(key, None, 0).await.unwrap();
            let host = PublicKey::from_bytes(&invite.host).map_err(|e| (u32::MAX, e.to_string()))?;
            let addr: EndpointAddr = serde_json::from_value(json!({ "id": host.to_string(), "addrs": [{ "Ip": at.to_string() }] })).unwrap();
            let connection = match tokio::time::timeout(Duration::from_secs(10), endpoint.connect(addr, PAIR_ALPN)).await {
                Ok(Ok(connection)) => connection,
                Ok(Err(e)) => return Err((u32::MAX, e.to_string())),
                Err(_) => return Err((u32::MAX, "dial timed out".into())),
            };
            if connection.remote_id().as_bytes() != &invite.host {
                connection.close(close::BYE.into(), b"not the host in the code");
                return Err((u32::MAX, "wrong host".into()));
            }
            let (send, recv) = match tokio::time::timeout(Duration::from_secs(10), connection.accept_bi()).await {
                Ok(Ok(streams)) => streams,
                _ => return Err(closed_with(&connection).await),
            };
            let (mut input, output) = protocol::lines_up_to(recv, send, 4096);
            let first = match tokio::time::timeout(Duration::from_secs(10), input.next()).await {
                Ok(Some(Ok(line))) => serde_json::from_str::<Value>(&line).unwrap(),
                _ => return Err(closed_with(&connection).await),
            };
            assert_eq!(first["v"], 1, "{first}");
            let challenge: [u8; 32] = B64.decode(first["challenge"].as_str().unwrap()).unwrap().try_into().unwrap();
            let mut ekm = [0u8; 32];
            connection.export_keying_material(&mut ekm, PAIR_EKM_LABEL, b"").unwrap();
            let host = *connection.remote_id().as_bytes();
            Ok(PairPhone { endpoint, connection, input, output, challenge, host_name: first["host_name"].as_str().unwrap().to_string(), phone, host, ekm })
        }

        fn transcript<'a>(&'a self, invite: &'a Invite, phone: &'a [u8; 32]) -> Transcript<'a> {
            Transcript { invitation: &invite.inv, challenge: &self.challenge, host: &self.host, phone, ekm: &self.ekm }
        }

        /// The proof as if this phone's ID were `phone`.
        pub fn proof_as(&self, invite: &Invite, phone: &[u8; 32]) -> [u8; 32] {
            pairing::proof(&invite.secret, &self.transcript(invite, phone))
        }

        pub fn proof(&self, invite: &Invite) -> [u8; 32] {
            self.proof_as(invite, &self.phone)
        }

        /// The code this phone shows, from its own transcript.
        pub fn code(&self, invite: &Invite) -> String {
            pairing::code(&invite.secret, &self.transcript(invite, &self.phone))
        }

        pub async fn send(&mut self, frame: Value) {
            self.output.send(frame.to_string()).await.unwrap();
        }

        /// The next line, or how the connection was closed.
        pub async fn next(&mut self) -> Result<Value, Refused> {
            match tokio::time::timeout(Duration::from_secs(10), self.input.next()).await {
                Ok(Some(Ok(line))) => Ok(serde_json::from_str(&line).unwrap()),
                _ => Err(closed_with(&self.connection).await),
            }
        }

        /// Ask for the invitation with `proof`: `claimed`, or why not.
        pub async fn claim_with(&mut self, invite: &Invite, proof: &[u8; 32]) -> Result<Value, Refused> {
            self.send(json!({ "invitation": B64.encode(invite.inv), "label": "Tyler's iPhone", "proof": B64.encode(proof) })).await;
            self.reply().await
        }

        /// A reply line; an `{"err"}` line is followed by the close code.
        pub async fn reply(&mut self) -> Result<Value, Refused> {
            let line = self.next().await?;
            match line.get("err") {
                Some(err) => Err((closed_with(&self.connection).await.0, err.as_str().unwrap_or_default().to_string())),
                None => Ok(line),
            }
        }
    }

    /// Play the phone: dial, prove, wait for the user's answer. `Ok` holds
    /// the host's `ok` object.
    pub async fn pair_dial(key: SecretKey, at: SocketAddr, invite: &Invite) -> Result<Value, Refused> {
        let mut phone = PairPhone::connect(key, at, invite).await?;
        let proof = phone.proof(invite);
        let claimed = phone.claim_with(invite, &proof).await?;
        assert_eq!(claimed, json!({ "claimed": true }));
        let answer = phone.reply().await?;
        Ok(answer["ok"].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Devices;
    use apex_host::HostPaths;
    use futures::{SinkExt, StreamExt};
    use iroh::endpoint::{ConnectionError, VarInt};
    use iroh::EndpointAddr;
    use std::time::Duration;

    async fn daemon(data: &Path) -> (Arc<Daemon>, Endpoint) {
        daemon_with_policy(data, false).await
    }

    async fn daemon_with_policy(data: &Path, linux_policy: bool) -> (Arc<Daemon>, Endpoint) {
        let host = apex_host::test_support::isolated_host_assuming_verified_ui(HostPaths { data: data.to_path_buf(), downloads: None }, tokio::runtime::Handle::current());
        let daemon = Arc::new(Daemon { voice: crate::voice::VoiceServer::new(data), host, host_id: "host-1".into(), boot_id: "boot-1".into(), token: None, devices: Arc::new(Devices::open(data)), gateway_keys: Arc::new(crate::gateway_keys::GatewayKeys::load(data).unwrap()), gateway: Default::default(), data: data.to_path_buf(), linux_device_policy: Some(linux_policy), confinement: Default::default(), invites: Default::default(), remote: Default::default() });
        if linux_policy { daemon.confinement.set(Ok(())).unwrap(); }
        let endpoint = bind(key(data).unwrap(), None, 0).await.unwrap();
        tokio::spawn(accept(Arc::clone(&daemon), endpoint.clone()));
        (daemon, endpoint)
    }

    /// Where `server` listens on this machine, with no relay.
    fn local_addr(server: &Endpoint) -> EndpointAddr {
        let port = server.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
        serde_json::from_value(json!({ "id": server.id().to_string(), "addrs": [{ "Ip": format!("127.0.0.1:{port}") }] })).unwrap()
    }

    struct Phone {
        /// Kept: dropping it would stop the phone's side of the connection.
        _endpoint: Endpoint,
        connection: Connection,
        input: tokio_util::codec::FramedRead<iroh::endpoint::RecvStream, tokio_util::codec::LinesCodec>,
        output: tokio_util::codec::FramedWrite<iroh::endpoint::SendStream, tokio_util::codec::LinesCodec>,
    }

    impl Phone {
        async fn dial(key: SecretKey, server: &Endpoint) -> Phone {
            let client = bind(key, None, 0).await.unwrap();
            let connection = client.connect(local_addr(server), ALPN).await.unwrap();
            let (send, recv) = connection.open_bi().await.unwrap();
            let (input, output) = protocol::lines(recv, send);
            Phone { _endpoint: client, connection, input, output }
        }

        async fn call(&mut self, frame: Value) -> Option<Value> {
            self.output.send(frame.to_string()).await.ok()?;
            let line = tokio::time::timeout(Duration::from_secs(10), self.input.next()).await.ok()??.ok()?;
            Some(serde_json::from_str(&line).unwrap())
        }

        async fn closed_with(&self) -> Option<VarInt> {
            match tokio::time::timeout(Duration::from_secs(2), self.connection.closed()).await.expect("closed in time") {
                ConnectionError::ApplicationClosed(close) => Some(close.error_code),
                _ => None,
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_paired_phone_has_full_access_and_still_refuses_never_commands() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let phone_key = SecretKey::generate();
        daemon.devices.add(&phone_key.public().to_string(), "Phone", false).unwrap();

        let mut phone = Phone::dial(phone_key, &server).await;
        let hello = phone.call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await.unwrap();
        assert_eq!(hello["ok"]["host_id"], "host-1");
        let terminals = phone.call(json!({ "id": 1, "cmd": "pty_list", "args": {} })).await.unwrap();
        assert!(terminals["ok"].is_array(), "{terminals}");
        let refused = phone.call(json!({ "id": 2, "cmd": "quit_app", "args": {} })).await.unwrap();
        assert_eq!(refused["err"], "not allowed from a remote device");
        assert!(daemon.devices.get(&phone.connection.remote_id().to_string()).is_none(), "the phone sees the server's ID");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_revoked_phone_is_closed_with_the_revoked_code() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let phone_key = SecretKey::generate();
        let phone_id = phone_key.public().to_string();
        daemon.devices.add(&phone_id, "Phone", false).unwrap();
        let mut phone = Phone::dial(phone_key, &server).await;
        phone.call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await.unwrap();
        daemon.devices.revoke(&phone_id).unwrap();
        assert_eq!(phone.closed_with().await, Some(VarInt::from(close::REVOKED)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unknown_phone_is_closed_before_any_frame() {
        let data = crate::devices::tests::folder();
        let (_daemon, server) = daemon(&data.0).await;
        // Not `Phone::dial`: the close can beat its `open_bi`.
        let client = bind(SecretKey::generate(), None, 0).await.unwrap();
        let connection = client.connect(local_addr(&server), ALPN).await.unwrap();
        assert_eq!(super::pair_phone::closed_with(&connection).await, (close::NOT_PAIRED, "this device isn't paired with this machine".into()));
    }

    #[test]
    fn the_key_and_port_are_kept_in_the_data_folder() {
        let data = crate::devices::tests::folder();
        let first = key(&data.0).unwrap();
        assert_eq!(key(&data.0).unwrap().public(), first.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(data.0.join(KEY_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(port(&data.0, None), 0);
        std::fs::write(data.0.join(PORT_FILE), r#"{"port":41641}"#).unwrap();
        assert_eq!(port(&data.0, None), 41641);
        assert_eq!(port(&data.0, Some(7000)), 7000);
    }

    // ---- Pairing (`apex-deck/pair/1`) ----

    use super::pair_phone::{closed_with, pair_dial, PairPhone};
    use crate::devices::now_ms;
    use crate::pairing::invites::HostInfo;
    use crate::pairing::Invite;
    use std::net::SocketAddr;
    use std::sync::atomic::Ordering;

    fn socket(server: &Endpoint) -> SocketAddr {
        let port = server.bound_sockets().iter().map(|a| a.port()).find(|p| *p != 0).unwrap();
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    /// An invitation naming `host` (normally the server's own ID).
    fn invite_for(daemon: &Daemon, host: iroh::EndpointId) -> Invite {
        let info = HostInfo { host: *host.as_bytes(), name: "Test Mac".into(), relay: crate::pairing::RELAY.into(), addrs: vec![] };
        daemon.invites.start(info, now_ms())
    }

    /// Approve the claim now, off the async workers (the registry write
    /// blocks).
    async fn approve(daemon: &Arc<Daemon>, invite: &Invite) -> Result<crate::devices::Device, PairError> {
        let claim = tokio::time::timeout(Duration::from_secs(10), daemon.invites.wait(&invite.inv)).await.expect("a claim in time")?;
        let daemon = Arc::clone(daemon);
        let inv = invite.inv;
        tokio::task::spawn_blocking(move || daemon.invites.approve(&inv, &claim.claim_id, &daemon.devices, now_ms())).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_pairs_then_is_served_with_the_same_key() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let approver = {
            let (daemon, invite) = (Arc::clone(&daemon), invite.clone());
            tokio::spawn(async move { approve(&daemon, &invite).await })
        };
        let ok = pair_dial(key.clone(), socket(&server), &invite).await.unwrap();
        assert_eq!(ok, json!({ "host_id": "host-1", "host_name": "Test Mac", "tier": "full", "threads": "all" }));
        let device = approver.await.unwrap().unwrap();
        assert_eq!(device.endpoint_id, key.public().to_string());
        assert_eq!(device.label, "Tyler's iPhone");

        let mut phone = Phone::dial(key, &server).await;
        let hello = phone.call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await.unwrap();
        assert_eq!(hello["ok"]["host_id"], "host-1");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_live_invitation_is_closed_before_any_frame() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        daemon.invites.cancel(&invite.inv).unwrap();
        let refused = PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await.err().unwrap();
        assert_eq!(refused.0, close::PAIR_UNKNOWN, "{refused:?}");
        assert_eq!(daemon.invites.frames_read.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_secret_is_a_bad_proof() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let mut invite = invite_for(&daemon, server.id());
        let real = invite.secret;
        invite.secret = [7; 32];
        assert_eq!(pair_dial(SecretKey::generate(), socket(&server), &invite).await.err().unwrap().0, close::PAIR_BAD_PROOF);
        assert_eq!(daemon.invites.secret(&invite.inv, now_ms()), Ok(real), "still open for the right phone");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_proof_replayed_on_another_connection_is_bad() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let mut first = PairPhone::connect(key.clone(), socket(&server), &invite).await.unwrap();
        let captured = first.proof(&invite);
        let mut second = PairPhone::connect(key, socket(&server), &invite).await.unwrap();
        assert_eq!(second.claim_with(&invite, &captured).await.err().unwrap().0, close::PAIR_BAD_PROOF);
        // The captured proof was good on its own connection.
        assert_eq!(first.claim_with(&invite, &captured).await.unwrap(), json!({ "claimed": true }));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_proof_for_another_phone_id_is_bad() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let other = *SecretKey::generate().public().as_bytes();
        let mut phone = PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await.unwrap();
        let proof = phone.proof_as(&invite, &other);
        assert_eq!(phone.claim_with(&invite, &proof).await.err().unwrap().0, close::PAIR_BAD_PROOF);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wrong_host_key_is_rejected() {
        let data = crate::devices::tests::folder();
        let (daemon_b, server_b) = daemon(&data.0).await;
        let key_a = SecretKey::generate();
        // The code names host A, but B listens at the address.
        let invite = invite_for(&daemon_b, key_a.public());
        let refused = pair_dial(SecretKey::generate(), socket(&server_b), &invite).await.err().unwrap();
        assert_eq!(refused.0, u32::MAX, "the dial fails: {refused:?}");
        assert_eq!(daemon_b.invites.frames_read.load(Ordering::SeqCst), 0, "no proof reached the daemon");
        assert!(daemon_b.invites.secret(&invite.inv, now_ms()).is_ok(), "nothing claimed");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn approve_after_phone_left_adds_nothing() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let mut phone = PairPhone::connect(key.clone(), socket(&server), &invite).await.unwrap();
        let proof = phone.proof(&invite);
        phone.claim_with(&invite, &proof).await.unwrap();
        let claim = daemon.invites.wait(&invite.inv).await.unwrap();
        phone.connection.close(0u32.into(), b"gone");
        // The daemon hears of it without anyone asking.
        let left = tokio::time::timeout(Duration::from_secs(5), daemon.invites.settled(&invite.inv, &claim.claim_id)).await.unwrap();
        assert_eq!(left, Err(PairError::PhoneLeft));
        assert_eq!(daemon.invites.approve(&invite.inv, &claim.claim_id, &daemon.devices, now_ms()), Err(PairError::PhoneLeft));
        assert!(daemon.devices.get(&key.public().to_string()).is_none());
    }

    /// Nobody calls approve, wait or expire_due: the pairing connection's
    /// own wait expires the invitation and closes the phone.
    #[tokio::test(flavor = "multi_thread")]
    async fn expiry_while_claimed_closes_the_phone_at_once() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let mut phone = PairPhone::connect(key.clone(), socket(&server), &invite).await.unwrap();
        let proof = phone.proof(&invite);
        phone.claim_with(&invite, &proof).await.unwrap();
        daemon.invites.expire_in(&invite.inv, Duration::from_millis(300));
        let started = std::time::Instant::now();
        let refused = phone.reply().await.err().unwrap();
        assert_eq!(refused.0, close::PAIR_EXPIRED, "{refused:?}");
        assert!(started.elapsed() < Duration::from_secs(2), "closed at expiry, took {:?}", started.elapsed());
        let claim_id = [0u8; 16];
        assert!(daemon.invites.approve(&invite.inv, &claim_id, &daemon.devices, now_ms()).is_err());
        assert!(daemon.devices.get(&key.public().to_string()).is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_phones_code_matches_the_claim() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let mut phone = PairPhone::connect(key.clone(), socket(&server), &invite).await.unwrap();
        assert_eq!(phone.host_name, "Test Mac");
        let proof = phone.proof(&invite);
        phone.claim_with(&invite, &proof).await.unwrap();
        let claim = daemon.invites.wait(&invite.inv).await.unwrap();
        assert_eq!(claim.code, phone.code(&invite));
        assert_eq!(claim.phone_id, key.public().to_string());
        assert_eq!(claim.label, "Tyler's iPhone");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_command_on_the_pairing_stream_is_not_run() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let mut phone = PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await.unwrap();
        phone.send(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await;
        let refused = phone.reply().await.err().unwrap();
        assert_eq!(refused.0, close::BYE, "{refused:?}");
        assert!(!refused.1.contains("host-1"));
        assert!(daemon.invites.secret(&invite.inv, now_ms()).is_ok(), "nothing claimed");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deny_tells_the_phone_and_adds_nothing() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let key = SecretKey::generate();
        let denier = {
            let (daemon, inv) = (Arc::clone(&daemon), invite.inv);
            tokio::spawn(async move {
                tokio::time::timeout(Duration::from_secs(10), daemon.invites.wait(&inv)).await.unwrap().unwrap();
                daemon.invites.deny(&inv).unwrap();
            })
        };
        let refused = pair_dial(key.clone(), socket(&server), &invite).await.err().unwrap();
        denier.await.unwrap();
        assert_eq!(refused.0, close::PAIR_DENIED, "{refused:?}");
        assert_eq!(refused.1, PairError::Cancelled.to_string(), "the err line came first");
        assert!(daemon.devices.get(&key.public().to_string()).is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_fifth_pairing_connection_is_closed() {
        let data = crate::devices::tests::folder();
        let (daemon, server) = daemon(&data.0).await;
        let invite = invite_for(&daemon, server.id());
        let mut open = Vec::new();
        for _ in 0..4 {
            open.push(PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await.unwrap());
        }
        let fifth = PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await.err().unwrap();
        assert_eq!(fifth, (close::BYE, "too many pairing connections".to_string()));
        // A place frees up when one goes.
        let gone = open.pop().unwrap();
        gone.connection.close(0u32.into(), b"gone");
        let _ = closed_with(&gone.connection).await;
        let mut again = None;
        for _ in 0..50 {
            if let Ok(phone) = PairPhone::connect(SecretKey::generate(), socket(&server), &invite).await {
                again = Some(phone);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(again.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_iroh_device_cannot_spawn_after_the_epoch_changes() {
        let data = crate::devices::tests::folder();
        crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        let (daemon, server) = daemon_with_policy(&data.0, true).await;
        let key = SecretKey::generate();
        daemon.devices.add(&key.public().to_string(), "Phone", false).unwrap();
        let mut phone = Phone::dial(key, &server).await;
        assert!(phone.call(json!({"id":0,"cmd":"hello","args":{"protocol":1}})).await.unwrap().get("ok").is_some());
        crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        let reply = phone.call(json!({"id":1,"cmd":"pty_spawn","args":{"id":"stale-phone","cols":80,"rows":24}})).await;
        daemon.host.shutdown();
        assert!(!reply.as_ref().is_some_and(|reply| reply.get("ok").is_some()), "old authenticated connection spawned a terminal: {reply:?}");
        assert!(daemon.host.pty_list(None).iter().all(|pty| pty.id != "stale-phone"));
        assert_eq!(phone.closed_with().await, Some(close::REVOKED.into()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pre_epoch_device_refused_on_trusted_host() {
        // Task 10: epoch check. A device paired before trust (no epoch) must be refused.
        let data = crate::devices::tests::folder();
        // Pre-trust: create daemon first, add old device, then trust host
        let (daemon, server) = daemon_with_policy(&data.0, true).await;
        let pre_key = SecretKey::generate();
        let pre_id = pre_key.public().to_string();
        daemon.devices.add(&pre_id, "OldPhone", false).unwrap();
        let pre_dev = daemon.devices.get(&pre_id).unwrap();
        assert!(pre_dev.confined_epoch.is_none(), "before trust, device has no epoch");
        // Now trust host
        let epoch = crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        assert!(crate::trust_host::is_trusted(&data.0));
        assert_eq!(crate::trust_host::epoch(&data.0).unwrap(), epoch);
        // Old device still in memory without epoch, should be refused
        let pre_phone = bind(pre_key, None, 0).await.unwrap();
        let pre_conn = pre_phone.connect(local_addr(&server), super::ALPN).await.unwrap();
        let closed = super::pair_phone::closed_with(&pre_conn).await;
        assert_eq!(closed.0, close::NOT_PAIRED, "pre-epoch device should be refused: {closed:?}");
        assert!(closed.1.contains("paired before trust"), "{closed:?}");

        // Device with current epoch should succeed (added after trust)
        let cur_key = SecretKey::generate();
        let cur_id = cur_key.public().to_string();
        daemon.devices.add(&cur_id, "NewPhone", false).unwrap();
        let cur_dev = daemon.devices.get(&cur_id).unwrap();
        assert_eq!(cur_dev.confined_epoch.as_deref(), Some(epoch.as_str()));
        let mut cur_phone = Phone::dial(cur_key, &server).await;
        let hello = cur_phone.call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } })).await.unwrap();
        assert_eq!(hello["ok"]["host_id"], "host-1");
    }

    /// Online, then Turn off: closing the endpoint must release its UDP
    /// socket, or turning back on hits "UDP port is in use".
    #[tokio::test(flavor = "multi_thread")]
    async fn turning_off_while_online_releases_the_udp_port() {
        let (_map, relay, _server) = iroh::test_utils::run_relay_server_with(false).await.unwrap();
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(RelayMap::from(relay.clone())))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap();
        let port = endpoint.bound_sockets().iter().find(|a| a.is_ipv4()).expect("an IPv4 socket").port();
        tokio::time::timeout(Duration::from_secs(20), endpoint.online()).await.expect("the relay must connect");
        endpoint.close().await;
        drop(endpoint);
        let freed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(freed.is_ok(), "UDP port {port} must be free after Turn off");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn linux_policy_machine_requires_matching_epoch_and_confinement() {
        // Real Linux-policy check (daemon_with_policy(..., true)) verifying:
        // 1. Missing host epoch refuses machine connection.
        // 2. Missing MachineLink.confined_epoch refuses machine connection.
        // 3. Matching nonempty epoch + successful confinement admits and completes sync.
        // 4. Rotating the trust epoch revokes the live machine connection and blocks save.
        // 5. Failed confinement refuses machine connection.
        let data = crate::devices::tests::folder();
        std::fs::write(data.0.join("host-id"), "host-1").unwrap();
        let (daemon, server) = daemon_with_policy(&data.0, true).await;
        let alfred_dir = data.0.join("alfred");
        std::fs::create_dir_all(&alfred_dir).unwrap();
        let alfred = daemon
            .host
            .personal_create(
                serde_json::from_value(json!({
                    "name": "Alfred",
                    "style": "Direct",
                    "folder": alfred_dir,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": "Alfred",
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": "full",
                    }
                }))
                .unwrap(),
            )
            .unwrap();

        // Pre-trust link: host has NO trust epoch yet, so link.confined_epoch is None.
        let pre_key = SecretKey::generate();
        let pre_id = pre_key.public().to_string();
        daemon
            .host
            .personal_machine_link_with(
                &alfred.id,
                "pc-pre",
                "PrePC",
                r"C:\Users\Tyler\repo",
                Some("link-pre"),
                Some(&pre_id),
                Some("windows"),
            )
            .unwrap();

        // (1) Missing host epoch -> refused!
        let c1 = bind(pre_key.clone(), None, 0).await.unwrap();
        let conn1 = c1.connect(local_addr(&server), super::ALPN).await.unwrap();
        let closed1 = super::pair_phone::closed_with(&conn1).await;
        assert_eq!(closed1.0, close::NOT_PAIRED, "missing host epoch must refuse: {closed1:?}");

        // Establish Linux trust epoch on the host; pre-trust link still has confined_epoch == None!
        let epoch1 = crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        assert!(!epoch1.is_empty());

        // (2) Host has epoch, but MachineLink.confined_epoch is None -> refused!
        let c2 = bind(pre_key, None, 0).await.unwrap();
        let conn2 = c2.connect(local_addr(&server), super::ALPN).await.unwrap();
        let closed2 = super::pair_phone::closed_with(&conn2).await;
        assert_eq!(closed2.0, close::NOT_PAIRED, "missing link epoch must refuse: {closed2:?}");

        // (3) New link created AFTER trust gets confined_epoch == Some(epoch1) -> admitted!
        let cur_key = SecretKey::generate();
        let cur_id = cur_key.public().to_string();
        daemon
            .host
            .personal_machine_link_with(
                &alfred.id,
                "pc-cur",
                "CurPC",
                r"C:\Users\Tyler\repo",
                Some("link-cur"),
                Some(&cur_id),
                Some("windows"),
            )
            .unwrap();
        let link = daemon.host.lookup_machine_link("link-cur", &cur_id).unwrap().unwrap();
        assert_eq!(link.confined_epoch.as_deref(), Some(epoch1.as_str()));

        let mut machine = Phone::dial(cur_key.clone(), &server).await;
        let hello = machine
            .call(json!({ "id": 0, "cmd": "hello", "args": { "protocol": 1 } }))
            .await
            .unwrap();
        assert!(hello.get("ok").is_some(), "{hello}");
        let sync = machine
            .call(json!({ "id": 1, "cmd": "personal_machine_sync", "args": { "reports": [] } }))
            .await
            .unwrap();
        assert!(sync.get("ok").is_some(), "{sync}");

        // (4) Rotate trust epoch while connected -> next sync refused & connection closed REVOKED!
        let epoch2 = crate::trust_host::run_no_reboot(&data.0, true).unwrap();
        assert_ne!(epoch2, epoch1);
        let after_rotate = machine
            .call(json!({ "id": 2, "cmd": "personal_machine_sync", "args": { "reports": [] } }))
            .await;
        assert!(
            !after_rotate.as_ref().is_some_and(|r| r.get("ok").is_some()),
            "rotated epoch must never save sync: {after_rotate:?}"
        );
        assert_eq!(machine.closed_with().await, Some(close::REVOKED.into()));

        // (5) Failed confinement refuses machine connection even with a matching epoch!
        let data2 = crate::devices::tests::folder();
        std::fs::write(data2.0.join("host-id"), "host-2").unwrap();
        let _epoch_fail = crate::trust_host::run_no_reboot(&data2.0, true).unwrap();
        let host2 = apex_host::test_support::isolated_host_assuming_verified_ui(
            HostPaths { data: data2.0.clone(), downloads: None },
            tokio::runtime::Handle::current(),
        );
        let daemon2 = Arc::new(Daemon {
            voice: crate::voice::VoiceServer::new(&data2.0),
            host: host2,
            host_id: "host-2".into(),
            boot_id: "boot-2".into(),
            token: None,
            devices: Arc::new(Devices::open(&data2.0)),
            gateway_keys: Arc::new(crate::gateway_keys::GatewayKeys::load(&data2.0).unwrap()),
            gateway: Default::default(),
            data: data2.0.clone(),
            linux_device_policy: Some(true),
            confinement: Default::default(),
            invites: Default::default(),
            remote: Default::default(),
        });
        daemon2.confinement.set(Err("confinement probe failed".into())).unwrap();
        let server2 = bind(key(&data2.0).unwrap(), None, 0).await.unwrap();
        tokio::spawn(accept(Arc::clone(&daemon2), server2.clone()));

        let a2_dir = data2.0.join("alfred");
        std::fs::create_dir_all(&a2_dir).unwrap();
        let a2 = daemon2
            .host
            .personal_create(
                serde_json::from_value(json!({
                    "name": "Alfred",
                    "style": "Direct",
                    "folder": a2_dir,
                    "workspaceVersion": 4,
                    "profile": {
                        "id": "alfred",
                        "display_name": "Alfred",
                        "backend": { "kind": "open_ai_compatible", "base_url": "http://127.0.0.1:1/v1", "model": "text" },
                        "access": "full",
                    }
                }))
                .unwrap(),
            )
            .unwrap();
        let key2 = SecretKey::generate();
        daemon2
            .host
            .personal_machine_link_with(
                &a2.id,
                "pc-2",
                "PC2",
                r"C:\Users\Tyler\repo",
                Some("link-2"),
                Some(&key2.public().to_string()),
                Some("windows"),
            )
            .unwrap();
        let c_fail = bind(key2, None, 0).await.unwrap();
        let conn_fail = c_fail.connect(local_addr(&server2), super::ALPN).await.unwrap();
        let closed_fail = super::pair_phone::closed_with(&conn_fail).await;
        assert_eq!(closed_fail.0, close::NOT_PAIRED, "failed confinement must refuse: {closed_fail:?}");
    }

    /// Multi-relay interoperability: a client whose home relay is Relay A
    /// (e.g. connect.apexdeck.ai) reaches a relay-only host on Relay B (e.g.
    /// apex-terminal.xyz or a custom self-hosted relay), both when dialing B
    /// directly and when racing [A, B] for a pre-v1.2.0 saved machine.
    #[tokio::test(flavor = "multi_thread")]
    async fn client_on_relay_a_reaches_relay_only_host_on_relay_b() {
        let (_map_a, relay_a, _srv_a) = iroh::test_utils::run_relay_server_with(false).await.unwrap();
        let (_map_b, relay_b, _srv_b) = iroh::test_utils::run_relay_server_with(false).await.unwrap();

        let host = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(RelayMap::from(relay_b.clone())))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .clear_ip_transports()
            .bind()
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), host.online()).await.expect("host relay B online");

        let client = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Custom(RelayMap::from(relay_a.clone())))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind()
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), client.online()).await.expect("client relay A online");

        let accept_task = tokio::spawn({
            let host = host.clone();
            async move {
                for _ in 0..2 {
                    let incoming = host.accept().await.unwrap();
                    let conn = incoming.await.unwrap();
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let msg = recv.read_to_end(64).await.unwrap();
                    send.write_all(&msg).await.unwrap();
                    send.finish().unwrap();
                    let _ = send.stopped().await;
                    conn.close(0u32.into(), b"done");
                }
            }
        });

        // 1. Direct target on Relay B (new/custom relay host).
        let addr_b = EndpointAddr::new(host.id()).with_relay_url(relay_b.clone());
        let conn1 = tokio::time::timeout(Duration::from_secs(15), client.connect(addr_b, ALPN)).await.unwrap().unwrap();
        let (mut send1, mut recv1) = conn1.open_bi().await.unwrap();
        send1.write_all(b"ping-b").await.unwrap();
        send1.finish().unwrap();
        assert_eq!(recv1.read_to_end(64).await.unwrap(), b"ping-b");
        assert!(conn1.paths().iter().any(|p| p.is_selected() && p.is_relay()));
        conn1.close(0u32.into(), b"bye");

        // 2. Racing [Relay A, Relay B] (legacy saved machine with no stored relay).
        let addr_ab = EndpointAddr::new(host.id()).with_relay_url(relay_a.clone()).with_relay_url(relay_b.clone());
        let conn2 = tokio::time::timeout(Duration::from_secs(15), client.connect(addr_ab, ALPN)).await.unwrap().unwrap();
        let (mut send2, mut recv2) = conn2.open_bi().await.unwrap();
        send2.write_all(b"ping-ab").await.unwrap();
        send2.finish().unwrap();
        assert_eq!(recv2.read_to_end(64).await.unwrap(), b"ping-ab");
        assert!(conn2.paths().iter().any(|p| p.is_selected() && p.is_relay()));
        conn2.close(0u32.into(), b"bye");

        tokio::time::timeout(Duration::from_secs(10), accept_task).await.unwrap().unwrap();
        client.close().await;
        host.close().await;
    }
}
