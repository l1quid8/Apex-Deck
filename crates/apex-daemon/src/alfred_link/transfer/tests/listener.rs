//! The actual remote accept loop, a signed adoption and an independently
//! joined assistant. Everything runs over loopback with disposable keys.
//! No installed daemon, real phone gesture or metered provider is involved.
use super::*;
use crate::{
    alfred_link::{
        home::{
            adopt_fixture,
            sessions::{notify_home, Joined},
        },
        Frame, ALPN as LIST,
    },
    protocol::Daemon,
    remote_control::RemoteController,
};
use apex_host::{
    lock::DataLock,
    one_alfred::handoff::ReplyProvider,
    personal_worker::{ReasonOut, WorkerTools},
    test_support::seed_alfred_status_thread,
};
use apex_provenance::alfred_membership::roster::Target;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{mpsc, watch, Notify};

const THREAD: &str = "local-thread";
const ANSWER: &str = "Green.";
const QUESTION: &str = "Which color?";

#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Stop,
    Reconnect,
    Revoke,
    Removed,
    NonContributorOff,
    ChangedTrust,
    TrustAfterPull,
    TrustDuringProof,
    Budget,
    BudgetAfterPull,
}

#[tokio::test]
async fn adopted_home_accepts_only_joined_peers_and_routes_wakes_without_a_second_accept_loop() {
    timeout(WAIT * 6, trial(End::Stop)).await.unwrap().unwrap();
}

#[tokio::test]
async fn reconnecting_a_reader_and_worker_preserves_the_paid_reply_with_an_idle_queue() {
    timeout(WAIT * 6, trial(End::Reconnect))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn losing_trust_at_the_queue_receipt_stops_delivery_and_routing_before_the_next_audit() {
    timeout(WAIT * 6, trial(End::TrustAfterPull))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn changing_trust_while_the_reader_is_answering_a_challenge_stops_the_first_page_byte() {
    timeout(WAIT * 6, trial(End::TrustDuringProof))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn revoking_and_repairing_the_phone_stops_a_live_provider_and_invalidates_adoption() {
    timeout(WAIT * 6, trial(End::Revoke))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_membership_suspension_retires_every_connection_including_idle_readers() {
    timeout(WAIT * 6, trial(End::Removed))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_verified_non_contributor_can_suspend_live_sharing_without_data_access() {
    timeout(WAIT * 6, trial(End::NonContributorOff))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_changed_trust_epoch_stops_even_without_a_revoke_event() {
    timeout(WAIT * 6, trial(End::ChangedTrust))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_zero_budget_leaves_the_offline_question_on_its_source() {
    timeout(WAIT * 6, trial(End::Budget))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_budget_cut_after_the_pull_keeps_the_question_waiting_without_a_charge() {
    timeout(WAIT * 6, trial(End::BudgetAfterPull))
        .await
        .unwrap()
        .unwrap();
}

async fn trial(end: End) -> Result<(), String> {
    let (pc, mobile, server, foreign) =
        tokio::join!(endpoint(), endpoint(), endpoint(), endpoint());
    let (main, svc, link) = (new_key()?, new_key()?, new_key()?);
    let roots = Roots {
        alfred: [1; 16],
        home: *server.id().as_bytes(),
        phone: signing_identity(&main),
        phone_endpoint: *mobile.id().as_bytes(),
    };
    let device = Computer {
        endpoint: *pc.id().as_bytes(),
        service: signing_identity(&svc),
        link: signing_identity(&link),
    };
    let author = Installation {
        uid: 1,
        folder: "/pc",
        roots,
        site: Site::Computer(device),
        signer: &svc,
    };
    let key = Installation {
        signer: &link,
        ..author
    };
    let phone = Installation {
        folder: "/phone",
        site: Site::Phone,
        signer: &main,
        ..author
    };

    let temp =
        Temp(std::env::temp_dir().join(format!("apex-home-{}", SecretKey::generate().public())));
    let (src, id) = temp.machine("pc");
    let (hub, target) = temp.machine("home");
    let data = temp.0.join("home");
    let folder = data.to_str().unwrap();
    let lock = DataLock::acquire(&data, "Disposable home").unwrap();
    let mut home = Journal::new();
    let mut reader = Journal::new();
    let (agreement, mut source) = join_at(author, phone, &mut home, &mut reader, None, folder);
    // Both computers renew the same list, but only the first hands off a chat.
    let second_key = new_key()?;
    let second = if end == End::NonContributorOff {
        let peer = endpoint().await;
        let member = Installation {
            folder: "/second",
            site: Site::Computer(Computer {
                endpoint: *peer.id().as_bytes(),
                service: signing_identity(&second_key),
                link: signing_identity(&new_key()?),
            }),
            signer: &second_key,
            ..author
        };
        let (id, journal) = join_at(
            member,
            phone,
            &mut home,
            &mut reader,
            Some((author, &mut source)),
            folder,
        );
        Some((peer, member, id, journal))
    } else {
        None
    };
    let (pc_disk, home_disk, phone_disk) =
        (Saved::new(source), Saved::new(home), Saved::new(reader));
    let local = pc_disk.open(&device.service);
    let store = home_disk.open(&roots.home);
    let phone_store = phone_disk.open(&roots.phone);
    let path = Handoff::new(
        roots.alfred,
        agreement,
        device.service,
        roots.home,
        id.clone(),
        target.clone(),
        "api.openai.com".into(),
    )?;
    seed_alfred_status_thread(&src, &id, THREAD)?;
    src.personal_memory_add(&id, MEMORY)?;
    let sender = Transfer {
        store: &local,
        host: &src,
        path: &path,
    };
    let receiver = Transfer {
        store: &store,
        host: &hub,
        path: &path,
    };
    let (out, incoming) = dial(&pc, &server, ALPN).await;
    let (sent, received) = tokio::join!(
        sender.send(out, author, key, NEXT),
        receiver.receive(incoming, 1, folder, roots, server.secret_key())
    );
    sent?;
    received?;
    let enqueue = |status: bool| {
        local
            .try_lock()
            .unwrap()
            .with_replica(1, "/pc", roots, author.site, |r| {
                let note = if status {
                    path.fixture_status(&src, r.head(), THREAD)?
                } else {
                    path.fixture_message(&src, r.head(), QUESTION)?
                };
                path.queue_message(&src, r, sign(&svc, &note)?)
            })
    };
    enqueue(false)?;
    let zero_budget = || {
        hub.personal_configure(
            &target,
            serde_json::from_value(json!({"budget":{"dailyLimitMicros":0}})).unwrap(),
        )
    };
    if end == End::Budget {
        zero_budget()?;
    }

    let trust = |epoch: &str| {
        crate::files::write_private(
            &data.join(crate::trust_host::FILE),
            &json!({"trusted":true,"epoch":epoch}).to_string(),
        )
    };
    trust("first")?;
    let mut daemon = Daemon::for_harness(
        hub.clone(),
        &HostPaths {
            data: data.clone(),
            downloads: None,
        },
    )?;
    daemon.linux_device_policy = Some(true);
    daemon.confinement.set(Ok(())).unwrap();
    daemon.remote = RemoteController::default();
    let daemon = Arc::new(daemon);
    let phone_id = mobile.id().to_string();
    daemon.devices.add(&phone_id, "Phone", false)?;
    daemon
        .devices
        .add(&foreign.id().to_string(), "Ordinary paired phone", false)?;
    server.set_alpns(vec![
        crate::remote::ALPN.to_vec(),
        crate::remote::PAIR_ALPN.to_vec(),
    ]);
    daemon.remote.attach(daemon.clone(), server.clone()).await;
    let addr = EndpointAddr::new(server.id()).with_ip_addr(server.bound_sockets()[0]);
    let connect = |peer: &Endpoint, alpn: &'static [u8]| {
        let peer = peer.clone();
        let addr = addr.clone();
        async move { peer.connect(addr, alpn).await.unwrap() }
    };
    let mut joined = Joined {
        daemon: &daemon,
        owner: &lock,
        store: &store,
        uid: 1,
        roots,
        pinned_ssh: [5; 32],
        assistant: &target,
        grant: &|_, _| Ok(()),
    };
    let (control, updates) = watch::channel(());
    assert!(joined
        .run(true, updates.clone(), |_| panic!())
        .await
        .is_err());
    adopt_fixture(&daemon.devices, server.secret_key(), phone)?;
    joined.pinned_ssh = [7; 32];
    assert!(joined
        .run(true, updates.clone(), |_| panic!())
        .await
        .is_err());
    joined.pinned_ssh = [5; 32];
    assert!(joined
        .run(false, updates.clone(), |_| panic!())
        .await
        .is_err());
    assert!(pc.connect(addr.clone(), service::ALPN).await.is_err());

    let calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let tools = WorkerTools {
        reason: Arc::new({
            let calls = calls.clone();
            let started = started.clone();
            let release = release.clone();
            move |_, request, _| {
                assert!(!matches!(
                    end,
                    End::Budget | End::BudgetAfterPull | End::TrustAfterPull
                ));
                assert_eq!(calls.fetch_add(1, Ordering::SeqCst), 0);
                assert!(request.system.contains(MEMORY));
                assert_eq!(request.turns[0].content, QUESTION);
                started.notify_one();
                let release = release.clone();
                Box::pin(async move {
                    if end == End::Reconnect {
                        release.notified().await;
                    } else if !matches!(end, End::Stop | End::TrustDuringProof) {
                        std::future::pending::<()>().await;
                    }
                    Ok(ReasonOut {
                        cost_micros: Some(43),
                        ..ReasonOut::text(ANSWER)
                    })
                })
            }
        }),
        tool: Arc::new(|_| panic!()),
        execute: Arc::new(|_, _| panic!()),
    };
    let (tx, mut events) = mpsc::unbounded_channel();
    let (display, mut seen) = mpsc::unbounded_channel();
    let (done, mut stopped) = watch::channel(false);
    let reader = reads::Reader {
        local: phone,
        store: &phone_store,
    };
    let mut agent = status::Computer::new(&src, &local, &id, author, key, true);
    let run = async {
        let result = joined
            .serve(
                true,
                updates.clone(),
                |e| {
                    if end == End::BudgetAfterPull && e == service::Event::Received(1) {
                        zero_budget().unwrap();
                    }
                    if end == End::TrustAfterPull && e == service::Event::Received(1) {
                        trust("changed-at-receipt").unwrap();
                    }
                    let _ = tx.send(e);
                },
                ReplyProvider::fixture(&tools),
            )
            .await;
        done.send_replace(true);
        result
    };
    let scenario = async {
        assert_eq!(events.recv().await.unwrap(), service::Event::Received(0));
        assert!(joined
            .run(false, updates.clone(), |_| panic!())
            .await
            .is_err());
        let refused = connect(&foreign, reads::ALPN).await;
        refused.closed().await;
        let wrong_role = connect(&mobile, status::ALPN).await;
        wrong_role.closed().await;
        let screen = connect(&mobile, reads::ALPN).await;
        let work = connect(&pc, status::ALPN).await;
        let stale = if end == End::Stop {
            Some(connect(&pc, service::ALPN).await)
        } else {
            None
        };
        let queue = connect(&pc, service::ALPN).await;
        if let Some(stale) = stale {
            stale.closed().await;
        }
        let pause = Notify::new();
        let paused = Notify::new();
        let drive = async {
            if end == End::TrustAfterPull {
                while events.recv().await.unwrap() != service::Event::Received(1) {}
                stopped.changed().await.unwrap();
                assert_eq!(
                    events.try_recv().ok(),
                    None,
                    "work continued after trust failed"
                );
                return Ok(());
            } else if matches!(end, End::Budget | End::BudgetAfterPull) {
                let expected = if end == End::Budget {
                    service::Event::TransferFailed
                } else {
                    service::Event::Deferred
                };
                while events.recv().await.unwrap() != expected {}
                assert!(hub.personal_get(&target)?.costs.is_empty());
            } else {
                started.notified().await;
            }
            match end {
                End::TrustAfterPull => unreachable!(),
                End::TrustDuringProof => {
                    // First establish a completed exchange ready for catch-up.
                    let rows: Vec<History> = seen.recv().await.unwrap();
                    assert!(matches!(&rows[1], History::Quote { text, .. } if text == ANSWER));
                    let next = connect(&mobile, reads::ALPN).await;
                    screen.closed().await;
                    let (mut send, mut input) = next.accept_bi().await.unwrap();
                    let mut header = [0; 4];
                    input.read_exact(&mut header).await.unwrap();
                    let size = u32::from_be_bytes(header) as usize;
                    assert!((1..=8192).contains(&size));
                    let mut bytes = vec![0; size];
                    input.read_exact(&mut bytes).await.unwrap();
                    let challenge = serde_json::from_slice(&bytes).unwrap();
                    let proof = phone_store.try_lock().unwrap().with_replica(
                        1,
                        "/phone",
                        roots,
                        Site::Phone,
                        |r| {
                            r.answer_read(
                                reads::evidence(&next)?,
                                &challenge,
                                phone.signer,
                                now_ms(),
                            )
                        },
                    )?;
                    // The proof is correct and the signed roster has not
                    // changed. Only the server's local trust has been retired.
                    send.write_all(&serde_json::to_vec(&proof).unwrap())
                        .await
                        .unwrap();
                    trust("changed-before-proof-finish")?;
                    send.finish().unwrap();
                    assert!(
                        input.read_exact(&mut [0]).await.is_err(),
                        "released a page after trust changed"
                    );
                    next.closed().await;
                }
                End::Reconnect => {
                    // Leave the authenticated queue up, but do not answer any
                    // extra pull. Replacing a display or status link cannot
                    // indicate a pending memory withdrawal.
                    pause.notify_one();
                    paused.notified().await;
                    let replacement = connect(&mobile, reads::ALPN).await;
                    screen.closed().await;
                    let worker = connect(&pc, status::ALPN).await;
                    work.closed().await;
                    release.notify_one();
                    loop {
                        match events.recv().await.unwrap() {
                            service::Event::Answered => break,
                            service::Event::Unconfirmed => panic!("lost a paid reply on reconnect"),
                            _ => (),
                        }
                    }
                    let mut displayed = false;
                    while !displayed {
                        reader.receive_catchup(replacement.clone(), &target, |rows| {
                            assert!(matches!(&rows[1], History::Quote { text, .. } if text == ANSWER));
                            displayed = true;
                            Ok(())
                        }).await?;
                    }
                    drop(control);
                    tokio::join!(replacement.closed(), worker.closed());
                }
                End::Stop => {
                    let rows: Vec<History> = seen.recv().await.unwrap();
                    assert!(matches!(&rows[1], History::Quote { text, .. } if text == ANSWER));
                    enqueue(true)?;
                    assert!(service::wake_home(&work, roots.home).await.is_err());
                    assert!(service::wake_home(&queue, [0; 32]).await.is_err());
                    service::wake_home(&queue, roots.home).await?;
                    let rows = seen.recv().await.unwrap();
                    assert!(
                        matches!(&rows[1], History::Quote { text, .. } if text == "The thread is idle.")
                    );
                    drop(control);
                }
                End::Revoke => {
                    daemon.devices.revoke(&phone_id)?;
                    daemon.devices.add(&phone_id, "Restored", true)?;
                }
                End::Removed => {
                    let removal = local.try_lock().unwrap().with_replica(
                        1,
                        "/pc",
                        roots,
                        author.site,
                        |r| {
                            r.off()?;
                            r.removal_request(Target::Computer(agreement), author.signer)
                        },
                    )?;
                    let change = Frame::Suspend(Box::new(removal));
                    notify_home(connect(&pc, LIST).await, roots.home, change).await?;
                    local
                        .try_lock()
                        .unwrap()
                        .with_replica(1, "/pc", roots, author.site, |r| {
                            assert_eq!(r.awaiting_off(), Some(Target::Computer(agreement)));
                            Ok(())
                        })?;
                }
                End::NonContributorOff => {
                    let (peer, member, id, mut journal) = second.unwrap();
                    for protocol in [service::ALPN, status::ALPN, reads::ALPN] {
                        let reason = connect(&peer, protocol).await.closed().await;
                        assert!(
                            matches!(reason, iroh::endpoint::ConnectionError::ApplicationClosed(c)
                            if c.error_code.into_inner() == u64::from(crate::remote::close::NOT_PAIRED))
                        );
                    }
                    let mut replica =
                        journal.alfred_replica(member.uid, member.folder, roots, member.site)?;
                    replica.off()?;
                    let notice = replica.removal_request(Target::Computer(id), member.signer)?;
                    let suspend = || Frame::Suspend(Box::new(notice.clone()));
                    assert!(
                        notify_home(connect(&foreign, LIST).await, roots.home, suspend())
                            .await
                            .is_err()
                    );
                    notify_home(connect(&peer, LIST).await, roots.home, suspend())
                        .await
                        .expect("live home rejected Off from a verified non-contributor");
                    let restored = home_disk.open(&roots.home);
                    restored.try_lock().unwrap().with_replica(
                        1,
                        folder,
                        roots,
                        Site::Home,
                        |r| {
                            assert_eq!(json!(r.removals()), json!([notice]));
                            assert!(r.current_until(now_ms())?.is_none());
                            Ok(())
                        },
                    )?;
                }
                End::ChangedTrust => trust("replaced")?,
                End::Budget | End::BudgetAfterPull => drop(control),
            }
            stopped.changed().await.unwrap();
            Ok::<_, String>(())
        };
        // Remote closure can reach the clients before the owner reports it.
        let clients = async {
            tokio::join!(
                async {
                    tokio::select! {
                        result = sender.serve_queue(queue.clone(), author, key) => result,
                        _ = pause.notified() => {
                            paused.notify_one();
                            queue.closed().await;
                            Err("idle queue closed".into())
                        }
                    }
                },
                agent.serve_connection(work.clone()),
                reader.follow_catchup(screen.clone(), &target, |rows| {
                    display.send(rows.to_vec()).unwrap();
                    Ok(())
                })
            )
        };
        let (result, (q, w, r)) = tokio::join!(drive, clients);
        result?;
        assert!(q.is_err() && w.is_err() && r.is_err());
        for link in [&queue, &work, &screen] {
            link.closed().await;
        }
        assert!(seen.try_recv().is_err());
        Ok::<_, String>(())
    };
    let (result, acted) = tokio::join!(Box::pin(run), Box::pin(scenario));
    acted?;
    assert_eq!(
        result.is_ok(),
        matches!(
            end,
            End::Stop | End::Reconnect | End::Budget | End::BudgetAfterPull
        ),
        "{result:?}"
    );
    let paid = usize::from(!matches!(
        end,
        End::Budget | End::BudgetAfterPull | End::TrustAfterPull
    ));
    assert_eq!(calls.load(Ordering::SeqCst), paid);
    assert_eq!(agent.status_reads(), usize::from(end == End::Stop));
    let assistant = hub.personal_get(&target)?;
    assert_eq!(assistant.costs.len(), paid);
    if end == End::Budget {
        assert!(!assistant.extra.contains_key("alfredChatV1"));
        assert!(src.personal_get(&id)?.extra["alfredOutgoingV1"][0]["pending"].is_object());
    } else if matches!(end, End::BudgetAfterPull | End::TrustAfterPull) {
        assert_eq!(assistant.extra["alfredChatV1"][0]["reply"], "Waiting");
    } else if !matches!(end, End::Stop | End::Reconnect | End::TrustDuringProof) {
        assert!(assistant.extra["alfredChatV1"][0]["reply"]
            .get("Unknown")
            .is_some());
    }
    assert!(pc.connect(addr.clone(), service::ALPN).await.is_err());
    if end == End::Removed {
        // An offline phone can finish the suspended revision without reopening
        // the data protocols, even after the home reopens its durable store.
        let restored = home_disk.open(&roots.home);
        let notice =
            restored
                .try_lock()
                .unwrap()
                .with_replica(
                    1,
                    folder,
                    roots,
                    Site::Home,
                    |r| Ok(r.removals()[0].clone()),
                )?;
        let commit =
            phone_store
                .try_lock()
                .unwrap()
                .with_replica(1, "/phone", roots, Site::Phone, |r| {
                    r.accept_removal(notice, phone.signer, now_ms())
                })?;
        let waiting = Joined {
            store: &restored,
            ..joined
        };
        let (halt, listen) = watch::channel(());
        let restore = async {
            let update = || Frame::Update(Box::new(commit.clone()));
            assert!(pc.connect(addr.clone(), service::ALPN).await.is_err());
            assert!(
                notify_home(connect(&foreign, LIST).await, roots.home, update())
                    .await
                    .is_err()
            );
            for _ in 0..2 {
                notify_home(connect(&mobile, LIST).await, roots.home, update()).await?;
            }
            drop(halt);
            Ok::<_, String>(())
        };
        tokio::try_join!(biased; waiting.synchronize(listen), restore)?;
        let reopened = home_disk.open(&roots.home);
        reopened
            .try_lock()
            .unwrap()
            .with_replica(1, folder, roots, Site::Home, |r| {
                assert!(r.removals().is_empty());
                assert_eq!(r.head().revision, 2);
                assert!(r.target(device.service).is_none());
                assert!(r.current_until(now_ms())?.is_none());
                Ok(())
            })?;
    }
    if end == End::Revoke {
        let (_guard, wake) = watch::channel(());
        assert!(joined.run(false, wake, |_| panic!()).await.is_err());
    }
    daemon.remote.set(&daemon, false, false).await?;
    Ok(())
}
