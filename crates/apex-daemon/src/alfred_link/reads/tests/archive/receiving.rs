use super::*;
use crate::alfred_link::WAIT;
use apex_provenance::alfred_membership::roster::enrollment::Installation;
use iroh::endpoint::SendStream;

fn store() -> Mutex<Store<impl FnMut(&mut Journal) -> Result<(), String>>> {
    Mutex::new(Store::new(Journal::new(), |_| Ok(())).unwrap())
}

#[tokio::test]
async fn installed_phone_presents_a_complete_home_page_only_under_its_local_lock() {
    let config = QuicTransportConfig::builder()
        .stream_receive_window(WINDOW.into())
        .build();
    let (mobile, server, other) = tokio::join!(endpoint_with(config), endpoint(), endpoint());
    let key = new_key().unwrap();
    let roots = Roots {
        phone: signing_identity(&key),
        phone_endpoint: *mobile.id().as_bytes(),
        alfred: [7; 16],
        home: *server.id().as_bytes(),
    };
    let (_data, host, id) = archive(roots.alfred, server.secret_key());
    let (phone_store, home_store) = (store(), store());
    let reader = Reader {
        local: Installation {
            uid: 1,
            folder: "/phone",
            roots,
            site: Site::Phone,
            signer: &key,
        },
        store: &phone_store,
    };
    let home = Home {
        uid: 1,
        folder: "/home",
        roots,
        store: &home_store,
    };
    let issued = now_ms();
    let renewal = phone_store
        .try_lock()
        .unwrap()
        .with_replica(1, "/phone", roots, Site::Phone, |phone| {
            let renewal = Renewal {
                issued,
                signatures: vec![phone.attest(issued, &key, issued)?],
            };
            phone.renew(renewal.clone(), issued)?;
            Ok(renewal)
        })
        .unwrap();
    home_store
        .try_lock()
        .unwrap()
        .with_replica(1, "/home", roots, Site::Home, |r| r.renew(renewal, issued))
        .unwrap();

    let (wrong, _peer) = dial(&mobile, &other, ALPN).await;
    assert!(reader
        .receive(wrong, |_| panic!())
        .await
        .unwrap_err()
        .contains("home"));
    let (ordinary, _peer) = dial(&mobile, &server, crate::remote::ALPN).await;
    assert!(reader
        .receive(ordinary, |_| panic!())
        .await
        .unwrap_err()
        .contains("live Alfred"));

    let (out, inbound) = dial(&mobile, &server, ALPN).await;
    for from in [0, 1] {
        let mut presented = false;
        let (sent, received) = tokio::join!(
            home.deliver(inbound.clone(), &host, &id, from, 10),
            reader.receive(out.clone(), |page| {
                assert!(phone_store.try_lock().is_err());
                if from == 0 {
                    assert!(matches!(page, [
                        History::Quote { text: quote, .. },
                        History::Memory { text: memory, .. }
                    ] if quote.contains("Example") && memory == MEMORY));
                } else {
                    assert!(page.is_empty());
                }
                presented = true;
                Ok(())
            })
        );
        assert!(presented);
        assert_eq!(sent.unwrap(), received.unwrap());
    }
}

// Use the real connection-bound gate even when deliberately interrupting
// or corrupting the transport after the handshake.
async fn prove(inbound: &Connection, home: &mut Replica<'_>) -> SendStream {
    let pending = Pending::start(inbound.clone(), home).unwrap();
    let bytes = serde_json::to_vec(pending.challenge()).unwrap();
    let (mut output, mut input) = inbound.open_bi().await.unwrap();
    output
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .await
        .unwrap();
    output.write_all(&bytes).await.unwrap();
    let proof = input.read_to_end(MAX_PROOF_BYTES).await.unwrap();
    pending.finish(home, &proof).unwrap();
    output
}

struct Clock;

impl Drop for Clock {
    fn drop(&mut self) {
        crate::devices::freeze_clock(None);
    }
}

#[tokio::test]
async fn reset_bad_tail_expired_memory_and_pending_removal_discard_staged_rows() {
    let config = QuicTransportConfig::builder()
        .stream_receive_window(WINDOW.into())
        .build();
    let (mobile, server) = tokio::join!(endpoint_with(config), endpoint());
    let key = new_key().unwrap();
    let roots = Roots {
        phone: signing_identity(&key),
        phone_endpoint: *mobile.id().as_bytes(),
        alfred: [7; 16],
        home: *server.id().as_bytes(),
    };
    let phone_store = store();
    let reader = Reader {
        local: Installation {
            uid: 1,
            folder: "/phone",
            roots,
            site: Site::Phone,
            signer: &key,
        },
        store: &phone_store,
    };
    let _clock = Clock;
    let issued = now_ms();
    crate::devices::freeze_clock(Some(issued));
    let renewal = phone_store
        .try_lock()
        .unwrap()
        .with_replica(1, "/phone", roots, Site::Phone, |phone| {
            let renewal = Renewal {
                issued,
                signatures: vec![phone.attest(issued, &key, issued)?],
            };
            phone.renew(renewal.clone(), issued)?;
            Ok(renewal)
        })
        .unwrap();
    let mut journal = Journal::new();
    let mut home = journal
        .alfred_replica(1, "/home", roots, Site::Home)
        .unwrap();
    home.renew(renewal, issued).unwrap();
    let (out, inbound) = dial(&mobile, &server, ALPN).await;
    enum Failure {
        Reset,
        Tail,
        Expiry,
        Removal,
    }
    for failure in [
        Failure::Reset,
        Failure::Tail,
        Failure::Expiry,
        Failure::Removal,
    ] {
        crate::devices::freeze_clock(Some(issued));
        let send = async {
            let mut output = prove(&inbound, &mut home).await;
            let first = History::Memory {
                id: "a".into(),
                text: "short lived".into(),
                at: issued,
                expires: Some(issued + 1),
            };
            let second = History::Memory {
                id: "b".into(),
                text: "b".repeat(WINDOW as usize * 4),
                at: issued - 1,
                expires: None,
            };
            // The second record cannot fit the receive window, so the first
            // has already been consumed when we change the local authority.
            for row in [first, second] {
                let mut frame = serde_json::to_vec(&row).unwrap();
                frame.push(b'\n');
                output.write_all(&frame).await.unwrap();
            }
            match failure {
                Failure::Reset => return output.reset(1u32.into()).unwrap(),
                Failure::Tail => output.write_all(b"{}\n").await.unwrap(),
                Failure::Expiry => crate::devices::freeze_clock(Some(issued + 1)),
                Failure::Removal => {
                    phone_store
                        .try_lock()
                        .unwrap()
                        .with_replica(1, "/phone", roots, Site::Phone, |r| {
                            r.removal_request(Target::Phone, &key)
                        })
                        .unwrap();
                }
            }
            output.finish().unwrap();
        };
        let (_, received) = timeout(WAIT, async {
            tokio::join!(
                send,
                reader.receive(out.clone(), |_| panic!("released a refused page"))
            )
        })
        .await
        .unwrap();
        let error = received.unwrap_err();
        if matches!(failure, Failure::Expiry) {
            assert!(error.contains("Expired Alfred history page"), "{error}");
        }
    }
}

#[tokio::test]
async fn joined_computer_local_off_after_proof_blocks_the_whole_page() {
    let (computer, server) = tokio::join!(endpoint(), endpoint());
    let key = new_key().unwrap();
    let service = new_key().unwrap();
    let roots = Roots {
        phone: signing_identity(&key),
        phone_endpoint: [3; 32],
        alfred: [7; 16],
        home: *server.id().as_bytes(),
    };
    let device = Computer {
        service: signing_identity(&service),
        endpoint: *computer.id().as_bytes(),
        link: signing_identity(&new_key().unwrap()),
    };
    let (mut a, mut b) = (Journal::new(), Journal::new());
    let mut phone = a.alfred_replica(1, "/phone", roots, Site::Phone).unwrap();
    let mut home = b.alfred_replica(1, "/home", roots, Site::Home).unwrap();
    let local = Installation {
        uid: 1,
        folder: "/pc",
        roots,
        site: Site::Computer(device),
        signer: &service,
    };
    let pc_store = store();
    let now = now_ms();
    pc_store
        .try_lock()
        .unwrap()
        .with_replica(1, "/pc", roots, local.site, |pc| {
            let (attempt, pins) = pc.begin(now)?;
            let other = phone.pins_for(device)?;
            let left = PendingMatch::begin(Side::Computer, attempt.binding(&pins)?)?;
            let right = PendingMatch::begin(Side::Phone, attempt.binding(&other)?)?;
            let commitment = left.commitment();
            let left = left.lock(right.commitment())?;
            let right = right.lock(commitment)?;
            let reveal = left.reveal();
            let code = left.finish(right.reveal())?;
            let selection = attempt.selection(&other, right.finish(reveal)?, &code.digits())?;
            let choice = sign(&key, &selection)?;
            let yes = attempt.confirmation(&pins, &code, &choice, now)?;
            let join = pc.confirm(&code, &choice, &sign(&service, &yes)?, now)?;
            let entry = phone.accept_join(join, &key, now)?;
            pc.apply(entry.clone(), now)?;
            home.apply(entry, now)?;
            let renewal = Renewal {
                issued: now,
                signatures: vec![
                    phone.attest(now, &key, now)?,
                    pc.attest(now, &service, now)?,
                ],
            };
            pc.renew(renewal.clone(), now)?;
            home.renew(renewal, now)
        })
        .unwrap();
    let reader = Reader {
        local,
        store: &pc_store,
    };
    let (out, inbound) = dial(&computer, &server, ALPN).await;
    let send = async {
        let mut output = prove(&inbound, &mut home).await;
        output
            .write_all(b"{\"SavedReply\":{\"id\":\"event\",\"at\":1,\"text\":\"fixture\"}}\n")
            .await
            .unwrap();
        pc_store.try_lock().unwrap().off(1, "/pc").unwrap();
        output.finish().unwrap();
    };
    let (_, received) = timeout(WAIT, async {
        tokio::join!(
            send,
            reader.receive(out.clone(), |_| panic!("reader ignored local Off"))
        )
    })
    .await
    .unwrap();
    assert!(received.unwrap_err().contains("no longer current"));
}
