//! `apex-daemon serve`: run the host and listen for clients, on a
//! token-protected localhost WebSocket and on a socket in the data folder
//! that only this user can reach.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use apex_host::lock::DataLock;
use apex_host::HostPaths;
use serde_json::json;
use futures::{SinkExt,StreamExt};
use tokio::net::TcpListener;

use crate::cli::ServeOptions;
use crate::protocol::{self, Daemon, Trust, PROTOCOL};
use crate::{files, identity, ipc, paths, signals, websocket};

/// The local socket, inside the data folder.
pub const SOCKET: &str = "daemon.sock";

pub fn run(data_dir: Option<PathBuf>, options: ServeOptions) -> Result<(), String> {
    if !options.bind.is_loopback() && !options.insecure_bind {
        return Err(format!(
            "--bind {} would let other machines reach the daemon, which waits for device pairing; pass --insecure-bind to do it anyway (the token still applies)",
            options.bind
        ));
    }
    let paths = paths::host_paths(data_dir)?;
    // Windows names its pipe from the folder's physical path, so the folder
    // is made first. Unix checks the socket path's length before making it.
    #[cfg(windows)]
    private_folder(&paths.data)?;
    let socket = socket_path(&paths.data)?;
    #[cfg(unix)]
    private_folder(&paths.data)?;
    let lock = DataLock::acquire(&paths.data, &format!("apex-daemon serve (pid {})", std::process::id()))
        .map_err(|e| format!("{}: {e}", paths.data.display()))?;
    let runtime = host_runtime()?;
    let result = runtime.block_on(serve(paths, socket, options, lock));
    // Sessions of clients still connected end with the runtime.
    runtime.shutdown_background();
    result
}

/// Where the socket goes, if its path is short enough to bind.
pub fn socket_path(data: &Path) -> Result<PathBuf, String> {
    ipc::endpoint(data).map_err(|e| e.to_string())
}

/// Make `data` if needed and let only this user into it.
#[cfg(unix)]
fn private_folder(data: &Path) -> Result<(), String> {
    std::fs::create_dir_all(data).map_err(|e| format!("could not create {}: {e}", data.display()))?;
    std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("could not make {} private: {e}", data.display()))
}

#[cfg(windows)]
fn private_folder(data: &Path) -> Result<(), String> {
    apex_host::private_data::prepare(data)
        .map_err(|e| format!("could not make {} private: {e}", data.display()))
}

async fn serve(paths: HostPaths, socket: PathBuf, options: ServeOptions, _lock: DataLock) -> Result<(), String> {
    let signalled = signals::stop_requested()?;
    let exit_on_stdin_close = options.exit_on_stdin_close;
    let stdin_closed = async move {
        if exit_on_stdin_close {
            stdin_closes().await
        } else {
            std::future::pending().await
        }
    };
    let stop = async move {
        tokio::select! {
            _ = signalled => {}
            _ = stdin_closed => {}
        }
    };
    tokio::pin!(stop);
    let token = identity::random_hex(32);
    files::write_private(&paths.data.join("daemon-token"), &format!("{token}\n"))?;
    let daemon = Daemon::start(&paths, Some(token))?;
    daemon.host.clean_up_leftover_phone();
    if let Err(why) = daemon.require_confinement().await {
        tracing::warn!("Linux device access is unavailable: {why}");
    }
    #[cfg(target_os = "linux")]
    let _claude = StopOnDrop(tokio::spawn({
        let data = paths.data.clone();
        let maintenance = daemon.host.maintenance.clone();
        keep_claude_signed_in(maintenance, data, apex_host::agents::login_path, std::time::Duration::from_secs(5 * 60))
    }));

    let listener = if options.local_only { None } else { Some(TcpListener::bind((options.bind, options.port)).await.map_err(|e| format!("could not listen on {}:{}: {e}", options.bind, options.port))?) };
    let port = listener.as_ref().map(|l| l.local_addr().map(|a| a.port())).transpose().map_err(|e|e.to_string())?;
    let remote = if options.local_only { serde_json::Value::Null } else { start_remote(&daemon, &paths.data, &options).await? };
    let gateway = if options.local_only { json!({"enabled":false}) } else { crate::gateway_admin::start(&daemon, options.gateway_port, options.gateway_bind).await? };
    // Holding the lock means no live daemon is using a socket left here.
    #[cfg(unix)]
    let _ = std::fs::remove_file(&socket);
    let mut local = ipc::listen(&socket).map_err(|e| {
        #[cfg(windows)]
        if e.raw_os_error() == Some(5) {
            return format!("another program is using Apex Deck's pipe name {}: {e}", socket.display());
        }
        format!("could not listen on {}: {e}", socket.display())
    })?;
    let control_path=socket.with_file_name("ctl.sock");
    let mut control=if options.local_only {
        #[cfg(unix)] let _=std::fs::remove_file(&control_path);
        Some(ipc::listen(&control_path).map_err(|e|format!("Cannot listen on backend control: {e}"))?)
    } else {None};
    #[cfg(all(target_os = "macos", feature = "apexdriver-preview", not(feature = "dev-computer-use")))]
    let driver = crate::driver_preview::listen(&paths.data, daemon.host.clone());
    // Written last: once it exists, the daemon is ready.
    let info = json!({
        "pid": std::process::id(), "port": port, "bind": options.bind.to_string(), "socket": socket.to_string_lossy(),
        "protocol": PROTOCOL, "host_id": daemon.host_id, "boot_id": daemon.boot_id, "remote": remote, "gateway": gateway, "localOnly":options.local_only,
    });
    let info_path = paths.data.join("daemon.json");
    files::write_private(&info_path, &info.to_string())?;
    tracing::info!(socket = %socket.display(), port = ?port, "listening on {} (network port: {port:?})", socket.display());
    if !remote.is_null() {
        tracing::info!("remote access on as endpoint {} (UDP port {})", remote["endpoint_id"].as_str().unwrap_or_default(), remote["port"]);
    }
    if gateway["enabled"] == true {
        tracing::info!("model gateway on http://{}:{}/v1", gateway["bind"].as_str().unwrap_or_default(), gateway["port"]);
    }

    // Borrow this boot's owner. No detached session can survive shutdown
    // or take over a replacement endpoint. A refusal leaves Deck available.
    let (home_control, home_lease) = tokio::sync::watch::channel(());
    let mut home_running = cfg!(all(target_os = "linux", feature = "remote")) && !remote.is_null();
    let mut home = Box::pin(async {
        #[cfg(all(feature = "remote", unix, any(target_os = "linux", test)))]
        if crate::alfred_link::home::activation::startup(&daemon, &_lock, home_lease).await.is_err() {
            tracing::warn!("One Alfred stayed closed or stopped. Check the home installation and trust.");
        }
        #[cfg(not(all(feature = "remote", unix, any(target_os = "linux", test))))]
        drop(home_lease);
    });
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = &mut home, if home_running => home_running = false,
            accepted=async {match &mut control {Some(listener)=>listener.accept().await,None=>std::future::pending().await}}=>{
                if let Ok(stream)=accepted {
                    let (r,w)=ipc::split(stream);let(mut input,mut output)=protocol::lines(r,w);
                    if let Ok(Some(Ok(line)))=tokio::time::timeout(std::time::Duration::from_secs(2),input.next()).await {
                        let value:serde_json::Value=serde_json::from_str(&line).unwrap_or_default();
                        let data=paths.data.clone();let boot=daemon.boot_id.clone();
                        let verified=tokio::task::spawn_blocking(move || -> Result<(),String>{
                            if value["op"]!="stop" {return Err("Unknown backend control operation".into());}
                            // Linux: no broker. The control socket is owner-only and
                            // uid-checked, and jailed agents cannot create sockets.
                            #[cfg(target_os = "linux")]
                            { let _=&data; if value["bootId"]==boot {Ok(())} else {Err("Stop request does not match this backend boot".into())} }
                            #[cfg(not(target_os = "linux"))]
                            {
                                let signed:apex_provenance::Signed=serde_json::from_value(value["receipt"].clone()).map_err(|_|"Stopping requires an installed CLI provenance receipt")?;
                                let receipt=apex_provenance::io::consume(&signed,&data)?;
                                if receipt.command["cmd"]!="backend_stop" || receipt.command["args"]["bootId"]!=boot {return Err("Stop receipt does not match this backend boot".into());}
                                Ok(())
                            }
                        }).await.map_err(|e|e.to_string()).and_then(|v|v);
                        match verified {Ok(())=>{let _=output.send(json!({"ok":true}).to_string()).await;break;},Err(error)=>{let _=output.send(json!({"err":error}).to_string()).await;}}
                    }
                }
            },
            accepted = async { match &listener { Some(l) => l.accept().await, None => std::future::pending().await } } => match accepted {
                Ok((stream, _)) => { tokio::spawn(websocket::serve(Arc::clone(&daemon), stream)); }
                Err(e) => accept_failed("a WebSocket connection", e).await,
            },
            accepted = local.accept() => match accepted {
                Ok(stream) => { tokio::spawn(serve_local(Arc::clone(&daemon), stream)); }
                Err(e) => accept_failed("a socket connection", e).await,
            },
        }
    }
    tracing::info!("stopping");
    drop(home_control);
    if home_running {
        home.await;
    }
    #[cfg(all(target_os = "macos", feature = "apexdriver-preview", not(feature = "dev-computer-use")))]
    drop(driver);
    crate::gateway_admin::stop(&daemon).await;
    drop((listener, local, control));
    #[cfg(unix)]
    let _ = std::fs::remove_file(&socket);
    #[cfg(unix)]
    if options.local_only {let _=std::fs::remove_file(&control_path);}
    let _ = std::fs::remove_file(&info_path);
    daemon.host.wind_down(signals::WIND_DOWN).await;
    Ok(())
}

/// Start the iroh endpoint when this boot should have phone connections:
/// `--remote` forces on, otherwise `remote-settings.json` decides (no file
/// is off). What `daemon.json` says about it, or null when off.
#[cfg(feature = "remote")]
async fn start_remote(daemon: &Arc<Daemon>, data: &Path, options: &ServeOptions) -> Result<serde_json::Value, String> {
    if !crate::remote_settings::enabled_at_boot(data, options.remote) {
        return Ok(serde_json::Value::Null);
    }
    // `--remote` and a saved "on" both bind without rewriting the file.
    match daemon.remote.boot_with_relay(daemon, options.remote_port, options.remote_relay.clone()).await {
        Ok(info) => Ok(info),
        Err(error) if options.remote => Err(error),
        // A saved "on" that can't bind (a busy port) must not keep the daemon,
        // and every bot under it, from starting. It stays saved as on, so the
        // next boot or a Turn on from Settings tries again.
        Err(error) => {
            tracing::warn!("phone connections stayed off: {error}");
            Ok(serde_json::Value::Null)
        }
    }
}

#[cfg(not(feature = "remote"))]
async fn start_remote(_daemon: &Arc<Daemon>, data: &Path, options: &ServeOptions) -> Result<serde_json::Value, String> {
    if options.remote || crate::remote_settings::enabled(data) == Some(true) {
        return Err("this apex-daemon was built without remote access (cargo feature `remote`)".into());
    }
    Ok(serde_json::Value::Null)
}

/// Resolves when stdin reaches its end or fails: the app holding the other
/// end quit or died. What it sends is ignored.
async fn stdin_closes() {
    use tokio::io::AsyncReadExt;
    let mut stdin = tokio::io::stdin();
    let mut buffer = [0u8; 1024];
    while matches!(stdin.read(&mut buffer).await, Ok(n) if n > 0) {}
    // The app read our stderr too, and may be gone with it. Writing to a pipe
    // nobody reads fails, and a failed eprintln! panics, which would end the
    // daemon before it stops its agents. What's left to say goes nowhere.
    quiet_stderr();
}

/// Point stderr at /dev/null.
#[cfg(unix)]
fn quiet_stderr() {
    if let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") {
        use std::os::fd::AsRawFd;
        // SAFETY: dup2 onto fd 2 only replaces what stderr refers to.
        unsafe { libc::dup2(null.as_raw_fd(), libc::STDERR_FILENO) };
    }
}

/// Rust's stderr uses the process standard handle on Windows. Keep this NUL
/// handle alive until process exit, including while shutdown logs are written.
#[cfg(windows)]
fn quiet_stderr() {
    use std::os::windows::io::{AsRawHandle, IntoRawHandle};
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};
    if let Ok(null) = std::fs::OpenOptions::new().write(true).open("NUL") {
        // SAFETY: null owns a live writable handle; SetStdHandle does not take
        // ownership. Leak it only after installing it as the process stderr.
        if unsafe { SetStdHandle(STD_ERROR_HANDLE, null.as_raw_handle()) } != 0 {
            let _ = null.into_raw_handle();
        }
    }
}

/// Log a failed accept and pause, so an error that repeats (out of file
/// descriptors, say) doesn't spin.
async fn accept_failed(what: &str, e: std::io::Error) {
    tracing::warn!("could not accept {what}: {e}");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

/// A connection on the local socket: the same trust as stdio, for this user only.
async fn serve_local(daemon: Arc<Daemon>, stream: ipc::Stream) {
    // The listener authenticates local peers before handing us the stream.
    let (read, write) = ipc::split(stream);
    let (input, output) = protocol::lines(read, write);
    protocol::serve(daemon, Trust::Local, input, output).await;
}

/// Keeps Deck's own Claude login renewed ahead of time, every `every`, so no
/// jailed bot or gateway request finds it stale. The log says when it renews,
/// and once per reason when it can't.
#[cfg(any(target_os = "linux", all(unix, test)))]
async fn keep_claude_signed_in(maintenance: std::sync::Arc<apex_host::maintenance::MaintenanceGate>, data: PathBuf, login_path: impl Fn() -> Option<String> + Clone + Send + 'static, every: std::time::Duration) {
    let registry = apex_adapters::OwnedProcessRegistry::default();
    let mut said = None;
    let mut ticks = tokio::time::interval(every);
    loop {
        ticks.tick().await;
        let Ok(permit) = maintenance.enter() else { continue; };
        // Asked every time, because a busy machine can fail to answer once. It
        // can take a moment, so it runs aside, holding the permit until it ends.
        let read = login_path.clone();
        let Ok((_permit, path)) = tokio::task::spawn_blocking(move || (permit, read())).await else { continue; };
        let program = apex_adapters::executable_program("claude", path.as_deref());
        let search = path.map(std::ffi::OsString::from).unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
        match apex_adapters::linux_jail::refresh::keep_fresh(&registry, &data, &program, &search).await {
            Ok(renewed) => {
                if renewed { tracing::info!(provider = "claude", "[apex-deck] Renewed Deck's Claude sign-in."); }
                said = None;
            }
            Err(reason) => {
                if said.as_ref() != Some(&reason) { tracing::warn!(provider = "claude", "[apex-deck] Couldn't renew Deck's Claude sign-in: {reason}"); }
                said = Some(reason);
            }
        }
    }
}

/// Stops a background task when the daemon stops, however `serve` returns.
#[cfg(target_os = "linux")]
struct StopOnDrop(tokio::task::JoinHandle<()>);

#[cfg(target_os = "linux")]
impl Drop for StopOnDrop {
    fn drop(&mut self) { self.0.abort(); }
}

/// Worker stack for every task that dispatches Host commands. A room post
/// polls the dispatcher, the room scheduler and the provider in one stack;
/// in debug builds that chain is just over tokio's 2 MiB default.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// The multi-thread runtime the daemon serves Host commands on.
pub(crate) fn host_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread()
        .thread_stack_size(WORKER_STACK_BYTES)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_are_pointed_at_the_socket_the_daemon_listens_on() {
        assert_eq!(SOCKET, apex_adapters::DAEMON_SOCKET);
    }

    /// A folder with Deck's Claude login, close to expiring, and a `bin/claude` that renews it.
    #[cfg(unix)]
    struct ExpiringLogin { root: PathBuf, login: PathBuf }

    #[cfg(unix)]
    impl ExpiringLogin {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("apex-serve-claude-{}", identity::random_hex(8)));
            let login = root.join("data/logins/claude/.claude/.credentials.json");
            std::fs::create_dir_all(login.parent().unwrap()).unwrap();
            let soon = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 50 * 60) * 1000;
            std::fs::write(&login, json!({"claudeAiOauth":{"accessToken":"deck","refreshToken":"r-deck","expiresAt":soon}}).to_string()).unwrap();
            let bin = root.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("claude"), concat!("#!/bin/sh\n",
                "printf '{\"claudeAiOauth\":{\"accessToken\":\"renewed\",\"refreshToken\":\"r-renewed\",\"expiresAt\":%s}}' ",
                "$(( ($(date +%s) + 28800) * 1000 )) > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\n")).unwrap();
            std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
            Self { root, login }
        }

        fn path(&self) -> String { format!("{}:/usr/bin:/bin", self.root.join("bin").display()) }

        fn renewed(&self) -> bool { std::fs::read_to_string(&self.login).unwrap().contains("r-renewed") }

        async fn is_renewed_soon(&self) -> bool {
            let renewed = async {
                while !self.renewed() { tokio::time::sleep(std::time::Duration::from_millis(20)).await; }
            };
            tokio::time::timeout(std::time::Duration::from_secs(10), renewed).await.is_ok()
        }
    }

    #[cfg(unix)]
    impl Drop for ExpiringLogin {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); }
    }

    /// No jailed bot or gateway request has to ask for it first.
    #[cfg(unix)]
    #[tokio::test]
    async fn maintenance_defers_background_oauth_renewal_until_released() {
        use std::time::Duration;
        let deck = ExpiringLogin::new();
        let gate = std::sync::Arc::new(apex_host::maintenance::MaintenanceGate::default());
        let stamp = apex_host::maintenance::now_ms();
        gate.try_begin("hold".into(), stamp + 60_000, stamp, || Ok(())).unwrap();
        let path = deck.path();
        let renewer = tokio::spawn(keep_claude_signed_in(gate.clone(), deck.root.join("data"), move || Some(path.clone()), Duration::from_millis(50)));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!deck.renewed());
        gate.cancel("hold").unwrap();
        let done = deck.is_renewed_soon().await;
        renewer.abort();
        assert!(done, "the daemon didn't renew the login");
    }

    /// The daemon can start while the machine is too busy to read the terminal's PATH.
    #[cfg(unix)]
    #[tokio::test]
    async fn renewal_finds_claude_once_the_terminal_path_can_be_read() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;
        let deck = ExpiringLogin::new();
        // Signed in later: a renewal that failed isn't tried again for minutes.
        let later = deck.login.with_extension("later");
        std::fs::rename(&deck.login, &later).unwrap();
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let (path, count) = (deck.path(), asked.clone());
        // Not `None` at first: that would search this process's own PATH and could run the real `claude`.
        let login_path = move || Some(if count.fetch_add(1, Ordering::SeqCst) == 0 { "/no-claude-here".to_owned() } else { path.clone() });
        let renewer = tokio::spawn(keep_claude_signed_in(Default::default(), deck.root.join("data"), login_path, Duration::from_millis(50)));
        let asked_again = async {
            while asked.load(Ordering::SeqCst) < 2 { tokio::time::sleep(Duration::from_millis(20)).await; }
        };
        let _ = tokio::time::timeout(Duration::from_secs(10), asked_again).await;
        std::fs::rename(&later, &deck.login).unwrap();
        let done = deck.is_renewed_soon().await;
        renewer.abort();
        assert!(done, "the PATH from the start was kept");
    }
}
