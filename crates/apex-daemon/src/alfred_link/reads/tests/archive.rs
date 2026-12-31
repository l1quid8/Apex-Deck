use super::*;
use apex_host::{
    one_alfred::handoff::{Channel, Handoff, History},
    test_support::isolated_host_assuming_verified_ui,
    Host, HostPaths,
};
use apex_provenance::{alfred_membership::roster::enrollment::Store, Signed};
use base64::{engine::general_purpose::STANDARD, Engine};
use iroh::{
    endpoint::{QuicTransportConfig, ReadError},
    SecretKey,
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};
use tokio::{sync::Mutex, time::timeout};

mod receiving;

const WINDOW: u32 = 128;
const MEMORY: &str = "The sample uses blue ink.";

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Temp {
    fn machine(&self, name: &str) -> (Arc<Host>, String) {
        let data = self.0.join(name);
        let host = isolated_host_assuming_verified_ui(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        );
        std::fs::write(data.join("host-id"), name).unwrap();
        let assistant = host.personal_create(serde_json::from_value(json!({
            "name":"Example", "folder":data.join("files"), "style":"",
            "profile":{"id":"p","display_name":"Provider","backend":{"kind":"agent","tool":"codex"},"access":"ask"}
        })).unwrap()).unwrap();
        (host, assistant.id)
    }
}

// Seed the immutable archive with a signed handoff in two isolated Hosts.
// The dedicated read connection below has its own, independent proof.
fn archive(alfred: [u8; 16], home_key: &SecretKey) -> (Temp, Arc<Host>, String) {
    let path = std::env::temp_dir().join(format!("apex-read-{}", SecretKey::generate().public()));
    std::fs::create_dir(&path).unwrap();
    let data = Temp(path);
    let (source, source_id) = data.machine("source");
    let (home, id) = data.machine("home");
    source.personal_memory_add(&source_id, MEMORY).unwrap();
    let service = new_key().unwrap();
    let path = Handoff::new(
        alfred,
        [5; 16],
        signing_identity(&service),
        *home_key.public().as_bytes(),
        source_id,
        id.clone(),
        "api.openai.com".into(),
    )
    .unwrap();
    let mut channel = Channel::fixture([8; 32], |_, pins, binding| {
        assert_eq!(pins.alfred, alfred);
        assert_eq!(pins.home, *home_key.public().as_bytes());
        assert_eq!(binding, [8; 32]);
        Ok(())
    });
    let turn = path.begin(&source, &mut channel).unwrap();
    let packet = path
        .send(&source, turn, false, &mut channel, |doc| {
            sign(&service, doc)
        })
        .unwrap()
        .unwrap();
    let receipt = path
        .receive(&home, &packet, &mut channel, |doc| {
            let payload = serde_json::to_string(doc).unwrap();
            let signature = STANDARD.encode(home_key.sign(payload.as_bytes()).to_bytes());
            Ok(Signed { payload, signature })
        })
        .unwrap();
    path.confirm(&source, &receipt, &mut channel).unwrap();
    (data, home, id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Read,
    WrongAlfred,
    WrongHome,
    ExtraInput,
    Remove,
    RemoveDuringMemory,
    LocalOnly,
}

async fn exercise(case: Case) {
    // A single quote cannot fit the reader's advertised stream window.
    let config = QuicTransportConfig::builder()
        .stream_receive_window(WINDOW.into())
        .build();
    let (reader, server) = tokio::join!(endpoint_with(config), endpoint());
    let key = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&key),
        phone_endpoint: *reader.id().as_bytes(),
    };
    let (_data, host, id) = match case {
        Case::WrongAlfred => archive([2; 16], server.secret_key()),
        Case::WrongHome => archive(roots.alfred, &SecretKey::generate()),
        _ => archive(roots.alfred, server.secret_key()),
    };
    let mut journal = Journal::new();
    let mut phone = journal
        .alfred_replica(1, "/phone", roots, Site::Phone)
        .unwrap();
    let issued = now_ms();
    let renewal = Renewal {
        issued,
        signatures: vec![phone.attest(issued, &key, issued).unwrap()],
    };
    phone.renew(renewal.clone(), issued).unwrap();
    let store = Mutex::new(Store::new(Journal::new(), |_| Ok(())).unwrap());
    let home = Home {
        uid: 1,
        folder: "/home",
        roots,
        store: &store,
    };
    store
        .lock()
        .await
        .with_replica(1, "/home", roots, Site::Home, |r| r.renew(renewal, issued))
        .unwrap();
    let (out, inbound) = dial(&reader, &server, ALPN).await;
    let receive = async {
        let (mut send, mut input) = out.accept_bi().await.unwrap();
        let mut header = [0; 4];
        input.read_exact(&mut header).await.unwrap();
        let size = u32::from_be_bytes(header) as usize;
        assert!(size <= MAX_PROOF_BYTES);
        let mut bytes = vec![0; size];
        input.read_exact(&mut bytes).await.unwrap();
        let challenge = serde_json::from_slice(&bytes).unwrap();
        let proof = phone
            .answer_read(evidence(&out).unwrap(), &challenge, &key, now_ms())
            .unwrap();
        send.write_all(&serde_json::to_vec(&proof).unwrap())
            .await
            .unwrap();
        if case == Case::ExtraInput {
            send.write_all(b"{}").await.unwrap();
        }
        send.finish().unwrap();

        let mut page = Vec::new();
        if case == Case::RemoveDuringMemory {
            // Drain exactly one complete chat record before suspending.
            while page.last() != Some(&b'\n') {
                let mut byte = [0; 1];
                input.read_exact(&mut byte).await.unwrap();
                page.extend(byte);
            }
        }
        if matches!(
            case,
            Case::Remove | Case::RemoveDuringMemory | Case::LocalOnly
        ) {
            // Both futures run in one join. After observing the first byte,
            // change the authority before this task can poll the writer again.
            let mut first = [0; 1];
            input.read_exact(&mut first).await.unwrap();
            page.extend(first);
            if case != Case::LocalOnly {
                let notice = phone.removal_request(Target::Phone, &key).unwrap();
                store
                    .try_lock()
                    .unwrap()
                    .with_replica(1, "/home", roots, Site::Home, |r| r.observe(notice))
                    .unwrap();
            } else {
                host.personal_configure(
                    &id,
                    serde_json::from_value(json!({"privacy":{"localOnly":true}})).unwrap(),
                )
                .unwrap();
            }
        }
        let mut block = [0; 512];
        loop {
            match input.read(&mut block).await {
                Ok(Some(n)) => page.extend_from_slice(&block[..n]),
                Ok(None) => break (page, true),
                Err(ReadError::Reset(_)) => break (page, false),
                Err(e) => panic!("Unexpected read failure: {e}"),
            }
        }
    };
    let (sent, (bytes, finished)) = timeout(crate::alfred_link::WAIT, async {
        tokio::join!(home.deliver(inbound.clone(), &host, &id, 0, 10), receive)
    })
    .await
    .unwrap();
    if case == Case::Read {
        assert_eq!(sent.unwrap(), 2);
        assert!(finished);
        let lines = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        assert!(
            matches!(serde_json::from_str(lines[0]).unwrap(), History::Quote { text, .. } if text.contains("Example"))
        );
        assert!(
            matches!(serde_json::from_str(lines[1]).unwrap(), History::Memory { text, .. } if text == MEMORY)
        );
    } else {
        let error = sent.unwrap_err();
        assert!(!finished);
        match case {
            Case::Remove | Case::RemoveDuringMemory | Case::LocalOnly => {
                let mut records = bytes.split(|b| *b == b'\n');
                if case == Case::RemoveDuringMemory {
                    assert!(matches!(
                        serde_json::from_slice(records.next().unwrap()).unwrap(),
                        History::Quote { .. }
                    ));
                }
                let partial = records.next().unwrap();
                assert!((1..=WINDOW as usize).contains(&partial.len()));
                assert!(records.next().is_none());
                if case == Case::LocalOnly {
                    assert!(error.contains("local-only"), "{error}");
                } else {
                    assert!(error.contains("no longer current"), "{error}");
                }
            }
            Case::WrongAlfred | Case::WrongHome => {
                assert!(error.contains("Wrong Alfred history"), "{error}");
                assert!(bytes.is_empty());
            }
            Case::ExtraInput => {
                assert!(error.contains("Invalid Alfred read proof"), "{error}");
                assert!(bytes.is_empty());
            }
            Case::Read => unreachable!(),
        }
    }
}

#[tokio::test]
async fn loopback_proof_releases_quoted_chat_and_memory_across_short_writes() {
    exercise(Case::Read).await;
}

#[tokio::test]
async fn loopback_wrong_archive_or_trailing_proof_input_releases_no_rows() {
    for case in [Case::WrongAlfred, Case::WrongHome, Case::ExtraInput] {
        exercise(case).await;
    }
}

#[tokio::test]
async fn loopback_revocation_or_local_only_interrupts_a_blocked_write() {
    for case in [Case::Remove, Case::RemoveDuringMemory, Case::LocalOnly] {
        exercise(case).await;
    }
}
