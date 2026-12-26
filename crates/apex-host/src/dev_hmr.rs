//! Debug-only unprivileged Dev HMR host seam.
//!
//! Strictly limited to the dedicated unprivileged Dev-HMR directory
//! (Apex Deck Test Data/Dev-HMR in Application Support or LocalAppData). Never
//! compiled in release builds, never called by the shipped `apex-daemon`
//! binary, and never touches the root provenance broker or Stable/Nightly/Dev
//! data folders.

#[cfg(all(not(debug_assertions), feature = "dev-hmr"))]
compile_error!("apex-host feature `dev-hmr` is debug-only and must never be enabled in release builds.");

#[cfg(debug_assertions)]
mod inner {
    use crate::{Host, HostPaths};
    use std::{
        collections::BTreeSet,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, OnceLock},
    };

    static ROOTS: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();

    #[cfg(target_os = "macos")]
    fn real_home_dir() -> Result<PathBuf, String> {
        use std::ffi::CStr;
        use std::os::unix::ffi::OsStrExt;
        unsafe {
            let uid = libc::geteuid();
            let mut pwd = std::mem::zeroed::<libc::passwd>();
            let mut result: *mut libc::passwd = std::ptr::null_mut();
            let mut buf = vec![0u8; 4096];
            loop {
                let rc = libc::getpwuid_r(
                    uid,
                    &mut pwd,
                    buf.as_mut_ptr().cast::<libc::c_char>(),
                    buf.len(),
                    &mut result,
                );
                if rc == libc::ERANGE && buf.len() < 1024 * 1024 {
                    buf.resize(buf.len() * 2, 0);
                    continue;
                }
                if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
                    return Err("Could not resolve current user's home directory from passwd.".into());
                }
                let bytes = CStr::from_ptr(pwd.pw_dir).to_bytes();
                return Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)));
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn ensure_non_symlink_dev_hmr_dir() -> Result<PathBuf, String> {
        use std::os::unix::fs::PermissionsExt;
        let home = real_home_dir()?
            .canonicalize()
            .map_err(|e| format!("Could not resolve home directory: {e}"))?;
        let mut current = home;
        for (segment, create_if_missing, mode) in [
            ("Library", false, None),
            ("Application Support", false, None),
            ("Apex Deck Test Data", true, Some(0o755)),
            ("Dev-HMR", true, Some(0o700)),
        ] {
            current = current.join(segment);
            match std::fs::symlink_metadata(&current) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(format!(
                            "Dev-HMR path component {} must be a real directory, not a symlink.",
                            current.display()
                        ));
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && create_if_missing => {
                    std::fs::create_dir(&current)
                        .map_err(|e| format!("Could not create {}: {e}", current.display()))?;
                    if let Some(bits) = mode {
                        std::fs::set_permissions(&current, std::fs::Permissions::from_mode(bits))
                            .map_err(|e| format!("Could not set permissions on {}: {e}", current.display()))?;
                    }
                }
                Err(error) => {
                    return Err(format!("Could not inspect {}: {error}", current.display()));
                }
            }
        }
        current
            .canonicalize()
            .map_err(|e| format!("Could not canonicalize Dev-HMR directory: {e}"))
    }

    #[cfg(target_os = "macos")]
    fn canonical_data_dir_matches_dev_hmr(data: &Path) -> Result<PathBuf, String> {
        let expected = ensure_non_symlink_dev_hmr_dir()?;
        let meta = std::fs::symlink_metadata(data)
            .map_err(|e| format!("Dev-HMR data directory {} is missing or unreadable: {e}", data.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Dev-HMR data directory must be a real directory, not a symlink.".into());
        }
        let actual = data
            .canonicalize()
            .map_err(|e| format!("Could not canonicalize {}: {e}", data.display()))?;
        if actual != expected {
            return Err(format!(
                "apex-daemon-dev may only open the dedicated Dev-HMR store ({}), refusing {}.",
                expected.display(),
                actual.display()
            ));
        }
        Ok(actual)
    }

    #[cfg(windows)]
    fn local_app_data() -> Result<PathBuf, String> {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr};
        use windows_sys::Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
        };
        // Resolve the signed-in user's folder independently of process environment.
        let mut raw = ptr::null_mut();
        // SAFETY: on success the Shell returns a NUL-terminated allocation
        // that remains valid until we release it with CoTaskMemFree.
        unsafe {
            if SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, ptr::null_mut(), &mut raw) < 0 {
                return Err("Cannot locate LocalAppData for Dev-HMR.".into());
            }
            let mut len = 0;
            while *raw.add(len) != 0 { len += 1; }
            let path = OsString::from_wide(std::slice::from_raw_parts(raw, len));
            CoTaskMemFree(raw.cast());
            Ok(path.into())
        }
    }

    #[cfg(windows)]
    fn real_directory(path: &Path) -> Result<(), String> {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        let meta = path.symlink_metadata().map_err(|e| format!("Cannot inspect Dev-HMR directory: {e}"))?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("Dev-HMR requires real directories without reparse points.".into());
        }
        Ok(())
    }

    #[cfg(windows)]
    fn windows_dev_hmr_root(base: &Path, data: &Path) -> Result<PathBuf, String> {
        let expected = base.join("Apex Deck Test Data").join("Dev-HMR");
        if data != expected {
            return Err("apex-daemon-dev may only open the dedicated LocalAppData Dev-HMR store.".into());
        }
        for ancestor in base.ancestors() { real_directory(ancestor)?; }
        for dir in [expected.parent().unwrap(), &expected] {
            if let Err(error) = std::fs::create_dir(dir) {
                if error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(format!("Cannot create Dev-HMR directory: {error}"));
                }
            }
            real_directory(dir)?;
        }
        expected.canonicalize().map_err(|e| format!("Cannot resolve Dev-HMR directory: {e}"))
    }

    #[cfg(windows)]
    fn canonical_data_dir_matches_dev_hmr(data: &Path) -> Result<PathBuf, String> {
        windows_dev_hmr_root(&local_app_data()?, data)
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn canonical_data_dir_matches_dev_hmr(_data: &Path) -> Result<PathBuf, String> {
        Err("Unprivileged Dev HMR backend is only supported on macOS and Windows.".into())
    }

    /// Construct a host for the dedicated unprivileged Dev-HMR store.
    /// Rejects any other data directory (including Stable, Nightly, and protected Dev).
    pub fn unprivileged_host(
        paths: HostPaths,
        runtime: tokio::runtime::Handle,
    ) -> Result<Arc<Host>, String> {
        let root = canonical_data_dir_matches_dev_hmr(&paths.data)?;
        register_root(root);
        Host::try_new(paths, runtime)
    }

    fn register_root(root: PathBuf) {
        ROOTS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(root);
    }

    /// True only when `data_dir` canonicalizes to an exact registered Dev-HMR root.
    pub(crate) fn is_registered(data_dir: &Path) -> bool {
        let Ok(canonical) = data_dir.canonicalize() else {
            return false;
        };
        ROOTS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .contains(&canonical)
    }

    /// True when `path` (or its nearest existing ancestor, without traversing
    /// symlinks out of the store) lives inside a registered Dev-HMR root.
    pub fn is_dev_hmr_path(path: &Path) -> bool {
        let mut base = path;
        while !base.exists() {
            let Some(parent) = base.parent() else {
                return false;
            };
            base = parent;
        }
        let Ok(canonical) = base.canonicalize() else {
            return false;
        };
        ROOTS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .iter()
            .any(|root| canonical.starts_with(root))
    }

    /// Full local feature suite for the isolated Dev-HMR sandbox.
    /// Only broker receipt execution and standalone backend control stay closed.
    pub(crate) fn admits_command(command: &crate::command::Command) -> bool {
        !matches!(
            command,
            crate::command::Command::ProvenanceExecute { .. }
                | crate::command::Command::BackendStop { .. }
                | crate::command::Command::PrintGrantCreate { .. }
                | crate::command::Command::PrintGrantRevoke { .. }
                | crate::command::Command::PersonalMachineSync { .. }
        )
    }

    #[cfg(test)]
    pub(crate) fn register_temp_root_for_test(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let root = dir.canonicalize().unwrap();
        let temp = std::env::temp_dir().canonicalize().unwrap();
        assert!(root.starts_with(&temp) && root != temp);
        register_root(root.clone());
        root
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::command::{Caller, Command};
        use apex_core::GeneratedUiCapability;
        use serde_json::json;

        #[cfg(windows)]
        #[test]
        fn windows_dev_hmr_accepts_only_dedicated_real_directory() {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path();
            let expected = base.join("Apex Deck Test Data").join("Dev-HMR");
            assert!(windows_dev_hmr_root(base, &base.join("Apex Deck")).is_err());
            assert!(!expected.exists());
            assert_eq!(windows_dev_hmr_root(base, &expected).unwrap(), expected.canonicalize().unwrap());
            std::fs::remove_dir(&expected).unwrap();
            std::fs::write(&expected, "file").unwrap();
            assert!(windows_dev_hmr_root(base, &expected).is_err());
        }

        #[test]
        fn rejects_non_dev_hmr_directories() {
            let tmp = tempfile::tempdir().unwrap();
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let err = unprivileged_host(
                HostPaths { data: tmp.path().to_path_buf(), downloads: None },
                runtime.handle().clone(),
            )
            .err()
            .expect("must refuse non-Dev-HMR path");
            assert!(
                err.contains("Dev-HMR") || err.contains("macOS"),
                "unexpected error: {err}"
            );
        }

        #[test]
        fn dev_hmr_path_matching_is_strictly_scoped_to_registered_root() {
            let tmp = tempfile::tempdir().unwrap();
            let root = register_temp_root_for_test(tmp.path());
            assert!(is_dev_hmr_path(&root.join("saved-chats-v1").join("room-authority-v1.json")));
            assert!(is_dev_hmr_path(&root.join("personal-assistants.json")));
            assert!(is_dev_hmr_path(&root.join("devices.json")));
            assert!(is_dev_hmr_path(&root.join("computer-enabled.json")));

            let outside = tempfile::tempdir().unwrap();
            assert!(!is_dev_hmr_path(&outside.path().join("personal-assistants.json")));
            assert!(!is_dev_hmr_path(&outside.path().join("devices.json")));
        }

        #[test]
        fn command_gate_admits_full_local_suite_and_blocks_receipt_and_backend_stop() {
            for allowed in [
                json!({ "cmd": "room_create", "args": { "id": "dev-thread", "participants": [], "options": { "policy": "mention", "max_bot_hops": 0 } } }),
                json!({ "cmd": "room_decide", "args": { "id": "dev-thread", "request": "req-1", "approve": true, "always": false } }),
                json!({ "cmd": "room_answer", "args": { "id": "dev-thread", "request": "req-1", "answers": [] } }),
                json!({ "cmd": "search_open", "args": {} }),
                json!({ "cmd": "computer_set_enabled", "args": { "enabled": true } }),
                json!({ "cmd": "personal_pause", "args": { "assistantId": "a", "requestId": "req-1", "paused": true } }),
            ] {
                let cmd = Command::from_json(allowed.clone()).unwrap();
                assert!(admits_command(&cmd), "should admit {allowed}");
            }

            for denied in [
                json!({ "cmd": "provenance_execute", "args": { "receipt": { "payload": "{}", "signature": "" } } }),
                json!({ "cmd": "backend_stop", "args": { "bootId": "b" } }),
            ] {
                let cmd = Command::from_json(denied.clone()).unwrap();
                assert!(!admits_command(&cmd), "must not admit {denied}");
            }
        }

        #[test]
        fn registered_dev_hmr_root_admits_full_suite_and_blocks_provenance_execute() {
            // This host points the shared key store at its own file and saves a key, so it
            // must not run alongside other tests that use the process-wide key store.
            let _keys = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(registered_dev_hmr_root_body());
        }

        async fn registered_dev_hmr_root_body() {
            let tmp = tempfile::tempdir().unwrap();
            let root = register_temp_root_for_test(tmp.path());
            let host = Host::try_new(
                HostPaths { data: root.clone(), downloads: None },
                tokio::runtime::Handle::current(),
            )
            .unwrap();
            let caller = Caller {
                capability: GeneratedUiCapability::Unsupported,
                session: Some(std::sync::Arc::from("dev-hmr-session")),
                cancel: None,
            };
            let create = Command::from_json(json!({
                "cmd": "room_create",
                "args": { "id": "hmr-room-1", "participants": [], "options": { "policy": "mention", "max_bot_hops": 0 } }
            }))
            .unwrap();
            assert!(host.call_from(create, caller.clone()).await.is_ok());

            let search_open = Command::from_json(json!({ "cmd": "search_open", "args": {} })).unwrap();
            assert!(host.call_from(search_open, caller.clone()).await.is_ok());

            // Dev-HMR must keep saved keys inside its own 0600 `api-keys.json` file rather than
            // reaching into Stable's macOS Keychain items and triggering SecurityAgent modals.
            apex_adapters::keys::save("DEV_HMR_TEST_KEY", "dev-only-secret").unwrap();
            let key_file = root.join("api-keys.json");
            assert!(key_file.is_file(), "expected Dev-HMR keys in {}", key_file.display());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777, 0o600);
            }
            apex_adapters::keys::remove("DEV_HMR_TEST_KEY").unwrap();

            let receipt = Command::from_json(json!({
                "cmd": "provenance_execute",
                "args": { "receipt": { "payload": "{}", "signature": "" } }
            }))
            .unwrap();
            let err = host.call_from(receipt, caller).await.unwrap_err();
            assert!(err.contains("unprivileged Dev HMR"), "unexpected error: {err}");
            host.shutdown();
        }
    }
}

#[cfg(debug_assertions)]
pub use inner::{is_dev_hmr_path, unprivileged_host};
#[cfg(debug_assertions)]
pub(crate) use inner::{admits_command, is_registered};
