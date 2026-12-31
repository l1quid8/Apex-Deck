//! One exchange on a private, already authenticated SSH exec channel. There
//! is no generic stdio method or connection registry entry for this protocol.
//! The owner must supply its *local* SSH host key fingerprint and native
//! enrollment pins, and hold exclusive ownership of the server device store.
//!
//! Citadel does not expose the SSH session ID on its exec API. Instead both
//! ends contribute fresh randomness on the same encrypted, non-reconnecting
//! stream. This binds the application exchange, it cannot authenticate a
//! stream by itself. None of the pins come from these frames.
use super::*;
use serde::de::DeserializeOwned;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    time::timeout,
};

const IO: Duration = Duration::from_secs(10);
const LABEL: &[u8] = b"apex-deck/alfred-home-ssh/1\0";
const CLOSED: &str = "Alfred server sign-in interrupted";
const INVALID: &str = "Invalid Alfred server sign-in frame";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Greeting {
    server: Key,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Adopt,
    Recover,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    client: Key,
    operation: Operation,
}

fn binding(server: Key, client: Key, ssh: Key, home: Key) -> Result<Key, String> {
    if [server, client, ssh, home].contains(&[0; 32]) || server == client || ssh == home {
        return Err(INVALID.into());
    }
    Ok(Sha256::new()
        .chain_update(LABEL)
        .chain_update(server)
        .chain_update(client)
        .chain_update(ssh)
        .chain_update(home)
        .finalize()
        .into())
}

async fn receive<T: DeserializeOwned>(
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    wait: Duration,
) -> Result<T, String> {
    let mut bytes = Vec::new();
    timeout(
        wait,
        reader
            .take((LIMIT + 1) as u64)
            .read_until(b'\n', &mut bytes),
    )
    .await
    .map_err(|_| CLOSED)?
    .map_err(|_| CLOSED)?;
    // LinesCodec would accept a final unterminated approval on disconnect.
    if bytes.len() > LIMIT || bytes.last() != Some(&b'\n') {
        return Err(INVALID.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
}

async fn send(
    writer: &mut (impl AsyncWrite + Unpin),
    value: &impl Serialize,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
    bytes.push(b'\n');
    if bytes.len() > LIMIT {
        return Err(INVALID.into());
    }
    timeout(IO, async {
        writer.write_all(&bytes).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| CLOSED)?
    .map_err(|_| CLOSED.into())
}

#[cfg(unix)]
pub(crate) mod registration;

// Only the registration builds this from an authenticated exec. A stream
// cannot select a different registry, key, phone or installation.
struct Exec<'a> {
    devices: &'a Devices,
    endpoint: &'a SecretKey,
    roots: Roots,
    pinned_ssh: Key,
    local_ssh: Key,
    #[cfg(unix)]
    lease: registration::Lease<'a>,
}

impl Exec<'_> {
    async fn commit(
        &self,
        action: impl FnOnce() -> Result<Signed, String>,
    ) -> Result<Signed, String> {
        #[cfg(unix)]
        return self.lease.commit(action).await;
        #[cfg(not(unix))]
        action()
    }

    async fn serve(
        self,
        input: impl AsyncRead + Unpin,
        mut output: impl AsyncWrite + Unpin,
    ) -> Result<(), String> {
        let Self {
            devices,
            endpoint,
            roots,
            pinned_ssh,
            local_ssh,
            ..
        } = self;
        if pinned_ssh != local_ssh
            || local_ssh == [0; 32]
            || [roots.home, roots.phone, roots.phone_endpoint].contains(&local_ssh)
        {
            return Err("Unexpected SSH host identity".into());
        }
        roots.validate()?;
        let mut input = BufReader::new(input);
        let mut server = [0; 32];
        getrandom::fill(&mut server).map_err(|_| CLOSED)?;
        send(&mut output, &Greeting { server }).await?;
        let request: Request = receive(&mut input, IO).await?;
        let channel = binding(server, request.client, local_ssh, roots.home)?;
        let login = Login::checked(pinned_ssh, local_ssh, channel)?;
        let result = match request.operation {
            Operation::Adopt => {
                // Do not show a new prompt when the answer is already on
                // disk. finish repeats this check under the revision lock.
                with_pairing(devices, endpoint, roots, |data, _, _| {
                    if read(&data.join(FILE))?.is_some() {
                        return Err("Recover the original Alfred home decision".into());
                    }
                    Ok(())
                })?;
                let pending = login.begin(devices, endpoint, roots)?;
                send(&mut output, &pending.challenge().proof).await?;
                let approval = receive(&mut input, Duration::from_millis(TTL)).await?;
                self.commit(|| pending.finish(approval)).await?
            }
            Operation::Recover => {
                self.commit(|| recover(devices, endpoint, roots, pinned_ssh))
                    .await?
            }
        };
        // The original receipt stays immutable. A fresh wrapper also proves
        // this result was rechecked against the live pairing on this login.
        let answer = server_signature(
            endpoint,
            &json!({
                "domain": DOMAIN, "kind": "alfred.home.result.v1",
                "session": Sha256::digest(channel).as_slice(), "receipt": result
            }),
        )?;
        send(&mut output, &answer).await
    }
}

#[cfg(test)]
mod tests;
