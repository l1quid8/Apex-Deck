use super::*;
use crate::alfred_link::reads;
use apex_host::{
    one_alfred::handoff::{fixture_page as page, History},
    test_support::isolated_host_assuming_verified_ui,
    HostPaths,
};
use apex_provenance::{
    alfred_membership::{
        challenge::{PendingMatch, Side},
        roster::{signing_identity, Computer, Renewal},
    },
    new_key,
};
use iroh::{
    endpoint::{presets, QuicTransportConfig, ReadError},
    Endpoint, EndpointAddr, RelayMode,
};
use serde_json::json;
use std::{cell::RefCell, path::PathBuf, sync::Arc};

const WINDOW: u32 = 256;
const MEMORY: &str = "The sample is green.";
const NEXT: Request = Request::Next { call_active: false };

pub(in crate::alfred_link) struct Temp(pub(in crate::alfred_link) PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Temp {
    pub(in crate::alfred_link) fn reopen(&self, name: &str) -> Arc<Host> {
        isolated_host_assuming_verified_ui(
            HostPaths {
                data: self.0.join(name),
                downloads: None,
            },
            tokio::runtime::Handle::current(),
        )
    }

    pub(in crate::alfred_link) fn machine(&self, name: &str) -> (Arc<Host>, String) {
        self.machine_with_backend(name, json!({"kind":"agent","tool":"codex"}))
    }

    fn machine_with_backend(&self, name: &str, backend: serde_json::Value) -> (Arc<Host>, String) {
        let data = self.0.join(name);
        let host = self.reopen(name);
        std::fs::write(data.join("host-id"), name).unwrap();
        let assistant = host
            .personal_create(
                serde_json::from_value(json!({
                    "name":"Example", "folder":data.join("files"), "style":"",
                    "profile":{"id":"p","display_name":"Provider","backend":backend,"access":"ask"}
                }))
                .unwrap(),
            )
            .unwrap();
        (host, assistant.id)
    }
}

struct Saved(RefCell<Vec<u8>>);

impl Saved {
    fn new(journal: Journal) -> Self {
        Self(RefCell::new(serde_json::to_vec(&journal).unwrap()))
    }
    fn open(
        &self,
        owner: &Key,
    ) -> Mutex<Store<impl FnMut(&mut Journal) -> Result<(), String> + '_>> {
        let journal = Journal::open(&self.0.borrow(), owner).unwrap();
        Mutex::new(
            Store::new(journal, |j| {
                self.0.replace(serde_json::to_vec(j).unwrap());
                Ok(())
            })
            .unwrap(),
        )
    }
}

pub(in crate::alfred_link) async fn endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .transport_config(
            QuicTransportConfig::builder()
                .stream_receive_window(WINDOW.into())
                .build(),
        )
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![
            ALPN.to_vec(),
            service::ALPN.to_vec(),
            status::ALPN.to_vec(),
            reads::ALPN.to_vec(),
            crate::remote::ALPN.to_vec(),
        ])
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap()
}

pub(in crate::alfred_link) async fn dial(
    source: &Endpoint,
    home: &Endpoint,
    alpn: &[u8],
) -> (Connection, Connection) {
    let addr = EndpointAddr::new(home.id()).with_ip_addr(home.bound_sockets()[0]);
    let (out, incoming) = timeout(WAIT, async {
        tokio::join!(source.connect(addr, alpn), async {
            home.accept().await.unwrap().await
        })
    })
    .await
    .unwrap();
    (out.unwrap(), incoming.unwrap())
}

fn joined(
    service: Installation<'_>,
    phone: Installation<'_>,
) -> ([u8; 16], Journal, Journal, Journal) {
    let (mut mobile, mut server) = (Journal::new(), Journal::new());
    let (agreement, computer) = join_computer(service, phone, &mut server, &mut mobile, None);
    (agreement, computer, server, mobile)
}

fn join_computer(
    service: Installation<'_>,
    phone: Installation<'_>,
    server: &mut Journal,
    mobile: &mut Journal,
    earlier: Option<(Installation<'_>, &mut Journal)>,
) -> ([u8; 16], Journal) {
    join_at(service, phone, server, mobile, earlier, "/home")
}

fn join_at(
    service: Installation<'_>,
    phone: Installation<'_>,
    server: &mut Journal,
    mobile: &mut Journal,
    earlier: Option<(Installation<'_>, &mut Journal)>,
    home_folder: &str,
) -> ([u8; 16], Journal) {
    join_for(service, phone, server, mobile, earlier, 1, home_folder)
}

pub(in crate::alfred_link) fn join_for(
    service: Installation<'_>,
    phone: Installation<'_>,
    server: &mut Journal,
    mobile: &mut Journal,
    earlier: Option<(Installation<'_>, &mut Journal)>,
    uid: u32,
    home_folder: &str,
) -> ([u8; 16], Journal) {
    let mut computer = Journal::new();
    let Site::Computer(device) = service.site else {
        panic!()
    };
    let mut pc = computer
        .alfred_replica(service.uid, service.folder, service.roots, service.site)
        .unwrap();
    let mut main = mobile
        .alfred_replica(1, "/phone", phone.roots, Site::Phone)
        .unwrap();
    let mut home = server
        .alfred_replica(uid, home_folder, service.roots, Site::Home)
        .unwrap();
    let now = now_ms();
    while let Some(entry) = main.successor(pc.head()).unwrap() {
        pc.apply(entry.clone(), now).unwrap();
    }
    let (attempt, pins) = pc.begin(now).unwrap();
    let other = main.pins_for(device).unwrap();
    let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins).unwrap()).unwrap();
    let right = PendingMatch::begin(Side::Phone, attempt.binding(&other).unwrap()).unwrap();
    let commitment = left.commitment();
    let left = left.lock(right.commitment()).unwrap();
    let right = right.lock(commitment).unwrap();
    let reveal = left.reveal();
    let local = left.finish(right.reveal()).unwrap();
    let selection = attempt
        .selection(&other, right.finish(reveal).unwrap(), &local.digits())
        .unwrap();
    let choice = sign(phone.signer, &selection).unwrap();
    let confirmation = attempt.confirmation(&pins, &local, &choice, now).unwrap();
    let join = pc
        .confirm(
            &local,
            &choice,
            &sign(service.signer, &confirmation).unwrap(),
            now,
        )
        .unwrap();
    let change = main.accept_join(join, phone.signer, now).unwrap();
    pc.apply(change.clone(), now).unwrap();
    home.apply(change.clone(), now).unwrap();
    let mut renewal = Renewal {
        issued: now,
        signatures: vec![
            main.attest(now, phone.signer, now).unwrap(),
            pc.attest(now, service.signer, now).unwrap(),
        ],
    };
    if let Some((other, journal)) = earlier {
        let mut remote = journal
            .alfred_replica(other.uid, other.folder, other.roots, other.site)
            .unwrap();
        remote.apply(change, now).unwrap();
        renewal
            .signatures
            .push(remote.attest(now, other.signer, now).unwrap());
        remote.renew(renewal.clone(), now).unwrap();
        journal.committed();
    }
    pc.renew(renewal.clone(), now).unwrap();
    main.renew(renewal.clone(), now).unwrap();
    home.renew(renewal, now).unwrap();
    computer.committed();
    mobile.committed();
    server.committed();
    (attempt.id, computer)
}

enum Case {
    Copy,
    LostReceipt,
    Restart,
    Forget,
    Off,
    Trailing,
    Reset,
    Refuse,
}

async fn exercise(case: Case) {
    let (client, server) = tokio::join!(endpoint(), endpoint());
    let phone = new_key().unwrap();
    let service = new_key().unwrap();
    let link = new_key().unwrap();
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&phone),
        phone_endpoint: [9; 32],
    };
    let device = Computer {
        endpoint: *client.id().as_bytes(),
        service: signing_identity(&service),
        link: signing_identity(&link),
    };
    let service = Installation {
        uid: 1,
        folder: "/source",
        roots,
        site: Site::Computer(device),
        signer: &service,
    };
    let key = Installation {
        signer: &link,
        ..service
    };
    let (agreement, pc, home, _) = joined(
        service,
        Installation {
            site: Site::Phone,
            folder: "/phone",
            signer: &phone,
            ..service
        },
    );
    let pc_saved = Saved::new(pc);
    let home_saved = Saved::new(home);
    let pc = pc_saved.open(&device.service);
    let home = home_saved.open(&roots.home);
    let temp = Temp(
        std::env::temp_dir().join(format!("apex-transfer-{}", SecretKey::generate().public())),
    );
    let (src, id) = temp.machine("source");
    let (dst, target) = temp.machine("home");
    src.personal_memory_add(&id, MEMORY).unwrap();
    let forget = || {
        let fact = src
            .personal_get(&id)
            .unwrap()
            .facts
            .last()
            .unwrap()
            .id
            .clone();
        src.personal_memory_forget(&id, &fact).unwrap();
    };
    let path = Handoff::new(
        roots.alfred,
        agreement,
        device.service,
        roots.home,
        id.clone(),
        target.clone(),
        "api.openai.com".into(),
    )
    .unwrap();
    let sender = Transfer {
        store: &pc,
        host: &src,
        path: &path,
    };
    let receiver = Transfer {
        store: &home,
        host: &dst,
        path: &path,
    };
    let (out, incoming) = dial(&client, &server, ALPN).await;
    let send = |request| sender.send(out.clone(), service, key, request);
    let receive = || receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key());
    let archive = || {
        page(&dst, &target, 0, 10, |alfred, endpoint| {
            assert_eq!((alfred, endpoint), (roots.alfred, roots.home));
            Ok(())
        })
    };
    let local = Local {
        store: &pc,
        uid: 1,
        folder: "/source",
        roots,
        site: service.site,
    };
    let remote = Local {
        store: &home,
        uid: 1,
        folder: "/home",
        roots,
        site: Site::Home,
    };
    let phase = |name: &str| {
        src.personal_get(&id).unwrap().extra["alfredHandoffV1"]
            .get(name)
            .is_some()
    };
    match case {
        Case::Refuse => {
            let (wrong, _) = dial(&client, &server, crate::remote::ALPN).await;
            assert!(sender.send(wrong, service, key, NEXT).await.is_err());
            let mut bad = Wire::open(incoming.clone(), true, Mode::Transfer)
                .await
                .unwrap();
            bad.output
                .write_all(&(MAX_PROOF as u32 + 1).to_be_bytes())
                .await
                .unwrap();
            assert!(send(NEXT).await.unwrap_err().contains("length"));
            let (sent, received) =
                tokio::join!(sender.send(out.clone(), service, service, NEXT), receive());
            assert!(sent.unwrap_err().contains("installation key"));
            assert!(received.is_err());
            assert!(!src
                .personal_get(&id)
                .unwrap()
                .extra
                .contains_key("alfredHandoffV1"));
            assert!(archive().is_err());
        }
        Case::Off | Case::Forget => {
            // The first byte proves the transfer started. Neither the source
            // journal nor the Host may be locked while flow control blocks it.
            let interrupt = async {
                let (mut wire, _) = remote.challenge(incoming.clone()).await.unwrap();
                wire.input.read_exact(&mut [0]).await.unwrap();
                if matches!(case, Case::Off) {
                    pc.try_lock().unwrap().off(1, "/source").unwrap();
                } else {
                    forget();
                }
                let mut count = 1;
                let mut block = [0; WINDOW as usize];
                loop {
                    match wire.input.read(&mut block).await {
                        Ok(Some(n)) => count += n,
                        Err(ReadError::Reset(_)) => break,
                        _ => panic!("Partial transfer was not reset"),
                    }
                }
                assert!(count <= WINDOW as usize);
            };
            let (sent, ()) = tokio::join!(send(NEXT), interrupt);
            let error = sent.unwrap_err();
            assert!(
                error.contains("no longer current") || error.contains("Stale Alfred transfer"),
                "{error}"
            );
            assert!(phase("Sealed"));
            assert!(archive().is_err());
            if matches!(case, Case::Forget) {
                // The first copy never committed. Retire its seal first,
                // then publish a replacement without the forgotten words.
                let (sent, received) = tokio::join!(send(NEXT), receive());
                sent.unwrap();
                received.unwrap();
                assert!(phase("Leaving"));
                let (sent, received) = tokio::join!(send(NEXT), receive());
                sent.unwrap();
                received.unwrap();
                assert!(phase("Joined"));
                assert!(archive().unwrap().memories.is_empty());
            }
        }
        Case::LostReceipt | Case::Restart | Case::Trailing | Case::Reset => {
            // Send a valid packet but withhold the receipt from the source,
            // or add a second object after the signed packet before FIN.
            let manual = async {
                let (mut wire, link) = local.answer(out.clone(), service, key).await.unwrap();
                let mut packet = local
                    .linked(&mut wire, &link, |_, channel| {
                        let turn = path.begin(&src, channel)?;
                        path.send(&src, turn, false, channel, |doc| sign(service.signer, doc))
                    })
                    .unwrap()
                    .unwrap();
                if matches!(case, Case::Trailing) {
                    packet.extend(b"{}");
                }
                wire.output.write_all(&packet).await.unwrap();
                if matches!(case, Case::Reset) {
                    wire.output.reset(1u32.into()).unwrap();
                } else {
                    wire.output.finish().unwrap();
                }
                wire.input.read_to_end(MAX_PROOF).await
            };
            let (receipt, received) = tokio::join!(manual, receive());
            assert!(phase("Sealed"));
            if !matches!(case, Case::LostReceipt | Case::Restart) {
                let error = received.unwrap_err();
                assert!(
                    error.contains("Malformed") || error.contains("Incomplete"),
                    "{error}"
                );
                assert!(receipt.is_err());
                assert!(archive().is_err());
                return;
            }
            received.unwrap();
            let receipt = receipt.unwrap();
            assert_eq!(archive().unwrap().memories.len(), 1);
            if matches!(case, Case::Restart) {
                // Neither side keeps the old Host, journal handle, nor
                // connection. Only the home got the first commit.
                out.close(0u32.into(), b"restart");
                drop((src, dst, pc, home));
                let src = temp.reopen("source");
                let dst = temp.reopen("home");
                let pc = pc_saved.open(&device.service);
                let home = home_saved.open(&roots.home);
                let sender = Transfer {
                    store: &pc,
                    host: &src,
                    path: &path,
                };
                let receiver = Transfer {
                    store: &home,
                    host: &dst,
                    path: &path,
                };
                let hub = reads::Home {
                    store: &home,
                    uid: 1,
                    folder: "/home",
                    roots,
                };
                for before in [true, false] {
                    let request = if before {
                        Request::Reconcile
                    } else {
                        let fact = src
                            .personal_get(&id)
                            .unwrap()
                            .facts
                            .last()
                            .unwrap()
                            .id
                            .clone();
                        src.personal_memory_forget(&id, &fact).unwrap();
                        NEXT
                    };
                    let (out, incoming) = dial(&client, &server, ALPN).await;
                    let (sent, received) = tokio::join!(
                        sender.send(out.clone(), service, key, request),
                        receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
                    );
                    sent.unwrap();
                    received.unwrap();
                    assert!(
                        src.personal_get(&id).unwrap().extra["alfredHandoffV1"]["Joined"]
                            .is_object()
                    );
                    let reader = reads::Reader {
                        store: &pc,
                        local: service,
                    };
                    let (out, incoming) = dial(&client, &server, reads::ALPN).await;
                    let (sent, read) = tokio::join!(
                        hub.deliver(incoming.clone(), &dst, &target, 0, 10),
                        reader.receive(out.clone(), |rows| {
                            assert!(matches!(rows.first(), Some(History::Quote { text, .. }) if text.contains("Example")));
                            if before {
                                assert!(matches!(rows.last(), Some(History::Memory { text, .. }) if text == MEMORY));
                            }
                            Ok(())
                        })
                    );
                    let expected = if before { 2 } else { 1 };
                    assert_eq!(sent.unwrap(), expected);
                    assert_eq!(read.unwrap(), expected);
                }
                assert!(dst.personal_get(&target).unwrap().events.is_empty());
                pc.try_lock().unwrap().off(1, "/source").unwrap();
                drop(pc);
                let pc = pc_saved.open(&device.service);
                let reader = reads::Reader {
                    store: &pc,
                    local: service,
                };
                let (out, incoming) = dial(&client, &server, reads::ALPN).await;
                let (sent, read) = tokio::join!(
                    hub.deliver(incoming.clone(), &dst, &target, 0, 10),
                    reader.receive(out.clone(), |_| panic!(
                        "Off released history after restart"
                    ))
                );
                assert!(sent.is_err() && read.is_err());
                return;
            }
            // Same peers, same QUIC connection, same sealed copy, new stream.
            let replay = async {
                let (mut wire, _) = remote.challenge(incoming.clone()).await.unwrap();
                wire.input.read_to_end(MAX_PACKET).await.unwrap();
                wire.output.write_all(&receipt).await.unwrap();
                wire.output.finish().unwrap();
                wire.complete = true;
            };
            let (sent, ()) = tokio::join!(send(NEXT), replay);
            assert!(sent.is_err());
            assert!(phase("Sealed"));
            forget();
            let (sent, received) = tokio::join!(send(Request::Reconcile), receive());
            sent.unwrap();
            received.unwrap();
            assert!(phase("Joined"));
            assert!(archive().unwrap().memories.is_empty());
        }
        Case::Copy => {
            let (sent, received) = tokio::join!(send(NEXT), receive());
            sent.unwrap();
            received.unwrap();
            assert!(phase("Joined"));
            let page = archive().unwrap();
            assert!(matches!(&page.memories[..], [History::Memory { text, .. }] if text == MEMORY));
            assert!(
                matches!(&page.quotes[..], [History::Quote { text, .. }] if text.contains("Example"))
            );
            assert!(dst.personal_get(&target).unwrap().events.is_empty());
        }
    }
}

#[tokio::test]
async fn lost_receipt_reopen_both_hosts_read_withdraw_and_reopen_offline_off() {
    timeout(WAIT, exercise(Case::Restart)).await.unwrap();
}

#[tokio::test]
async fn loopback_commits_only_complete_history_and_confirms_the_exact_stream() {
    for case in [Case::Copy, Case::Trailing, Case::Reset, Case::LostReceipt] {
        timeout(WAIT, exercise(case)).await.unwrap();
    }
}

#[tokio::test]
async fn loopback_local_off_or_forgotten_memory_resets_a_blocked_copy() {
    for case in [Case::Off, Case::Forget] {
        timeout(WAIT, exercise(case)).await.unwrap();
    }
}

#[tokio::test]
async fn loopback_wrong_protocol_oversized_proof_and_missing_link_key_cannot_pause_chat() {
    timeout(WAIT, exercise(Case::Refuse)).await.unwrap();
}

mod chat;
mod coordinator;
mod drain;
#[cfg(unix)]
mod listener;
mod routing;
mod signed_status;
