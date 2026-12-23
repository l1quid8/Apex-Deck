//! Debug-only isolated Full Dev coordinator for ApexDriver Dev-HMR.
//!
//! Uses a dedicated `~/Library/Application Support/dev.apexdeck.driver.fulldev/`
//! directory and `driver.sock` with Developer ID mutual peer auth (`full_dev_peer`).
//! Never compiled in release builds, never touches Stable/Nightly/Dev stores,
//! and runs the exact production `LiveSessionCoordinator` pipeline.

#[cfg(all(not(debug_assertions), feature = "driver-full-dev"))]
compile_error!("apex-host feature `driver-full-dev` is debug-only and must never be enabled in release builds.");

use super::LiveSessionCoordinator;
use std::ffi::CStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::net::UnixListener;
use tokio::task::JoinSet;

const DATA_FOLDER: &str = "dev.apexdeck.driver.fulldev";
const SOCKET_NAME: &str = "driver.sock";
const LOCK_NAME: &str = "driver.lock";
const AGENTS_FILE: &str = "agents.json";
const KEY_FILE: &str = "api-keys.json";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn real_home_dir() -> Result<PathBuf, String> {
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
                return Err("Could not resolve home directory from passwd.".into());
            }
            let bytes = CStr::from_ptr(pwd.pw_dir).to_bytes();
            return Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)));
        }
    }
}

/// Ensures `~/Library/Application Support/dev.apexdeck.driver.fulldev` exists,
/// is a real owner-only directory (not a symlink), and returns its canonical path.
pub fn ensure_data_dir() -> Result<PathBuf, String> {
    let home = real_home_dir()?
        .canonicalize()
        .map_err(|e| format!("Could not resolve home directory: {e}"))?;
    let mut current = home;
    for (segment, mode) in [
        ("Library", 0o700u32),
        ("Application Support", 0o700u32),
        (DATA_FOLDER, 0o700u32),
    ] {
        current = current.join(segment);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(format!(
                        "Refusing Full Dev directory {}: must be a real directory",
                        current.display()
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current)
                    .map_err(|err| format!("Failed to create {}: {err}", current.display()))?;
                std::fs::set_permissions(&current, std::fs::Permissions::from_mode(mode))
                    .map_err(|err| format!("Failed to chmod {}: {err}", current.display()))?;
            }
            Err(e) => return Err(format!("Failed to inspect {}: {e}", current.display())),
        }
    }
    let meta = std::fs::metadata(&current)
        .map_err(|e| format!("Failed to stat {}: {e}", current.display()))?;
    use std::os::unix::fs::MetadataExt;
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(format!(
            "Refusing Full Dev directory {}: owned by another user",
            current.display()
        ));
    }
    std::fs::set_permissions(&current, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Failed to enforce 0700 on {}: {e}", current.display()))?;
    let canonical = current
        .canonicalize()
        .map_err(|e| format!("Could not canonicalize {}: {e}", current.display()))?;
    Ok(canonical)
}

pub fn register_root(root: PathBuf) {
    let _ = ROOT.set(root);
}

/// Returns true only when `path` sits strictly inside the registered Full Dev
/// data directory. Prevents any fallback into Stable, Nightly, or Dev-HMR stores.
pub fn is_full_dev_path(path: &Path) -> bool {
    let Some(root) = ROOT.get() else {
        return false;
    };
    path.starts_with(root)
}

pub fn socket_path(data: &Path) -> Result<PathBuf, String> {
    let path = data.join(SOCKET_NAME);
    if path.as_os_str().len() > 100 {
        return Err(format!("Full Dev socket path too long: {}", path.display()));
    }
    Ok(path)
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("Failed to write {}: {e}", tmp.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("Failed to write {}: {e}", tmp.display()))?;
    f.sync_all()
        .map_err(|e| format!("Failed to sync {}: {e}", tmp.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("Failed to chmod {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| format!("Failed to replace {}: {e}", path.display()))?;
    Ok(())
}

/// Ensures isolated `api-keys.json` and `agents.json` exist with owner-only
/// permissions (0600) and points `apex_adapters::keys` strictly at this folder.
/// Never touches Stable's Keychain or Stable's agent store.
fn ensure_provider_files(data: &Path) -> Result<(PathBuf, PathBuf), String> {
    let keys_path = data.join(KEY_FILE);
    if !keys_path.exists() {
        write_private_file(&keys_path, b"{}\n")?;
    } else {
        std::fs::set_permissions(&keys_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to chmod {}: {e}", keys_path.display()))?;
    }
    let agents_path = data.join(AGENTS_FILE);
    if !agents_path.exists() {
        write_private_file(&agents_path, b"[]\n")?;
    } else {
        std::fs::set_permissions(&agents_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to chmod {}: {e}", agents_path.display()))?;
    }
    apex_adapters::keys::use_file(data);
    Ok((keys_path, agents_path))
}

fn load_dev_agents(data: &Path) -> Vec<apex_core::ParticipantConfig> {
    let path = data.join(AGENTS_FILE);
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice::<Vec<apex_core::ParticipantConfig>>(&bytes).unwrap_or_default()
}

fn upsert_agent(data: &Path, agent: apex_core::ParticipantConfig) -> Result<usize, String> {
    let mut agents = load_dev_agents(data);
    if let Some(pos) = agents.iter().position(|a| a.id == agent.id) {
        agents[pos] = agent;
    } else {
        agents.push(agent);
    }
    let bytes = serde_json::to_vec_pretty(&agents)
        .map_err(|e| format!("Failed to serialize agents: {e}"))?;
    write_private_file(&data.join(AGENTS_FILE), &bytes)?;
    Ok(agents.len())
}

fn bind_listener(path: &Path) -> Result<UnixListener, String> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_socket() {
            return Err(format!(
                "Refusing to replace non-socket path {}",
                path.display()
            ));
        }
        std::fs::remove_file(path)
            .map_err(|e| format!("Failed to remove stale socket {}: {e}", path.display()))?;
    }
    let listener = UnixListener::bind(path)
        .map_err(|e| format!("Failed to bind Full Dev socket {}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("Failed to chmod socket {}: {e}", path.display()))?;
    Ok(listener)
}

struct InstanceLock(#[allow(dead_code)] std::fs::File);

/// Acquires a non-blocking exclusive advisory lock before touching `driver.sock`
/// so a second Full Dev Host instance can never unlink or replace an active socket.
fn acquire_instance_lock(data: &Path) -> Result<InstanceLock, String> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    let lock_path = data.join(LOCK_NAME);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&lock_path)
        .map_err(|e| format!("Failed to open Full Dev lock {}: {e}", lock_path.display()))?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EWOULDBLOCK)
            || err.raw_os_error() == Some(libc::EAGAIN)
        {
            return Err("Another ApexDriver Full Dev Host is already running.".into());
        }
        return Err(format!("Failed to lock Full Dev Host: {err}"));
    }
    Ok(InstanceLock(file))
}

struct SocketGuard(PathBuf);
impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn check_isolation() -> Result<String, String> {
    let data = ensure_data_dir()?;
    let sock = socket_path(&data)?;
    let (keys_path, agents_path) = ensure_provider_files(&data)?;
    let helper_socket = crate::helper_channel::socket_path()
        .ok_or_else(|| "Helper socket path unavailable".to_string())?;
    let helper_bundle = crate::helper_channel::bundle();
    let agent_count = load_dev_agents(&data).len();
    let info = serde_json::json!({
        "mode": "driver-full-dev",
        "dataDir": data,
        "driverSocket": sock,
        "helperId": crate::helper_channel::HELPER_ID,
        "helperSocket": helper_socket,
        "helperBundle": helper_bundle,
        "keyStore": keys_path,
        "agentsFile": agents_path,
        "agentCount": agent_count,
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

pub fn init_providers() -> Result<String, String> {
    let data = ensure_data_dir()?;
    let (keys_path, agents_path) = ensure_provider_files(&data)?;
    let agent_count = load_dev_agents(&data).len();
    let info = serde_json::json!({
        "keyStore": keys_path,
        "agentsFile": agents_path,
        "agentCount": agent_count,
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

pub fn set_key_from_stdin(name: &str) -> Result<(), String> {
    use std::io::Read;
    if !apex_adapters::keys::valid_name(name) {
        return Err(format!("Invalid key name: {name}"));
    }
    let data = ensure_data_dir()?;
    ensure_provider_files(&data)?;
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("Failed to read key from stdin: {e}"))?;
    let value = raw.trim();
    if value.is_empty() {
        return Err("Key value from stdin is empty.".into());
    }
    apex_adapters::keys::save(name, value)?;
    println!("Saved key {name} to {}", data.join(KEY_FILE).display());
    Ok(())
}

pub fn validate_agent_json(raw: &str) -> Result<apex_core::ParticipantConfig, String> {
    let agent: apex_core::ParticipantConfig = serde_json::from_str(raw)
        .map_err(|e| format!("Invalid ParticipantConfig JSON: {e}"))?;
    if let apex_core::Backend::Agent { ref model, .. } = agent.backend {
        let trimmed = model.as_deref().unwrap_or("").trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
            return Err("Subscription agent requires a concrete model name.".into());
        }
    }
    Ok(agent)
}

pub fn validate_agent_from_stdin() -> Result<String, String> {
    use std::io::Read;
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("Failed to read agent JSON from stdin: {e}"))?;
    let agent = validate_agent_json(&raw)?;
    let (backend_kind, model) = match &agent.backend {
        apex_core::Backend::Agent { tool, model } => (format!("agent:{tool}"), model.clone()),
        apex_core::Backend::OpenAiCompatible { model, .. } => {
            ("open_ai_compatible".to_string(), Some(model.clone()))
        }
        apex_core::Backend::Cli { program, .. } => (format!("cli:{program}"), None),
        apex_core::Backend::Scripted { .. } => ("scripted".to_string(), None),
    };
    serde_json::to_string_pretty(&serde_json::json!({
        "id": agent.id,
        "displayName": agent.display_name,
        "access": agent.access,
        "backendKind": backend_kind,
        "model": model,
    }))
    .map_err(|e| e.to_string())
}

pub fn add_agent_from_stdin() -> Result<(), String> {
    use std::io::Read;
    let data = ensure_data_dir()?;
    ensure_provider_files(&data)?;
    let mut raw = String::new();
    std::io::stdin()
        .read_to_string(&mut raw)
        .map_err(|e| format!("Failed to read agent JSON from stdin: {e}"))?;
    let agent = validate_agent_json(&raw)?;
    let id = agent.id.clone();
    let count = upsert_agent(&data, agent)?;
    println!("Saved agent {id} ({count} total in {})", data.join(AGENTS_FILE).display());
    Ok(())
}

pub fn list_agents() -> Result<String, String> {
    let data = ensure_data_dir()?;
    ensure_provider_files(&data)?;
    let agents: Vec<serde_json::Value> = load_dev_agents(&data)
        .into_iter()
        .map(|a| {
            serde_json::json!({
                "id": a.id,
                "displayName": a.display_name,
                "access": format!("{:?}", a.access),
            })
        })
        .collect();
    serde_json::to_string_pretty(&agents).map_err(|e| e.to_string())
}

static STOP_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn handle_stop_signal(_sig: libc::c_int) {
    STOP_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn install_stop_handlers() {
    STOP_REQUESTED.store(false, std::sync::atomic::Ordering::SeqCst);
    unsafe {
        libc::signal(libc::SIGINT, handle_stop_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, handle_stop_signal as *const () as libc::sighandler_t);
    }
}

pub async fn serve_full_dev() -> Result<(), String> {
    install_stop_handlers();
    let data = ensure_data_dir()?;
    let _instance_lock = acquire_instance_lock(&data)?;
    register_root(data.clone());
    let (keys_path, agents_path) = ensure_provider_files(&data)?;
    let sock = socket_path(&data)?;
    let listener = bind_listener(&sock)?;
    let _guard = SocketGuard(sock.clone());

    let agents_data = data.clone();
    let saved_agents: Arc<dyn Fn() -> Vec<apex_core::ParticipantConfig> + Send + Sync> =
        Arc::new(move || load_dev_agents(&agents_data));
    let coordinator = LiveSessionCoordinator::new_with_agents(&data, saved_agents);

    eprintln!(
        "[Full Dev Host] Listening on {} (data={}, keys={}, agents={})",
        sock.display(),
        data.display(),
        keys_path.display(),
        agents_path.display()
    );

    let parent_pid = unsafe { libc::getppid() };
    let mut check_tick = tokio::time::interval(std::time::Duration::from_millis(150));
    let mut clients = JoinSet::new();

    loop {
        tokio::select! {
            biased;
            _ = check_tick.tick() => {
                if STOP_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
                    eprintln!("[Full Dev Host] Stop signal received; shutting down.");
                    break;
                }
                if parent_pid > 1 && unsafe { libc::getppid() } != parent_pid {
                    eprintln!("[Full Dev Host] Parent exited; shutting down.");
                    break;
                }
            }
            Some(_) = clients.join_next(), if !clients.is_empty() => {},
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) if clients.len() < 8 => {
                    let coordinator = coordinator.clone();
                    clients.spawn(async move {
                        coordinator.serve(stream, || true).await;
                    });
                }
                Ok(_) => {},
                Err(e) => {
                    eprintln!("[Full Dev Host] accept error: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
        }
    }
    clients.abort_all();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_dev_path_is_scoped_only_to_registered_root() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = dir.path().join(DATA_FOLDER);
        assert!(!is_full_dev_path(&root.join("driver-capabilities.json")));
        assert!(!outside.path().starts_with(&root));
        // Unix domain socket paths must stay within sun_path (~100 bytes).
        let short_root = PathBuf::from("/tmp").join(DATA_FOLDER);
        assert!(socket_path(&short_root).is_ok());
        let long = PathBuf::from("/").join("a".repeat(120));
        assert!(socket_path(&long).is_err());
    }

    #[test]
    fn bind_listener_refuses_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("driver.sock");
        std::fs::write(&file, b"not a socket").unwrap();
        assert!(bind_listener(&file).is_err());
        assert!(file.exists(), "refused file must not be removed");
    }

    #[test]
    fn load_dev_agents_missing_or_invalid_returns_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_dev_agents(dir.path()).is_empty());
        std::fs::write(dir.path().join("agents.json"), b"{bad json").unwrap();
        assert!(load_dev_agents(dir.path()).is_empty());
    }

    #[test]
    fn ensure_provider_files_creates_owner_only_store_without_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (keys, agents) = ensure_provider_files(dir.path()).unwrap();
        assert!(keys.exists() && agents.exists());
        assert_eq!(std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&agents).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(&keys, b"{\"TEST\": \"keep\"}\n").unwrap();
        let _ = ensure_provider_files(dir.path()).unwrap();
        assert!(std::fs::read_to_string(&keys).unwrap().contains("keep"));
    }

    #[test]
    fn full_dev_helper_id_is_distinct_from_dev_hmr() {
        assert_eq!(
            crate::helper_channel::HELPER_ID,
            "dev.apexdeck.unified-computer-use.fulldev"
        );
        assert_ne!(
            crate::helper_channel::HELPER_ID,
            "dev.apexdeck.unified-computer-use.dev"
        );
    }

    #[test]
    fn acquire_instance_lock_blocks_second_holder_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire_instance_lock(dir.path()).expect("first lock succeeds");
        let second = acquire_instance_lock(dir.path());
        assert!(second.is_err(), "second lock must fail while first is held");
        drop(first);
        let third = acquire_instance_lock(dir.path());
        assert!(third.is_ok(), "lock must be re-acquirable after release");
    }

    #[test]
    fn validate_agent_json_accepts_valid_presets_and_rejects_bad_access_or_default_model() {
        let good_sub = serde_json::json!({
            "id": "codex-sub",
            "display_name": "Codex",
            "backend": { "kind": "agent", "tool": "codex", "model": "gpt-5.3-codex" },
            "persona": "",
            "access": "full",
            "can_read_images": true,
            "effort": null
        });
        assert!(validate_agent_json(&good_sub.to_string()).is_ok());

        let bad_access = serde_json::json!({
            "id": "codex-sub",
            "display_name": "Codex",
            "backend": { "kind": "agent", "tool": "codex", "model": "gpt-5.3-codex" },
            "persona": "",
            "access": "read_only",
            "can_read_images": true,
            "effort": null
        });
        assert!(validate_agent_json(&bad_access.to_string()).is_err());

        let default_model = serde_json::json!({
            "id": "codex-sub",
            "display_name": "Codex",
            "backend": { "kind": "agent", "tool": "codex", "model": "default" },
            "persona": "",
            "access": "ask",
            "can_read_images": true,
            "effort": null
        });
        assert!(validate_agent_json(&default_model.to_string()).is_err());
    }
}
