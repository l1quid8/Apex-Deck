use super::super::tests::{roots, server};
use super::*;
use apex_provenance::{alfred_membership::roster::signing_identity, new_key, sign};
use tokio::io::{duplex, split, DuplexStream, ReadHalf, WriteHalf};

const SSH: Key = [5; 32];
#[cfg(unix)]
mod registered;

fn exec<'a>(devices: &'a Devices, endpoint: &'a SecretKey, roots: Roots) -> Exec<'a> {
    Exec {
        devices,
        endpoint,
        roots,
        pinned_ssh: SSH,
        local_ssh: SSH,
        #[cfg(unix)]
        lease: registration::Lease::Fixture,
    }
}

struct Phone {
    input: BufReader<ReadHalf<DuplexStream>>,
    output: WriteHalf<DuplexStream>,
}

impl Phone {
    fn new(stream: DuplexStream) -> Self {
        let (input, output) = split(stream);
        Self {
            input: BufReader::new(input),
            output,
        }
    }
    async fn open(&mut self, pins: Roots, operation: Operation) -> Login {
        self.open_pinned(pins, operation, SSH).await
    }
    async fn open_pinned(&mut self, pins: Roots, operation: Operation, ssh: Key) -> Login {
        let hello: Greeting = receive(&mut self.input, IO).await.unwrap();
        let client = [7; 32];
        send(&mut self.output, &Request { client, operation })
            .await
            .unwrap();
        Login::checked(
            ssh,
            ssh,
            binding(hello.server, client, ssh, pins.home).unwrap(),
        )
        .unwrap()
    }

    async fn offer(&mut self, pins: Roots, login: &Login) -> Value {
        let proof: Signed = receive(&mut self.input, IO).await.unwrap();
        let body: Body =
            serde_json::from_value(verify(&pins.home, &proof).unwrap()["check"].clone()).unwrap();
        Challenge { body, proof }
            .verify_on_phone(login, pins)
            .unwrap()
    }
}

#[tokio::test]
async fn lost_approval_reply_recovers_the_original_receipt_on_a_fresh_stream() {
    let (folder, devices, endpoint) = server();
    let key = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&key));
    let (a, b) = duplex(LIMIT * 2);
    let (read, write) = split(a);
    let (done, (approval, original)) =
        tokio::join!(exec(&devices, &endpoint, pins).serve(read, write), async {
            let mut phone = Phone::new(b);
            let login = phone.open(pins, Operation::Adopt).await;
            let choice = phone.offer(pins, &login).await;
            assert_eq!(choice["button"], "Trust");
            let approval = sign(&key, &choice).unwrap();
            send(&mut phone.output, &approval).await.unwrap();
            // Drop the channel without reading the remote answer.
            (approval, login)
        });
    assert!(done.is_err());
    let disk = std::fs::read(folder.0.join(FILE)).unwrap();
    let reopened = Devices::open(&folder.0);
    let (a, b) = duplex(LIMIT * 2);
    let (read, write) = split(a);
    let (done, ()) = tokio::join!(exec(&reopened, &endpoint, pins).serve(read, write), async {
        let mut phone = Phone::new(b);
        let login = phone.open(pins, Operation::Recover).await;
        assert_ne!(login.binding, original.binding);
        let proof: Signed = receive(&mut phone.input, IO).await.unwrap();
        let result = verify(&pins.home, &proof).unwrap();
        assert_eq!(
            result["session"],
            json!(Sha256::digest(login.binding).as_slice())
        );
        assert_eq!(result["kind"], "alfred.home.result.v1");
        let receipt: Signed = serde_json::from_value(result["receipt"].clone()).unwrap();
        let doc = verify(&pins.home, &receipt).unwrap();
        assert_eq!(
            doc["agreement"],
            json!(Sha256::digest(approval.payload.as_bytes()).as_slice())
        );
        assert_eq!(doc["roots"], json!(pins));
    });
    done.unwrap();
    assert_eq!(disk, std::fs::read(folder.0.join(FILE)).unwrap());
}

#[tokio::test]
async fn changed_ssh_pin_wrong_words_incomplete_frame_or_crossed_stream_never_publish() {
    let (folder, devices, endpoint) = server();
    let key = new_key().unwrap();
    let pins = roots(&endpoint, signing_identity(&key));
    let mut other = exec(&devices, &endpoint, pins);
    other.local_ssh = [6; 32];
    assert!(other
        .serve(tokio::io::empty(), tokio::io::sink())
        .await
        .is_err());
    let mut earlier = None;
    for step in 0..4 {
        let (a, b) = duplex(LIMIT * 2);
        let (read, write) = split(a);
        let (done, ()) = tokio::join!(exec(&devices, &endpoint, pins).serve(read, write), async {
            let mut phone = Phone::new(b);
            let login = phone.open(pins, Operation::Adopt).await;
            let mut choice = phone.offer(pins, &login).await;
            match step {
                0 => {
                    let approval = sign(&key, &choice).unwrap();
                    phone
                        .output
                        .write_all(&serde_json::to_vec(&approval).unwrap())
                        .await
                        .unwrap();
                    earlier = Some(approval);
                }
                1 => send(&mut phone.output, earlier.as_ref().unwrap())
                    .await
                    .unwrap(),
                2 => {
                    choice["button"] = "Cancel".into();
                    send(&mut phone.output, &sign(&key, &choice).unwrap())
                        .await
                        .unwrap();
                }
                _ => phone
                    .output
                    .write_all(&vec![b'x'; LIMIT + 1])
                    .await
                    .unwrap(),
            }
        });
        assert!(done.is_err());
        assert!(!folder.0.join(FILE).exists());
    }
}

#[cfg(target_os = "macos")]
async fn build_phone(directory: &Path) -> std::path::PathBuf {
    use tokio::process::Command;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let phone = directory.join("phone");
    let build = Command::new("/usr/bin/xcrun")
        .arg("swiftc")
        .arg(root.join("../../iphone/ApexRemote/Sources/ApexRemote/AlfredHomeExchange.swift"))
        .arg(root.join("src/alfred_link/home/ssh/PhoneFixture.swift"))
        .arg("-o")
        .arg(&phone)
        .status()
        .await
        .unwrap();
    assert!(build.success());
    phone
}

/// Exercise the actual Swift transcript parser, signing document and receipt
/// checks against both server operations. Test pipes are not SSH attestation.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn ios_transcript_accepts_only_the_matching_server_and_recovers_on_a_new_channel() {
    use std::process::Stdio;
    use tokio::process::Command;
    let (folder, devices, endpoint) = server();
    let mut child = Command::new(build_phone(&folder.0).await)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut output = child.stdin.take().unwrap();
    let mut input = BufReader::new(child.stdout.take().unwrap());
    // Test-only provisioning before the first exec. Neither production peer
    // can select a pin by sending it to Exec::serve.
    let phone: Key = receive(&mut input, IO).await.unwrap();
    let pins = roots(&endpoint, phone);
    send(
        &mut output,
        &json!({"roots":pins,"ssh":SSH,"domain":DOMAIN}),
    )
    .await
    .unwrap();
    for _ in 0..2 {
        timeout(
            IO,
            exec(&devices, &endpoint, pins).serve(&mut input, &mut output),
        )
        .await
        .unwrap()
        .unwrap();
    }
    drop(output);
    assert!(timeout(IO, child.wait()).await.unwrap().unwrap().success());
}
