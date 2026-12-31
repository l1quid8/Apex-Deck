use super::*;
use crate::{devices::tests::id, protocol::Daemon, remote_control::RemoteController};
use apex_host::{lock::DataLock, test_support::isolated_host_assuming_verified_ui, HostPaths};
use registration::{AuthenticatedExec, Installation, Registration};
use std::sync::Arc;

const HOST: &[u8] = b"disposable SSH host public key blob";
const USER: &str = "alfred-fixture";

struct Owner {
    lock: DataLock,
    daemon: Arc<Daemon>,
}

impl Owner {
    async fn start(path: &Path, key: &SecretKey) -> Self {
        let lock = DataLock::acquire(path, "Alfred fixture").unwrap();
        let paths = HostPaths {
            data: path.into(),
            downloads: None,
        };
        let host =
            isolated_host_assuming_verified_ui(paths.clone(), tokio::runtime::Handle::current());
        let mut daemon = Daemon::for_harness(host, &paths).unwrap();
        // Model the Linux service after its successful confinement probe.
        daemon.linux_device_policy = Some(true);
        daemon.confinement.set(Ok(())).unwrap();
        daemon.remote = RemoteController::default();
        let daemon = Arc::new(daemon);
        let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(key.clone())
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0")
            .unwrap()
            .bind()
            .await
            .unwrap();
        daemon.remote.attach(Arc::clone(&daemon), endpoint).await;
        Self { lock, daemon }
    }

    fn registration(&self, pins: Roots, ssh: Key) -> Registration<'_> {
        Registration {
            daemon: &self.daemon,
            owner: &self.lock,
            account: USER,
            installation: Installation::User,
            roots: pins,
            pinned_ssh: ssh,
        }
    }

    async fn stop(&self) {
        self.daemon
            .remote
            .set(&self.daemon, false, false)
            .await
            .unwrap();
    }
}

fn authenticated() -> AuthenticatedExec<'static> {
    AuthenticatedExec {
        principal: USER,
        host_key: HOST,
        command: Installation::User.command(),
    }
}

#[tokio::test]
async fn requires_exact_account_channel_owner_and_live_endpoint_before_greeting() {
    let (folder, _, endpoint) = server();
    let pins = roots(&endpoint, signing_identity(&new_key().unwrap()));
    let owner = Owner::start(&folder.0, &endpoint).await;
    let ssh = Sha256::digest(HOST).into();
    let reg = owner.registration(pins, ssh);
    for bad in [
        AuthenticatedExec {
            principal: "other",
            ..authenticated()
        },
        AuthenticatedExec {
            command: "apex-daemon --stdio",
            ..authenticated()
        },
        AuthenticatedExec {
            command: Installation::System.command(),
            ..authenticated()
        },
        AuthenticatedExec {
            host_key: b"different",
            ..authenticated()
        },
    ] {
        let mut out = Vec::new();
        assert!(reg.serve(bad, tokio::io::empty(), &mut out).await.is_err());
        assert!(out.is_empty());
    }
    let other = crate::devices::tests::folder();
    let lock = DataLock::acquire(&other.0, "another server").unwrap();
    let mut wrong = owner.registration(pins, ssh);
    wrong.owner = &lock;
    let mut out = Vec::new();
    assert!(wrong
        .serve(authenticated(), tokio::io::empty(), &mut out)
        .await
        .is_err());
    let changed = Roots {
        home: [77; 32],
        ..pins
    };
    assert!(owner
        .registration(changed, ssh)
        .serve(authenticated(), tokio::io::empty(), &mut out)
        .await
        .is_err());
    owner.stop().await;
    assert!(reg
        .serve(authenticated(), tokio::io::empty(), &mut out)
        .await
        .is_err());
    assert!(out.is_empty());
    assert!(!folder.0.join(FILE).exists());
    // A disabled remote must never be turned on or regenerate a key.
    assert!(!folder.0.join(crate::remote::KEY_FILE).exists());
}

#[tokio::test]
async fn one_prompt_per_daemon_and_off_or_revoke_interrupts_the_open_exec() {
    for remote_off in [true, false] {
        let (folder, _, endpoint) = server();
        let pins = roots(&endpoint, signing_identity(&new_key().unwrap()));
        let owner = Owner::start(&folder.0, &endpoint).await;
        let ssh = Sha256::digest(HOST).into();
        let reg = owner.registration(pins, ssh);
        // First hang up at the prompt, then prove we can open it again.
        for hang_up in [true, false] {
            let (a, b) = duplex(LIMIT * 2);
            let (read, write) = split(a);
            let (done, _hold_until_closed) = timeout(IO, async {
                tokio::join!(reg.serve(authenticated(), read, write), async {
                    let mut phone = Phone::new(b);
                    let login = phone.open_pinned(pins, Operation::Adopt, ssh).await;
                    phone.offer(pins, &login).await;
                    let mut out = Vec::new();
                    let busy = owner
                        .registration(pins, ssh)
                        .serve(authenticated(), tokio::io::empty(), &mut out)
                        .await;
                    assert!(busy.unwrap_err().contains("Another Alfred sign-in"));
                    assert!(out.is_empty());
                    if hang_up {
                        return None;
                    }
                    if remote_off {
                        owner.stop().await;
                    } else {
                        owner.daemon.devices.revoke(&id(4)).unwrap();
                    }
                    Some(phone)
                })
            })
            .await
            .unwrap();
            assert!(done.is_err());
            assert!(!folder.0.join(FILE).exists());
        }
        owner.stop().await;
    }
}

/// Optional interoperability check. The child uses AsyncSSH with two new
/// private socket pairs. No OS accounts, login shell, SSH listener, agent,
/// installed service or saved keys. The Swift fixture makes the decision.
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires python3 with AsyncSSH and the macOS Swift compiler"]
async fn native_transcript_over_authenticated_ssh_recovers_after_daemon_restart() {
    use std::process::Stdio;
    use tokio::process::Command;
    #[derive(Deserialize)]
    struct Callback {
        principal: String,
        host_key: Vec<u8>,
        command: String,
    }
    let (folder, _, endpoint) = server();
    let phone = build_phone(&folder.0).await;
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/alfred_link/home/ssh/tests/socket_pair.py");
    let mut child = Command::new("python3")
        .arg("-I")
        .arg(fixture)
        .arg(phone)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = child.stdin.take().unwrap();
    let mut input = BufReader::new(child.stdout.take().unwrap());
    // Provision independently of any network frame, before either login.
    let (phone, ssh): (Key, Key) = receive(&mut input, IO).await.unwrap();
    let pins = roots(&endpoint, phone);
    send(
        &mut output,
        &json!({"roots":pins,"ssh":ssh,"domain":DOMAIN}),
    )
    .await
    .unwrap();
    let mut first = None;
    for _ in 0..2 {
        let owner = Owner::start(&folder.0, &endpoint).await;
        let reg = owner.registration(pins, ssh);
        let callback: Callback = receive(&mut input, IO).await.unwrap();
        let exec = AuthenticatedExec {
            principal: &callback.principal,
            host_key: &callback.host_key,
            command: &callback.command,
        };
        timeout(IO, reg.serve(exec, &mut input, &mut output))
            .await
            .unwrap()
            .unwrap();
        let saved = std::fs::read(folder.0.join(FILE)).unwrap();
        if let Some(before) = first.replace(saved.clone()) {
            assert_eq!(before, saved);
        }
        owner.stop().await;
    }
    drop(output);
    assert!(timeout(IO, child.wait()).await.unwrap().unwrap().success());
}
