use apex_host::{
    owner_transfer::{DevicePeer, Identity, Pairing, Role, Route},
    Host,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use iroh::{PublicKey, SecretKey, Signature};
use std::{path::Path, sync::Arc};

struct Peer {
    local: SecretKey,
    peer: PublicKey,
    devices: Arc<crate::devices::Devices>,
}

impl Identity for Peer {
    fn commit(
        &self,
        peer: Option<&DevicePeer>,
        save: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        match peer {
            Some(peer) => self.devices.commit_move(&peer.id, peer.revision, save),
            None => save(),
        }
    }
    fn sign(&self, bytes: &[u8]) -> String {
        STANDARD.encode(self.local.sign(bytes).to_bytes())
    }
    fn verify_peer(&self, bytes: &[u8], signature: &str) -> bool {
        let Ok(raw) = STANDARD.decode(signature) else {
            return false;
        };
        let Ok(signature) = Signature::try_from(raw.as_slice()) else {
            return false;
        };
        self.peer.verify(bytes, &signature).is_ok()
    }
    fn attempt(&self) -> Result<String, String> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| "Could not create a new transfer ID.")?;
        Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
    }
}

#[cfg(any(target_os = "macos", windows))]
fn managed_route() -> Result<Option<Vec<u8>>, ()> {
    #[cfg(target_os = "macos")]
    let root = Path::new(apex_provenance::ROOT);
    #[cfg(windows)]
    let root = apex_provenance::windows::root().map_err(|_| ())?;
    read_policy(&root.join("alfred-transfer.json"))
}

#[cfg(any(target_os = "macos", windows))]
fn read_policy(path: &Path) -> Result<Option<Vec<u8>>, ()> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => apex_provenance::io::root_file_limit(path, 16 * 1024)
            .map(Some)
            .map_err(|_| ()),
        _ => Err(()),
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn managed_route() -> Result<Option<Vec<u8>>, ()> {
    Ok(None)
}

fn environment_allowed() -> bool {
    #[cfg(feature = "test-support")]
    if crate::test_support::assumed() {
        return true;
    }
    #[cfg(all(debug_assertions, feature = "dev-hmr"))]
    if crate::dev_hmr::enabled() {
        return true;
    }
    cfg!(target_os = "linux")
}

fn route_config(
    allow_environment: bool,
    policy: Result<Option<Vec<u8>>, ()>,
    environment: Option<std::ffi::OsString>,
) -> Result<Option<Route>, ()> {
    let bytes = match (policy?, environment) {
        (None, None) => return Ok(None),
        (Some(_), Some(_)) => return Err(()),
        (Some(bytes), None) => bytes,
        (None, Some(raw)) if allow_environment => raw.into_string().map_err(|_| ())?.into_bytes(),
        (None, Some(_)) => return Err(()),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|_| ())
}

pub(crate) fn configure(
    host: &Host,
    data: &Path,
    host_id: &str,
    devices: Arc<crate::devices::Devices>,
) {
    let configured = route_config(
        environment_allowed(),
        managed_route(),
        std::env::var_os("APEX_ALFRED_TRANSFER_ROUTE"),
    );
    if configured
        .and_then(|route| match route {
            None => {
                enable_pairs(host, data, devices)?;
                #[cfg(target_os = "linux")]
                if recover_owner(host).is_err() {
                    tracing::warn!("Agent owner recovery refused. Check the administrator grant and current pairing.");
                }
                Ok(())
            },
            Some(route) => enable(host, data, host_id, route, devices),
        })
        .is_err()
    {
        tracing::warn!(
            "Alfred moves disabled. Check the single administrator setting and both paired identities."
        );
    }
}

pub(crate) fn enable_pairs(
    host: &Host,
    data: &Path,
    devices: Arc<crate::devices::Devices>,
) -> Result<(), ()> {
    host.enable_agent_locations(
        Arc::new(DesktopPairs {
            data: data.into(),
            devices,
        }),
        crate::protocol::DEVICE_MAX_FRAME - 64 * 1024,
    )
    .map_err(|_| ())
}

fn enable(
    host: &Host,
    data: &Path,
    host_id: &str,
    route: Route,
    devices: Arc<crate::devices::Devices>,
) -> Result<(), ()> {
    if !data.join(crate::remote::KEY_FILE).is_file() {
        return Err(());
    }
    let local = crate::remote::key(data).map_err(|_| ())?;
    let (role, id, peer) = if route.source_host_id == host_id
        && cfg!(any(target_os = "macos", target_os = "windows"))
    {
        (
            Role::Source,
            &route.source_endpoint_id,
            &route.destination_endpoint_id,
        )
    } else if route.destination_host_id == host_id && cfg!(target_os = "linux") {
        (
            Role::Destination,
            &route.destination_endpoint_id,
            &route.source_endpoint_id,
        )
    } else {
        return Err(());
    };
    let identity = verified_peer(local, &route, id, peer, devices)?;
    host.enable_owner_transfer(
        role,
        route,
        Arc::new(identity),
        crate::protocol::DEVICE_MAX_FRAME - 64 * 1024,
    )
    .map_err(|_| ())
}

fn verified_peer(
    local: SecretKey,
    route: &Route,
    id: &str,
    peer: &str,
    devices: Arc<crate::devices::Devices>,
) -> Result<Peer, ()> {
    let endpoint = peer.parse::<PublicKey>().map_err(|_| ())?;
    let client = route
        .client_endpoint_id
        .parse::<PublicKey>()
        .map_err(|_| ())?;
    if local.public().to_string() != id
        || endpoint.to_string() != peer
        || client.to_string() != route.client_endpoint_id
        || endpoint == local.public()
        || client == local.public()
        || client == endpoint
    {
        return Err(());
    }
    Ok(Peer {
        local,
        peer: endpoint,
        devices,
    })
}

struct DesktopPairs {
    data: std::path::PathBuf,
    devices: Arc<crate::devices::Devices>,
}

struct PairedIdentity {
    signer: Peer,
}

const MOVE: &[u8] = b"apex-deck/paired-agent-move/v2\0";

impl Identity for PairedIdentity {
    fn sign(&self, bytes: &[u8]) -> String {
        self.signer.sign(&[MOVE, bytes].concat())
    }
    fn verify_peer(&self, bytes: &[u8], signature: &str) -> bool {
        self.signer.verify_peer(&[MOVE, bytes].concat(), signature)
    }
    fn attempt(&self) -> Result<String, String> {
        self.signer.attempt()
    }
    fn commit(
        &self,
        peer: Option<&DevicePeer>,
        save: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.signer.commit(peer, save)
    }
}

const CHANGED: &str = "The paired computer changed. Reconnect and review the move again.";

#[cfg(target_os = "linux")]
fn recover_owner(host: &Host) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let path = Path::new("/etc/apex-deck/agent-owner.json");
    if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    host.recover_agent_owner(|| {
        let file = path.symlink_metadata().map_err(|_| CHANGED)?;
        if !file.is_file() || file.nlink() != 1 {
            return Err(CHANGED.into());
        }
        let bytes = apex_provenance::io::root_file_limit(path, 4096)?;
        serde_json::from_slice(&bytes).map_err(|_| CHANGED.into())
    })
}

impl Pairing for DesktopPairs {
    #[cfg(target_os = "linux")]
    fn recovery_uid(&self) -> Option<u32> {
        // SAFETY: geteuid reads the daemon process identity, with no arguments.
        Some(unsafe { libc::geteuid() })
    }

    fn commit_creation(
        &self,
        peer: &DevicePeer,
        save: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        self.devices.commit_move(&peer.id, peer.revision, save)
    }

    fn endpoint(&self, client: Option<&DevicePeer>) -> Result<String, String> {
        if let Some(peer) = client {
            self.devices
                .commit_move(&peer.id, peer.revision, &mut || Ok(()))?;
            if !self.data.join(crate::remote::KEY_FILE).is_file() {
                return Err(CHANGED.into());
            }
        }
        // Local setup can create its signing identity without opening a listener.
        Ok(crate::remote::key(&self.data)?.public().to_string())
    }

    fn identity(&self, route: &Route, role: Role) -> Result<Arc<dyn Identity>, String> {
        if !self.data.join(crate::remote::KEY_FILE).is_file() {
            return Err(CHANGED.into());
        }
        let local = crate::remote::key(&self.data)?;
        let (id, peer) = match role {
            Role::Source => (&route.source_endpoint_id, &route.destination_endpoint_id),
            Role::Destination => (&route.destination_endpoint_id, &route.source_endpoint_id),
        };
        let signer =
            verified_peer(local, route, id, peer, self.devices.clone()).map_err(|_| CHANGED)?;
        Ok(Arc::new(PairedIdentity { signer }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_valid_operator_setting_can_offer_a_route() {
        let json = serde_json::json!({
            "sourceHostId": "source", "destinationHostId": "target",
            "sourceEndpointId": "source-key", "destinationEndpointId": "destination-key",
            "sourceAssistantId": "first", "profileAssistantId": "second",
            "clientEndpointId": "desktop"
        })
        .to_string();
        let managed = || Ok(Some(json.as_bytes().to_vec()));
        let environment = || Some(json.clone().into());
        assert!(route_config(false, Ok(None), None).unwrap().is_none());
        assert!(
            route_config(false, managed(), None).unwrap()
                == route_config(true, Ok(None), environment()).unwrap()
        );
        assert!(route_config(false, Ok(None), environment()).is_err());
        assert!(route_config(true, Err(()), environment()).is_err());
        assert!(route_config(true, managed(), environment()).is_err());
        assert!(route_config(false, Ok(Some(b"{}".to_vec())), None).is_err());
        assert!(route_config(true, Ok(None), Some("{".into())).is_err());
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn user_writable_settings_do_not_enable_installed_desktop_moves() {
        let dir =
            std::env::temp_dir().join(format!("apex-transfer-{}", SecretKey::generate().public()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("alfred-transfer.json");
        assert!(read_policy(&path).unwrap().is_none());
        std::fs::write(&path, b"{}").unwrap();
        assert!(read_policy(&path).is_err());
        assert!(read_policy(&dir).is_err());
        #[cfg(unix)]
        {
            let alias = dir.join("linked");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            assert!(read_policy(&alias).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn receipt_is_bound_to_the_existing_endpoint_and_identical_bytes() {
        let devices = Arc::new(crate::devices::Devices::open(
            &std::env::temp_dir().join(SecretKey::generate().public().to_string()),
        ));
        let first = SecretKey::generate();
        let second = SecretKey::generate();
        let wrong = SecretKey::generate();
        let source = Peer {
            local: first.clone(),
            peer: second.public(),
            devices: devices.clone(),
        };
        let destination = Peer {
            local: second.clone(),
            peer: first.public(),
            devices: devices.clone(),
        };
        let other = Peer {
            local: second,
            peer: wrong.public(),
            devices,
        };
        let body = b"apex-deck/alfred-owner-transfer/v1\0synthetic frozen receipt";
        let proof = source.sign(body);
        assert!(destination.verify_peer(body, &proof));
        assert!(!destination.verify_peer(b"synthetic frozen receipt", &proof));
        assert!(!other.verify_peer(body, &proof));
        assert!(!source.verify_peer(body, &proof));
        assert!(!destination.verify_peer(body, "invalid"));
        assert_ne!(source.attempt().unwrap(), source.attempt().unwrap());
    }
}
