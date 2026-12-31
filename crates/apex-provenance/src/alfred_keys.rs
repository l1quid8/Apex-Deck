//! Private key storage for the installed broker. Callers pass only a trusted
//! service root (Windows: the current kernel SID's private subdirectory).
//! No operation opens a file under the user's data directory.
use apex_provenance::{alfred_membership::installed::KeyStore, journal_head, DOMAIN};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) struct Files {
    service: PathBuf,
    link: PathBuf,
}

impl Files {
    pub(super) fn new(root: &Path, uid: u32, folder: &str) -> Result<Self, String> {
        let scope = serde_json::to_vec(&(DOMAIN, "alfred.keys.v1", uid, folder))
            .map_err(|e| e.to_string())?;
        let hash = Sha256::digest(scope);
        Ok(Self {
            service: root.join(format!("alfred-service-{hash:x}")),
            link: root.join(format!("alfred-link-{hash:x}")),
        })
    }

    fn open(path: &Path, create: bool) -> Result<Ed25519KeyPair, String> {
        if !journal_head::present(path)? {
            if !create {
                return Err("Missing established Alfred key".into());
            }
            let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| "Cannot create Alfred key")?;
            write(path, key.as_ref())?;
        }
        #[cfg(unix)]
        let bytes = {
            use std::os::unix::fs::MetadataExt;
            let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
            if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.nlink() != 1 {
                return Err("Expected a private Alfred key".into());
            }
            #[cfg(not(test))]
            let bytes = apex_provenance::io::root_file_limit(path, 4096)?;
            #[cfg(test)]
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            bytes
        };
        #[cfg(windows)]
        let bytes = {
            use apex_provenance::windows as win;
            win::private_handle(&win::open_protected(path)?)?;
            win::root_file(path, 4096)?
        };
        Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| "Invalid Alfred key".into())
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    return super::atomic(path, bytes, 0o600);
    #[cfg(windows)]
    return apex_provenance::windows::atomic(path, bytes);
}

impl KeyStore for Files {
    fn service(&self, create: bool) -> Result<Ed25519KeyPair, String> {
        Self::open(&self.service, create)
    }

    fn link(&self, create: bool) -> Result<Ed25519KeyPair, String> {
        Self::open(&self.link, create)
    }

    fn discard_link(&self) -> Result<(), String> {
        // Atomically replace the private material with a tombstone. This also
        // clears an interrupted first write in the broker's pending file.
        write(&self.link, &[])
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use apex_provenance::alfred_membership::roster::signing_identity;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn alfred_keys_are_private_scoped_and_never_silently_replaced() {
        let dir = std::env::temp_dir().join(format!("apex-alfred-keys-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let files = Files::new(&dir, 501, "/machine").unwrap();
        let fingerprint = signing_identity(&files.service(true).unwrap());
        let link = signing_identity(&files.link(true).unwrap());
        assert_ne!(fingerprint, link);
        for (uid, folder) in [(502, "/machine"), (501, "/other")] {
            assert_ne!(
                fingerprint,
                signing_identity(
                    &Files::new(&dir, uid, folder)
                        .unwrap()
                        .service(true)
                        .unwrap()
                )
            );
        }
        let again = Files::new(&dir, 501, "/machine").unwrap();
        assert_eq!(
            fingerprint,
            signing_identity(&again.service(false).unwrap())
        );
        assert_eq!(link, signing_identity(&again.link(false).unwrap()));
        std::fs::set_permissions(&files.service, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(again.service(true).is_err());
        std::fs::remove_file(&files.service).unwrap();
        assert!(again.service(false).is_err());
        assert!(!files.service.exists());
        files.discard_link().unwrap();
        assert!(again.link(true).is_err());
        assert_eq!(std::fs::metadata(&files.link).unwrap().len(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
