//! Real listener and disk transactions. Only the administrative file reader,
//! Linux confinement probe, SSH decision and signing devices are substituted.
use super::*;
use crate::{
    alfred_link::{
        home::{adopt_fixture, sessions::notify_home},
        reads,
        transfer::{
            self,
            tests::{dial, endpoint, join_for, Temp},
            Request, Transfer,
        },
        Frame, ALPN,
    },
    files,
    remote_control::RemoteController,
};
use apex_host::{
    personal_worker::{ReasonOut, WorkerTools},
    HostPaths,
};
use apex_provenance::{
    alfred_membership::roster::{
        enrollment::Installation as Signer, signing_identity, Computer, Renewal, Target,
    },
    new_key, sign,
};
use iroh::{endpoint::presets, EndpointAddr, RelayMode, SecretKey};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio::{sync::mpsc, time::timeout};

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Answer,
    Remove,
    OffDuringRecovery,
    OffInFlight,
    Replace,
    LostQueue,
    ExistingQueue,
    InterruptedSetup,
    UnconfirmedQueue,
    Shutdown,
}

#[tokio::test]
async fn signed_send_after_recovery_saves_the_reservation_before_the_single_charge() {
    run(Case::Answer).await;
}

#[tokio::test]
async fn restart_waits_for_post_boot_renewal_and_preserves_off_across_reopen() {
    run(Case::Remove).await;
}

#[tokio::test]
async fn recovery_persists_computer_off_before_a_previously_signed_renewal() {
    run(Case::OffDuringRecovery).await;
}

#[tokio::test]
async fn recovery_waits_for_a_computer_notice_already_in_flight_at_renewal() {
    run(Case::OffInFlight).await;
}

#[tokio::test]
async fn replacing_provision_ends_live_session_even_with_valid_pairing() {
    run(Case::Replace).await;
}

#[tokio::test]
async fn lost_job_ledger_never_reinitializes_on_restart() {
    run(Case::LostQueue).await;
}

#[tokio::test]
async fn initial_handoff_refuses_a_previous_ledger_for_the_same_home() {
    run(Case::ExistingQueue).await;
}

#[tokio::test]
async fn failed_ledger_setup_cannot_be_completed_by_restoring_the_queue() {
    run(Case::InterruptedSetup).await;
}

#[tokio::test]
async fn uncertain_ledger_creation_leaves_the_membership_reservation_closed() {
    run(Case::UnconfirmedQueue).await;
}

#[tokio::test]
async fn initial_setup_rejects_wrong_pins_and_shutdown_unpublishes_routes() {
    run(Case::Shutdown).await;
}

async fn run(case: Case) {
    timeout(Duration::from_secs(60), trial(case))
        .await
        .unwrap()
        .unwrap();
}

async fn trial(case: Case) -> Result<(), String> {
    let temp = Temp(std::env::temp_dir().canonicalize().unwrap().join(format!(
        "alfred-activation-{}",
        SecretKey::generate().public()
    )));
    let uid = Location::installed().uid;
    let (source, source_id) = temp.machine("source");
    source.personal_memory_add(&source_id, "The test color is green.")?;
    let (host, assistant) = temp.machine("home");
    let data = temp.0.join("home");
    let folder = data.to_str().unwrap();
    let state = temp.0.join("state");
    let authority = temp.0.join("provision.json");
    let location = || Location {
        uid,
        authority: authority.clone(),
        state: state.clone(),
        fixture: true,
    };
    fs::create_dir(&state).unwrap();
    for dir in [&data, &state] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let dir = data.metadata().unwrap();
    let (pc, phone, server) = tokio::join!(endpoint(), endpoint(), endpoint());
    let key = server.secret_key().clone();
    let (mobile, service_key, link) = (new_key()?, new_key()?, new_key()?);
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&mobile),
        phone_endpoint: *phone.id().as_bytes(),
    };
    let computer = Computer {
        endpoint: *pc.id().as_bytes(),
        service: signing_identity(&service_key),
        link: signing_identity(&link),
    };
    let author = Signer {
        uid: 1,
        folder: "/pc",
        site: Site::Computer(computer),
        roots,
        signer: &service_key,
    };
    let main = Signer {
        folder: "/phone",
        site: Site::Phone,
        signer: &mobile,
        ..author
    };
    let mut journal = Journal::new();
    let mut handset = Journal::new();
    let (agreement, source_journal) =
        join_for(author, main, &mut journal, &mut handset, None, uid, folder);
    let anchor = journal
        .alfred_replica(uid, folder, roots, Site::Home)?
        .head();
    let path = Handoff::new(
        roots.alfred,
        agreement,
        computer.service,
        roots.home,
        source_id,
        assistant.clone(),
        "api.openai.com".into(),
    )?;
    let local = Mutex::new(Store::new(source_journal, |_| Ok(()))?);
    let copy = Mutex::new(Store::new(journal.clone(), |_| Ok(()))?);
    let sender = Transfer {
        host: &source,
        store: &local,
        path: &path,
    };
    let receiver = Transfer {
        host: &host,
        store: &copy,
        path: &path,
    };
    let (out, incoming) = dial(&pc, &server, transfer::ALPN).await;
    let (sent, received) = tokio::join!(
        sender.send(
            out,
            author,
            Signer {
                signer: &link,
                ..author
            },
            Request::Next { call_active: false }
        ),
        receiver.receive(incoming, uid, folder, roots, &key)
    );
    sent?;
    received?;
    if case == Case::Answer {
        local
            .try_lock()
            .unwrap()
            .with_replica(1, "/pc", roots, author.site, |r| {
                let note = path.fixture_message(&source, r.head(), "What is the test color?")?;
                path.queue_message(&source, r, sign(&service_key, &note)?)
            })?;
    }
    files::write_private(
        &data.join(crate::trust_host::FILE),
        r#"{"trusted":true,"epoch":"initial"}"#,
    )?;
    let daemon = || {
        let mut daemon = Daemon::for_harness(
            host.clone(),
            &HostPaths {
                data: data.clone(),
                downloads: None,
            },
        )
        .unwrap();
        daemon.linux_device_policy = Some(true);
        daemon.confinement.set(Ok(())).unwrap();
        daemon.remote = RemoteController::default();
        Arc::new(daemon)
    };
    let hub = daemon();
    let lock = DataLock::acquire(&data, "provision").unwrap();
    hub.devices.add(&phone.id().to_string(), "Phone", false)?;
    hub.remote.attach(hub.clone(), server.clone()).await;
    adopt_fixture(&hub.devices, &key, main)?;
    let receipt = recover(&hub.devices, &key, roots, [5; 32])?;
    let pins = Provision {
        version: 1,
        domain: DOMAIN.to_owned(),
        uid,
        data_dir: folder.into(),
        device: dir.dev(),
        inode: dir.ino(),
        assistant: assistant.clone(),
        alfred: roots.alfred,
        home: roots.home,
        phone: roots.phone,
        phone_endpoint: roots.phone_endpoint,
        ssh: [5; 32],
        receipt: Sha256::digest(receipt.payload.as_bytes()).into(),
        anchor,
    };
    let policy = json!(pins);
    let publish = |p: &serde_json::Value| files::write_private(&authority, &p.to_string());
    assert!(Installation::load(location(), &hub, &lock).await.is_err());
    publish(&policy)?;
    // A running endpoint (including --remote) cannot override saved Off.
    remote_settings::save(&data, false)?;
    assert!(Installation::load(location(), &hub, &lock).await.is_err());
    remote_settings::save(&data, true)?;
    if case == Case::Shutdown {
        let mut overlap = location();
        overlap.state = data.clone();
        assert!(Installation::load(overlap, &hub, &lock).await.is_err());
        let stale = Installation::load(location(), &hub, &lock).await?;
        publish(&policy)?;
        assert!(stale.check(&server, &receipt).is_err());
        let mut real = location();
        real.fixture = false;
        assert!(
            real.read().is_err(),
            "app-owned fixture accepted as administrator policy"
        );
        for (field, changed) in [
            ("uid", json!(uid + 1)),
            ("inode", json!(dir.ino() + 1)),
            ("domain", json!("other")),
            ("receipt", json!(vec![8u8; 32])),
            ("ssh", json!(vec![9u8; 32])),
            ("phoneEndpoint", json!(vec![6u8; 32])),
            ("assistant", json!(" ")),
            ("extra", json!(true)),
        ] {
            let mut bad = policy.clone();
            bad[field] = changed;
            publish(&bad)?;
            assert!(
                Installation::load(location(), &hub, &lock).await.is_err(),
                "{field}"
            );
        }
        publish(&policy)?;
    }
    let setup = Installation::load(location(), &hub, &lock).await?;
    assert!(Snapshot::open(&setup).is_err());
    let mut mixed = journal.clone();
    mixed.write_document(
        uid,
        "/unrelated",
        "devices.json",
        0,
        json!({"private":true}),
        true,
    )?;
    mixed.committed();
    assert!(setup.finish_handoff(&hub, &lock, mixed).is_err());
    assert!(setup.finish_handoff(&hub, &lock, Journal::new()).is_err());
    let queue = apex_host::test_support::protected_fixture_path(
        &data.join("saved-chats-v1/alfred-home-jobs-v1.json"),
    );
    if matches!(
        case,
        Case::ExistingQueue | Case::InterruptedSetup | Case::UnconfirmedQueue
    ) {
        // The queue is genuine and even the owner matches. Its presence
        // cannot authorize either a first install or a partial restore.
        if case == Case::InterruptedSetup {
            fs::create_dir(&queue).unwrap();
            assert!(setup.finish_handoff(&hub, &lock, journal.clone()).is_err());
            fs::remove_dir(&queue).unwrap();
            assert!(setup.finish_handoff(&hub, &lock, journal.clone()).is_err());
        }
        let create_queue = || {
            status::Home::open(&host, &copy, uid, folder, roots, &key, true)?;
            Ok::<_, String>(())
        };
        if case == Case::UnconfirmedQueue {
            let result = Snapshot::create(&setup, journal.clone(), |_| {
                create_queue()?;
                assert!(Snapshot::open(&setup).is_err());
                Err("Lost queue acknowledgement".into())
            });
            assert_eq!(result, Err("Lost queue acknowledgement".into()));
        } else {
            create_queue()?;
        }
        let original = fs::read(&queue).unwrap();
        if case == Case::ExistingQueue {
            assert!(setup.finish_handoff(&hub, &lock, journal.clone()).is_err());
        }
        drop(setup);
        let reopened = Installation::load(location(), &hub, &lock).await?;
        assert!(Snapshot::open(&reopened).is_err());
        assert!(reopened.finish_handoff(&hub, &lock, journal).is_err());
        assert_eq!(fs::read(&queue).unwrap(), original);
        return Ok(());
    }
    setup.finish_handoff(&hub, &lock, journal.clone())?;
    assert!(setup.finish_handoff(&hub, &lock, journal).is_err());
    let disk = state.join("membership-v1.json");
    let original = fs::read_to_string(&disk).unwrap();
    if case == Case::Shutdown {
        let mut damaged: serde_json::Value = serde_json::from_str(&original).unwrap();
        damaged["journal"] = json!("{}");
        files::write_private(&disk, &damaged.to_string())?;
        assert!(Snapshot::open(&setup).is_err());
        files::write_private(&disk, &original)?;
        let (opened, _) = Snapshot::open(&setup)?;
        files::write_private(&disk, &original)?;
        assert!(opened.check().is_err());
    }
    drop(setup);
    server.close().await;
    drop((hub, lock, server));

    let lock = DataLock::acquire(&data, "restart").unwrap();
    let hub = daemon();
    let server = Endpoint::builder(presets::Minimal)
        .secret_key(key.clone())
        .relay_mode(RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .bind()
        .await
        .unwrap();
    hub.remote.attach(hub.clone(), server.clone()).await;
    let addr = EndpointAddr::new(server.id()).with_ip_addr(server.bound_sockets()[0]);
    let home = Installation::load(location(), &hub, &lock).await?;
    let (control, active) = watch::channel(());
    let (tx, mut events) = mpsc::unbounded_channel();
    if case == Case::LostQueue {
        fs::remove_file(&queue).unwrap();
    }
    let mut phone_list = handset.alfred_replica(1, "/phone", roots, Site::Phone)?;
    let renewal = |phone_list: &apex_provenance::alfred_membership::roster::Replica<'_>,
                   at|
     -> Result<Renewal, String> {
        Ok(Renewal {
            issued: at,
            signatures: vec![
                phone_list.attest(at, &mobile, at)?,
                local
                    .try_lock()
                    .unwrap()
                    .with_replica(1, "/pc", roots, author.site, |r| {
                        r.attest(at, &service_key, at)
                    })?,
            ],
        })
    };
    let previous = renewal(&phone_list, now_ms())?;
    let tools = WorkerTools {
        reason: Arc::new({
            let disk = disk.clone();
            move |_, request, _| {
                assert!(case == Case::Answer);
                assert_eq!(request.turns[0].content, "What is the test color?");
                assert!(request.system.contains("The test color is green."));
                // At entry to the simulated provider, before any result.
                let stored = fs::read_to_string(&disk).unwrap();
                assert!(stored.contains("protection"));
                assert!(!stored.contains("test color"));
                Box::pin(async {
                    Ok(ReasonOut {
                        cost_micros: Some(43),
                        ..ReasonOut::text("Green.")
                    })
                })
            }
        }),
        tool: Arc::new(|_| panic!("unexpected tool")),
        execute: Arc::new(|_, _| panic!("unexpected operation")),
    };
    let serve = home.resume(
        &hub,
        &lock,
        active,
        |event| {
            let _ = tx.send(event);
        },
        || ReplyProvider::fixture(&tools),
    );
    let scenario = async {
        let connect = |peer: &Endpoint| {
            let peer = peer.clone();
            let addr = addr.clone();
            async move { peer.connect(addr, ALPN).await.unwrap() }
        };
        let closed = || async {
            assert!(pc.connect(addr.clone(), service::ALPN).await.is_err());
            assert!(pc.connect(addr.clone(), status::ALPN).await.is_err());
            assert!(phone.connect(addr.clone(), reads::ALPN).await.is_err());
        };
        let off = || {
            local
                .try_lock()
                .unwrap()
                .with_replica(1, "/pc", roots, author.site, |r| {
                    r.off()?;
                    r.removal_request(Target::Computer(agreement), &service_key)
                })
        };
        closed().await;
        assert!(notify_home(
            connect(&pc).await,
            roots.home,
            Frame::Renew(previous.clone())
        )
        .await
        .is_err());
        assert!(notify_home(
            connect(&phone).await,
            roots.home,
            Frame::Renew(previous.clone()),
        )
        .await
        .is_err());
        closed().await;
        let mut invalid = renewal(&phone_list, now_ms())?;
        invalid.signatures.pop();
        assert!(
            notify_home(connect(&phone).await, roots.home, Frame::Renew(invalid))
                .await
                .is_err()
        );
        closed().await;
        let fresh = renewal(&phone_list, now_ms())?;
        if matches!(case, Case::OffDuringRecovery | Case::OffInFlight) {
            let renew = || Frame::Renew(fresh.clone());
            assert!(notify_home(connect(&pc).await, roots.home, renew())
                .await
                .is_err());
            let notice = off()?;
            let suspend = || Frame::Suspend(Box::new(notice.clone()));
            let stranger = endpoint().await;
            assert!(notify_home(connect(&stranger).await, roots.home, suspend())
                .await
                .is_err());
            let mut invalid = json!(notice);
            invalid["proof"]["signature"] = json!("invalid");
            let forged = Frame::Suspend(Box::new(serde_json::from_value(invalid).unwrap()));
            assert!(notify_home(connect(&pc).await, roots.home, forged)
                .await
                .is_err());
            if case == Case::OffInFlight {
                // A busy response proves one computer stream was admitted.
                // Hold its bytes until the phone's renewal is acknowledged.
                let a = connect(&pc).await;
                let b = connect(&pc).await;
                let (busy, held) = tokio::select! {
                    reason = a.closed() => (reason, b),
                    reason = b.closed() => (reason, a),
                };
                assert!(
                    matches!(busy, iroh::endpoint::ConnectionError::ApplicationClosed(c)
                    if c.reason.as_ref() == b"busy")
                );
                notify_home(connect(&phone).await, roots.home, renew()).await?;
                closed().await;
                notify_home(held, roots.home, suspend()).await?;
            } else {
                let saved = notify_home(connect(&pc).await, roots.home, suspend()).await;
                let renewed = notify_home(connect(&phone).await, roots.home, renew()).await;
                assert!(
                    renewed.is_err(),
                    "pre-Off renewal accepted after Off delivery {saved:?}"
                );
                saved?;
            }
            // A lost acknowledgement can cause a duplicate delivery.
            notify_home(connect(&pc).await, roots.home, suspend()).await?;
            assert!(notify_home(connect(&phone).await, roots.home, renew())
                .await
                .is_err());
            closed().await;
            assert!(events.try_recv().is_err());
            let (_, mut journal) = Snapshot::open(&home)?;
            let mut restored = journal.alfred_replica(uid, folder, roots, Site::Home)?;
            assert_eq!(json!(restored.removals()), json!([notice]));
            assert!(restored.renew(fresh, now_ms()).is_err());
            assert!(restored.current_until(now_ms())?.is_none());
            drop(control);
            return Ok(());
        }
        notify_home(connect(&phone).await, roots.home, Frame::Renew(fresh)).await?;
        if case == Case::LostQueue {
            closed().await;
            return Ok::<_, String>(());
        }
        assert_eq!(events.recv().await, Some(service::Event::Received(0)));
        if case == Case::Answer {
            let feed = pc.connect(addr.clone(), service::ALPN).await.unwrap();
            let key = Signer {
                signer: &link,
                ..author
            };
            tokio::select! {
                result = sender.serve_queue(feed.clone(), author, key) => panic!("queue ended {result:?}"),
                _ = async {
                    loop {
                        match events.recv().await.unwrap() {
                            service::Event::Answered => break,
                            service::Event::TransferFailed | service::Event::Unconfirmed => panic!("recovered reply failed"),
                            _ => (),
                        }
                    }
                } => (),
            }
            drop(control);
            feed.closed().await;
            return Ok(());
        }
        let worker = pc.connect(addr.clone(), status::ALPN).await.unwrap();
        let reader = phone.connect(addr.clone(), reads::ALPN).await.unwrap();
        match case {
            Case::Remove => {
                let notice = off()?;
                notify_home(
                    connect(&pc).await,
                    roots.home,
                    Frame::Suspend(Box::new(notice.clone())),
                )
                .await?;
                tokio::join!(worker.closed(), reader.closed());
                closed().await;
                let commit = phone_list.accept_removal(notice.clone(), &mobile, now_ms())?;
                assert!(notify_home(
                    connect(&pc).await,
                    roots.home,
                    Frame::Update(Box::new(commit.clone())),
                )
                .await
                .is_err());
                notify_home(
                    connect(&phone).await,
                    roots.home,
                    Frame::Update(Box::new(commit)),
                )
                .await?;
                assert!(notify_home(
                    connect(&pc).await,
                    roots.home,
                    Frame::Suspend(Box::new(notice)),
                )
                .await
                .is_err());
                closed().await;
            }
            Case::Replace => {
                let mut changed = policy.clone();
                changed["assistant"] = json!("another");
                publish(&changed)?;
                tokio::join!(worker.closed(), reader.closed());
            }
            Case::Shutdown => (),
            Case::Answer
            | Case::LostQueue
            | Case::ExistingQueue
            | Case::InterruptedSetup
            | Case::UnconfirmedQueue
            | Case::OffDuringRecovery
            | Case::OffInFlight => unreachable!(),
        }
        drop(control);
        tokio::join!(worker.closed(), reader.closed());
        Ok(())
    };
    let (result, acted) = tokio::join!(biased; Box::pin(serve), Box::pin(scenario));
    acted?;
    assert_eq!(
        result.is_err(),
        matches!(case, Case::Replace | Case::LostQueue),
        "{result:?}"
    );
    assert_eq!(queue.exists(), case != Case::LostQueue);
    assert!(pc.connect(addr, service::ALPN).await.is_err());
    assert_ne!(fs::read_to_string(&disk).unwrap(), original);
    if case == Case::Answer {
        let (_, mut journal) = Snapshot::open(&home)?;
        let restored = journal.alfred_replica(uid, folder, roots, Site::Home)?;
        assert!(restored
            .require_settled_replies(&assistant, &Default::default())
            .is_err());
        let charged = temp.reopen("home").personal_get(&assistant)?;
        assert_eq!(charged.costs.len(), 1);
        assert_eq!(charged.costs[0].micros, Some(43));
        assert_eq!(
            charged.extra["alfredChatV1"][0]["reply"]["Answer"]["text"],
            "Green."
        );
    }
    if case == Case::Remove {
        let (_, mut journal) = Snapshot::open(&home)?;
        let mut restored = journal.alfred_replica(uid, folder, roots, Site::Home)?;
        assert_eq!(restored.head().revision, 2);
        assert!(restored.target(computer.service).is_none());
        assert!(restored.current_until(now_ms())?.is_none());
    }
    Ok(())
}
