//! Attach one private, authenticated SSH exec to the running server. The
//! provisioner selects the installation and pins before accepting a login.
//! No CLI, regular socket, environment variable or Deck request can register
//! an exec. Only the isolated SSH adapter currently calls this module.
use super::*;
use crate::protocol::Daemon;
use apex_host::lock::DataLock;
use iroh::Endpoint;

#[derive(Clone, Copy)]
pub(crate) enum Installation {
    System,
    User,
}

impl Installation {
    pub(super) fn command(self) -> &'static str {
        match (apex_provenance::channel::NIGHTLY, self) {
            (false, Self::System) => "exec /usr/local/bin/apex-daemon alfred-home-ssh-v1",
            (false, Self::User) => r#"exec "$HOME/.local/bin/apex-daemon" alfred-home-ssh-v1"#,
            (true, Self::System) => "exec /usr/local/bin/apex-daemon-nightly alfred-home-ssh-v1",
            (true, Self::User) => {
                r#"exec "$HOME/.local/bin/apex-daemon-nightly" alfred-home-ssh-v1"#
            }
        }
    }
}

/// Trusted local inputs. Neither this nor AuthenticatedExec is deserializable.
pub(crate) struct Registration<'a> {
    pub(crate) daemon: &'a Daemon,
    pub(crate) owner: &'a DataLock,
    pub(crate) account: &'a str,
    pub(crate) installation: Installation,
    pub(crate) roots: Roots,
    pub(crate) pinned_ssh: Key,
}

/// The SSH subsystem supplies the authenticated principal and the SSH
/// public key blob negotiated on this specific channel, outside its data.
pub(crate) struct AuthenticatedExec<'a> {
    pub(crate) principal: &'a str,
    pub(crate) host_key: &'a [u8],
    pub(crate) command: &'a str,
}

pub(super) enum Lease<'a> {
    Running {
        daemon: &'a Daemon,
        owner: &'a DataLock,
        endpoint: &'a Endpoint,
    },
    #[cfg(test)]
    Fixture,
}

impl Lease<'_> {
    // Hold the controller lock only through the synchronous registry and
    // disk transaction. Switching remote access off cancels a pending exec.
    pub(super) async fn commit(
        &self,
        action: impl FnOnce() -> Result<Signed, String>,
    ) -> Result<Signed, String> {
        match self {
            Self::Running {
                daemon,
                owner,
                endpoint,
            } => daemon
                .remote
                .with_running(|current| {
                    if current.id() != endpoint.id()
                        || current.is_closed()
                        || endpoint.is_closed()
                        || !owner.covers(&daemon.data)
                    {
                        return Err(CLOSED.into());
                    }
                    action()
                })
                .await
                .ok_or(CLOSED)?,
            #[cfg(test)]
            Self::Fixture => action(),
        }
    }
}

impl Registration<'_> {
    pub(crate) async fn serve(
        &self,
        ssh: AuthenticatedExec<'_>,
        input: impl AsyncRead + Unpin,
        output: impl AsyncWrite + Unpin,
    ) -> Result<(), String> {
        let daemon = self.daemon;
        if self.account.trim().is_empty()
            || self.account != ssh.principal
            || self.installation.command() != ssh.command
            || !(1..=LIMIT).contains(&ssh.host_key.len())
            || !self.owner.covers(&daemon.data)
            || !daemon.uses_linux_device_policy()
        {
            return Err("Unexpected Alfred home sign-in".into());
        }
        let local_ssh: Key = Sha256::digest(ssh.host_key).into();
        if local_ssh != self.pinned_ssh {
            return Err("The SSH server has changed".into());
        }
        let devices = &daemon.devices;
        let _slot = devices
            .home_sign_in
            .try_lock()
            .map_err(|_| "Another Alfred sign-in is open")?;
        let mut revoked = devices.subscribe();
        daemon.require_confinement().await?;
        let endpoint = daemon
            .remote
            .with_running(Clone::clone)
            .await
            .ok_or(CLOSED)?;
        let roots = self.roots;
        with_pairing(devices, endpoint.secret_key(), roots, |data, _, _| {
            if data != daemon.data || endpoint.is_closed() {
                return Err(CLOSED.into());
            }
            Ok(())
        })?;
        let exec = Exec {
            devices,
            endpoint: endpoint.secret_key(),
            roots,
            pinned_ssh: self.pinned_ssh,
            local_ssh,
            lease: Lease::Running {
                daemon,
                owner: self.owner,
                endpoint: &endpoint,
            },
        };
        let phone = roots
            .phone_endpoint
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect::<String>();
        let removed = async {
            while let Ok(id) = revoked.recv().await {
                if id == phone {
                    break;
                }
            }
            // A lagged subscriber can also have missed this removal.
        };
        tokio::select! {
            biased;
            _ = endpoint.closed() => Err(CLOSED.into()),
            _ = removed => Err(CLOSED.into()),
            result = exec.serve(input, output) => result,
        }
    }
}
