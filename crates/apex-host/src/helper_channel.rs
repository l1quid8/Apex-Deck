//! Shared transport for the signed, bundled helper. No session or turn policy.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub(crate) const POLICY_DEADLINE: Duration = Duration::from_secs(2);
#[cfg(all(debug_assertions, feature = "driver-full-dev"))]
pub(crate) const HELPER_ID: &str = "dev.apexdeck.unified-computer-use.fulldev";
#[cfg(all(not(all(debug_assertions, feature = "driver-full-dev")), feature = "dev-computer-use"))]
pub(crate) const HELPER_ID: &str = "dev.apexdeck.unified-computer-use.dev";
#[cfg(not(any(feature = "dev-computer-use", all(debug_assertions, feature = "driver-full-dev"))))]
pub(crate) const HELPER_ID: &str = apex_provenance::channel::HELPER_ID;
#[cfg(all(debug_assertions, feature = "driver-full-dev"))]
const HELPER_FOLDER: &str = "Apex Driver Full Dev Helper";
#[cfg(all(not(all(debug_assertions, feature = "driver-full-dev")), feature = "dev-computer-use"))]
const HELPER_FOLDER: &str = "Apex Unified Computer Use Dev";
#[cfg(not(any(feature = "dev-computer-use", all(debug_assertions, feature = "driver-full-dev"))))]
const HELPER_FOLDER: &str = apex_provenance::channel::HELPER_FOLDER;

// No environment/path override: the signed installed daemon and nested helper
// must come from the same application. Development without that bundle fails closed.
pub(crate) fn bundle() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    #[cfg(all(debug_assertions, feature = "driver-full-dev"))]
    {
        let home = std::env::var_os("HOME")?;
        let helper = PathBuf::from(home)
            .join("Library/Application Support")
            .join(HELPER_FOLDER)
            .join("Unified Computer Use Full Dev.app");
        return helper
            .join("Contents/Helpers/SpikeMCP")
            .is_file()
            .then_some(helper);
    }
    #[cfg(not(all(debug_assertions, feature = "driver-full-dev")))]
    {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let mut ancestor = exe.parent();
        while let Some(dir) = ancestor {
            if dir.file_name().is_some_and(|n| n == "Contents") {
                let helper = dir.join("Resources/Unified Computer Use.app");
                return helper
                    .join("Contents/Helpers/SpikeMCP")
                    .is_file()
                    .then_some(helper);
            }
            ancestor = dir.parent();
        }
        #[cfg(feature = "dev-computer-use")]
        if let Some(home) = std::env::var_os("HOME") {
            let helper = PathBuf::from(home)
                .join("Library/Application Support")
                .join(HELPER_FOLDER)
                .join("Unified Computer Use Dev.app");
            if helper.join("Contents/Helpers/SpikeMCP").is_file() {
                return Some(helper);
            }
        }
        None
    }
}
/// Cheap identity of the helper bundle's signed contents: one entry per file
/// (path, mtime ns, ctime ns, len, inode). Metadata only; no process spawn.
pub(crate) type Fingerprint = Vec<(PathBuf, i128, i128, u64, u64)>;
static VERIFIED: std::sync::OnceLock<Mutex<Option<(PathBuf, Fingerprint)>>> =
    std::sync::OnceLock::new();

#[cfg(unix)]
fn fingerprint(bundle: &Path) -> Option<Fingerprint> {
    use std::os::unix::fs::MetadataExt;
    let contents = bundle.join("Contents");
    let mut files = vec![
        contents.join("_CodeSignature/CodeResources"),
        contents.join("Info.plist"),
    ];
    // Main executable (Contents/MacOS/*) and the relay (Contents/Helpers/*).
    for dir in ["MacOS", "Helpers"] {
        for entry in std::fs::read_dir(contents.join(dir)).ok()?.flatten() {
            files.push(entry.path());
        }
    }
    files.sort();
    let mut out = Vec::with_capacity(files.len());
    for file in files {
        let m = std::fs::metadata(&file).ok()?;
        let t = |s: i64, n: i64| i128::from(s) * 1_000_000_000 + i128::from(n);
        out.push((
            file,
            t(m.mtime(), m.mtime_nsec()),
            t(m.ctime(), m.ctime_nsec()),
            m.len(),
            m.ino(),
        ));
    }
    // CodeResources and the SpikeMCP relay must both be present.
    (out.iter()
        .any(|f| f.0.ends_with("_CodeSignature/CodeResources"))
        && out.iter().any(|f| f.0.ends_with("Helpers/SpikeMCP")))
    .then_some(out)
}
#[cfg(not(unix))]
fn fingerprint(_: &Path) -> Option<Fingerprint> {
    None
}

pub(crate) fn cached_ok(
    cache: &Option<(PathBuf, Fingerprint)>,
    path: &Path,
    now: &Fingerprint,
) -> bool {
    cache.as_ref().is_some_and(|(p, f)| p == path && f == now)
}

pub(crate) async fn verified_bundle() -> Result<PathBuf, String> {
    let path = bundle().ok_or("Unified Computer Use is available in the installed macOS app.")?;
    let before = fingerprint(&path);
    let cache = VERIFIED.get_or_init(Default::default);
    if let Some(now) = &before {
        if cached_ok(&cache.lock().unwrap_or_else(|e| e.into_inner()), &path, now) {
            return Ok(path);
        }
    }
    let requirement = format!("anchor apple generic and identifier \"{HELPER_ID}\" and certificate leaf[subject.OU] = \"75N5HW62JH\"");
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(format!("-R={requirement}"))
            .arg(&path)
            .output(),
    )
    .await
    .map_err(|_| "Unified Computer Use signature check timed out")?
    .map_err(|_| "Unified Computer Use signature check failed")?;
    if !output.status.success() {
        return Err("Unified Computer Use signature could not be verified.".into());
    }
    // Store only if the bundle did not change while codesign ran.
    if let Some(before) = before {
        if fingerprint(&path).as_ref() == Some(&before) {
            *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((path.clone(), before));
        }
    }
    Ok(path)
}
pub(crate) fn socket_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join("Library/Application Support")
            .join(HELPER_FOLDER)
            .join("control.sock")
    })
}

#[cfg(unix)]
pub(crate) async fn connect() -> Result<tokio::io::BufReader<tokio::net::UnixStream>, String> {
    let socket = socket_path().ok_or("Unified Computer Use home is unavailable")?;
    tokio::time::timeout(POLICY_DEADLINE, tokio::net::UnixStream::connect(socket))
        .await
        .map_err(|_| "Unified Computer Use control connection timed out".to_string())?
        .map(tokio::io::BufReader::new)
        .map_err(|_| "Unified Computer Use is not running.".into())
}
#[cfg(any(unix, windows))]
pub(crate) async fn rpc<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut tokio::io::BufReader<S>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    let transaction = async {
        stream
            .get_mut()
            .write_all(
                format!(
                    "{}\n",
                    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
                )
                .as_bytes(),
            )
            .await
            .map_err(|_| "Unified Computer Use control write failed")?;
        let mut line = Vec::new();
        (&mut *stream)
            .take(128 * 1024)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "Unified Computer Use control read failed")?;
        let message: Value = serde_json::from_slice(&line)
            .map_err(|_| "Unified Computer Use returned invalid control data")?;
        if message["id"] != 1 || !message["error"].is_null() || message["result"]["isError"] == true
        {
            return Err("Unified Computer Use refused this control request");
        }
        Ok(message["result"].clone())
    };
    tokio::time::timeout(POLICY_DEADLINE, transaction)
        .await
        .map_err(|_| "Unified Computer Use policy acknowledgement timed out".to_string())?
        .map_err(str::to_string)
}
pub(crate) async fn launch(path: &Path, setup: bool) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("/usr/bin/open");
    cmd.arg(path);
    if setup {
        cmd.args(["--args", "--setup"]);
    }
    let status = tokio::time::timeout(Duration::from_secs(8), cmd.status())
        .await
        .map_err(|_| "Unified Computer Use launch timed out")?
        .map_err(|_| "Could not open Unified Computer Use")?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not open Unified Computer Use".into())
    }
}
