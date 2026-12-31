// Root LaunchDaemon. It records exact UI intents and one-shot claims only.
use apex_provenance::{
    io::{read_frame, root_file, root_file_limit},
    *,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::Write,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    time::Duration,
};

#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    #[serde(default)]
    ui_cdhash: Option<String>,
    daemon_cdhash: String,
    #[serde(default)]
    cli_cdhash: Option<String>,
    #[serde(default)]
    cli_standalone_cdhash: Option<String>,
    #[serde(default)]
    daemon_standalone_cdhash: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Peer { App, Daemon, Cli }
fn peer_requirement(role: Peer, hash: Option<&str>) -> Option<String> {
    let hash = hash.filter(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let identity = match role {
        Peer::App => format!("identifier \"{}\" and ", channel::APP_ID),
        Peer::Cli => format!("identifier \"{}\" and ", channel::CLI_ID),
        Peer::Daemon => String::new(),
    };
    Some(format!("anchor apple generic and {identity}cdhash H\"{hash}\""))
}
fn may_issue(role: Peer, command: &serde_json::Value) -> bool {
    role == Peer::App || (role == Peer::Cli && cli_submission(command))
}
// Only the terminal's typed operations. Never admit broker admin,
// device grants, personal assistant APIs, arbitrary room execution or updates.
fn cli_submission(command: &serde_json::Value) -> bool {
    matches!(command["cmd"].as_str(), Some("room_post" | "room_decide" | "room_answer"
        | "room_set_plan" | "room_runner_start" | "room_runner_action"
        | "room_add_participant" | "room_update_participant" | "room_remove_participant"
        | "room_set_options" | "room_create" | "room_set_trashed"
        | "agent_profile_save" | "provider_setup_begin" | "backend_stop"))
}
/// The connected process's user, and whether it is the pinned app, daemon or CLI.
#[cfg(target_os = "macos")]
fn peer_roles(stream: &UnixStream, config: &Config, installed: &mut macos_peer::SealedFiles) -> (u32, bool, bool, bool) {
    let (uid, peer) = macos_peer::Peer::capture(stream);
    let mut is = |role: Peer, hash: Option<&str>| {
        peer.as_ref().is_some_and(|peer| {
            peer_requirement(role, hash).is_some_and(|rule| peer.trusted(&rule, installed))
        })
    };
    let app = is(Peer::App, config.ui_cdhash.as_deref());
    let daemon = is(Peer::Daemon, Some(&config.daemon_cdhash))
        || is(Peer::Daemon, config.daemon_standalone_cdhash.as_deref());
    let cli = is(Peer::Cli, config.cli_cdhash.as_deref())
        || is(Peer::Cli, config.cli_standalone_cdhash.as_deref());
    (uid, app, daemon, cli)
}
fn sync_folder(folder: &Path) -> Result<(), String> {
    std::fs::File::open(folder)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
/// One broker at a time. A second one would rewrite the journal, and what the
/// first adds to its log after that would not count at the next start. The
/// system frees the lock when this process ends, however it ends.
fn only_broker(root: &Path) -> Result<std::fs::File, String> {
    use std::os::fd::AsRawFd;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join("broker.lock"))
        .map_err(|e| e.to_string())?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("Another provenance broker is running".into());
    }
    Ok(file)
}
fn atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    atomic_with(path, bytes, mode, sync_folder)
}
fn atomic_with(path: &Path, bytes: &[u8], mode: u32, sync_folder: fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let temporary = path.with_extension("pending");
    // Only the root-owned parent can contain this name. Do not follow even a
    // stale symlink; failed durability never updates the in-memory journal.
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    // The system service's private umask must not make the public verification
    // key unreadable. Apply the exact intended mode before making data durable.
    file.set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, path).map_err(|e| e.to_string())?;
    sync_folder(path.parent().unwrap())
}
fn append(path: &Path, line: &[u8]) -> Result<(), String> {
    // A rewrite made this file. If it is gone, the next save has to be a rewrite.
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(line)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}
fn empty_file(path: &Path, sync_folder: fn(&Path) -> Result<(), String>) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    sync_folder(path.parent().unwrap())
}
/// Small mutations append one line to the log; compaction, a full log or a
/// failed append fall back to rewriting journal.json under a new generation.
struct Store {
    journal: std::path::PathBuf,
    log: std::path::PathBuf,
    note: std::path::PathBuf,
    journal_len: usize,
    log_len: usize,
    // Until a rewrite has finished: the log may end in a torn line or belong
    // to an older journal.json, or the note may not name this one yet.
    must_rewrite: bool,
    // Replaced in a test, for a disk that fails after the file is in place.
    sync_folder: fn(&Path) -> Result<(), String>,
}
impl Store {
    /// The journal as it was saved. Each file is looked for once: only a real
    /// "not found" counts as missing, and `check` decides what that means.
    fn open(
        root: &Path,
        key: &Ed25519KeyPair,
        read: fn(&Path, usize) -> Result<Vec<u8>, String>,
        sync_folder: fn(&Path) -> Result<(), String>,
    ) -> Result<(Self, Journal), String> {
        let file = |name: &str, limit: usize| {
            let path = root.join(name);
            journal_head::present(&path)?.then(|| read(&path, limit)).transpose()
        };
        let note = file(journal_head::FILE, MAX_BYTES)?;
        let saved = file("journal.json", JOURNAL_BYTES)?;
        let log = file("journal.log", LOG_BYTES)?;
        let public = key.public_key().as_ref();
        let mut journal = match &saved {
            Some(bytes) => Journal::open_with_log(bytes, log.as_deref().unwrap_or_default(), public)?,
            None => Journal::new(),
        };
        journal.validate(public)?;
        let found = saved.as_deref().map(|bytes| (journal.generation(), bytes));
        // Said before anything is saved: the save makes the older copy count.
        if let Some(notice) = journal_head::check(note.as_deref(), found, log.is_some())? {
            eprintln!("apex-provenance: {notice}");
        }
        let saved = saved.map(|bytes| bytes.len());
        let mut store = Self {
            journal: root.join("journal.json"),
            log: root.join("journal.log"),
            note: root.join(journal_head::FILE),
            journal_len: saved.unwrap_or(0),
            log_len: 0,
            must_rewrite: true,
            sync_folder,
        };
        // Fold any replayed log into one snapshot so appends start on a clean
        // file (a torn tail from a crash must never prefix an acknowledged line).
        // A full disk stops changes, not reading: the next change tries again.
        if saved.is_some() {
            match store.rewrite(&mut journal, key) {
                Ok(()) => journal.committed(),
                Err(e) => eprintln!("apex-provenance: The protected journal can be read but not saved yet: {e}"),
            }
        }
        Ok((store, journal))
    }
    fn commit(&mut self, next: &mut Journal, key: &Ed25519KeyPair) -> Result<(), String> {
        let change = next.change()?;
        if let Change::Append(line) = &change {
            let fits = self.log_len + line.len() <= LOG_BYTES
                && self.journal_len + self.log_len + line.len() <= JOURNAL_BYTES;
            // A log is only replayed on top of an existing journal.json.
            if fits && !self.must_rewrite && self.journal_len > 0 {
                return match append(&self.log, line) {
                    Ok(()) => {
                        self.log_len += line.len();
                        Ok(())
                    }
                    Err(e) => {
                        self.must_rewrite = true;
                        Err(e)
                    }
                };
            }
        } else if let Change::None = change {
            return Ok(());
        }
        self.rewrite(next, key)
    }
    fn rewrite(&mut self, next: &mut Journal, key: &Ed25519KeyPair) -> Result<(), String> {
        let (mut bytes, mut generation) = next.snapshot()?;
        let mut compacted = None;
        if bytes.len() > JOURNAL_BYTES {
            // Rare: compact a copy so a failed save leaves `next` untouched.
            let mut copy = next.clone();
            copy.compact(key)?;
            (bytes, generation) = copy.snapshot()?;
            compacted = Some(copy);
        }
        if bytes.len() > JOURNAL_BYTES {
            return Err("Protected journal is full; transaction was not committed".into());
        }
        // Any step can fail with the new journal.json already in place. It
        // retires the log's lines, so appending more would lose them at the
        // next start: nothing is appended until all three are saved. The note
        // comes last, when what it says is true.
        self.must_rewrite = true;
        atomic_with(&self.journal, &bytes, 0o600, self.sync_folder)?;
        empty_file(&self.log, self.sync_folder)?;
        let note = journal_head::note(generation, Some(&bytes))?;
        atomic_with(&self.note, &note, 0o600, self.sync_folder)?;
        if let Some(copy) = compacted {
            *next = copy;
        }
        next.adopt_generation(generation);
        self.journal_len = bytes.len();
        self.log_len = 0;
        self.must_rewrite = false;
        Ok(())
    }
}
fn provenance_listener(path:&Path)->Result<UnixListener,String> {
    let listener=UnixListener::bind(path).map_err(|e|e.to_string())?;
    #[cfg(target_os="linux")]
    linux::enable_credentials(listener.as_raw_fd())?;
    Ok(listener)
}
fn run() -> Result<(), String> {
    // Never initialize keys, open a journal or bind a socket for a Linux
    // authority until its trusted launcher can attest exec transitions.
    // Immutable paths and kernel UID/PID identity alone cannot grant UI trust.
    #[cfg(target_os = "linux")]
    let mut linux_context = linux_runtime::Context::open()?;
    if unsafe { libc::geteuid() } != 0 {
        return Err(
            "This broker must run as the root LaunchDaemon; no user-mode fallback exists".into(),
        );
    }
    // An older automatic updater starts this new binary using its old launchd
    // definition. Finish the scheduling migration before touching authority or
    // announcing readiness; the independent repair job reloads this service.
    #[cfg(target_os = "macos")]
    if macos_service::startup()? {
        return Err("Broker scheduling migration queued; waiting for launchd to reload the Interactive service".into());
    }
    #[cfg(target_os="linux")]
    linux_install::protected_path(Path::new(channel::LINUX_RUNTIME))?;
    let root = Path::new(ROOT);
    // The installer creates the directory; no auto-migration of user files.
    #[cfg(not(target_os="linux"))]
    let config: Config = serde_json::from_slice(&root_file(&root.join("config.json"))?)
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os="linux"))]
    if [config.ui_cdhash.as_deref(), Some(config.daemon_cdhash.as_str()), config.cli_cdhash.as_deref(), config.cli_standalone_cdhash.as_deref(), config.daemon_standalone_cdhash.as_deref()]
        .into_iter().flatten()
        .any(|hash| hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Invalid pinned UI CDHash".into());
    }
    // Before anything is changed. A broker from before the lock only has a socket.
    let _only = only_broker(root)?;
    if Path::new(SOCKET).exists() {
        if UnixStream::connect(SOCKET).is_ok() {
            return Err("Another provenance broker is running".into());
        }
        std::fs::remove_file(SOCKET).map_err(|e| e.to_string())?;
    }
    let key_path = root.join("private-key");
    if !journal_head::present(&key_path)? {
        // Never rotate authority or silently bless old receipts after key loss.
        for name in ["public-key", "journal.json", "journal.log", journal_head::FILE] {
            if journal_head::present(&root.join(name))? {
                return Err("Missing established signing key; refusing authority reset".into());
            }
        }
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| "Could not generate authority key")?;
        atomic(&key_path, key.as_ref(), 0o600)?;
    }
    if std::fs::symlink_metadata(&key_path)
        .map_err(|e| e.to_string())?
        .mode()
        & 0o077
        != 0
    {
        return Err("Authority signing key is exposed to another user; refusing to use it".into());
    }
    let key =
        Ed25519KeyPair::from_pkcs8(&root_file(&key_path)?).map_err(|_| "Invalid authority key")?;
    let public_path = root.join("public-key");
    if journal_head::present(&public_path)? {
        if root_file(&public_path)? != key.public_key().as_ref() {
            return Err("Authority key mismatch".into());
        }
        #[cfg(target_os="linux")]
        if std::fs::metadata(&public_path).map_err(|e|e.to_string())?.mode() & 0o777 != 0o644 {
            // Repair only the verified public copy, never rotate private trust.
            atomic(&public_path, key.public_key().as_ref(), 0o644)?;
        }
    } else {
        atomic(&public_path, key.public_key().as_ref(), 0o644)?;
    }
    let (mut store, mut journal) = Store::open(root, &key, root_file_limit, sync_folder)?;
    let listener = provenance_listener(Path::new(SOCKET))?;
    std::fs::set_permissions(SOCKET, std::fs::Permissions::from_mode(0o666))
        .map_err(|e| e.to_string())?;
    #[cfg(target_os="linux")]
    linux_runtime::notify_ready()?;
    #[cfg(target_os = "macos")]
    let mut installed = macos_peer::SealedFiles::default();
    // Serialize transactions. Issue and claim are acknowledged after fsync.
    // An interrupted Alfred save may have reached disk. End this broker
    // before any unrelated operation can rewrite a stale in-memory journal.
    let mut reopen_required = false;
    let desktop = alfred_membership::installed::Desktop::default();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        #[cfg(not(target_os="linux"))]
        let (trusted, daemon_uid, uid, trusted_daemon, trusted_cli, cli_uid) = {
            #[cfg(target_os = "macos")]
            let (uid, app, daemon, cli) = peer_roles(&stream, &config, &mut installed);
            #[cfg(not(target_os = "macos"))]
            let (uid, app, daemon, cli) = (u32::MAX, false, false, false);
            (app, uid, uid, daemon, cli, uid)
        };
        #[cfg(target_os="linux")]
        let kernel_peer = match linux::KernelPeer::capture(&stream) {Ok(peer)=>peer,Err(_)=>continue};
        #[cfg(target_os="linux")]
        let (trusted,daemon_uid,uid,trusted_daemon,trusted_cli,cli_uid) = {
            let uid=kernel_peer.identity().1;
            let role=linux_context.role(&kernel_peer).ok().flatten();
            (role==Some(linux_runtime::Role::App),uid,uid,role==Some(linux_runtime::Role::Daemon),false,u32::MAX)
        };
        let response = (|| -> Result<Signed, String> {
            if uid == u32::MAX || uid != daemon_uid {
                return Err("No kernel peer identity".into());
            }
            #[cfg(not(target_os="linux"))]
            let request = read_frame(&mut stream)?;
            #[cfg(target_os="linux")]
            let request = kernel_peer.read_request(&stream)?;
            #[cfg(target_os="linux")]
            let _linux_admission = {
                let payload = match request["op"].as_str() {
                    Some("scope") => Some(linux_context.scope(&kernel_peer,&request)?),
                    Some("health") => Some(linux_context.health(&kernel_peer,&request)?),
                    Some("stop-daemon") => Some(linux_context.stop_daemon(&kernel_peer,&request)?),
                    Some("launch-daemon") => Some(linux_context.launch(&kernel_peer,&request,linux_runtime::Role::Daemon)?),
                    Some("launch") if request["role"]=="app" => Some(linux_context.launch(&kernel_peer,&request,linux_runtime::Role::App)?),
                    _ => None,
                };
                if let Some(payload)=payload {return sign(&key,&payload);}
                let candidate_read=trusted_daemon && matches!(request["op"].as_str(),Some("host_lock"|"read"));
                let admission=if candidate_read {linux_context.selected()?;None} else {Some(linux_context.admission()?)};
                linux_context.validate_scope(&kernel_peer,Path::new(request["dataDir"].as_str().ok_or("Missing data directory")?))?;
                if !trusted && !trusted_daemon {return Err("Request is not from a broker-owned installed role".into());}
                admission
            };
            #[cfg(target_os="linux")]
            let _linux_launch_lease=linux_context.lease(&kernel_peer)?;
            #[cfg(target_os="linux")]
            let (trusted,trusted_daemon) = {
                let role=linux_context.role(&kernel_peer)?;
                (role==Some(linux_runtime::Role::App),role==Some(linux_runtime::Role::Daemon))
            };
            #[cfg(target_os="linux")]
            if request["op"] == "update_install" {return Err("Linux release changes require the administrator installation transaction".into());}
            #[cfg(not(target_os="linux"))]
            if request["op"] == "update_install" {
                // Only the pinned UI, never its daemon or a shell, can start an install.
                if !trusted {
                    return Err(format!("Only the installed {} app can install updates", channel::PRODUCT));
                }
                let update = update::parse_request(&request)?;
                let id = update::new_id()?;
                update::queue(&update::Paths::system(), uid, &id, &update)?;
                return sign(&key, &json!({"domain":DOMAIN,"kind":"update","uid":uid,"id":id,"version":update.version}));
            }
            let folder = request["dataDir"]
                .as_str()
                .ok_or("Missing data directory")?;
            if alfred_membership::installed::handles(&request) {
                use alfred_membership::installed::Peer as AlfredPeer;
                let peer = AlfredPeer::authenticated(trusted, trusted_daemon)?;
                let keys = alfred_keys::Files::new(root, uid, folder)?;
                let result = desktop.dispatch(&mut journal, &key, uid, peer, &request, &keys, |next| {
                    let saved = store.commit(next, &key);
                    reopen_required = saved.is_err();
                    saved
                });
                if result.is_err() && !reopen_required {
                    journal.rollback()?;
                }
                return result;
            }
            if request["op"] == "host_lock" {
                let payload = prepare_host_lock(daemon_uid, folder, request["nonce"].as_str().unwrap_or(""), trusted_daemon)?;
                return sign(&key, &payload);
            }
            if request["op"] == "read" {
                // Reads change nothing: no copy of the journal, nothing saved.
                let name = request["name"].as_str().ok_or("Missing ledger name")?;
                let document = journal.read_document(uid, folder, name, trusted_daemon)?;
                let signed = sign(&key, &document_payload(&request, uid, folder, name, document)?)?;
                if serde_json::to_vec(&signed).map_err(|e| e.to_string())?.len() + 1 > MAX_BYTES {
                    return Err("Signed response exceeds framing limit".into());
                }
                return Ok(signed);
            }
            // Writes change the live journal in place and roll back on any
            // failure. Compaction cannot be undone key by key, so only when it
            // will actually retire entries keep a full copy; at the threshold
            // with nothing foldable, neither the copy nor the attempt is made.
            let compacting = journal.compaction_would_fold(COMPACT_AT);
            let backup = compacting.then(|| journal.clone());
            let next = &mut journal;
            let result = (|| -> Result<Signed, String> {
                if compacting {
                    next.compact_if_due(&key, COMPACT_AT)?;
                }
                let payload = match request["op"].as_str() {
                    Some("phone_claim") => next.claim_device_command(
                        uid, folder,
                        request["endpoint"].as_str().ok_or("Missing phone identity")?,
                        request["session"].as_str().ok_or("Missing phone session")?,
                        request["requestId"].as_u64().ok_or("Missing phone request ID")?,
                        request["command"].clone(),
                        request["assistantRoom"].as_bool().ok_or("Missing assistant scope")?,
                        request["nonce"].as_str().unwrap_or(""), trusted_daemon,
                    )?,
                    #[cfg(target_os = "macos")]
                    Some("issue_grant_management") => {
                        if !trusted_cli || cli_uid != uid { return Err("Expected the pinned CLI".into()); }
                        let id = request["provisioner"].as_str().ok_or("Missing provisioner")?;
                        if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                            return Err("Invalid provisioner name".into());
                        }
                        let bytes = root_file(&Path::new(ROOT).join("provisioners").join(format!("{id}.json")))?;
                        let policy: provisioner::Enrollment = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                        let proof = serde_json::from_value(request["proof"].clone()).map_err(|e| e.to_string())?;
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_millis() as u64;
                        policy.authorize(next, id, uid, folder, &request["command"], &proof, now)?;
                        let receipt = next.issue(uid, folder, request["command"].clone(), true)?;
                        json!({"domain":DOMAIN,"kind":"submission","receipt":receipt})
                    }
                    Some("issue") => {
                        let role = if trusted { Some(Peer::App) } else if trusted_cli && cli_uid == uid { Some(Peer::Cli) } else { None };
                        let allowed = role.is_some_and(|role| may_issue(role, &request["command"]));
                        #[cfg(not(target_os="linux"))]
                        let receipt = next.issue(uid, folder, request["command"].clone(), allowed)?;
                        #[cfg(target_os="linux")]
                        let receipt = next.issue_at_epoch(uid, folder, request["command"].clone(), allowed, _linux_admission.as_ref().ok_or("Authority admission absent")?.descriptor().epoch)?;
                        json!({"domain":DOMAIN,"kind":"submission","receipt":receipt})
                    }
                    Some("write") => {
                        let name = request["name"].as_str().ok_or("Missing ledger name")?;
                        let document = next.write_document(
                            uid,
                            folder,
                            name,
                            request["expectedRevision"]
                                .as_u64()
                                .ok_or("Missing expected revision")?,
                            request["value"].clone(),
                            trusted_daemon,
                        )?;
                        document_payload(&request, uid, folder, name, document)?
                    }
                    Some("finish") => {
                        let outcome = next.finish(
                            uid,
                            folder,
                            request["key"].as_str().unwrap_or(""),
                            request["outcome"].clone(),
                            trusted_daemon,
                        )?;
                        json!({"domain":DOMAIN,"kind":"outcome","key":request["key"],"nonce":request["nonce"],"outcome":outcome})
                    }
                    Some("claim") => {
                        let signed: Signed = serde_json::from_value(request["submission"].clone())
                            .map_err(|e| e.to_string())?;
                        let value = verify(key.public_key().as_ref(), &signed)?;
                        if value["domain"] != DOMAIN || value["kind"] != "submission" {
                            return Err("Not a submission receipt".into());
                        }
                        let receipt: Receipt = serde_json::from_value(value["receipt"].clone())
                            .map_err(|e| e.to_string())?;
                        #[cfg(target_os="linux")]
                        { if !trusted_daemon {return Err("Only the supervised daemon can claim Linux receipts".into());}
                        next.claim_at_epoch(uid,folder,&receipt,request["nonce"].as_str().unwrap_or(""),_linux_admission.as_ref().ok_or("Authority admission absent")?.descriptor().epoch)? }
                        #[cfg(not(target_os="linux"))]
                        next.claim(
                            uid,
                            folder,
                            &receipt,
                            request["nonce"].as_str().unwrap_or(""),
                        )?
                    }
                    _ => return Err("Unsupported provenance operation".into()),
                };
                let signed = sign(&key, &payload)?;
                // Bound the fully escaped Signed envelope BEFORE committing state.
                if serde_json::to_vec(&signed)
                    .map_err(|e| e.to_string())?
                    .len()
                    + 1
                    > MAX_BYTES
                {
                    return Err(
                        "Signed response exceeds framing limit; transaction was not committed".into(),
                    );
                }
                store.commit(next, &key)?;
                Ok(signed)
            })();
            match (&result, backup) {
                (Ok(_), _) => journal.committed(),
                (Err(_), Some(backup)) => journal = backup,
                (Err(_), None) => journal.rollback()?,
            }
            result
        })();
        if reopen_required {
            return Err("Alfred save interrupted; reopening the protected journal".into());
        }
        let response = match response {
            Ok(s) => serde_json::to_value(s).unwrap(),
            Err(e) => json!({"error":e}),
        };
        if let Ok(mut bytes) = serde_json::to_vec(&response) {
            bytes.push(b'\n');
            let _ = stream.write_all(&bytes);
        }
    }
    Ok(())
}
fn document_payload(
    request: &serde_json::Value,
    uid: u32,
    folder: &str,
    name: &str,
    document: ProtectedDocument,
) -> Result<serde_json::Value, String> {
    let nonce = request["nonce"]
        .as_str()
        .filter(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid document challenge")?;
    Ok(json!({"domain":DOMAIN,"kind":"document","uid":uid,"dataDir":folder,"name":name,"nonce":nonce,"document":document}))
}
fn main() {
    let args=std::env::args().collect::<Vec<_>>();
    #[cfg(target_os = "macos")]
    if args.len() == 2 && args[1] == "repair-macos-service" {
        if let Err(error) = macos_service::repair() {
            eprintln!("apex-provenance: {error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os="linux")]
    {
        let result = match args.get(1).map(String::as_str) {
            Some("probe-linux-daemon") if args.len()==7 => Some((|| -> Result<(),String> {
                let value=linux_runtime::probe_daemon(Path::new(&args[2]),args[3].parse().map_err(|_|"Invalid probe PID")?,args[4].parse().map_err(|_|"Invalid probe UID")?,args[5].parse().map_err(|_|"Invalid probe generation")?,&args[6])?;
                println!("{}",serde_json::to_string(&value).map_err(|e|e.to_string())?);Ok(())
            })()),
            Some("initialize-linux-authority") if args.len()==2 => Some(linux_service::initialize()),
            Some("rollback-linux-release") if args.len()==2 => Some(linux_service::restore_recorded(true)),
            Some("repair-selected-linux-release") if args.len()==2 => Some(linux_service::restore_recorded(false)),
            Some("stop-linux-daemon") if args.len()==2 => Some(linux_service::stop_daemon()),
            Some("wait-linux-daemon") if args.len()==2 => Some(linux_service::wait_daemon()),
            Some("activate-linux-release") if args.len()==6 => Some(linux_service::activate(Path::new(&args[2]),Path::new(&args[3]),Path::new(&args[4]),Path::new(&args[5]))),
            Some("recover-linux-release") if args.len()==6 => Some(linux_service::recover(Path::new(&args[2]),Path::new(&args[3]),Path::new(&args[4]),Path::new(&args[5]))),
            Some("enroll-linux") if args.len()==2 => Some(linux_enroll::administrator()),
            Some("request-linux-enrollment") if args.len()==3 => Some(linux_enroll::request(Path::new(&args[2]))),
            Some("repair-linux-scopes") if args.len()==2 => Some(linux_registration::RegistrationStore::open().and_then(|store|store.publish_scopes())),
            Some("initialize-linux-enrollments") if args.len()==2 => Some(linux_registration::RegistrationStore::initialize().and_then(|store|store.publish_scopes())),
            _ => None,
        };
        if let Some(result)=result {if let Err(error)=result {eprintln!("apex-provenance: {error}");std::process::exit(1);}return;}
    }
    if args.get(1).map(String::as_str)==Some("stage-linux-release") {
        let result=(|| -> Result<(),String> {
            if args.len()!=5 {return Err("Usage: apex-provenance stage-linux-release MANIFEST SIGNATURE ARCHIVE".into());}
            let target=linux_install::stage_release(Path::new(&args[2]),Path::new(&args[3]),Path::new(&args[4]))?;
            println!("Staged verified payload: {}",target.display());
            Ok(())
        })();
        if let Err(error)=result {eprintln!("apex-provenance: {error}");std::process::exit(1);}
        return;
    }
    if args.get(1).map(String::as_str)==Some("verify-linux-release") {
        let result=(|| -> Result<(),String> {
            use std::io::Read;
            if args.len()!=5 {return Err("Usage: apex-provenance verify-linux-release MANIFEST SIGNATURE ARCHIVE".into());}
            fn bounded(path: &str, limit: usize)->Result<Vec<u8>,String>{
                let file=std::fs::File::open(path).map_err(|e|e.to_string())?;
                let mut bytes=Vec::new();file.take(limit as u64+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
                if bytes.len()>limit {return Err("Verification input exceeds limit".into());}Ok(bytes)
            }
            let manifest=bounded(&args[2],linux_install::MANIFEST_LIMIT)?;
            let signature=bounded(&args[3],64)?;
            let mut archive=std::fs::File::open(&args[4]).map_err(|e|e.to_string())?;
            let verified=linux_install::verify_release(&manifest,&signature,&mut archive)?;
            println!("Verified {} Linux payload: {} {} {}",if verified.evaluation {"evaluation-only"} else {"production"},verified.version,verified.commit,verified.arch);
            Ok(())
        })();
        if let Err(error)=result {eprintln!("apex-provenance: {error}");std::process::exit(1);}
        return;
    }
    #[cfg(target_os="linux")]
    if !(args.len()==1 || (args.len()==2 && args[1]=="service-linux")) {eprintln!("apex-provenance: Unknown or incomplete Linux service command");std::process::exit(1);}
    if let Err(error) = run() {
        eprintln!("apex-provenance: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[cfg(target_os = "macos")]
    fn native_audit_token_rejects_an_unpinned_same_user_process() {
        let (a, _b) = UnixStream::pair().unwrap();
        let zero = Some("0".repeat(40));
        let config = Config {
            ui_cdhash: zero.clone(),
            daemon_cdhash: "0".repeat(40),
            cli_cdhash: zero.clone(),
            cli_standalone_cdhash: zero.clone(),
            daemon_standalone_cdhash: zero,
        };
        let (uid, app, daemon, cli) = peer_roles(&a, &config, &mut Default::default());
        assert_eq!(uid, unsafe { libc::geteuid() });
        assert!(!app && !daemon && !cli, "unsigned local peer claimed a role");
    }

    #[test]
    fn atomic_key_modes_survive_a_private_service_umask() {
        const CHILD:&str="APEX_TEST_ATOMIC_UMASK_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","tests::atomic_key_modes_survive_a_private_service_umask","--nocapture"])
                .env(CHILD,"1").output().unwrap();
            assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
            return;
        }
        // umask is process-global: exercise it only in the isolated subprocess.
        unsafe {libc::umask(0o077);}
        let dir=std::env::temp_dir().join(format!("apex-key-modes-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let public=dir.join("public-key");let private=dir.join("private-key");
        atomic(&public,b"existing public bytes",0o644).unwrap();
        atomic(&private,b"existing private bytes",0o600).unwrap();
        assert_eq!(std::fs::metadata(&public).unwrap().mode()&0o777,0o644);
        assert_eq!(std::fs::metadata(&private).unwrap().mode()&0o777,0o600);
        // Repair a formerly masked public file by rewriting identical bytes;
        // preserve established private authority rather than rotating it.
        std::fs::set_permissions(&public,std::fs::Permissions::from_mode(0o600)).unwrap();
        atomic(&public,b"existing public bytes",0o644).unwrap();
        assert_eq!(std::fs::metadata(&public).unwrap().mode()&0o777,0o644);
        assert_eq!(std::fs::read(&public).unwrap(),b"existing public bytes");
        assert_eq!(std::fs::read(&private).unwrap(),b"existing private bytes");
        assert_eq!(std::fs::metadata(&private).unwrap().mode()&0o777,0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[cfg(target_os="linux")]
    fn listener_authenticates_a_frame_sent_before_accept_and_peer_capture() {
        use std::io::{Read,BufRead};
        const CHILD:&str="APEX_TEST_FAST_CLIENT_PATH";
        if let Some(path)=std::env::var_os(CHILD) {
            let mut client=UnixStream::connect(path).unwrap();
            client.write_all(b"{\"op\":\"health\"}\n").unwrap();
            println!("FRAME-SENT");std::io::stdout().flush().unwrap();
            client.read_exact(&mut [0u8;1]).unwrap();return;
        }
        let path=std::env::temp_dir().join(format!("apex-fast-client-{}",std::process::id()));
        let _=std::fs::remove_file(&path);
        let listener=provenance_listener(&path).unwrap();
        let mut child=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","tests::listener_authenticates_a_frame_sent_before_accept_and_peer_capture","--nocapture"])
            .env(CHILD,&path).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut reader=std::io::BufReader::new(child.stdout.take().unwrap());
        loop {let mut line=String::new();assert!(reader.read_line(&mut line).unwrap()>0);if line.contains("FRAME-SENT"){break;}}
        let (mut server,_)=listener.accept().unwrap();
        let peer=linux::KernelPeer::capture(&server).unwrap();
        let result=peer.read_request(&server);
        server.write_all(b"x").unwrap();assert!(child.wait().unwrap().success());
        assert_eq!(result.unwrap(),json!({"op":"health"}));
        drop(listener);std::fs::remove_file(path).unwrap();
    }

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    fn store(dir: &Path) -> Store {
        Store {
            journal: dir.join("journal.json"),
            log: dir.join("journal.log"),
            note: dir.join(journal_head::FILE),
            journal_len: 0,
            log_len: 0,
            must_rewrite: false,
            sync_folder,
        }
    }
    fn message(id: usize, text: &str) -> serde_json::Value {
        json!({"cmd":"assistant_message","args":{"requestId":format!("r{id}"),"workspaceId":"p1","hostId":"h1","conversationId":"c1","cwd":"/project","text":text}})
    }
    fn reopen(store: &Store, key: &Ed25519KeyPair) -> Journal {
        let log = std::fs::read(&store.log).unwrap_or_default();
        Journal::open_with_log(&std::fs::read(&store.journal).unwrap(), &log, key.public_key().as_ref()).unwrap()
    }

    #[test]
    fn store_appends_small_changes_and_survives_reopen() {
        let dir = std::env::temp_dir().join(format!("apex-prov-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = apex_provenance::new_key().unwrap();
        let mut store = store(&dir);
        let mut journal = Journal::new();
        // First write has no journal.json to replay onto, so it must snapshot.
        journal.issue(501, "/data", message(0, "a"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();
        assert!(store.journal.exists());
        assert_eq!(std::fs::metadata(&store.log).unwrap().len(), 0, "an empty log from the first save on");
        let base = std::fs::read(&store.journal).unwrap();
        for i in 1..20 {
            let receipt = journal.issue(501, "/data", message(i, "b"), true).unwrap();
            store.commit(&mut journal, &key).unwrap();
            journal.committed();
            journal.claim(501, "/data", &receipt, NONCE).unwrap();
            store.commit(&mut journal, &key).unwrap();
            journal.committed();
        }
        assert_eq!(std::fs::read(&store.journal).unwrap(), base, "journal.json untouched");
        assert_eq!(std::fs::metadata(&store.log).unwrap().len() as usize, store.log_len);
        assert_eq!(
            serde_json::to_value(reopen(&store, &key)).unwrap(),
            serde_json::to_value(&journal).unwrap()
        );
        // After a failed append the log may be torn; the next commit rewrites.
        store.must_rewrite = true;
        journal.issue(501, "/data", message(99, "c"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();
        assert_eq!(std::fs::metadata(&store.log).unwrap().len(), 0);
        assert!(!store.must_rewrite);
        assert_eq!(
            serde_json::to_value(reopen(&store, &key)).unwrap(),
            serde_json::to_value(&journal).unwrap()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The new file was in place, but the save counted as failed. The broker went
    // on from its old copy and added to a log that the new file had retired, so
    // a restart forgot those claims.
    #[test]
    fn a_claim_survives_a_disk_error_right_after_the_journal_was_replaced() {
        let dir = std::env::temp_dir().join(format!("apex-prov-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = apex_provenance::new_key().unwrap();
        let mut store = store(&dir);
        let mut journal = Journal::new();
        let receipt = journal.issue(501, "/data", message(0, "a"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();

        store.sync_folder = |_| Err("disk error".into());
        journal.issue(501, "/data", message(1, "b"), true).unwrap();
        assert_eq!(store.rewrite(&mut journal, &key).unwrap_err(), "disk error");
        journal.rollback().unwrap();
        // The same again while the disk still fails, and then it recovers.
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        assert!(store.commit(&mut journal, &key).is_err());
        journal.rollback().unwrap();
        store.sync_folder = sync_folder;
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();

        let mut reopened = reopen(&store, &key);
        assert!(reopened.claim(501, "/data", &receipt, NONCE).unwrap_err().contains("already consumed"));
        assert_eq!(serde_json::to_value(&reopened).unwrap(), serde_json::to_value(&journal).unwrap());
        // Small changes go to the log again.
        journal.issue(501, "/data", message(2, "c"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();
        assert!(store.log_len > 0);
        assert_eq!(serde_json::to_value(reopen(&store, &key)).unwrap(), serde_json::to_value(&journal).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("apex-prov-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    // The real one also wants every folder owned by root.
    fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if bytes.len() > limit { return Err("Protected file exceeds limit".into()); }
        Ok(bytes)
    }
    fn start(dir: &Path, key: &Ed25519KeyPair) -> Result<(Store, Journal), String> {
        Store::open(dir, key, read, sync_folder)
    }
    #[test]
    fn alfred_enrollment_survives_the_service_log_and_a_lost_confirmation_reply() {
        use alfred_membership::roster::{
            enrollment::{Action, Enrollment, Frame, Installation, Prompt, Store as CheckStore},
            signing_identity, Roots, Site,
        };
        let phone_dir = folder("check-phone");
        let pc_dir = folder("check-computer");
        let phone_key = new_key().unwrap();
        use alfred_membership::installed::{Desktop, Peer, Identity, ComputerService, KeyStore};
        let desktop = Desktop::default();
        let authority = new_key().unwrap();
        let keys = alfred_keys::Files::new(&pc_dir, 1, "/computer").unwrap();
        let roots = Roots {
            alfred: [1; 16], home: [2; 32], phone: signing_identity(&phone_key), phone_endpoint: [3; 32],
        };
        let device = {
            let (mut store, mut journal) = start(&pc_dir, &authority).unwrap();
            let request = json!({"op":"alfred_identity","dataDir":"/computer","nonce":NONCE});
            let answer = desktop.dispatch(&mut journal, &authority, 1, Peer::Daemon, &request, &keys,
                |j| store.commit(j, &authority)).unwrap();
            let payload = verify(authority.public_key().as_ref(), &answer).unwrap();
            let identity: Identity = serde_json::from_value(payload["identity"].clone()).unwrap();
            identity.computer([4; 32]).unwrap()
        };
        assert_ne!(device.service, signing_identity(&authority));
        let confirmed;
        let phone = Installation { uid: 1, folder: "/phone", roots, site: Site::Phone, signer: &phone_key };
        let now = 1_800_000_000_000;
        {
            let (mut ps, pj) = start(&phone_dir, &phone_key).unwrap();
            let (mut cs, cj) = start(&pc_dir, &authority).unwrap();
            let computer = ComputerService::open(&cj, 1, "/computer", device, &keys).unwrap();
            let mut p = CheckStore::new(pj, |j| ps.commit(j, &phone_key)).unwrap();
            let mut c = CheckStore::new(cj, |j| cs.commit(j, &authority)).unwrap();
            let mut left = Enrollment::connect(phone, device, device.endpoint, [6; 32]).unwrap();
            let mut right = computer.connect(roots, roots.phone_endpoint, [6; 32]).unwrap();
            let mut message = left.start(&mut p, now).unwrap();
            for _ in 0..2 {
                let reply = right.receive(&mut c, message, now).unwrap().unwrap();
                message = left.receive(&mut p, reply, now).unwrap().unwrap();
            }
            assert!(right.receive(&mut c, message, now).unwrap().is_none());
            let Some(Prompt::ShowNumber { attempt_id, code }) = right.prompt(&mut c, now).unwrap() else { panic!() };
            confirmed = attempt_id;
            let selection = left.decide(&mut p, attempt_id, Action::Choose(code), now).unwrap();
            right.receive(&mut c, selection, now).unwrap();
            // Both decisions were committed but the computer did not transmit its answer.
            assert!(matches!(right.decide(&mut c, attempt_id, Action::Yes, now), Ok(Frame::Join(_))));
            assert!(ps.log_len > 0 && cs.log_len > 0);
        }
        {
            let (mut ps, pj) = start(&phone_dir, &phone_key).unwrap();
            let (mut cs, cj) = start(&pc_dir, &authority).unwrap();
            let computer = ComputerService::open(&cj, 1, "/computer", device, &keys).unwrap();
            let mut p = CheckStore::new(pj, |j| ps.commit(j, &phone_key)).unwrap();
            let mut c = CheckStore::new(cj, |j| cs.commit(j, &authority)).unwrap();
            let mut left = Enrollment::connect(phone, device, device.endpoint, [7; 32]).unwrap();
            let mut right = computer.connect(roots, roots.phone_endpoint, [7; 32]).unwrap();
            let join = right.recover(&mut c, now).unwrap().unwrap();
            let update = left.receive(&mut p, join, now).unwrap().unwrap();
            right.receive(&mut c, update, now).unwrap();
        }
        {
            let (mut store, mut journal) = start(&pc_dir, &authority).unwrap();
            let off = json!({"op":"alfred_off","dataDir":"/computer","nonce":NONCE,"attemptId":confirmed});
            desktop.dispatch(&mut journal, &authority, 1, Peer::App, &off, &keys,
                |j| store.commit(j, &authority)).unwrap();
            assert!(keys.link(false).is_err());
            assert_eq!(signing_identity(&keys.service(false).unwrap()), device.service);
        }
        let (mut cs, mut reopened) = start(&pc_dir, &authority).unwrap();
        let r = reopened.alfred_replica(1, "/computer", roots, Site::Computer(device)).unwrap();
        assert!(r.awaiting_off().is_some());
        assert_eq!(r.awaiting_off(), r.target(device.service));
        // A restart after deleting the private link must still deliver Off.
        let computer = ComputerService::open(&reopened, 1, "/computer", device, &keys).unwrap();
        let mut c = CheckStore::new(reopened, |j| cs.commit(j, &authority)).unwrap();
        let mut right = computer.connect(roots, roots.phone_endpoint, [8; 32]).unwrap();
        let removal = right.recover(&mut c, now).unwrap().unwrap();
        assert!(matches!(removal, Frame::Remove(_)));
        let (mut ps, pj) = start(&phone_dir, &phone_key).unwrap();
        let mut p = CheckStore::new(pj, |j| ps.commit(j, &phone_key)).unwrap();
        let mut left = Enrollment::connect(phone, device, device.endpoint, [8; 32]).unwrap();
        let update = left.receive(&mut p, removal, now).unwrap().unwrap();
        let applied = right.receive(&mut c, update, now).unwrap().unwrap();
        assert!(left.receive(&mut p, applied, now).unwrap().is_none());
        let (_, mut reopened) = start(&pc_dir, &authority).unwrap();
        let r = reopened.alfred_replica(1, "/computer", roots, Site::Computer(device)).unwrap();
        assert!(r.awaiting_off().is_none());
        assert!(r.target(device.service).is_none());
        std::fs::remove_dir_all(phone_dir).unwrap();
        std::fs::remove_dir_all(pc_dir).unwrap();
    }
    fn refusal(dir: &Path, key: &Ed25519KeyPair) -> String {
        start(dir, key).err().expect("it started")
    }
    /// A new installation that has used one submission, with the claim in the log.
    fn used_once(dir: &Path, key: &Ed25519KeyPair) -> Receipt {
        let (mut store, mut journal) = start(dir, key).unwrap();
        let receipt = journal.issue(501, "/data", message(0, "a"), true).unwrap();
        store.commit(&mut journal, key).unwrap();
        journal.committed();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        store.commit(&mut journal, key).unwrap();
        journal.committed();
        assert!(store.log_len > 0);
        receipt
    }

    #[test]
    fn a_new_installation_never_forgets_a_used_submission_when_a_file_goes_missing() {
        let dir = folder("missing");
        let key = apex_provenance::new_key().unwrap();
        let receipt = used_once(&dir, &key);
        let (journal, log) = (dir.join("journal.json"), dir.join("journal.log"));
        let saved = (std::fs::read(&journal).unwrap(), std::fs::read(&log).unwrap());

        // Only the log: the journal alone still has the submission as unused.
        std::fs::remove_file(&log).unwrap();
        assert!(refusal(&dir, &key).contains("log is missing"));
        // Both, right after the first save and without a restart in between.
        std::fs::remove_file(&journal).unwrap();
        assert!(refusal(&dir, &key).contains("journal is missing"));
        assert!(!journal.exists() && !log.exists(), "a refusal changes nothing");

        std::fs::write(&journal, &saved.0).unwrap();
        std::fs::write(&log, &saved.1).unwrap();
        for _ in 0..2 {
            let (_, mut journal) = start(&dir, &key).unwrap();
            assert!(journal.claim(501, "/data", &receipt, NONCE).unwrap_err().contains("already consumed"));
        }
        std::fs::remove_file(&log).unwrap();
        assert!(refusal(&dir, &key).contains("log is missing"), "after a restart too");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_taken_for_a_missing_one() {
        let dir = folder("unreadable");
        let key = apex_provenance::new_key().unwrap();
        used_once(&dir, &key);
        // Looked up, then the disk fails: no file may count as never written.
        for name in ["journal.json", "journal.log", journal_head::FILE] {
            let before = std::fs::read(dir.join(name)).unwrap();
            std::fs::remove_file(dir.join(name)).unwrap();
            std::fs::create_dir(dir.join(name)).unwrap();
            let error = refusal(&dir, &key);
            assert!(!error.contains("missing"), "{name}: {error}");
            std::fs::remove_dir(dir.join(name)).unwrap();
            std::fs::write(dir.join(name), before).unwrap();
        }
        // The lookup itself fails: here a file stands where the folder was.
        let file = dir.join("broken");
        std::fs::write(&file, b"").unwrap();
        assert!(!file.join("journal.json").exists(), "what the check used before");
        assert!(refusal(&file, &key).contains("could not be read"));
        start(&dir, &key).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_full_disk_stops_changes_but_not_reading() {
        let dir = folder("full-disk");
        let key = apex_provenance::new_key().unwrap();
        let receipt = used_once(&dir, &key);
        // Every save fails, from the start on, and with the new file in place.
        let (mut store, mut journal) = Store::open(&dir, &key, read, |_| Err("disk full".into())).unwrap();
        assert!(journal.claim(501, "/data", &receipt, NONCE).unwrap_err().contains("already consumed"));
        journal.issue(501, "/data", message(1, "b"), true).unwrap();
        assert_eq!(store.commit(&mut journal, &key).unwrap_err(), "disk full");
        journal.rollback().unwrap();
        // It recovers without a restart.
        store.sync_folder = sync_folder;
        journal.issue(501, "/data", message(2, "c"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        journal.committed();
        let (_, reopened) = start(&dir, &key).unwrap();
        assert_eq!(serde_json::to_value(&reopened).unwrap()["entries"], serde_json::to_value(&journal).unwrap()["entries"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // A power cut can come between any two steps of a save.
    #[test]
    fn a_save_that_stops_halfway_always_starts_again() {
        let key = apex_provenance::new_key().unwrap();
        for first in [true, false] {
            for blocked in ["journal.pending", "journal.log", "journal-head.pending"] {
                let dir = folder("halfway");
                let receipt = (!first).then(|| used_once(&dir, &key));
                let (mut store, mut journal) = start(&dir, &key).unwrap();
                // This step and those after it fail.
                let path = dir.join(blocked);
                let _ = std::fs::remove_file(&path);
                std::fs::create_dir(&path).unwrap();
                journal.issue(501, "/data", message(9, "z"), true).unwrap();
                assert!(store.rewrite(&mut journal, &key).is_err(), "{blocked}");
                assert!(store.must_rewrite);
                std::fs::remove_dir(&path).unwrap();
                if blocked == "journal.log" && !first {
                    // The step empties it; a cut before that leaves the old lines.
                    std::fs::write(&path, b"{\"g\":1}\n").unwrap();
                }
                let (_, mut reopened) = start(&dir, &key).unwrap_or_else(|e| panic!("{blocked}, first save {first}: {e}"));
                if let Some(receipt) = receipt {
                    assert!(reopened.claim(501, "/data", &receipt, NONCE).unwrap_err().contains("already consumed"));
                }
                std::fs::remove_dir_all(&dir).unwrap();
            }
        }
    }

    // scripts/upgrade.py puts back the journal and the log, or that there was no
    // log, and leaves the note. The older broker then runs beside it.
    #[test]
    fn a_failed_update_can_put_back_a_journal_without_a_log() {
        let dir = folder("rollback");
        let key = apex_provenance::new_key().unwrap();
        let mut before = Journal::new();
        before.issue(501, "/data", message(0, "a"), true).unwrap();
        let (old, _) = before.snapshot().unwrap();
        std::fs::write(dir.join("journal.json"), &old).unwrap();
        let (mut store, mut journal) = start(&dir, &key).unwrap();
        journal.issue(501, "/data", message(1, "b"), true).unwrap();
        store.commit(&mut journal, &key).unwrap();
        std::fs::write(dir.join("journal.json"), &old).unwrap();
        std::fs::remove_file(dir.join("journal.log")).unwrap();
        start(&dir, &key).unwrap();
        // From then on this one has a log.
        std::fs::remove_file(dir.join("journal.log")).unwrap();
        assert!(refusal(&dir, &key).contains("log is missing"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_broker_is_refused_until_the_first_ends() {
        let dir = std::env::temp_dir().join(format!("apex-prov-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let first = only_broker(&dir).unwrap();
        assert!(only_broker(&dir).unwrap_err().contains("Another provenance broker"));
        // What the first one starts must not keep the lock after it.
        let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        drop(first);
        let second = only_broker(&dir);
        child.kill().unwrap();
        child.wait().unwrap();
        second.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The steps `run` takes around a write, at a full list and a disk that fails once.
    #[test]
    fn a_full_list_survives_a_failed_save_and_the_retry() {
        let dir = std::env::temp_dir().join(format!("apex-prov-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = apex_provenance::new_key().unwrap();
        let claims: std::collections::BTreeMap<_, _> = (0..MAX_CHECKPOINT_CLAIMS).map(|i| (format!("{i:032x}{i:032x}"), 1)).collect();
        let count = claims.len();
        let checkpoint = sign(&key, &json!({"domain":DOMAIN,"kind":"checkpoint","generation":1,"claims":claims,"folded":count,"resolved":count,"orphaned":0,"expired":0})).unwrap();
        let old = serde_json::to_vec(&json!({"version":1,"entries":{},"checkpoint":checkpoint})).unwrap();
        let mut journal = Journal::open(&old, key.public_key().as_ref()).unwrap();
        let receipt = journal.issue(501, "/data", message(0, "a"), true).unwrap();
        journal.claim(501, "/data", &receipt, NONCE).unwrap();
        journal.finish(501, "/data", &receipt.key, json!({"status":"succeeded"}), true).unwrap();
        let mut store = store(&dir);
        store.rewrite(&mut journal, &key).unwrap();
        journal.committed();
        let saved = std::fs::read(&store.journal).unwrap();

        let backup = journal.clone();
        assert!(journal.compact_if_due(&key, 1).unwrap());
        let path = std::mem::replace(&mut store.journal, dir.join("missing/journal.json"));
        assert!(store.commit(&mut journal, &key).is_err());
        journal = backup;
        store.journal = path;
        assert_eq!(std::fs::read(&store.journal).unwrap(), saved);

        assert!(journal.compact_if_due(&key, 1).unwrap());
        store.commit(&mut journal, &key).unwrap();
        journal.committed();
        assert!(store.journal_len < saved.len() / 3);
        let mut reopened = reopen(&store, &key);
        assert_eq!(serde_json::to_value(&reopened).unwrap(), serde_json::to_value(&journal).unwrap());
        assert!(reopened.claim(501, "/data", &receipt, NONCE).unwrap_err().contains("already consumed"));
        assert!(reopened.issue(501, "/data", message(0, "a"), true).unwrap_err().contains("already consumed"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// cargo test --release -p apex-provenance --bin apex-provenance -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_old_rewrite_against_append() {
        let dir = std::env::temp_dir().join(format!("apex-prov-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let key = apex_provenance::new_key().unwrap();
        let mut journal = Journal::new();
        let text = "x".repeat(1800);
        let mut i = 0;
        while serde_json::to_vec(&journal).unwrap().len() < 14_400_000 {
            for _ in 0..500 {
                let r = journal.issue(501, "/data", message(i, &text), true).unwrap();
                journal.claim(501, "/data", &r, NONCE).unwrap();
                i += 1;
            }
        }
        journal.write_document(501, "/data", "devices.json", 0, json!({"version":1,"devices":[],"revoked":[]}), true).unwrap();
        let mut store = store(&dir);
        store.rewrite(&mut journal, &key).unwrap();
        journal.committed();
        println!("journal: {} bytes, {} entries", store.journal_len, i);
        let rounds = 40;
        let time = |f: &mut dyn FnMut(usize)| {
            let start = std::time::Instant::now();
            for n in 0..rounds { f(n) }
            start.elapsed().as_secs_f64() * 1000.0 / rounds as f64
        };
        // Old broker: every request cloned and re-serialized the whole journal;
        // writes also saved all of it.
        let old_read = time(&mut |_| {
            let next = journal.clone();
            next.read_document(501, "/data", "devices.json", true).unwrap();
            assert!(serde_json::to_vec(&next).unwrap().len() < JOURNAL_BYTES);
        });
        let old_write = time(&mut |n| {
            let mut next = journal.clone();
            next.issue(501, "/data", message(1_000_000 + n, "w"), true).unwrap();
            let bytes = serde_json::to_vec(&next).unwrap();
            atomic(&dir.join("old.json"), &bytes, 0o600).unwrap();
        });
        let new_read = time(&mut |_| {
            journal.read_document(501, "/data", "devices.json", true).unwrap();
        });
        let new_write = time(&mut |n| {
            journal.issue(501, "/data", message(2_000_000 + n, "w"), true).unwrap();
            store.commit(&mut journal, &key).unwrap();
            journal.committed();
        });
        // Same write without the disk flush: what the CPU actually spends.
        let new_write_cpu = time(&mut |n| {
            journal.issue(501, "/data", message(3_000_000 + n, "w"), true).unwrap();
            let Change::Append(line) = journal.change().unwrap() else { panic!() };
            assert!(!line.is_empty());
            journal.committed();
        });
        println!("read  per request: old {old_read:.2} ms, new {new_read:.4} ms");
        println!("write per request: old {old_write:.2} ms, new {new_write:.2} ms (of which CPU {new_write_cpu:.3} ms; the rest is waiting on the disk flush)");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod cli_admission_tests {
    use super::*;
    #[test]
    fn pinned_cli_can_trash_and_restore_threads_but_daemon_cannot() {
        for trashed in [true, false] {
            let command = json!({"cmd":"room_set_trashed", "args":{"id":"thread-1", "trashed":trashed}});
            assert!(may_issue(Peer::Cli, &command), "CLI trash={trashed}");
            assert!(!may_issue(Peer::Daemon, &command));
        }
    }
    #[test]
    fn legacy_configs_disable_cli_and_pins_require_exact_identity() {
        let old: Config = serde_json::from_value(json!({"uiCdhash":"a".repeat(40),"daemonCdhash":"b".repeat(40)})).unwrap();
        assert!(old.cli_cdhash.is_none());
        let standalone:Config=serde_json::from_value(json!({"uiCdhash":null,"daemonCdhash":"b".repeat(40),"cliCdhash":"c".repeat(40)})).unwrap();
        assert!(standalone.ui_cdhash.is_none());assert!(standalone.cli_cdhash.is_some());
        let coexist:Config=serde_json::from_value(json!({"uiCdhash":"a".repeat(40),"daemonCdhash":"b".repeat(40),"cliStandaloneCdhash":"c".repeat(40),"daemonStandaloneCdhash":"d".repeat(40)})).unwrap();
        assert!(coexist.cli_standalone_cdhash.is_some());assert!(coexist.daemon_standalone_cdhash.is_some());
        assert_eq!(peer_requirement(Peer::Cli, None), None);
        assert_eq!(peer_requirement(Peer::Cli, Some(&"c".repeat(40))).unwrap(), format!("anchor apple generic and identifier \"{}\" and cdhash H\"{}\"", channel::CLI_ID, "c".repeat(40)));
        assert!(peer_requirement(Peer::Cli, Some("bad\" or true")).is_none());
        assert!(peer_requirement(Peer::App, Some(&"a".repeat(40))).unwrap().contains(&format!("identifier \"{}\"", channel::APP_ID)));
    }
    #[test]
    fn cli_can_only_issue_first_build_submissions() {
        for cmd in ["print_grant_create","print_grant_revoke"] {
            assert!(!may_issue(Peer::Cli, &json!({"cmd":cmd})));
        }
        for cmd in ["room_post","room_decide","room_answer","room_set_plan","room_runner_start","room_runner_action","room_add_participant","room_update_participant","room_remove_participant","room_set_options","room_create","agent_profile_save","provider_setup_begin"] {
            assert!(may_issue(Peer::Cli, &json!({"cmd":cmd})), "{cmd}");
        }
        for cmd in ["devices_add","pair_approve","provenance_execute","personal_permission_set","room_mount","room_fork","assistant_message","unknown"] {
            assert!(!may_issue(Peer::Cli, &json!({"cmd":cmd})), "{cmd}");
        }
        assert!(!may_issue(Peer::Daemon, &json!({"cmd":"room_set_plan"})));
        assert!(may_issue(Peer::App, &json!({"cmd":"personal_permission_set"})));
    }
}
