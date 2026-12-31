//! Only the local Send gestures are fixtures. No worker runs on the home.
use super::*;
use apex_provenance::alfred_membership::roster::Target;

// WAIT is the budget for one network operation. This scenario also
// performs a handoff, durable queue writes, a lost receipt, restart,
// several batches, and revocation. Keep the wire deadlines unchanged.
const SCENARIO_WAIT: std::time::Duration = WAIT.saturating_mul(6);

#[tokio::test]
async fn offline_batch_recovers_a_lost_receipt_stops_at_the_cap_and_finishes_idle() {
    timeout(SCENARIO_WAIT, offline(false)).await.unwrap();
}

#[tokio::test]
async fn removal_interrupts_the_second_stream_and_survives_reopen() {
    timeout(SCENARIO_WAIT, offline(true)).await.unwrap();
}

async fn offline(remove: bool) {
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
    let temp =
        Temp(std::env::temp_dir().join(format!("apex-drain-{}", SecretKey::generate().public())));
    let (src, id) = temp.machine("source");
    let (dst, target) = temp.machine("home");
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
    let (out, incoming) = dial(&client, &server, ALPN).await;
    let (sent, received) = tokio::join!(
        sender.send(out.clone(), service, key, NEXT),
        receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
    );
    sent.unwrap();
    received.unwrap();
    out.close(0u32.into(), b"offline");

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
    let total = if remove { 2 } else { DRAIN_LIMIT + 2 };
    let notes = local
        .access(|roster| {
            let mut notes = Vec::new();
            for i in 0..total {
                let doc = path.fixture_message(&src, roster.head(), &format!("offline {i}"))?;
                let note = sign(service.signer, &doc)?;
                path.queue_message(&src, roster, note.clone())?;
                notes.push(json!(note));
            }
            Ok(notes)
        })
        .unwrap();
    assert!(sender
        .retire_outbox(1, "/source", roots, service.site)
        .is_err());
    let check = |src: &Host, dst: &Host, confirmed: usize, committed: usize| {
        let a = src.personal_get(&id).unwrap();
        let outbox = a.extra["alfredOutgoingV1"].as_array().unwrap();
        assert_eq!(outbox.len(), total);
        for (i, row) in outbox.iter().enumerate() {
            if i < confirmed {
                assert!(row["pending"].is_null());
            } else {
                assert_eq!(row["pending"], notes[i]);
            }
        }
        let a = dst.personal_get(&target).unwrap();
        let chat = a.extra["alfredChatV1"].as_array().unwrap();
        assert_eq!(chat.len(), committed);
        for (i, row) in chat.iter().enumerate() {
            assert_eq!(row["note"], notes[i]);
            assert_eq!(row["reply"], "Waiting");
        }
        assert!(a.events.is_empty() && a.tasks.is_empty());
    };

    let (out, incoming) = dial(&client, &server, ALPN).await;
    let interrupt = async {
        if remove {
            receiver
                .receive(incoming.clone(), 1, "/home", roots, server.secret_key())
                .await
                .unwrap();
        }
        let (mut wire, proof) = remote.challenge(incoming.clone()).await.unwrap();
        if remove {
            // On the second stream, remove this source while the small
            // receive window holds back the rest of its signed packet.
            wire.input.read_exact(&mut [0]).await.unwrap();
            local
                .access(|r| r.removal_request(Target::Computer(agreement), service.signer))
                .unwrap();
            assert!(matches!(
                wire.input.read_to_end(MAX_PACKET).await,
                Err(iroh::endpoint::ReadToEndError::Read(ReadError::Reset(_)))
            ));
        } else {
            // Commit the first note but disconnect before acknowledging it.
            let bytes = wire.input.read_to_end(MAX_PACKET).await.unwrap();
            let lost = remote.linked(&mut wire, &proof, |_, channel| {
                path.receive(&dst, &bytes, channel, |_| Err("lost".into()))
            });
            assert_eq!(lost, Err("lost".into()));
        }
    };
    let (sent, ()) = tokio::join!(sender.drain(out.clone(), service, key, false), interrupt);
    assert!(sent.is_err());
    let confirmed = usize::from(remove);
    check(&src, &dst, confirmed, 1);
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
    let (out, incoming) = dial(&client, &server, ALPN).await;
    let drain = || sender.drain(out.clone(), service, key, false);
    let accept =
        || receiver.receive_batch(incoming.clone(), 1, "/home", roots, server.secret_key());
    if remove {
        let (sent, received) = tokio::join!(drain(), accept());
        assert!(sent.is_err() && received.is_err());
        check(&src, &dst, 1, 1);
        out.close(0u32.into(), b"offline");
        let before = src.personal_get(&id).unwrap();
        let wrong = Handoff::new(
            roots.alfred,
            [7; 16],
            device.service,
            roots.home,
            id.clone(),
            target.clone(),
            "api.openai.com".into(),
        )
        .unwrap();
        let wrong_source = Transfer {
            store: &pc,
            host: &src,
            path: &wrong,
        };
        assert!(wrong_source
            .retire_outbox(1, "/source", roots, service.site)
            .is_err());
        assert_eq!(
            sender
                .retire_outbox(1, "/source", roots, service.site)
                .unwrap(),
            1
        );
        drop((src, pc));
        let src = temp.reopen("source");
        let pc = pc_saved.open(&device.service);
        let reopened = Transfer {
            store: &pc,
            host: &src,
            path: &path,
        };
        assert_eq!(
            reopened
                .retire_outbox(1, "/source", roots, service.site)
                .unwrap(),
            0
        );
        let after = src.personal_get(&id).unwrap();
        assert_eq!(
            before.extra["alfredHandoffV1"],
            after.extra["alfredHandoffV1"]
        );
        assert_eq!(before.events, after.events);
        assert_eq!(before.facts, after.facts);
        let outbox = &after.extra["alfredOutgoingV1"];
        assert_eq!(outbox[0], before.extra["alfredOutgoingV1"][0]);
        for field in ["id", "digest"] {
            assert_eq!(outbox[1][field], before.extra["alfredOutgoingV1"][1][field]);
        }
        assert!(outbox[1]["pending"].is_null());
        assert_eq!(outbox[1]["discarded"], "Removed");
        assert!(!outbox.to_string().contains("offline 1"));
        return;
    }
    // Count the retried first note once, then finish the tail and try an
    // empty pass, all on this single reconnection.
    let mut delivered = 0;
    for expected in [DRAIN_LIMIT, 2, 0] {
        let (sent, received) = tokio::join!(drain(), accept());
        assert_eq!(sent.unwrap(), expected);
        assert_eq!(received.unwrap(), expected);
        delivered += expected;
        check(&src, &dst, delivered, delivered);
    }
    let (sent, received) = tokio::join!(
        sender.send(out.clone(), service, key, NEXT),
        receiver.receive(incoming.clone(), 1, "/home", roots, server.secret_key())
    );
    assert_eq!(sent, Err("No pending Alfred transfer".into()));
    assert!(received.is_err());

    // Removal arrives after a successful proof, before the empty FIN.
    // The home must recheck its own membership even on an idle stream.
    let revoked = async {
        let local = Local {
            store: &pc,
            uid: 1,
            folder: "/source",
            roots,
            site: service.site,
        };
        let (mut wire, _) = local.answer(out.clone(), service, key).await.unwrap();
        let notice = local
            .access(|r| r.removal_request(Target::Computer(agreement), service.signer))
            .unwrap();
        home.try_lock()
            .unwrap()
            .with_replica(1, "/home", roots, Site::Home, |r| r.observe(notice))
            .unwrap();
        wire.output.finish().unwrap();
        assert!(wire.input.read_to_end(MAX_PROOF).await.is_err());
    };
    let ((), received) = tokio::join!(revoked, accept());
    assert!(received.is_err());
}
